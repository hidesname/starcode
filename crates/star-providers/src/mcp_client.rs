//! Pure-Rust Model Context Protocol (MCP) Client Pool supporting both `stdio` and
//! Streamable HTTP/SSE transports, tool discovery, safe tool deferral (>24 tools),
//! live connector status reporting, and Win32 Job Object process cleanup.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use star_protocol::ConnectorItem;
use star_workspace::JobGuard;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::{Mutex, RwLock, oneshot};

use crate::sse::SseParser;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
pub const TOOL_DEFER_THRESHOLD: usize = 24;

#[derive(Debug, Clone)]
pub struct McpToolInfo {
    pub connector_id: String,
    pub connector_name: String,
    /// Exposed model tool name: `mcp__<connector_slug>__<tool_slug>`
    pub full_name: String,
    /// Original MCP server tool name
    pub raw_name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Default)]
pub struct ConnectorRuntimeStatus {
    pub connector_id: String,
    /// `"connected"` | `"connecting"` | `"error"` | `"disabled"`
    pub status: String,
    pub tools: Vec<McpToolInfo>,
    pub detail: Option<String>,
}

enum Transport {
    Stdio(Arc<StdioClient>),
    Http(Arc<HttpClient>),
}

struct McpConnection {
    fingerprint: String,
    transport: Transport,
}

impl McpConnection {
    async fn call_tool(&self, raw_name: &str, args: Value) -> Result<Value> {
        let params = json!({
            "name": raw_name,
            "arguments": args,
        });
        match &self.transport {
            Transport::Stdio(s) => s.request("tools/call", params).await,
            Transport::Http(h) => h.request("tools/call", params).await,
        }
    }

    async fn close(&self) {
        if let Transport::Stdio(s) = &self.transport {
            s.close().await;
        }
    }
}

/// Shared pool of active MCP client connections across all threads.
pub struct McpClientPool {
    http: reqwest::Client,
    connections: RwLock<HashMap<String, Arc<McpConnection>>>,
    statuses: RwLock<HashMap<String, ConnectorRuntimeStatus>>,
}

impl std::fmt::Debug for McpClientPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpClientPool").finish_non_exhaustive()
    }
}

impl Default for McpClientPool {
    fn default() -> Self {
        Self::new(crate::http_client())
    }
}

