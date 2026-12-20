//! Native agent loop over the Anthropic Messages API (SSE streaming, extended thinking,
//! tool use).

use anyhow::{Result, anyhow, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};
use star_protocol::{MessageAttachment, MessageRole};

use crate::sse::SseParser;
use crate::stuck_detector::{StuckDetector, StuckVerdict};
use crate::tools::{execute_tool_batch, parse_tool_args, tool_specs_for};
use crate::{AgentEvent, Effort, TurnCtx, api_error_message, system_prompt};

const MAX_STEPS: usize = 40;
const API_VERSION: &str = "2023-06-01";

#[derive(Debug, Clone)]
pub(crate) enum Block {
    Text(String),
    Thinking { thinking: String, signature: String },
    RedactedThinking(String),
    ToolUse { id: String, name: String, input_json: String },
    Other(Value),
}

/// Accumulated state for one streamed message.
#[derive(Debug, Default)]
pub(crate) struct MessageAcc {
    pub blocks: Vec<(u64, Block)>,
    pub stop_reason: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub stopped: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Delta {
    Text(String),
    Thinking(String),
}

impl MessageAcc {
    fn block_mut(&mut self, index: u64) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|(i, _)| *i == index).map(|(_, b)| b)
    }

    /// Apply one SSE event payload (`data:` JSON). The `type` field is authoritative.
    pub fn apply(&mut self, data: &str) -> Result<Vec<Delta>> {
        let data = data.trim();
        if data.is_empty() {
            return Ok(vec![]);
        }
        let v: Value = serde_json::from_str(data).map_err(|e| anyhow!("invalid stream event ({e}): {data}"))?;
        let mut out = Vec::new();
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                if let Some(u) = v.pointer("/message/usage") {
                    let input = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
                        .iter()
                        .filter_map(|k| u.get(*k).and_then(Value::as_u64))
                        .sum::<u64>();
                    self.input_tokens = Some(input);
                    if let Some(o) = u.get("output_tokens").and_then(Value::as_u64) {
                        self.output_tokens = Some(o);
                    }
                }
            }
            "content_block_start" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(self.blocks.len() as u64);
                let cb = v.get("content_block").cloned().unwrap_or(Value::Null);
                let block = match cb.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text" => {
                        let t = cb.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                        if !t.is_empty() {
                            out.push(Delta::Text(t.clone()));
                        }
                        Block::Text(t)
                    }
                    "thinking" => {
                        let t = cb.get("thinking").and_then(Value::as_str).unwrap_or("").to_string();
                        if !t.is_empty() {
                            out.push(Delta::Thinking(t.clone()));
                        }
                        Block::Thinking {
                            thinking: t,
                            signature: cb.get("signature").and_then(Value::as_str).unwrap_or("").to_string(),
                        }
                    }
                    "redacted_thinking" => {
                        Block::RedactedThinking(cb.get("data").and_then(Value::as_str).unwrap_or("").to_string())
                    }
                    "tool_use" => {
                        let initial = cb.get("input").filter(|i| i.as_object().is_some_and(|o| !o.is_empty()));
                        Block::ToolUse {
                            id: cb.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                            name: cb.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                            input_json: initial.map(|i| i.to_string()).unwrap_or_default(),
                        }
                    }
                    _ => Block::Other(cb),
                };
                self.blocks.push((index, block));
            }
            "content_block_delta" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                let d = v.get("delta").cloned().unwrap_or(Value::Null);
                let s = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                match (d.get("type").and_then(Value::as_str).unwrap_or(""), self.block_mut(index)) {
                    ("text_delta", Some(Block::Text(t))) => {
                        let piece = s("text");
                        t.push_str(&piece);
                        out.push(Delta::Text(piece));
                    }
                    ("text_delta", None) => {
                        let piece = s("text");
                        self.blocks.push((index, Block::Text(piece.clone())));
                        out.push(Delta::Text(piece));
                    }
                    ("thinking_delta", Some(Block::Thinking { thinking, .. })) => {
                        let piece = s("thinking");
                        thinking.push_str(&piece);
                        out.push(Delta::Thinking(piece));
                    }
                    ("thinking_delta", None) => {
                        let piece = s("thinking");
                        self.blocks.push((index, Block::Thinking { thinking: piece.clone(), signature: String::new() }));
                        out.push(Delta::Thinking(piece));
                    }
                    ("signature_delta", Some(Block::Thinking { signature, .. })) => signature.push_str(&s("signature")),
                    ("input_json_delta", Some(Block::ToolUse { input_json, .. })) => {
                        input_json.push_str(&s("partial_json"))
                    }
                    _ => {}
                }
                out.retain(|d| !matches!(d, Delta::Text(t) | Delta::Thinking(t) if t.is_empty()));
            }
            "message_delta" => {
                if let Some(r) = v.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(r.to_string());
                }
                if let Some(o) = v.pointer("/usage/output_tokens").and_then(Value::as_u64) {
                    self.output_tokens = Some(o);
                }
                if let Some(i) = v.pointer("/usage/input_tokens").and_then(Value::as_u64) {
                    if self.input_tokens.unwrap_or(0) == 0 {
                        self.input_tokens = Some(i);
                    }
                }
            }
            "message_stop" => self.stopped = true,
            "error" => {
                let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("unknown error");
                let kind = v.pointer("/error/type").and_then(Value::as_str).unwrap_or("error");
                bail!("Anthropic {kind}: {msg}");
            }
            _ => {} // ping, content_block_stop
        }
        Ok(out)
    }

    /// Content blocks to send back as the assistant turn.
    pub fn assistant_content(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for (_, b) in &self.blocks {
            match b {
                Block::Text(t) if !t.is_empty() => out.push(json!({"type": "text", "text": t})),
                Block::Text(_) => {}
                Block::Thinking { thinking, signature } => {
                    out.push(json!({"type": "thinking", "thinking": thinking, "signature": signature}))
                }
                Block::RedactedThinking(data) => out.push(json!({"type": "redacted_thinking", "data": data})),
                Block::ToolUse { id, name, input_json } => {
                    let input: Value = serde_json::from_str(input_json).unwrap_or_else(|_| json!({}));
                    out.push(json!({"type": "tool_use", "id": id, "name": name, "input": input}))
                }
                Block::Other(v) => out.push(v.clone()),
            }
        }
        out
    }

    pub fn tool_uses(&self) -> Vec<(String, String, String)> {
        self.blocks
            .iter()
            .filter_map(|(_, b)| match b {
                Block::ToolUse { id, name, input_json } => Some((id.clone(), name.clone(), input_json.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn text_ends_with_newline(&self) -> bool {
        self.blocks
            .iter()
            .rev()
            .find_map(|(_, b)| if let Block::Text(t) = b { Some(t.ends_with('\n') || t.is_empty()) } else { None })
            .unwrap_or(true)
    }
}

/// Merge history into alternating user/assistant turns starting with `user`, preserving image blocks.
pub(crate) fn initial_messages_multimodal(
    conv: Vec<(MessageRole, String, Vec<MessageAttachment>)>,
) -> Vec<Value> {
    let mut merged: Vec<(&'static str, Vec<Value>)> = Vec::new();
    for (role, text, attachments) in conv {
        let role = match role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => continue,
        };
        if merged.is_empty() && role == "assistant" {
            continue;
        }
        let mut blocks = Vec::new();
        if role == "user" {
            for att in attachments {
                if let MessageAttachment::Image { mime_type, data_base64, .. } = att {
                    blocks.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": mime_type,
                            "data": data_base64
                        }
                    }));
                }
            }
        }
        if !text.is_empty() {
            blocks.push(json!({"type": "text", "text": text}));
        }
        if blocks.is_empty() {
            continue;
        }
        match merged.last_mut() {
            Some((r, existing)) if *r == role => {
                // Merge adjacent plain text blocks cleanly
                if blocks.len() == 1
                    && existing.len() == 1
                    && existing[0]["type"] == "text"
                    && blocks[0]["type"] == "text"
                {
                    let combined = format!(
                        "{}\n\n{}",
                        existing[0]["text"].as_str().unwrap_or(""),
                        blocks[0]["text"].as_str().unwrap_or("")
                    );
                    existing[0]["text"] = Value::String(combined);
                } else {
                    existing.extend(blocks);
                }
            }
            _ => merged.push((role, blocks)),
        }
    }
    merged
        .into_iter()
        .map(|(r, blocks)| {
            if blocks.len() == 1 && blocks[0]["type"] == "text" {
                json!({"role": r, "content": blocks[0]["text"]})
            } else {
                json!({"role": r, "content": blocks})
            }
        })
        .collect()
}

