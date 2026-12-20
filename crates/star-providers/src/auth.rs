//! Modular provider authentication engine:
//! * `pkce` — RFC 7636 PKCE (`S256`) + CSRF state + OS browser launcher.
//! * `registry` — Declarative per-provider auth methods, billing sources & policy notes.
//! * `oauth` — Official OAuth 2.0 PKCE (OpenRouter), RFC 8628 Device Flow (GitHub),
//!   automatic OAuth 2.0 token refresh, and live credential/account/model verification.
//! * CLI adapters (below) — Official CLI auth flows (`agy` browser & `--no-browser` manual
//!   code, `claude` `--claudeai` & `--console`, `codex` browser & `--device-auth`, `opencode`).

pub mod oauth;
pub mod pkce;
pub mod registry;

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use star_protocol::{
    AuthMethodKind, BillingSource, ProviderAccountView, ProviderAuthActionResult,
    ProviderAuthState, ProviderConfig, ProviderKind, ProviderQuotaItem, ProviderQuotaSnapshot,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin};
use tokio::sync::watch;

use crate::discovery::{default_command, resolve_command};
use crate::truncate;

const STATUS_TIMEOUT: Duration = Duration::from_secs(6);
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(10);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

/// Mode used when spawning an official CLI authentication flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliLoginMode {
    /// Default browser OAuth flow with automatic local callback (`agy login`, `claude auth login --claudeai`, `codex login`).
    Browser,
    /// Anthropic Console developer billing login (`claude auth login --console`).
    Console,
    /// Manual copy-link / paste-code flow (`agy login --no-browser`).
    ManualCode,
    /// Official device authorization code flow (`codex login --device-auth`).
    DeviceCode,
}

/// Snapshot of a provider's live authentication status and verified account identity.
#[derive(Debug, Clone, Default)]
pub struct ProviderAuthInfo {
    pub state: ProviderAuthState,
    pub account: Option<String>,
    pub detail: Option<String>,
    pub auth_url: Option<String>,
    pub email: Option<String>,
    pub username: Option<String>,
    pub plan_label: Option<String>,
    pub billing_source: BillingSource,
    pub method_id: Option<String>,
    pub expires_at: Option<String>,
    pub quota_summary: Option<String>,
    pub quota_reset_at: Option<String>,
    pub user_code: Option<String>,
    pub verification_uri: Option<String>,
}

impl ProviderAuthInfo {
    /// Convert a live CLI auth snapshot into a synthetic `ProviderAccountView` for the UI
    /// account management card (no secrets are ever included).
    pub fn to_cli_account_view(&self, cfg: &ProviderConfig) -> Option<ProviderAccountView> {
        if self.state != ProviderAuthState::SignedIn && self.state != ProviderAuthState::Expired {
            return None;
        }
        let method_id = self
            .method_id
            .clone()
            .unwrap_or_else(|| "cli-oauth".to_string());
        let auth_kind = match method_id.as_str() {
            "cli-device-code" => AuthMethodKind::CliDeviceCode,
            "cli-manual-code" => AuthMethodKind::CliManualCode,
            _ => AuthMethodKind::CliOauth,
        };
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        Some(ProviderAccountView {
            id: format!("cli-{}", cfg.id),
            provider_id: cfg.id.clone(),
            method_id,
            auth_kind,
            billing_source: if self.billing_source == BillingSource::Unknown {
                BillingSource::Subscription
            } else {
                self.billing_source.clone()
            },
            active: true,
            display_name: self.account.clone().or_else(|| Some(cfg.name.clone())),
            email: self.email.clone(),
            username: self.username.clone(),
            avatar_url: None,
            plan_label: self.plan_label.clone(),
            scopes: vec![],
            expires_at: self.expires_at.clone(),
            can_refresh: true,
            status: self.state.clone(),
            status_detail: self.detail.clone(),
            quota_summary: self.quota_summary.clone(),
            quota_reset_at: self.quota_reset_at.clone(),
            verified_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now,
        })
    }
}

/// Completion outcome of a background CLI OAuth login process.
#[derive(Debug, Clone)]
pub struct LoginCompletion {
    pub success: bool,
    pub cancelled: bool,
    pub timed_out: bool,
    pub output: String,
}

/// Handle to submit an authorization code into a running manual-code CLI login process.
#[derive(Clone)]
pub struct LoginCodeSubmitter {
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
}

impl LoginCodeSubmitter {
    pub async fn submit(&self, code: &str) -> Result<()> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Authorization code cannot be empty.");
        }
        let mut guard = self.stdin.lock().await;
        let stdin = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Sign-in session is no longer accepting an authorization code."))?;
        stdin
            .write_all(format!("{trimmed}\n").as_bytes())
            .await
            .context("Failed to deliver authorization code to CLI login process")?;
        stdin.flush().await.ok();
        Ok(())
    }
}

