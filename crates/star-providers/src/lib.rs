//! Star Code provider layer: provider discovery / redacted views, connectivity probes, and
//! the streaming agent runner for every [`ProviderKind`].
//!
//! # Event contract for [`ProviderRunner::run_turn`]
//! * Zero or more `TextDelta` / `ReasoningDelta` / `ToolStep` / `ApprovalNeeded` / `Usage` events.
//! * `ToolStep` events are *upserts* keyed by `ToolStep::id` (first `Running`, then
//!   `Completed` / `Failed`).
//! * `Usage` carries cumulative totals for the whole turn so far; the latest one wins.
//! * `ApprovalNeeded` is informational: it is emitted right before the runner blocks on
//!   [`ApprovalGate::request_approval`] with the very same request. The gate is the
//!   authority (persist it / ask the user there); the event can be ignored.
//! * Exactly one terminal event: `Done` (success, or cancelled via the watch channel) or
//!   `Error(msg)` (in which case `run_turn` also returns `Err`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use star_protocol::{
    ApprovalRequest, ApprovalState, ChatMessage, MessageRole, ModelDescriptor, PermissionMode,
    ProviderConfig, ProviderKind, ProviderView, SshHostConfig, ToolStep,
};
use tokio::sync::{mpsc, watch};

mod acp;
mod anthropic;
pub mod auth;
pub mod cli;
pub mod discovery;
mod gemini;
mod openai;
mod probe;
pub mod sse;
pub mod tools;

pub use auth::{
    CliLoginMode, LoginCodeSubmitter, LoginCompletion, ProviderAuthInfo, SpawnedLogin,
    supports_cli_auth,
};
pub use cli::sync_agy_ssh_mcp;
pub use discovery::{
    ResolvedCommand, build_provider_views_full, build_provider_views_with_auth, default_command,
    find_executable, is_local_url, resolve_command,
};
pub use sse::{SseEvent, SseParser};

/// Streaming event produced by a provider run.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    TextDelta(String),
    /// Signals that a new assistant output step is beginning; any prior streamed text
    /// was an intermediate progress update rather than part of the next output block.
    StepBoundary,
    ReasoningDelta(String),
    ToolStep(ToolStep),
    ApprovalNeeded(ApprovalRequest),
    Usage { input_tokens: Option<u64>, output_tokens: Option<u64>, cost_usd: Option<f64> },
    Done,
    Error(String),
}

/// Asked before any gated action (file writes / shell commands, depending on
/// [`PermissionMode`]). Return `true` to allow.
#[async_trait]
pub trait ApprovalGate: Send + Sync {
    async fn request_approval(&self, req: ApprovalRequest) -> bool;
}

/// Gate that approves everything (useful for tests / full-access runs).
pub struct AutoApprove;
#[async_trait]
impl ApprovalGate for AutoApprove {
    async fn request_approval(&self, _req: ApprovalRequest) -> bool {
        true
    }
}

/// Gate that declines everything.
pub struct AutoDecline;
#[async_trait]
impl ApprovalGate for AutoDecline {
    async fn request_approval(&self, _req: ApprovalRequest) -> bool {
        false
    }
}

/// Loopback Streamable HTTP MCP endpoint hosted by `star-server` so wrapped CLI harnesses
/// (`agy`, `claude`, `codex`, `opencode`) get first-class access to Star Code's SSH tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshMcpEndpoint {
    pub url: String,
    pub bearer_token: String,
}

/// Everything needed to run one agent turn.
#[derive(Debug, Clone)]
pub struct RunRequest {
    pub thread_id: String,
    pub run_id: String,
    /// Working directory (project / worktree path). Defaults to the process cwd.
    pub cwd: Option<String>,
    pub provider: ProviderConfig,
    pub model_id: String,
    pub effort: Option<String>,
    pub permission_mode: PermissionMode,
    /// Prior conversation. If its last entry is a user message whose text equals
    /// `user_prompt`, it is treated as the current prompt and not duplicated.
    pub history: Vec<ChatMessage>,
    pub user_prompt: String,
    /// Saved SSH servers available to the agent's built-in SSH tools (passwords never exposed in prompts).
    pub ssh_hosts: Vec<SshHostConfig>,
    /// Optional loopback MCP endpoint exposing Star Code's SSH tools to wrapped CLI harnesses.
    pub ssh_mcp: Option<SshMcpEndpoint>,
    /// Nesting depth for delegated subagents (0 = primary conversation agent; max 2).
    pub subagent_depth: u8,
    /// When true (e.g. research subagent), restrict native tools strictly to read-only inspection.
    pub read_only_tools: bool,
    /// Optional system prompt override used by delegated subagents.
    pub system_override: Option<String>,
    /// Optional global user custom instructions appended to the prompt.
    pub custom_instructions: Option<String>,
}

