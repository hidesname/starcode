//! Context Epochs, ratio-clamped tail compaction, and `/handoff` summary generation.
//!
//! Full message history stays immutable in SQLite for UI scrollback and rewind; when sending
//! conversation history to a provider, `active_epoch` slices starting from the latest compaction
//! tombstone (`ChatMessage::is_compaction == true`).

use star_protocol::{ChatMessage, MessageRole};

/// Cap the effective window for compaction triggering so even 1M-token models compact cleanly
/// before latency/attention degrades.
const MAX_EFFECTIVE_WINDOW: usize = 225_000;
const DEFAULT_CONTEXT_WINDOW: usize = 128_000;
const TRIGGER_RATIO: f64 = 0.80;
const TAIL_RATIO: f64 = 0.15;
const MIN_TAIL_TOKENS: usize = 4_000;

/// Conservative token estimate (~4 bytes per token + per-message framing overhead).
pub fn estimate_tokens(text: &str) -> usize {
    (text.len() / 4).saturating_add(4)
}

pub fn estimate_message_tokens(msg: &ChatMessage) -> usize {
    let mut total = estimate_tokens(&msg.text);
    if let Some(r) = &msg.reasoning {
        total = total.saturating_add(estimate_tokens(r) / 2);
    }
    for step in &msg.tool_steps {
        total = total.saturating_add(estimate_tokens(&step.summary));
        if let Some(out) = &step.output {
            total = total.saturating_add(estimate_tokens(out).min(600));
        }
    }
    total
}

/// Slice thread messages to the active Context Epoch (starting at the most recent compaction
/// summary message, if any).
pub fn active_epoch(messages: &[ChatMessage]) -> Vec<ChatMessage> {
    if let Some(pos) = messages.iter().rposition(|m| m.is_compaction) {
        messages[pos..].to_vec()
    } else {
        messages.to_vec()
    }
}

pub fn effective_window(context_window: Option<u64>) -> usize {
    let raw = context_window
        .map(|v| v as usize)
        .filter(|&v| v >= 8_000)
        .unwrap_or(DEFAULT_CONTEXT_WINDOW);
    raw.min(MAX_EFFECTIVE_WINDOW)
}

/// Returns true when the active epoch exceeds 80% of the effective context window (or explicit
/// token pressure is detected) and there are enough messages to summarize.
pub fn needs_compaction(messages: &[ChatMessage], context_window: Option<u64>) -> bool {
    let epoch = active_epoch(messages);
    if epoch.len() < 6 {
        return false;
    }
    let window = effective_window(context_window);
    let trigger = (window as f64 * TRIGGER_RATIO) as usize;
    let used: usize = epoch.iter().map(estimate_message_tokens).sum();
    used >= trigger
}

/// Split the active epoch into `(to_summarize, preserved_tail)` using a ratio-clamped tail:
/// `clamp(15% of window, 4k, 25% of window)` and never exceeding 50% of current epoch tokens.
pub fn split_for_compaction(
    messages: &[ChatMessage],
    context_window: Option<u64>,
) -> Option<(Vec<ChatMessage>, Vec<ChatMessage>)> {
    let epoch = active_epoch(messages);
    if epoch.len() < 4 {
        return None;
    }
    let window = effective_window(context_window);
    let total_tokens: usize = epoch.iter().map(estimate_message_tokens).sum();
    let tail_budget = ((window as f64 * TAIL_RATIO) as usize)
        .clamp(MIN_TAIL_TOKENS, window / 4)
        .min((total_tokens / 2).max(MIN_TAIL_TOKENS));

    let mut kept_tokens = 0usize;
    let mut split_idx = epoch.len();
    while split_idx > 2 {
        let next_idx = split_idx - 1;
        let cost = estimate_message_tokens(&epoch[next_idx]);
        if kept_tokens > 0 && kept_tokens + cost > tail_budget {
            break;
        }
        kept_tokens += cost;
        split_idx = next_idx;
    }
    // Align split backward to the nearest User message boundary so a User -> Assistant turn
    // pair is never split in half.
    while split_idx > 2 && epoch[split_idx].role != MessageRole::User {
        split_idx -= 1;
    }
    if split_idx < 2 || split_idx >= epoch.len() {
        return None;
    }
    Some((epoch[..split_idx].to_vec(), epoch[split_idx..].to_vec()))
}

/// Build an 8-section structured engineering compaction prompt.
pub fn build_compaction_prompt(to_summarize: &[ChatMessage]) -> String {
    let transcript = render_transcript(to_summarize, 48_000);
    format!(
        "Summarize the engineering conversation below into a crisp, high-signal continuation checkpoint \
         using EXACTLY these 8 short sections:\n\
         1. User Goal & Constraints\n\
         2. Active Task & Plan State\n\
         3. Architecture & Key Decisions\n\
         4. Files Modified / Inspected (exact paths)\n\
         5. Commands, Builds & Test Results\n\
         6. Open Errors & Blockers\n\
         7. Pending Next Steps\n\
         8. Important Identifiers, URLs & Commands\n\n\
         Preserve exact file paths, symbol names, error messages, and decisions. Do not invent facts.\n\n\
         --- CONVERSATION ---\n{transcript}"
    )
}

