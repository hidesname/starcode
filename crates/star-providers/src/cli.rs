//! Wrapped CLI harnesses: Claude Code (`stream-json`), Codex (`exec --json`) and OpenCode
//! (`run --format json`). Each has a pure line parser (unit-tested) plus a process runner
//! that streams stdout, forwards events, and kills the process tree on cancel.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use star_protocol::{
    MessageRole, PermissionMode, ProviderKind, SubagentChatEntry, SubagentStepMeta, ToolStep,
    ToolStepStatus,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::discovery::{ResolvedCommand, default_command, resolve_command};
use crate::{AgentEvent, Effort, SshMcpEndpoint, TurnCtx, truncate};

static LAST_AGY_MCP: OnceLock<Mutex<std::collections::HashSet<(String, String, String)>>> =
    OnceLock::new();

/// Register or update Star Code's loopback `star-ssh` Streamable HTTP MCP server in `agy`
/// (`agy mcp add --type http --header "Authorization: Bearer <token>" star-ssh <url>`).
/// Cached per `(profile_scope, url, token)` so it runs at most once per profile per server session.
pub async fn sync_agy_ssh_mcp(resolved: &ResolvedCommand, ep: &SshMcpEndpoint) {
    sync_agy_ssh_mcp_for_provider(resolved, ep, None).await;
}

pub async fn sync_agy_ssh_mcp_for_provider(
    resolved: &ResolvedCommand,
    ep: &SshMcpEndpoint,
    provider: Option<&star_protocol::ProviderConfig>,
) {
    let scope = provider
        .and_then(crate::auth::cli_profile_dir)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "default".to_string());
    let key = (scope, ep.url.clone(), ep.bearer_token.clone());
    let cache = LAST_AGY_MCP.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    if cache.lock().ok().is_some_and(|g| g.contains(&key)) {
        return;
    }
    let args = vec![
        "mcp".to_string(),
        "add".to_string(),
        "--type".to_string(),
        "http".to_string(),
        "--header".to_string(),
        format!("Authorization: Bearer {}", ep.bearer_token),
        "star-ssh".to_string(),
        ep.url.clone(),
    ];
    let mut cmd = command_for(resolved, &args);
    if let Some(cfg) = provider {
        crate::auth::apply_cli_profile_env(&mut cmd, cfg);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Ok(Ok(status)) = tokio::time::timeout(std::time::Duration::from_secs(6), cmd.status()).await {
        if status.success() {
            if let Ok(mut g) = cache.lock() {
                g.insert(key);
            }
        }
    }
}

#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const MAX_STEP_OUTPUT: usize = 16 * 1024;
const MAX_ARG_PROMPT: usize = 24 * 1024;

/// A stateful parser turning one stdout line into events. `AgentEvent::Error` returned from a
/// parser marks the turn as failed (it is reported once the process exits).
pub trait LineParser: Send {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent>;
    fn finish(&mut self) -> Vec<AgentEvent> {
        Vec::new()
    }
}

// ====================================================================== process plumbing

/// Kill a child and (on Windows) its whole process tree.
pub(crate) async fn kill_tree(pid: Option<u32>, child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = pid {
        let mut tk = tokio::process::Command::new("taskkill");
        tk.args(["/T", "/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null());
        {
            use std::os::windows::process::CommandExt;
            tk.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        }
        let _ = tk.status().await;
    }
    #[cfg(not(windows))]
    let _ = pid;
    let _ = child.start_kill();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), child.wait()).await;
}

pub(crate) fn command_for(resolved: &ResolvedCommand, args: &[String]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(&resolved.program);
    cmd.args(&resolved.prefix_args).args(args);
    // Strip leaked parent-harness env vars so wrapped CLIs (`agy`, `claude`, `codex`) use the
    // user's real OS keyring & default browser even when Star Code is started from another agent/IDE.
    for key in [
        "AGY_ACP_FORCE_FILE_STORAGE",
        "AGY_CLI_DISABLE_AUTO_UPDATE",
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
    ] {
        cmd.env_remove(key);
    }
    if std::env::var("TERM").is_ok_and(|v| v.eq_ignore_ascii_case("dumb")) {
        cmd.env_remove("TERM");
    }
    if std::env::var("SSH_CONNECTION")
        .is_ok_and(|v| v.starts_with("127.0.0.1 0 ") || v.starts_with("::1 0 "))
    {
        cmd.env_remove("SSH_CONNECTION");
        cmd.env_remove("SSH_CLIENT");
        cmd.env_remove("SSH_TTY");
    }
    if std::env::var("BROWSER").is_ok_and(|v| {
        let lower = v.to_ascii_lowercase();
        lower.contains("t3code") || lower.contains("process.stderr") || lower.contains(" -e ")
    }) {
        cmd.env_remove("BROWSER");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.as_std_mut().creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub(crate) fn resolve_for(ctx: &TurnCtx) -> Result<ResolvedCommand> {
    let p = &ctx.req.provider;
    let cmd = p
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .or_else(|| default_command(&p.kind))
        .ok_or_else(|| anyhow!("provider '{}' has no command configured", p.name))?;
    resolve_command(cmd).ok_or_else(|| {
        anyhow!("`{cmd}` was not found on PATH or in common install locations; install it or set the provider command")
    })
}

pub(crate) struct CliSpec {
    pub resolved: ResolvedCommand,
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<&'static str>,
    pub label: String,
}

fn spawn_stderr_tail(stderr: Option<tokio::process::ChildStderr>) -> (Arc<Mutex<String>>, tokio::task::JoinHandle<()>) {
    let tail = Arc::new(Mutex::new(String::new()));
    let t2 = tail.clone();
    let handle = tokio::spawn(async move {
        let Some(mut err) = stderr else { return };
        let mut buf = [0u8; 4096];
        loop {
            match err.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut t = t2.lock().unwrap_or_else(|p| p.into_inner());
                    t.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if t.len() > 16 * 1024 {
                        let mut cut = t.len() - 8 * 1024;
                        while !t.is_char_boundary(cut) {
                            cut += 1;
                        }
                        *t = t[cut..].to_string();
                    }
                }
            }
        }
    });
    (tail, handle)
}