/// Result of [`ProviderRunner::probe_provider`] (`POST /api/providers/{id}/test`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub ok: bool,
    pub detail: String,
    pub models: Vec<ModelDescriptor>,
}

/// Runs agent turns against any configured provider.
#[derive(Clone)]
pub struct ProviderRunner {
    http: reqwest::Client,
}

impl Default for ProviderRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRunner {
    pub fn new() -> Self {
        Self { http: http_client() }
    }

    pub(crate) fn from_http(http: reqwest::Client) -> Self {
        Self { http }
    }

    /// Client-safe views: availability detection (CLI binaries on PATH and common install
    /// dirs, API key / local URL readiness). Never includes raw API keys or headers.
    pub fn build_provider_views(configs: &[ProviderConfig]) -> Vec<ProviderView> {
        discovery::build_provider_views(configs)
    }

    /// Client-safe views overlaid with live auth state, connected accounts, and active auth sessions.
    pub fn build_provider_views_full(
        configs: &[ProviderConfig],
        auth: &std::collections::HashMap<String, ProviderAuthInfo>,
        accounts: &std::collections::HashMap<String, Vec<star_protocol::ProviderAccountView>>,
        sessions: &std::collections::HashMap<String, star_protocol::AuthFlowSessionView>,
    ) -> Vec<ProviderView> {
        discovery::build_provider_views_full(configs, auth, accounts, sessions)
    }

    /// Expose the shared HTTP client for OAuth / account verification flows.
    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    /// Spawn a CLI login process in a specific official mode (Browser, Console, ManualCode, DeviceCode).
    pub fn spawn_provider_login_mode(
        config: &ProviderConfig,
        mode: CliLoginMode,
    ) -> anyhow::Result<SpawnedLogin> {
        auth::spawn_login_with_mode(config, mode)
    }

    /// Client-safe views overlaid with live CLI authentication state (Google / Anthropic / OpenAI).
    pub fn build_provider_views_with_auth(
        configs: &[ProviderConfig],
        auth: &std::collections::HashMap<String, ProviderAuthInfo>,
    ) -> Vec<ProviderView> {
        discovery::build_provider_views_with_auth(configs, auth)
    }

    /// Check account sign-in state for a CLI-backed provider (`agy`, `claude`, `codex`).
    pub async fn check_provider_auth(config: &ProviderConfig) -> ProviderAuthInfo {
        auth::check_provider_auth(config).await
    }

    /// Sign out of a CLI-backed provider (`agy logout`, `claude auth logout`, `codex logout`).
    pub async fn logout_provider(config: &ProviderConfig) -> star_protocol::ProviderAuthActionResult {
        auth::logout_provider(config).await
    }

    /// Spawn the CLI browser OAuth sign-in flow (`agy login`, `claude auth login`, `codex login`).
    pub fn spawn_provider_login(config: &ProviderConfig) -> anyhow::Result<SpawnedLogin> {
        auth::spawn_login(config)
    }

    /// Fetch live subscription quota buckets when supported by the provider CLI (e.g. `agy usage`).
    pub async fn fetch_provider_quota(
        config: &ProviderConfig,
        account: Option<String>,
    ) -> Option<star_protocol::ProviderQuotaSnapshot> {
        auth::fetch_provider_quota(config, account).await
    }

    /// Connectivity test: `GET /models` for OpenAI-compatible, key validation for
    /// Anthropic/Gemini, `--version` for CLI harnesses, `initialize` for ACP agents.
    pub async fn probe_provider(config: &ProviderConfig) -> ProbeResult {
        probe::probe_provider(config).await
    }

