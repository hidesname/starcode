//! Local tools for the native (HTTP API) agent loops: `read_file`, `write_file`, `list_dir`,
//! `run_command`, with permission-mode gating through the [`crate::ApprovalGate`].

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use serde_json::{Value, json};
use star_protocol::{PermissionMode, SubagentStepMeta, ToolStep, ToolStepStatus};
use tokio::io::AsyncReadExt;

use crate::{AgentEvent, ProviderRunner, RunRequest, TurnCtx, truncate};

pub const READ_FILE: &str = "read_file";
pub const WRITE_FILE: &str = "write_file";
pub const LIST_DIR: &str = "list_dir";
pub const RUN_COMMAND: &str = "run_command";
pub const WEB_SEARCH: &str = "web_search";
pub const SPAWN_SUBAGENT: &str = "spawn_subagent";
pub const SSH_LIST_HOSTS: &str = "ssh_list_hosts";
pub const SSH_EXEC: &str = "ssh_exec";
pub const SSH_INSTALL: &str = "ssh_install";
pub const SSH_READ_FILE: &str = "ssh_read_file";
pub const SSH_WRITE_FILE: &str = "ssh_write_file";

const MAX_SUBAGENT_DEPTH: u8 = 2;

const MAX_READ_BYTES: usize = 256 * 1024;
const MAX_MODEL_OUTPUT: usize = 48 * 1024;
const MAX_UI_OUTPUT: usize = 16 * 1024;
const MAX_LIST_ENTRIES: usize = 500;
const DEFAULT_CMD_TIMEOUT: u64 = 120;
const MAX_CMD_TIMEOUT: u64 = 900;

/// Provider-neutral tool definition (JSON Schema parameters).
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

/// Tool schemas for Star Code's built-in SSH tools (shared between native HTTP providers and
/// the loopback `/mcp/ssh` MCP server exposed to wrapped CLI harnesses).
pub fn ssh_tool_specs() -> Vec<ToolSpec> {
    tool_specs()
        .into_iter()
        .filter(|s| {
            matches!(
                s.name,
                SSH_LIST_HOSTS | SSH_EXEC | SSH_INSTALL | SSH_READ_FILE | SSH_WRITE_FILE
            )
        })
        .collect()
}

pub fn tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: READ_FILE,
            description: "Read a UTF-8 text file. Optionally restrict to a 1-based inclusive line range.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory or absolute."},
                    "start_line": {"type": "integer", "description": "First line to return (1-based)."},
                    "end_line": {"type": "integer", "description": "Last line to return (inclusive)."}
                },
                "required": ["path"]
            }),
        },
        ToolSpec {
            name: WRITE_FILE,
            description: "Create or overwrite a file with the given full content. Parent directories are created.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory or absolute."},
                    "content": {"type": "string", "description": "The complete new file content."}
                },
                "required": ["path", "content"]
            }),
        },
        ToolSpec {
            name: LIST_DIR,
            description: "List the entries of a directory (directories end with '/').",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Directory path; defaults to the working directory."}
                }
            }),
        },
        ToolSpec {
            name: RUN_COMMAND,
            description: "Run a shell command in the working directory (cmd.exe on Windows, sh elsewhere) and return its exit code, stdout and stderr.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "The command line to execute."},
                    "timeout_secs": {"type": "integer", "description": "Timeout in seconds (default 120, max 900)."}
                },
                "required": ["command"]
            }),
        },
        ToolSpec {
            name: WEB_SEARCH,
            description: "Search the web for up-to-date information and return top titles, URLs, and snippets.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "The web search query."}
                },
                "required": ["query"]
            }),
        },
        ToolSpec {
            name: SPAWN_SUBAGENT,
            description: "Delegate a focused task to an isolated subagent with its own context window and return its report. You may call spawn_subagent multiple times in parallel for independent research or audit tasks.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "role": {"type": "string", "description": "Short 2-5 word role title displayed in the UI (e.g. 'Codebase Auth Auditor', 'Test Runner')."},
                    "prompt": {"type": "string", "description": "Clear, self-contained instructions for the subagent, including what to return."},
                    "mode": {"type": "string", "enum": ["research", "worker"], "description": "'research' (default, read-only codebase & web inspection) or 'worker' (can edit files and run commands subject to permission mode)."},
                    "model": {"type": "string", "description": "Optional model ID override from the same provider; omits to inherit the current model."}
                },
                "required": ["role", "prompt"]
            }),
        },
        ToolSpec {
            name: SSH_LIST_HOSTS,
            description: "List saved SSH servers configured in Star Code (names, user@host:port, detected OS & package manager; secrets omitted).",
            parameters: json!({
                "type": "object",
                "properties": {}
            }),
        },
        ToolSpec {
            name: SSH_EXEC,
            description: "Execute a shell command on a remote server over SSH and return exit code, stdout, and stderr. Accepts either a saved Star Code SSH server name/id, an alias from ~/.ssh/config, or a direct user@host[:port] target (e.g. 'root@203.0.113.10'). Handles key and password auth natively.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "host": {"type": "string", "description": "Saved SSH server name/id, ~/.ssh/config alias, or direct user@host[:port]."},
                    "command": {"type": "string", "description": "Shell command to run on the remote server."},
                    "cwd": {"type": "string", "description": "Optional remote working directory."},
                    "port": {"type": "integer", "description": "Optional SSH port override (default 22)."},
                    "password": {"type": "string", "description": "Optional SSH password if connecting to an unsaved host that requires password auth."},
                    "key_path": {"type": "string", "description": "Optional path to a local SSH private key file."},
                    "sudo": {"type": "boolean", "description": "Run the command with sudo if not connected as root."},
                    "timeout_secs": {"type": "integer", "description": "Timeout in seconds (default 120, max 900)."}
                },
                "required": ["host", "command"]
            }),
        },
        ToolSpec {
            name: SSH_INSTALL,
            description: "Install one or more packages on a remote SSH server using its detected package manager (apt, dnf, yum, apk, pacman, zypper, or brew) non-interactively.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "host": {"type": "string", "description": "Saved SSH server name/id, ~/.ssh/config alias, or direct user@host[:port]."},
                    "packages": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "Package names to install (e.g. [\"nginx\", \"htop\"])."
                    },
                    "port": {"type": "integer", "description": "Optional SSH port override (default 22)."},
                    "password": {"type": "string", "description": "Optional SSH password for an unsaved host."},
                    "update_index": {"type": "boolean", "description": "Update package index first on apt systems (default true)."}
                },
                "required": ["host", "packages"]
            }),
        },
        ToolSpec {
            name: SSH_READ_FILE,
            description: "Read a UTF-8 text file from a remote SSH server, optionally restricting to a 1-based inclusive line range.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "host": {"type": "string", "description": "Saved SSH server name/id, ~/.ssh/config alias, or direct user@host[:port]."},
                    "path": {"type": "string", "description": "Remote file path (e.g. /etc/nginx/nginx.conf)."},
                    "port": {"type": "integer", "description": "Optional SSH port override (default 22)."},
                    "password": {"type": "string", "description": "Optional SSH password for an unsaved host."},
                    "start_line": {"type": "integer", "description": "First line to return (1-based)."},
                    "end_line": {"type": "integer", "description": "Last line to return (inclusive)."}
                },
                "required": ["host", "path"]
            }),
        },
        ToolSpec {
            name: SSH_WRITE_FILE,
            description: "Create or overwrite a UTF-8 file on a remote SSH server (parent directories are created automatically).",
            parameters: json!({
                "type": "object",
                "properties": {
                    "host": {"type": "string", "description": "Saved SSH server name/id, ~/.ssh/config alias, or direct user@host[:port]."},
                    "path": {"type": "string", "description": "Remote file path."},
                    "content": {"type": "string", "description": "Complete new file content."},
                    "port": {"type": "integer", "description": "Optional SSH port override (default 22)."},
                    "password": {"type": "string", "description": "Optional SSH password for an unsaved host."},
                    "sudo": {"type": "boolean", "description": "Write using sudo if writing to root-owned paths as a non-root user."}
                },
                "required": ["host", "path", "content"]
            }),
        },
    ]
}