/// Spawn the CLI, stream stdout lines through `parser`, forward events, honour cancel.
pub(crate) async fn run_cli(ctx: &TurnCtx, spec: CliSpec, mut parser: Box<dyn LineParser>) -> Result<()> {
    let mut cmd = command_for(&spec.resolved, &spec.args);
    cmd.current_dir(ctx.cwd())
        .stdin(if spec.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for key in &spec.env_remove {
        cmd.env_remove(key);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    for (k, v) in &ctx.req.provider.headers {
        // For CLI harnesses, `headers` doubles as extra environment variables.
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("failed to start {} ({}): {e}", spec.label, spec.resolved.program.display()))?;
    let pid = child.id();
    let mut job_guard = pid.and_then(|p| star_workspace::JobGuard::attach(p).ok());

    if let (Some(input), Some(mut stdin)) = (spec.stdin, child.stdin.take()) {
        tokio::spawn(async move {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }
    let (stderr_tail, stderr_task) = spawn_stderr_tail(child.stderr.take());
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut reader = BufReader::new(stdout);
    let mut failure: Option<String> = None;
    let forward = |events: Vec<AgentEvent>, failure: &mut Option<String>| {
        for ev in events {
            match ev {
                AgentEvent::Error(msg) => {
                    failure.get_or_insert(msg);
                }
                AgentEvent::Done => {}
                other => ctx.emit(other),
            }
        }
    };

    let mut buf = Vec::new();
    loop {
        buf.clear();
        let read = tokio::select! {
            biased;
            _ = ctx.cancelled() => {
                if let Some(mut job) = job_guard.take() {
                    job.terminate();
                }
                kill_tree(pid, &mut child).await;
                forward(parser.finish(), &mut failure);
                return Ok(());
            }
            r = reader.read_until(b'\n', &mut buf) => r,
        };
        match read {
            Ok(0) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim();
                if !line.is_empty() {
                    forward(parser.parse_line(line), &mut failure);
                }
            }
            Err(e) => {
                failure.get_or_insert(format!("reading {} output failed: {e}", spec.label));
                break;
            }
        }
    }
    forward(parser.finish(), &mut failure);

    let status = tokio::select! {
        biased;
        _ = ctx.cancelled() => {
            if let Some(mut job) = job_guard.take() {
                job.terminate();
            }
            kill_tree(pid, &mut child).await;
            return Ok(());
        }
        s = child.wait() => s?,
    };
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), stderr_task).await;
    let tail = stderr_tail.lock().unwrap_or_else(|p| p.into_inner()).trim().to_string();
    if let Some(msg) = failure {
        bail!("{}", msg);
    }
    if !status.success() {
        let code = status.code().map(|c| c.to_string()).unwrap_or_else(|| "signal".into());
        if tail.is_empty() {
            bail!("{} exited with code {code}", spec.label);
        }
        bail!("{} exited with code {code}: {}", spec.label, truncate(&tail, 2000));
    }
    Ok(())
}

/// Build a single prompt for harnesses that don't receive our history natively.
pub(crate) fn cli_prompt(ctx: &TurnCtx, max_len: usize) -> String {
    let ssh_prefix = if ctx.req.ssh_mcp.is_some() {
        let mut s = String::new();
        if !ctx.req.pure_chat {
            s.push_str(
                "<star_code_ssh_tools>\n\
                 Star Code has attached the `star-ssh` MCP server to this session with SSH tools: \
                 `ssh_list_hosts`, `ssh_exec`, `ssh_install`, `ssh_read_file`, `ssh_write_file`, and `ssh_edit_file`.\n\
                 ALWAYS use the `star-ssh` MCP tools (not local `ssh.exe`) when connecting to, running commands on, \
                 or installing packages on SSH servers — they automatically use Star Code's saved credentials, \
                 host fingerprints, and self-healing package installer.",
            );
            if !ctx.req.ssh_hosts.is_empty() {
                s.push_str("\nSaved SSH servers (pass `host` by name, id, or user@host):");
                for h in &ctx.req.ssh_hosts {
                    let mut meta = vec![format!("{}@{}:{}", h.username, h.host, h.port)];
                    if let Some(os) = h.last_os.as_deref().filter(|v| !v.is_empty()) {
                        meta.push(os.to_string());
                    }
                    if let Some(pm) = h.last_pkg_manager.as_deref().filter(|v| !v.is_empty()) {
                        meta.push(format!("pkg:{pm}"));
                    }
                    s.push_str(&format!("\n- {} ({})", h.name, meta.join(" · ")));
                }
            }
            s.push_str("\n</star_code_ssh_tools>\n\n");
        }
        s.push_str(&format!(
            "<star_code_ask_question thread_id=\"{}\">\n\
             Star Code provides an interactive `ask_question` tool on the `star-ssh` MCP server that opens a clean multiple-choice question card directly above the user's composer.\n\
             Whenever you need clarification or a user decision before proceeding, call `ask_question` with `thread_id: \"{}\"` and `questions: [{{ question, options: [\"(Recommended) ...\", \"...\"], is_multi_select: false }}]` instead of asking multiple-choice questions in plain text. Do not number options or include an 'Other' option — Star Code adds both automatically.\n\
             </star_code_ask_question>\n\n",
            ctx.req.thread_id, ctx.req.thread_id
        ));
        s
    } else {
        String::new()
    };

    let custom_prefix = ctx
        .req
        .custom_instructions
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|instr| {
            format!(
                "<star_code_custom_instructions>\n{instr}\n</star_code_custom_instructions>\n\n"
            )
        })
        .unwrap_or_default();
    let plan_prefix = if ctx.req.pure_chat {
        "<chat_mode>\nYou are in Chat mode (pure conversation). Do NOT read or edit local files, inspect directories, run shell commands, or invoke coding tools — answer directly and conversationally.\n</chat_mode>\n\n"
    } else if ctx.req.turn_mode == star_protocol::TurnMode::Plan {
        "<plan_mode>\nYou are in read-only PLAN MODE. Do NOT modify files or run mutating commands; explore and produce a concrete step-by-step plan for user approval.\n</plan_mode>\n\n"
    } else {
        ""
    };
    let prefix = format!("{plan_prefix}{ssh_prefix}{custom_prefix}");

    let conv = ctx.conversation();
    let (current, prior) = conv.split_last().expect("conversation always has the prompt");
    if prior.is_empty() {
        return format!("{prefix}{}", current.1);
    }
    let budget = max_len.saturating_sub(current.1.len() + prefix.len() + 200);
    let mut parts: Vec<String> = Vec::new();
    let mut used = 0usize;
    for (role, text) in prior.iter().rev().take(30) {
        let who = match role {
            MessageRole::User => "User",
            MessageRole::Assistant => "Assistant",
            MessageRole::System => "System",
        };
        let entry = format!("{who}: {}", truncate(text, 4000));
        if used + entry.len() > budget {
            break;
        }
        used += entry.len() + 2;
        parts.push(entry);
    }
    if parts.is_empty() {
        return format!("{prefix}{}", current.1);
    }
    parts.reverse();
    format!(
        "{prefix}<previous_conversation>\n{}\n</previous_conversation>\n\nContinue the conversation above. Current request:\n{}",
        parts.join("\n\n"),
        current.1
    )
}

fn json_line(line: &str) -> Option<Value> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    serde_json::from_str(line).ok()
}