    /// Run one turn, streaming [`AgentEvent`]s to `tx`. Setting `cancel` to `true` stops the
    /// run (HTTP streams are dropped, child processes are killed) and ends with `Done`.
    pub async fn run_turn(
        &self,
        req: RunRequest,
        tx: mpsc::UnboundedSender<AgentEvent>,
        gate: Arc<dyn ApprovalGate>,
        cancel: watch::Receiver<bool>,
    ) -> anyhow::Result<()> {
        let ctx = TurnCtx { req, tx: tx.clone(), gate, cancel, http: self.http.clone() };
        let result = if ctx.is_cancelled() {
            Ok(())
        } else {
            match ctx.req.provider.kind {
                ProviderKind::OpenaiCompatible => openai::run(&ctx).await,
                ProviderKind::Anthropic => anthropic::run(&ctx).await,
                ProviderKind::Gemini => gemini::run(&ctx).await,
                ProviderKind::ClaudeCli => cli::run_claude(&ctx).await,
                ProviderKind::CodexCli => cli::run_codex(&ctx).await,
                ProviderKind::OpencodeCli => cli::run_opencode(&ctx).await,
                ProviderKind::AntigravityCli => cli::run_antigravity(&ctx).await,
                ProviderKind::AcpStdio => acp::run(&ctx).await,
            }
        };
        match result {
            Ok(()) => {
                let _ = tx.send(AgentEvent::Done);
                Ok(())
            }
            Err(e) => {
                let _ = tx.send(AgentEvent::Error(format!("{e:#}")));
                Err(e)
            }
        }
    }
}

pub(crate) fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(300))
        .user_agent(concat!("star-code/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

// ====================================================================== shared run context

pub(crate) struct TurnCtx {
    pub req: RunRequest,
    pub tx: mpsc::UnboundedSender<AgentEvent>,
    pub gate: Arc<dyn ApprovalGate>,
    pub cancel: watch::Receiver<bool>,
    pub http: reqwest::Client,
}

impl TurnCtx {
    pub fn emit(&self, ev: AgentEvent) {
        let _ = self.tx.send(ev);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.cancel.borrow()
    }

    /// Future that resolves once cancellation is requested (never, if the sender is gone).
    pub fn cancelled(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        cancelled(self.cancel.clone())
    }

    pub fn cwd(&self) -> PathBuf {
        match self.req.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(c) => PathBuf::from(c),
            None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        }
    }

    pub fn api_key(&self) -> Option<String> {
        self.req.provider.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()).map(str::to_string)
    }

    pub fn base_url(&self) -> Option<String> {
        self.req
            .provider
            .base_url
            .as_deref()
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty())
    }

    pub fn effort(&self) -> Option<Effort> {
        Effort::parse(self.req.effort.as_deref())
    }

    /// Descriptor of the selected model, if the provider lists it.
    pub fn model_descriptor(&self) -> Option<&ModelDescriptor> {
        self.req.provider.models.iter().find(|m| m.id == self.req.model_id)
    }

    pub fn new_approval(&self, title: &str, command: &str, detail: Option<String>) -> ApprovalRequest {
        ApprovalRequest {
            id: uuid::Uuid::new_v4().to_string(),
            thread_id: self.req.thread_id.clone(),
            run_id: self.req.run_id.clone(),
            title: title.to_string(),
            command: command.to_string(),
            detail,
            state: ApprovalState::Pending,
            created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        }
    }

    /// Emit `ApprovalNeeded` and block on the gate. Cancellation counts as "declined".
    pub async fn ask_approval(&self, approval: ApprovalRequest) -> bool {
        self.emit(AgentEvent::ApprovalNeeded(approval.clone()));
        let gate = self.gate.clone();
        tokio::select! {
            biased;
            _ = self.cancelled() => false,
            ok = gate.request_approval(approval) => ok,
        }
    }

    /// Conversation (role, text) pairs ending with the current user prompt.
    pub fn conversation(&self) -> Vec<(MessageRole, String)> {
        conversation(&self.req.history, &self.req.user_prompt)
    }
}

pub(crate) async fn cancelled(mut rx: watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Normalised reasoning effort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Low,
    Medium,
    High,
    Max,
}

impl Effort {
    pub fn parse(s: Option<&str>) -> Option<Effort> {
        match s?.trim().to_ascii_lowercase().as_str() {
            "minimal" | "min" | "low" => Some(Effort::Low),
            "medium" | "med" | "default" => Some(Effort::Medium),
            "high" => Some(Effort::High),
            "max" | "maximum" | "xhigh" | "extra" | "extra-high" | "ultra" => Some(Effort::Max),
            _ => None,
        }
    }

