//! Unified Provider Authentication Session Manager & Runtime Credential Resolver.
//!
//! Coordinates:
//! * OAuth 2.0 PKCE flows with automatic loopback redirect + manual code entry fallback (OpenRouter)
//! * Official RFC 8628 Device Authorization flows (GitHub)
//! * Official CLI auth flows (Google Antigravity browser + `--no-browser` manual code,
//!   Claude Code `--claudeai` + `--console`, OpenAI Codex browser + `--device-auth`, OpenCode)
//! * Verified API key connections stored in the OS credential vault (Windows Credential Manager)
//! * Multi-account switching, live account/quota/model verification, and automatic OAuth refresh.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use star_protocol::{
    AuthFlowSessionView, AuthMethodKind, AuthSessionStage, ModelDescriptor,
    ProviderAccountSecret, ProviderAccountView, ProviderAuthState, ProviderConfig, ProviderKind,
    ServerEvent, StartProviderAuthRequest,
};
use star_providers::auth::oauth::{
    DevicePollOutcome, account_view_from_verification, github_poll_device_token,
    github_start_device_flow, is_token_expired, needs_token_refresh, openrouter_auth_url,
    openrouter_exchange_code, refresh_oauth_token, verify_http_credential,
};
use star_providers::auth::pkce::{PkceBundle, open_system_browser};
use star_providers::auth::registry::{is_github_models, is_openrouter};
use star_providers::{CliLoginMode, LoginCodeSubmitter, ProviderAuthInfo, ProviderRunner};
use star_store::new_id;
use tokio::sync::watch;

use crate::error::ApiError;
use crate::state::AppState;

const PKCE_TTL_SECS: i64 = 600; // 10 minutes
const CLI_TTL_SECS: i64 = 300; // 5 minutes

enum SessionKindState {
    OpenRouterPkce {
        pkce: PkceBundle,
        account_label: Option<String>,
        method_id: String,
    },
    GitHubDevice {
        #[allow(dead_code)]
        client_id: String,
        #[allow(dead_code)]
        device_code: String,
        #[allow(dead_code)]
        account_label: Option<String>,
    },
    Cli {
        submitter: Option<LoginCodeSubmitter>,
    },
}

struct LiveAuthSession {
    view: AuthFlowSessionView,
    cancel_tx: watch::Sender<bool>,
    data: SessionKindState,
}

#[derive(Clone, Default)]
pub struct AuthFlowManager {
    sessions: Arc<Mutex<HashMap<String, LiveAuthSession>>>,
    /// Maps OAuth CSRF `state` -> `provider_id` for loopback callback dispatch.
    oauth_states: Arc<Mutex<HashMap<String, String>>>,
}

impl AuthFlowManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Snapshot all currently active / recent auth flow sessions keyed by `provider_id`.
    pub fn snapshot_views(&self) -> HashMap<String, AuthFlowSessionView> {
        let Ok(guard) = self.sessions.lock() else {
            return HashMap::new();
        };
        guard
            .iter()
            .map(|(pid, sess)| (pid.clone(), sess.view.clone()))
            .collect()
    }

    pub fn get_view(&self, provider_id: &str) -> Option<AuthFlowSessionView> {
        self.sessions
            .lock()
            .ok()
            .and_then(|g| g.get(provider_id).map(|s| s.view.clone()))
    }

    fn insert_session(
        &self,
        provider_id: &str,
        session: LiveAuthSession,
        oauth_state: Option<String>,
    ) {
        let mut guard = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(prev) = guard.insert(provider_id.to_string(), session) {
            let _ = prev.cancel_tx.send(true);
            if let SessionKindState::OpenRouterPkce { pkce, .. } = prev.data {
                if let Ok(mut st) = self.oauth_states.lock() {
                    st.remove(&pkce.state);
                }
            }
        }
        if let Some(st_tok) = oauth_state {
            if let Ok(mut st) = self.oauth_states.lock() {
                st.insert(st_tok, provider_id.to_string());
            }
        }
    }

    fn update_view(
        &self,
        state: &AppState,
        provider_id: &str,
        session_id: &str,
        mutate: impl FnOnce(&mut AuthFlowSessionView),
    ) -> Option<AuthFlowSessionView> {
        let updated = {
            let mut guard = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            let entry = guard.get_mut(provider_id)?;
            if entry.view.session_id != session_id {
                return None;
            }
            mutate(&mut entry.view);
            entry.view.clone()
        };
        state.broadcast(ServerEvent::AuthFlowUpdated {
            session: updated.clone(),
        });
        state.broadcast_providers();
        Some(updated)
    }

    pub fn cancel(&self, state: &AppState, provider_id: &str, session_id: Option<&str>) -> Option<AuthFlowSessionView> {
        let removed = {
            let mut guard = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(sid) = session_id {
                if guard.get(provider_id).is_some_and(|s| s.view.session_id != sid) {
                    return None;
                }
            }
            guard.remove(provider_id)
        };
        if let Some(mut sess) = removed {
            let _ = sess.cancel_tx.send(true);
            if let SessionKindState::OpenRouterPkce { pkce, .. } = &sess.data {
                if let Ok(mut st) = self.oauth_states.lock() {
                    st.remove(&pkce.state);
                }
            }
            sess.view.stage = AuthSessionStage::Cancelled;
            sess.view.error = None;
            sess.view.instructions = "Authentication cancelled.".into();
            state.broadcast(ServerEvent::AuthFlowUpdated {
                session: sess.view.clone(),
            });
            state.broadcast_providers();
            return Some(sess.view);
        }
        None
    }

    pub fn clear_for_provider(&self, provider_id: &str) {
        if let Ok(mut guard) = self.sessions.lock() {
            if let Some(sess) = guard.remove(provider_id) {
                let _ = sess.cancel_tx.send(true);
                if let SessionKindState::OpenRouterPkce { pkce, .. } = sess.data {
                    if let Ok(mut st) = self.oauth_states.lock() {
                        st.remove(&pkce.state);
                    }
                }
            }
        }
    }
}