/// Filter `tool_specs()` according to the current turn's subagent depth & read-only sandbox.
pub(crate) fn tool_specs_for(ctx: &TurnCtx) -> Vec<ToolSpec> {
    tool_specs()
        .into_iter()
        .filter(|spec| {
            if spec.name == SPAWN_SUBAGENT && ctx.req.subagent_depth >= MAX_SUBAGENT_DEPTH {
                return false;
            }
            if ctx.req.read_only_tools {
                return is_read_only_tool(spec.name);
            }
            true
        })
        .collect()
}

fn is_read_only_tool(name: &str) -> bool {
    matches!(
        name,
        READ_FILE | LIST_DIR | WEB_SEARCH | "websearch" | "search_web" | "google_search" | SSH_LIST_HOSTS | SSH_READ_FILE
    )
}

fn is_parallel_safe_tool(name: &str) -> bool {
    is_read_only_tool(name) || name == SPAWN_SUBAGENT
}

/// Execute a batch of tool calls from one assistant turn. Runs calls concurrently when every
/// call in the batch is read-only or a delegated `spawn_subagent`; otherwise runs sequentially
/// to preserve strict file-edit / command ordering.
pub(crate) async fn execute_tool_batch(
    ctx: &TurnCtx,
    calls: &[(String, String, Value)],
) -> Vec<ToolOutcome> {
    if calls.len() > 1 && calls.iter().all(|(_, name, _)| is_parallel_safe_tool(name)) {
        return join_all(
            calls
                .iter()
                .map(|(id, name, args)| execute_tool_value(ctx, id, name, args)),
        )
        .await;
    }
    let mut out = Vec::with_capacity(calls.len());
    for (id, name, args) in calls {
        if ctx.is_cancelled() {
            out.push(ToolOutcome::err("Cancelled"));
            continue;
        }
        out.push(execute_tool_value(ctx, id, name, args).await);
    }
    out
}

/// Parse a raw JSON argument string into a `Value`, or return an error string.
pub(crate) fn parse_tool_args(args_raw: &str) -> Result<Value, String> {
    if args_raw.trim().is_empty() {
        Ok(json!({}))
    } else {
        serde_json::from_str(args_raw).map_err(|e| e.to_string())
    }
}

/// Whether `tool` must be approved under `mode`.
/// * Supervised: writes and commands (local and remote SSH).
/// * AutoAcceptEdits: commands and package installs only.
/// * FullAccess: nothing.
pub fn needs_approval(mode: &PermissionMode, tool: &str) -> bool {
    match mode {
        PermissionMode::Supervised => matches!(
            tool,
            WRITE_FILE | RUN_COMMAND | SSH_EXEC | SSH_INSTALL | SSH_WRITE_FILE
        ),
        PermissionMode::AutoAcceptEdits => {
            matches!(tool, RUN_COMMAND | SSH_EXEC | SSH_INSTALL)
        }
        PermissionMode::FullAccess => false,
    }
}

/// Short human summary of a tool call for the UI.
pub fn summarize(name: &str, args: &Value) -> String {
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        READ_FILE => format!("Read {}", s("path")),
        WRITE_FILE => format!("Write {}", s("path")),
        LIST_DIR => {
            let p = s("path");
            format!("List {}", if p.is_empty() { ".".into() } else { p })
        }
        RUN_COMMAND => s("command"),
        WEB_SEARCH | "websearch" | "search_web" | "google_search" => {
            let q = ["query", "q", "Query", "search_query"]
                .iter()
                .find_map(|k| args.get(*k).and_then(Value::as_str).filter(|v| !v.trim().is_empty()))
                .unwrap_or("");
            if q.is_empty() { "Search web".into() } else { truncate(q, 180) }
        }
        SPAWN_SUBAGENT => {
            let role = s("role");
            if role.trim().is_empty() { "Subagent".into() } else { truncate(role.trim(), 90) }
        }
        SSH_LIST_HOSTS => String::new(),
        SSH_EXEC => format!("{} · {}", s("host"), truncate(&s("command"), 160)),
        SSH_INSTALL => {
            let pkgs: Vec<&str> = args
                .get("packages")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            format!("{}: {}", s("host"), pkgs.join(", "))
        }
        SSH_READ_FILE => format!("{}:{}", s("host"), s("path")),
        SSH_WRITE_FILE => format!("{}:{}", s("host"), s("path")),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct ToolOutcome {
    /// Text returned to the model.
    pub output: String,
    pub is_error: bool,
}

impl ToolOutcome {
    fn ok(output: String) -> Self {
        Self { output, is_error: false }
    }
    fn err(output: impl Into<String>) -> Self {
        Self { output: output.into(), is_error: true }
    }
}

pub(crate) fn resolve_path(cwd: &Path, p: &str) -> PathBuf {
    let p = p.trim();
    let path = Path::new(p);
    if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) }
}