    /// OpenAI / Codex style lowercase level (`max` maps to `high`).
    pub fn openai_level(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High | Effort::Max => "high",
        }
    }

    /// Antigravity CLI `--effort` value (`low|medium|high|xhigh|max`).
    pub fn agy_level(self, raw: Option<&str>) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Max => {
                if raw.is_some_and(|r| r.trim().eq_ignore_ascii_case("max")) {
                    "max"
                } else {
                    "xhigh"
                }
            }
        }
    }
}

pub(crate) fn conversation(history: &[ChatMessage], prompt: &str) -> Vec<(MessageRole, String)> {
    let mut hist: &[ChatMessage] = history;
    if let Some(last) = hist.last() {
        if last.role == MessageRole::User && last.text.trim() == prompt.trim() {
            hist = &hist[..hist.len() - 1];
        }
    }
    let mut out: Vec<(MessageRole, String)> = hist
        .iter()
        .filter(|m| !m.text.trim().is_empty())
        .map(|m| (m.role.clone(), m.text.clone()))
        .collect();
    out.push((MessageRole::User, prompt.to_string()));
    out
}

pub(crate) fn system_prompt(ctx: &TurnCtx) -> String {
    if let Some(custom) = ctx
        .req
        .system_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return custom.to_string();
    }
    let mut s = format!(
        "You are Star Code, an expert autonomous software engineering agent.\n\
         Working directory: {}\nOperating system: {}\n\n\
         You can inspect and modify the project with the tools read_file, write_file, list_dir, \
         run_command, web_search, and spawn_subagent. You also have built-in SSH tools \
         (ssh_list_hosts, ssh_exec, ssh_install, ssh_read_file, ssh_write_file) to access saved \
         remote servers, run commands, install packages, and manage remote files directly without \
         writing ad-hoc SSH scripts. Use `spawn_subagent` whenever the user asks for a subagent \
         or when a task benefits from delegating focused codebase research, parallel audits, or \
         isolated work to a specialist subagent (you can call `spawn_subagent` multiple times in \
         parallel). Relative paths are resolved against the working directory. Prefer small, \
         verifiable steps: read before you edit, and run the project's build or tests when useful. \
         When the task is complete, reply with a concise summary of what you did.",
        ctx.cwd().display(),
        std::env::consts::OS
    );
    if !ctx.req.ssh_hosts.is_empty() {
        s.push_str("\n\nConfigured SSH servers (pass `host` by name, id, or user@host to SSH tools):");
        for h in &ctx.req.ssh_hosts {
            let mut meta = vec![format!("{}@{}:{}", h.username, h.host, h.port)];
            if let Some(os) = h.last_os.as_deref().filter(|v| !v.is_empty()) {
                meta.push(os.to_string());
            }
            if let Some(pm) = h.last_pkg_manager.as_deref().filter(|v| !v.is_empty()) {
                meta.push(format!("pkg:{pm}"));
            }
            if let Some(dir) = h.default_path.as_deref().filter(|v| !v.is_empty()) {
                meta.push(format!("cwd:{dir}"));
            }
            s.push_str(&format!("\n- {} ({})", h.name, meta.join(" · ")));
        }
    }
    let extra: Vec<&str> = ctx
        .req
        .history
        .iter()
        .filter(|m| m.role == MessageRole::System && !m.text.trim().is_empty())
        .map(|m| m.text.as_str())
        .collect();
    if !extra.is_empty() {
        s.push_str("\n\n");
        s.push_str(&extra.join("\n\n"));
    }
    if let Some(instr) = ctx
        .req
        .custom_instructions
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        s.push_str("\n\nUser custom instructions:\n");
        s.push_str(instr);
    }
    s
}

/// Truncate to at most `max` bytes on a char boundary, appending a marker when cut.
pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... [truncated {} bytes]", &s[..end], s.len() - end)
}

/// Pull a human readable message out of an API error body.
pub(crate) fn api_error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        let v = if v.is_array() { v.get(0).cloned().unwrap_or(v) } else { v };
        if let Some(m) = v.pointer("/error/message").and_then(|m| m.as_str()) {
            return m.to_string();
        }
        if let Some(m) = v.get("error").and_then(|m| m.as_str()) {
            return m.to_string();
        }
        if let Some(m) = v.get("message").and_then(|m| m.as_str()) {
            return m.to_string();
        }
    }
    truncate(body.trim(), 600)
}

#[cfg(test)]
mod tests;