fn expires_in_iso(secs: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::seconds(secs))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Merge newly discovered models with existing curated models (updating metadata without losing
/// defaults if discovery returned empty).
fn merge_discovered_models(existing: &[ModelDescriptor], discovered: Vec<ModelDescriptor>) -> Vec<ModelDescriptor> {
    if discovered.is_empty() {
        return existing.to_vec();
    }
    discovered
}

/// Extract an authorization code even if the user pasted the full redirect callback URL
/// (e.g. `http://127.0.0.1:7410/api/auth/oauth/callback?code=abc123`).
pub fn extract_pasted_auth_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        if let Ok(parsed) = url::Url::parse(trimmed) {
            for (k, v) in parsed.query_pairs() {
                if k == "code" && !v.trim().is_empty() {
                    return v.trim().to_string();
                }
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("code=") {
        return rest.split('&').next().unwrap_or(rest).trim().to_string();
    }
    trimmed.to_string()
}

/// Resolve the runtime `ProviderConfig` for an agent turn or probe:
/// * Uses the active `ProviderAccountView` credential from OS Vault if present.
/// * Automatically refreshes an expiring OAuth 2.0 token when a refresh token is stored.
/// * NEVER silently falls back from an expired/revoked account to a separate paid API key.
pub async fn resolve_provider_for_run(
    state: &AppState,
    provider_id: &str,
) -> Result<ProviderConfig, ApiError> {
    let mut cfg = state.store.get_provider(provider_id)?;

    // For CLI providers, verify cached auth isn't explicitly Expired or SignedOut when known.
    if star_providers::supports_cli_auth(&cfg.kind) {
        if let Some(info) = state
            .provider_auth
            .lock()
            .ok()
            .and_then(|m| m.get(provider_id).cloned())
        {
            if info.state == ProviderAuthState::Expired {
                return Err(ApiError::bad_request(format!(
                    "{} session has expired. Open Settings > Providers and click Reconnect.",
                    cfg.name
                )));
            }
        }
        return Ok(cfg);
    }

    // Check active saved account (OAuth PKCE, Device Flow, or verified API Key profile).
    if let Some(mut active) = state.store.get_active_provider_account(provider_id)? {
        let secret = state
            .store
            .get_provider_account_secret(&active.id)?
            .unwrap_or_default();

        // Automatically refresh OAuth tokens nearing expiry (within 5 minutes).
        if needs_token_refresh(active.expires_at.as_deref(), 300) {
            if secret.refresh_token.as_deref().is_some_and(|s| !s.trim().is_empty())
                && secret.token_endpoint.as_deref().is_some_and(|s| !s.trim().is_empty())
            {
                match refresh_oauth_token(state.runner.http_client(), &secret).await {
                    Ok((refreshed_secret, new_exp)) => {
                        let _ = state.store.update_provider_account_tokens(
                            &active.id,
                            &refreshed_secret,
                            new_exp,
                            ProviderAuthState::SignedIn,
                            Some("Token refreshed automatically".into()),
                        );
                        state.broadcast_providers();
                        let cred = refreshed_secret.access_token.or(refreshed_secret.api_key);
                        cfg.api_key = cred;
                        return Ok(cfg);
                    }
                    Err(err) => {
                        active.status = ProviderAuthState::Expired;
                        active.status_detail = Some(format!("{err}"));
                        let _ = state.store.upsert_provider_account(&active, None);
                        state.broadcast_providers();
                        return Err(ApiError::bad_request(format!(
                            "{} authorization expired and could not be refreshed automatically: {err}. Open Settings > Providers to reconnect (Star Code will never fall back to another paid key automatically).",
                            cfg.name
                        )));
                    }
                }
            } else if is_token_expired(active.expires_at.as_deref()) {
                active.status = ProviderAuthState::Expired;
                active.status_detail = Some("Authorization expired — click Reconnect.".into());
                let _ = state.store.upsert_provider_account(&active, None);
                state.broadcast_providers();
                return Err(ApiError::bad_request(format!(
                    "{} session expired. Open Settings > Providers and click Reconnect.",
                    cfg.name
                )));
            }
        }

        if active.status == ProviderAuthState::Expired {
            return Err(ApiError::bad_request(format!(
                "{} credentials expired or were revoked. Open Settings > Providers and click Reconnect.",
                cfg.name
            )));
        }

        if let Some(cred) = secret.access_token.or(secret.api_key) {
            cfg.api_key = Some(cred);
            return Ok(cfg);
        }
        return Err(ApiError::bad_request(format!(
            "Stored credentials for {} are missing from the OS credential vault. Reconnect the account in Settings > Providers.",
            cfg.name
        )));
    }

    // Legacy fallback: provider-level API key hydrated from OS Vault.
    Ok(cfg)
}

/// Start an authentication flow (or immediately verify & connect an API key) for `provider_id`.
pub async fn start_provider_auth(
    state: &AppState,
    provider_id: &str,
    req: StartProviderAuthRequest,
    server_origin: String,
) -> Result<AuthFlowSessionView, ApiError> {
    let cfg = state.store.get_provider(provider_id)?;
    let method = req.method_id.trim().to_string();
    if method.is_empty() {
        return Err(ApiError::bad_request("methodId is required"));
    }

    // Cancel any existing legacy login or flow for this provider to prevent race conditions.
    state.cancel_provider_login(provider_id);
    state.auth_flows.clear_for_provider(provider_id);

    // 1. OpenRouter OAuth 2.0 PKCE (automatic loopback callback OR manual authorization code).
    if is_openrouter(&cfg) && (method == "oauth-pkce" || method == "manual-code") {
        let pkce = PkceBundle::generate()
            .map_err(|e| ApiError::internal(format!("PKCE setup failed: {e}")))?;
        let callback_url = format!(
            "{}/api/auth/oauth/callback?state={}",
            server_origin.trim_end_matches('/'),
            pkce.state
        );
        let auth_url = openrouter_auth_url(&callback_url, &pkce.code_challenge)
            .map_err(|e| ApiError::internal(format!("Failed to build OpenRouter auth URL: {e}")))?;
        let session_id = new_id();
        let is_manual = method == "manual-code";
        let mut browser_err: Option<String> = None;
        if !is_manual {
            if let Err(e) = open_system_browser(&auth_url) {
                browser_err = Some(format!("Could not open browser automatically: {e}"));
            }
        }
        let stage = if is_manual || browser_err.is_some() {
            AuthSessionStage::AwaitingCode
        } else {
            AuthSessionStage::AwaitingBrowser
        };
        let view = AuthFlowSessionView {
            session_id: session_id.clone(),
            provider_id: provider_id.to_string(),
            method_id: method.clone(),
            kind: if is_manual {
                AuthMethodKind::ManualCode
            } else {
                AuthMethodKind::OauthPkce
            },
            stage,
            title: if is_manual {
                "Authorize OpenRouter manually".into()
            } else {
                "Waiting for OpenRouter sign-in…".into()
            },
            instructions: if is_manual {
                "Open OpenRouter's official authorization page, approve Star Code, then copy the authorization code (or redirect URL) and paste it below.".into()
            } else if browser_err.is_some() {
                "Your browser could not be opened automatically. Click 'Open Authentication Page' or copy the link below, then paste the code if redirect does not finish automatically.".into()
            } else {
                "Approve Star Code in the OpenRouter browser tab that just opened. Star Code will finish connecting automatically, or you can paste the authorization code below if the redirect is blocked.".into()
            },
            auth_url: Some(auth_url),
            user_code: None,
            verification_uri: None,
            accepts_manual_code: true,
            expires_at: Some(expires_in_iso(PKCE_TTL_SECS)),
            poll_interval_secs: None,
            error: browser_err,
            recovery_hint: None,
            account: None,
        };
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let state_token = pkce.state.clone();
        state.auth_flows.insert_session(
            provider_id,
            LiveAuthSession {
                view: view.clone(),
                cancel_tx,
                data: SessionKindState::OpenRouterPkce {
                    pkce,
                    account_label: req.account_label,
                    method_id: method,
                },
            },
            Some(state_token),
        );
        state.broadcast(ServerEvent::AuthFlowUpdated {
            session: view.clone(),
        });
        state.broadcast_providers();

        // Schedule clean expiry timeout so abandoned flows transition to Expired automatically.
        let bg_state = state.clone();
        let bg_pid = provider_id.to_string();
        let bg_sid = session_id;
        tokio::spawn(async move {
            tokio::select! {
                _ = cancel_rx.changed() => {}
                _ = tokio::time::sleep(Duration::from_secs(PKCE_TTL_SECS as u64)) => {
                    bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                        if matches!(v.stage, AuthSessionStage::AwaitingBrowser | AuthSessionStage::AwaitingCode) {
                            v.stage = AuthSessionStage::Expired;
                            v.error = Some("This authorization request expired before completing.".into());
                            v.recovery_hint = Some("Click Restart to start a fresh sign-in.".into());
                        }
                    });
                }
            }
        });

        return Ok(view);
    }

    // 2. GitHub Official RFC 8628 Device Authorization Flow.
    if is_github_models(&cfg) && method == "device-code" {
        let client_id = req
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ApiError::bad_request(
                    "Enter your GitHub OAuth App Client ID (with Device Flow enabled in GitHub Developer Settings) to use Device Authorization.",
                )
            })?
            .to_string();
        let started = github_start_device_flow(state.runner.http_client(), &client_id)
            .await
            .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;

        let _ = open_system_browser(&started.verification_uri);
        let session_id = new_id();
        let view = AuthFlowSessionView {
            session_id: session_id.clone(),
            provider_id: provider_id.to_string(),
            method_id: method.clone(),
            kind: AuthMethodKind::DeviceCode,
            stage: AuthSessionStage::AwaitingDevice,
            title: "Authorize with GitHub Device Code".into(),
            instructions: "Enter the code below on GitHub's official device verification page. Star Code will detect your approval automatically.".into(),
            auth_url: Some(started.verification_uri.clone()),
            user_code: Some(started.user_code.clone()),
            verification_uri: Some(started.verification_uri.clone()),
            accepts_manual_code: false,
            expires_at: Some(expires_in_iso(started.expires_in as i64)),
            poll_interval_secs: Some(started.interval),
            error: None,
            recovery_hint: None,
            account: None,
        };
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        state.auth_flows.insert_session(
            provider_id,
            LiveAuthSession {
                view: view.clone(),
                cancel_tx,
                data: SessionKindState::GitHubDevice {
                    client_id: client_id.clone(),
                    device_code: started.device_code.clone(),
                    account_label: req.account_label.clone(),
                },
            },
            None,
        );
        state.broadcast(ServerEvent::AuthFlowUpdated {
            session: view.clone(),
        });
        state.broadcast_providers();

        // Spawn official RFC 8628 polling loop.
        let bg_state = state.clone();
        let bg_pid = provider_id.to_string();
        let bg_sid = session_id;
        let bg_cfg = cfg.clone();
        let bg_label = req.account_label;
        let mut interval_secs = started.interval.max(5);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(started.expires_in);
        tokio::spawn(async move {
            loop {
                if tokio::time::Instant::now() >= deadline {
                    bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                        v.stage = AuthSessionStage::Expired;
                        v.error = Some("Device authorization code expired.".into());
                        v.recovery_hint = Some("Click Restart to generate a new device code.".into());
                    });
                    break;
                }
                tokio::select! {
                    _ = cancel_rx.changed() => break,
                    _ = tokio::time::sleep(Duration::from_secs(interval_secs)) => {}
                }
                if *cancel_rx.borrow() {
                    break;
                }
                match github_poll_device_token(
                    bg_state.runner.http_client(),
                    &client_id,
                    &started.device_code,
                )
                .await
                {
                    DevicePollOutcome::Pending => continue,
                    DevicePollOutcome::SlowDown(next) => {
                        interval_secs = next.max(interval_secs + 5);
                        continue;
                    }
                    DevicePollOutcome::Expired => {
                        bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                            v.stage = AuthSessionStage::Expired;
                            v.error = Some("GitHub device code expired.".into());
                            v.recovery_hint = Some("Click Restart to generate a fresh code.".into());
                        });
                        break;
                    }
                    DevicePollOutcome::Denied => {
                        bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                            v.stage = AuthSessionStage::Denied;
                            v.error = Some("Authorization was declined on GitHub.".into());
                            v.recovery_hint = Some("Click Restart if you'd like to try again.".into());
                        });
                        break;
                    }
                    DevicePollOutcome::Error(msg) => {
                        bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                            v.stage = AuthSessionStage::Error;
                            v.error = Some(msg);
                            v.recovery_hint = Some("Check your internet connection and click Retry.".into());
                        });
                        break;
                    }
                    DevicePollOutcome::Authorized {
                        access_token,
                        refresh_token,
                        token_type,
                        scopes,
                        expires_in,
                    } => {
                        bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                            v.stage = AuthSessionStage::Verifying;
                            v.title = "Verifying GitHub account & model access…".into();
                        });
                        let ver = verify_http_credential(
                            bg_state.runner.http_client(),
                            &bg_cfg,
                            Some(&access_token),
                            &AuthMethodKind::DeviceCode,
                        )
                        .await;
                        if !ver.ok {
                            bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                                v.stage = AuthSessionStage::Error;
                                v.error = Some(ver.detail);
                                v.recovery_hint = ver.recovery_hint;
                            });
                            break;
                        }
                        let exp_iso = expires_in.map(|s| expires_in_iso(s as i64));
                        let secret = ProviderAccountSecret {
                            api_key: None,
                            access_token: Some(access_token),
                            refresh_token: refresh_token.clone(),
                            id_token: None,
                            token_type: Some(token_type),
                            token_endpoint: Some("https://github.com/login/oauth/access_token".into()),
                            client_id: Some(client_id.clone()),
                        };
                        let acct_view = account_view_from_verification(
                            new_id(),
                            bg_pid.clone(),
                            "device-code".into(),
                            AuthMethodKind::DeviceCode,
                            bg_label,
                            scopes,
                            exp_iso,
                            refresh_token.is_some(),
                            &ver,
                        );
                        if let Ok(saved) = bg_state.store.upsert_provider_account(&acct_view, Some(&secret)) {
                            let merged = merge_discovered_models(&bg_cfg.models, ver.models);
                            let _ = bg_state.store.update_provider_models(&bg_pid, &merged);
                            bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                                v.stage = AuthSessionStage::Completed;
                                v.title = "Connected to GitHub Models".into();
                                v.instructions = ver.detail;
                                v.account = Some(saved);
                            });
                        }
                        break;
                    }
                }
            }
        });

        return Ok(view);
    }

    // 3. Verified API Key / Token connection (supports multi-account profiles & OS Vault storage!).
    if method == "api-key" {
        let key = req
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::bad_request("Please enter an API key or access token."))?
            .to_string();

        let ver = verify_http_credential(
            state.runner.http_client(),
            &cfg,
            Some(&key),
            &AuthMethodKind::ApiKey,
        )
        .await;
        let session_id = new_id();
        if !ver.ok {
            let err_view = AuthFlowSessionView {
                session_id,
                provider_id: provider_id.to_string(),
                method_id: method,
                kind: AuthMethodKind::ApiKey,
                stage: AuthSessionStage::Error,
                title: format!("Could not verify {} key", cfg.name),
                instructions: "Check the key and try again.".into(),
                auth_url: None,
                user_code: None,
                verification_uri: None,
                accepts_manual_code: false,
                expires_at: None,
                poll_interval_secs: None,
                error: Some(ver.detail),
                recovery_hint: ver.recovery_hint,
                account: None,
            };
            return Ok(err_view);
        }

        let secret = ProviderAccountSecret {
            api_key: Some(key),
            ..Default::default()
        };
        let acct_view = account_view_from_verification(
            new_id(),
            provider_id.to_string(),
            "api-key".into(),
            AuthMethodKind::ApiKey,
            req.account_label,
            vec![],
            None,
            false,
            &ver,
        );
        let saved = state.store.upsert_provider_account(&acct_view, Some(&secret))?;
        if !ver.models.is_empty() && cfg.models.is_empty() {
            let _ = state.store.update_provider_models(provider_id, &ver.models);
        }
        // Enable provider automatically when user explicitly connects a verified key.
        if !cfg.enabled {
            let _ = state.store.upsert_provider(&star_protocol::UpsertProviderRequest {
                id: Some(cfg.id.clone()),
                name: cfg.name.clone(),
                kind: cfg.kind.clone(),
                enabled: true,
                base_url: cfg.base_url.clone(),
                api_key: None,
                command: cfg.command.clone(),
                args: cfg.args.clone(),
                headers: None,
                models: if cfg.models.is_empty() { ver.models.clone() } else { cfg.models.clone() },
            });
        }
        state.broadcast_providers();

        let done_view = AuthFlowSessionView {
            session_id,
            provider_id: provider_id.to_string(),
            method_id: "api-key".into(),
            kind: AuthMethodKind::ApiKey,
            stage: AuthSessionStage::Completed,
            title: format!("Connected to {}", cfg.name),
            instructions: ver.detail,
            auth_url: None,
            user_code: None,
            verification_uri: None,
            accepts_manual_code: false,
            expires_at: None,
            poll_interval_secs: None,
            error: None,
            recovery_hint: None,
            account: Some(saved),
        };
        state.broadcast(ServerEvent::AuthFlowUpdated {
            session: done_view.clone(),
        });
        return Ok(done_view);
    }

    // 4. OpenCode status check.
    if cfg.kind == ProviderKind::OpencodeCli && method == "cli-status" {
        let info = ProviderRunner::check_provider_auth(&cfg).await;
        state.set_provider_auth(provider_id, info.clone());
        state.broadcast_providers();
        let ok = info.state == ProviderAuthState::SignedIn;
        let view = AuthFlowSessionView {
            session_id: new_id(),
            provider_id: provider_id.to_string(),
            method_id: method,
            kind: AuthMethodKind::CliOauth,
            stage: if ok {
                AuthSessionStage::Completed
            } else {
                AuthSessionStage::Error
            },
            title: if ok {
                "OpenCode integrations verified".into()
            } else {
                "No active OpenCode account found".into()
            },
            instructions: info.detail.clone().unwrap_or_default(),
            auth_url: None,
            user_code: None,
            verification_uri: None,
            accepts_manual_code: false,
            expires_at: None,
            poll_interval_secs: None,
            error: if ok { None } else { info.detail.clone() },
            recovery_hint: if ok {
                None
            } else {
                Some("Run `opencode auth login` in Star Code's Terminal panel, then click Check again.".into())
            },
            account: info.to_cli_account_view(&cfg),
        };
        return Ok(view);
    }

    // 5. Official CLI auth flows (`agy` browser & `--no-browser` manual code, `claude` `--claudeai` / `--console`, `codex` browser & `--device-auth`).
    if star_providers::supports_cli_auth(&cfg.kind) {
        let (mode, kind_enum) = match method.as_str() {
            "cli-manual-code" => (CliLoginMode::ManualCode, AuthMethodKind::CliManualCode),
            "cli-device-code" => (CliLoginMode::DeviceCode, AuthMethodKind::CliDeviceCode),
            "cli-console" => (CliLoginMode::Console, AuthMethodKind::CliOauth),
            _ => (CliLoginMode::Browser, AuthMethodKind::CliOauth),
        };

        let mut spawned = ProviderRunner::spawn_provider_login_mode(&cfg, mode)
            .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
        let submitter = if mode == CliLoginMode::ManualCode {
            Some(spawned.code_submitter())
        } else {
            None
        };

        // Wait briefly to capture initial OAuth URL / device code or instant completion.
        let wait_ms = if matches!(mode, CliLoginMode::ManualCode | CliLoginMode::DeviceCode) {
            1600
        } else {
            850
        };
        let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
        while tokio::time::Instant::now() < deadline {
            let ready = match mode {
                CliLoginMode::DeviceCode => {
                    spawned.current_url().is_some() && spawned.current_device_code().is_some()
                }
                CliLoginMode::ManualCode => spawned.current_url().is_some(),
                _ => spawned.current_url().is_some(),
            };
            if spawned.try_finished().is_some() || ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }

        let session_id = new_id();
        if let Some(success) = spawned.try_finished() {
            let output = star_providers::auth::strip_ansi(&spawned.collected_output());
            let info = verify_cli_after_login(state, &cfg).await;
            let ok = success || info.state == ProviderAuthState::SignedIn;
            let view = AuthFlowSessionView {
                session_id,
                provider_id: provider_id.to_string(),
                method_id: method,
                kind: kind_enum,
                stage: if ok {
                    AuthSessionStage::Completed
                } else {
                    AuthSessionStage::Error
                },
                title: if ok {
                    format!("Connected to {}", cfg.name)
                } else {
                    format!("{} sign-in did not complete", cfg.name)
                },
                instructions: info.detail.clone().unwrap_or_default(),
                auth_url: None,
                user_code: None,
                verification_uri: None,
                accepts_manual_code: false,
                expires_at: None,
                poll_interval_secs: None,
                error: if ok {
                    None
                } else {
                    let clean = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
                    Some(if clean.is_empty() {
                        "Sign-in command exited before completing.".into()
                    } else {
                        clean
                    })
                },
                recovery_hint: if ok {
                    None
                } else {
                    Some("Click Retry or try the manual authorization / device code flow.".into())
                },
                account: info.to_cli_account_view(&cfg),
            };
            state.broadcast(ServerEvent::AuthFlowUpdated {
                session: view.clone(),
            });
            return Ok(view);
        }

        let initial_url = spawned.current_url();
        let initial_code = spawned.current_device_code();
        let (stage, title, instructions): (AuthSessionStage, String, String) = match mode {
            CliLoginMode::ManualCode => (
                AuthSessionStage::AwaitingCode,
                format!("Manual sign-in for {}", cfg.name),
                "Open the official authorization page below, sign into your account, then copy the authorization code and paste it here.".into(),
            ),
            CliLoginMode::DeviceCode => (
                AuthSessionStage::AwaitingDevice,
                format!("Device authorization for {}", cfg.name),
                "Open the verification page and enter the one-time device code below. Star Code will detect sign-in automatically.".into(),
            ),
            CliLoginMode::Console => (
                AuthSessionStage::AwaitingBrowser,
                "Waiting for Anthropic Console sign-in…".into(),
                "Complete sign-in in your browser window to connect Anthropic Console (API billing).".into(),
            ),
            CliLoginMode::Browser => (
                AuthSessionStage::AwaitingBrowser,
                format!("Waiting for {} sign-in…", cfg.name),
                "Complete sign-in in the browser window that just opened — Star Code will verify your subscription and models automatically.".into(),
            ),
        };

        let view = AuthFlowSessionView {
            session_id: session_id.clone(),
            provider_id: provider_id.to_string(),
            method_id: method.clone(),
            kind: kind_enum,
            stage,
            title,
            instructions: instructions.clone(),
            auth_url: initial_url.clone(),
            user_code: initial_code.clone(),
            verification_uri: if mode == CliLoginMode::DeviceCode {
                initial_url.clone()
            } else {
                None
            },
            accepts_manual_code: mode == CliLoginMode::ManualCode,
            expires_at: Some(expires_in_iso(CLI_TTL_SECS)),
            poll_interval_secs: None,
            error: None,
            recovery_hint: None,
            account: None,
        };

        let (cancel_tx, cancel_rx) = watch::channel(false);
        let mut url_rx = spawned.url_rx.clone();
        let mut code_rx = spawned.code_rx.clone();

        state.auth_flows.insert_session(
            provider_id,
            LiveAuthSession {
                view: view.clone(),
                cancel_tx,
                data: SessionKindState::Cli { submitter },
            },
            None,
        );
        state.set_provider_auth(
            provider_id,
            ProviderAuthInfo {
                state: ProviderAuthState::Pending,
                detail: Some(instructions),
                auth_url: initial_url,
                user_code: initial_code,
                ..Default::default()
            },
        );
        state.broadcast(ServerEvent::AuthFlowUpdated {
            session: view.clone(),
        });
        state.broadcast_providers();

        // Forward URL updates arriving after initial window.
        let url_state = state.clone();
        let url_pid = provider_id.to_string();
        let url_sid = session_id.clone();
        tokio::spawn(async move {
            while url_rx.changed().await.is_ok() {
                if let Some(u) = url_rx.borrow().clone() {
                    let res = url_state.auth_flows.update_view(&url_state, &url_pid, &url_sid, |v| {
                        v.auth_url = Some(u.clone());
                        if v.kind == AuthMethodKind::CliDeviceCode {
                            v.verification_uri = Some(u.clone());
                        }
                    });
                    if res.is_none() {
                        break;
                    }
                    break;
                }
            }
        });

        // Forward device code updates arriving after initial window.
        if mode == CliLoginMode::DeviceCode {
            let code_state = state.clone();
            let code_pid = provider_id.to_string();
            let code_sid = session_id.clone();
            tokio::spawn(async move {
                while code_rx.changed().await.is_ok() {
                    if let Some(c) = code_rx.borrow().clone() {
                        let res = code_state.auth_flows.update_view(&code_state, &code_pid, &code_sid, |v| {
                            v.user_code = Some(c);
                        });
                        if res.is_none() {
                            break;
                        }
                        break;
                    }
                }
            });
        }

        // Wait for CLI login completion in background, then verify status + models + quota!
        let bg_state = state.clone();
        let bg_pid = provider_id.to_string();
        let bg_sid = session_id;
        let bg_cfg = cfg.clone();
        tokio::spawn(async move {
            let completion = spawned.wait_with_cancel(cancel_rx).await;
            if completion.cancelled {
                return;
            }
            if completion.timed_out {
                let info = ProviderRunner::check_provider_auth(&bg_cfg).await;
                bg_state.set_provider_auth(&bg_pid, info);
                bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                    v.stage = AuthSessionStage::Expired;
                    v.error = Some("Sign-in timed out before completing in your browser.".into());
                    v.recovery_hint = Some("Click Restart to start a fresh sign-in.".into());
                });
                return;
            }

            bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                v.stage = AuthSessionStage::Verifying;
                v.title = format!("Verifying {} account & models…", bg_cfg.name);
            });
            let info = verify_cli_after_login(&bg_state, &bg_cfg).await;
            let ok = info.state == ProviderAuthState::SignedIn;
            let clean_out = star_providers::auth::strip_ansi(&completion.output)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");

            bg_state.auth_flows.update_view(&bg_state, &bg_pid, &bg_sid, |v| {
                if ok {
                    v.stage = AuthSessionStage::Completed;
                    v.title = format!("Connected to {}", bg_cfg.name);
                    v.instructions = info.detail.clone().unwrap_or_else(|| "Connected.".into());
                    v.error = None;
                    v.recovery_hint = None;
                    v.account = info.to_cli_account_view(&bg_cfg);
                } else {
                    v.stage = AuthSessionStage::Error;
                    v.error = Some(if !clean_out.is_empty() {
                        clean_out.chars().take(240).collect()
                    } else {
                        "Sign-in did not complete. Make sure you approved access in your browser.".into()
                    });
                    v.recovery_hint = Some("Click Restart to try again, or try the manual / device code option.".into());
                }
            });
        });

        return Ok(view);
    }

    Err(ApiError::bad_request(format!(
        "Authentication method '{method}' is not supported for '{}'",
        cfg.name
    )))
}