impl McpClientPool {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            connections: RwLock::new(HashMap::new()),
            statuses: RwLock::new(HashMap::new()),
        }
    }

    /// Reconcile the live pool with the given list of connectors. Never returns an error if one
    /// connector fails; failures are captured cleanly in `statuses()`.
    pub async fn sync_connectors(&self, connectors: &[ConnectorItem]) {
        let desired: HashMap<String, &ConnectorItem> =
            connectors.iter().map(|c| (c.id.clone(), c)).collect();

        // 1. Remove deleted, disabled, or config-changed connections.
        let mut to_close = Vec::new();
        {
            let mut conns = self.connections.write().await;
            let mut stats = self.statuses.write().await;
            let existing_ids: Vec<String> = conns.keys().cloned().collect();
            for id in existing_ids {
                let keep = desired.get(&id).is_some_and(|c| {
                    c.enabled && conns.get(&id).is_some_and(|conn| conn.fingerprint == fingerprint(c))
                });
                if !keep {
                    if let Some(old) = conns.remove(&id) {
                        to_close.push(old);
                    }
                    stats.remove(&id);
                }
            }
            // Prune stale status entries for deleted connectors
            stats.retain(|id, _| desired.contains_key(id));
        }
        for old in to_close {
            old.close().await;
        }

        // 2. Connect newly enabled connectors concurrently with bounded timeout.
        let mut to_connect = Vec::new();
        {
            let conns = self.connections.read().await;
            let mut stats = self.statuses.write().await;
            for c in connectors {
                if !c.enabled {
                    stats.insert(
                        c.id.clone(),
                        ConnectorRuntimeStatus {
                            connector_id: c.id.clone(),
                            status: "disabled".into(),
                            tools: Vec::new(),
                            detail: None,
                        },
                    );
                    continue;
                }
                if !conns.contains_key(&c.id) {
                    stats.insert(
                        c.id.clone(),
                        ConnectorRuntimeStatus {
                            connector_id: c.id.clone(),
                            status: "connecting".into(),
                            tools: Vec::new(),
                            detail: None,
                        },
                    );
                    to_connect.push(c.clone());
                }
            }
        }

        let tasks = to_connect.into_iter().map(|c| {
            let http = self.http.clone();
            async move {
                let res = tokio::time::timeout(
                    Duration::from_secs(20),
                    connect_one(&http, &c),
                )
                .await;
                (c, res)
            }
        });
        let results = futures_util::future::join_all(tasks).await;

        let mut conns = self.connections.write().await;
        let mut stats = self.statuses.write().await;
        for (c, res) in results {
            match res {
                Ok(Ok((conn, tools))) => {
                    let count = tools.len();
                    conns.insert(c.id.clone(), Arc::new(conn));
                    stats.insert(
                        c.id.clone(),
                        ConnectorRuntimeStatus {
                            connector_id: c.id.clone(),
                            status: "connected".into(),
                            tools,
                            detail: Some(format!("{count} tool{}", if count == 1 { "" } else { "s" })),
                        },
                    );
                }
                Ok(Err(e)) => {
                    stats.insert(
                        c.id.clone(),
                        ConnectorRuntimeStatus {
                            connector_id: c.id.clone(),
                            status: "error".into(),
                            tools: Vec::new(),
                            detail: Some(format!("{e:#}")),
                        },
                    );
                }
                Err(_) => {
                    stats.insert(
                        c.id.clone(),
                        ConnectorRuntimeStatus {
                            connector_id: c.id.clone(),
                            status: "error".into(),
                            tools: Vec::new(),
                            detail: Some("Connection timed out after 20s".into()),
                        },
                    );
                }
            }
        }
    }

    pub async fn statuses(&self) -> HashMap<String, ConnectorRuntimeStatus> {
        self.statuses.read().await.clone()
    }

    pub async fn all_tools(&self) -> Vec<McpToolInfo> {
        let stats = self.statuses.read().await;
        let mut out: Vec<McpToolInfo> = stats
            .values()
            .filter(|s| s.status == "connected")
            .flat_map(|s| s.tools.iter().cloned())
            .collect();
        out.sort_by(|a, b| a.full_name.cmp(&b.full_name));
        out
    }

    pub async fn search_tools(&self, query: &str, limit: usize) -> Vec<McpToolInfo> {
        let q = query.trim().to_ascii_lowercase();
        let tokens: Vec<&str> = q.split_whitespace().collect();
        let mut scored: Vec<(i32, McpToolInfo)> = self
            .all_tools()
            .await
            .into_iter()
            .filter_map(|t| {
                if tokens.is_empty() {
                    return Some((1, t));
                }
                let hay = format!(
                    "{} {} {} {}",
                    t.full_name, t.raw_name, t.connector_name, t.description
                )
                .to_ascii_lowercase();
                let mut score = 0;
                for tok in &tokens {
                    if t.raw_name.to_ascii_lowercase().contains(tok) {
                        score += 20;
                    } else if t.connector_name.to_ascii_lowercase().contains(tok) {
                        score += 12;
                    } else if hay.contains(tok) {
                        score += 5;
                    } else {
                        return None;
                    }
                }
                Some((score, t))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.full_name.cmp(&b.1.full_name)));
        scored.into_iter().take(limit.max(1)).map(|(_, t)| t).collect()
    }

    pub async fn call_tool(&self, full_or_raw_name: &str, args: Value) -> Result<String> {
        let target = {
            let stats = self.statuses.read().await;
            stats
                .values()
                .filter(|s| s.status == "connected")
                .flat_map(|s| s.tools.iter())
                .find(|t| t.full_name == full_or_raw_name || t.raw_name == full_or_raw_name)
                .cloned()
        }
        .ok_or_else(|| anyhow!("MCP tool '{full_or_raw_name}' is not available"))?;

        let conn = {
            let conns = self.connections.read().await;
            conns.get(&target.connector_id).cloned()
        }
        .ok_or_else(|| anyhow!("MCP connector '{}' is not connected", target.connector_name))?;

        let result = conn.call_tool(&target.raw_name, args).await?;
        Ok(format_mcp_tool_result(&result))
    }

    pub async fn shutdown(&self) {
        let old: Vec<Arc<McpConnection>> = {
            let mut conns = self.connections.write().await;
            conns.drain().map(|(_, v)| v).collect()
        };
        for c in old {
            c.close().await;
        }
    }
}

fn fingerprint(c: &ConnectorItem) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        c.transport,
        c.command.as_deref().unwrap_or(""),
        c.args.join("\x1f"),
        c.url.as_deref().unwrap_or(""),
        c.enabled
    )
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    let clean = out.trim_matches('_').to_string();
    if clean.is_empty() { "mcp".into() } else { clean }
}