fn detect_cli_subagent(name: &str, input: Option<&str>, summary: &str) -> Option<SubagentStepMeta> {
    let lower = name.to_ascii_lowercase();
    let is_sub = matches!(
        lower.as_str(),
        "invoke_subagent" | "spawn_subagent" | "task" | "agent" | "delegate_task" | "subagent"
    ) || lower.ends_with(":invoke_subagent")
        || lower.ends_with(":delegate_task")
        || lower.ends_with("_subagent");
    if !is_sub {
        return None;
    }
    let parsed: Value = input
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .unwrap_or(Value::Null);
    let pick = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| {
            parsed
                .get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
    };
    let role = pick(&["Role", "role", "description", "title", "Title", "name", "subagent_type"])
        .or_else(|| {
            let s = summary.trim();
            if !s.is_empty() && !s.eq_ignore_ascii_case(name) {
                Some(truncate(s, 80))
            } else {
                None
            }
        })
        .unwrap_or_else(|| "Subagent".into());
    let agent_type = pick(&["TypeName", "typeName", "subagent_type", "mode", "agent_type"])
        .unwrap_or_else(|| "research".into());
    let model = pick(&["Model", "model", "model_id", "modelId"]);
    let full_prompt = pick(&["Prompt", "prompt", "task", "instructions"]);
    let prompt_preview = full_prompt
        .as_deref()
        .map(|p| truncate(&p.split_whitespace().collect::<Vec<_>>().join(" "), 180))
        .unwrap_or_default();
    let mut entries = Vec::new();
    if let Some(ref p) = full_prompt {
        entries.push(SubagentChatEntry {
            kind: "prompt".into(),
            title: "Task".into(),
            text: truncate(p, 16_000),
            ..Default::default()
        });
    }
    Some(SubagentStepMeta {
        role,
        agent_type,
        model_id: model.clone(),
        model_label: model,
        provider_id: None,
        prompt_preview,
        full_prompt,
        conversation_id: None,
        current_action: None,
        tool_count: 0,
        child_steps: Vec::new(),
        entries,
        input_tokens: None,
        output_tokens: None,
    })
}

fn step(id: &str, name: &str, summary: &str, input: Option<String>, output: Option<String>, status: ToolStepStatus) -> AgentEvent {
    let subagent = detect_cli_subagent(name, input.as_deref(), summary);
    let effective_summary = subagent
        .as_ref()
        .map(|s| s.role.clone())
        .unwrap_or_else(|| summary.to_string());
    let started_at = if status == ToolStepStatus::Running {
        Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    } else {
        None
    };
    AgentEvent::ToolStep(ToolStep {
        id: id.to_string(),
        name: name.to_string(),
        summary: effective_summary,
        input,
        output: output.map(|o| truncate(&o, MAX_STEP_OUTPUT)),
        status,
        started_at,
        duration_ms: None,
        subagent,
    })
}

/// Pick a readable one-line summary out of a tool input object.
pub(crate) fn input_summary(name: &str, input: &Value) -> String {
    // Unwrap lazy MCP invocations (`call_mcp_tool` with `ToolName` + `Arguments`)
    if name.eq_ignore_ascii_case("call_mcp_tool") {
        if let Some(tool) = input.get("ToolName").and_then(Value::as_str) {
            let args = input.get("Arguments").unwrap_or(&Value::Null);
            return input_summary(tool, args);
        }
    }
    let base_name = name
        .rsplit("__")
        .next()
        .unwrap_or(name)
        .rsplit([':', '.'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    match base_name.as_str() {
        "ask_question" => {
            let first = input
                .get("questions")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|q| q.get("question"))
                .and_then(Value::as_str)
                .unwrap_or("Clarifying question");
            return truncate(first, 200);
        }
        "ssh_list_hosts" => return "List SSH servers".into(),
        "ssh_exec" => {
            let host = input.get("host").and_then(Value::as_str).unwrap_or("server");
            let cmd = input.get("command").and_then(Value::as_str).unwrap_or("");
            return truncate(&format!("SSH {host} · {cmd}"), 300);
        }
        "ssh_install" => {
            let host = input.get("host").and_then(Value::as_str).unwrap_or("server");
            let pkgs = input
                .get("packages")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            return truncate(&format!("Install on {host} · {pkgs}"), 300);
        }
        "ssh_read_file" => {
            let host = input.get("host").and_then(Value::as_str).unwrap_or("server");
            let path = input.get("path").and_then(Value::as_str).unwrap_or("");
            return truncate(&format!("SSH read {host}:{path}"), 300);
        }
        "ssh_write_file" => {
            let host = input.get("host").and_then(Value::as_str).unwrap_or("server");
            let path = input.get("path").and_then(Value::as_str).unwrap_or("");
            return truncate(&format!("SSH write {host}:{path}"), 300);
        }
        _ => {}
    }
    for k in [
        "command",
        "CommandLine",
        "cmd",
        "file_path",
        "filePath",
        "TargetFile",
        "AbsolutePath",
        "path",
        "Path",
        "pattern",
        "url",
        "query",
        "Query",
        "description",
        "prompt",
    ] {
        match input.get(k) {
            Some(Value::String(s)) if !s.is_empty() => return truncate(s, 300),
            Some(Value::Array(a)) if !a.is_empty() => {
                let joined: Vec<String> = a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect();
                return truncate(&joined.join(" "), 300);
            }
            _ => {}
        }
    }
    name.to_string()
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|i| i.get("text").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| value_text(i)))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

// ====================================================================== Claude Code

/// Parser for `claude -p --output-format stream-json --verbose [--include-partial-messages]`.
#[derive(Default)]
pub struct ClaudeParser {
    tools: HashMap<String, (String, String, String)>,
    streamed_messages: std::collections::HashSet<String>,
    current_stream_message: Option<String>,
    emitted_text: bool,
    needs_paragraph_break: bool,
}

impl ClaudeParser {
    pub fn new() -> Self {
        Self::default()
    }
}