/// Re-check CLI auth status + refresh available models (`agy models`) + refresh live quota (`agy usage`)
/// and enable the provider cleanly once signed in.
async fn verify_cli_after_login(state: &AppState, cfg: &ProviderConfig) -> ProviderAuthInfo {
    let mut info = ProviderRunner::check_provider_auth(cfg).await;
    if info.state == ProviderAuthState::SignedIn {
        // Discover live models when supported (e.g. `agy models`).
        if cfg.kind == ProviderKind::AntigravityCli {
            let probe = ProviderRunner::probe_provider(cfg).await;
            if probe.ok && !probe.models.is_empty() {
                let _ = state.store.update_provider_models(&cfg.id, &probe.models);
            }
            if let Some(q) = ProviderRunner::fetch_provider_quota(cfg, info.account.clone()).await {
                if let Some(min_item) = q.items.iter().min_by_key(|i| i.remaining_percent) {
                    state.set_provider_quota(&cfg.id, min_item.remaining_percent);
                    info.quota_summary = Some(format!(
                        "{}% left ({})",
                        min_item.remaining_percent, min_item.window
                    ));
                    info.quota_reset_at = min_item.reset_at.clone();
                }
            }
        }
        // Auto-enable CLI provider once user intentionally signs in.
        if !cfg.enabled {
            if let Ok(latest) = state.store.get_provider(&cfg.id) {
                let _ = state.store.upsert_provider(&star_protocol::UpsertProviderRequest {
                    id: Some(latest.id),
                    name: latest.name,
                    kind: latest.kind,
                    enabled: true,
                    base_url: latest.base_url,
                    api_key: None,
                    command: latest.command,
                    args: latest.args,
                    headers: None,
                    models: latest.models,
                });
            }
        }
    }
    state.set_provider_auth(&cfg.id, info.clone());
    state.broadcast_providers();
    info
}

