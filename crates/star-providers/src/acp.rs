//! Agent Client Protocol (ACP) over stdio: newline-delimited JSON-RPC 2.0.
//! Flow: `initialize` -> `session/new` -> `session/prompt`, mapping `session/update`
//! notifications to [`AgentEvent`]s and serving the agent's `session/request_permission`,
//! `fs/read_text_file` and `fs/write_text_file` requests.

use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use star_protocol::{PermissionMode, ToolStep, ToolStepStatus};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};

use crate::cli::{cli_prompt, command_for, input_summary, kill_tree, resolve_for};
use crate::discovery::ResolvedCommand;
use crate::tools::{self, resolve_path};
use crate::{AgentEvent, TurnCtx, truncate};

pub(crate) const PROTOCOL_VERSION: u64 = 1;

/// Maps `session/update` payloads to events (pure; unit-tested).
#[derive(Default)]
pub struct AcpUpdateMapper {
    tools: HashMap<String, ToolStep>,
}

fn content_text(c: &Value) -> String {
    match c {
        Value::Array(items) => items.iter().map(content_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(o) => match o.get("type").and_then(Value::as_str) {
            Some("text") => o.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            Some("content") => content_text(o.get("content").unwrap_or(&Value::Null)),
            Some("diff") => format!("diff {}", o.get("path").and_then(Value::as_str).unwrap_or("")),
            Some("terminal") => format!("terminal {}", o.get("terminalId").and_then(Value::as_str).unwrap_or("")),
            _ => o.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
        },
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

fn status_of(s: Option<&str>) -> Option<ToolStepStatus> {
    match s? {
        "completed" => Some(ToolStepStatus::Completed),
        "failed" => Some(ToolStepStatus::Failed),
        "pending" | "in_progress" => Some(ToolStepStatus::Running),
        _ => None,
    }
}

impl AcpUpdateMapper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn map_update(&mut self, update: &Value) -> Vec<AgentEvent> {
        let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or("");
        match kind {
            "agent_message_chunk" => {
                let t = content_text(update.get("content").unwrap_or(&Value::Null));
                if t.is_empty() { vec![] } else { vec![AgentEvent::TextDelta(t)] }
            }
            "agent_thought_chunk" => {
                let t = content_text(update.get("content").unwrap_or(&Value::Null));
                if t.is_empty() { vec![] } else { vec![AgentEvent::ReasoningDelta(t)] }
            }
            "tool_call" | "tool_call_update" => {
                let id = update.get("toolCallId").and_then(Value::as_str).unwrap_or("").to_string();
                let existing = self.tools.get(&id).cloned();
                let mut step = existing.unwrap_or_else(|| ToolStep {
                    id: id.clone(),
                    name: "tool".into(),
                    summary: "Tool call".into(),
                    input: None,
                    output: None,
                    status: ToolStepStatus::Running,
                    started_at: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
                    duration_ms: None,
                    subagent: None,
                });
                if let Some(k) = update.get("kind").and_then(Value::as_str) {
                    step.name = k.to_string();
                }
                if let Some(raw) = update.get("rawInput").filter(|v| !v.is_null()) {
                    step.input = Some(raw.to_string());
                    if update.get("title").is_none() {
                        step.summary = input_summary(&step.name, raw);
                    }
                }
                if let Some(t) = update.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    step.summary = t.to_string();
                }
                if let Some(st) = status_of(update.get("status").and_then(Value::as_str)) {
                    step.status = st;
                }
                let mut output = update.get("content").map(content_text).unwrap_or_default();
                if output.is_empty() {
                    if let Some(raw) = update.get("rawOutput").filter(|v| !v.is_null()) {
                        output = raw.as_str().map(str::to_string).unwrap_or_else(|| raw.to_string());
                    }
                }
                if !output.is_empty() {
                    step.output = Some(truncate(&output, 16 * 1024));
                }
                self.tools.insert(id, step.clone());
                vec![AgentEvent::ToolStep(step)]
            }
            _ => vec![], // plan, user_message_chunk, available_commands_update, ...
        }
    }
}

enum Outcome {
    Result(Value),
    Cancelled,
}

struct AcpConn<'a> {
    ctx: Option<&'a TurnCtx>,
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
    next_id: u64,
    mapper: AcpUpdateMapper,
    session_id: Option<String>,
}