impl LineParser for ClaudeParser {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json_line(line) else { return vec![] };
        let mut out = Vec::new();
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "stream_event" => {
                let ev = v.get("event").cloned().unwrap_or(Value::Null);
                match ev.get("type").and_then(Value::as_str).unwrap_or("") {
                    "message_start" => {
                        if let Some(id) = ev.pointer("/message/id").and_then(Value::as_str) {
                            if self.emitted_text && self.current_stream_message.as_deref() != Some(id) {
                                self.needs_paragraph_break = true;
                                out.push(AgentEvent::StepBoundary);
                            }
                            self.streamed_messages.insert(id.to_string());
                            self.current_stream_message = Some(id.to_string());
                        }
                    }
                    "content_block_delta" => match ev.pointer("/delta/type").and_then(Value::as_str) {
                        Some("text_delta") => {
                            if let Some(t) = ev.pointer("/delta/text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                                if self.needs_paragraph_break {
                                    self.needs_paragraph_break = false;
                                    out.push(AgentEvent::TextDelta("\n\n".into()));
                                }
                                self.emitted_text = true;
                                out.push(AgentEvent::TextDelta(t.to_string()));
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(t) = ev.pointer("/delta/thinking").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                                out.push(AgentEvent::ReasoningDelta(t.to_string()));
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            "assistant" => {
                let msg_id = v.pointer("/message/id").and_then(Value::as_str).unwrap_or("");
                let streamed = !msg_id.is_empty() && self.streamed_messages.contains(msg_id);
                let content = v.pointer("/message/content").and_then(Value::as_array).cloned().unwrap_or_default();
                for block in content {
                    match block.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text" if !streamed => {
                            if let Some(t) = block.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                                if self.emitted_text {
                                    out.push(AgentEvent::StepBoundary);
                                    out.push(AgentEvent::TextDelta("\n\n".into()));
                                }
                                self.emitted_text = true;
                                out.push(AgentEvent::TextDelta(t.to_string()));
                            }
                        }
                        "thinking" if !streamed => {
                            if let Some(t) = block.get("thinking").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                                out.push(AgentEvent::ReasoningDelta(t.to_string()));
                            }
                        }
                        "tool_use" => {
                            if self.emitted_text {
                                self.needs_paragraph_break = true;
                            }
                            let id = block.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                            let name = block.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
                            let input = block.get("input").cloned().unwrap_or(Value::Null);
                            let summary = input_summary(&name, &input);
                            let input_s = input.to_string();
                            out.push(step(&id, &name, &summary, Some(input_s.clone()), None, ToolStepStatus::Running));
                            self.tools.insert(id, (name, summary, input_s));
                        }
                        _ => {}
                    }
                }
            }
            "user" => {
                let content = v.pointer("/message/content").and_then(Value::as_array).cloned().unwrap_or_default();
                for block in content {
                    if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                        continue;
                    }
                    let id = block.get("tool_use_id").and_then(Value::as_str).unwrap_or("").to_string();
                    let is_err = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    let output = value_text(block.get("content").unwrap_or(&Value::Null));
                    let (name, summary, input) =
                        self.tools.get(&id).cloned().unwrap_or_else(|| ("tool".into(), "tool".into(), String::new()));
                    let status = if is_err { ToolStepStatus::Failed } else { ToolStepStatus::Completed };
                    out.push(step(&id, &name, &summary, Some(input).filter(|s| !s.is_empty()), Some(output), status));
                }
            }
            "result" => {
                let u = v.get("usage").cloned().unwrap_or(Value::Null);
                let input = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
                    .iter()
                    .filter_map(|k| u.get(*k).and_then(Value::as_u64))
                    .reduce(|a, b| a + b);
                let output = u.get("output_tokens").and_then(Value::as_u64);
                let cost = v.get("total_cost_usd").or_else(|| v.get("cost_usd")).and_then(Value::as_f64);
                if input.is_some() || output.is_some() || cost.is_some() {
                    out.push(AgentEvent::Usage { input_tokens: input, output_tokens: output, cost_usd: cost });
                }
                let subtype = v.get("subtype").and_then(Value::as_str).unwrap_or("");
                let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false) || subtype.starts_with("error");
                let result_text = v.get("result").and_then(Value::as_str).unwrap_or("");
                if is_error {
                    let msg = if result_text.is_empty() { format!("Claude Code failed ({subtype})") } else { result_text.to_string() };
                    out.push(AgentEvent::Error(msg));
                } else if !self.emitted_text && !result_text.is_empty() {
                    self.emitted_text = true;
                    out.push(AgentEvent::TextDelta(result_text.to_string()));
                }
            }
            _ => {} // system/init etc.
        }
        out
    }
}

pub(crate) fn claude_args(ctx: &TurnCtx) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-p".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--include-partial-messages".into(),
    ];
    if !ctx.req.model_id.trim().is_empty() {
        args.push("--model".into());
        args.push(ctx.req.model_id.clone());
    }
    args.push("--permission-mode".into());
    args.push(
        match ctx.req.permission_mode {
            PermissionMode::Supervised => "default",
            PermissionMode::AutoAcceptEdits => "acceptEdits",
            PermissionMode::FullAccess => "bypassPermissions",
        }
        .into(),
    );
    if let Some(ep) = &ctx.req.ssh_mcp {
        let cfg = json!({
            "mcpServers": {
                "star-ssh": {
                    "type": "http",
                    "url": ep.url,
                    "headers": {
                        "Authorization": format!("Bearer {}", ep.bearer_token),
                    }
                }
            }
        });
        args.push("--mcp-config".into());
        args.push(cfg.to_string());
        let allowed = match ctx.req.permission_mode {
            PermissionMode::Supervised => "mcp__star-ssh__ssh_list_hosts,mcp__star-ssh__ssh_read_file",
            PermissionMode::AutoAcceptEdits | PermissionMode::FullAccess => "mcp__star-ssh__*",
        };
        args.push("--allowedTools".into());
        args.push(allowed.into());
    }
    args.extend(ctx.req.provider.args.iter().cloned());
    args
}

pub(crate) async fn run_claude(ctx: &TurnCtx) -> Result<()> {
    let resolved = resolve_for(ctx)?;
    let mut env = Vec::new();
    if let Some(e) = ctx.effort() {
        let tokens = match e {
            Effort::Low => 4096,
            Effort::Medium => 10000,
            Effort::High => 20000,
            Effort::Max => 31999,
        };
        env.push(("MAX_THINKING_TOKENS".to_string(), tokens.to_string()));
    }
    // The prompt is written to stdin (equivalent to `claude -p <prompt>`), which avoids
    // Windows command-line length limits and cmd.exe quoting entirely.
    // Billing safeguard: never silently fall back to a stray ANTHROPIC_API_KEY in the OS
    // environment when running Claude Code with a subscription login (explicit header overrides still work).
    let (profile_env, profile_remove) = crate::auth::cli_profile_env(&ctx.req.provider);
    env.extend(profile_env);
    let mut env_remove = if ctx.req.provider.headers.contains_key("ANTHROPIC_API_KEY") {
        vec![]
    } else {
        vec!["ANTHROPIC_API_KEY"]
    };
    env_remove.extend(profile_remove);
    let spec = CliSpec {
        resolved,
        args: claude_args(ctx),
        stdin: Some(cli_prompt(ctx, 400_000)),
        env,
        env_remove,
        label: "Claude Code".into(),
    };
    run_cli(ctx, spec, Box::new(ClaudeParser::new())).await
}

// ====================================================================== Codex