/// Complete an active manual-code authorization flow (OpenRouter PKCE manual paste OR `agy --no-browser` stdin).
pub async fn complete_manual_auth_code(
    state: &AppState,
    provider_id: &str,
    session_id: &str,
    raw_code: &str,
) -> Result<AuthFlowSessionView, ApiError> {
    let code = extract_pasted_auth_code(raw_code);
    if code.is_empty() {
        return Err(ApiError::bad_request("Please paste the authorization code."));
    }

    enum Action {
        OpenRouter {
            pkce: PkceBundle,
            account_label: Option<String>,
            method_id: String,
        },
        CliSubmit {
            submitter: LoginCodeSubmitter,
        },
    }

    let action = {
        let guard = state.auth_flows.sessions.lock().map_err(|_| ApiError::internal("auth lock"))?;
        let sess = guard
            .get(provider_id)
            .filter(|s| s.view.session_id == session_id)
            .ok_or_else(|| {
                ApiError::bad_request(
                    "This authentication session is no longer active. Click Restart to begin a fresh sign-in.",
                )
            })?;
        if is_token_expired(sess.view.expires_at.as_deref()) {
            return Err(ApiError::bad_request(
                "This authorization session has expired. Click Restart to generate a fresh link.",
            ));
        }
        match &sess.data {
            SessionKindState::OpenRouterPkce {
                pkce,
                account_label,
                method_id,
            } => Action::OpenRouter {
                pkce: pkce.clone(),
                account_label: account_label.clone(),
                method_id: method_id.clone(),
            },
            SessionKindState::Cli {
                submitter: Some(sub),
            } => Action::CliSubmit {
                submitter: sub.clone(),
            },
            _ => {
                return Err(ApiError::bad_request(
                    "This authentication flow does not accept a manual authorization code.",
                ));
            }
        }
    };

    match action {
        Action::OpenRouter {
            pkce,
            account_label,
            method_id,
        } => {
            finish_openrouter_pkce_exchange(
                state,
                provider_id,
                session_id,
                &code,
                &pkce,
                account_label,
                &method_id,
            )
            .await
        }
        Action::CliSubmit { submitter } => {
            state.auth_flows.update_view(state, provider_id, session_id, |v| {
                v.stage = AuthSessionStage::Exchanging;
                v.title = "Submitting authorization code…".into();
                v.error = None;
            });
            if let Err(err) = submitter.submit(&code).await {
                let updated = state
                    .auth_flows
                    .update_view(state, provider_id, session_id, |v| {
                        v.stage = AuthSessionStage::AwaitingCode;
                        v.error = Some(format!("{err:#}"));
                        v.recovery_hint = Some("Double-check the code or click Restart.".into());
                    })
                    .ok_or_else(|| ApiError::bad_request(format!("{err:#}")))?;
                return Ok(updated);
            }
            // Wait up to 4 seconds for CLI completion to return immediate feedback if fast.
            for _ in 0..40 {
                if let Some(v) = state.auth_flows.get_view(provider_id) {
                    if matches!(
                        v.stage,
                        AuthSessionStage::Completed
                            | AuthSessionStage::Error
                            | AuthSessionStage::Expired
                    ) {
                        return Ok(v);
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            state
                .auth_flows
                .get_view(provider_id)
                .ok_or_else(|| ApiError::internal("Session disappeared during verification"))
        }
    }
}

/// Handle automatic loopback OAuth redirect (`GET /api/auth/oauth/callback?state=...&code=...&error=...`).
pub async fn handle_oauth_callback(
    state: &AppState,
    oauth_state: Option<String>,
    code: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
) -> (bool, String, String) {
    let Some(st_tok) = oauth_state.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return (
            false,
            "Invalid OAuth callback".into(),
            "Missing OAuth state parameter. Return to Star Code and restart sign-in.".into(),
        );
    };

    let provider_id = {
        state
            .auth_flows
            .oauth_states
            .lock()
            .ok()
            .and_then(|m| m.get(st_tok).cloned())
    };
    let Some(provider_id) = provider_id else {
        return (
            false,
            "Sign-in link expired".into(),
            "This authorization callback is no longer active or already completed. You can close this tab and check Star Code.".into(),
        );
    };

    let lookup = {
        let guard = state.auth_flows.sessions.lock().ok();
        guard.and_then(|g| {
            let sess = g.get(&provider_id)?;
            if let SessionKindState::OpenRouterPkce {
                pkce,
                account_label,
                method_id,
            } = &sess.data
            {
                if pkce.state == st_tok {
                    return Some((
                        sess.view.session_id.clone(),
                        pkce.clone(),
                        account_label.clone(),
                        method_id.clone(),
                    ));
                }
            }
            None
        })
    };

    let Some((session_id, pkce, account_label, method_id)) = lookup else {
        return (
            false,
            "Session expired".into(),
            "Return to Star Code and click Restart to begin a fresh sign-in.".into(),
        );
    };

    if let Some(err) = error.filter(|s| !s.trim().is_empty()) {
        let denied = err.eq_ignore_ascii_case("access_denied");
        let msg = error_description
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if denied {
                    "You declined authorization in the browser.".into()
                } else {
                    format!("Provider returned error: {err}")
                }
            });
        state.auth_flows.update_view(state, &provider_id, &session_id, |v| {
            v.stage = if denied {
                AuthSessionStage::Denied
            } else {
                AuthSessionStage::Error
            };
            v.error = Some(msg.clone());
            v.recovery_hint = Some("Click Restart in Star Code if you'd like to connect again.".into());
        });
        return (false, "Authorization not completed".into(), msg);
    }

    let Some(auth_code) = code.filter(|s| !s.trim().is_empty()) else {
        return (
            false,
            "Missing authorization code".into(),
            "The provider redirected without a code. Return to Star Code and try again.".into(),
        );
    };

    match finish_openrouter_pkce_exchange(
        state,
        &provider_id,
        &session_id,
        &auth_code,
        &pkce,
        account_label,
        &method_id,
    )
    .await
    {
        Ok(v) if v.stage == AuthSessionStage::Completed => (
            true,
            "Connected to OpenRouter".into(),
            "Your OpenRouter account is verified and saved securely in Star Code. You can close this tab now.".into(),
        ),
        Ok(v) => (
            false,
            "Connection could not be verified".into(),
            v.error.unwrap_or_else(|| "Return to Star Code to view details.".into()),
        ),
        Err(e) => (
            false,
            "Authorization failed".into(),
            format!("Could not complete sign-in: {e:?}. Return to Star Code to retry."),
        ),
    }
}