/// Test helper executing a single tool call from raw JSON arguments.
#[cfg(test)]
pub(crate) async fn execute_tool(ctx: &TurnCtx, call_id: &str, name: &str, args_raw: &str) -> ToolOutcome {
    let args: Value = match parse_tool_args(args_raw) {
        Ok(v) => v,
        Err(e) => {
            let outcome = ToolOutcome::err(format!("Invalid JSON arguments for {name}: {e}"));
            let now = now_iso();
            emit_step(ctx, call_id, name, &name.to_string(), Some(args_raw.to_string()), Some(&outcome), Some(now), Some(0), None);
            return outcome;
        }
    };
    execute_tool_value(ctx, call_id, name, &args).await
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(crate) async fn execute_tool_value(ctx: &TurnCtx, call_id: &str, name: &str, args: &Value) -> ToolOutcome {
    let started_at = now_iso();
    let started = Instant::now();

    if name == SPAWN_SUBAGENT {
        return run_subagent_tool(ctx, call_id, args, started_at, started).await;
    }

    let summary = summarize(name, args);
    let input = Some(serde_json::to_string(&redact_tool_args(args)).unwrap_or_default());
    emit_step(ctx, call_id, name, &summary, input.clone(), None, Some(started_at.clone()), None, None);

    if ctx.req.read_only_tools && !is_read_only_tool(name) {
        let outcome = ToolOutcome::err(format!(
            "Tool '{name}' is disabled in read-only research subagent mode."
        ));
        let dur = started.elapsed().as_millis() as u64;
        emit_step(ctx, call_id, name, &summary, input, Some(&outcome), Some(started_at), Some(dur), None);
        return outcome;
    }

    if needs_approval(&ctx.req.permission_mode, name) {
        let cwd = ctx.cwd();
        let approval = match name {
            WRITE_FILE => {
                let content = args.get("content").and_then(Value::as_str).unwrap_or("");
                ctx.new_approval(
                    "Write file",
                    args.get("path").and_then(Value::as_str).unwrap_or(""),
                    Some(truncate(content, 4000)),
                )
            }
            SSH_EXEC => {
                let host = args.get("host").and_then(Value::as_str).unwrap_or("");
                let cmd = args.get("command").and_then(Value::as_str).unwrap_or("");
                let use_sudo = args.get("sudo").and_then(Value::as_bool).unwrap_or(false);
                ctx.new_approval(
                    if use_sudo { "SSH command (sudo)" } else { "SSH command" },
                    cmd,
                    Some(format!("host: {host}")),
                )
            }
            SSH_INSTALL => {
                let host = args.get("host").and_then(Value::as_str).unwrap_or("");
                let pkgs: Vec<&str> = args
                    .get("packages")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                ctx.new_approval(
                    "SSH install packages",
                    &pkgs.join(" "),
                    Some(format!("host: {host}")),
                )
            }
            SSH_WRITE_FILE => {
                let host = args.get("host").and_then(Value::as_str).unwrap_or("");
                let path = args.get("path").and_then(Value::as_str).unwrap_or("");
                let content = args.get("content").and_then(Value::as_str).unwrap_or("");
                ctx.new_approval(
                    "SSH write file",
                    &format!("{host}:{path}"),
                    Some(truncate(content, 4000)),
                )
            }
            _ => ctx.new_approval(
                "Run command",
                args.get("command").and_then(Value::as_str).unwrap_or(""),
                Some(format!("cwd: {}", cwd.display())),
            ),
        };
        if !ctx.ask_approval(approval).await {
            let outcome = ToolOutcome::err(
                "The user declined this action. Do not retry it; choose another approach or ask the user.",
            );
            let dur = started.elapsed().as_millis() as u64;
            emit_step(ctx, call_id, name, &summary, input, Some(&outcome), Some(started_at), Some(dur), None);
            return outcome;
        }
    }

    let outcome = if ctx.is_cancelled() {
        ToolOutcome::err("Cancelled")
    } else {
        run_tool(ctx, name, args).await
    };
    let dur = started.elapsed().as_millis() as u64;
    emit_step(ctx, call_id, name, &summary, input, Some(&outcome), Some(started_at), Some(dur), None);
    ToolOutcome { output: truncate(&outcome.output, MAX_MODEL_OUTPUT), is_error: outcome.is_error }
}

fn run_subagent_tool<'a>(
    ctx: &'a TurnCtx,
    call_id: &'a str,
    args: &'a Value,
    started_at: String,
    started: Instant,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ToolOutcome> + Send + 'a>> {
    Box::pin(async move {
    let role = args
        .get("role")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Subagent")
        .to_string();
    let prompt = args
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let mode = args
        .get("mode")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|m| m == "research" || m == "worker")
        .unwrap_or_else(|| "research".to_string());
    let model_id = args
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| ctx.req.model_id.clone());
    let model_label = ctx
        .req
        .provider
        .models
        .iter()
        .find(|m| m.id == model_id)
        .map(|m| m.label.clone())
        .unwrap_or_else(|| model_id.clone());

    let prompt_preview = truncate(
        &prompt.split_whitespace().collect::<Vec<_>>().join(" "),
        180,
    );
    let mut meta = SubagentStepMeta {
        role: role.clone(),
        agent_type: mode.clone(),
        model_id: Some(model_id.clone()),
        model_label: Some(model_label),
        provider_id: Some(ctx.req.provider.id.clone()),
        prompt_preview,
        tool_count: 0,
        child_steps: Vec::new(),
    };
    let input = Some(serde_json::to_string(&redact_tool_args(args)).unwrap_or_default());

    if prompt.is_empty() {
        let outcome = ToolOutcome::err("spawn_subagent requires a non-empty 'prompt'.");
        emit_step(ctx, call_id, SPAWN_SUBAGENT, &role, input, Some(&outcome), Some(started_at), Some(0), Some(meta));
        return outcome;
    }
    if ctx.req.subagent_depth >= MAX_SUBAGENT_DEPTH {
        let outcome = ToolOutcome::err("Maximum subagent nesting depth reached; complete the task directly.");
        emit_step(ctx, call_id, SPAWN_SUBAGENT, &role, input, Some(&outcome), Some(started_at), Some(0), Some(meta));
        return outcome;
    }

    emit_step(ctx, call_id, SPAWN_SUBAGENT, &role, input.clone(), None, Some(started_at.clone()), None, Some(meta.clone()));

    let read_only = mode == "research";
    let mode_note = if read_only {
        "You are running in read-only research mode (read_file, list_dir, web_search, ssh_list_hosts, ssh_read_file only)."
    } else {
        "You have full workspace tool access subject to the user's permission mode."
    };
    let system_override = format!(
        "You are a delegated Star Code subagent with role '{role}'.\n\
         Working directory: {}\nOperating system: {}\n\
         {mode_note}\n\
         Complete the delegated task thoroughly and concisely. Return a direct, structured report \
         with exact file paths, line references, or concrete findings for the parent agent.",
        ctx.cwd().display(),
        std::env::consts::OS
    );

    let child_req = RunRequest {
        thread_id: ctx.req.thread_id.clone(),
        run_id: format!("{}-sub-{}", ctx.req.run_id, uuid::Uuid::new_v4().simple()),
        cwd: ctx.req.cwd.clone(),
        provider: ctx.req.provider.clone(),
        model_id,
        effort: ctx.req.effort.clone(),
        permission_mode: ctx.req.permission_mode.clone(),
        history: Vec::new(),
        user_prompt: prompt,
        ssh_hosts: ctx.req.ssh_hosts.clone(),
        ssh_mcp: ctx.req.ssh_mcp.clone(),
        subagent_depth: ctx.req.subagent_depth + 1,
        read_only_tools: read_only,
        system_override: Some(system_override),
        custom_instructions: None,
    };

    let (child_tx, mut child_rx) = tokio::sync::mpsc::unbounded_channel();
    let runner = ProviderRunner::from_http(ctx.http.clone());
    let gate = ctx.gate.clone();
    let cancel = ctx.cancel.clone();
    let child_handle = tokio::spawn(async move {
        Box::pin(runner.run_turn(child_req, child_tx, gate, cancel)).await
    });

    let mut final_text = String::new();
    let mut child_err: Option<String> = None;
    let mut seen_steps: std::collections::HashSet<String> = std::collections::HashSet::new();

    while let Some(ev) = child_rx.recv().await {
        match ev {
            AgentEvent::TextDelta(t) => final_text.push_str(&t),
            AgentEvent::StepBoundary => {
                if !final_text.is_empty() && !final_text.ends_with('\n') {
                    final_text.push_str("\n\n");
                }
            }
            AgentEvent::ToolStep(st) => {
                if seen_steps.insert(st.id.clone()) {
                    meta.tool_count += 1;
                    let line = if st.summary.trim().is_empty() {
                        st.name.clone()
                    } else {
                        truncate(st.summary.trim(), 120)
                    };
                    if meta.child_steps.len() < 24 {
                        meta.child_steps.push(line);
                    }
                    emit_step(
                        ctx,
                        call_id,
                        SPAWN_SUBAGENT,
                        &role,
                        input.clone(),
                        None,
                        Some(started_at.clone()),
                        None,
                        Some(meta.clone()),
                    );
                }
            }
            AgentEvent::Error(e) => child_err = Some(e),
            AgentEvent::Done => break,
            AgentEvent::ReasoningDelta(_) | AgentEvent::ApprovalNeeded(_) | AgentEvent::Usage { .. } => {}
        }
    }

    if let Err(join_err) = child_handle.await {
        child_err.get_or_insert_with(|| format!("Subagent task panicked: {join_err}"));
    }

    let dur = started.elapsed().as_millis().max(1) as u64;
    let outcome = if ctx.is_cancelled() {
        ToolOutcome::err("Subagent cancelled")
    } else if let Some(err) = child_err {
        ToolOutcome::err(format!("Subagent '{role}' failed: {err}"))
    } else if final_text.trim().is_empty() {
        ToolOutcome::ok(format!("Subagent '{role}' completed with no text output."))
    } else {
        ToolOutcome::ok(final_text.trim().to_string())
    };

    emit_step(
        ctx,
        call_id,
        SPAWN_SUBAGENT,
        &role,
        input,
        Some(&outcome),
        Some(started_at),
        Some(dur),
        Some(meta),
    );
    ToolOutcome {
        output: truncate(&outcome.output, MAX_MODEL_OUTPUT),
        is_error: outcome.is_error,
    }
    })
}