/// Parser for `codex exec --json` (both the item-based format and the legacy `msg` format).
#[derive(Default)]
pub struct CodexParser {
    saw_message_delta: bool,
    saw_reasoning_delta: bool,
    emitted_text: bool,
    in_tokens: u64,
    out_tokens: u64,
    commands: HashMap<String, String>,
}

impl CodexParser {
    pub fn new() -> Self {
        Self::default()
    }

    fn text(&mut self, t: &str, out: &mut Vec<AgentEvent>) {
        if t.is_empty() {
            return;
        }
        if self.emitted_text {
            out.push(AgentEvent::StepBoundary);
            out.push(AgentEvent::TextDelta("\n\n".into()));
        }
        self.emitted_text = true;
        out.push(AgentEvent::TextDelta(t.to_string()));
    }

    fn usage(&mut self, input: Option<u64>, output: Option<u64>, out: &mut Vec<AgentEvent>, cumulative: bool) {
        if input.is_none() && output.is_none() {
            return;
        }
        if cumulative {
            self.in_tokens = input.unwrap_or(self.in_tokens);
            self.out_tokens = output.unwrap_or(self.out_tokens);
        } else {
            self.in_tokens += input.unwrap_or(0);
            self.out_tokens += output.unwrap_or(0);
        }
        out.push(AgentEvent::Usage { input_tokens: Some(self.in_tokens), output_tokens: Some(self.out_tokens), cost_usd: None });
    }

    fn item(&mut self, phase: &str, item: &Value, out: &mut Vec<AgentEvent>) {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let ty = item.get("type").or_else(|| item.get("item_type")).and_then(Value::as_str).unwrap_or("");
        let s = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let done = phase == "item.completed";
        match ty {
            "agent_message" | "assistant_message" if done => self.text(&s("text"), out),
            "reasoning" if done => {
                let t = s("text");
                if !t.is_empty() {
                    out.push(AgentEvent::ReasoningDelta(format!("{}\n\n", t.trim_end())));
                }
            }
            "command_execution" => {
                let command = s("command");
                let status_s = s("status");
                let status = if !done {
                    ToolStepStatus::Running
                } else {
                    let exit_ok = item.get("exit_code").and_then(Value::as_i64).map(|c| c == 0);
                    if status_s == "failed" || exit_ok == Some(false) { ToolStepStatus::Failed } else { ToolStepStatus::Completed }
                };
                let output = Some(s("aggregated_output")).filter(|o| done || !o.is_empty());
                out.push(step(&id, "shell", &command, Some(command.clone()), output, status));
            }
            "file_change" => {
                let changes = item.get("changes").and_then(Value::as_array).cloned().unwrap_or_default();
                let lines: Vec<String> = changes
                    .iter()
                    .map(|c| {
                        format!(
                            "{} {}",
                            c.get("kind").and_then(Value::as_str).unwrap_or("update"),
                            c.get("path").and_then(Value::as_str).unwrap_or("?")
                        )
                    })
                    .collect();
                let summary = match changes.len() {
                    1 => format!("Edit {}", changes[0].get("path").and_then(Value::as_str).unwrap_or("file")),
                    n => format!("Edit {n} files"),
                };
                let status = match (done, s("status").as_str()) {
                    (false, _) => ToolStepStatus::Running,
                    (true, "failed") => ToolStepStatus::Failed,
                    _ => ToolStepStatus::Completed,
                };
                out.push(step(&id, "apply_patch", &summary, None, Some(lines.join("\n")).filter(|_| done), status));
            }
            "mcp_tool_call" => {
                let name = format!("{}.{}", s("server"), s("tool"));
                let status = match (done, s("status").as_str()) {
                    (false, _) => ToolStepStatus::Running,
                    (true, "failed") => ToolStepStatus::Failed,
                    _ => ToolStepStatus::Completed,
                };
                let output = item.get("result").or_else(|| item.get("error")).map(value_text);
                let input = item.get("arguments").map(|a| a.to_string());
                out.push(step(&id, &name, &name, input, output.filter(|_| done), status));
            }
            "web_search" => {
                let status = if done { ToolStepStatus::Completed } else { ToolStepStatus::Running };
                out.push(step(&id, "web_search", &s("query"), Some(s("query")), None, status));
            }
            _ => {}
        }
    }
}

impl LineParser for CodexParser {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json_line(line) else { return vec![] };
        let mut out = Vec::new();
        // Legacy format: {"id": "...", "msg": {"type": "...", ...}}
        if let Some(msg) = v.get("msg") {
            let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            match msg.get("type").and_then(Value::as_str).unwrap_or("") {
                "agent_message_delta" => {
                    self.saw_message_delta = true;
                    self.emitted_text = true;
                    out.push(AgentEvent::TextDelta(s("delta")));
                }
                "agent_message" if !self.saw_message_delta => self.text(&s("message"), &mut out),
                "agent_reasoning_delta" => {
                    self.saw_reasoning_delta = true;
                    out.push(AgentEvent::ReasoningDelta(s("delta")));
                }
                "agent_reasoning" if !self.saw_reasoning_delta => {
                    out.push(AgentEvent::ReasoningDelta(format!("{}\n\n", s("text"))))
                }
                "exec_command_begin" => {
                    let id = s("call_id");
                    let command = msg.get("command").map(|c| input_summary("shell", &serde_json::json!({"command": c}))).unwrap_or_default();
                    self.commands.insert(id.clone(), command.clone());
                    out.push(step(&id, "shell", &command, Some(command.clone()), None, ToolStepStatus::Running));
                }
                "exec_command_end" => {
                    let id = s("call_id");
                    let command = self.commands.get(&id).cloned().unwrap_or_default();
                    let mut output = s("aggregated_output");
                    if output.is_empty() {
                        output = format!("{}{}", s("stdout"), s("stderr"));
                    }
                    let ok = msg.get("exit_code").and_then(Value::as_i64).unwrap_or(0) == 0;
                    let status = if ok { ToolStepStatus::Completed } else { ToolStepStatus::Failed };
                    out.push(step(&id, "shell", &command, Some(command.clone()), Some(output), status));
                }
                "patch_apply_begin" | "patch_apply_end" => {
                    let id = s("call_id");
                    let files: Vec<String> =
                        msg.get("changes").and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default();
                    let done = msg.get("type").and_then(Value::as_str) == Some("patch_apply_end");
                    let ok = msg.get("success").and_then(Value::as_bool).unwrap_or(true);
                    let status = match (done, ok) {
                        (false, _) => ToolStepStatus::Running,
                        (true, true) => ToolStepStatus::Completed,
                        (true, false) => ToolStepStatus::Failed,
                    };
                    let summary = if files.len() == 1 { format!("Edit {}", files[0]) } else { format!("Edit {} files", files.len()) };
                    out.push(step(&id, "apply_patch", &summary, None, Some(files.join("\n")).filter(|_| done), status));
                }
                "token_count" => {
                    let u = msg.pointer("/info/total_token_usage").unwrap_or(msg);
                    let i = u.get("input_tokens").and_then(Value::as_u64);
                    let o = u.get("output_tokens").and_then(Value::as_u64);
                    self.usage(i, o, &mut out, true);
                }
                "error" | "stream_error" => {
                    let m = s("message");
                    if msg.get("type").and_then(Value::as_str) == Some("error") {
                        out.push(AgentEvent::Error(if m.is_empty() { "Codex error".into() } else { m }));
                    }
                }
                _ => {}
            }
            return out;
        }
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        match ty {
            "item.started" | "item.updated" | "item.completed" => {
                if let Some(item) = v.get("item") {
                    self.item(ty, item, &mut out);
                }
            }
            "turn.completed" => {
                let u = v.get("usage").cloned().unwrap_or(Value::Null);
                let i = u.get("input_tokens").and_then(Value::as_u64);
                let o = u.get("output_tokens").and_then(Value::as_u64);
                self.usage(i, o, &mut out, false);
            }
            "turn.failed" => {
                let m = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("Codex turn failed");
                out.push(AgentEvent::Error(m.to_string()));
            }
            "error" => {
                let m = v.get("message").and_then(Value::as_str).unwrap_or("Codex error");
                // Transient reconnect notices are not fatal.
                if !m.to_ascii_lowercase().starts_with("reconnecting") {
                    out.push(AgentEvent::Error(m.to_string()));
                }
            }
            _ => {}
        }
        out
    }
}

