//! Local tools for the native (HTTP API) agent loops: `read_file`, `write_file`, `list_dir`,
//! `run_command`, with permission-mode gating through the [`crate::ApprovalGate`].

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use serde_json::{Value, json};
use star_protocol::{
    AnswerQuestionRequest, PermissionMode, QuestionItem, QuestionPrompt, SubagentChatEntry,
    SubagentStepMeta, TodoItem, TodoStatus, ToolStep, ToolStepStatus, TurnMode,
};
use tokio::io::AsyncReadExt;

use crate::{AgentEvent, ProviderRunner, RunRequest, TurnCtx, truncate};

pub const READ_FILE: &str = "read_file";
pub const WRITE_FILE: &str = "write_file";
pub const EDIT_FILE: &str = "edit_file";
pub const APPLY_PATCH: &str = "apply_patch";
pub const GREP_SEARCH: &str = "grep_search";
pub const GLOB: &str = "glob";
pub const LIST_DIR: &str = "list_dir";
pub const RUN_COMMAND: &str = "run_command";
pub const WEB_SEARCH: &str = "web_search";
pub const SPAWN_SUBAGENT: &str = "spawn_subagent";
pub const LOAD_SKILL: &str = "load_skill";
pub const UPDATE_TODO_LIST: &str = "update_todo_list";
pub const ASK_QUESTION: &str = "ask_question";
pub const MCP_SEARCH_TOOLS: &str = "mcp_search_tools";
pub const MCP_CALL_TOOL: &str = "mcp_call_tool";
pub const SSH_LIST_HOSTS: &str = "ssh_list_hosts";
pub const SSH_EXEC: &str = "ssh_exec";
pub const SSH_INSTALL: &str = "ssh_install";
pub const SSH_READ_FILE: &str = "ssh_read_file";
pub const SSH_WRITE_FILE: &str = "ssh_write_file";
pub const SSH_EDIT_FILE: &str = "ssh_edit_file";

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
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

impl ToolSpec {
    fn builtin(name: &'static str, description: &'static str, parameters: Value) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            parameters,
        }
    }
}

/// Tool schema for Star Code's interactive multiple-choice question prompt (`ask_question`),
/// shared between native HTTP providers and Star Code's loopback MCP server for wrapped CLI harnesses.
pub fn ask_question_tool_spec() -> ToolSpec {
    ToolSpec::builtin(
        ASK_QUESTION,
        "Ask the user 1–4 concise multiple-choice clarifying questions in Star Code's interactive question panel above the composer and wait for their answers. Do not number options or include an 'Other' option — Star Code adds both automatically. Put a recommended option first prefixed with '(Recommended)'.",
        json!({
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 4,
                    "items": {
                        "type": "object",
                        "properties": {
                            "question": { "type": "string", "description": "Clear, concise question for the user." },
                            "options": {
                                "type": "array",
                                "minItems": 2,
                                "maxItems": 6,
                                "items": { "type": "string" },
                                "description": "Unnumbered choices without an 'Other' option. Prefix the recommended choice with '(Recommended)'."
                            },
                            "is_multi_select": { "type": "boolean", "description": "Whether the user can pick multiple options (default false)." }
                        },
                        "required": ["question", "options"]
                    }
                },
                "thread_id": {
                    "type": "string",
                    "description": "Optional Star Code thread ID (passed automatically when provided in prompt context)."
                }
            },
            "required": ["questions"]
        }),
    )
}

/// Parse and validate `questions` from an `ask_question` tool call.
pub fn parse_question_items(args: &Value) -> Result<Vec<QuestionItem>, String> {
    let Some(arr) = args.get("questions").and_then(Value::as_array) else {
        return Err("missing 'questions' array".into());
    };
    let mut out = Vec::new();
    for item in arr.iter().take(4) {
        let q = item
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "each question must have a non-empty 'question' string".to_string())?;
        let mut options: Vec<String> = item
            .get("options")
            .and_then(Value::as_array)
            .map(|opts| {
                opts.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(6)
                    .collect()
            })
            .unwrap_or_default();
        if options.is_empty() {
            options = vec!["Yes".into(), "No".into()];
        }
        let is_multi_select = item
            .get("is_multi_select")
            .or_else(|| item.get("isMultiSelect"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        out.push(QuestionItem {
            question: q.to_string(),
            options,
            is_multi_select,
        });
    }
    if out.is_empty() {
        return Err("questions array must contain at least one question".into());
    }
    Ok(out)
}

/// Format structured user answers into a concise, unambiguous tool result string for the model.
pub fn format_question_answers(ans: &AnswerQuestionRequest) -> String {
    if ans.dismissed || ans.answers.is_empty() {
        return "The user dismissed the question without selecting an answer. Make reasonable assumptions or ask again briefly if strictly required.".into();
    }
    let mut lines = Vec::new();
    for (idx, item) in ans.answers.iter().enumerate() {
        let mut chosen = item.selected.clone();
        if let Some(custom) = item
            .custom_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            chosen.push(format!("Other: {custom}"));
        }
        let reply = if chosen.is_empty() {
            "(skipped)".to_string()
        } else {
            chosen.join(", ")
        };
        lines.push(format!("A{}: {} -> {}", idx + 1, item.question, reply));
    }
    lines.join("\n")
}