#[allow(clippy::too_many_arguments)]
fn emit_step(
    ctx: &TurnCtx,
    id: &str,
    name: &str,
    summary: &str,
    input: Option<String>,
    done: Option<&ToolOutcome>,
    started_at: Option<String>,
    duration_ms: Option<u64>,
    subagent: Option<SubagentStepMeta>,
) {
    let (status, output) = match done {
        None => (ToolStepStatus::Running, None),
        Some(o) => (
            if o.is_error { ToolStepStatus::Failed } else { ToolStepStatus::Completed },
            Some(truncate(&o.output, MAX_UI_OUTPUT)),
        ),
    };
    ctx.emit(AgentEvent::ToolStep(ToolStep {
        id: id.to_string(),
        name: name.to_string(),
        summary: summary.to_string(),
        input,
        output,
        status,
        started_at,
        duration_ms,
        subagent,
    }));
}

async fn run_tool(ctx: &TurnCtx, name: &str, args: &Value) -> ToolOutcome {
    let cwd = ctx.cwd();
    let str_arg = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
    match name {
        READ_FILE => {
            let Some(path) = str_arg("path") else { return ToolOutcome::err("missing 'path'") };
            let start = args.get("start_line").and_then(Value::as_u64);
            let end = args.get("end_line").and_then(Value::as_u64);
            read_file(&resolve_path(&cwd, &path), start, end).await
        }
        WRITE_FILE => {
            let Some(path) = str_arg("path") else { return ToolOutcome::err("missing 'path'") };
            let content = str_arg("content").unwrap_or_default();
            write_file(&resolve_path(&cwd, &path), &content).await
        }
        LIST_DIR => {
            let path = str_arg("path").filter(|p| !p.trim().is_empty()).unwrap_or_else(|| ".".into());
            list_dir(&resolve_path(&cwd, &path)).await
        }
        RUN_COMMAND => {
            let Some(command) = str_arg("command").filter(|c| !c.trim().is_empty()) else {
                return ToolOutcome::err("missing 'command'");
            };
            let timeout = args
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_CMD_TIMEOUT)
                .clamp(1, MAX_CMD_TIMEOUT);
            run_command(ctx, &cwd, &command, Duration::from_secs(timeout)).await
        }
        WEB_SEARCH | "websearch" | "search_web" | "google_search" => {
            let query = ["query", "q", "Query", "search_query"]
                .iter()
                .find_map(|k| args.get(*k).and_then(Value::as_str).filter(|v| !v.trim().is_empty()))
                .map(str::to_string);
            let Some(query) = query else {
                return ToolOutcome::err("missing 'query'");
            };
            web_search(ctx, &query).await
        }
        SSH_LIST_HOSTS => ssh_list_hosts(ctx),
        SSH_EXEC => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'host'");
            };
            let Some(command) = str_arg("command").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'command'");
            };
            let Some(host) = resolve_ssh_host(ctx, &host_q, args) else {
                return ToolOutcome::err(unknown_ssh_host_msg(ctx, &host_q));
            };
            let remote_cwd = str_arg("cwd");
            let use_sudo = args.get("sudo").and_then(Value::as_bool).unwrap_or(false);
            let timeout = args
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_CMD_TIMEOUT)
                .clamp(1, MAX_CMD_TIMEOUT);
            ssh_exec_tool(ctx, &host, &command, remote_cwd.as_deref(), use_sudo, Duration::from_secs(timeout)).await
        }
        SSH_INSTALL => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'host'");
            };
            let packages: Vec<String> = args
                .get("packages")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if packages.is_empty() {
                return ToolOutcome::err("missing non-empty 'packages' array");
            }
            let Some(host) = resolve_ssh_host(ctx, &host_q, args) else {
                return ToolOutcome::err(unknown_ssh_host_msg(ctx, &host_q));
            };
            let update_index = args.get("update_index").and_then(Value::as_bool).unwrap_or(true);
            ssh_install_tool(ctx, &host, &packages, update_index).await
        }
        SSH_READ_FILE => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'host'");
            };
            let Some(path) = str_arg("path").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'path'");
            };
            let Some(host) = resolve_ssh_host(ctx, &host_q, args) else {
                return ToolOutcome::err(unknown_ssh_host_msg(ctx, &host_q));
            };
            let start = args.get("start_line").and_then(Value::as_u64);
            let end = args.get("end_line").and_then(Value::as_u64);
            match tokio::select! {
                biased;
                _ = ctx.cancelled() => return ToolOutcome::err("Cancelled"),
                r = star_workspace::ssh::read_remote_file(&host, &path, start, end) => r,
            } {
                Ok(text) => ToolOutcome::ok(truncate(&text, MAX_READ_BYTES)),
                Err(e) => ToolOutcome::err(format_ssh_err(&host, &e)),
            }
        }
        SSH_WRITE_FILE => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'host'");
            };
            let Some(path) = str_arg("path").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'path'");
            };
            let content = str_arg("content").unwrap_or_default();
            let use_sudo = args.get("sudo").and_then(Value::as_bool).unwrap_or(false);
            let Some(host) = resolve_ssh_host(ctx, &host_q, args) else {
                return ToolOutcome::err(unknown_ssh_host_msg(ctx, &host_q));
            };
            match tokio::select! {
                biased;
                _ = ctx.cancelled() => return ToolOutcome::err("Cancelled"),
                r = star_workspace::ssh::write_remote_file(&host, &path, &content, use_sudo) => r,
            } {
                Ok(msg) => ToolOutcome::ok(msg),
                Err(e) => ToolOutcome::err(format_ssh_err(&host, &e)),
            }
        }
        other => ToolOutcome::err(format!(
            "Unknown tool '{other}'. Do not call '{other}' again. Available tools: read_file, write_file, list_dir, run_command, web_search, ssh_list_hosts, ssh_exec, ssh_install, ssh_read_file, ssh_write_file."
        )),
    }
}