impl<'a> AcpConn<'a> {
    async fn send(&mut self, msg: &Value) -> Result<()> {
        let mut line = serde_json::to_string(msg)?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn read_message(&mut self) -> Result<Option<Value>> {
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let n = self.reader.read_until(b'\n', &mut buf).await?;
            if n == 0 {
                return Ok(None);
            }
            let line = String::from_utf8_lossy(&buf);
            let line = line.trim();
            if line.is_empty() || !line.starts_with('{') {
                continue; // agents sometimes log to stdout
            }
            match serde_json::from_str::<Value>(line) {
                Ok(v) => return Ok(Some(v)),
                Err(_) => continue,
            }
        }
    }

    /// Send a request and pump messages until its response arrives.
    async fn request(&mut self, method: &str, params: Value) -> Result<Outcome> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        let mut cancel_deadline: Option<tokio::time::Instant> = None;
        loop {
            let ctx = self.ctx;
            let deadline = cancel_deadline;
            let cancel_fut = async move {
                match ctx {
                    Some(c) if deadline.is_none() => c.cancelled().await,
                    _ => std::future::pending::<()>().await,
                }
            };
            let deadline_fut = async move {
                match deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending::<()>().await,
                }
            };
            enum Next {
                Cancel,
                Deadline,
                Msg(Result<Option<Value>>),
            }
            let next = tokio::select! {
                biased;
                _ = cancel_fut => Next::Cancel,
                _ = deadline_fut => Next::Deadline,
                m = self.read_message() => Next::Msg(m),
            };
            let msg = match next {
                Next::Cancel => {
                    if let Some(sid) = self.session_id.clone() {
                        let _ = self
                            .send(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}))
                            .await;
                    }
                    cancel_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                    continue;
                }
                Next::Deadline => return Ok(Outcome::Cancelled),
                Next::Msg(m) => m?,
            };
            let Some(msg) = msg else {
                if cancel_deadline.is_some() {
                    return Ok(Outcome::Cancelled);
                }
                bail!("ACP agent closed its output before answering '{method}'");
            };
            let has_method = msg.get("method").and_then(Value::as_str).map(str::to_string);
            match (has_method, msg.get("id").cloned()) {
                (Some(m), Some(req_id)) if !req_id.is_null() => {
                    let reply = self.handle_agent_request(&m, msg.get("params").unwrap_or(&Value::Null)).await;
                    let resp = match reply {
                        Ok(result) => json!({"jsonrpc": "2.0", "id": req_id, "result": result}),
                        Err((code, message)) => {
                            json!({"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": message}})
                        }
                    };
                    self.send(&resp).await?;
                }
                (Some(m), _) => {
                    if m == "session/update" {
                        if let (Some(ctx), Some(update)) = (self.ctx, msg.pointer("/params/update")) {
                            for ev in self.mapper.map_update(update) {
                                ctx.emit(ev);
                            }
                        }
                    }
                }
                (None, Some(resp_id)) => {
                    if resp_id.as_u64() == Some(id) || resp_id.as_str() == Some(&id.to_string()) {
                        if let Some(err) = msg.get("error") {
                            let m = err.get("message").and_then(Value::as_str).unwrap_or("unknown error");
                            if cancel_deadline.is_some() {
                                return Ok(Outcome::Cancelled);
                            }
                            bail!("ACP '{method}' failed: {m}");
                        }
                        if cancel_deadline.is_some() {
                            return Ok(Outcome::Cancelled);
                        }
                        return Ok(Outcome::Result(msg.get("result").cloned().unwrap_or(Value::Null)));
                    }
                }
                _ => {}
            }
        }
    }

    async fn handle_agent_request(&mut self, method: &str, params: &Value) -> std::result::Result<Value, (i64, String)> {
        let Some(ctx) = self.ctx else { return Err((-32601, "client not ready".into())) };
        let cwd = ctx.cwd();
        match method {
            "session/request_permission" => {
                let tool = params.get("toolCall").cloned().unwrap_or(Value::Null);
                let options = params.get("options").and_then(Value::as_array).cloned().unwrap_or_default();
                let kind = tool.get("kind").and_then(Value::as_str).unwrap_or("");
                let auto = match ctx.req.permission_mode {
                    PermissionMode::FullAccess => true,
                    PermissionMode::AutoAcceptEdits => matches!(kind, "edit" | "read" | "search" | "think" | "fetch"),
                    PermissionMode::Supervised => matches!(kind, "read" | "search" | "think"),
                };
                let allowed = auto || {
                    let title = tool.get("title").and_then(Value::as_str).unwrap_or("Permission requested");
                    let raw = tool.get("rawInput").cloned().unwrap_or(Value::Null);
                    let command = if raw.is_null() { title.to_string() } else { input_summary(kind, &raw) };
                    let detail = if kind.is_empty() { None } else { Some(format!("kind: {kind}")) };
                    ctx.ask_approval(ctx.new_approval(title, &command, detail)).await
                };
                Ok(permission_response(&options, allowed))
            }
            "fs/read_text_file" => {
                let path = params.get("path").and_then(Value::as_str).ok_or((-32602, "missing path".to_string()))?;
                let line = params.get("line").and_then(Value::as_u64);
                let limit = params.get("limit").and_then(Value::as_u64);
                let content = tokio::fs::read_to_string(resolve_path(&cwd, path)).await.map_err(|e| (-32000, e.to_string()))?;
                let content = match (line, limit) {
                    (None, None) => content,
                    _ => {
                        let start = line.unwrap_or(1).max(1) as usize - 1;
                        let it = content.lines().skip(start);
                        match limit {
                            Some(l) => it.take(l as usize).collect::<Vec<_>>().join("\n"),
                            None => it.collect::<Vec<_>>().join("\n"),
                        }
                    }
                };
                Ok(json!({"content": content}))
            }
            "fs/write_text_file" => {
                let path = params.get("path").and_then(Value::as_str).ok_or((-32602, "missing path".to_string()))?;
                let content = params.get("content").and_then(Value::as_str).unwrap_or("");
                if tools::needs_approval(&ctx.req.permission_mode, tools::WRITE_FILE) {
                    let ok = ctx.ask_approval(ctx.new_approval("Write file", path, Some(truncate(content, 4000)))).await;
                    if !ok {
                        return Err((-32000, "The user declined this write".into()));
                    }
                }
                let out = tools::write_file(&resolve_path(&cwd, path), content).await;
                if out.is_error { Err((-32000, out.output)) } else { Ok(Value::Null) }
            }
            other => Err((-32601, format!("method not supported by Star Code: {other}"))),
        }
    }
}

