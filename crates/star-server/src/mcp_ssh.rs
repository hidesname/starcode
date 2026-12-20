//! Built-in loopback Streamable HTTP MCP server (`POST /mcp/ssh`) exposing Star Code's
//! native SSH tools (`ssh_list_hosts`, `ssh_exec`, `ssh_install`, `ssh_read_file`,
//! `ssh_write_file`) to wrapped CLI agent harnesses (`agy`, `claude`, `codex`, `opencode`).
//!
//! Security:
//! - Mounted only on Star Code's loopback HTTP server (`127.0.0.1`).
//! - Requires a matching `Authorization: Bearer <mcp_token>` header on every request.
//! - Saved passwords & passphrases stay inside `star-store` / OS Credential Vault and are
//!   never returned to MCP clients.

use std::time::Duration;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use star_protocol::{QuestionPrompt, SshExecResult, SshHostConfig, SshHostView};
use star_providers::tools::{
    ASK_QUESTION, SSH_EDIT_FILE, SSH_EXEC, SSH_INSTALL, SSH_LIST_HOSTS, SSH_READ_FILE,
    SSH_WRITE_FILE, ask_question_tool_spec, format_question_answers, format_ssh_err,
    parse_edit_specs, parse_question_items, resolve_ssh_host_from_list, ssh_tool_specs,
};

use crate::state::AppState;

const MAX_READ_BYTES: usize = 256 * 1024;
const MAX_TOOL_OUTPUT: usize = 48 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 120;
const MAX_TIMEOUT_SECS: u64 = 900;

fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    let Some(raw) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some(token) = raw.strip_prefix("Bearer ").or_else(|| raw.strip_prefix("bearer ")) else {
        return false;
    };
    let a = token.trim().as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() || b.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...\n[truncated {} bytes]", &s[..end], s.len() - end)
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

fn tool_result(text: String, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": truncate_str(&text, MAX_TOOL_OUTPUT) }],
        "isError": is_error,
    })
}

fn format_exec(out: SshExecResult) -> Value {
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
    tool_result(text, out.exit_code != 0)
}

fn is_saved_host(host: &SshHostConfig) -> bool {
    !host.id.starts_with("adhoc-") && !host.id.starts_with("ssh-config-") && !host.id.is_empty()
}

fn record_probe(state: &AppState, host: &SshHostConfig, fp: Option<&str>) {
    if is_saved_host(host) {
        let now = star_store::now_rfc3339();
        let _ = state
            .store
            .update_ssh_host_probe(&host.id, fp, None, None, Some(&now));
        state.broadcast_ssh_hosts();
    }
}

fn unknown_host_message(saved: &[SshHostConfig], query: &str) -> String {
    if saved.is_empty() {
        format!(
            "No SSH servers are configured in Star Code yet (looked for '{query}'). Ask the user to add the server in the SSH sidebar or pass user@host[:port]."
        )
    } else {
        let names: Vec<String> = saved
            .iter()
            .map(|h| format!("{} ({}@{}:{})", h.name, h.username, h.host, h.port))
            .collect();
        format!(
            "SSH server '{query}' not found. Configured servers: {}",
            names.join(", ")
        )
    }
}

