use serde::{Deserialize, Serialize};

/// Canonical IDs (opaque UTF-8 UUID strings).
pub type ProjectId = String;
pub type ThreadId = String;
pub type RunId = String;
pub type MessageId = String;
pub type ProviderId = String;
pub type ApprovalId = String;
pub type SshHostId = String;

/// How Star Code talks to a provider / harness.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    /// Native Rust agent loop over any OpenAI-compatible Chat Completions endpoint
    /// (OpenAI, OpenRouter, Groq, DeepSeek, xAI, Ollama, LM Studio, vLLM, custom URL).
    OpenaiCompatible,
    /// Native Rust agent loop over Anthropic Messages API.
    Anthropic,
    /// Native Rust agent loop over Google Gemini API.
    Gemini,
    /// Wrapped Claude Code CLI (`claude -p --output-format stream-json`).
    ClaudeCli,
    /// Wrapped OpenAI Codex CLI (`codex exec --json`).
    CodexCli,
    /// Wrapped OpenCode CLI (`opencode run --format json`).
    OpencodeCli,
    /// Wrapped Google Antigravity CLI (`agy --output-format stream-json`).
    AntigravityCli,
    /// Generic Agent Client Protocol (ACP) stdio agent command.
    AcpStdio,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub streaming: bool,
    pub reasoning: bool,
    pub tools: bool,
    pub vision: bool,
    pub effort_levels: Vec<String>,
    pub supports_approval: bool,
    pub supports_interrupt: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDescriptor {
    pub id: String,
    pub label: String,
    pub context_window: Option<u64>,
    pub input_cost_per_m: Option<f64>,
    pub output_cost_per_m: Option<f64>,
    pub effort_levels: Vec<String>,
    pub default_effort: Option<String>,
}

/// Persisted provider configuration (custom API provider or CLI harness).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    pub id: ProviderId,
    pub name: String,
    pub kind: ProviderKind,
    pub enabled: bool,
    /// Base URL for HTTP providers (e.g. `https://openrouter.ai/api/v1`, `http://localhost:11434/v1`).
    pub base_url: Option<String>,
    /// API key (stored locally; redacted when sent to clients via `ProviderPublicView`).
    pub api_key: Option<String>,
    /// Optional CLI executable path / command override for CLI/ACP harnesses.
    pub command: Option<String>,
    /// Extra CLI args for CLI/ACP harnesses.
    #[serde(default)]
    pub args: Vec<String>,
    /// Custom HTTP headers or env vars.
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
    /// Configured models for this provider.
    #[serde(default)]
    pub models: Vec<ModelDescriptor>,
    #[serde(default)]
    pub capabilities: ProviderCapabilities,
}

/// Authentication status for account-backed providers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderAuthState {
    #[default]
    NotApplicable,
    SignedIn,
    SignedOut,
    Pending,
    Expired,
    Unknown,
}

/// Supported provider authentication mechanism kinds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AuthMethodKind {
    OauthPkce,
    DeviceCode,
    ManualCode,
    CliOauth,
    CliDeviceCode,
    CliManualCode,
    #[default]
    ApiKey,
    None,
}

/// Explicit billing source for a provider or connected account.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum BillingSource {
    Subscription,
    ApiKey,
    FreeOrIncluded,
    Local,
    #[default]
    Unknown,
}

/// Lifecycle stage of an interactive authentication session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AuthSessionStage {
    #[default]
    Starting,
    AwaitingBrowser,
    AwaitingCode,
    AwaitingDevice,
    Exchanging,
    Verifying,
    Completed,
    Expired,
    Denied,
    Cancelled,
    Error,
}

/// Declarative description of one authentication method supported by a provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethodDescriptor {
    pub id: String,
    pub kind: AuthMethodKind,
    pub label: String,
    pub description: String,
    pub billing_source: BillingSource,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default = "default_true_flag")]
    pub available: bool,
    #[serde(default)]
    pub unavailable_reason: Option<String>,
    #[serde(default)]
    pub requires_client_id: bool,
    /// Optional target provider id when subscription access is officially provided through
    /// a companion CLI provider (e.g. Gemini API -> Google Antigravity CLI).
    #[serde(default)]
    pub redirect_provider_id: Option<String>,
}

fn default_true_flag() -> bool {
    true
}