/// Merge history into alternating user/assistant turns starting with `user`.
#[cfg(test)]
pub(crate) fn initial_messages(conv: Vec<(MessageRole, String)>) -> Vec<Value> {
    initial_messages_multimodal(conv.into_iter().map(|(r, t)| (r, t, vec![])).collect())
}

fn thinking_budget(ctx: &TurnCtx) -> Option<u64> {
    let effort = ctx.effort()?;
    let supported = match ctx.model_descriptor() {
        Some(m) => !m.effort_levels.is_empty(),
        None => {
            let id = ctx.req.model_id.to_ascii_lowercase();
            ["opus-4", "sonnet-4", "haiku-4", "3-7-sonnet", "claude-4"].iter().any(|p| id.contains(p))
        }
    };
    if !supported {
        return None;
    }
    Some(match effort {
        Effort::Low => 2048,
        Effort::Medium => 8000,
        Effort::High => 16000,
        Effort::Max => 24000,
    })
}

pub(crate) fn messages_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") { format!("{base}/messages") } else { format!("{base}/v1/messages") }
}

pub(crate) async fn run(ctx: &TurnCtx) -> Result<()> {
    let key = ctx.api_key().ok_or_else(|| anyhow!("Anthropic API key is not set for '{}'", ctx.req.provider.name))?;
    let base = ctx.base_url().unwrap_or_else(|| "https://api.anthropic.com".into());
    let url = messages_url(&base);
    let mut messages = initial_messages_multimodal(ctx.conversation_multimodal());
    let tools: Vec<Value> = tool_specs_for(ctx)
        .into_iter()
        .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.parameters}))
        .collect();
    let budget = thinking_budget(ctx);
    let mut stuck = StuckDetector::new(MAX_STEPS);
    let (mut in_tok, mut out_tok) = (0u64, 0u64);

    for _ in 0..MAX_STEPS {
        if ctx.is_cancelled() {
            break;
        }
        if let StuckVerdict::Abort(reason) = stuck.record_step_boundary() {
            ctx.emit(AgentEvent::TextDelta(format!("\n\n[{reason}]")));
            break;
        }
        let mut body = json!({
            "model": ctx.req.model_id,
            "max_tokens": if budget.is_some() { 32000 } else { 16000 },
            "system": system_prompt(ctx),
            "messages": messages,
            "stream": true,
        });
        if !tools.is_empty() {
            body["tools"] = json!(tools);
        }
        if let Some(b) = budget {
            body["thinking"] = json!({"type": "enabled", "budget_tokens": b});
        }
        let mut rb = ctx
            .http
            .post(&url)
            .header("x-api-key", &key)
            .header("anthropic-version", API_VERSION)
            .header("Accept", "text/event-stream")
            .json(&body);
        for (k, v) in &ctx.req.provider.headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        let resp = tokio::select! {
            biased;
            _ = ctx.cancelled() => return Ok(()),
            r = rb.send() => r.map_err(|e| anyhow!("request to {url} failed: {e}"))?,
        };
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("Anthropic returned HTTP {}: {}", status.as_u16(), api_error_message(&text));
        }

        let mut acc = MessageAcc::default();
        let mut parser = SseParser::new();
        let mut stream = resp.bytes_stream();
        let mut cancelled = false;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = ctx.cancelled() => { cancelled = true; break; }
                c = stream.next() => c,
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk.map_err(|e| anyhow!("stream error: {e}"))?;
            for ev in parser.push(&chunk) {
                emit(ctx, acc.apply(&ev.data)?);
            }
            if acc.stopped {
                break;
            }
        }
        if !cancelled {
            for ev in parser.finish() {
                emit(ctx, acc.apply(&ev.data)?);
            }
        }
        in_tok += acc.input_tokens.unwrap_or(0);
        out_tok += acc.output_tokens.unwrap_or(0);
        ctx.emit(AgentEvent::Usage { input_tokens: Some(in_tok), output_tokens: Some(out_tok), cost_usd: None });
        if cancelled {
            break;
        }

        let uses = acc.tool_uses();
        if uses.is_empty() {
            if acc.stop_reason.as_deref() == Some("max_tokens") {
                ctx.emit(AgentEvent::TextDelta("\n\n[stopped: output token limit reached]".into()));
            }
            break;
        }
        messages.push(json!({"role": "assistant", "content": acc.assistant_content()}));
        let mut parsed: Vec<(String, String, Value)> = Vec::with_capacity(uses.len());
        let mut errs: Vec<Option<String>> = Vec::with_capacity(uses.len());
        for (id, name, input) in &uses {
            match parse_tool_args(input) {
                Ok(v) => { parsed.push((id.clone(), name.clone(), v)); errs.push(None); }
                Err(e) => { parsed.push((id.clone(), name.clone(), Value::Null)); errs.push(Some(format!("Invalid JSON arguments for {name}: {e}"))); }
            }
        }
        let valid: Vec<(String, String, Value)> = parsed
            .iter()
            .zip(errs.iter())
            .filter_map(|(c, err)| if err.is_none() { Some(c.clone()) } else { None })
            .collect();
        let mut outcomes = execute_tool_batch(ctx, &valid).await.into_iter();
        let mut results = Vec::new();
        let mut stuck_hint: Option<String> = None;
        let mut stuck_abort: Option<String> = None;
        for ((id, name, input_json), err) in uses.into_iter().zip(errs.into_iter()) {
            if ctx.is_cancelled() {
                return Ok(());
            }
            let (is_error, output) = match err {
                Some(msg) => (true, msg),
                None => {
                    let o = outcomes.next().unwrap_or_else(|| crate::tools::ToolOutcome {
                        output: "Cancelled".into(),
                        is_error: true,
                    });
                    (o.is_error, o.output)
                }
            };
            match stuck.record_tool_outcome(&name, &input_json, &output, is_error) {
                StuckVerdict::Warn(h) => stuck_hint = Some(h),
                StuckVerdict::Abort(r) => stuck_abort = Some(r),
                StuckVerdict::Ok => {}
            }
            results.push(json!({
                "type": "tool_result",
                "tool_use_id": id,
                "content": output,
                "is_error": is_error,
            }));
        }
        if let Some(hint) = stuck_hint {
            results.push(json!({"type": "text", "text": hint}));
        }
        messages.push(json!({"role": "user", "content": results}));
        if let Some(reason) = stuck_abort {
            ctx.emit(AgentEvent::TextDelta(format!("\n\n[{reason}]")));
            break;
        }
        if !acc.text_ends_with_newline() {
            ctx.emit(AgentEvent::TextDelta("\n\n".into()));
        }
    }
    Ok(())
}

fn emit(ctx: &TurnCtx, deltas: Vec<Delta>) {
    for d in deltas {
        ctx.emit(match d {
            Delta::Text(t) => AgentEvent::TextDelta(t),
            Delta::Thinking(t) => AgentEvent::ReasoningDelta(t),
        });
    }
}