fn redact_tool_args(args: &Value) -> Value {
    match args {
        Value::Object(map) => {
            let mut clean = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                if matches!(k.as_str(), "password" | "passphrase") {
                    clean.insert(k.clone(), Value::String("••••••••".into()));
                } else {
                    clean.insert(k.clone(), v.clone());
                }
            }
            Value::Object(clean)
        }
        other => other.clone(),
    }
}

fn resolve_ssh_host(ctx: &TurnCtx, query: &str, args: &Value) -> Option<star_protocol::SshHostConfig> {
    resolve_ssh_host_from_list(&ctx.req.ssh_hosts, query, args)
}

/// Resolve an SSH target from saved Star Code servers, `~/.ssh/config`, or an ad-hoc `user@host[:port]` string.
pub fn resolve_ssh_host_from_list(
    saved_hosts: &[star_protocol::SshHostConfig],
    query: &str,
    args: &Value,
) -> Option<star_protocol::SshHostConfig> {
    let q = query.trim();
    let lower = q.to_ascii_lowercase();
    let override_port = args.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).filter(|&p| p > 0);
    let override_password = args.get("password").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let override_key = args.get("key_path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);

    let apply_overrides = |mut cfg: star_protocol::SshHostConfig| {
        if let Some(p) = override_port {
            cfg.port = p;
        }
        if let Some(k) = override_key.clone() {
            cfg.private_key_path = Some(k);
        }
        if let Some(pw) = override_password.clone() {
            cfg.password = Some(pw);
            cfg.auth_kind = star_protocol::SshAuthKind::Password;
        }
        cfg
    };

    // 1. Saved SSH servers in Star Code.
    if let Some(saved) = saved_hosts
        .iter()
        .find(|h| h.id == q)
        .or_else(|| saved_hosts.iter().find(|h| h.name.to_ascii_lowercase() == lower))
        .or_else(|| {
            saved_hosts.iter().find(|h| {
                let hp = format!("{}:{}", h.host, h.port).to_ascii_lowercase();
                let uh = format!("{}@{}", h.username, h.host).to_ascii_lowercase();
                let uhp = format!("{}@{}:{}", h.username, h.host, h.port).to_ascii_lowercase();
                h.host.to_ascii_lowercase() == lower || hp == lower || uh == lower || uhp == lower
            })
        })
        .cloned()
    {
        return Some(apply_overrides(saved));
    }

    // 2. Local ~/.ssh/config alias match.
    for cand in star_workspace::ssh::discover_ssh_config_hosts() {
        let uh = format!("{}@{}", cand.username, cand.host).to_ascii_lowercase();
        if cand.alias.to_ascii_lowercase() == lower || cand.host.to_ascii_lowercase() == lower || uh == lower {
            return Some(apply_overrides(star_protocol::SshHostConfig {
                id: format!("ssh-config-{}", cand.alias),
                name: cand.alias,
                host: cand.host,
                port: cand.port,
                username: cand.username,
                auth_kind: star_protocol::SshAuthKind::Key,
                private_key_path: cand.private_key_path,
                passphrase: None,
                password: None,
                default_path: None,
                host_fingerprint: None,
                notes: String::new(),
                last_connected_at: None,
                last_os: None,
                last_pkg_manager: None,
                created_at: String::new(),
                updated_at: String::new(),
            }));
        }
    }

    // 3. Direct ad-hoc target: `user@host[:port]` or `host[:port]` (IP/FQDN/localhost).
    let raw = q.strip_prefix("ssh://").unwrap_or(q);
    let (user_opt, host_port) = match raw.rsplit_once('@') {
        Some((u, hp)) if !u.trim().is_empty() && !hp.trim().is_empty() => (Some(u.trim()), hp.trim()),
        _ => (None, raw),
    };
    let (host_str, parsed_port) = if let Some(rest) = host_port.strip_prefix('[') {
        // Bracketed IPv6: [::1]:2222
        if let Some((h, after)) = rest.split_once(']') {
            let p = after.strip_prefix(':').and_then(|s| s.parse::<u16>().ok());
            (h, p)
        } else {
            return None;
        }
    } else if host_port.matches(':').count() == 1 {
        let (h, p_str) = host_port.split_once(':')?;
        let p = p_str.parse::<u16>().ok()?;
        (h.trim(), Some(p))
    } else {
        (host_port, None)
    };
    let looks_like_target = user_opt.is_some()
        || host_str.eq_ignore_ascii_case("localhost")
        || host_str.contains('.')
        || host_str.contains(':');
    if !looks_like_target || host_str.is_empty() || host_str.chars().any(char::is_whitespace) {
        return None;
    }
    let username = user_opt
        .map(str::to_string)
        .or_else(|| args.get("username").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
        .unwrap_or_else(|| "root".into());
    Some(apply_overrides(star_protocol::SshHostConfig {
        id: format!("adhoc-{username}@{host_str}"),
        name: format!("{username}@{host_str}"),
        host: host_str.to_string(),
        port: parsed_port.unwrap_or(22),
        username,
        auth_kind: if override_password.is_some() {
            star_protocol::SshAuthKind::Password
        } else {
            star_protocol::SshAuthKind::Key
        },
        private_key_path: None,
        passphrase: None,
        password: None,
        default_path: None,
        host_fingerprint: None,
        notes: String::new(),
        last_connected_at: None,
        last_os: None,
        last_pkg_manager: None,
        created_at: String::new(),
        updated_at: String::new(),
    }))
}

fn unknown_ssh_host_msg(ctx: &TurnCtx, query: &str) -> String {
    if ctx.req.ssh_hosts.is_empty() {
        format!(
            "No SSH servers are configured in Star Code yet (looked for '{query}'). Ask the user to add the server in the SSH sidebar section."
        )
    } else {
        let names: Vec<String> = ctx
            .req
            .ssh_hosts
            .iter()
            .map(|h| format!("{} ({}@{}:{})", h.name, h.username, h.host, h.port))
            .collect();
        format!(
            "SSH server '{query}' not found. Configured servers: {}",
            names.join(", ")
        )
    }
}

fn ssh_list_hosts(ctx: &TurnCtx) -> ToolOutcome {
    if ctx.req.ssh_hosts.is_empty() {
        return ToolOutcome::ok(
            "No saved SSH servers in Star Code yet. You can still call ssh_exec directly with user@host[:port] (uses local ~/.ssh keys or an optional password parameter), or ask the user to save the server in the SSH sidebar section.".into(),
        );
    }
    let views: Vec<star_protocol::SshHostView> =
        ctx.req.ssh_hosts.iter().map(|h| h.to_view()).collect();
    ToolOutcome::ok(serde_json::to_string_pretty(&views).unwrap_or_default())
}

pub fn format_ssh_err(host: &star_protocol::SshHostConfig, err: &anyhow::Error) -> String {
    let msg = format!("{err:#}");
    if host.id.starts_with("adhoc-")
        && host.password.is_none()
        && msg.to_ascii_lowercase().contains("authentication failed")
    {
        format!(
            "{msg}. This server is not saved in Star Code yet and local SSH key auth failed — ask the user to add '{}@{}:{}' in the SSH sidebar (with Password or SSH Key) or provide the password/key path.",
            host.username, host.host, host.port
        )
    } else {
        msg
    }
}

async fn ssh_exec_tool(
    ctx: &TurnCtx,
    host: &star_protocol::SshHostConfig,
    command: &str,
    cwd: Option<&str>,
    use_sudo: bool,
    timeout: Duration,
) -> ToolOutcome {
    let res = tokio::select! {
        biased;
        _ = ctx.cancelled() => return ToolOutcome::err("Cancelled"),
        r = star_workspace::ssh::exec_command(host, command, cwd, use_sudo, Some(timeout)) => r,
    };
    match res {
        Ok((out, _)) => format_ssh_exec_outcome(out),
        Err(e) => ToolOutcome::err(format_ssh_err(host, &e)),
    }
}

async fn ssh_install_tool(
    ctx: &TurnCtx,
    host: &star_protocol::SshHostConfig,
    packages: &[String],
    update_index: bool,
) -> ToolOutcome {
    let res = tokio::select! {
        biased;
        _ = ctx.cancelled() => return ToolOutcome::err("Cancelled"),
        r = star_workspace::ssh::install_packages(host, packages, update_index) => r,
    };
    match res {
        Ok((out, _)) => format_ssh_exec_outcome(out),
        Err(e) => ToolOutcome::err(format_ssh_err(host, &e)),
    }
}

fn format_ssh_exec_outcome(out: star_protocol::SshExecResult) -> ToolOutcome {
    let mut text = format!("exit_code: {} ({}ms)\n", out.exit_code, out.duration_ms);
    if !out.stdout.is_empty() {
        text.push_str("--- stdout ---\n");
        text.push_str(&out.stdout);
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    if !out.stderr.is_empty() {
        text.push_str("--- stderr ---\n");
        text.push_str(&out.stderr);
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    if out.exit_code == 0 {
        ToolOutcome::ok(text)
    } else {
        ToolOutcome::err(text)
    }
}

pub(crate) async fn read_file(path: &Path, start: Option<u64>, end: Option<u64>) -> ToolOutcome {
    let bytes = match tokio::fs::read(path).await {
        Ok(b) => b,
        Err(e) => return ToolOutcome::err(format!("Cannot read {}: {e}", path.display())),
    };
    let text = String::from_utf8_lossy(&bytes);
    if start.is_some() || end.is_some() {
        let s = start.unwrap_or(1).max(1) as usize;
        let lines: Vec<&str> = text.lines().collect();
        let e = end.map(|e| e as usize).unwrap_or(lines.len()).min(lines.len());
        if s > e {
            return ToolOutcome::ok(format!("(no lines in range; file has {} lines)", lines.len()));
        }
        return ToolOutcome::ok(truncate(&lines[s - 1..e].join("\n"), MAX_READ_BYTES));
    }
    ToolOutcome::ok(truncate(&text, MAX_READ_BYTES))
}

pub(crate) async fn write_file(path: &Path, content: &str) -> ToolOutcome {
    if let Some(parent) = path.parent() {
        if let Err(e) = tokio::fs::create_dir_all(parent).await {
            return ToolOutcome::err(format!("Cannot create {}: {e}", parent.display()));
        }
    }
    match tokio::fs::write(path, content).await {
        Ok(()) => ToolOutcome::ok(format!("Wrote {} bytes to {}", content.len(), path.display())),
        Err(e) => ToolOutcome::err(format!("Cannot write {}: {e}", path.display())),
    }
}

pub(crate) async fn list_dir(path: &Path) -> ToolOutcome {
    let mut rd = match tokio::fs::read_dir(path).await {
        Ok(r) => r,
        Err(e) => return ToolOutcome::err(format!("Cannot list {}: {e}", path.display())),
    };
    let mut entries = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let mut name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
            name.push('/');
        }
        entries.push(name);
    }
    entries.sort_by_key(|a| a.to_lowercase());
    let total = entries.len();
    entries.truncate(MAX_LIST_ENTRIES);
    let mut out = entries.join("\n");
    if total > MAX_LIST_ENTRIES {
        out.push_str(&format!("\n... and {} more entries", total - MAX_LIST_ENTRIES));
    }
    if out.is_empty() {
        out = "(empty directory)".into();
    }
    ToolOutcome::ok(out)
}

/// Build a shell command for `command` (cmd.exe /S /C on Windows so the line is passed
/// verbatim, `sh -c` elsewhere).
pub(crate) fn shell_command(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = tokio::process::Command::new("cmd.exe");
        c.as_std_mut().raw_arg(format!("/D /S /C \"{command}\""));
        c.as_std_mut().creation_flags(crate::cli::CREATE_NO_WINDOW);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(command);
        c
    }
}