/// Active CLI login child process (`agy login`, `claude auth login`, `codex login`).
pub struct SpawnedLogin {
    child: Child,
    /// Shared stdin handle so manual-code flows (`agy login --no-browser`) can accept pasted codes
    /// while keeping stdin open for browser flows.
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
    output: Arc<Mutex<String>>,
    pub url_rx: watch::Receiver<Option<String>>,
    pub code_rx: watch::Receiver<Option<String>>,
}

impl SpawnedLogin {
    /// Returns any `https://...` sign-in URL printed by the CLI so far.
    pub fn current_url(&self) -> Option<String> {
        self.url_rx.borrow().clone()
    }

    /// Returns any device authorization user code (e.g. `ABCD-12345`) printed so far.
    pub fn current_device_code(&self) -> Option<String> {
        self.code_rx.borrow().clone()
    }

    /// Clone a thread-safe handle to submit a pasted manual authorization code to stdin.
    pub fn code_submitter(&self) -> LoginCodeSubmitter {
        LoginCodeSubmitter {
            stdin: self.stdin.clone(),
        }
    }

    /// Try checking if the process has already exited without blocking.
    pub fn try_finished(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.success()),
            _ => None,
        }
    }

    pub fn collected_output(&self) -> String {
        self.output.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Wait for the CLI sign-in flow to finish, time out, or be cancelled.
    pub async fn wait_with_cancel(mut self, cancel: watch::Receiver<bool>) -> LoginCompletion {
        let res = tokio::select! {
            biased;
            _ = crate::cancelled(cancel) => {
                let _ = self.child.kill().await;
                LoginCompletion {
                    success: false,
                    cancelled: true,
                    timed_out: false,
                    output: self.collected_output(),
                }
            }
            _ = tokio::time::sleep(LOGIN_TIMEOUT) => {
                let _ = self.child.kill().await;
                LoginCompletion {
                    success: false,
                    cancelled: false,
                    timed_out: true,
                    output: self.collected_output(),
                }
            }
            status = self.child.wait() => {
                tokio::time::sleep(Duration::from_millis(80)).await;
                let success = status.map(|s| s.success()).unwrap_or(false);
                LoginCompletion {
                    success,
                    cancelled: false,
                    timed_out: false,
                    output: self.collected_output(),
                }
            }
        };
        // Release stdin after process finishes.
        let mut guard = self.stdin.lock().await;
        *guard = None;
        res
    }
}

/// Built-in default provider IDs keep using the user's global OS CLI login directory so
/// existing accounts are preserved untouched. Any additional CLI provider instance (e.g. a
/// second Antigravity, Claude Code, Codex, or OpenCode account) receives its own isolated
/// profile directory under `<HOME>/.star-code/cli-profiles/<id>`.
pub fn is_primary_cli_provider_id(id: &str) -> bool {
    matches!(
        id,
        "antigravity-cli" | "claude-cli" | "codex-cli" | "opencode-cli"
    )
}

fn safe_profile_slug(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect()
}

pub fn cli_profiles_root() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| PathBuf::from(h).join(".star-code").join("cli-profiles"))
}

pub fn cli_profile_dir(cfg: &ProviderConfig) -> Option<PathBuf> {
    if !supports_cli_auth(&cfg.kind) || is_primary_cli_provider_id(&cfg.id) {
        return None;
    }
    let slug = safe_profile_slug(&cfg.id);
    if slug.is_empty() {
        return None;
    }
    Some(cli_profiles_root()?.join(slug))
}