pub(crate) fn codex_args(ctx: &TurnCtx) -> Vec<String> {
    let mut args: Vec<String> = vec!["exec".into(), "--json".into(), "--skip-git-repo-check".into()];
    if !ctx.req.model_id.trim().is_empty() {
        args.push("-m".into());
        args.push(ctx.req.model_id.clone());
    }
    match ctx.req.permission_mode {
        PermissionMode::Supervised => {
            args.push("--sandbox".into());
            args.push("read-only".into());
        }
        // `codex exec` is non-interactive: edits inside the workspace are allowed by the
        // sandbox, anything outside it is refused.
        PermissionMode::AutoAcceptEdits => {
            args.push("--sandbox".into());
            args.push("workspace-write".into());
        }
        PermissionMode::FullAccess => args.push("--dangerously-bypass-approvals-and-sandbox".into()),
    }
    if let Some(e) = ctx.effort() {
        args.push("-c".into());
        args.push(format!("model_reasoning_effort=\"{}\"", e.openai_level()));
    }
    if let Some(ep) = &ctx.req.ssh_mcp {
        args.push("-c".into());
        args.push(format!("mcp_servers.star_ssh.url={}", json!(ep.url)));
        args.push("-c".into());
        args.push("mcp_servers.star_ssh.bearer_token_env_var=\"STAR_SSH_MCP_TOKEN\"".into());
    }
    args.extend(ctx.req.provider.args.iter().cloned());
    // `-` = read the prompt from stdin (same as `codex exec --json <prompt>`, but immune to
    // command-line length / quoting limits on Windows).
    args.push("-".into());
    args
}

pub(crate) async fn run_codex(ctx: &TurnCtx) -> Result<()> {
    // Billing safeguard: never silently switch from a ChatGPT subscription login to a stray
    // OPENAI_API_KEY environment variable unless explicitly configured in provider headers.
    let mut env_remove = if ctx.req.provider.headers.contains_key("OPENAI_API_KEY") {
        vec![]
    } else {
        vec!["OPENAI_API_KEY"]
    };
    let (profile_env, profile_remove) = crate::auth::cli_profile_env(&ctx.req.provider);
    env_remove.extend(profile_remove);
    let mut env = profile_env;
    if let Some(ep) = &ctx.req.ssh_mcp {
        env.push(("STAR_SSH_MCP_TOKEN".to_string(), ep.bearer_token.clone()));
    }
    let spec = CliSpec {
        resolved: resolve_for(ctx)?,
        args: codex_args(ctx),
        stdin: Some(cli_prompt(ctx, 400_000)),
        env,
        env_remove,
        label: "Codex".into(),
    };
    run_cli(ctx, spec, Box::new(CodexParser::new())).await
}

// ====================================================================== OpenCode

/// Parser for `opencode run --format json`.
#[derive(Default)]
pub struct OpencodeParser {
    in_tokens: u64,
    out_tokens: u64,
    cost: f64,
    saw_cost: bool,
    emitted_text: bool,
}

impl OpencodeParser {
    pub fn new() -> Self {
        Self::default()
    }
}

impl LineParser for OpencodeParser {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json_line(line) else { return vec![] };
        let mut out = Vec::new();
        let part = v.get("part").cloned().unwrap_or(Value::Null);
        let ty = v
            .get("type")
            .and_then(Value::as_str)
            .or_else(|| part.get("type").and_then(Value::as_str))
            .unwrap_or("");
        match ty {
            "text" => {
                if let Some(t) = part.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    if self.emitted_text && !t.starts_with('\n') {
                        out.push(AgentEvent::TextDelta("\n\n".into()));
                    }
                    self.emitted_text = true;
                    out.push(AgentEvent::TextDelta(t.to_string()));
                }
            }
            "reasoning" | "thinking" => {
                if let Some(t) = part.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    out.push(AgentEvent::ReasoningDelta(format!("{}\n\n", t.trim_end())));
                }
            }
            "tool_use" | "tool" => {
                let id = part
                    .get("callID")
                    .or_else(|| part.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = part.get("tool").and_then(Value::as_str).unwrap_or("tool").to_string();
                let state = part.get("state").cloned().unwrap_or(Value::Null);
                let input = state.get("input").cloned().unwrap_or(Value::Null);
                let summary = state
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| input_summary(&name, &input));
                let (status, output) = match state.get("status").and_then(Value::as_str).unwrap_or("running") {
                    "completed" => (ToolStepStatus::Completed, state.get("output").map(value_text)),
                    "error" => (ToolStepStatus::Failed, state.get("error").map(value_text)),
                    _ => (ToolStepStatus::Running, None),
                };
                let input_s = if input.is_null() { None } else { Some(input.to_string()) };
                out.push(step(&id, &name, &summary, input_s, output, status));
            }
            "step_finish" | "step-finish" => {
                let t = part.get("tokens").cloned().unwrap_or(Value::Null);
                let input = t.get("input").and_then(Value::as_u64).unwrap_or(0)
                    + t.pointer("/cache/read").and_then(Value::as_u64).unwrap_or(0);
                let output = t.get("output").and_then(Value::as_u64).unwrap_or(0)
                    + t.get("reasoning").and_then(Value::as_u64).unwrap_or(0);
                self.in_tokens += input;
                self.out_tokens += output;
                if let Some(c) = part.get("cost").and_then(Value::as_f64) {
                    self.cost += c;
                    self.saw_cost = true;
                }
                out.push(AgentEvent::Usage {
                    input_tokens: Some(self.in_tokens),
                    output_tokens: Some(self.out_tokens),
                    cost_usd: self.saw_cost.then_some(self.cost),
                });
                out.push(AgentEvent::StepBoundary);
            }
            "error" => {
                let e = v.get("error").cloned().unwrap_or(Value::Null);
                let msg = e
                    .pointer("/data/message")
                    .or_else(|| e.get("message"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| e.get("name").and_then(Value::as_str).map(str::to_string))
                    .or_else(|| e.as_str().map(str::to_string))
                    .unwrap_or_else(|| "OpenCode error".into());
                out.push(AgentEvent::Error(msg));
            }
            _ => {}
        }
        out
    }
}

