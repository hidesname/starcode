//! Live parser for Antigravity CLI (`agy`) subagent JSONL transcripts.
//!
//! When `agy --output-format stream-json` invokes a background subagent via `invoke_subagent`,
//! the CLI stdout event omits the subagent's parameters and live steps. However, `agy` writes
//! structured NDJSON transcripts for both the parent conversation and every spawned subagent
//! under `<HOME>/.gemini/antigravity-cli/brain/<conversation_id>/.system_generated/logs/transcript.jsonl`.
//! This module resolves and parses those local transcripts safely so Star Code can display
//! real subagent role names, live status, thinking, tool calls, and full conversations.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use star_protocol::{SubagentChatEntry, SubagentStepMeta, ToolStep, ToolStepStatus};

use crate::cli::input_summary;
use crate::truncate;

const MAX_ENTRY_OUTPUT: usize = 12_000;
const MAX_ENTRY_TEXT: usize = 16_000;

#[derive(Debug, Clone)]
pub struct AgyParentSubagentInfo {
    pub role: String,
    pub agent_type: String,
    pub prompt: String,
    pub model: Option<String>,
    pub child_conversation_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSubagentTranscript {
    pub conversation_id: String,
    pub entries: Vec<SubagentChatEntry>,
    pub child_steps: Vec<String>,
    pub tool_count: u32,
    pub current_action: Option<String>,
    pub final_report: Option<String>,
    pub model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub is_done: bool,
    pub is_failed: bool,
    pub duration_ms: Option<u64>,
}

/// Strictly validate a conversation ID before joining it into a filesystem path.
pub fn is_valid_conversation_id(id: &str) -> bool {
    let t = id.trim();
    (8..=80).contains(&t.len())
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// Locate the local `transcript.jsonl` for an Antigravity CLI conversation ID.
pub fn find_agy_transcript_path(conversation_id: &str) -> Option<PathBuf> {
    if !is_valid_conversation_id(conversation_id) {
        return None;
    }
    let home = home_dir()?;
    let rel = PathBuf::from("brain")
        .join(conversation_id.trim())
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    for root in [
        home.join(".gemini").join("antigravity-cli"),
        home.join(".gemini").join("antigravity"),
    ] {
        let candidate = root.join(&rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    // Also check isolated secondary Antigravity CLI profiles under ~/.star-code/cli-profiles/*
    if let Some(profiles_root) = crate::auth::cli_profiles_root() {
        if let Ok(entries) = std::fs::read_dir(profiles_root) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("antigravity-cli").join(&rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Unwrap values that `agy` stores as double-encoded JSON strings (e.g. `"\"Space News Researcher\""`).
pub fn unquote_agy_arg(val: &Value) -> Option<String> {
    match val {
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
                if let Ok(inner) = serde_json::from_str::<String>(trimmed) {
                    let t = inner.trim();
                    return if t.is_empty() { None } else { Some(t.to_string()) };
                }
            }
            Some(trimmed.to_string())
        }
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn clean_args_map(args: &Value) -> Value {
    let Some(obj) = args.as_object() else {
        return args.clone();
    };
    let mut out = serde_json::Map::new();
    for (k, v) in obj {
        if let Some(unq) = unquote_agy_arg(v) {
            out.insert(k.clone(), Value::String(unq));
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

fn strip_created_completed_header(raw: &str) -> String {
    let mut lines = raw.lines().peekable();
    while let Some(line) = lines.peek() {
        let t = line.trim();
        if t.starts_with("Created At:") || t.starts_with("Completed At:") {
            lines.next();
        } else {
            break;
        }
    }
    lines.collect::<Vec<_>>().join("\n").trim().to_string()
}

fn extract_child_conv_id(content: &str) -> Option<String> {
    if let Some(start) = content.find('{') {
        if let Some(end) = content.rfind('}') {
            if end > start {
                if let Ok(v) = serde_json::from_str::<Value>(&content[start..=end]) {
                    if let Some(id) = v
                        .get("conversationId")
                        .or_else(|| v.get("conversation_id"))
                        .and_then(Value::as_str)
                        .filter(|s| is_valid_conversation_id(s))
                    {
                        return Some(id.to_string());
                    }
                }
            }
        }
    }
    // Fallback regex-free scan for `"conversationId": "<id>"`
    let needle = "\"conversationId\"";
    if let Some(pos) = content.find(needle) {
        let rest = &content[pos + needle.len()..];
        if let Some(colon) = rest.find(':') {
            let after = rest[colon + 1..].trim_start();
            if let Some(q) = after.strip_prefix('"') {
                if let Some(end_q) = q.find('"') {
                    let cand = &q[..end_q];
                    if is_valid_conversation_id(cand) {
                        return Some(cand.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Extract clean delegated prompt text from step 0's `<SYSTEM_MESSAGE>` wrapper.
fn extract_prompt_from_system_message(raw: &str) -> String {
    let body = if let Some(start) = raw.find("<SYSTEM_MESSAGE>") {
        let after = &raw[start + "<SYSTEM_MESSAGE>".len()..];
        let end = after.find("</SYSTEM_MESSAGE>").unwrap_or(after.len());
        after[..end].trim()
    } else {
        raw.trim()
    };
    if let Some(idx) = body.find("content=") {
        return body[idx + "content=".len()..].trim().to_string();
    }
    body.to_string()
}

/// Inspect the parent conversation's `transcript.jsonl` to resolve the exact `Role`, `TypeName`,
/// `Prompt`, `Model`, and child `conversationId` for an `invoke_subagent` step at `step_index`.
pub fn read_agy_parent_subagent(parent_conv_id: &str, step_index: u64) -> Option<AgyParentSubagentInfo> {
    let path = find_agy_transcript_path(parent_conv_id)?;
    let raw = std::fs::read_to_string(&path).ok()?;
    parse_agy_parent_subagent_str(&raw, step_index)
}

pub fn parse_agy_parent_subagent_str(raw: &str, step_index: u64) -> Option<AgyParentSubagentInfo> {
    let mut records: Vec<Value> = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(t) {
                records.push(v);
            }
        }
    }

    // 1. Find the child conversationId from the matching GENERIC step at `step_index`.
    let child_conversation_id = records
        .iter()
        .find(|r| r.get("step_index").and_then(Value::as_u64) == Some(step_index))
        .and_then(|r| r.get("content").and_then(Value::as_str))
        .and_then(extract_child_conv_id);

    // 2. Find the nearest preceding PLANNER_RESPONSE that issued tool calls, then map
    //    `offset = step_index - planner_step_index - 1` into its `tool_calls` array.
    let mut best_call: Option<&Value> = None;
    let mut best_planner_idx: Option<u64> = None;
    for r in &records {
        if r.get("type").and_then(Value::as_str) != Some("PLANNER_RESPONSE") {
            continue;
        }
        let Some(p_idx) = r.get("step_index").and_then(Value::as_u64) else {
            continue;
        };
        if p_idx >= step_index {
            continue;
        }
        let Some(tcs) = r.get("tool_calls").and_then(Value::as_array) else {
            continue;
        };
        let offset = (step_index - p_idx - 1) as usize;
        if offset < tcs.len() {
            if best_planner_idx.is_none_or(|prev| p_idx > prev) {
                let candidate = &tcs[offset];
                let name = candidate.get("name").and_then(Value::as_str).unwrap_or("");
                if name.to_ascii_lowercase().contains("subagent") {
                    best_planner_idx = Some(p_idx);
                    best_call = Some(candidate);
                }
            }
        }
    }

    let (role, agent_type, prompt, model) = if let Some(tc) = best_call {
        let args = tc.get("args").unwrap_or(&Value::Null);
        let pick = |keys: &[&str]| -> Option<String> {
            keys.iter()
                .find_map(|k| args.get(*k).and_then(unquote_agy_arg))
        };
        let role = pick(&["Role", "role", "title", "Title", "name"]).unwrap_or_else(|| "Subagent".into());
        let agent_type = pick(&["TypeName", "typeName", "mode", "agent_type"]).unwrap_or_else(|| "research".into());
        let prompt = pick(&["Prompt", "prompt", "task"]).unwrap_or_default();
        let model = pick(&["Model", "model"]).filter(|m| !m.eq_ignore_ascii_case("inherit"));
        (role, agent_type, prompt, model)
    } else if child_conversation_id.is_some() {
        ("Subagent".into(), "research".into(), String::new(), None)
    } else {
        return None;
    };

    Some(AgyParentSubagentInfo {
        role,
        agent_type,
        prompt,
        model,
        child_conversation_id,
    })
}

/// Read and parse a subagent's live `transcript.jsonl` by its Antigravity conversation ID.
pub fn read_agy_child_transcript(child_conv_id: &str) -> Option<ParsedSubagentTranscript> {
    let path = find_agy_transcript_path(child_conv_id)?;
    read_agy_child_transcript_path(&path, child_conv_id)
}

pub fn read_agy_child_transcript_path(path: &Path, child_conv_id: &str) -> Option<ParsedSubagentTranscript> {
    let raw = std::fs::read_to_string(path).ok()?;
    Some(parse_agy_child_transcript_str(child_conv_id, &raw))
}

pub fn parse_agy_child_transcript_str(child_conv_id: &str, raw: &str) -> ParsedSubagentTranscript {
    let mut entries: Vec<SubagentChatEntry> = Vec::new();
    let mut child_steps: Vec<String> = Vec::new();
    let mut tool_count: u32 = 0;
    let mut pending_tool_indices: Vec<usize> = Vec::new();
    let mut model: Option<String> = None;
    let mut total_in: u64 = 0;
    let mut total_out: u64 = 0;
    let mut saw_tokens = false;
    let mut final_report: Option<String> = None;
    let mut sent_report = false;
    let mut last_planner_done_without_tools = false;
    let mut is_failed = false;
    let mut first_ts: Option<chrono::DateTime<chrono::Utc>> = None;
    let mut last_ts: Option<chrono::DateTime<chrono::Utc>> = None;

    for line in raw.lines() {
        let t = line.trim();
        if !t.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(t) else {
            continue;
        };
        let step_idx = v.get("step_index").and_then(Value::as_u64).unwrap_or(0);
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        let status_str = v.get("status").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
        let created_at = v.get("created_at").and_then(Value::as_str).map(str::to_string);
        if let Some(ref ts) = created_at {
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts) {
                let utc = dt.with_timezone(&chrono::Utc);
                if first_ts.is_none() {
                    first_ts = Some(utc);
                }
                last_ts = Some(utc);
            }
        }
        if matches!(status_str.as_str(), "ERROR" | "FAILED") {
            is_failed = true;
        }

        match ty {
            "SYSTEM_MESSAGE" | "USER_INPUT" => {
                if let Some(content) = v.get("content").and_then(Value::as_str) {
                    let clean = if ty == "SYSTEM_MESSAGE" {
                        extract_prompt_from_system_message(content)
                    } else {
                        content.trim().to_string()
                    };
                    if !clean.is_empty() {
                        entries.push(SubagentChatEntry {
                            kind: "prompt".into(),
                            title: if step_idx == 0 { "Task".into() } else { "Message from parent".into() },
                            text: truncate(&clean, MAX_ENTRY_TEXT),
                            status: None,
                            input: None,
                            output: None,
                            timestamp: created_at,
                        });
                    }
                }
            }
            "PLANNER_RESPONSE" => {
                if let Some(m) = v.get("model").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    model = Some(m.to_string());
                }
                if let Some(i) = v.get("input_tokens").and_then(Value::as_u64) {
                    total_in += i;
                    saw_tokens = true;
                }
                if let Some(o) = v.get("output_tokens").and_then(Value::as_u64) {
                    total_out += o;
                    saw_tokens = true;
                }
                if let Some(thinking) = v.get("thinking").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    entries.push(SubagentChatEntry {
                        kind: "thinking".into(),
                        title: "Thinking".into(),
                        text: truncate(thinking, MAX_ENTRY_TEXT),
                        status: None,
                        input: None,
                        output: None,
                        timestamp: created_at.clone(),
                    });
                }

                let tcs = v.get("tool_calls").and_then(Value::as_array).cloned().unwrap_or_default();
                for tc in &tcs {
                    let name = tc.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
                    let raw_args = tc.get("args").unwrap_or(&Value::Null);
                    let cleaned_args = clean_args_map(raw_args);
                    if name.eq_ignore_ascii_case("send_message") {
                        let msg = cleaned_args
                            .get("Message")
                            .or_else(|| cleaned_args.get("message"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if !msg.is_empty() {
                            final_report = Some(truncate(&msg, MAX_ENTRY_TEXT));
                            sent_report = true;
                            entries.push(SubagentChatEntry {
                                kind: "message".into(),
                                title: "Report to parent".into(),
                                text: truncate(&msg, MAX_ENTRY_TEXT),
                                status: Some("completed".into()),
                                input: None,
                                output: None,
                                timestamp: created_at.clone(),
                            });
                        }
                        // Consume the matching GENERIC acknowledgement step cleanly without turning it into a tool entry.
                        pending_tool_indices.push(usize::MAX);
                    } else {
                        let summary = input_summary(&name, &cleaned_args);
                        tool_count += 1;
                        if child_steps.len() < 32 {
                            child_steps.push(truncate(&summary, 140));
                        }
                        let pretty_in = serde_json::to_string_pretty(&cleaned_args).ok();
                        let idx = entries.len();
                        entries.push(SubagentChatEntry {
                            kind: "tool".into(),
                            title: name,
                            text: summary,
                            status: Some("running".into()),
                            input: pretty_in.map(|s| truncate(&s, 4000)),
                            output: None,
                            timestamp: created_at.clone(),
                        });
                        pending_tool_indices.push(idx);
                    }
                }

                let content = v.get("content").and_then(Value::as_str).map(str::trim).unwrap_or("");
                if !content.is_empty() {
                    entries.push(SubagentChatEntry {
                        kind: "message".into(),
                        title: "Assistant".into(),
                        text: truncate(content, MAX_ENTRY_TEXT),
                        status: Some("completed".into()),
                        input: None,
                        output: None,
                        timestamp: created_at,
                    });
                    if final_report.is_none() && tcs.is_empty() {
                        final_report = Some(truncate(content, MAX_ENTRY_TEXT));
                    }
                }

                last_planner_done_without_tools = status_str == "DONE" && tcs.is_empty() && !content.is_empty();
            }
            "GENERIC" => {
                let raw_content = v.get("content").and_then(Value::as_str).unwrap_or("");
                let cleaned = strip_created_completed_header(raw_content);
                if !pending_tool_indices.is_empty() {
                    let target = pending_tool_indices.remove(0);
                    if target != usize::MAX {
                        if let Some(entry) = entries.get_mut(target) {
                            let failed_step = matches!(status_str.as_str(), "ERROR" | "FAILED");
                            entry.status = Some(if failed_step { "failed".into() } else { "completed".into() });
                            if !cleaned.is_empty() {
                                entry.output = Some(truncate(&cleaned, MAX_ENTRY_OUTPUT));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let is_done = (sent_report || last_planner_done_without_tools) && pending_tool_indices.is_empty();
    let current_action = if is_done {
        None
    } else {
        entries
            .iter()
            .rev()
            .find(|e| e.kind == "tool" && e.status.as_deref() == Some("running"))
            .map(|e| format!("{}: {}", e.title, truncate(&e.text, 72)))
            .or_else(|| {
                entries
                    .last()
                    .map(|e| match e.kind.as_str() {
                        "thinking" => "Thinking…".into(),
                        "tool" => format!("Reviewing {} result…", e.title),
                        _ => "Working…".into(),
                    })
            })
            .or_else(|| Some("Starting…".into()))
    };

    let duration_ms = match (first_ts, last_ts) {
        (Some(a), Some(b)) if b >= a => Some((b - a).num_milliseconds().max(1) as u64),
        _ => None,
    };

    ParsedSubagentTranscript {
        conversation_id: child_conv_id.to_string(),
        entries,
        child_steps,
        tool_count,
        current_action,
        final_report,
        model,
        input_tokens: saw_tokens.then_some(total_in),
        output_tokens: saw_tokens.then_some(total_out),
        is_done,
        is_failed,
        duration_ms,
    }
}

/// Apply a live `ParsedSubagentTranscript` onto a `ToolStep`, returning `true` if anything visibly changed.
pub fn apply_transcript_to_step(step: &mut ToolStep, parsed: &ParsedSubagentTranscript) -> bool {
    let before = serde_json::to_string(&(&step.status, &step.output, &step.subagent)).unwrap_or_default();

    let meta = step.subagent.get_or_insert_with(|| SubagentStepMeta {
        role: if step.summary.is_empty() { "Subagent".into() } else { step.summary.clone() },
        agent_type: "research".into(),
        ..Default::default()
    });
    meta.conversation_id = Some(parsed.conversation_id.clone());
    meta.tool_count = parsed.tool_count;
    meta.child_steps = parsed.child_steps.clone();
    meta.current_action = parsed.current_action.clone();
    meta.entries = parsed.entries.clone();
    if parsed.model.is_some() && meta.model_label.is_none() {
        meta.model_id = parsed.model.clone();
        meta.model_label = parsed.model.clone();
    }
    if parsed.input_tokens.is_some() {
        meta.input_tokens = parsed.input_tokens;
    }
    if parsed.output_tokens.is_some() {
        meta.output_tokens = parsed.output_tokens;
    }
    if meta.full_prompt.is_none() {
        if let Some(p) = parsed.entries.iter().find(|e| e.kind == "prompt") {
            meta.full_prompt = Some(p.text.clone());
            if meta.prompt_preview.is_empty() {
                meta.prompt_preview = truncate(&p.text.split_whitespace().collect::<Vec<_>>().join(" "), 180);
            }
        }
    }

    if let Some(ref rep) = parsed.final_report {
        step.output = Some(rep.clone());
    }
    if parsed.is_failed {
        step.status = ToolStepStatus::Failed;
    } else if parsed.is_done {
        step.status = ToolStepStatus::Completed;
        if let Some(ms) = parsed.duration_ms {
            step.duration_ms = Some(ms);
        }
    } else {
        step.status = ToolStepStatus::Running;
        step.duration_ms = None;
    }

    let after = serde_json::to_string(&(&step.status, &step.output, &step.subagent)).unwrap_or_default();
    before != after
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_parent_and_child_subagent_transcripts() {
        let parent = r#"
{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"invoke_subagent","args":{"Prompt":"\"Find latest Rust release\"","Role":"\"Rust Release Researcher\"","TypeName":"\"research\""}},{"name":"invoke_subagent","args":{"Prompt":"\"Find TypeScript 7 updates\"","Role":"\"TypeScript Researcher\"","TypeName":"\"research\""}}]}
{"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","content":"Created At: 2026-12-20T04:33:51+01:00\nCreated the following subagent:\n{\n  \"conversationId\": \"11111111-2222-3333-4444-555555555555\"\n}"}
{"step_index":3,"source":"MODEL","type":"GENERIC","status":"DONE","content":"Created At: 2026-12-20T04:33:52+01:00\nCreated the following subagent:\n{\n  \"conversationId\": \"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee\"\n}"}
"#;
        let info = parse_agy_parent_subagent_str(parent, 2).expect("parent info for step 2");
        assert_eq!(info.role, "Rust Release Researcher");
        assert_eq!(info.agent_type, "research");
        assert_eq!(info.prompt, "Find latest Rust release");
        assert_eq!(info.child_conversation_id.as_deref(), Some("11111111-2222-3333-4444-555555555555"));

        let child = r#"
{"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","status":"DONE","created_at":"2026-12-20T03:33:53Z","content":"The following is a <SYSTEM_MESSAGE>...\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-20T03:33:53Z sender=parent priority=HIGH content=Find latest Rust release\n</SYSTEM_MESSAGE>"}
{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-20T03:33:54Z","model":"gemini-4-neon-high","input_tokens":500,"output_tokens":80,"thinking":"Searching Rust blog.","tool_calls":[{"name":"search_web","args":{"query":"\"Rust latest stable release\""}}]}
{"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","created_at":"2026-12-20T03:33:58Z","content":"Created At: 2026-12-20T04:33:58+01:00\nRust 1.92.0 released."}
{"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-20T03:34:01Z","model":"gemini-4-neon-high","input_tokens":900,"output_tokens":120,"tool_calls":[{"name":"send_message","args":{"Message":"\"Rust 1.92.0 is the latest stable release.\"","Recipient":"\"parent\""}}]}
{"step_index":4,"source":"MODEL","type":"GENERIC","status":"DONE","created_at":"2026-12-20T03:34:01Z","content":"Message delivered."}
"#;
        let parsed = parse_agy_child_transcript_str("11111111-2222-3333-4444-555555555555", child);
        assert!(parsed.is_done);
        assert_eq!(parsed.tool_count, 1);
        assert_eq!(parsed.model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(parsed.input_tokens, Some(1400));
        assert_eq!(parsed.output_tokens, Some(200));
        assert_eq!(parsed.final_report.as_deref(), Some("Rust 1.92.0 is the latest stable release."));
        assert_eq!(parsed.entries.len(), 4); // prompt + thinking + tool + send_message report
        assert_eq!(parsed.entries[0].kind, "prompt");
        assert_eq!(parsed.entries[0].text, "Find latest Rust release");
        assert_eq!(parsed.entries[2].kind, "tool");
        assert_eq!(parsed.entries[2].output.as_deref(), Some("Rust 1.92.0 released."));
    }
}
