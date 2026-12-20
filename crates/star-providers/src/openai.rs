//! Native agent loop over any OpenAI-compatible `/chat/completions` endpoint (SSE streaming,
//! reasoning deltas, native tool calls).

use std::collections::BTreeMap;

use anyhow::{Result, anyhow, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};
use star_protocol::{MessageAttachment, MessageRole};

use crate::sse::SseParser;
use crate::stuck_detector::{StuckDetector, StuckVerdict};
use crate::tools::{execute_tool_batch, parse_tool_args, tool_specs_for};
use crate::{AgentEvent, TurnCtx, api_error_message, system_prompt};

const MAX_STEPS: usize = 40;

#[derive(Debug, Default, Clone)]
pub(crate) struct ToolCallAcc {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// Accumulated state of one streamed completion.
#[derive(Debug, Default)]
pub(crate) struct StepAcc {
    pub text: String,
    pub tool_calls: BTreeMap<u64, ToolCallAcc>,
    pub finish_reason: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub done: bool,
}

/// Events produced from one parsed chunk.
#[derive(Debug, PartialEq)]
pub(crate) enum Delta {
    Text(String),
    Reasoning(String),
}

impl StepAcc {
    /// Apply one SSE `data:` payload. Returns visible deltas.
    pub fn apply_data(&mut self, data: &str) -> Result<Vec<Delta>> {
        let data = data.trim();
        if data.is_empty() {
            return Ok(vec![]);
        }
        if data == "[DONE]" {
            self.done = true;
            return Ok(vec![]);
        }
        let v: Value = serde_json::from_str(data).map_err(|e| anyhow!("invalid stream chunk ({e}): {data}"))?;
        self.apply_chunk(&v)
    }

    pub fn apply_chunk(&mut self, v: &Value) -> Result<Vec<Delta>> {
        if let Some(err) = v.get("error") {
            let msg = err.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| err.to_string());
            bail!("provider error: {msg}");
        }
        let mut out = Vec::new();
        if let Some(usage) = v.get("usage").filter(|u| u.is_object()) {
            if let Some(n) = usage.get("prompt_tokens").and_then(Value::as_u64) {
                self.input_tokens = Some(n);
            }
            if let Some(n) = usage.get("completion_tokens").and_then(Value::as_u64) {
                self.output_tokens = Some(n);
            }
            if let Some(c) = usage.get("cost").and_then(Value::as_f64) {
                self.cost_usd = Some(c);
            }
        }
        let Some(choices) = v.get("choices").and_then(Value::as_array) else { return Ok(out) };
        for choice in choices {
            // Streaming chunks use `delta`; non-streaming bodies use `message`.
            let delta = choice.get("delta").or_else(|| choice.get("message"));
            if let Some(d) = delta {
                for key in ["reasoning_content", "reasoning", "thinking"] {
                    if let Some(r) = d.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        out.push(Delta::Reasoning(r.to_string()));
                        break;
                    }
                }
                if let Some(t) = d.get("content").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    self.text.push_str(t);
                    out.push(Delta::Text(t.to_string()));
                }
                if let Some(calls) = d.get("tool_calls").and_then(Value::as_array) {
                    for (pos, call) in calls.iter().enumerate() {
                        let idx = call.get("index").and_then(Value::as_u64).unwrap_or(pos as u64);
                        let acc = self.tool_calls.entry(idx).or_default();
                        if let Some(id) = call.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            acc.id = id.to_string();
                        }
                        if let Some(f) = call.get("function") {
                            if let Some(n) = f.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                                acc.name.push_str(n);
                            }
                            match f.get("arguments") {
                                Some(Value::String(a)) => acc.arguments.push_str(a),
                                Some(obj @ Value::Object(_)) => acc.arguments = obj.to_string(),
                                _ => {}
                            }
                        }
                    }
                }
            }
            if let Some(fr) = choice.get("finish_reason").and_then(Value::as_str) {
                self.finish_reason = Some(fr.to_string());
            }
        }
        Ok(out)
    }

    pub fn calls(&self) -> Vec<ToolCallAcc> {
        self.tool_calls
            .iter()
            .filter(|(_, c)| !c.name.is_empty())
            .map(|(i, c)| {
                let mut c = c.clone();
                if c.id.is_empty() {
                    c.id = format!("call_{i}_{}", uuid::Uuid::new_v4().simple());
                }
                c
            })
            .collect()
    }
}

fn tools_json(ctx: &TurnCtx) -> Value {
    Value::Array(
        tool_specs_for(ctx)
            .into_iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
            .collect(),
    )
}