async fn call_tool(state: &AppState, name: &str, args: &Value) -> Value {
    let saved = state.store.list_ssh_hosts().unwrap_or_default();
    let str_arg = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);

    match name {
        ASK_QUESTION => {
            let questions = match parse_question_items(args) {
                Ok(q) => q,
                Err(msg) => return tool_result(msg, true),
            };
            let thread_id = str_arg("thread_id")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| state.active_thread_id_hint());
            let Some(thread_id) = thread_id else {
                return tool_result(
                    "No active Star Code thread found to display the question prompt.".into(),
                    true,
                );
            };
            let cancel_rx = state.cancel_rx_for_thread(&thread_id);
            let prompt = QuestionPrompt {
                id: star_store::new_id(),
                thread_id,
                run_id: "mcp".into(),
                questions,
                created_at: star_store::now_rfc3339(),
            };
            match state.ask_user_question(prompt, cancel_rx).await {
                Some(ans) => tool_result(format_question_answers(&ans), false),
                None => tool_result(
                    "The question prompt was cancelled or timed out. Proceed with reasonable assumptions.".into(),
                    false,
                ),
            }
        }
        SSH_LIST_HOSTS => {
            if saved.is_empty() {
                return tool_result(
                    "No saved SSH servers in Star Code yet. You can still call ssh_exec directly with user@host[:port] or ask the user to add a server in the SSH sidebar.".into(),
                    false,
                );
            }
            let views: Vec<SshHostView> = saved.iter().map(|h| h.to_view()).collect();
            tool_result(
                serde_json::to_string_pretty(&views).unwrap_or_else(|_| "[]".into()),
                false,
            )
        }
        SSH_EXEC => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'host'".into(), true);
            };
            let Some(command) = str_arg("command").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'command'".into(), true);
            };
            let Some(host) = resolve_ssh_host_from_list(&saved, &host_q, args) else {
                return tool_result(unknown_host_message(&saved, &host_q), true);
            };
            let cwd = str_arg("cwd");
            let use_sudo = args.get("sudo").and_then(Value::as_bool).unwrap_or(false);
            let default_timeout = state
                .store
                .get_settings()
                .map(|s| s.ssh_default_timeout_secs)
                .unwrap_or(DEFAULT_TIMEOUT_SECS);
            let secs = args
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(default_timeout)
                .clamp(1, MAX_TIMEOUT_SECS);
            match star_workspace::ssh::exec_command(
                &host,
                &command,
                cwd.as_deref(),
                use_sudo,
                Some(Duration::from_secs(secs)),
            )
            .await
            {
                Ok((res, fp)) => {
                    record_probe(state, &host, fp.as_deref());
                    format_exec(res)
                }
                Err(e) => tool_result(format_ssh_err(&host, &e), true),
            }
        }
        SSH_INSTALL => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'host'".into(), true);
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
                return tool_result("missing non-empty 'packages' array".into(), true);
            }
            let Some(host) = resolve_ssh_host_from_list(&saved, &host_q, args) else {
                return tool_result(unknown_host_message(&saved, &host_q), true);
            };
            let update_index = args
                .get("update_index")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            match star_workspace::ssh::install_packages(&host, &packages, update_index).await {
                Ok((res, fp)) => {
                    record_probe(state, &host, fp.as_deref());
                    format_exec(res)
                }
                Err(e) => tool_result(format_ssh_err(&host, &e), true),
            }
        }
        SSH_READ_FILE => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'host'".into(), true);
            };
            let Some(path) = str_arg("path").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'path'".into(), true);
            };
            let Some(host) = resolve_ssh_host_from_list(&saved, &host_q, args) else {
                return tool_result(unknown_host_message(&saved, &host_q), true);
            };
            let start = args.get("start_line").and_then(Value::as_u64);
            let end = args.get("end_line").and_then(Value::as_u64);
            match star_workspace::ssh::read_remote_file(&host, &path, start, end).await {
                Ok(text) => tool_result(truncate_str(&text, MAX_READ_BYTES), false),
                Err(e) => tool_result(format_ssh_err(&host, &e), true),
            }
        }
        SSH_WRITE_FILE => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'host'".into(), true);
            };
            let Some(path) = str_arg("path").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'path'".into(), true);
            };
            let content = str_arg("content").unwrap_or_default();
            let use_sudo = args.get("sudo").and_then(Value::as_bool).unwrap_or(false);
            let Some(host) = resolve_ssh_host_from_list(&saved, &host_q, args) else {
                return tool_result(unknown_host_message(&saved, &host_q), true);
            };
            match star_workspace::ssh::write_remote_file(&host, &path, &content, use_sudo).await {
                Ok(msg) => tool_result(msg, false),
                Err(e) => tool_result(format_ssh_err(&host, &e), true),
            }
        }
        SSH_EDIT_FILE => {
            let Some(host_q) = str_arg("host").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'host'".into(), true);
            };
            let Some(path) = str_arg("path").filter(|s| !s.trim().is_empty()) else {
                return tool_result("missing 'path'".into(), true);
            };
            let edits = match parse_edit_specs(args) {
                Ok(e) => e,
                Err(msg) => return tool_result(msg, true),
            };
            let use_sudo = args.get("sudo").and_then(Value::as_bool).unwrap_or(false);
            let Some(host) = resolve_ssh_host_from_list(&saved, &host_q, args) else {
                return tool_result(unknown_host_message(&saved, &host_q), true);
            };
            let orig = match star_workspace::ssh::read_remote_file(&host, &path, None, None).await {
                Ok(t) => t,
                Err(e) => return tool_result(format_ssh_err(&host, &e), true),
            };
            let edited = match star_providers::edit::apply_edits_in_memory(&orig, &path, &edits) {
                Ok(res) => res,
                Err(e) => return tool_result(e, true),
            };
            match star_workspace::ssh::write_remote_file(&host, &path, &edited.new_content, use_sudo).await {
                Ok(_) => tool_result(
                    format!(
                        "Edited {}:{} ({} replacement{}).\n\n{}",
                        host.name,
                        path,
                        edited.replacements,
                        if edited.replacements == 1 { "" } else { "s" },
                        edited.unified_diff
                    ),
                    false,
                ),
                Err(e) => tool_result(format_ssh_err(&host, &e), true),
            }
        }
        other => tool_result(
            format!(
                "Unknown Star Code MCP tool '{other}'. Available tools: ask_question, ssh_list_hosts, ssh_exec, ssh_install, ssh_read_file, ssh_write_file, ssh_edit_file."
            ),
            true,
        ),
    }
}