/// Remove an isolated CLI profile directory when a secondary provider instance is deleted.
pub fn cleanup_cli_profile(provider_id: &str) {
    if is_primary_cli_provider_id(provider_id) {
        return;
    }
    let slug = safe_profile_slug(provider_id);
    if slug.is_empty() {
        return;
    }
    if let Some(root) = cli_profiles_root() {
        let dir = root.join(slug);
        if dir.is_dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Return `(env_set, env_remove)` to isolate authentication, token storage, and config for
/// secondary CLI provider instances (supports multiple Antigravity, Claude, Codex, and OpenCode accounts).
pub fn cli_profile_env(cfg: &ProviderConfig) -> (Vec<(String, String)>, Vec<&'static str>) {
    let Some(dir) = cli_profile_dir(cfg) else {
        return (Vec::new(), Vec::new());
    };
    let _ = std::fs::create_dir_all(&dir);
    match cfg.kind {
        ProviderKind::AntigravityCli => {
            let app_data = dir.join("antigravity-cli");
            let _ = std::fs::create_dir_all(&app_data);
            (
                vec![
                    ("GEMINI_HOME".into(), dir.to_string_lossy().to_string()),
                    (
                        "ANTIGRAVITY_APP_DATA_DIR".into(),
                        app_data.to_string_lossy().to_string(),
                    ),
                    ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into()),
                    ("AGY_ACP_FORCE_FILE_STORAGE".into(), "1".into()),
                ],
                vec![
                    "ANTIGRAVITY_LS_ADDRESS",
                    "ANTIGRAVITY_CSRF_TOKEN",
                    "ANTIGRAVITY_CONVERSATION_ID",
                    "ANTIGRAVITY_ROOT_CONVERSATION_ID",
                    "ANTIGRAVITY_TRAJECTORY_ID",
                    "ANTIGRAVITY_AGENT",
                    "ANTIGRAVITY_SOURCE_METADATA",
                ],
            )
        }
        ProviderKind::ClaudeCli => {
            let claude_dir = dir.join("claude");
            let _ = std::fs::create_dir_all(&claude_dir);
            (
                vec![(
                    "CLAUDE_CONFIG_DIR".into(),
                    claude_dir.to_string_lossy().to_string(),
                )],
                vec![],
            )
        }
        ProviderKind::CodexCli => {
            let codex_dir = dir.join("codex");
            let _ = std::fs::create_dir_all(&codex_dir);
            (
                vec![(
                    "CODEX_HOME".into(),
                    codex_dir.to_string_lossy().to_string(),
                )],
                vec![],
            )
        }
        ProviderKind::OpencodeCli => {
            let cfg_dir = dir.join("config");
            let data_dir = dir.join("data");
            let state_dir = dir.join("state");
            let _ = std::fs::create_dir_all(&cfg_dir);
            let _ = std::fs::create_dir_all(&data_dir);
            let _ = std::fs::create_dir_all(&state_dir);
            (
                vec![
                    (
                        "XDG_CONFIG_HOME".into(),
                        cfg_dir.to_string_lossy().to_string(),
                    ),
                    (
                        "XDG_DATA_HOME".into(),
                        data_dir.to_string_lossy().to_string(),
                    ),
                    (
                        "XDG_STATE_HOME".into(),
                        state_dir.to_string_lossy().to_string(),
                    ),
                ],
                vec![],
            )
        }
        _ => (Vec::new(), Vec::new()),
    }
}

pub(crate) fn apply_cli_profile_env(cmd: &mut tokio::process::Command, cfg: &ProviderConfig) {
    let (sets, removes) = cli_profile_env(cfg);
    for k in removes {
        cmd.env_remove(k);
    }
    for (k, v) in sets {
        cmd.env(k, v);
    }
}

/// Whether this provider kind supports Star Code's built-in CLI account login/logout controls.
pub fn supports_cli_auth(kind: &ProviderKind) -> bool {
    matches!(
        kind,
        ProviderKind::AntigravityCli
            | ProviderKind::ClaudeCli
            | ProviderKind::CodexCli
            | ProviderKind::OpencodeCli
    )
}

pub fn auth_status_args(kind: &ProviderKind) -> Option<&'static [&'static str]> {
    match kind {
        ProviderKind::AntigravityCli => Some(&["login", "--status"]),
        ProviderKind::ClaudeCli => Some(&["auth", "status"]),
        ProviderKind::CodexCli => Some(&["login", "status"]),
        ProviderKind::OpencodeCli => Some(&["auth", "list"]),
        _ => None,
    }
}

pub fn auth_login_args_for_mode(
    kind: &ProviderKind,
    mode: CliLoginMode,
) -> Option<&'static [&'static str]> {
    match (kind, mode) {
        (ProviderKind::AntigravityCli, CliLoginMode::Browser) => Some(&["login"]),
        (ProviderKind::AntigravityCli, CliLoginMode::ManualCode) => Some(&["login", "--no-browser"]),
        (ProviderKind::ClaudeCli, CliLoginMode::Browser) => Some(&["auth", "login", "--claudeai"]),
        (ProviderKind::ClaudeCli, CliLoginMode::Console) => Some(&["auth", "login", "--console"]),
        (ProviderKind::CodexCli, CliLoginMode::Browser) => Some(&["login"]),
        (ProviderKind::CodexCli, CliLoginMode::DeviceCode) => Some(&["login", "--device-auth"]),
        _ => None,
    }
}

pub fn auth_login_args(kind: &ProviderKind) -> Option<&'static [&'static str]> {
    auth_login_args_for_mode(kind, CliLoginMode::Browser)
}

pub fn auth_logout_args(kind: &ProviderKind) -> Option<&'static [&'static str]> {
    match kind {
        ProviderKind::AntigravityCli => Some(&["logout"]),
        ProviderKind::ClaudeCli => Some(&["auth", "logout"]),
        ProviderKind::CodexCli => Some(&["logout"]),
        _ => None,
    }
}

pub fn signed_out_hint(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::AntigravityCli => {
            "Not signed in — sign in with Google to use your Google AI Pro, Ultra, or Workspace plan"
        }
        ProviderKind::ClaudeCli => {
            "Not signed in — sign in with Claude to use your Pro or Max subscription"
        }
        ProviderKind::CodexCli => {
            "Not signed in — sign in with ChatGPT to use your Plus, Pro, or Team subscription"
        }
        ProviderKind::OpencodeCli => {
            "No OpenCode integrations signed in yet — run `opencode auth login` to connect"
        }
        _ => "Sign in required",
    }
}

