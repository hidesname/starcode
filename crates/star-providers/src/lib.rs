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

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use star_protocol::{
    AnswerQuestionRequest, ApprovalRequest, ApprovalState, ChatMessage, MessageAttachment,
    MessageRole, ModelDescriptor, PermissionMode, ProviderConfig, ProviderKind, ProviderView,
    QuestionPrompt, SkillItem, SshHostConfig, TodoItem, ToolStep, TurnMode,
};
use star_workspace::instructions::WorkspaceInstructions;
use tokio::sync::{mpsc, watch};

mod acp;
mod anthropic;
pub mod auth;
pub mod cli;
pub mod compaction;
pub mod discovery;
pub mod edit;
mod gemini;
pub mod mcp_client;
mod openai;
mod probe;
pub mod search;
pub mod sse;
pub mod stuck_detector;
pub mod subagent_transcript;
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
pub use mcp_client::{ConnectorRuntimeStatus, McpClientPool, McpToolInfo};
pub use sse::{SseEvent, SseParser};
pub use stuck_detector::{StuckDetector, StuckVerdict};

/// Streaming event produced by a provider run.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    TextDelta(String),
    /// Signals that a new assistant output step is beginning; any prior streamed text
    /// was an intermediate progress update rather than part of the next output block.
    StepBoundary,
    ReasoningDelta(String),
    ToolStep(ToolStep),
    TodosUpdated(Vec<TodoItem>),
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

    /// Ask the user one or more structured clarifying questions and wait for their answers.
    /// Returns `None` if no interactive UI gate is attached or the turn was cancelled.
    async fn ask_question(&self, _req: QuestionPrompt) -> Option<AnswerQuestionRequest> {
        None
    }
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
    /// Multimodal attachments (e.g. pasted screenshots) for the current user prompt.
    pub attachments: Vec<MessageAttachment>,
    /// Normal vs read-only Plan Mode.
    pub turn_mode: TurnMode,
    /// Trust-gated project rules and progressive skill summaries for the current workspace.
    pub workspace_instructions: Option<WorkspaceInstructions>,
    /// Live MCP client pool for invoking external MCP server tools.
    pub mcp_pool: Option<Arc<McpClientPool>>,
    /// Data directory for Managed Tool Output Spilling (`.star-data/tool-outputs/`).
    pub data_dir: Option<PathBuf>,
    /// Discovered skills available to the `load_skill` tool (trust-filtered for project skills).
    pub skills: Vec<SkillItem>,
    /// When true (Chat mode), run a pure conversational turn with all coding/workspace/SSH/MCP tools disabled.
    pub pure_chat: bool,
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
        let mcp_tools = match &req.mcp_pool {
            Some(pool) => pool.all_tools().await,
            None => Vec::new(),
        };
        let ctx = TurnCtx::new(req, tx.clone(), gate, cancel, self.http.clone(), mcp_tools);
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
    pub read_files: Arc<edit::ReadFileTracker>,
    pub mcp_tools: Vec<McpToolInfo>,
    pub applied_rule_files: Mutex<HashSet<String>>,
}

impl TurnCtx {
    pub fn new(
        req: RunRequest,
        tx: mpsc::UnboundedSender<AgentEvent>,
        gate: Arc<dyn ApprovalGate>,
        cancel: watch::Receiver<bool>,
        http: reqwest::Client,
        mcp_tools: Vec<McpToolInfo>,
    ) -> Self {
        Self {
            req,
            tx,
            gate,
            cancel,
            http,
            read_files: Arc::new(edit::ReadFileTracker::default()),
            mcp_tools,
            applied_rule_files: Mutex::new(HashSet::new()),
        }
    }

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
        if self.req.pure_chat {
            if let Some(ref data_dir) = self.req.data_dir {
                let sandbox = data_dir.join("chat-workspace");
                let _ = std::fs::create_dir_all(&sandbox);
                return sandbox;
            }
            return std::env::temp_dir();
        }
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

    /// Conversation (role, text) pairs from the active Context Epoch ending with the current prompt.
    pub fn conversation(&self) -> Vec<(MessageRole, String)> {
        let epoch = compaction::active_epoch(&self.req.history);
        conversation(&epoch, &self.req.user_prompt)
    }