/// Safe client-facing representation of a connected provider account (secrets omitted).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountView {
    pub id: String,
    pub provider_id: ProviderId,
    pub method_id: String,
    pub auth_kind: AuthMethodKind,
    pub billing_source: BillingSource,
    pub active: bool,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// Verified plan/subscription label ONLY when officially exposed; never fabricated.
    #[serde(default)]
    pub plan_label: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub can_refresh: bool,
    #[serde(default)]
    pub status: ProviderAuthState,
    #[serde(default)]
    pub status_detail: Option<String>,
    /// Verified remaining quota/credit summary ONLY when officially exposed.
    #[serde(default)]
    pub quota_summary: Option<String>,
    #[serde(default)]
    pub quota_reset_at: Option<String>,
    #[serde(default)]
    pub verified_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Secret material for a connected provider account; persisted ONLY inside the OS credential vault.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountSecret {
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub id_token: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub token_endpoint: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
}

/// Client-facing view of an active or recently finished authentication flow session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthFlowSessionView {
    pub session_id: String,
    pub provider_id: ProviderId,
    pub method_id: String,
    pub kind: AuthMethodKind,
    pub stage: AuthSessionStage,
    pub title: String,
    pub instructions: String,
    #[serde(default)]
    pub auth_url: Option<String>,
    #[serde(default)]
    pub user_code: Option<String>,
    #[serde(default)]
    pub verification_uri: Option<String>,
    #[serde(default)]
    pub accepts_manual_code: bool,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub poll_interval_secs: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub recovery_hint: Option<String>,
    #[serde(default)]
    pub account: Option<ProviderAccountView>,
}

/// Request payload to start an authentication flow or connect credentials for a provider.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StartProviderAuthRequest {
    pub method_id: String,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
    #[serde(default)]
    pub switch_account: bool,
}

/// Request payload to finish a manual authorization code flow.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteProviderAuthRequest {
    pub session_id: String,
    pub code: String,
}

/// Request payload to cancel an active authentication flow.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CancelProviderAuthRequest {
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Response payload for provider account sign-in / sign-out / auth-check actions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthActionResult {
    pub ok: bool,
    pub state: ProviderAuthState,
    pub detail: String,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub auth_url: Option<String>,
}

/// Safe client-facing view of a provider (never leaks raw API keys or OAuth tokens).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub id: ProviderId,
    pub name: String,
    pub kind: ProviderKind,
    pub enabled: bool,
    pub available: bool,
    pub status_detail: Option<String>,
    pub has_api_key: bool,
    pub base_url: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub models: Vec<ModelDescriptor>,
    pub capabilities: ProviderCapabilities,
    /// Optional quota percentage (0..=100) for the top-right info card.
    pub quota_percent: Option<u8>,
    /// True when this provider supports interactive account sign-in (OAuth, Device Code, or CLI auth).
    #[serde(default)]
    pub auth_supported: bool,
    #[serde(default)]
    pub auth_state: ProviderAuthState,
    #[serde(default)]
    pub auth_account: Option<String>,
    #[serde(default)]
    pub auth_url: Option<String>,
    /// Declarative list of official auth methods supported by this provider.
    #[serde(default)]
    pub auth_methods: Vec<AuthMethodDescriptor>,
    /// Active billing source (`subscription`, `api-key`, `free-or-included`, `local`, `unknown`).
    #[serde(default)]
    pub billing_source: BillingSource,
    /// Saved connected accounts/profiles for this provider (secrets omitted).
    #[serde(default)]
    pub accounts: Vec<ProviderAccountView>,
    /// Currently active account id for this provider, if any.
    #[serde(default)]
    pub active_account_id: Option<String>,
    /// Transparent policy note if third-party subscription OAuth is restricted by the provider.
    #[serde(default)]
    pub auth_limitation: Option<String>,
    /// Live in-progress auth session (OAuth PKCE, device code, manual code, CLI sign-in), if any.
    #[serde(default)]
    pub active_auth_session: Option<AuthFlowSessionView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    #[default]
    Supervised,
    AutoAcceptEdits,
    FullAccess,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider_id: ProviderId,
    pub model_id: String,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectScript {
    pub id: String,
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub path: String,
    pub badge: String,
    /// Optional custom project icon (`"ti:<name>"`, `"ti:<name>|#hex"`, or `"/api/projects/icons/<file>"`).
    #[serde(default)]
    pub icon: Option<String>,
    pub scripts: Vec<ProjectScript>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThreadStatus {
    #[default]
    Idle,
    Running,
    WaitingApproval,
    Settled,
    Error,
}

/// Workspace mode of a thread: `"code"` (full coding agent with projects/tools)
/// or `"chat"` (pure conversational AI chat without coding tools/workspace context).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThreadKind {
    #[default]
    Code,
    Chat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub id: ThreadId,
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub kind: ThreadKind,
    pub title: String,
    pub branch: Option<String>,
    pub worktree_path: Option<String>,
    pub status: ThreadStatus,
    pub model_selection: ModelSelection,
    pub permission_mode: PermissionMode,
    pub pending_approvals: u32,
    pub updated_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ToolStepStatus {
    Running,
    Completed,
    Failed,
}

/// A single chronological entry inside a delegated subagent's own conversation.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubagentChatEntry {
    /// Entry type: `"prompt"` | `"thinking"` | `"tool"` | `"message"` | `"error"`.
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub input: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub timestamp: Option<String>,
}