/// Strip ANSI SGR/CSI escape sequences from CLI output.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Extract the first public OAuth sign-in URL (`https://...`) from CLI output.
pub fn extract_auth_url(text: &str) -> Option<String> {
    let clean = strip_ansi(text);
    for token in clean.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | '.' | ';')
        });
        if trimmed.starts_with("https://") && trimmed.len() > 12 {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Extract an RFC 8628 / Codex CLI device authorization code (e.g. `ABCD-12345` or `WXYZ-1234`).
pub fn extract_device_code(text: &str) -> Option<String> {
    let clean = strip_ansi(text);
    for line in clean.lines() {
        let lower = line.to_ascii_lowercase();
        let line_hint = lower.contains("code") || lower.contains("enter") || line.trim().len() <= 20;
        for raw_tok in line.split_whitespace() {
            let tok = raw_tok.trim_matches(|c: char| {
                matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | '.' | ';' | ':' | '`')
            });
            if let Some((a, b)) = tok.split_once('-') {
                let valid_part = |p: &str| {
                    (3..=6).contains(&p.len())
                        && p.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                };
                if valid_part(a) && valid_part(b) && (line_hint || tok.chars().any(|c| c.is_ascii_digit())) {
                    return Some(tok.to_string());
                }
            }
        }
    }
    None
}

fn title_case_word(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn format_claude_plan(sub: Option<&str>, tier: Option<&str>) -> Option<String> {
    if let Some(t) = tier.map(str::trim).filter(|s| !s.is_empty()) {
        let low = t.to_ascii_lowercase();
        if low == "max_5x" {
            return Some("Claude Max (5x)".into());
        }
        if low == "max_20x" {
            return Some("Claude Max (20x)".into());
        }
        if low.starts_with("max") {
            return Some("Claude Max".into());
        }
        if low.starts_with("pro") {
            return Some("Claude Pro".into());
        }
        if low.starts_with("team") {
            return Some("Claude Team".into());
        }
        if low.starts_with("enterprise") {
            return Some("Claude Enterprise".into());
        }
    }
    sub.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("Claude {}", title_case_word(s)))
}

fn extract_email_from_text(s: &str) -> Option<String> {
    for tok in s.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | ',' | ';' | '"' | '\'')) {
        if tok.contains('@') && tok.contains('.') && !tok.starts_with('@') && !tok.ends_with('@') {
            return Some(tok.to_string());
        }
    }
    None
}

/// Safely inspect non-secret display claims (`email`, `chatgpt_plan_type`, `exp`) from Codex's
/// local OIDC `id_token` metadata if present. Never exposes or logs raw tokens.
fn read_codex_nonsecret_claims(codex_home_override: Option<&std::path::Path>) -> (Option<String>, Option<String>, Option<String>) {
    let path = if let Some(dir) = codex_home_override {
        Some(dir.join("auth.json"))
    } else {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(|h| PathBuf::from(h).join(".codex").join("auth.json"))
    };
    let Some(path) = path else {
        return (None, None, None);
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return (None, None, None);
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (None, None, None);
    };
    let id_token = v
        .get("tokens")
        .and_then(|t| t.get("id_token"))
        .and_then(|x| x.as_str());
    let Some(jwt) = id_token else {
        return (None, None, None);
    };
    let Some(payload_b64) = jwt.split('.').nth(1) else {
        return (None, None, None);
    };
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload_b64)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload_b64))
        .ok();
    let Some(bytes) = decoded else {
        return (None, None, None);
    };
    let Ok(claims) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return (None, None, None);
    };
    let email = claims
        .get("email")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let plan = claims
        .get("https://api.openai.com/auth")
        .and_then(|a| a.get("chatgpt_plan_type"))
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|p| format!("ChatGPT {}", title_case_word(p)));
    let exp = claims
        .get("exp")
        .and_then(|x| x.as_i64())
        .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    (email, plan, exp)
}

/// Parse stdout/stderr + exit status from a CLI auth-status command into a normalized view.
pub fn parse_auth_status(
    kind: &ProviderKind,
    success: bool,
    stdout: &str,
    stderr: &str,
) -> ProviderAuthInfo {
    parse_auth_status_with_profile(kind, success, stdout, stderr, None)
}