/// Choose the reply for `session/request_permission`.
pub(crate) fn permission_response(options: &[Value], allowed: bool) -> Value {
    let pick = |kinds: &[&str]| {
        options.iter().find_map(|o| {
            let k = o.get("kind").and_then(Value::as_str).unwrap_or("");
            if kinds.contains(&k) { o.get("optionId").and_then(Value::as_str).map(str::to_string) } else { None }
        })
    };
    let chosen = if allowed { pick(&["allow_once"]).or_else(|| pick(&["allow_always"])) } else { pick(&["reject_once"]).or_else(|| pick(&["reject_always"])) };
    match chosen {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

fn spawn(resolved: &ResolvedCommand, args: &[String], cwd: &std::path::Path, env: &std::collections::BTreeMap<String, String>) -> Result<Child> {
    let mut cmd = command_for(resolved, args);
    cmd.current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.spawn().map_err(|e| anyhow!("failed to start ACP agent {}: {e}", resolved.program.display()))
}

fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": {"fs": {"readTextFile": true, "writeTextFile": true}, "terminal": false},
        "clientInfo": {"name": "star-code", "version": env!("CARGO_PKG_VERSION")},
    })
}

pub(crate) async fn run(ctx: &TurnCtx) -> Result<()> {
    let resolved = resolve_for(ctx)?;
    let cwd = ctx.cwd();
    let mut child = spawn(&resolved, &ctx.req.provider.args, &cwd, &ctx.req.provider.headers)?;
    let pid = child.id();
    let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut conn = AcpConn { ctx: Some(ctx), stdin, reader: BufReader::new(stdout), next_id: 0, mapper: AcpUpdateMapper::new(), session_id: None };

    let result = async {
        if let Outcome::Cancelled = conn.request("initialize", initialize_params()).await? {
            return Ok(());
        }
        let cwd_abs = std::fs::canonicalize(&cwd).unwrap_or(cwd.clone());
        let mut cwd_s = cwd_abs.to_string_lossy().to_string();
        if let Some(stripped) = cwd_s.strip_prefix(r"\\?\") {
            cwd_s = stripped.to_string();
        }
        let session = match conn.request("session/new", json!({"cwd": cwd_s, "mcpServers": []})).await? {
            Outcome::Result(v) => v,
            Outcome::Cancelled => return Ok(()),
        };
        let sid = session
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("ACP agent did not return a sessionId"))?
            .to_string();
        conn.session_id = Some(sid.clone());
        if !ctx.req.model_id.trim().is_empty() {
            // Optional / unstable in ACP; ignore failures.
            let advertised = session.pointer("/models/availableModels").and_then(Value::as_array).is_some_and(|models| {
                models.iter().any(|m| m.get("modelId").and_then(Value::as_str) == Some(ctx.req.model_id.as_str()))
            });
            if advertised {
                let _ = conn.request("session/set_model", json!({"sessionId": sid, "modelId": ctx.req.model_id})).await;
            }
        }
        let prompt = cli_prompt(ctx, 400_000);
        match conn
            .request("session/prompt", json!({"sessionId": sid, "prompt": [{"type": "text", "text": prompt}]}))
            .await?
        {
            Outcome::Cancelled => Ok(()),
            Outcome::Result(r) => match r.get("stopReason").and_then(Value::as_str) {
                Some("refusal") => bail!("The agent refused to continue"),
                Some("max_tokens") => {
                    ctx.emit(AgentEvent::TextDelta("\n\n[stopped: output token limit reached]".into()));
                    Ok(())
                }
                _ => Ok(()),
            },
        }
    }
    .await;
    drop(conn);
    kill_tree(pid, &mut child).await;
    result
}

/// Spawn the agent and perform `initialize` only (used by the provider probe).
pub(crate) async fn probe_initialize(resolved: &ResolvedCommand, args: &[String], env: &std::collections::BTreeMap<String, String>) -> Result<Value> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let mut child = spawn(resolved, args, &cwd, env)?;
    let pid = child.id();
    let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut conn = AcpConn { ctx: None, stdin, reader: BufReader::new(stdout), next_id: 0, mapper: AcpUpdateMapper::new(), session_id: None };
    let res = tokio::time::timeout(Duration::from_secs(20), conn.request("initialize", initialize_params())).await;
    drop(conn);
    kill_tree(pid, &mut child).await;
    match res {
        Err(_) => bail!("timed out waiting for ACP initialize"),
        Ok(Err(e)) => Err(e),
        Ok(Ok(Outcome::Result(v))) => Ok(v),
        Ok(Ok(Outcome::Cancelled)) => bail!("cancelled"),
    }
}