async fn handle_one(state: &AppState, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);

    // JSON-RPC notification (no `id`): accept silently.
    let id = match id {
        Some(v) if !v.is_null() => v,
        _ => return None,
    };

    match method {
        "initialize" => {
            let req_ver = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            let ver = match req_ver {
                "2024-11-05" | "2025-03-26" | "2025-06-18" => req_ver,
                _ => "2025-03-26",
            };
            Some(rpc_ok(
                id,
                json!({
                    "protocolVersion": ver,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "star-ssh",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": "Use ask_question to ask the user structured multiple-choice clarifying questions inside Star Code's UI, and ssh_* tools to manage Star Code's saved SSH servers directly."
                }),
            ))
        }
        "ping" => Some(rpc_ok(id, json!({}))),
        "tools/list" => {
            let enable_ssh = state
                .store
                .get_settings()
                .map(|s| s.enable_ssh_tools)
                .unwrap_or(true);
            let mut specs = vec![ask_question_tool_spec()];
            if enable_ssh {
                specs.extend(ssh_tool_specs());
            }
            let tools: Vec<Value> = specs
                .into_iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "inputSchema": t.parameters,
                    })
                })
                .collect();
            Some(rpc_ok(id, json!({ "tools": tools })))
        }
        "tools/call" => {
            let tool_name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if tool_name.is_empty() {
                return Some(rpc_err(id, -32602, "Missing tool name"));
            }
            let res = call_tool(state, tool_name, &args).await;
            Some(rpc_ok(id, res))
        }
        "resources/list" => Some(rpc_ok(id, json!({ "resources": [] }))),
        "prompts/list" => Some(rpc_ok(id, json!({ "prompts": [] }))),
        _ => Some(rpc_err(id, -32601, format!("Method not found: {method}"))),
    }
}

pub async fn post_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    if !authorized(&headers, &state.mcp_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }

    let session_id = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("star-ssh-{}", uuid::Uuid::new_v4().simple()));

    let mut resp = match payload {
        Value::Array(items) => {
            let mut out = Vec::new();
            for item in &items {
                if let Some(r) = handle_one(&state, item).await {
                    out.push(r);
                }
            }
            if out.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                (StatusCode::OK, Json(Value::Array(out))).into_response()
            }
        }
        obj @ Value::Object(_) => match handle_one(&state, &obj).await {
            Some(r) => (StatusCode::OK, Json(r)).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
        _ => (
            StatusCode::BAD_REQUEST,
            Json(rpc_err(Value::Null, -32600, "Invalid JSON-RPC payload")),
        )
            .into_response(),
    };

    if let Ok(hv) = HeaderValue::from_str(&session_id) {
        resp.headers_mut().insert("mcp-session-id", hv);
    }
    resp
}

pub async fn get_handler() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

pub async fn delete_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> StatusCode {
    if !authorized(&headers, &state.mcp_token) {
        return StatusCode::UNAUTHORIZED;
    }
    StatusCode::OK
}