async fn finish_openrouter_pkce_exchange(
    state: &AppState,
    provider_id: &str,
    session_id: &str,
    code: &str,
    pkce: &PkceBundle,
    account_label: Option<String>,
    method_id: &str,
) -> Result<AuthFlowSessionView, ApiError> {
    let cfg = state.store.get_provider(provider_id)?;
    state.auth_flows.update_view(state, provider_id, session_id, |v| {
        v.stage = AuthSessionStage::Exchanging;
        v.title = "Exchanging authorization code…".into();
        v.error = None;
    });

    let exchanged = match openrouter_exchange_code(
        state.runner.http_client(),
        code,
        &pkce.code_verifier,
    )
    .await
    {
        Ok(r) => r,
        Err(err) => {
            let msg = format!("{err:#}");
            let updated = state
                .auth_flows
                .update_view(state, provider_id, session_id, |v| {
                    // Keep AwaitingCode so user can retry pasting a valid code without losing session.
                    v.stage = AuthSessionStage::AwaitingCode;
                    v.title = "Authorization code rejected".into();
                    v.error = Some(msg.clone());
                    v.recovery_hint = Some(
                        "Double-check the copied code, or click Restart for a fresh authorization link.".into(),
                    );
                })
                .ok_or_else(|| ApiError::bad_request(msg))?;
            return Ok(updated);
        }
    };

    state.auth_flows.update_view(state, provider_id, session_id, |v| {
        v.stage = AuthSessionStage::Verifying;
        v.title = "Verifying OpenRouter account & models…".into();
    });

    let auth_kind = if method_id == "manual-code" {
        AuthMethodKind::ManualCode
    } else {
        AuthMethodKind::OauthPkce
    };
    let ver = verify_http_credential(
        state.runner.http_client(),
        &cfg,
        Some(&exchanged.api_key),
        &auth_kind,
    )
    .await;
    if !ver.ok {
        let updated = state
            .auth_flows
            .update_view(state, provider_id, session_id, |v| {
                v.stage = AuthSessionStage::Error;
                v.error = Some(ver.detail.clone());
                v.recovery_hint = ver.recovery_hint.clone();
            })
            .ok_or_else(|| ApiError::bad_request(ver.detail))?;
        return Ok(updated);
    }

    let secret = ProviderAccountSecret {
        api_key: Some(exchanged.api_key),
        ..Default::default()
    };
    let mut acct_view = account_view_from_verification(
        new_id(),
        provider_id.to_string(),
        method_id.to_string(),
        auth_kind,
        account_label,
        vec![],
        None,
        false,
        &ver,
    );
    if acct_view.username.is_none() {
        acct_view.username = exchanged.user_id;
    }
    let saved = state.store.upsert_provider_account(&acct_view, Some(&secret))?;

    // Merge discovered OpenRouter models and auto-enable provider.
    let models = merge_discovered_models(&cfg.models, ver.models);
    let _ = state.store.upsert_provider(&star_protocol::UpsertProviderRequest {
        id: Some(cfg.id.clone()),
        name: cfg.name.clone(),
        kind: cfg.kind.clone(),
        enabled: true,
        base_url: cfg.base_url.clone(),
        api_key: None,
        command: cfg.command.clone(),
        args: cfg.args.clone(),
        headers: None,
        models,
    });

    // Clear one-time CSRF state after successful completion.
    if let Ok(mut st) = state.auth_flows.oauth_states.lock() {
        st.remove(&pkce.state);
    }

    let final_view = state
        .auth_flows
        .update_view(state, provider_id, session_id, |v| {
            v.stage = AuthSessionStage::Completed;
            v.title = "Connected to OpenRouter".into();
            v.instructions = ver.detail;
            v.error = None;
            v.recovery_hint = None;
            v.account = Some(saved.clone());
        })
        .unwrap_or_else(|| AuthFlowSessionView {
            session_id: session_id.to_string(),
            provider_id: provider_id.to_string(),
            method_id: method_id.to_string(),
            kind: AuthMethodKind::OauthPkce,
            stage: AuthSessionStage::Completed,
            title: "Connected to OpenRouter".into(),
            instructions: "Connected.".into(),
            auth_url: None,
            user_code: None,
            verification_uri: None,
            accepts_manual_code: false,
            expires_at: None,
            poll_interval_secs: None,
            error: None,
            recovery_hint: None,
            account: Some(saved),
        });
    Ok(final_view)
}