fn initial_messages(ctx: &TurnCtx) -> Vec<Value> {
    let mut msgs = vec![json!({"role": "system", "content": system_prompt(ctx)})];
    for (role, text, attachments) in ctx.conversation_multimodal() {
        let role_str = match role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => continue, // folded into the system prompt
        };
        let images: Vec<(&str, &str)> = attachments
            .iter()
            .filter_map(|a| match a {
                MessageAttachment::Image { mime_type, data_base64, .. } => {
                    Some((mime_type.as_str(), data_base64.as_str()))
                }
                _ => None,
            })
            .collect();
        if role_str == "user" && !images.is_empty() {
            let mut parts = Vec::with_capacity(images.len() + 1);
            if !text.is_empty() {
                parts.push(json!({"type": "text", "text": text}));
            }
            for (mime, b64) in images {
                parts.push(json!({
                    "type": "image_url",
                    "image_url": { "url": format!("data:{mime};base64,{b64}") }
                }));
            }
            msgs.push(json!({"role": "user", "content": parts}));
        } else {
            msgs.push(json!({"role": role_str, "content": text}));
        }
    }
    msgs
}

pub(crate) async fn run(ctx: &TurnCtx) -> Result<()> {
    let base = ctx.base_url().ok_or_else(|| anyhow!("provider '{}' has no base URL", ctx.req.provider.name))?;
    let url = format!("{base}/chat/completions");
    let mut messages = initial_messages(ctx);
    let mut use_tools = !tool_specs_for(ctx).is_empty();
    let mut unknown_tool_streak: u32 = 0;
    let mut stuck = StuckDetector::new(MAX_STEPS);
    let (mut in_tok, mut out_tok, mut cost) = (None::<u64>, None::<u64>, None::<f64>);
    let reasoning_effort = ctx
        .effort()
        .filter(|_| ctx.model_descriptor().is_some_and(|m| !m.effort_levels.is_empty()))
        .map(|e| e.openai_level());

    for _step in 0..MAX_STEPS {
        if ctx.is_cancelled() {
            break;
        }
        if let StuckVerdict::Abort(reason) = stuck.record_step_boundary() {
            ctx.emit(AgentEvent::TextDelta(format!("\n\n[{reason}]")));
            break;
        }
        let mut body = json!({
            "model": ctx.req.model_id,
            "messages": messages,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        if use_tools {
            body["tools"] = tools_json(ctx);
        }
        if let Some(level) = reasoning_effort {
            body["reasoning_effort"] = json!(level);
        }
        let resp = match send(ctx, &url, &body).await? {
            Sent::Response(r) => r,
            Sent::Cancelled => break,
        };
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let msg = api_error_message(&text);
            // Many local models reject tool definitions; retry once without them.
            if use_tools && status.as_u16() == 400 && msg.to_lowercase().contains("tool") {
                tracing::warn!("provider rejected tools ({msg}); retrying without tools");
                use_tools = false;
                continue;
            }
            bail!("{} returned HTTP {}: {}", ctx.req.provider.name, status.as_u16(), msg);
        }

        let mut acc = StepAcc::default();
        let is_json = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.contains("application/json"));
        let cancelled = if is_json {
            // Server ignored `stream: true`.
            let v: Value = tokio::select! {
                biased;
                _ = ctx.cancelled() => { return Ok(()); }
                r = resp.json::<Value>() => r?,
            };
            emit_deltas(ctx, acc.apply_chunk(&v)?);
            false
        } else {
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
                    emit_deltas(ctx, acc.apply_data(&ev.data)?);
                }
                if acc.done {
                    break;
                }
            }
            if !cancelled {
                for ev in parser.finish() {
                    emit_deltas(ctx, acc.apply_data(&ev.data)?);
                }
            }
            cancelled
        };

        add(&mut in_tok, acc.input_tokens);
        add(&mut out_tok, acc.output_tokens);
        if let Some(c) = acc.cost_usd {
            cost = Some(cost.unwrap_or(0.0) + c);
        }
        if in_tok.is_some() || out_tok.is_some() || cost.is_some() {
            ctx.emit(AgentEvent::Usage { input_tokens: in_tok, output_tokens: out_tok, cost_usd: cost });
        }
        if cancelled {
            break;
        }

        let calls = acc.calls();
        if calls.is_empty() {
            if acc.finish_reason.as_deref() == Some("length") {
                ctx.emit(AgentEvent::TextDelta("\n\n[stopped: output token limit reached]".into()));
            }
            break;
        }
        let tool_calls: Vec<Value> = calls
            .iter()
            .map(|c| {
                let args = if c.arguments.trim().is_empty() { "{}".to_string() } else { c.arguments.clone() };
                json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": args}})
            })
            .collect();
        let content = if acc.text.is_empty() { Value::Null } else { Value::String(acc.text.clone()) };
        messages.push(json!({"role": "assistant", "content": content, "tool_calls": tool_calls}));
        let mut all_unknown = !calls.is_empty();
        let mut parsed_batch: Vec<(String, String, Value)> = Vec::with_capacity(calls.len());
        let mut parse_errors: Vec<Option<String>> = Vec::with_capacity(calls.len());
        for call in &calls {
            match parse_tool_args(&call.arguments) {
                Ok(v) => {
                    parsed_batch.push((call.id.clone(), call.name.clone(), v));
                    parse_errors.push(None);
                }
                Err(e) => {
                    parsed_batch.push((call.id.clone(), call.name.clone(), Value::Null));
                    parse_errors.push(Some(format!("Invalid JSON arguments for {}: {e}", call.name)));
                }
            }
        }
        let valid_calls: Vec<(String, String, Value)> = parsed_batch
            .iter()
            .zip(parse_errors.iter())
            .filter_map(|(c, err)| if err.is_none() { Some(c.clone()) } else { None })
            .collect();
        let mut outcomes = execute_tool_batch(ctx, &valid_calls).await.into_iter();
        let mut stuck_hint: Option<String> = None;
        let mut stuck_abort: Option<String> = None;
        for (call, err) in calls.iter().zip(parse_errors.into_iter()) {
            if ctx.is_cancelled() {
                return Ok(());
            }
            let (is_err, output) = match err {
                Some(msg) => (true, msg),
                None => {
                    let o = outcomes.next().unwrap_or_else(|| crate::tools::ToolOutcome {
                        output: "Cancelled".into(),
                        is_error: true,
                    });
                    (o.is_error, o.output)
                }
            };
            if !(is_err && output.starts_with("Unknown tool ")) {
                all_unknown = false;
            }
            match stuck.record_tool_outcome(&call.name, &call.arguments, &output, is_err) {
                StuckVerdict::Warn(h) => stuck_hint = Some(h),
                StuckVerdict::Abort(r) => stuck_abort = Some(r),
                StuckVerdict::Ok => {}
            }
            messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": output}));
        }
        if let Some(reason) = stuck_abort {
            ctx.emit(AgentEvent::TextDelta(format!("\n\n[{reason}]")));
            break;
        }
        if let Some(hint) = stuck_hint {
            messages.push(json!({"role": "user", "content": hint}));
        }
        if all_unknown {
            unknown_tool_streak += 1;
            if unknown_tool_streak >= 2 {
                // Stop infinite unknown-tool retry loops and let the model finish cleanly.
                use_tools = false;
            }
        } else {
            unknown_tool_streak = 0;
        }
        if !acc.text.is_empty() && !acc.text.ends_with('\n') {
            ctx.emit(AgentEvent::TextDelta("\n\n".into()));
        }
    }
    Ok(())
}