async fn run_command(ctx: &TurnCtx, cwd: &Path, command: &str, timeout: Duration) -> ToolOutcome {
    let mut cmd = shell_command(command);
    cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ToolOutcome::err(format!("Failed to start command: {e}")),
    };
    let pid = child.id();
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_task = tokio::spawn(async move {
        let mut b = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.read_to_end(&mut b).await;
        }
        b
    });
    let err_task = tokio::spawn(async move {
        let mut b = Vec::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.read_to_end(&mut b).await;
        }
        b
    });
    enum End {
        Exited(std::io::Result<std::process::ExitStatus>),
        Timeout,
        Cancelled,
    }
    let end = tokio::select! {
        biased;
        _ = ctx.cancelled() => End::Cancelled,
        r = tokio::time::timeout(timeout, child.wait()) => match r {
            Ok(st) => End::Exited(st),
            Err(_) => End::Timeout,
        },
    };
    if !matches!(end, End::Exited(_)) {
        crate::cli::kill_tree(pid, &mut child).await;
    }
    let stdout = String::from_utf8_lossy(&out_task.await.unwrap_or_default()).to_string();
    let stderr = String::from_utf8_lossy(&err_task.await.unwrap_or_default()).to_string();
    let mut out = String::new();
    let is_error = match &end {
        End::Exited(Ok(st)) => {
            out.push_str(&format!("exit code: {}\n", st.code().map(|c| c.to_string()).unwrap_or_else(|| "signal".into())));
            !st.success()
        }
        End::Exited(Err(e)) => {
            out.push_str(&format!("failed waiting for command: {e}\n"));
            true
        }
        End::Timeout => {
            out.push_str(&format!("command timed out after {}s and was killed\n", timeout.as_secs()));
            true
        }
        End::Cancelled => {
            out.push_str("command cancelled\n");
            true
        }
    };
    if !stdout.trim().is_empty() {
        out.push_str("stdout:\n");
        out.push_str(&truncate(stdout.trim_end(), MAX_MODEL_OUTPUT / 2));
        out.push('\n');
    }
    if !stderr.trim().is_empty() {
        out.push_str("stderr:\n");
        out.push_str(&truncate(stderr.trim_end(), MAX_MODEL_OUTPUT / 2));
        out.push('\n');
    }
    ToolOutcome { output: out.trim_end().to_string(), is_error }
}