/// Test a specific connected account (or live CLI session), refreshing verified identity,
/// quota, and model availability.
pub async fn test_provider_account(
    state: &AppState,
    provider_id: &str,
    account_id: &str,
) -> Result<(bool, String, Option<ProviderAccountView>), ApiError> {
    let cfg = state.store.get_provider(provider_id)?;

    // Synthetic CLI account (`cli-<provider_id>`).
    if account_id == format!("cli-{provider_id}") && star_providers::supports_cli_auth(&cfg.kind) {
        let info = verify_cli_after_login(state, &cfg).await;
        let ok = info.state == ProviderAuthState::SignedIn;
        let acct = info.to_cli_account_view(&cfg);
        return Ok((
            ok,
            info.detail.unwrap_or_else(|| {
                if ok {
                    "Verified CLI connection".into()
                } else {
                    "Not signed in".into()
                }
            }),
            acct,
        ));
    }

    let mut acct = state.store.get_provider_account(account_id)?;
    if acct.provider_id != provider_id {
        return Err(ApiError::bad_request("Account does not belong to this provider"));
    }
    let mut secret = state
        .store
        .get_provider_account_secret(account_id)?
        .unwrap_or_default();

    // Auto-refresh before verifying if expiring soon.
    if needs_token_refresh(acct.expires_at.as_deref(), 300)
        && secret.refresh_token.as_deref().is_some_and(|s| !s.trim().is_empty())
        && secret.token_endpoint.as_deref().is_some_and(|s| !s.trim().is_empty())
    {
        if let Ok((refreshed, new_exp)) = refresh_oauth_token(state.runner.http_client(), &secret).await {
            secret = refreshed;
            acct.expires_at = new_exp;
        }
    }

    let token = secret.access_token.as_deref().or(secret.api_key.as_deref());
    let ver = verify_http_credential(
        state.runner.http_client(),
        &cfg,
        token,
        &acct.auth_kind,
    )
    .await;

    acct.status = ver.status.clone();
    acct.status_detail = Some(ver.detail.clone());
    if ver.display_name.is_some() && acct.display_name.is_none() {
        acct.display_name = ver.display_name.clone();
    }
    if ver.email.is_some() {
        acct.email = ver.email.clone();
    }
    if ver.username.is_some() {
        acct.username = ver.username.clone();
    }
    if ver.avatar_url.is_some() {
        acct.avatar_url = ver.avatar_url.clone();
    }
    if ver.plan_label.is_some() {
        acct.plan_label = ver.plan_label.clone();
    }
    acct.quota_summary = ver.quota_summary.clone();
    acct.quota_reset_at = ver.quota_reset_at.clone();
    acct.verified_at = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let saved = state.store.upsert_provider_account(&acct, Some(&secret))?;
    if ver.ok && acct.active && !ver.models.is_empty() {
        let _ = state.store.update_provider_models(provider_id, &ver.models);
    }
    state.broadcast_providers();
    Ok((ver.ok, ver.detail, Some(saved)))
}