fn parse_auth_status_with_profile(
    kind: &ProviderKind,
    success: bool,
    stdout: &str,
    stderr: &str,
    codex_home_override: Option<&std::path::Path>,
) -> ProviderAuthInfo {
    let out = strip_ansi(stdout);
    let err = strip_ansi(stderr);

    match kind {
        ProviderKind::ClaudeCli => {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(out.trim()) {
                let logged_in = v.get("loggedIn").and_then(|x| x.as_bool()).unwrap_or(success);
                if logged_in {
                    let email = v
                        .get("email")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let sub_raw = v.get("subscriptionType").and_then(|x| x.as_str());
                    let tier_raw = v.get("planTier").and_then(|x| x.as_str());
                    let auth_method = v
                        .get("authMethod")
                        .and_then(|x| x.as_str())
                        .unwrap_or("claude.ai");
                    let expires_at = v
                        .get("loginExpiresAt")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let is_console = auth_method.eq_ignore_ascii_case("console")
                        || auth_method.eq_ignore_ascii_case("api");
                    let billing_source = if is_console {
                        BillingSource::ApiKey
                    } else {
                        BillingSource::Subscription
                    };
                    let plan_label = if is_console {
                        Some("Anthropic Console (API)".into())
                    } else {
                        format_claude_plan(sub_raw, tier_raw)
                    };
                    let account = match (&plan_label, &email) {
                        (Some(p), Some(e)) => Some(format!("{p} · {e}")),
                        (Some(p), None) => Some(p.clone()),
                        (None, Some(e)) => Some(e.clone()),
                        (None, None) => Some("Anthropic account".to_string()),
                    };
                    let expired = oauth::is_token_expired(expires_at.as_deref());
                    return ProviderAuthInfo {
                        state: if expired {
                            ProviderAuthState::Expired
                        } else {
                            ProviderAuthState::SignedIn
                        },
                        detail: if expired {
                            Some("Claude session expired — click Reconnect to sign in again.".into())
                        } else {
                            account.as_ref().map(|a| format!("Signed in · {a}"))
                        },
                        account,
                        auth_url: None,
                        email,
                        username: None,
                        plan_label,
                        billing_source,
                        method_id: Some(if is_console { "cli-console".into() } else { "cli-oauth".into() }),
                        expires_at,
                        ..Default::default()
                    };
                }
                return ProviderAuthInfo {
                    state: ProviderAuthState::SignedOut,
                    detail: Some(signed_out_hint(kind).to_string()),
                    billing_source: BillingSource::Subscription,
                    ..Default::default()
                };
            }
            if success {
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedIn,
                    account: Some("Anthropic account".to_string()),
                    detail: Some("Signed in".to_string()),
                    billing_source: BillingSource::Subscription,
                    method_id: Some("cli-oauth".into()),
                    ..Default::default()
                }
            } else {
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedOut,
                    detail: Some(signed_out_hint(kind).to_string()),
                    billing_source: BillingSource::Subscription,
                    ..Default::default()
                }
            }
        }
        ProviderKind::AntigravityCli => {
            if success {
                let lines: Vec<String> = out
                    .lines()
                    .chain(err.lines())
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| {
                        let s = l
                            .strip_prefix("Signed in as ")
                            .or_else(|| l.strip_prefix("Authenticated as "))
                            .or_else(|| l.strip_prefix("Logged in as "))
                            .unwrap_or(l)
                            .trim()
                            .trim_end_matches('.')
                            .trim();
                        s.strip_suffix("(Google OAuth)")
                            .or_else(|| s.strip_suffix("(OAuth)"))
                            .unwrap_or(s)
                            .trim()
                            .to_string()
                    })
                    .filter(|l| !l.is_empty())
                    .take(2)
                    .collect();
                let joined = lines.join(" · ");
                let email = extract_email_from_text(&joined);
                let low = joined.to_ascii_lowercase();
                let plan_label = if low.contains("ultra") {
                    Some("Google AI Ultra".into())
                } else if low.contains("pro") {
                    Some("Google AI Pro".into())
                } else if low.contains("workspace") || low.contains("enterprise") {
                    Some("Google Workspace".into())
                } else if low.contains("business") || low.contains("team") {
                    Some("Gemini for Business".into())
                } else {
                    None
                };
                let account = if joined.is_empty() {
                    Some("Google account".to_string())
                } else {
                    Some(truncate(&joined, 120))
                };
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedIn,
                    detail: account.as_ref().map(|a| format!("Signed in · {a}")),
                    account,
                    email,
                    plan_label,
                    billing_source: BillingSource::Subscription,
                    method_id: Some("cli-oauth".into()),
                    ..Default::default()
                }
            } else {
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedOut,
                    detail: Some(signed_out_hint(kind).to_string()),
                    billing_source: BillingSource::Subscription,
                    ..Default::default()
                }
            }
        }
        ProviderKind::CodexCli => {
            if success {
                let line = out
                    .lines()
                    .chain(err.lines())
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("OpenAI account");
                let cleaned = line
                    .strip_prefix("Logged in using ")
                    .or_else(|| line.strip_prefix("Logged in as "))
                    .unwrap_or(line)
                    .trim();
                let is_api_key = cleaned.to_ascii_lowercase().contains("api key");
                let billing_source = if is_api_key {
                    BillingSource::ApiKey
                } else {
                    BillingSource::Subscription
                };
                let (email, plan_from_jwt, exp) = if !is_api_key {
                    read_codex_nonsecret_claims(codex_home_override)
                } else {
                    (None, None, None)
                };
                let plan_label = plan_from_jwt.or_else(|| {
                    if is_api_key {
                        Some("OpenAI API Key".into())
                    } else if cleaned.to_ascii_lowercase().contains("chatgpt") {
                        Some("ChatGPT Subscription".into())
                    } else {
                        None
                    }
                });
                let account = match (&plan_label, &email) {
                    (Some(p), Some(e)) => Some(format!("{p} · {e}")),
                    (None, Some(e)) => Some(e.clone()),
                    _ => Some(if cleaned.is_empty() {
                        "OpenAI account".to_string()
                    } else {
                        truncate(cleaned, 120)
                    }),
                };
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedIn,
                    detail: account.as_ref().map(|a| format!("Signed in · {a}")),
                    account,
                    email,
                    plan_label,
                    billing_source,
                    method_id: Some(if is_api_key { "api-key".into() } else { "cli-oauth".into() }),
                    expires_at: exp,
                    ..Default::default()
                }
            } else {
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedOut,
                    detail: Some(signed_out_hint(kind).to_string()),
                    billing_source: BillingSource::Subscription,
                    ..Default::default()
                }
            }
        }
        ProviderKind::OpencodeCli => {
            let stored: Vec<String> = out
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && l.to_ascii_lowercase().contains("stored"))
                .map(|l| {
                    l.split("  ")
                        .next()
                        .unwrap_or(l)
                        .trim()
                        .to_string()
                })
                .filter(|s| !s.is_empty())
                .collect();
            if success && !stored.is_empty() {
                let summary = truncate(&stored.join(", "), 120);
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedIn,
                    account: Some(summary.clone()),
                    detail: Some(format!("Connected · {summary}")),
                    plan_label: Some(format!("{} integration{}", stored.len(), if stored.len() == 1 { "" } else { "s" })),
                    billing_source: BillingSource::Subscription,
                    method_id: Some("cli-status".into()),
                    ..Default::default()
                }
            } else {
                ProviderAuthInfo {
                    state: ProviderAuthState::SignedOut,
                    detail: Some(signed_out_hint(kind).to_string()),
                    billing_source: BillingSource::Subscription,
                    ..Default::default()
                }
            }
        }
        _ => ProviderAuthInfo {
            state: ProviderAuthState::NotApplicable,
            ..Default::default()
        },
    }
}