fn add(total: &mut Option<u64>, v: Option<u64>) {
    if let Some(v) = v {
        *total = Some(total.unwrap_or(0) + v);
    }
}

fn emit_deltas(ctx: &TurnCtx, deltas: Vec<Delta>) {
    for d in deltas {
        ctx.emit(match d {
            Delta::Text(t) => AgentEvent::TextDelta(t),
            Delta::Reasoning(r) => AgentEvent::ReasoningDelta(r),
        });
    }
}

enum Sent {
    Response(reqwest::Response),
    Cancelled,
}

async fn send(ctx: &TurnCtx, url: &str, body: &Value) -> Result<Sent> {
    let mut rb = ctx.http.post(url).header("Accept", "text/event-stream").json(body);
    if let Some(key) = ctx.api_key() {
        rb = rb.bearer_auth(key);
    }
    if url.contains("openrouter.ai") {
        rb = rb.header("HTTP-Referer", "https://github.com/star-code").header("X-Title", "Star Code");
    }
    for (k, v) in &ctx.req.provider.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    tokio::select! {
        biased;
        _ = ctx.cancelled() => Ok(Sent::Cancelled),
        r = rb.send() => Ok(Sent::Response(r.map_err(|e| anyhow!("request to {url} failed: {e}"))?)),
    }
}