/// Disconnect a connected account: wipes OS Credential Manager entry, deletes metadata, or
/// runs official CLI logout for CLI-backed sessions.
pub async fn disconnect_provider_account(
    state: &AppState,
    provider_id: &str,
    account_id: &str,
) -> Result<(), ApiError> {
    let cfg = state.store.get_provider(provider_id)?;
    state.auth_flows.clear_for_provider(provider_id);
    if account_id == format!("cli-{provider_id}") && star_providers::supports_cli_auth(&cfg.kind) {
        state.cancel_provider_login(provider_id);
        let _ = ProviderRunner::logout_provider(&cfg).await;
        let info = ProviderRunner::check_provider_auth(&cfg).await;
        state.set_provider_auth(provider_id, info);
        state.broadcast_providers();
        return Ok(());
    }
    if account_id == format!("legacy-{provider_id}") {
        state.store.clear_provider_api_key(provider_id)?;
        state.broadcast_providers();
        return Ok(());
    }
    state.store.delete_provider_account(provider_id, account_id)?;
    state.broadcast_providers();
    Ok(())
}

/// Render a clean, Starsides-styled HTML page returned to the user's browser on OAuth callback.
pub fn oauth_callback_html(ok: bool, title: &str, message: &str) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let badge_bg = if ok { "rgba(48, 209, 88, 0.14)" } else { "rgba(255, 69, 58, 0.14)" };
    let badge_fg = if ok { "#30d158" } else { "#ff6961" };
    let glyph = if ok { "&#10003;" } else { "&#33;" };
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{t} — Star Code</title>
<style>
  :root {{ color-scheme: dark; }}
  body {{
    margin: 0; min-height: 100vh; display: grid; place-items: center;
    background: #040404; color: #f5f5f7;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }}
  .card {{
    width: min(420px, calc(100vw - 32px)); padding: 28px 26px;
    background: #141414; border: 1px solid rgba(255,255,255,0.09); border-radius: 18px;
    text-align: center; box-shadow: 0 24px 64px rgba(0,0,0,0.65);
  }}
  .orb {{
    width: 48px; height: 48px; margin: 0 auto 16px; border-radius: 999px;
    display: grid; place-items: center; font-size: 22px; font-weight: 600;
    background: {badge_bg}; color: {badge_fg};
  }}
  h1 {{ margin: 0 0 8px; font-size: 18px; font-weight: 600; letter-spacing: -0.01em; }}
  p {{ margin: 0 0 18px; font-size: 13.5px; line-height: 1.5; color: #a1a1a6; }}
  .foot {{ font-size: 12px; color: #6e6e73; }}
</style>
</head>
<body>
  <div class="card">
    <div class="orb">{glyph}</div>
    <h1>{t}</h1>
    <p>{m}</p>
    <div class="foot">Star Code · Local Authorization Complete</div>
  </div>
  {auto_close}
</body>
</html>"#,
        t = esc(title),
        m = esc(message),
        auto_close = if ok {
            "<script>setTimeout(() => { try { window.close(); } catch {} }, 1800);</script>"
        } else {
            ""
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_code_from_raw_code_or_full_callback_url() {
        assert_eq!(extract_pasted_auth_code("  abc_123  "), "abc_123");
        assert_eq!(
            extract_pasted_auth_code("http://127.0.0.1:7410/api/auth/oauth/callback?state=xyz&code=or_code_99"),
            "or_code_99"
        );
        assert_eq!(extract_pasted_auth_code("code=quick_tok&foo=bar"), "quick_tok");
    }
}