async fn connect_one(
    http: &reqwest::Client,
    c: &ConnectorItem,
) -> Result<(McpConnection, Vec<McpToolInfo>)> {
    let fp = fingerprint(c);
    let (transport, raw_tools) = if c.transport.eq_ignore_ascii_case("http") {
        let url = c
            .url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .ok_or_else(|| anyhow!("HTTP MCP connector '{}' has no URL", c.name))?;
        let client = Arc::new(HttpClient::new(http.clone(), url.to_string()));
        let tools = initialize_and_list_http(&client).await?;
        (Transport::Http(client), tools)
    } else {
        let cmd = c
            .command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("stdio MCP connector '{}' has no command", c.name))?;
        let client = Arc::new(StdioClient::spawn(cmd, &c.args).await?);
        let tools = match initialize_and_list_stdio(&client).await {
            Ok(t) => t,
            Err(e) => {
                client.close().await;
                return Err(e);
            }
        };
        (Transport::Stdio(client), tools)
    };

    let cslug = slug(&c.name);
    let tools = raw_tools
        .into_iter()
        .filter_map(|v| {
            let raw_name = v.get("name")?.as_str()?.trim().to_string();
            if raw_name.is_empty() {
                return None;
            }
            let description = v
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let input_schema = v
                .get("inputSchema")
                .cloned()
                .filter(|s| s.is_object())
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            let full_name = format!("mcp__{cslug}__{}", slug(&raw_name));
            Some(McpToolInfo {
                connector_id: c.id.clone(),
                connector_name: c.name.clone(),
                full_name,
                raw_name,
                description,
                input_schema,
            })
        })
        .collect();

    Ok((McpConnection { fingerprint: fp, transport }, tools))
}

async fn initialize_and_list_stdio(client: &StdioClient) -> Result<Vec<Value>> {
    let _ = client
        .request(
            "initialize",
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "star-code", "version": env!("CARGO_PKG_VERSION") }
            }),
        )
        .await
        .context("MCP stdio initialize")?;
    let _ = client.notify("notifications/initialized", json!({})).await;
    let res = client
        .request("tools/list", json!({}))
        .await
        .context("MCP stdio tools/list")?;
    Ok(res
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

async fn initialize_and_list_http(client: &HttpClient) -> Result<Vec<Value>> {
    let _ = client
        .request(
            "initialize",
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "star-code", "version": env!("CARGO_PKG_VERSION") }
            }),
        )
        .await
        .context("MCP HTTP initialize")?;
    let _ = client.notify("notifications/initialized", json!({})).await;
    let res = client
        .request("tools/list", json!({}))
        .await
        .context("MCP HTTP tools/list")?;
    Ok(res
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn format_mcp_tool_result(res: &Value) -> String {
    if let Some(items) = res.get("content").and_then(Value::as_array) {
        let parts: Vec<String> = items
            .iter()
            .filter_map(|item| {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    Some(t.to_string())
                } else {
                    Some(item.to_string())
                }
            })
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    serde_json::to_string_pretty(res).unwrap_or_else(|_| res.to_string())
}

// ───────────────────────────── Stdio JSON-RPC 2.0 client ─────────────────────────────

struct StdioClient {
    stdin: Mutex<Option<tokio::process::ChildStdin>>,
    child: Mutex<Option<Child>>,
    job: Mutex<Option<JobGuard>>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>,
    next_id: AtomicU64,
}

impl StdioClient {
    async fn spawn(program: &str, args: &[String]) -> Result<Self> {
        let mut cmd = if let Some(resolved) = crate::resolve_command(program) {
            let mut c = tokio::process::Command::new(&resolved.program);
            c.args(&resolved.prefix_args);
            c
        } else {
            tokio::process::Command::new(program)
        };
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            cmd.creation_flags(crate::cli::CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawning MCP stdio server '{program}'"))?;
        let job = child.id().and_then(|pid| JobGuard::attach(pid).ok());
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("MCP stdio server missing stdout"))?;

        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = pending.clone();

        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if let Some(id) = v.get("id").and_then(Value::as_u64) {
                    if let Some(tx) = pending_reader.lock().await.remove(&id) {
                        if let Some(err) = v.get("error") {
                            let msg = err
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("MCP error");
                            let _ = tx.send(Err(anyhow!("{msg}")));
                        } else {
                            let _ = tx.send(Ok(v.get("result").cloned().unwrap_or(Value::Null)));
                        }
                    }
                }
            }
            // Fail any remaining waiters if server exited
            let mut map = pending_reader.lock().await;
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(anyhow!("MCP stdio server closed stdout")));
            }
        });

        Ok(Self {
            stdin: Mutex::new(stdin),
            child: Mutex::new(Some(child)),
            job: Mutex::new(job),
            pending,
            next_id: AtomicU64::new(1),
        })
    }

    async fn write_json(&self, msg: &Value) -> Result<()> {
        let mut guard = self.stdin.lock().await;
        let stdin = guard
            .as_mut()
            .ok_or_else(|| anyhow!("MCP stdio stdin closed"))?;
        let mut line = serde_json::to_string(msg)?;
        line.push('\n');
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        }))
        .await
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        if let Err(e) = self
            .write_json(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params
            }))
            .await
        {
            self.pending.lock().await.remove(&id);
            return Err(e);
        }
        match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => bail!("MCP stdio channel closed for '{method}'"),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                bail!("MCP stdio request '{method}' timed out")
            }
        }
    }

    async fn close(&self) {
        let _ = self.stdin.lock().await.take();
        if let Some(mut job) = self.job.lock().await.take() {
            job.terminate();
        }
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
    }
}