/// Tool schemas for Star Code's built-in SSH tools (shared between native HTTP providers and
/// the loopback `/mcp/ssh` MCP server exposed to wrapped CLI harnesses).
pub fn ssh_tool_specs() -> Vec<ToolSpec> {
    tool_specs()
        .into_iter()
        .filter(|s| {
            matches!(
                s.name.as_str(),
                SSH_LIST_HOSTS | SSH_EXEC | SSH_INSTALL | SSH_READ_FILE | SSH_WRITE_FILE | SSH_EDIT_FILE
            )
        })
        .collect()
}

pub fn tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec::builtin(
            READ_FILE,
            "Read a UTF-8 text file. Optionally restrict to a 1-based inclusive line range. Always read a file before calling edit_file on it.",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory or absolute."},
                    "start_line": {"type": "integer", "description": "First line to return (1-based)."},
                    "end_line": {"type": "integer", "description": "Last line to return (inclusive)."}
                },
                "required": ["path"]
            }),
        ),
        ToolSpec::builtin(
            EDIT_FILE,
            "Surgically edit an existing UTF-8 file using exact or fuzzy-whitespace search/replace (preserving CRLF/BOM). Supports either a single (old_string, new_string) pair or an atomic `edits` array applied in memory before writing. Call read_file first.",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory or absolute."},
                    "old_string": {"type": "string", "description": "Exact existing snippet to replace (include 2-3 surrounding lines if not unique)."},
                    "new_string": {"type": "string", "description": "Complete replacement text (no omission placeholders)."},
                    "replace_all": {"type": "boolean", "description": "Replace every occurrence instead of requiring a unique match (default false)."},
                    "edits": {
                        "type": "array",
                        "description": "Optional list of atomic {old_string, new_string, replace_all?} edits applied in order.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "old_string": {"type": "string"},
                                "new_string": {"type": "string"},
                                "replace_all": {"type": "boolean"}
                            },
                            "required": ["old_string", "new_string"]
                        }
                    }
                },
                "required": ["path"]
            }),
        ),
        ToolSpec::builtin(
            APPLY_PATCH,
            "Apply an atomic multi-file patch in `*** Begin Patch` ... `*** End Patch` format supporting `*** Add File:`, `*** Update File:` (with optional `*** Move to:`), and `*** Delete File:`. All hunks validate in memory before any file is modified.",
            json!({
                "type": "object",
                "properties": {
                    "patch": {"type": "string", "description": "Complete patch text delimited by `*** Begin Patch` and `*** End Patch`."}
                },
                "required": ["patch"]
            }),
        ),
        ToolSpec::builtin(
            WRITE_FILE,
            "Create a new file or completely overwrite an existing file with full content. Prefer edit_file or apply_patch for modifying existing files.",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory or absolute."},
                    "content": {"type": "string", "description": "The complete new file content."}
                },
                "required": ["path", "content"]
            }),
        ),
        ToolSpec::builtin(
            GREP_SEARCH,
            "Fast .gitignore-aware regex or literal search across workspace files (returns path:line: snippet). Prefer this over running grep/findstr in run_command.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Regex pattern (or literal text if fixed_strings is true)."},
                    "path": {"type": "string", "description": "Optional subdirectory or single file to search (defaults to workspace root)."},
                    "glob": {"type": "string", "description": "Optional file glob filter, e.g. '*.rs' or '*.ts,*.tsx'."},
                    "case_insensitive": {"type": "boolean", "description": "Case-insensitive search (default false)."},
                    "fixed_strings": {"type": "boolean", "description": "Treat pattern as a literal string rather than regex (default false)."},
                    "context_lines": {"type": "integer", "description": "Optional lines of context before/after matches (0..5)."},
                    "max_results": {"type": "integer", "description": "Max matches to return (default 100, max 200)."}
                },
                "required": ["pattern"]
            }),
        ),
        ToolSpec::builtin(
            GLOB,
            "Find workspace files matching a glob pattern (respecting .gitignore), sorted by most recently modified first.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Glob pattern such as '**/*.rs', 'src/**/*.ts', or '*.toml'."},
                    "path": {"type": "string", "description": "Optional subdirectory to search within."},
                    "limit": {"type": "integer", "description": "Max files to return (default 100, max 200)."}
                },
                "required": ["pattern"]
            }),
        ),
        ToolSpec::builtin(
            LIST_DIR,
            "List the entries of a directory (directories end with '/').",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Directory path; defaults to the working directory."}
                }
            }),
        ),
        ToolSpec::builtin(
            RUN_COMMAND,
            "Run a shell command in the working directory (cmd.exe on Windows, sh elsewhere) and return its exit code, stdout and stderr.",
            json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "The command line to execute."},
                    "timeout_secs": {"type": "integer", "description": "Timeout in seconds (default 120, max 900)."}
                },
                "required": ["command"]
            }),
        ),
        ToolSpec::builtin(
            WEB_SEARCH,
            "Search the web for up-to-date information and return top titles, URLs, and snippets.",
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "The web search query."}
                },
                "required": ["query"]
            }),
        ),
        ToolSpec::builtin(
            LOAD_SKILL,
            "Load the full instructions of an available SKILL.md playbook by name before executing a matching specialized task.",
            json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "Name of the skill from <available_skills>."}
                },
                "required": ["name"]
            }),
        ),
        ToolSpec::builtin(
            UPDATE_TODO_LIST,
            "Update the live structured task checklist shown to the user above the composer. Send the complete ordered list on each update.",
            json!({
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": {"type": "string"},
                                "content": {"type": "string"},
                                "status": {"type": "string", "enum": ["pending", "in-progress", "completed"]}
                            },
                            "required": ["content", "status"]
                        }
                    }
                },
                "required": ["todos"]
            }),
        ),
        ToolSpec::builtin(
            SPAWN_SUBAGENT,
            "Delegate a focused task to an isolated subagent with its own context window and return its report. You may call spawn_subagent multiple times in parallel for independent research or audit tasks.",
            json!({
                "type": "object",
                "properties": {
                    "role": {"type": "string", "description": "Short 2-5 word role title displayed in the UI (e.g. 'Codebase Auth Auditor', 'Test Runner')."},
                    "prompt": {"type": "string", "description": "Clear, self-contained instructions for the subagent, including what to return."},
                    "mode": {"type": "string", "enum": ["research", "worker"], "description": "'research' (default, read-only codebase & web inspection) or 'worker' (can edit files and run commands subject to permission mode)."},
                    "model": {"type": "string", "description": "Optional model ID override from the same provider; omits to inherit the current model."}
                },
                "required": ["role", "prompt"]
            }),
        ),
        ToolSpec::builtin(
            SSH_LIST_HOSTS,
            "List saved SSH servers configured in Star Code (names, user@host:port, detected OS & package manager; secrets omitted).",
            json!({
                "type": "object",
                "properties": {}
            }),
        ),
        ToolSpec::builtin(
            SSH_EXEC,
            "Execute a shell command on a remote server over SSH and return exit code, stdout, and stderr. Accepts either a saved Star Code SSH server name/id, an alias from ~/.ssh/config, or a direct user@host[:port] target (e.g. 'root@203.0.113.10'). Handles key and password auth natively.",
            json!({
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
        ),
        ToolSpec::builtin(
            SSH_INSTALL,
            "Install one or more packages on a remote SSH server using its detected package manager (apt, dnf, yum, apk, pacman, zypper, or brew) non-interactively.",
            json!({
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
        ),
        ToolSpec::builtin(
            SSH_READ_FILE,
            "Read a UTF-8 text file from a remote SSH server, optionally restricting to a 1-based inclusive line range.",
            json!({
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
        ),
        ToolSpec::builtin(
            SSH_WRITE_FILE,
            "Create or overwrite a UTF-8 file on a remote SSH server (parent directories are created automatically).",
            json!({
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
        ),
        ToolSpec::builtin(
            SSH_EDIT_FILE,
            "Surgically search/replace an existing UTF-8 file on a remote SSH server (downloads, applies exact/fuzzy edit atomically, writes back, and returns unified diff).",
            json!({
                "type": "object",
                "properties": {
                    "host": {"type": "string", "description": "Saved SSH server name/id, ~/.ssh/config alias, or direct user@host[:port]."},
                    "path": {"type": "string", "description": "Remote file path."},
                    "old_string": {"type": "string", "description": "Exact existing snippet to replace."},
                    "new_string": {"type": "string", "description": "Complete replacement text."},
                    "replace_all": {"type": "boolean", "description": "Replace all occurrences (default false)."},
                    "port": {"type": "integer", "description": "Optional SSH port override (default 22)."},
                    "password": {"type": "string", "description": "Optional SSH password for an unsaved host."},
                    "sudo": {"type": "boolean", "description": "Write back using sudo if needed."}
                },
                "required": ["host", "path", "old_string", "new_string"]
            }),
        ),
        ask_question_tool_spec(),
    ]
}

/// Filter `tool_specs()` according to the current turn's subagent depth, read-only/Plan mode,
/// and connected MCP tools (with automatic deferral when >24 MCP tools are registered).
pub(crate) fn tool_specs_for(ctx: &TurnCtx) -> Vec<ToolSpec> {
    if ctx.req.pure_chat {
        return if ctx.req.subagent_depth == 0 {
            vec![ask_question_tool_spec()]
        } else {
            Vec::new()
        };
    }
    let read_only = ctx.is_read_only();
    let mut specs: Vec<ToolSpec> = tool_specs()
        .into_iter()
        .filter(|spec| {
            if spec.name == SPAWN_SUBAGENT && ctx.req.subagent_depth >= MAX_SUBAGENT_DEPTH {
                return false;
            }
            if spec.name == ASK_QUESTION && ctx.req.subagent_depth > 0 {
                return false;
            }
            if read_only {
                return is_read_only_tool(&spec.name);
            }
            true
        })
        .collect();

    if !read_only && !ctx.mcp_tools.is_empty() {
        if ctx.mcp_tools.len() <= crate::mcp_client::TOOL_DEFER_THRESHOLD {
            for t in &ctx.mcp_tools {
                let desc = if t.description.is_empty() {
                    format!("MCP tool '{}' from connector '{}'", t.raw_name, t.connector_name)
                } else {
                    format!("[MCP: {}] {}", t.connector_name, t.description)
                };
                specs.push(ToolSpec {
                    name: t.full_name.clone(),
                    description: desc,
                    parameters: t.input_schema.clone(),
                });
            }
        } else {
            specs.push(ToolSpec::builtin(
                MCP_SEARCH_TOOLS,
                "Search connected external MCP server tools by keyword and return matching tool names and schemas.",
                json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "description": "Keywords describing the external tool you need."},
                        "limit": {"type": "integer", "description": "Max tools to return (default 10)."}
                    },
                    "required": ["query"]
                }),
            ));
            specs.push(ToolSpec::builtin(
                MCP_CALL_TOOL,
                "Invoke a deferred external MCP tool discovered via mcp_search_tools.",
                json!({
                    "type": "object",
                    "properties": {
                        "name": {"type": "string", "description": "Full tool name (e.g. mcp__connector__tool) returned by mcp_search_tools."},
                        "arguments": {"type": "object", "description": "JSON arguments object for the MCP tool."}
                    },
                    "required": ["name"]
                }),
            ));
        }
    }

    specs
}

fn is_read_only_tool(name: &str) -> bool {
    matches!(
        name,
        READ_FILE
            | GREP_SEARCH
            | GLOB
            | LIST_DIR
            | WEB_SEARCH
            | "websearch"
            | "search_web"
            | "google_search"
            | LOAD_SKILL
            | UPDATE_TODO_LIST
            | ASK_QUESTION
            | MCP_SEARCH_TOOLS
            | SSH_LIST_HOSTS
            | SSH_READ_FILE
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
    let is_mcp_call = tool == MCP_CALL_TOOL || tool.starts_with("mcp__");
    match mode {
        PermissionMode::Supervised => {
            is_mcp_call
                || matches!(
                    tool,
                    WRITE_FILE
                        | EDIT_FILE
                        | APPLY_PATCH
                        | RUN_COMMAND
                        | SSH_EXEC
                        | SSH_INSTALL
                        | SSH_WRITE_FILE
                        | SSH_EDIT_FILE
                )
        }
        PermissionMode::AutoAcceptEdits => {
            is_mcp_call || matches!(tool, RUN_COMMAND | SSH_EXEC | SSH_INSTALL)
        }
        PermissionMode::FullAccess => false,
    }
}

/// Short human summary of a tool call for the UI.
pub fn summarize(name: &str, args: &Value) -> String {
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        READ_FILE => format!("Read {}", s("path")),
        EDIT_FILE => format!("Edit {}", s("path")),
        APPLY_PATCH => "Apply multi-file patch".into(),
        WRITE_FILE => format!("Write {}", s("path")),
        GREP_SEARCH => format!("Search '{}'", truncate(&s("pattern"), 90)),
        GLOB => format!("Glob {}", s("pattern")),
        LIST_DIR => {
            let p = s("path");
            format!("List {}", if p.is_empty() { ".".into() } else { p })
        }
        RUN_COMMAND => s("command"),
        LOAD_SKILL => format!("Load skill '{}'", s("name")),
        UPDATE_TODO_LIST => {
            let n = args.get("todos").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            format!("Update checklist ({n} items)")
        }
        ASK_QUESTION => {
            let first = args
                .get("questions")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|q| q.get("question"))
                .and_then(Value::as_str)
                .unwrap_or("Clarifying question");
            truncate(first, 140)
        }
        MCP_SEARCH_TOOLS => format!("Search MCP tools '{}'", truncate(&s("query"), 80)),
        MCP_CALL_TOOL => format!("MCP {}", s("name")),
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
        SSH_EDIT_FILE => format!("Edit {}:{}", s("host"), s("path")),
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

    if ctx.is_read_only() && !is_read_only_tool(name) {
        let mode_label = if ctx.req.turn_mode == TurnMode::Plan {
            "Plan Mode (read-only)"
        } else {
            "read-only research subagent mode"
        };
        let outcome = ToolOutcome::err(format!(
            "Tool '{name}' is disabled in {mode_label}."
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
            EDIT_FILE => ctx.new_approval(
                "Edit file",
                args.get("path").and_then(Value::as_str).unwrap_or(""),
                Some(truncate(&serde_json::to_string_pretty(&redact_tool_args(args)).unwrap_or_default(), 4000)),
            ),
            APPLY_PATCH => ctx.new_approval(
                "Apply patch",
                "Multi-file patch",
                Some(truncate(args.get("patch").and_then(Value::as_str).unwrap_or(""), 4000)),
            ),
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
            SSH_WRITE_FILE | SSH_EDIT_FILE => {
                let host = args.get("host").and_then(Value::as_str).unwrap_or("");
                let path = args.get("path").and_then(Value::as_str).unwrap_or("");
                let detail_body = args
                    .get("content")
                    .or_else(|| args.get("new_string"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                ctx.new_approval(
                    if name == SSH_EDIT_FILE { "SSH edit file" } else { "SSH write file" },
                    &format!("{host}:{path}"),
                    Some(truncate(detail_body, 4000)),
                )
            }
            t if t == MCP_CALL_TOOL || t.starts_with("mcp__") => {
                let target = if t == MCP_CALL_TOOL {
                    args.get("name").and_then(Value::as_str).unwrap_or(t)
                } else {
                    t
                };
                ctx.new_approval(
                    "Run MCP tool",
                    target,
                    Some(truncate(&serde_json::to_string_pretty(&redact_tool_args(args)).unwrap_or_default(), 3000)),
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
    let model_output = spill_if_oversized(ctx, call_id, &outcome.output).await;
    ToolOutcome { output: model_output, is_error: outcome.is_error }
}

/// Managed Tool Output Spilling: if a tool emits more than `MAX_MODEL_OUTPUT` bytes, persist the
/// full output to `<data_dir>/tool-outputs/<run_id>/<call_id>.txt` and hand the model a bounded
/// preview + exact spill file path instead of silently discarding the tail.
async fn spill_if_oversized(ctx: &TurnCtx, call_id: &str, raw: &str) -> String {
    if raw.len() <= MAX_MODEL_OUTPUT {
        return raw.to_string();
    }
    if let Some(data_dir) = &ctx.req.data_dir {
        let safe_run: String = ctx
            .req
            .run_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .take(64)
            .collect();
        let safe_call: String = call_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .take(64)
            .collect();
        let dir = data_dir
            .join("tool-outputs")
            .join(if safe_run.is_empty() { "run" } else { &safe_run });
        let file = dir.join(format!(
            "{}.txt",
            if safe_call.is_empty() { "output" } else { &safe_call }
        ));
        if tokio::fs::create_dir_all(&dir).await.is_ok()
            && tokio::fs::write(&file, raw).await.is_ok()
        {
            let head = truncate(raw, MAX_MODEL_OUTPUT.saturating_sub(512));
            return format!(
                "{head}\n\n[Full tool output ({} bytes) saved to: {} — inspect with read_file or grep_search]",
                raw.len(),
                file.display()
            );
        }
    }
    truncate(raw, MAX_MODEL_OUTPUT)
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
        full_prompt: Some(prompt.clone()),
        conversation_id: None,
        current_action: Some("Starting…".into()),
        tool_count: 0,
        child_steps: Vec::new(),
        entries: if prompt.is_empty() {
            Vec::new()
        } else {
            vec![SubagentChatEntry {
                kind: "prompt".into(),
                title: "Task".into(),
                text: truncate(&prompt, 16_000),
                timestamp: Some(started_at.clone()),
                ..Default::default()
            }]
        },
        input_tokens: None,
        output_tokens: None,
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
        attachments: Vec::new(),
        turn_mode: if read_only { TurnMode::Plan } else { TurnMode::Normal },
        workspace_instructions: ctx.req.workspace_instructions.clone(),
        mcp_pool: ctx.req.mcp_pool.clone(),
        data_dir: ctx.req.data_dir.clone(),
        skills: ctx.req.skills.clone(),
        pure_chat: false,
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
    let mut tool_entry_idx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut active_thinking_idx: Option<usize> = None;
    let mut active_msg_idx: Option<usize> = None;
    let mut last_live_emit = Instant::now();

    while let Some(ev) = child_rx.recv().await {
        match ev {
            AgentEvent::TextDelta(t) => {
                if t.is_empty() {
                    continue;
                }
                active_thinking_idx = None;
                final_text.push_str(&t);
                if let Some(idx) = active_msg_idx {
                    if let Some(e) = meta.entries.get_mut(idx) {
                        e.text.push_str(&t);
                    }
                } else {
                    let idx = meta.entries.len();
                    meta.entries.push(SubagentChatEntry {
                        kind: "message".into(),
                        title: "Assistant".into(),
                        text: t,
                        status: Some("running".into()),
                        timestamp: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
                        ..Default::default()
                    });
                    active_msg_idx = Some(idx);
                }
                meta.current_action = Some("Writing response…".into());
                if last_live_emit.elapsed().as_millis() >= 220 {
                    last_live_emit = Instant::now();
                    emit_step(ctx, call_id, SPAWN_SUBAGENT, &role, input.clone(), None, Some(started_at.clone()), None, Some(meta.clone()));
                }
            }
            AgentEvent::ReasoningDelta(t) => {
                if t.is_empty() {
                    continue;
                }
                active_msg_idx = None;
                if let Some(idx) = active_thinking_idx {
                    if let Some(e) = meta.entries.get_mut(idx) {
                        if e.text.len() < 16_000 {
                            e.text.push_str(&t);
                        }
                    }
                } else {
                    let idx = meta.entries.len();
                    meta.entries.push(SubagentChatEntry {
                        kind: "thinking".into(),
                        title: "Thinking".into(),
                        text: t,
                        timestamp: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
                        ..Default::default()
                    });
                    active_thinking_idx = Some(idx);
                }
                meta.current_action = Some("Thinking…".into());
                if last_live_emit.elapsed().as_millis() >= 280 {
                    last_live_emit = Instant::now();
                    emit_step(ctx, call_id, SPAWN_SUBAGENT, &role, input.clone(), None, Some(started_at.clone()), None, Some(meta.clone()));
                }
            }
            AgentEvent::StepBoundary => {
                if let Some(idx) = active_msg_idx.take() {
                    if let Some(e) = meta.entries.get_mut(idx) {
                        e.status = Some("completed".into());
                    }
                }
                active_thinking_idx = None;
                if !final_text.is_empty() && !final_text.ends_with('\n') {
                    final_text.push_str("\n\n");
                }
            }
            AgentEvent::ToolStep(st) => {
                active_thinking_idx = None;
                if let Some(idx) = active_msg_idx.take() {
                    if let Some(e) = meta.entries.get_mut(idx) {
                        e.status = Some("completed".into());
                    }
                }
                let line = if st.summary.trim().is_empty() {
                    st.name.clone()
                } else {
                    truncate(st.summary.trim(), 120)
                };
                if seen_steps.insert(st.id.clone()) {
                    meta.tool_count += 1;
                    if meta.child_steps.len() < 32 {
                        meta.child_steps.push(line.clone());
                    }
                }
                let status_str = match st.status {
                    ToolStepStatus::Running => "running",
                    ToolStepStatus::Completed => "completed",
                    ToolStepStatus::Failed => "failed",
                };
                if st.status == ToolStepStatus::Running {
                    meta.current_action = Some(format!("{}: {}", st.name, truncate(&line, 72)));
                }
                if let Some(&idx) = tool_entry_idx.get(&st.id) {
                    if let Some(e) = meta.entries.get_mut(idx) {
                        e.status = Some(status_str.into());
                        if st.input.is_some() {
                            e.input = st.input;
                        }
                        if st.output.is_some() {
                            e.output = st.output.map(|o| truncate(&o, 12_000));
                        }
                    }
                } else {
                    let idx = meta.entries.len();
                    tool_entry_idx.insert(st.id.clone(), idx);
                    meta.entries.push(SubagentChatEntry {
                        kind: "tool".into(),
                        title: st.name,
                        text: line,
                        status: Some(status_str.into()),
                        input: st.input.map(|s| truncate(&s, 4000)),
                        output: st.output.map(|o| truncate(&o, 12_000)),
                        timestamp: st.started_at,
                    });
                }
                last_live_emit = Instant::now();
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
            AgentEvent::Usage { input_tokens, output_tokens, .. } => {
                if input_tokens.is_some() {
                    meta.input_tokens = input_tokens;
                }
                if output_tokens.is_some() {
                    meta.output_tokens = output_tokens;
                }
            }
            AgentEvent::Error(e) => {
                meta.entries.push(SubagentChatEntry {
                    kind: "error".into(),
                    title: "Error".into(),
                    text: e.clone(),
                    status: Some("failed".into()),
                    ..Default::default()
                });
                child_err = Some(e);
            }
            AgentEvent::Done => break,
            AgentEvent::ApprovalNeeded(_) | AgentEvent::TodosUpdated(_) => {}
        }
    }

    if let Some(idx) = active_msg_idx {
        if let Some(e) = meta.entries.get_mut(idx) {
            e.status = Some("completed".into());
        }
    }
    meta.current_action = None;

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
        ASK_QUESTION => {
            let questions = match parse_question_items(args) {
                Ok(q) => q,
                Err(msg) => return ToolOutcome::err(msg),
            };
            let prompt = QuestionPrompt {
                id: uuid::Uuid::new_v4().to_string(),
                thread_id: ctx.req.thread_id.clone(),
                run_id: ctx.req.run_id.clone(),
                questions,
                created_at: now_iso(),
            };
            match ctx.gate.ask_question(prompt).await {
                Some(ans) => ToolOutcome::ok(format_question_answers(&ans)),
                None => ToolOutcome::err(
                    "Interactive question prompt was cancelled or unavailable; proceed with reasonable assumptions or ask in plain text.",
                ),
            }
        }
        READ_FILE => {
            let Some(path) = str_arg("path") else { return ToolOutcome::err("missing 'path'") };
            let start = args.get("start_line").and_then(Value::as_u64);
            let end = args.get("end_line").and_then(Value::as_u64);
            let abs = resolve_path(&cwd, &path);
            let mut out = read_file(&abs, start, end).await;
            if !out.is_error {
                ctx.read_files.record(&abs);
                if let Some(rules_note) = collect_glob_rules_note(ctx, &cwd, &abs) {
                    out.output.push_str(&rules_note);
                }
            }
            out
        }
        EDIT_FILE => {
            let Some(path) = str_arg("path").filter(|p| !p.trim().is_empty()) else {
                return ToolOutcome::err("missing 'path'");
            };
            let edits = parse_edit_specs(args);
            let edits = match edits {
                Ok(e) => e,
                Err(msg) => return ToolOutcome::err(msg),
            };
            let abs = resolve_path(&cwd, &path);
            match crate::edit::apply_local_edit_file(&abs, &path, &edits, Some(&ctx.read_files)).await {
                Ok(res) => {
                    let mut text = format!(
                        "Edited {} ({} replacement{}).\n\n{}",
                        path,
                        res.replacements,
                        if res.replacements == 1 { "" } else { "s" },
                        res.unified_diff
                    );
                    if let Some(rules_note) = collect_glob_rules_note(ctx, &cwd, &abs) {
                        text.push_str(&rules_note);
                    }
                    ToolOutcome::ok(text)
                }
                Err(e) => ToolOutcome::err(e),
            }
        }
        APPLY_PATCH => {
            let Some(patch) = str_arg("patch").filter(|p| !p.trim().is_empty()) else {
                return ToolOutcome::err("missing 'patch'");
            };
            match crate::edit::apply_patch_atomic(&cwd, &patch).await {
                Ok(summary) => ToolOutcome::ok(summary),
                Err(e) => ToolOutcome::err(e),
            }
        }
        WRITE_FILE => {
            let Some(path) = str_arg("path") else { return ToolOutcome::err("missing 'path'") };
            let content = str_arg("content").unwrap_or_default();
            let abs = resolve_path(&cwd, &path);
            let out = write_file(&abs, &content).await;
            if !out.is_error {
                ctx.read_files.record(&abs);
            }
            out
        }
        GREP_SEARCH => {
            let Some(pattern) = str_arg("pattern").filter(|p| !p.is_empty()) else {
                return ToolOutcome::err("missing 'pattern'");
            };
            let opts = crate::search::GrepOptions {
                pattern,
                path: str_arg("path").filter(|p| !p.trim().is_empty()).map(PathBuf::from),
                include_glob: str_arg("glob"),
                case_insensitive: args.get("case_insensitive").and_then(Value::as_bool).unwrap_or(false),
                fixed_strings: args.get("fixed_strings").and_then(Value::as_bool).unwrap_or(false),
                context_lines: args.get("context_lines").and_then(Value::as_u64).unwrap_or(0) as usize,
                max_results: args.get("max_results").and_then(Value::as_u64).unwrap_or(100) as usize,
            };
            let cwd_bg = cwd.clone();
            match tokio::task::spawn_blocking(move || crate::search::grep_search_sync(&cwd_bg, &opts)).await {
                Ok(Ok(text)) => ToolOutcome::ok(text),
                Ok(Err(e)) => ToolOutcome::err(e),
                Err(e) => ToolOutcome::err(format!("grep_search task failed: {e}")),
            }
        }
        GLOB => {
            let Some(pattern) = str_arg("pattern").filter(|p| !p.trim().is_empty()) else {
                return ToolOutcome::err("missing 'pattern'");
            };
            let sub = str_arg("path");
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
            let cwd_bg = cwd.clone();
            match tokio::task::spawn_blocking(move || {
                crate::search::glob_files_sync(&cwd_bg, &pattern, sub.as_deref(), limit)
            })
            .await
            {
                Ok(Ok(text)) => ToolOutcome::ok(text),
                Ok(Err(e)) => ToolOutcome::err(e),
                Err(e) => ToolOutcome::err(format!("glob task failed: {e}")),
            }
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
        LOAD_SKILL => {
            let Some(skill_name) = str_arg("name").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'name'");
            };
            let needle = skill_name.trim().to_ascii_lowercase();
            // 1. Check trust-filtered workspace instructions skills first
            if let Some(wi) = &ctx.req.workspace_instructions {
                if let Some(sk) = wi
                    .skill_summaries
                    .iter()
                    .find(|s| s.name.to_ascii_lowercase() == needle)
                {
                    if let Ok(raw) = std::fs::read_to_string(&sk.path) {
                        return ToolOutcome::ok(format!(
                            "# Skill: {} ({})\nPath: {}\n\n{}",
                            sk.name, sk.scope, sk.path, raw
                        ));
                    }
                }
            }
            // 2. Fallback to discovered custom/global skills attached to RunRequest
            if let Some(sk) = ctx
                .req
                .skills
                .iter()
                .find(|s| s.name.to_ascii_lowercase() == needle)
            {
                return ToolOutcome::ok(format!(
                    "# Skill: {} ({})\nPath: {}\n\n{}",
                    sk.name, sk.scope, sk.path, sk.content
                ));
            }
            ToolOutcome::err(format!("Skill '{skill_name}' was not found or is in an untrusted workspace."))
        }
        UPDATE_TODO_LIST => {
            let Some(arr) = args.get("todos").and_then(Value::as_array) else {
                return ToolOutcome::err("missing 'todos' array");
            };
            let mut items = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                let content = item
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                if content.is_empty() {
                    continue;
                }
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("todo-{}", idx + 1));
                let status = match item
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("pending")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "in-progress" | "in_progress" | "running" => TodoStatus::InProgress,
                    "completed" | "done" => TodoStatus::Completed,
                    _ => TodoStatus::Pending,
                };
                items.push(TodoItem { id, content, status });
            }
            let count = items.len();
            ctx.emit(AgentEvent::TodosUpdated(items));
            ToolOutcome::ok(format!("Updated checklist with {count} item(s)."))
        }
        MCP_SEARCH_TOOLS => {
            let query = str_arg("query").unwrap_or_default();
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
            let Some(pool) = &ctx.req.mcp_pool else {
                return ToolOutcome::ok("No MCP connectors are connected.".into());
            };
            let hits = pool.search_tools(&query, limit).await;
            if hits.is_empty() {
                return ToolOutcome::ok(format!("No MCP tools matched '{query}'."));
            }
            let payload: Vec<Value> = hits
                .into_iter()
                .map(|t| {
                    json!({
                        "name": t.full_name,
                        "connector": t.connector_name,
                        "description": t.description,
                        "parameters": t.input_schema,
                    })
                })
                .collect();
            ToolOutcome::ok(serde_json::to_string_pretty(&payload).unwrap_or_default())
        }
        MCP_CALL_TOOL => {
            let Some(target_name) = str_arg("name").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'name'");
            };
            let tool_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let Some(pool) = &ctx.req.mcp_pool else {
                return ToolOutcome::err("No MCP connectors are connected.");
            };
            match pool.call_tool(&target_name, tool_args).await {
                Ok(out) => ToolOutcome::ok(out),
                Err(e) => ToolOutcome::err(format!("MCP tool '{target_name}' failed: {e:#}")),
            }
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
        SSH_EDIT_FILE => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'host'");
            };
            let Some(path) = str_arg("path").filter(|s| !s.trim().is_empty()) else {
                return ToolOutcome::err("missing 'path'");
            };
            let edits = match parse_edit_specs(args) {
                Ok(e) => e,
                Err(msg) => return ToolOutcome::err(msg),
            };
            let use_sudo = args.get("sudo").and_then(Value::as_bool).unwrap_or(false);
            let Some(host) = resolve_ssh_host(ctx, &host_q, args) else {
                return ToolOutcome::err(unknown_ssh_host_msg(ctx, &host_q));
            };
            let orig = match tokio::select! {
                biased;
                _ = ctx.cancelled() => return ToolOutcome::err("Cancelled"),
                r = star_workspace::ssh::read_remote_file(&host, &path, None, None) => r,
            } {
                Ok(t) => t,
                Err(e) => return ToolOutcome::err(format_ssh_err(&host, &e)),
            };
            let edited = match crate::edit::apply_edits_in_memory(&orig, &path, &edits) {
                Ok(res) => res,
                Err(e) => return ToolOutcome::err(e),
            };
            match tokio::select! {
                biased;
                _ = ctx.cancelled() => return ToolOutcome::err("Cancelled"),
                r = star_workspace::ssh::write_remote_file(&host, &path, &edited.new_content, use_sudo) => r,
            } {
                Ok(_) => ToolOutcome::ok(format!(
                    "Edited {}:{} ({} replacement{}).\n\n{}",
                    host.name,
                    path,
                    edited.replacements,
                    if edited.replacements == 1 { "" } else { "s" },
                    edited.unified_diff
                )),
                Err(e) => ToolOutcome::err(format_ssh_err(&host, &e)),
            }
        }
        other if other.starts_with("mcp__") => {
            let Some(pool) = &ctx.req.mcp_pool else {
                return ToolOutcome::err(format!("MCP tool '{other}' is not connected."));
            };
            match pool.call_tool(other, args.clone()).await {
                Ok(out) => ToolOutcome::ok(out),
                Err(e) => ToolOutcome::err(format!("MCP tool '{other}' failed: {e:#}")),
            }
        }
        other => ToolOutcome::err(format!(
            "Unknown tool '{other}'. Do not call '{other}' again. Available tools: read_file, edit_file, apply_patch, write_file, grep_search, glob, list_dir, run_command, web_search, load_skill, update_todo_list, spawn_subagent, ssh_list_hosts, ssh_exec, ssh_install, ssh_read_file, ssh_write_file, ssh_edit_file."
        )),
    }
}

pub fn parse_edit_specs(args: &Value) -> Result<Vec<crate::edit::SingleEdit>, String> {
    if let Some(arr) = args.get("edits").and_then(Value::as_array) {
        if arr.is_empty() {
            return Err("'edits' array cannot be empty.".into());
        }
        let mut out = Vec::with_capacity(arr.len());
        for (i, item) in arr.iter().enumerate() {
            let old_string = item
                .get("old_string")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("edits[{i}] missing 'old_string'"))?
                .to_string();
            let new_string = item
                .get("new_string")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("edits[{i}] missing 'new_string'"))?
                .to_string();
            let replace_all = item.get("replace_all").and_then(Value::as_bool).unwrap_or(false);
            out.push(crate::edit::SingleEdit { old_string, new_string, replace_all });
        }
        return Ok(out);
    }
    let old_string = args
        .get("old_string")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing 'old_string' (or 'edits' array)".to_string())?
        .to_string();
    let new_string = args
        .get("new_string")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing 'new_string'".to_string())?
        .to_string();
    let replace_all = args.get("replace_all").and_then(Value::as_bool).unwrap_or(false);
    Ok(vec![crate::edit::SingleEdit { old_string, new_string, replace_all }])
}

fn collect_glob_rules_note(ctx: &TurnCtx, cwd: &Path, abs: &Path) -> Option<String> {
    let wi = ctx.req.workspace_instructions.as_ref()?;
    if wi.glob_rules.is_empty() {
        return None;
    }
    let rel = abs
        .strip_prefix(&wi.root)
        .or_else(|_| abs.strip_prefix(cwd))
        .unwrap_or(abs)
        .to_string_lossy()
        .replace('\\', "/");
    let matches = wi.matching_glob_rules(&rel);
    if matches.is_empty() {
        return None;
    }
    let mut applied = ctx.applied_rule_files.lock().unwrap_or_else(|p| p.into_inner());
    let mut note = String::new();
    for rule in matches {
        if applied.insert(rule.path.clone()) {
            note.push_str(&format!(
                "\n\n<applicable_rule path=\"{}\">\n{}\n</applicable_rule>",
                rule.path,
                rule.content.trim()
            ));
        }
    }
    if note.is_empty() { None } else { Some(note) }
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
    let mut job_guard = pid.and_then(|p| star_workspace::JobGuard::attach(p).ok());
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
        if let Some(mut job) = job_guard.take() {
            job.terminate();
        }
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
        TurnCtx::new(
            RunRequest {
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
                attachments: vec![],
                turn_mode: TurnMode::Normal,
                workspace_instructions: None,
                mcp_pool: None,
                data_dir: None,
                skills: vec![],
                pure_chat: false,
            },
            tx,
            Arc::new(AutoDecline),
            cancel,
            reqwest::Client::new(),
            vec![],
        )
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
        let top_names: Vec<String> = tool_specs_for(&ctx).into_iter().map(|s| s.name).collect();
        assert!(top_names.iter().any(|n| n == SPAWN_SUBAGENT));
        assert!(top_names.iter().any(|n| n == WRITE_FILE));
        assert!(top_names.iter().any(|n| n == EDIT_FILE));
        assert!(top_names.iter().any(|n| n == GREP_SEARCH));

        ctx.req.read_only_tools = true;
        let ro_names: Vec<String> = tool_specs_for(&ctx).into_iter().map(|s| s.name).collect();
        assert!(ro_names.iter().any(|n| n == READ_FILE));
        assert!(ro_names.iter().any(|n| n == GREP_SEARCH));
        assert!(!ro_names.iter().any(|n| n == WRITE_FILE));
        assert!(!ro_names.iter().any(|n| n == EDIT_FILE));
        assert!(!ro_names.iter().any(|n| n == RUN_COMMAND));

        ctx.req.read_only_tools = false;
        ctx.req.turn_mode = TurnMode::Plan;
        let plan_names: Vec<String> = tool_specs_for(&ctx).into_iter().map(|s| s.name).collect();
        assert!(plan_names.iter().any(|n| n == READ_FILE));
        assert!(plan_names.iter().any(|n| n == UPDATE_TODO_LIST));
        assert!(!plan_names.iter().any(|n| n == EDIT_FILE));

        ctx.req.turn_mode = TurnMode::Normal;
        ctx.req.subagent_depth = MAX_SUBAGENT_DEPTH;
        let deep_names: Vec<String> = tool_specs_for(&ctx).into_iter().map(|s| s.name).collect();
        assert!(!deep_names.iter().any(|n| n == SPAWN_SUBAGENT));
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