pub(crate) fn opencode_args(ctx: &TurnCtx, prompt: String) -> Vec<String> {
    let mut args: Vec<String> = vec!["run".into(), "--format".into(), "json".into()];
    if !ctx.req.model_id.trim().is_empty() {
        args.push("-m".into());
        args.push(ctx.req.model_id.clone());
    }
    args.extend(ctx.req.provider.args.iter().cloned());
    // A prompt starting with '-' would be parsed as a flag.
    args.push(if prompt.starts_with('-') { format!(" {prompt}") } else { prompt });
    args
}

pub(crate) async fn run_opencode(ctx: &TurnCtx) -> Result<()> {
    let resolved = resolve_for(ctx)?;
    let (mut env, env_remove) = crate::auth::cli_profile_env(&ctx.req.provider);
    if ctx.req.permission_mode == PermissionMode::FullAccess {
        env.push(("OPENCODE_PERMISSION".to_string(), r#"{"edit":"allow","bash":"allow","webfetch":"allow"}"#.to_string()));
    }
    if let Some(ep) = &ctx.req.ssh_mcp {
        let cfg = json!({
            "mcp": {
                "star-ssh": {
                    "type": "remote",
                    "url": ep.url,
                    "headers": {
                        "Authorization": format!("Bearer {}", ep.bearer_token),
                    },
                    "enabled": true,
                }
            }
        });
        env.push(("OPENCODE_CONFIG_CONTENT".to_string(), cfg.to_string()));
    }
    // The prompt goes on the command line, so keep it well inside Windows' 32K limit.
    // `.cmd` / `.ps1` shims are unwrapped by `resolve_command` (node + script / PowerShell
    // -File) so the argument never passes through cmd.exe parsing.
    let spec = CliSpec {
        args: opencode_args(ctx, cli_prompt(ctx, MAX_ARG_PROMPT)),
        resolved,
        stdin: None,
        env,
        env_remove,
        label: "OpenCode".into(),
    };
    run_cli(ctx, spec, Box::new(OpencodeParser::new())).await
}

// ====================================================================== Antigravity (`agy`)

/// Parser for `agy --output-format stream-json` NDJSON events (`init`, `step_update`, `result`).
#[derive(Default)]
pub struct AntigravityParser {
    tools: HashMap<String, (String, String, String)>,
    conversation_id: Option<String>,
    emitted_text: bool,
    last_text_step: Option<u64>,
}

impl AntigravityParser {
    pub fn new() -> Self {
        Self::default()
    }
}

impl LineParser for AntigravityParser {
    fn parse_line(&mut self, line: &str) -> Vec<AgentEvent> {
        let Some(v) = json_line(line) else { return vec![] };
        let mut out = Vec::new();
        let ev = v
            .get("event")
            .or_else(|| v.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match ev {
            "init" => {
                let cid = v
                    .get("conversation_id")
                    .or_else(|| v.pointer("/init/conversation_id"))
                    .and_then(Value::as_str)
                    .filter(|s| crate::subagent_transcript::is_valid_conversation_id(s));
                if let Some(c) = cid {
                    self.conversation_id = Some(c.to_string());
                }
            }
            "step_update" => {
                let u = v.get("step_update").unwrap_or(&v);
                let step_index = u.get("step_index").and_then(Value::as_u64);
                if let Some(td) = u
                    .get("text_delta")
                    .or_else(|| u.get("delta"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    if self.emitted_text && step_index.is_some() && self.last_text_step != step_index {
                        out.push(AgentEvent::StepBoundary);
                    }
                    if step_index.is_some() {
                        self.last_text_step = step_index;
                    }
                    self.emitted_text = true;
                    out.push(AgentEvent::TextDelta(td.to_string()));
                }
                if let Some(rd) = u
                    .get("thinking_delta")
                    .or_else(|| u.get("thought_delta"))
                    .or_else(|| u.get("reasoning_delta"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    out.push(AgentEvent::ReasoningDelta(rd.to_string()));
                }
                let step_type = u.get("step_type").and_then(Value::as_str).unwrap_or("");
                if step_type == "tool" || u.get("tool_info").is_some() || u.get("tool_name").is_some() {
                    let info = u.get("tool_info").unwrap_or(&Value::Null);
                    let id = u
                        .get("tool_call_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| u.get("step_index").and_then(Value::as_u64).map(|i| format!("agy-step-{i}")))
                        .unwrap_or_else(|| "agy-tool".into());
                    let name = info
                        .get("name")
                        .or_else(|| u.get("tool_name"))
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .to_string();
                    let params = info.get("parameters").or_else(|| info.get("input")).unwrap_or(&Value::Null);
                    let summary = if params.is_null() {
                        self.tools
                            .get(&id)
                            .map(|(_, s, _)| s.clone())
                            .unwrap_or_else(|| name.clone())
                    } else {
                        input_summary(&name, params)
                    };
                    let input_s = if params.is_null() {
                        self.tools.get(&id).map(|(_, _, i)| i.clone()).unwrap_or_default()
                    } else {
                        params.to_string()
                    };
                    let state = u.get("state").and_then(Value::as_str).unwrap_or("ACTIVE").to_ascii_uppercase();
                    let status = match state.as_str() {
                        "DONE" | "COMPLETED" | "SUCCESS" => ToolStepStatus::Completed,
                        "ERROR" | "FAILED" | "CANCELED" | "CANCELLED" => ToolStepStatus::Failed,
                        _ => ToolStepStatus::Running,
                    };
                    let output = info
                        .get("output")
                        .or_else(|| info.get("result"))
                        .or_else(|| info.get("error"))
                        .map(value_text)
                        .filter(|s| !s.is_empty());
                    self.tools.insert(id.clone(), (name.clone(), summary.clone(), input_s.clone()));
                    let mut ev_step = step(
                        &id,
                        &name,
                        &summary,
                        Some(input_s).filter(|s| !s.is_empty()),
                        output,
                        status,
                    );
                    if let AgentEvent::ToolStep(ref mut ts) = ev_step {
                        if ts.subagent.is_some() {
                            if let (Some(parent_cid), Some(s_idx)) = (self.conversation_id.as_deref(), step_index) {
                                // Tag parent conversation & step_index so the orchestrator can also
                                // poll/enrich asynchronously if `agy` flushes the transcript a moment later.
                                if ts.input.is_none() {
                                    ts.input = Some(
                                        json!({
                                            "parentConversationId": parent_cid,
                                            "stepIndex": s_idx
                                        })
                                        .to_string(),
                                    );
                                }
                                if let Some(pinfo) = crate::subagent_transcript::read_agy_parent_subagent(parent_cid, s_idx) {
                                    ts.summary = pinfo.role.clone();
                                    if let Some(ref mut sub) = ts.subagent {
                                        sub.role = pinfo.role;
                                        sub.agent_type = pinfo.agent_type;
                                        if !pinfo.prompt.is_empty() {
                                            sub.prompt_preview = truncate(
                                                &pinfo.prompt.split_whitespace().collect::<Vec<_>>().join(" "),
                                                180,
                                            );
                                            sub.full_prompt = Some(pinfo.prompt.clone());
                                            if sub.entries.is_empty() {
                                                sub.entries.push(SubagentChatEntry {
                                                    kind: "prompt".into(),
                                                    title: "Task".into(),
                                                    text: truncate(&pinfo.prompt, 16_000),
                                                    ..Default::default()
                                                });
                                            }
                                        }
                                        if pinfo.model.is_some() {
                                            sub.model_id = pinfo.model.clone();
                                            sub.model_label = pinfo.model;
                                        }
                                        sub.conversation_id = pinfo.child_conversation_id.clone();
                                    }
                                    if let Some(ref child_cid) = pinfo.child_conversation_id {
                                        if let Some(parsed) = crate::subagent_transcript::read_agy_child_transcript(child_cid) {
                                            crate::subagent_transcript::apply_transcript_to_step(ts, &parsed);
                                        } else {
                                            // Async subagent just launched; keep row visibly running until its transcript finishes.
                                            ts.status = ToolStepStatus::Running;
                                            if let Some(ref mut sub) = ts.subagent {
                                                sub.current_action = Some("Starting…".into());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    out.push(ev_step);
                }
            }
            "result" => {
                let r = v.get("result").unwrap_or(&v);
                if let Some(u) = r.get("usage") {
                    let input = u.get("input_tokens").and_then(Value::as_u64);
                    let output = u.get("output_tokens").and_then(Value::as_u64);
                    let cost = r.get("cost_usd").or_else(|| u.get("cost_usd")).and_then(Value::as_f64);
                    if input.is_some() || output.is_some() || cost.is_some() {
                        out.push(AgentEvent::Usage {
                            input_tokens: input,
                            output_tokens: output,
                            cost_usd: cost,
                        });
                    }
                }
                let status = r.get("status").and_then(Value::as_str).unwrap_or("SUCCESS").to_ascii_uppercase();
                let resp = r
                    .get("response")
                    .or_else(|| r.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if status == "ERROR" || status == "FAILED" {
                    let msg = r
                        .get("error")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or(if !resp.is_empty() { Some(resp) } else { None })
                        .unwrap_or("Antigravity run failed");
                    out.push(AgentEvent::Error(msg.to_string()));
                } else if !self.emitted_text && !resp.is_empty() {
                    self.emitted_text = true;
                    out.push(AgentEvent::TextDelta(resp.to_string()));
                }
            }
            "error" => {
                let msg = v
                    .get("message")
                    .or_else(|| v.get("error"))
                    .and_then(Value::as_str)
                    .unwrap_or("Antigravity error");
                out.push(AgentEvent::Error(msg.to_string()));
            }
            _ => {}
        }
        out
    }
}

pub(crate) fn antigravity_args(ctx: &TurnCtx, prompt: String) -> Vec<String> {
    let mut args: Vec<String> = vec!["--output-format".into(), "stream-json".into()];
    if crate::auth::cli_profile_dir(&ctx.req.provider).is_some() {
        // Isolated Antigravity account profile: run an embedded language server so it never
        // attaches to another account's shared `agy server` daemon.
        args.push("--no-server".into());
    }
    if !ctx.req.model_id.trim().is_empty() {
        args.push("--model".into());
        args.push(ctx.req.model_id.clone());
    }
    if let Some(e) = ctx.effort() {
        args.push("--effort".into());
        args.push(e.agy_level(ctx.req.effort.as_deref()).into());
    }
    match ctx.req.permission_mode {
        PermissionMode::Supervised => {}
        PermissionMode::AutoAcceptEdits => {
            args.push("--mode".into());
            args.push("accept-edits".into());
        }
        PermissionMode::FullAccess => {
            args.push("--dangerously-skip-permissions".into());
        }
    }
    args.extend(ctx.req.provider.args.iter().cloned());
    // `agy -p` consumes its immediately following argument as the prompt value.
    args.push("-p".into());
    args.push(prompt);
    args
}

pub(crate) async fn run_antigravity(ctx: &TurnCtx) -> Result<()> {
    let resolved = resolve_for(ctx)?;
    if let Some(ep) = &ctx.req.ssh_mcp {
        sync_agy_ssh_mcp_for_provider(&resolved, ep, Some(&ctx.req.provider)).await;
    }
    let (env, profile_remove) = crate::auth::cli_profile_env(&ctx.req.provider);
    let mut env_remove = if ctx.req.provider.headers.contains_key("GEMINI_API_KEY")
        || ctx.req.provider.headers.contains_key("GOOGLE_API_KEY")
    {
        vec![]
    } else {
        vec!["GEMINI_API_KEY", "GOOGLE_API_KEY"]
    };
    env_remove.extend(profile_remove);
    let spec = CliSpec {
        args: antigravity_args(ctx, cli_prompt(ctx, MAX_ARG_PROMPT)),
        resolved,
        stdin: None,
        env,
        env_remove,
        label: "Antigravity".into(),
    };
    run_cli(ctx, spec, Box::new(AntigravityParser::new())).await
}

/// Convenience used by tests / callers: which parser handles a kind.
pub fn parser_for(kind: &ProviderKind) -> Option<Box<dyn LineParser>> {
    match kind {
        ProviderKind::ClaudeCli => Some(Box::new(ClaudeParser::new())),
        ProviderKind::CodexCli => Some(Box::new(CodexParser::new())),
        ProviderKind::OpencodeCli => Some(Box::new(OpencodeParser::new())),
        ProviderKind::AntigravityCli => Some(Box::new(AntigravityParser::new())),
        _ => None,
    }
}