// ───────────────────────────── Streamable HTTP / SSE client ─────────────────────────────

struct HttpClient {
    http: reqwest::Client,
    url: String,
    session_id: Mutex<Option<String>>,
    next_id: AtomicU64,
}

impl HttpClient {
    fn new(http: reqwest::Client, url: String) -> Self {
        Self {
            http,
            url,
            session_id: Mutex::new(None),
            next_id: AtomicU64::new(1),
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let body = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        let mut rb = self
            .http
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .timeout(REQUEST_TIMEOUT)
            .json(&body);
        if let Some(sid) = self.session_id.lock().await.clone() {
            rb = rb.header("Mcp-Session-Id", sid);
        }
        let _ = rb.send().await;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        let mut rb = self
            .http
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .timeout(REQUEST_TIMEOUT)
            .json(&body);
        if let Some(sid) = self.session_id.lock().await.clone() {
            rb = rb.header("Mcp-Session-Id", sid);
        }
        let resp = rb
            .send()
            .await
            .with_context(|| format!("MCP HTTP POST {}", self.url))?;

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.trim().is_empty())
        {
            *self.session_id.lock().await = Some(sid.trim().to_string());
        }

        let status = resp.status();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let raw_bytes = resp.bytes().await?;
        if !status.is_success() {
            let txt = String::from_utf8_lossy(&raw_bytes);
            bail!("MCP HTTP {} returned {}: {}", self.url, status.as_u16(), crate::truncate(&txt, 300));
        }

        let rpc_val: Value = if content_type.contains("text/event-stream") {
            let mut parser = SseParser::new();
            let mut events = parser.push(&raw_bytes);
            events.extend(parser.finish());
            events
                .into_iter()
                .filter_map(|e| serde_json::from_str::<Value>(e.data.trim()).ok())
                .find(|v| v.get("result").is_some() || v.get("error").is_some())
                .ok_or_else(|| anyhow!("MCP SSE response contained no JSON-RPC result"))?
        } else {
            serde_json::from_slice(&raw_bytes)
                .with_context(|| format!("parsing MCP JSON response from {}", self.url))?
        };

        if let Some(err) = rpc_val.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("MCP server error");
            bail!("{msg}");
        }
        Ok(rpc_val.get("result").cloned().unwrap_or(Value::Null))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn http_mcp_client_discovers_and_calls_tools() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..5 {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("{}");
                let v: Value = serde_json::from_str(body_str).unwrap_or(json!({}));
                let method = v.get("method").and_then(Value::as_str).unwrap_or("");
                let id = v.get("id").cloned().unwrap_or(json!(1));
                let resp_json = match method {
                    "initialize" => json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":MCP_PROTOCOL_VERSION}}),
                    "tools/list" => json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"echo","description":"Echo text","inputSchema":{"type":"object","properties":{"msg":{"type":"string"}}}}]}}),
                    "tools/call" => {
                        let msg = v.pointer("/params/arguments/msg").and_then(Value::as_str).unwrap_or("");
                        json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":format!("echo:{msg}")}]}})
                    }
                    _ => json!({"jsonrpc":"2.0","id":id,"result":{}}),
                };
                let body = resp_json.to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let pool = McpClientPool::default();
        let conn = ConnectorItem {
            id: "c1".into(),
            name: "Demo Server".into(),
            transport: "http".into(),
            command: None,
            args: vec![],
            url: Some(format!("http://{addr}/mcp")),
            description: "test".into(),
            enabled: true,
            source: "star-code".into(),
            editable: true,
            status: String::new(),
            tool_count: 0,
            tool_names: vec![],
            status_detail: None,
            created_at: String::new(),
        };
        pool.sync_connectors(&[conn]).await;
        let tools = pool.all_tools().await;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].full_name, "mcp__demo_server__echo");

        let out = pool.call_tool("mcp__demo_server__echo", json!({"msg": "hello"})).await.unwrap();
        assert_eq!(out, "echo:hello");
    }
}
