//! Native agent loop over the Google Gemini API (`streamGenerateContent?alt=sse`), with
//! thought summaries and function calling.

use anyhow::{Result, anyhow, bail};
use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use star_protocol::{MessageAttachment, MessageRole};

use crate::sse::SseParser;
use crate::stuck_detector::{StuckDetector, StuckVerdict};
use crate::tools::{execute_tool_batch, tool_specs_for};
use crate::{AgentEvent, Effort, TurnCtx, api_error_message, system_prompt};

const MAX_STEPS: usize = 40;

#[derive(Debug, Default)]
pub(crate) struct StreamAcc {
    /// Raw parts of the model turn (merged where safe), to be sent back verbatim.
    pub parts: Vec<Value>,
    /// (id, name, args) of function calls.
    pub calls: Vec<(Option<String>, String, Value)>,
    pub finish_reason: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Delta {
    Text(String),
    Thought(String),
}

fn is_plain_text(p: &Map<String, Value>) -> bool {
    p.keys().all(|k| k == "text" || k == "thought") && p.get("text").is_some_and(Value::is_string)
}

impl StreamAcc {
    pub fn apply(&mut self, data: &str) -> Result<Vec<Delta>> {
        let data = data.trim();
        if data.is_empty() {
            return Ok(vec![]);
        }
        let v: Value = serde_json::from_str(data).map_err(|e| anyhow!("invalid stream chunk ({e}): {data}"))?;
        if let Some(err) = v.get("error") {
            let msg = err.get("message").and_then(Value::as_str).unwrap_or("unknown error");
            bail!("Gemini error: {msg}");
        }
        if let Some(reason) = v.pointer("/promptFeedback/blockReason").and_then(Value::as_str) {
            bail!("Gemini blocked the prompt: {reason}");
        }
        if let Some(u) = v.get("usageMetadata") {
            if let Some(p) = u.get("promptTokenCount").and_then(Value::as_u64) {
                self.prompt_tokens = Some(p);
            }
            let out = u.get("candidatesTokenCount").and_then(Value::as_u64).unwrap_or(0)
                + u.get("thoughtsTokenCount").and_then(Value::as_u64).unwrap_or(0);
            if out > 0 {
                self.output_tokens = Some(out);
            }
        }
        let mut out = Vec::new();
        let Some(cand) = v.pointer("/candidates/0") else { return Ok(out) };
        if let Some(fr) = cand.get("finishReason").and_then(Value::as_str) {
            self.finish_reason = Some(fr.to_string());
        }
        let parts = cand.pointer("/content/parts").and_then(Value::as_array).cloned().unwrap_or_default();
        for part in parts {
            let Some(obj) = part.as_object() else { continue };
            let thought = obj.get("thought").and_then(Value::as_bool).unwrap_or(false);
            if let Some(fc) = obj.get("functionCall") {
                let name = fc.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let id = fc.get("id").and_then(Value::as_str).map(str::to_string);
                let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                self.calls.push((id, name, args));
                self.parts.push(part.clone());
                continue;
            }
            if let Some(text) = obj.get("text").and_then(Value::as_str) {
                if !text.is_empty() {
                    out.push(if thought { Delta::Thought(text.to_string()) } else { Delta::Text(text.to_string()) });
                }
                // Merge consecutive plain text parts of the same kind to keep history small.
                if is_plain_text(obj) {
                    if let Some(last) = self.parts.last_mut().and_then(Value::as_object_mut) {
                        let last_thought = last.get("thought").and_then(Value::as_bool).unwrap_or(false);
                        if is_plain_text(last) && last_thought == thought {
                            let merged =
                                format!("{}{}", last.get("text").and_then(Value::as_str).unwrap_or(""), text);
                            last.insert("text".into(), Value::String(merged));
                            continue;
                        }
                    }
                }
            }
            self.parts.push(part.clone());
        }
        Ok(out)
    }
}

pub(crate) fn initial_contents_multimodal(
    conv: Vec<(MessageRole, String, Vec<MessageAttachment>)>,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for (role, text, attachments) in conv {
        let role = match role {
            MessageRole::User => "user",
            MessageRole::Assistant => "model",
            MessageRole::System => continue,
        };
        if out.is_empty() && role == "model" {
            continue;
        }
        let mut parts = Vec::new();
        if role == "user" {
            for att in attachments {
                if let MessageAttachment::Image { mime_type, data_base64, .. } = att {
                    parts.push(json!({
                        "inlineData": {
                            "mimeType": mime_type,
                            "data": data_base64
                        }
                    }));
                }
            }
        }
        if !text.is_empty() {
            parts.push(json!({"text": text}));
        }
        if parts.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut() {
            if last["role"] == role {
                last["parts"].as_array_mut().unwrap().extend(parts);
                continue;
            }
        }
        out.push(json!({"role": role, "parts": parts}));
    }
    out
}

#[cfg(test)]
pub(crate) fn initial_contents(conv: Vec<(MessageRole, String)>) -> Vec<Value> {
    initial_contents_multimodal(conv.into_iter().map(|(r, t)| (r, t, vec![])).collect())
}

pub(crate) fn stream_url(base: &str, model: &str) -> String {
    let base = base.trim_end_matches('/');
    let base = base.strip_suffix("/v1beta").unwrap_or(base);
    let model = model.strip_prefix("models/").unwrap_or(model);
    format!("{base}/v1beta/models/{model}:streamGenerateContent")
}

fn thinking_config(ctx: &TurnCtx) -> Option<Value> {
    let id = ctx.req.model_id.to_ascii_lowercase();
    let thinking_model = match ctx.model_descriptor() {
        Some(m) if !m.effort_levels.is_empty() => true,
        _ => id.contains("2.5") || id.contains("gemini-3") || id.contains("thinking"),
    };
    if !thinking_model {
        return None;
    }
    let mut cfg = json!({"includeThoughts": true});
    if let Some(e) = ctx.effort() {
        let budget = match e {
            Effort::Low => 1024,
            Effort::Medium => 8192,
            Effort::High => 16384,
            Effort::Max => 24576,
        };
        cfg["thinkingBudget"] = json!(budget);
    }
    Some(cfg)
}

pub(crate) async fn run(ctx: &TurnCtx) -> Result<()> {
    let key = ctx.api_key().ok_or_else(|| anyhow!("Gemini API key is not set for '{}'", ctx.req.provider.name))?;
    let base = ctx.base_url().unwrap_or_else(|| "https://generativelanguage.googleapis.com".into());
    let url = stream_url(&base, &ctx.req.model_id);
    let mut contents = initial_contents_multimodal(ctx.conversation_multimodal());
    let decls: Vec<Value> = tool_specs_for(ctx)
        .into_iter()
        .map(|t| json!({"name": t.name, "description": t.description, "parameters": t.parameters}))
        .collect();
    let thinking = thinking_config(ctx);
    let mut stuck = StuckDetector::new(MAX_STEPS);
    let (mut in_tok, mut out_tok) = (0u64, 0u64);

    for step in 0..MAX_STEPS {
        if ctx.is_cancelled() {
            break;
        }
        if let StuckVerdict::Abort(reason) = stuck.record_step_boundary() {
            ctx.emit(AgentEvent::TextDelta(format!("\n\n[{reason}]")));
            break;
        }
        let mut body = json!({
            "contents": contents,
            "systemInstruction": {"parts": [{"text": system_prompt(ctx)}]},
        });
        if !decls.is_empty() {
            body["tools"] = json!([{"functionDeclarations": decls}]);
        }
        if let Some(t) = &thinking {
            body["generationConfig"] = json!({"thinkingConfig": t});
        }
        let mut rb = ctx.http.post(&url).query(&[("alt", "sse"), ("key", key.as_str())]).json(&body);
        for (k, v) in &ctx.req.provider.headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        let resp = tokio::select! {
            biased;
            _ = ctx.cancelled() => return Ok(()),
            r = rb.send() => r.map_err(|e| anyhow!("request to Gemini failed: {}", redact_key(&e.to_string(), &key)))?,
        };
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("Gemini returned HTTP {}: {}", status.as_u16(), api_error_message(&text));
        }
        let mut acc = StreamAcc::default();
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
            let chunk = chunk.map_err(|e| anyhow!("stream error: {}", redact_key(&e.to_string(), &key)))?;
            for ev in parser.push(&chunk) {
                emit(ctx, acc.apply(&ev.data)?);
            }
        }
        if !cancelled {
            for ev in parser.finish() {
                emit(ctx, acc.apply(&ev.data)?);
            }
        }
        in_tok += acc.prompt_tokens.unwrap_or(0);
        out_tok += acc.output_tokens.unwrap_or(0);
        ctx.emit(AgentEvent::Usage { input_tokens: Some(in_tok), output_tokens: Some(out_tok), cost_usd: None });
        if cancelled {
            break;
        }
        if acc.calls.is_empty() {
            match acc.finish_reason.as_deref() {
                Some("MAX_TOKENS") => ctx.emit(AgentEvent::TextDelta("\n\n[stopped: output token limit reached]".into())),
                Some(r @ ("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT")) if acc.parts.is_empty() => {
                    bail!("Gemini stopped the response: {r}")
                }
                _ => {}
            }
            break;
        }
        contents.push(json!({"role": "model", "parts": acc.parts}));
        let batch: Vec<(String, String, Value)> = acc
            .calls
            .iter()
            .enumerate()
            .map(|(i, (id, name, args))| {
                let call_id = id
                    .clone()
                    .unwrap_or_else(|| format!("gemini-{step}-{i}-{}", uuid::Uuid::new_v4().simple()));
                (call_id, name.clone(), args.clone())
            })
            .collect();
        let outcomes = execute_tool_batch(ctx, &batch).await;
        let mut responses = Vec::new();
        let mut stuck_hint: Option<String> = None;
        let mut stuck_abort: Option<String> = None;
        for ((id, name, args), outcome) in acc.calls.iter().zip(outcomes.into_iter()) {
            let args_s = args.to_string();
            match stuck.record_tool_outcome(name, &args_s, &outcome.output, outcome.is_error) {
                StuckVerdict::Warn(h) => stuck_hint = Some(h),
                StuckVerdict::Abort(r) => stuck_abort = Some(r),
                StuckVerdict::Ok => {}
            }
            let key_name = if outcome.is_error { "error" } else { "output" };
            let mut fr = json!({"name": name, "response": {key_name: outcome.output}});
            if let Some(id) = id {
                fr["id"] = json!(id);
            }
            responses.push(json!({"functionResponse": fr}));
        }
        if let Some(hint) = stuck_hint {
            responses.push(json!({"text": hint}));
        }
        contents.push(json!({"role": "user", "parts": responses}));
        if let Some(reason) = stuck_abort {
            ctx.emit(AgentEvent::TextDelta(format!("\n\n[{reason}]")));
            break;
        }
    }
    Ok(())
}

fn redact_key(s: &str, key: &str) -> String {
    if key.is_empty() { s.to_string() } else { s.replace(key, "***") }
}

fn emit(ctx: &TurnCtx, deltas: Vec<Delta>) {
    for d in deltas {
        ctx.emit(match d {
            Delta::Text(t) => AgentEvent::TextDelta(t),
            Delta::Thought(t) => AgentEvent::ReasoningDelta(t),
        });
    }
}