fn percent_encode_query(q: &str) -> String {
    let mut out = String::with_capacity(q.len() * 2);
    for b in q.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push_str(&format!("%{other:02X}"));
            }
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(s) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(s, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_ddg_html(html: &str, max: usize) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut rest = html;
    while results.len() < max {
        let Some(pos) = rest.find("class=\"result__a\"") else { break };
        let after = &rest[pos..];
        let href = after
            .find("href=\"")
            .and_then(|h| {
                let s = &after[h + 6..];
                s.find('"').map(|e| &s[..e])
            })
            .unwrap_or("");
        let decoded_url = if let Some(u) = href.find("uddg=") {
            let tail = &href[u + 5..];
            let end = tail.find('&').unwrap_or(tail.len());
            percent_decode(&tail[..end])
        } else if href.starts_with("//") {
            format!("https:{href}")
        } else {
            href.replace("&amp;", "&")
        };

        let title = after
            .find('>')
            .and_then(|gt| {
                let s = &after[gt + 1..];
                s.find("</a>").map(|e| strip_html_tags(&s[..e]))
            })
            .unwrap_or_default();

        let chunk_end = after[1..].find("class=\"result__a\"").map(|p| p + 1).unwrap_or(after.len());
        let chunk = &after[..chunk_end];
        let snippet = chunk
            .find("class=\"result__snippet\"")
            .and_then(|sp| {
                let s = &chunk[sp..];
                let gt = s.find('>')?;
                let inner = &s[gt + 1..];
                let end = inner.find("</a>").or_else(|| inner.find("</div>")).unwrap_or(inner.len().min(600));
                Some(strip_html_tags(&inner[..end]))
            })
            .unwrap_or_default();

        if !title.is_empty() && !decoded_url.is_empty() {
            results.push((title, decoded_url, snippet));
        }
        rest = &after[chunk_end..];
    }
    results
}