/// Structured metadata attached to a `ToolStep` representing a delegated subagent.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubagentStepMeta {
    pub role: String,
    #[serde(default)]
    pub agent_type: String,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub model_label: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub prompt_preview: String,
    #[serde(default)]
    pub full_prompt: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub current_action: Option<String>,
    #[serde(default)]
    pub tool_count: u32,
    #[serde(default)]
    pub child_steps: Vec<String>,
    #[serde(default)]
    pub entries: Vec<SubagentChatEntry>,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStep {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub input: Option<String>,
    pub output: Option<String>,
    pub status: ToolStepStatus,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub subagent: Option<SubagentStepMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalState {
    Pending,
    Approved,
    Declined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: ApprovalId,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub title: String,
    pub command: String,
    pub detail: Option<String>,
    pub state: ApprovalState,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TurnMode {
    #[default]
    Normal,
    Plan,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MessageAttachment {
    #[serde(rename_all = "camelCase")]
    Image {
        mime_type: String,
        data_base64: String,
        #[serde(default)]
        name: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    FileRef {
        path: String,
        #[serde(default)]
        start_line: Option<u32>,
        #[serde(default)]
        end_line: Option<u32>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TodoStatus {
    #[default]
    Pending,
    InProgress,
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    #[serde(default)]
    pub status: TodoStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessageView {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub turn_mode: TurnMode,
    #[serde(default)]
    pub attachments_count: usize,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RewindMode {
    CodeOnly,
    ConversationOnly,
    #[default]
    Both,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindThreadRequest {
    pub checkpoint_id: String,
    #[serde(default)]
    pub mode: RewindMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkThreadRequest {
    pub message_id: MessageId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTrustStatus {
    pub path: String,
    pub trusted: bool,
    #[serde(default)]
    pub rule_files: Vec<String>,
    #[serde(default)]
    pub skill_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetWorkspaceTrustRequest {
    pub path: String,
    pub trusted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileEntry {
    pub path: String,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: MessageId,
    pub thread_id: ThreadId,
    pub run_id: Option<RunId>,
    pub role: MessageRole,
    pub text: String,
    pub reasoning: Option<String>,
    pub reasoning_ms: Option<u64>,
    #[serde(default)]
    pub tool_steps: Vec<ToolStep>,
    pub model_label: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub tokens_per_sec: Option<f64>,
    #[serde(default)]
    pub attachments: Vec<MessageAttachment>,
    #[serde(default)]
    pub parent_id: Option<MessageId>,
    #[serde(default)]
    pub turn_mode: TurnMode,
    #[serde(default)]
    pub is_compaction: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub id: String,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub label: String,
    pub git_ref: Option<String>,
    #[serde(default)]
    pub message_id: Option<MessageId>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionItem {
    pub question: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub is_multi_select: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionPrompt {
    pub id: String,
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub questions: Vec<QuestionItem>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionAnswerItem {
    pub question: String,
    #[serde(default)]
    pub selected: Vec<String>,
    #[serde(default)]
    pub custom_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerQuestionRequest {
    #[serde(default)]
    pub answers: Vec<QuestionAnswerItem>,
    #[serde(default)]
    pub dismissed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDetail {
    pub summary: ThreadSummary,
    pub messages: Vec<ChatMessage>,
    pub approvals: Vec<ApprovalRequest>,
    pub checkpoints: Vec<Checkpoint>,
    #[serde(default)]
    pub todos: Vec<TodoItem>,
    #[serde(default)]
    pub queued_messages: Vec<QueuedMessageView>,
    #[serde(default)]
    pub pending_questions: Vec<QuestionPrompt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostTelemetry {
    pub hostname: String,
    pub os: String,
    pub cpu_percent: f32,
    pub memory_used_gb: f64,
    pub memory_total_gb: f64,
    pub disk_used_gb: f64,
    pub disk_total_gb: f64,
    /// Friendly name of the detected OS file manager (e.g. `"File Pilot"`, `"File Explorer"`, `"Finder"`).
    #[serde(default)]
    pub file_manager: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffStat {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitWorkspaceDiff {
    pub branch: String,
    pub is_git_repo: bool,
    pub files: Vec<FileDiffStat>,
    pub unified_diff: String,
}

fn default_bg_preset() -> String {
    "none".into()
}
fn default_bg_placement() -> String {
    "sidebar-header".into()
}
fn default_bg_opacity() -> u8 {
    85
}
fn default_sidebar_nav_items() -> Vec<String> {
    vec![
        "prs".into(),
        "scheduled".into(),
        "ideas".into(),
        "skills".into(),
        "connectors".into(),
        "ssh".into(),
    ]
}
fn default_project_order() -> String {
    "recent".into()
}
fn default_chat_font_size() -> u8 {
    15
}
fn default_send_key() -> String {
    "enter".into()
}
fn default_terminal_font_size() -> u8 {
    13
}
fn default_terminal_cursor_style() -> String {
    "bar".into()
}
fn default_terminal_scrollback() -> u32 {
    5000
}
fn default_ssh_timeout_secs() -> u64 {
    60
}
fn default_update_channel() -> String {
    "stable".into()
}
fn default_locale() -> String {
    "en".into()
}

/// UI locales accepted by `AppSettings::locale` (`"auto"` = follow the OS / WebView2 language).
pub const SUPPORTED_LOCALES: &[&str] = &["auto", "en", "es", "de", "fr", "ja", "zh-CN", "ar"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub default_provider_id: ProviderId,
    pub default_model_id: String,
    pub default_effort: String,
    pub default_permission_mode: PermissionMode,
    pub reduced_motion: bool,
    pub show_host_telemetry: bool,
    /// Built-in background preset id ("none", "t3-nebula", ..., or "custom").
    #[serde(default = "default_bg_preset")]
    pub background_preset: String,
    /// Where the background renders: "sidebar-header" | "sidebar-full" | "workspace".
    #[serde(default = "default_bg_placement")]
    pub background_placement: String,
    /// Background intensity 15..=100.
    #[serde(default = "default_bg_opacity")]
    pub background_opacity: u8,
    /// Optional cache-buster version when a user-uploaded background image exists.
    #[serde(default)]
    pub custom_background_version: Option<u64>,

    // ── General: Notifications, Sidebar & Confirmations ──
    /// Show an in-app toast when another thread finishes, fails, or requests approval.
    #[serde(default = "default_true")]
    pub in_app_notifications: bool,
    /// Show OS desktop notifications when the window is unfocused.
    #[serde(default)]
    pub desktop_notifications: bool,
    /// Visible sidebar hub navigation entries (`prs`, `scheduled`, `ideas`, `skills`, `connectors`, `ssh`).
    #[serde(default = "default_sidebar_nav_items")]
    pub sidebar_nav_items: Vec<String>,
    /// Project ordering in sidebar & palette: `"recent"` | `"name"` | `"created"`.
    #[serde(default = "default_project_order")]
    pub project_order: String,
    /// Surface active / waiting-approval threads in a dedicated Working section at top of sidebar.
    #[serde(default = "default_true")]
    pub working_section: bool,
    /// Show the collapsible Settled threads section in the sidebar footer.
    #[serde(default = "default_true")]
    pub show_settled_section: bool,
    /// Ask for confirmation before deleting a thread.
    #[serde(default = "default_true")]
    pub confirm_delete_thread: bool,
    /// Require a second click on the inline settle icon before archiving a thread.
    #[serde(default)]
    pub confirm_settle_thread: bool,
    /// Require a second click before removing a project from the sidebar.
    #[serde(default = "default_true")]
    pub confirm_delete_project: bool,
    /// Ask before closing active terminal tabs with running shells.
    #[serde(default)]
    pub confirm_close_terminal: bool,

    // ── Appearance & Privacy ──
    /// Chat prose font size in px (`13..=18`).
    #[serde(default = "default_chat_font_size")]
    pub chat_font_size: u8,
    /// Tighter sidebar rows and message spacing for higher information density.
    #[serde(default)]
    pub compact_density: bool,
    /// Blur email addresses across Providers, Accounts, and Usage until clicked.
    #[serde(default = "default_true")]
    pub blur_emails: bool,
    /// UI language: `"auto"` (follow the OS / WebView2 language) or one of
    /// `"en" | "es" | "de" | "fr" | "ja" | "zh-CN" | "ar"` (see `SUPPORTED_LOCALES`).
    #[serde(default = "default_locale")]
    pub locale: String,

    // ── Chat & Composer ──
    /// Submit shortcut: `"enter"` (Enter sends, Shift+Enter newline) or `"mod-enter"` (Ctrl+Enter sends).
    #[serde(default = "default_send_key")]
    pub send_key: String,
    /// Show the live context window meter ring inside the composer capsule.
    #[serde(default = "default_true")]
    pub show_context_ring: bool,
    /// Keep completed `Worked for …` activity timelines expanded by default.
    #[serde(default)]
    pub expand_work_by_default: bool,
    /// Show model, token usage, speed, and cost metadata below assistant responses.
    #[serde(default = "default_true")]
    pub show_message_meta: bool,
    /// Show relative timestamps on sidebar thread rows and messages.
    #[serde(default = "default_true")]
    pub show_timestamps: bool,

    // ── Diffs & Git ──
    /// Automatically capture a hidden Git checkpoint after each completed agent turn.
    #[serde(default = "default_true")]
    pub auto_checkpoints: bool,
    /// Enable isolated Git worktree creation by default for new threads.
    #[serde(default)]
    pub default_worktree: bool,
    /// Automatically open the Changes drawer when an agent run finishes in a Git repo.
    #[serde(default)]
    pub auto_open_diff_on_finish: bool,
    /// Soft-wrap long lines inside the unified diff viewer.
    #[serde(default)]
    pub diff_wrap_lines: bool,

    // ── Terminal ──
    /// Preferred local shell id (`""` = auto-detect default, or `"powershell"`, `"pwsh"`, `"cmd"`, etc.).
    #[serde(default)]
    pub terminal_default_shell: String,
    /// Terminal font size in px (`11..=18`).
    #[serde(default = "default_terminal_font_size")]
    pub terminal_font_size: u8,
    /// Terminal cursor shape: `"bar"` | `"block"` | `"underline"`.
    #[serde(default = "default_terminal_cursor_style")]
    pub terminal_cursor_style: String,
    /// Blink the terminal cursor.
    #[serde(default = "default_true")]
    pub terminal_cursor_blink: bool,
    /// Terminal scrollback buffer size (`1000..=25000`).
    #[serde(default = "default_terminal_scrollback")]
    pub terminal_scrollback: u32,

    // ── Agents & Connections ──
    /// Optional global instructions appended to every agent turn across all providers.
    #[serde(default)]
    pub custom_instructions: String,
    /// Expose saved SSH hosts & built-in SSH MCP tools to AI agents.
    #[serde(default = "default_true")]
    pub enable_ssh_tools: bool,
    /// Default SSH command execution timeout in seconds (`5..=900`).
    #[serde(default = "default_ssh_timeout_secs")]
    pub ssh_default_timeout_secs: u64,

    // ── Updates & Minimal Privacy Telemetry ──
    /// Update channel: `"stable"` (GitHub version tags) or `"nightly"` (latest push to `main`).
    #[serde(default = "default_update_channel")]
    pub update_channel: String,
    /// Automatically check GitHub Releases for newer Star Code updates on launch.
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// Send a minimal anonymous install heartbeat (UUID, app version, OS, arch, channel — zero PII).
    #[serde(default = "default_true")]
    pub telemetry_enabled: bool,
    /// Optional custom telemetry collector URL override (defaults to release build endpoint if set).
    #[serde(default)]
    pub telemetry_endpoint: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_provider_id: String::new(),
            default_model_id: String::new(),
            default_effort: "High".into(),
            default_permission_mode: PermissionMode::Supervised,
            reduced_motion: false,
            show_host_telemetry: true,
            background_preset: default_bg_preset(),
            background_placement: default_bg_placement(),
            background_opacity: default_bg_opacity(),
            custom_background_version: None,
            in_app_notifications: true,
            desktop_notifications: false,
            sidebar_nav_items: default_sidebar_nav_items(),
            project_order: default_project_order(),
            working_section: true,
            show_settled_section: true,
            confirm_delete_thread: true,
            confirm_settle_thread: false,
            confirm_delete_project: true,
            confirm_close_terminal: false,
            chat_font_size: default_chat_font_size(),
            compact_density: false,
            blur_emails: true,
            locale: default_locale(),
            send_key: default_send_key(),
            show_context_ring: true,
            expand_work_by_default: false,
            show_message_meta: true,
            show_timestamps: true,
            auto_checkpoints: true,
            default_worktree: false,
            auto_open_diff_on_finish: false,
            diff_wrap_lines: false,
            terminal_default_shell: String::new(),
            terminal_font_size: default_terminal_font_size(),
            terminal_cursor_style: default_terminal_cursor_style(),
            terminal_cursor_blink: true,
            terminal_scrollback: default_terminal_scrollback(),
            custom_instructions: String::new(),
            enable_ssh_tools: true,
            ssh_default_timeout_secs: default_ssh_timeout_secs(),
            update_channel: default_update_channel(),
            auto_check_updates: true,
            telemetry_enabled: true,
            telemetry_endpoint: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    #[serde(default)]
    pub current_commit: Option<String>,
    pub channel: String,
    pub update_available: bool,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub latest_tag: Option<String>,
    #[serde(default)]
    pub latest_commit: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub release_url: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub checksum_url: Option<String>,
    #[serde(default)]
    pub asset_name: Option<String>,
    #[serde(default)]
    pub asset_size_bytes: Option<u64>,
    #[serde(default)]
    pub release_notes: Option<String>,
    #[serde(default)]
    pub can_self_update: bool,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InstallUpdateRequest {
    #[serde(default)]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallUpdateResult {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub restarted: bool,
    #[serde(default)]
    pub installed_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryPreview {
    pub enabled: bool,
    pub do_not_track: bool,
    pub endpoint_configured: bool,
    pub install_id: String,
    pub payload: serde_json::Value,
    pub fields_explanation: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerConfigView {
    pub unlocked: bool,
    #[serde(default)]
    pub server_url: Option<String>,
    pub has_admin_key: bool,
    pub repo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveOwnerConfigRequest {
    pub server_url: String,
    #[serde(default)]
    pub admin_key: Option<String>,
}

/// Snapshot sent immediately on initial HTTP bootstrap or WebSocket connect.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapSnapshot {
    pub host: HostTelemetry,
    pub projects: Vec<Project>,
    pub threads: Vec<ThreadSummary>,
    pub providers: Vec<ProviderView>,
    pub settings: AppSettings,
    #[serde(default)]
    pub ssh_hosts: Vec<SshHostView>,
    #[serde(default)]
    pub trusted_workspaces: Vec<String>,
    #[serde(default)]
    pub available_update: Option<UpdateCheckResult>,
    #[serde(default)]
    pub quotas: Vec<ProviderQuotaSnapshot>,
    #[serde(default)]
    pub app_version: Option<String>,
}

/// Real-time events streamed from the Rust daemon to connected clients over `/ws`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    Hello {
        snapshot: BootstrapSnapshot,
    },
    HostTelemetry {
        host: HostTelemetry,
    },
    ProjectsUpdated {
        projects: Vec<Project>,
    },
    ProvidersUpdated {
        providers: Vec<ProviderView>,
    },
    QuotasUpdated {
        quotas: Vec<ProviderQuotaSnapshot>,
    },
    AuthFlowUpdated {
        session: AuthFlowSessionView,
    },
    SettingsUpdated {
        settings: AppSettings,
    },
    SshHostsUpdated {
        hosts: Vec<SshHostView>,
    },
    ThreadUpdated {
        thread: ThreadSummary,
    },
    ThreadDeleted {
        thread_id: ThreadId,
    },
    MessageAdded {
        thread_id: ThreadId,
        message: ChatMessage,
    },
    TextDelta {
        thread_id: ThreadId,
        message_id: MessageId,
        delta: String,
    },
    TextReplaced {
        thread_id: ThreadId,
        message_id: MessageId,
        text: String,
    },
    ReasoningDelta {
        thread_id: ThreadId,
        message_id: MessageId,
        delta: String,
    },
    ToolStepUpdated {
        thread_id: ThreadId,
        message_id: MessageId,
        step: ToolStep,
    },
    ApprovalUpdated {
        approval: ApprovalRequest,
    },
    QuestionPrompt {
        prompt: QuestionPrompt,
    },
    QuestionResolved {
        thread_id: ThreadId,
        question_id: String,
    },
    CheckpointAdded {
        checkpoint: Checkpoint,
    },
    TodosUpdated {
        thread_id: ThreadId,
        todos: Vec<TodoItem>,
    },
    QueueUpdated {
        thread_id: ThreadId,
        queued: Vec<QueuedMessageView>,
    },
    TrustedWorkspacesUpdated {
        paths: Vec<String>,
    },
    ThreadRewound {
        thread_id: ThreadId,
    },
    RunFinished {
        thread_id: ThreadId,
        run_id: RunId,
        message: ChatMessage,
    },
    RunError {
        thread_id: ThreadId,
        run_id: RunId,
        error: String,
    },
    TerminalOutput {
        session_id: String,
        chunk: String,
        exited: Option<i32>,
    },
    /// Sent when a newer Star Code GitHub release is detected.
    UpdateAvailable {
        update: UpdateCheckResult,
    },
    /// Sent when local `web/` files change so desktop/web clients hot-reload automatically.
    ReloadUi {
        css_only: bool,
    },
}

/// Commands clients can send over `/ws` (or matching HTTP endpoints).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientCommand {
    Ping,
    SubscribeThread { thread_id: ThreadId },
    RunTerminalCommand { session_id: String, cwd: Option<String>, command: String },
}

/// Request payloads for HTTP API endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectRequest {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// `Some("")` clears the custom icon back to initials; `None` leaves unchanged.
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PickFolderRequest {
    #[serde(default)]
    pub initial_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddProjectScriptRequest {
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateThreadRequest {
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub kind: ThreadKind,
    pub title: Option<String>,
    pub model_selection: Option<ModelSelection>,
    pub permission_mode: Option<PermissionMode>,
    pub create_worktree: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageRequest {
    pub text: String,
    pub model_selection: Option<ModelSelection>,
    pub permission_mode: Option<PermissionMode>,
    #[serde(default)]
    pub attachments: Vec<MessageAttachment>,
    #[serde(default)]
    pub turn_mode: TurnMode,
    #[serde(default)]
    pub queue_if_running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecisionRequest {
    pub approved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertProviderRequest {
    pub id: Option<ProviderId>,
    pub name: String,
    pub kind: ProviderKind,
    pub enabled: bool,
    pub base_url: Option<String>,
    /// Omit or pass `None` to preserve existing stored key when updating.
    pub api_key: Option<String>,
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    /// Omit or pass `None` to preserve existing stored headers when updating.
    #[serde(default)]
    pub headers: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub models: Vec<ModelDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenExplorerRequest {
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunTerminalRequest {
    pub session_id: String,
    pub cwd: Option<String>,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderQuotaItem {
    pub group: String,
    pub window: String,
    pub remaining_percent: u8,
    #[serde(default)]
    pub reset_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderQuotaSnapshot {
    pub provider_id: ProviderId,
    pub provider_name: String,
    pub kind: ProviderKind,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub items: Vec<ProviderQuotaItem>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageStat {
    pub model_label: String,
    pub turns: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    #[serde(default)]
    pub avg_tokens_per_sec: Option<f64>,
    pub total_duration_ms: u64,
    #[serde(default)]
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub range: String,
    pub total_turns: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cost_usd: f64,
    #[serde(default)]
    pub avg_tokens_per_sec: Option<f64>,
    #[serde(default)]
    pub models: Vec<ModelUsageStat>,
    #[serde(default)]
    pub quotas: Vec<ProviderQuotaSnapshot>,
}

// ───────────────────── Workspace Hub (PRs, Scheduled, Ideas, Skills, Connectors) ─────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestItem {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub url: String,
    pub branch: String,
    pub author: Option<String>,
    pub is_draft: bool,
    pub review_decision: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPullRequests {
    pub project_id: ProjectId,
    pub project_name: String,
    pub project_path: String,
    pub branch: String,
    pub is_git_repo: bool,
    pub remote_url: Option<String>,
    pub gh_available: bool,
    pub changed_files: u32,
    pub pull_requests: Vec<PullRequestItem>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTask {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub project_id: Option<ProjectId>,
    /// Interval in minutes (e.g. 60 = hourly, 1440 = daily, 10080 = weekly).
    pub interval_minutes: u64,
    pub schedule_label: String,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub last_thread_id: Option<ThreadId>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateScheduledTaskRequest {
    pub name: String,
    pub prompt: String,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub interval_minutes: u64,
    #[serde(default)]
    pub schedule_label: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateScheduledTaskRequest {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub project_id: Option<Option<ProjectId>>,
    pub interval_minutes: Option<u64>,
    pub schedule_label: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaItem {
    pub id: String,
    pub title: String,
    pub notes: String,
    pub tag: String,
    /// `"open"` | `"in-progress"` | `"done"`
    pub status: String,
    pub project_id: Option<ProjectId>,
    pub thread_id: Option<ThreadId>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateIdeaRequest {
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateIdeaRequest {
    pub title: Option<String>,
    pub notes: Option<String>,
    pub tag: Option<String>,
    pub status: Option<String>,
    pub project_id: Option<Option<ProjectId>>,
    pub thread_id: Option<ThreadId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub scope: String, // "project" | "global" | "custom"
    pub source: String,
    pub path: String,
    pub content: String,
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSkillRequest {
    pub name: String,
    pub description: String,
    pub content: String,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorItem {
    pub id: String,
    pub name: String,
    /// `"stdio"` | `"http"`
    pub transport: String,
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub url: Option<String>,
    pub description: String,
    pub enabled: bool,
    /// `"star-code"` | `"claude"` | `"antigravity"`
    pub source: String,
    pub editable: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub tool_count: u32,
    #[serde(default)]
    pub tool_names: Vec<String>,
    #[serde(default)]
    pub status_detail: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertConnectorRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub transport: String,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

fn default_ssh_port() -> u16 {
    22
}

// ====================================================================== SSH Hosts

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SshAuthKind {
    #[default]
    Key,
    Password,
}

/// Full persisted SSH host record (contains optional secrets; never sent raw to clients).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHostConfig {
    pub id: SshHostId,
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub auth_kind: SshAuthKind,
    #[serde(default)]
    pub private_key_path: Option<String>,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub default_path: Option<String>,
    /// Verified TOFU SHA-256 host key fingerprint (`SHA256:...`).
    #[serde(default)]
    pub host_fingerprint: Option<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub last_connected_at: Option<String>,
    #[serde(default)]
    pub last_os: Option<String>,
    #[serde(default)]
    pub last_pkg_manager: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl SshHostConfig {
    /// Produce a client-safe view with password & key passphrase redacted.
    pub fn to_view(&self) -> SshHostView {
        SshHostView {
            id: self.id.clone(),
            name: self.name.clone(),
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            auth_kind: self.auth_kind.clone(),
            private_key_path: self.private_key_path.clone(),
            has_passphrase: self
                .passphrase
                .as_deref()
                .is_some_and(|s| !s.is_empty()),
            has_password: self.password.as_deref().is_some_and(|s| !s.is_empty()),
            default_path: self.default_path.clone(),
            host_fingerprint: self.host_fingerprint.clone(),
            notes: self.notes.clone(),
            last_connected_at: self.last_connected_at.clone(),
            last_os: self.last_os.clone(),
            last_pkg_manager: self.last_pkg_manager.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
        }
    }
}

/// Client-safe SSH host view (secrets omitted).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHostView {
    pub id: SshHostId,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: SshAuthKind,
    pub private_key_path: Option<String>,
    pub has_passphrase: bool,
    pub has_password: bool,
    pub default_path: Option<String>,
    pub host_fingerprint: Option<String>,
    pub notes: String,
    pub last_connected_at: Option<String>,
    pub last_os: Option<String>,
    pub last_pkg_manager: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSshHostRequest {
    #[serde(default)]
    pub id: Option<SshHostId>,
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub auth_kind: SshAuthKind,
    #[serde(default)]
    pub private_key_path: Option<String>,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub default_path: Option<String>,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTestResult {
    pub ok: bool,
    pub detail: String,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub pkg_manager: Option<String>,
    #[serde(default)]
    pub uptime: Option<String>,
    #[serde(default)]
    pub disk: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshExecRequest {
    pub command: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub use_sudo: bool,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshExecResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshInstallRequest {
    pub packages: Vec<String>,
    #[serde(default = "default_true")]
    pub update_index: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigCandidate {
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub private_key_path: Option<String>,
}