    /// Conversation `(role, text, attachments)` pairs from the active Context Epoch ending with
    /// the current prompt + its attachments (for vision-capable providers).
    pub fn conversation_multimodal(&self) -> Vec<(MessageRole, String, Vec<MessageAttachment>)> {
        let epoch = compaction::active_epoch(&self.req.history);
        let mut hist: &[ChatMessage] = &epoch;
        let mut trailing_attachments = Vec::new();
        if let Some(last) = hist.last() {
            if last.role == MessageRole::User && last.text.trim() == self.req.user_prompt.trim() {
                trailing_attachments = last.attachments.clone();
                hist = &hist[..hist.len() - 1];
            }
        }
        let mut out: Vec<(MessageRole, String, Vec<MessageAttachment>)> = hist
            .iter()
            .filter(|m| !m.text.trim().is_empty() || !m.attachments.is_empty())
            .map(|m| (m.role.clone(), m.text.clone(), m.attachments.clone()))
            .collect();
        let current_attachments = if !self.req.attachments.is_empty() {
            self.req.attachments.clone()
        } else {
            trailing_attachments
        };
        out.push((MessageRole::User, self.req.user_prompt.clone(), current_attachments));
        out
    }

    /// True when the current turn is strictly read-only (research subagent OR Plan Mode).
    pub fn is_read_only(&self) -> bool {
        self.req.read_only_tools || self.req.turn_mode == TurnMode::Plan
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
    if ctx.req.pure_chat {
        let mut s = String::from(
            "You are Star Code in Chat mode — a helpful, clear, and direct AI assistant.\n\
             Respond conversationally in clean Markdown. Coding, filesystem, shell, SSH, and workspace tools are disabled in Chat mode; \
             answer directly from your knowledge, the conversation, and any attached images.\n\
             When you genuinely need a clarifying preference or choice from the user before answering, call `ask_question` \
             with concise multiple-choice options (prefix a recommended option with `(Recommended)`; do not add an 'Other' option since the UI adds one automatically).",
        );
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
        return s;
    }
    let mut s = format!(
        "You are Star Code, an expert autonomous software engineering agent.\n\
         Working directory: {}\nOperating system: {}\n\n\
         You have high-precision tools for inspecting and editing projects:\n\
         - `read_file`, `edit_file` (surgical search/replace with fuzzy seek & atomic multi-edits), \
           `apply_patch` (atomic multi-file *** Begin Patch updates), `write_file` (new files/full rewrites)\n\
         - `grep_search` (fast .gitignore-aware regex/literal search), `glob` (file discovery sorted by recent modification), `list_dir`\n\
         - `run_command`, `web_search`, `spawn_subagent`, `update_todo_list`, `load_skill`, `ask_question`\n\
         - Built-in SSH tools (`ssh_list_hosts`, `ssh_exec`, `ssh_install`, `ssh_read_file`, `ssh_write_file`, `ssh_edit_file`) for saved remote servers.\n\
         Always prefer `edit_file` or `apply_patch` over `write_file` when modifying existing files, and ALWAYS call `read_file` before `edit_file`. \
         Use `grep_search` and `glob` instead of shelling out to grep/find. Use `update_todo_list` on multi-step tasks to keep the user updated. \
         Use `ask_question` whenever you need a clarifying choice or user decision before proceeding (put a recommended option first prefixed with `(Recommended)` and omit 'Other' — the UI adds numbers and 'Other' automatically). \
         Use `spawn_subagent` when a task benefits from focused parallel codebase research or audits. \
         Relative paths resolve against the working directory. Verify edits with builds/tests when useful, and reply with a concise summary.",
        ctx.cwd().display(),
        std::env::consts::OS
    );
    if ctx.req.turn_mode == TurnMode::Plan {
        s.push_str(
            "\n\n<plan_mode>\n\
             You are currently in **Plan Mode** (strictly read-only). File-editing and mutating shell tools are disabled.\n\
             Explore the codebase with read-only tools, clarify assumptions, and output a clear, concrete, step-by-step implementation plan \
             listing exact file paths, key design decisions, and verification steps. Once the user approves your plan, you will execute it.\n\
             </plan_mode>",
        );
    }
    if let Some(wi) = &ctx.req.workspace_instructions {
        if let Some(block) = wi.render_system_block() {
            s.push_str("\n\n");
            s.push_str(&block);
        }
    }
    if ctx.mcp_tools.len() > mcp_client::TOOL_DEFER_THRESHOLD {
        s.push_str(&format!(
            "\n\n<mcp_tools>\n{} external MCP tools are connected (deferred to keep context lean). \
             Call `mcp_search_tools` to find relevant MCP tools and `mcp_call_tool` to invoke them.\n</mcp_tools>",
            ctx.mcp_tools.len()
        ));
    }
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