fn resolved_cli(cfg: &ProviderConfig) -> Option<crate::ResolvedCommand> {
    let cmd = cfg
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .or_else(|| default_command(&cfg.kind))?;
    resolve_command(cmd)
}

/// Check whether a CLI-backed provider is currently signed in.
pub async fn check_provider_auth(cfg: &ProviderConfig) -> ProviderAuthInfo {
    let Some(args) = auth_status_args(&cfg.kind) else {
        return ProviderAuthInfo {
            state: ProviderAuthState::NotApplicable,
            ..Default::default()
        };
    };
    let Some(resolved) = resolved_cli(cfg) else {
        return ProviderAuthInfo {
            state: ProviderAuthState::NotApplicable,
            ..Default::default()
        };
    };

    let arg_vec: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let mut cmd = crate::cli::command_for(&resolved, &arg_vec);
    apply_cli_profile_env(&mut cmd, cfg);
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    let codex_home = cli_profile_dir(cfg).map(|d| d.join("codex"));
    match tokio::time::timeout(STATUS_TIMEOUT, cmd.output()).await {
        Ok(Ok(out)) => parse_auth_status_with_profile(
            &cfg.kind,
            out.status.success(),
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
            codex_home.as_deref(),
        ),
        _ => ProviderAuthInfo {
            state: ProviderAuthState::Unknown,
            ..Default::default()
        },
    }
}