async fn web_search(ctx: &TurnCtx, query: &str) -> ToolOutcome {
    let encoded = percent_encode_query(query.trim());
    let ddg_url = format!("https://html.duckduckgo.com/html/?q={encoded}");
    let req = ctx
        .http
        .get(&ddg_url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        )
        .timeout(Duration::from_secs(15));

    let resp = tokio::select! {
        biased;
        _ = ctx.cancelled() => return ToolOutcome::err("Search cancelled"),
        r = req.send() => r,
    };

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(html) = r.text().await {
                let hits = parse_ddg_html(&html, 6);
                if !hits.is_empty() {
                    let formatted = hits
                        .into_iter()
                        .enumerate()
                        .map(|(i, (title, url, snippet))| {
                            if snippet.is_empty() {
                                format!("{}. {}\n   {}", i + 1, title, url)
                            } else {
                                format!("{}. {}\n   {}\n   {}", i + 1, title, url, snippet)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    return ToolOutcome::ok(formatted);
                }
            }
        }
    }

    // Fallback to Wikipedia OpenSearch JSON API when DuckDuckGo returns no hits or blocks automated queries.
    let wiki_url = format!(
        "https://en.wikipedia.org/w/api.php?action=opensearch&search={encoded}&limit=6&namespace=0&format=json"
    );
    let wiki_req = ctx
        .http
        .get(&wiki_url)
        .header("User-Agent", "StarCode/0.1")
        .timeout(Duration::from_secs(12));
    if let Ok(r) = wiki_req.send().await {
        if let Ok(Value::Array(arr)) = r.json::<Value>().await {
            let titles = arr.get(1).and_then(Value::as_array);
            let descs = arr.get(2).and_then(Value::as_array);
            let links = arr.get(3).and_then(Value::as_array);
            if let (Some(ts), Some(ls)) = (titles, links) {
                let mut lines = Vec::new();
                for (i, t) in ts.iter().enumerate() {
                    let title = t.as_str().unwrap_or("");
                    let link = ls.get(i).and_then(Value::as_str).unwrap_or("");
                    let desc = descs
                        .and_then(|d| d.get(i))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !title.is_empty() {
                        if desc.is_empty() {
                            lines.push(format!("{}. {}\n   {}", i + 1, title, link));
                        } else {
                            lines.push(format!("{}. {}\n   {}\n   {}", i + 1, title, link, desc));
                        }
                    }
                }
                if !lines.is_empty() {
                    return ToolOutcome::ok(lines.join("\n\n"));
                }
            }
        }
    }

    ToolOutcome::ok(format!(
        "No live web search results were returned for \"{query}\". Answer directly using your knowledge without retrying web search."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AutoDecline, RunRequest};
    use star_protocol::{ProviderCapabilities, ProviderConfig, ProviderKind, SshAuthKind, SshHostConfig};
    use std::sync::Arc;
    use tokio::sync::{mpsc, watch};

    fn make_ctx(ssh_hosts: Vec<SshHostConfig>) -> TurnCtx {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (_cancel_tx, cancel) = watch::channel(false);
        TurnCtx {
            req: RunRequest {
                thread_id: "t1".into(),
                run_id: "r1".into(),
                cwd: None,
                provider: ProviderConfig {
                    id: "p1".into(),
                    name: "Test".into(),
                    kind: ProviderKind::OpenaiCompatible,
                    enabled: true,
                    base_url: None,
                    api_key: None,
                    command: None,
                    args: vec![],
                    headers: Default::default(),
                    models: vec![],
                    capabilities: ProviderCapabilities::default(),
                },
                model_id: "test-model".into(),
                effort: None,
                permission_mode: PermissionMode::Supervised,
                history: vec![],
                user_prompt: String::new(),
                ssh_hosts,
                ssh_mcp: None,
                subagent_depth: 0,
                read_only_tools: false,
                system_override: None,
                custom_instructions: None,
            },
            tx,
            gate: Arc::new(AutoDecline),
            cancel,
            http: reqwest::Client::new(),
        }
    }

    #[test]
    fn resolves_adhoc_and_saved_ssh_targets() {
        let ctx = make_ctx(vec![]);
        let adhoc = resolve_ssh_host(&ctx, "root@203.0.113.10", &json!({})).expect("ad-hoc IP");
        assert_eq!(adhoc.username, "root");
        assert_eq!(adhoc.host, "203.0.113.10");
        assert_eq!(adhoc.port, 22);
        assert_eq!(adhoc.auth_kind, SshAuthKind::Key);

        let custom = resolve_ssh_host(
            &ctx,
            "ubuntu@10.0.0.5:2222",
            &json!({ "password": "secret" }),
        )
        .expect("ad-hoc with port and password");
        assert_eq!(custom.username, "ubuntu");
        assert_eq!(custom.host, "10.0.0.5");
        assert_eq!(custom.port, 2222);
        assert_eq!(custom.auth_kind, SshAuthKind::Password);
        assert_eq!(custom.password.as_deref(), Some("secret"));

        // Plain non-host alias should not resolve when unsaved (unless present in ~/.ssh/config).
        assert!(resolve_ssh_host(&ctx, "not a host", &json!({})).is_none());
    }

    #[test]
    fn redacts_ssh_secrets_and_summarizes_cleanly() {
        let redacted = redact_tool_args(&json!({
            "host": "root@203.0.113.10",
            "command": "whoami",
            "password": "my-secret-password",
            "passphrase": "key-passphrase"
        }));
        assert_eq!(redacted["password"], "••••••••");
        assert_eq!(redacted["passphrase"], "••••••••");
        assert_eq!(redacted["command"], "whoami");

        assert_eq!(summarize(SSH_LIST_HOSTS, &json!({})), "");
        assert_eq!(
            summarize(SSH_EXEC, &json!({ "host": "root@203.0.113.10", "command": "whoami" })),
            "root@203.0.113.10 · whoami"
        );
    }

    #[test]
    fn subagent_tool_visibility_respects_depth_and_read_only() {
        let mut ctx = make_ctx(vec![]);
        let top_names: Vec<&str> = tool_specs_for(&ctx).into_iter().map(|s| s.name).collect();
        assert!(top_names.contains(&SPAWN_SUBAGENT));
        assert!(top_names.contains(&WRITE_FILE));

        ctx.req.read_only_tools = true;
        let ro_names: Vec<&str> = tool_specs_for(&ctx).into_iter().map(|s| s.name).collect();
        assert!(ro_names.contains(&READ_FILE));
        assert!(!ro_names.contains(&WRITE_FILE));
        assert!(!ro_names.contains(&RUN_COMMAND));

        ctx.req.read_only_tools = false;
        ctx.req.subagent_depth = MAX_SUBAGENT_DEPTH;
        let deep_names: Vec<&str> = tool_specs_for(&ctx).into_iter().map(|s| s.name).collect();
        assert!(!deep_names.contains(&SPAWN_SUBAGENT));
    }

    #[tokio::test]
    async fn subagent_tool_enforces_max_depth_and_empty_prompt() {
        let mut ctx = make_ctx(vec![]);
        let bad_empty = execute_tool_value(&ctx, "c1", SPAWN_SUBAGENT, &json!({ "role": "Auditor", "prompt": "" })).await;
        assert!(bad_empty.is_error);

        ctx.req.subagent_depth = MAX_SUBAGENT_DEPTH;
        let bad_depth = execute_tool_value(&ctx, "c2", SPAWN_SUBAGENT, &json!({ "role": "Nested", "prompt": "hi" })).await;
        assert!(bad_depth.is_error);
        assert!(bad_depth.output.contains("nesting depth"));
    }
}