/// Build a focused `/handoff` prompt for carrying context cleanly into a brand-new thread.
pub fn build_handoff_prompt(messages: &[ChatMessage], goal: Option<&str>) -> String {
    let epoch = active_epoch(messages);
    let transcript = render_transcript(&epoch, 56_000);
    let goal_line = goal
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(|g| format!("Target goal for the new thread: {g}\n\n"))
        .unwrap_or_default();
    format!(
        "Prepare a concise thread handoff brief for a fresh engineering thread.\n\
         {goal_line}\
         Include: (1) Current state & completed work, (2) Key files & exact paths touched, \
         (3) Decisions/constraints established, (4) Exact next steps to execute first.\n\n\
         --- SOURCE THREAD ---\n{transcript}"
    )
}

/// Deterministic offline fallback compaction/handoff summary when no LLM summarization is run.
pub fn deterministic_fallback_summary(messages: &[ChatMessage], goal: Option<&str>) -> String {
    let epoch = active_epoch(messages);
    let mut user_points = Vec::new();
    let mut files_touched = Vec::new();
    let mut last_assistant = String::new();

    for m in &epoch {
        match m.role {
            MessageRole::User => {
                let first = m.text.lines().next().unwrap_or("").trim();
                if !first.is_empty() {
                    user_points.push(crate::truncate(first, 180));
                }
            }
            MessageRole::Assistant => {
                for step in &m.tool_steps {
                    if !step.summary.trim().is_empty() && !files_touched.contains(&step.summary) {
                        files_touched.push(step.summary.clone());
                    }
                }
                if !m.text.trim().is_empty() {
                    last_assistant = crate::truncate(m.text.trim(), 900);
                }
            }
            MessageRole::System => {}
        }
    }

    let mut out = String::from("## Thread Context Summary\n\n");
    if let Some(g) = goal.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str(&format!("**Handoff Goal:** {g}\n\n"));
    }
    if !user_points.is_empty() {
        out.push_str("### User Requests\n");
        for p in user_points.iter().take(10) {
            out.push_str(&format!("- {p}\n"));
        }
        out.push('\n');
    }
    if !files_touched.is_empty() {
        out.push_str("### Tool Activity & Touched Files\n");
        for f in files_touched.iter().take(20) {
            out.push_str(&format!("- {f}\n"));
        }
        out.push('\n');
    }
    if !last_assistant.is_empty() {
        out.push_str("### Latest Progress\n");
        out.push_str(&last_assistant);
        out.push('\n');
    }
    out
}

fn render_transcript(messages: &[ChatMessage], max_chars: usize) -> String {
    let mut out = String::new();
    for m in messages {
        let who = match m.role {
            MessageRole::User => "User",
            MessageRole::Assistant => "Assistant",
            MessageRole::System => "System",
        };
        let piece = format!("[{who}]\n{}\n\n", crate::truncate(m.text.trim(), 4000));
        if out.len() + piece.len() > max_chars {
            out.push_str("...[earlier transcript truncated]\n");
            break;
        }
        out.push_str(&piece);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use star_protocol::TurnMode;

    fn mk(role: MessageRole, text: &str, is_compaction: bool) -> ChatMessage {
        ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            thread_id: "t1".into(),
            run_id: None,
            role,
            text: text.into(),
            reasoning: None,
            reasoning_ms: None,
            tool_steps: vec![],
            model_label: None,
            input_tokens: None,
            output_tokens: None,
            cost_usd: None,
            duration_ms: None,
            tokens_per_sec: None,
            attachments: vec![],
            parent_id: None,
            turn_mode: TurnMode::Normal,
            is_compaction,
            created_at: String::new(),
        }
    }

    #[test]
    fn active_epoch_slices_from_latest_compaction() {
        let msgs = vec![
            mk(MessageRole::User, "old 1", false),
            mk(MessageRole::Assistant, "old 2", false),
            mk(MessageRole::System, "summary", true),
            mk(MessageRole::User, "new 1", false),
        ];
        let epoch = active_epoch(&msgs);
        assert_eq!(epoch.len(), 2);
        assert!(epoch[0].is_compaction);
        assert_eq!(epoch[1].text, "new 1");
    }

    #[test]
    fn compaction_trigger_and_ratio_clamped_tail_split() {
        let big = "a".repeat(12_000); // ~3000 tokens each
        let mut msgs = Vec::new();
        for i in 0..8 {
            msgs.push(mk(MessageRole::User, &format!("u{i} {big}"), false));
            msgs.push(mk(MessageRole::Assistant, &format!("a{i} {big}"), false));
        }
        // 16 msgs * ~3000 = ~48k tokens -> exceeds 80% of 32k window (25.6k)
        assert!(needs_compaction(&msgs, Some(32_000)));
        let (old, tail) = split_for_compaction(&msgs, Some(32_000)).unwrap();
        assert!(!old.is_empty());
        assert!(!tail.is_empty());
        assert_eq!(old.len() + tail.len(), msgs.len());
        assert_eq!(tail[0].role, MessageRole::User);
    }
}