/// Sign out of a CLI-backed provider (`agy logout`, `claude auth logout`, `codex logout`).
pub async fn logout_provider(cfg: &ProviderConfig) -> ProviderAuthActionResult {
    let Some(args) = auth_logout_args(&cfg.kind) else {
        return ProviderAuthActionResult {
            ok: false,
            state: ProviderAuthState::NotApplicable,
            detail: "This provider does not use CLI account sign-in.".into(),
            account: None,
            auth_url: None,
        };
    };
    let Some(resolved) = resolved_cli(cfg) else {
        return ProviderAuthActionResult {
            ok: false,
            state: ProviderAuthState::NotApplicable,
            detail: "CLI executable was not found on this machine.".into(),
            account: None,
            auth_url: None,
        };
    };

    let arg_vec: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let mut cmd = crate::cli::command_for(&resolved, &arg_vec);
    apply_cli_profile_env(&mut cmd, cfg);
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    match tokio::time::timeout(LOGOUT_TIMEOUT, cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => ProviderAuthActionResult {
            ok: true,
            state: ProviderAuthState::SignedOut,
            detail: "Signed out.".into(),
            account: None,
            auth_url: None,
        },
        Ok(Ok(out)) => {
            let msg = format!(
                "{}\n{}",
                strip_ansi(&String::from_utf8_lossy(&out.stdout)),
                strip_ansi(&String::from_utf8_lossy(&out.stderr))
            );
            ProviderAuthActionResult {
                ok: false,
                state: ProviderAuthState::Unknown,
                detail: truncate(msg.trim(), 240),
                account: None,
                auth_url: None,
            }
        }
        Ok(Err(e)) => ProviderAuthActionResult {
            ok: false,
            state: ProviderAuthState::Unknown,
            detail: format!("Failed to run logout command: {e}"),
            account: None,
            auth_url: None,
        },
        Err(_) => ProviderAuthActionResult {
            ok: false,
            state: ProviderAuthState::Unknown,
            detail: "Sign-out command timed out.".into(),
            account: None,
            auth_url: None,
        },
    }
}

/// Spawn the provider's default browser OAuth sign-in command.
pub fn spawn_login(cfg: &ProviderConfig) -> Result<SpawnedLogin> {
    spawn_login_with_mode(cfg, CliLoginMode::Browser)
}

/// Spawn a CLI login process in a specific official mode (`Browser`, `Console`, `ManualCode`, `DeviceCode`).
pub fn spawn_login_with_mode(cfg: &ProviderConfig, mode: CliLoginMode) -> Result<SpawnedLogin> {
    let args = auth_login_args_for_mode(&cfg.kind, mode)
        .ok_or_else(|| anyhow!("{} does not support this CLI authentication mode", cfg.name))?;
    let resolved = resolved_cli(cfg)
        .ok_or_else(|| anyhow!("CLI binary for {} was not found on this machine", cfg.name))?;

    let arg_vec: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let mut cmd = crate::cli::command_for(&resolved, &arg_vec);
    apply_cli_profile_env(&mut cmd, cfg);
    for key in ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY", "BROWSER", "TERM"] {
        cmd.env_remove(key);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to launch {} login", resolved.program.display()))?;
    let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take()));
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let output = Arc::new(Mutex::new(String::new()));
    let (url_tx, url_rx) = watch::channel::<Option<String>>(None);
    let (code_tx, code_rx) = watch::channel::<Option<String>>(None);
    let url_tx = Arc::new(url_tx);
    let code_tx = Arc::new(code_tx);

    fn pump_stream<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
        mut reader: R,
        output: Arc<Mutex<String>>,
        url_tx: Arc<watch::Sender<Option<String>>>,
        code_tx: Arc<watch::Sender<Option<String>>>,
    ) {
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            while let Ok(n) = reader.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let chunk = String::from_utf8_lossy(&buf[..n]);
                if let Ok(mut guard) = output.lock() {
                    if guard.len() < 16_384 {
                        guard.push_str(&chunk);
                    }
                    if url_tx.borrow().is_none() {
                        if let Some(url) = extract_auth_url(&guard) {
                            let _ = url_tx.send(Some(url));
                        }
                    }
                    if code_tx.borrow().is_none() {
                        if let Some(code) = extract_device_code(&guard) {
                            let _ = code_tx.send(Some(code));
                        }
                    }
                }
            }
        });
    }

    if let Some(r) = stdout {
        pump_stream(r, output.clone(), url_tx.clone(), code_tx.clone());
    }
    if let Some(r) = stderr {
        pump_stream(r, output.clone(), url_tx, code_tx);
    }

    Ok(SpawnedLogin {
        child,
        stdin,
        output,
        url_rx,
        code_rx,
    })
}

/// Parse tab-separated `agy usage` output lines (`Group\tWindow\t95%\t2026-...Z`).
pub fn parse_agy_usage(output: &str) -> Vec<ProviderQuotaItem> {
    let clean = strip_ansi(output);
    let mut items = Vec::new();
    for line in clean.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
        if cols.len() < 3 {
            continue;
        }
        let group = cols[0];
        let window = cols[1];
        let pct_str = cols[2].trim_end_matches('%').trim();
        let Ok(pct_f) = pct_str.parse::<f64>() else {
            continue;
        };
        let remaining_percent = pct_f.round().clamp(0.0, 100.0) as u8;
        let reset_at = cols
            .get(3)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if !group.is_empty() && !window.is_empty() {
            items.push(ProviderQuotaItem {
                group: group.to_string(),
                window: window.to_string(),
                remaining_percent,
                reset_at,
            });
        }
    }
    items
}

/// Fetch live subscription quota information for providers whose CLI exposes it (e.g. `agy usage`).
pub async fn fetch_provider_quota(
    cfg: &ProviderConfig,
    account: Option<String>,
) -> Option<ProviderQuotaSnapshot> {
    if cfg.kind != ProviderKind::AntigravityCli {
        return None;
    }
    let resolved = resolved_cli(cfg)?;
    let mut cmd = crate::cli::command_for(&resolved, &["usage".to_string()]);
    apply_cli_profile_env(&mut cmd, cfg);
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            if !out.status.success() {
                let msg = strip_ansi(&format!("{stdout}\n{stderr}"));
                return Some(ProviderQuotaSnapshot {
                    provider_id: cfg.id.clone(),
                    provider_name: cfg.name.clone(),
                    kind: cfg.kind.clone(),
                    account,
                    items: Vec::new(),
                    error: Some(truncate(msg.trim(), 220)),
                });
            }
            let items = parse_agy_usage(&stdout);
            Some(ProviderQuotaSnapshot {
                provider_id: cfg.id.clone(),
                provider_name: cfg.name.clone(),
                kind: cfg.kind.clone(),
                account,
                items,
                error: None,
            })
        }
        Ok(Err(e)) => Some(ProviderQuotaSnapshot {
            provider_id: cfg.id.clone(),
            provider_name: cfg.name.clone(),
            kind: cfg.kind.clone(),
            account,
            items: Vec::new(),
            error: Some(format!("Failed to check quota: {e}")),
        }),
        Err(_) => Some(ProviderQuotaSnapshot {
            provider_id: cfg.id.clone(),
            provider_name: cfg.name.clone(),
            kind: cfg.kind.clone(),
            account,
            items: Vec::new(),
            error: Some("Quota check timed out".into()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_device_codes_from_codex_and_github_output() {
        let codex_out = "Open https://auth.openai.com/codex/device and enter code:\n\n  ABCD-12345\n";
        assert_eq!(extract_auth_url(codex_out).as_deref(), Some("https://auth.openai.com/codex/device"));
        assert_eq!(extract_device_code(codex_out).as_deref(), Some("ABCD-12345"));

        let gh_out = "First copy your one-time code: 9F4B-2C8A\nVisit https://github.com/login/device";
        assert_eq!(extract_device_code(gh_out).as_deref(), Some("9F4B-2C8A"));
    }

    #[test]
    fn parses_claude_subscription_and_console_status() {
        let json = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"dev@example.com","subscriptionType":"max","planTier":"max_5x","loginExpiresAt":"2029-01-01T00:00:00Z"}"#;
        let info = parse_auth_status(&ProviderKind::ClaudeCli, true, json, "");
        assert_eq!(info.state, ProviderAuthState::SignedIn);
        assert_eq!(info.email.as_deref(), Some("dev@example.com"));
        assert_eq!(info.plan_label.as_deref(), Some("Claude Max (5x)"));
        assert_eq!(info.billing_source, BillingSource::Subscription);

        let console_json = r#"{"loggedIn":true,"authMethod":"console","email":"dev@example.com"}"#;
        let cinfo = parse_auth_status(&ProviderKind::ClaudeCli, true, console_json, "");
        assert_eq!(cinfo.billing_source, BillingSource::ApiKey);
        assert_eq!(cinfo.method_id.as_deref(), Some("cli-console"));
    }

    #[test]
    fn secondary_cli_providers_receive_isolated_profile_envs() {
        let mk = |id: &str, kind: ProviderKind| ProviderConfig {
            id: id.into(),
            name: id.into(),
            kind,
            enabled: true,
            base_url: None,
            api_key: None,
            command: None,
            args: vec![],
            headers: Default::default(),
            models: vec![],
            capabilities: Default::default(),
        };
        assert!(cli_profile_env(&mk("antigravity-cli", ProviderKind::AntigravityCli)).0.is_empty());
        assert!(cli_profile_env(&mk("claude-cli", ProviderKind::ClaudeCli)).0.is_empty());

        let (agy_env, agy_rm) = cli_profile_env(&mk("agy-account-2", ProviderKind::AntigravityCli));
        assert!(agy_env.iter().any(|(k, _)| k == "GEMINI_HOME"));
        assert!(agy_env.iter().any(|(k, v)| k == "AGY_CLI_FORCE_FILE_TOKEN_STORAGE" && v == "1"));
        assert!(agy_rm.contains(&"ANTIGRAVITY_LS_ADDRESS"));
        cleanup_cli_profile("agy-account-2");

        let (claude_env, _) = cli_profile_env(&mk("claude-work", ProviderKind::ClaudeCli));
        assert!(claude_env.iter().any(|(k, _)| k == "CLAUDE_CONFIG_DIR"));
        cleanup_cli_profile("claude-work");

        let (codex_env, _) = cli_profile_env(&mk("codex-work", ProviderKind::CodexCli));
        assert!(codex_env.iter().any(|(k, _)| k == "CODEX_HOME"));
        cleanup_cli_profile("codex-work");
    }
}
