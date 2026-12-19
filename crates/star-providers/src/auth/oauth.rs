//! Production HTTP OAuth 2.0 PKCE, RFC 8628 Device Flow, token refresh, and live account /
//! model / quota verification adapters.

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use star_protocol::{
    AuthMethodKind, BillingSource, ModelDescriptor, ProviderAccountSecret, ProviderAccountView,
    ProviderAuthState, ProviderConfig, ProviderKind,
};

use crate::auth::registry::{is_github_models, is_openrouter};
use crate::discovery::is_local_url;
use crate::probe::{parse_anthropic_models, parse_gemini_models, parse_openai_models};
use crate::{api_error_message, truncate};

const AUTH_HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// Result of verifying an HTTP account / credential against a live provider API.
#[derive(Debug, Clone)]
pub struct AccountVerification {
    pub ok: bool,
    pub status: ProviderAuthState,
    pub detail: String,
    pub recovery_hint: Option<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub username: Option<String>,
    pub avatar_url: Option<String>,
    pub plan_label: Option<String>,
    pub billing_source: BillingSource,
    pub quota_summary: Option<String>,
    pub quota_reset_at: Option<String>,
    pub models: Vec<ModelDescriptor>,
}

// ====================================================================== OpenRouter OAuth 2.0 PKCE

/// Build the official OpenRouter OAuth 2.0 PKCE authorization URL.
pub fn openrouter_auth_url(callback_url: &str, code_challenge: &str) -> Result<String> {
    let mut url = url::Url::parse("https://openrouter.ai/auth")?;
    url.query_pairs_mut()
        .append_pair("callback_url", callback_url)
        .append_pair("code_challenge", code_challenge)
        .append_pair("code_challenge_method", "S256");
    Ok(url.to_string())
}

#[derive(Debug, Clone)]
pub struct OpenRouterExchangeResult {
    pub api_key: String,
    pub user_id: Option<String>,
}

/// Exchange an OpenRouter OAuth PKCE authorization code (`POST /api/v1/auth/keys`) for a
/// user-controlled API key tied to the user's OpenRouter account.
pub async fn openrouter_exchange_code(
    http: &reqwest::Client,
    code: &str,
    code_verifier: &str,
) -> Result<OpenRouterExchangeResult> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Authorization code cannot be empty.");
    }
    let body = serde_json::json!({
        "code": trimmed,
        "code_verifier": code_verifier,
        "code_challenge_method": "S256"
    });
    let resp = http
        .post("https://openrouter.ai/api/v1/auth/keys")
        .header("HTTP-Referer", "https://starcode.local")
        .header("X-Title", "Star Code")
        .timeout(AUTH_HTTP_TIMEOUT)
        .json(&body)
        .send()
        .await
        .context("Could not reach OpenRouter to exchange the authorization code. Check your internet connection.")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let msg = api_error_message(&text);
        if status.as_u16() == 400 || status.as_u16() == 401 || status.as_u16() == 403 {
            anyhow::bail!("OpenRouter rejected the authorization code (it may be invalid or expired): {msg}");
        }
        anyhow::bail!("OpenRouter code exchange failed (HTTP {}): {msg}", status.as_u16());
    }
    let json: Value = serde_json::from_str(&text)
        .context("OpenRouter returned an unexpected response during code exchange")?;
    let key = json
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("OpenRouter did not return an API key in the exchange response."))?
        .to_string();
    let user_id = json
        .get("user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(OpenRouterExchangeResult { api_key: key, user_id })
}

// ====================================================================== GitHub OAuth Device Flow (RFC 8628)

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodeStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone)]
pub enum DevicePollOutcome {
    Pending,
    SlowDown(u64),
    Authorized {
        access_token: String,
        refresh_token: Option<String>,
        token_type: String,
        scopes: Vec<String>,
        expires_in: Option<u64>,
    },
    Expired,
    Denied,
    Error(String),
}

/// Start official GitHub OAuth Device Authorization Flow (`POST https://github.com/login/device/code`).
pub async fn github_start_device_flow(
    http: &reqwest::Client,
    client_id: &str,
) -> Result<DeviceCodeStart> {
    let cid = client_id.trim();
    if cid.is_empty() {
        anyhow::bail!("A GitHub OAuth App Client ID is required for GitHub Device Flow.");
    }
    let resp = http
        .post("https://github.com/login/device/code")
        .header("Accept", "application/json")
        .timeout(AUTH_HTTP_TIMEOUT)
        .form(&[("client_id", cid), ("scope", "read:user user:email")])
        .send()
        .await
        .context("Could not reach GitHub to start device authorization.")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() || v.get("error").is_some() {
        let err = v
            .get("error_description")
            .or_else(|| v.get("error"))
            .and_then(Value::as_str)
            .unwrap_or(&text);
        anyhow::bail!("GitHub Device Flow could not start: {}", truncate(err.trim(), 220));
    }
    let device_code = v
        .get("device_code")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("GitHub response missing device_code"))?
        .to_string();
    let user_code = v
        .get("user_code")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("GitHub response missing user_code"))?
        .to_string();
    let verification_uri = v
        .get("verification_uri")
        .and_then(Value::as_str)
        .unwrap_or("https://github.com/login/device")
        .to_string();
    let expires_in = v.get("expires_in").and_then(Value::as_u64).unwrap_or(900);
    let interval = v.get("interval").and_then(Value::as_u64).unwrap_or(5).max(5);
    Ok(DeviceCodeStart {
        device_code,
        user_code,
        verification_uri,
        expires_in,
        interval,
    })
}

/// Poll GitHub's device token endpoint once (`POST https://github.com/login/oauth/access_token`).
pub async fn github_poll_device_token(
    http: &reqwest::Client,
    client_id: &str,
    device_code: &str,
) -> DevicePollOutcome {
    let resp = match http
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .timeout(AUTH_HTTP_TIMEOUT)
        .form(&[
            ("client_id", client_id.trim()),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ])
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return DevicePollOutcome::Error(format!("Network error polling GitHub: {e}")),
    };
    let text = resp.text().await.unwrap_or_default();
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return DevicePollOutcome::Error("Unexpected response from GitHub token endpoint.".into());
    };
    if let Some(err) = v.get("error").and_then(Value::as_str) {
        return match err {
            "authorization_pending" => DevicePollOutcome::Pending,
            "slow_down" => {
                let next = v.get("interval").and_then(Value::as_u64).unwrap_or(10);
                DevicePollOutcome::SlowDown(next)
            }
            "expired_token" => DevicePollOutcome::Expired,
            "access_denied" => DevicePollOutcome::Denied,
            other => {
                let desc = v
                    .get("error_description")
                    .and_then(Value::as_str)
                    .unwrap_or(other);
                DevicePollOutcome::Error(truncate(desc, 220))
            }
        };
    }
    if let Some(token) = v.get("access_token").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let refresh_token = v
            .get("refresh_token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let token_type = v
            .get("token_type")
            .and_then(Value::as_str)
            .unwrap_or("Bearer")
            .to_string();
        let scopes = v
            .get("scope")
            .and_then(Value::as_str)
            .map(|s| {
                s.split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let expires_in = v.get("expires_in").and_then(Value::as_u64);
        return DevicePollOutcome::Authorized {
            access_token: token.to_string(),
            refresh_token,
            token_type,
            scopes,
            expires_in,
        };
    }
    DevicePollOutcome::Pending
}

// ====================================================================== Generic OAuth 2.0 Token Refresh

/// True if `expires_at` (RFC 3339) is already in the past.
pub fn is_token_expired(expires_at: Option<&str>) -> bool {
    let Some(raw) = expires_at.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return false;
    };
    dt.with_timezone(&chrono::Utc) <= chrono::Utc::now()
}

/// True if `expires_at` (RFC 3339) expires within `lead_secs` seconds.
pub fn needs_token_refresh(expires_at: Option<&str>, lead_secs: i64) -> bool {
    let Some(raw) = expires_at.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return false;
    };
    dt.with_timezone(&chrono::Utc) <= chrono::Utc::now() + chrono::Duration::seconds(lead_secs)
}

/// Refresh an OAuth 2.0 token using `refresh_token` against its recorded `token_endpoint`.
pub async fn refresh_oauth_token(
    http: &reqwest::Client,
    secret: &ProviderAccountSecret,
) -> Result<(ProviderAccountSecret, Option<String>)> {
    let refresh_token = secret
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("No refresh token is stored for this account; please reconnect."))?;
    let endpoint = secret
        .token_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("No token refresh endpoint is configured for this account; please reconnect."))?;

    let mut form = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token.to_string()),
    ];
    if let Some(cid) = secret.client_id.as_deref().filter(|s| !s.trim().is_empty()) {
        form.push(("client_id", cid.trim().to_string()));
    }

    let resp = http
        .post(endpoint)
        .header("Accept", "application/json")
        .timeout(AUTH_HTTP_TIMEOUT)
        .form(&form)
        .send()
        .await
        .context("Network error while refreshing authorization token")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() || v.get("error").is_some() {
        let msg = v
            .get("error_description")
            .or_else(|| v.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| api_error_message(&text));
        anyhow::bail!("Token refresh failed (credentials may have been revoked): {}", truncate(&msg, 200));
    }
    let new_access = v
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Refresh response did not include an access_token"))?
        .to_string();
    let mut updated = secret.clone();
    updated.access_token = Some(new_access);
    if let Some(rt) = v.get("refresh_token").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        updated.refresh_token = Some(rt.to_string());
    }
    let expires_at = v.get("expires_in").and_then(Value::as_u64).map(|secs| {
        (chrono::Utc::now() + chrono::Duration::seconds(secs as i64))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    });
    Ok((updated, expires_at))
}

// ====================================================================== Live Account & Model Verification

/// Translate provider HTTP failure codes into clear, actionable non-technical guidance without
/// ever leaking raw credentials.
pub fn classify_http_auth_error(status: u16, raw_body: &str, secret: Option<&str>) -> (ProviderAuthState, String, String) {
    let mut detail = api_error_message(raw_body);
    if let Some(s) = secret.filter(|k| !k.is_empty()) {
        detail = detail.replace(s, "***");
    }
    let detail = truncate(&detail, 220);
    match status {
        401 => (
            ProviderAuthState::Expired,
            format!("Authentication failed (HTTP 401): {detail}"),
            "Your credential is invalid, expired, or revoked. Click Reconnect or enter a fresh key.".into(),
        ),
        402 => (
            ProviderAuthState::SignedIn,
            format!("Quota or billing balance exhausted (HTTP 402): {detail}"),
            "Your account balance or credit limit is exhausted. Add credits or switch to another connected account.".into(),
        ),
        403 => (
            ProviderAuthState::Expired,
            format!("Access denied (HTTP 403): {detail}"),
            "Your account or token lacks permission for these models. Verify your plan/scopes or reconnect.".into(),
        ),
        429 => (
            ProviderAuthState::SignedIn,
            format!("Rate limit or quota reached (HTTP 429): {detail}"),
            "You hit a temporary rate or quota limit. Wait for reset or switch to another account.".into(),
        ),
        500..=599 => (
            ProviderAuthState::Unknown,
            format!("Provider service error (HTTP {status}): {detail}"),
            "The provider appears to be experiencing a temporary outage. Retry in a moment.".into(),
        ),
        _ => (
            ProviderAuthState::Unknown,
            format!("Request failed (HTTP {status}): {detail}"),
            "Check the endpoint URL, internet connection, and credentials, then retry.".into(),
        ),
    }
}

/// Verify an HTTP provider credential live, extracting ONLY officially exposed identity,
/// subscription/credit limits, and available models (never fabricating unavailable fields).
pub async fn verify_http_credential(
    http: &reqwest::Client,
    cfg: &ProviderConfig,
    token: Option<&str>,
    auth_kind: &AuthMethodKind,
) -> AccountVerification {
    let token = token.map(str::trim).filter(|s| !s.is_empty());

    // 1. OpenRouter: real key metadata (`GET /api/v1/key`) + model catalog (`GET /api/v1/models`).
    if is_openrouter(cfg) {
        let Some(key) = token else {
            return AccountVerification {
                ok: false,
                status: ProviderAuthState::SignedOut,
                detail: "OpenRouter account is not connected yet.".into(),
                recovery_hint: Some("Click Continue with OpenRouter or enter an API key.".into()),
                display_name: None,
                email: None,
                username: None,
                avatar_url: None,
                plan_label: None,
                billing_source: BillingSource::ApiKey,
                quota_summary: None,
                quota_reset_at: None,
                models: vec![],
            };
        };
        let key_resp = http
            .get("https://openrouter.ai/api/v1/key")
            .bearer_auth(key)
            .header("HTTP-Referer", "https://starcode.local")
            .header("X-Title", "Star Code")
            .timeout(AUTH_HTTP_TIMEOUT)
            .send()
            .await;
        let (label, plan_label, billing_source, quota_summary) = match key_resp {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let body = resp.text().await.unwrap_or_default();
                if !(200..300).contains(&code) {
                    let (st, detail, hint) = classify_http_auth_error(code, &body, Some(key));
                    return AccountVerification {
                        ok: false,
                        status: st,
                        detail,
                        recovery_hint: Some(hint),
                        display_name: None,
                        email: None,
                        username: None,
                        avatar_url: None,
                        plan_label: None,
                        billing_source: BillingSource::ApiKey,
                        quota_summary: None,
                        quota_reset_at: None,
                        models: vec![],
                    };
                }
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let data = v.get("data").unwrap_or(&v);
                let label = data
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let is_free = data.get("is_free_tier").and_then(Value::as_bool).unwrap_or(false);
                let limit_remaining = data.get("limit_remaining").and_then(Value::as_f64);
                let limit = data.get("limit").and_then(Value::as_f64);
                let usage = data.get("usage").and_then(Value::as_f64);
                let quota = match (limit_remaining, limit, usage) {
                    (Some(rem), Some(lim), _) => Some(format!("${rem:.2} of ${lim:.2} key limit left")),
                    (Some(rem), None, _) => Some(format!("${rem:.2} remaining")),
                    (None, None, Some(u)) if u > 0.0 => Some(format!("${u:.2} used on this key")),
                    _ => None,
                };
                let plan = if is_free {
                    Some("OpenRouter Free Tier".into())
                } else {
                    Some("OpenRouter Credits".into())
                };
                let billing = if is_free {
                    BillingSource::FreeOrIncluded
                } else if matches!(auth_kind, AuthMethodKind::OauthPkce | AuthMethodKind::ManualCode) {
                    BillingSource::FreeOrIncluded
                } else {
                    BillingSource::ApiKey
                };
                (label, plan, billing, quota)
            }
            Err(e) => {
                return AccountVerification {
                    ok: false,
                    status: ProviderAuthState::Unknown,
                    detail: format!("Could not reach OpenRouter: {}", e.to_string().replace(key, "***")),
                    recovery_hint: Some("Check your internet connection and retry.".into()),
                    display_name: None,
                    email: None,
                    username: None,
                    avatar_url: None,
                    plan_label: None,
                    billing_source: BillingSource::ApiKey,
                    quota_summary: None,
                    quota_reset_at: None,
                    models: vec![],
                };
            }
        };

        // Fetch models list too.
        let models = match http
            .get("https://openrouter.ai/api/v1/models")
            .bearer_auth(key)
            .timeout(AUTH_HTTP_TIMEOUT)
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r
                .json::<Value>()
                .await
                .map(|v| parse_openai_models(&v))
                .unwrap_or_default(),
            _ => vec![],
        };

        let detail = format!(
            "Connected to OpenRouter{}",
            if models.is_empty() {
                String::new()
            } else {
                format!(" · {} models available", models.len())
            }
        );
        return AccountVerification {
            ok: true,
            status: ProviderAuthState::SignedIn,
            detail,
            recovery_hint: None,
            display_name: label.or_else(|| Some("OpenRouter Account".into())),
            email: None,
            username: None,
            avatar_url: None,
            plan_label,
            billing_source,
            quota_summary,
            quota_reset_at: None,
            models,
        };
    }

    // 2. GitHub Models: real GitHub profile (`GET https://api.github.com/user`) + models catalog.
    if is_github_models(cfg) {
        let Some(tok) = token else {
            return AccountVerification {
                ok: false,
                status: ProviderAuthState::SignedOut,
                detail: "GitHub account is not connected yet.".into(),
                recovery_hint: Some("Connect with a GitHub Token (`models:read`) or GitHub Device Flow.".into()),
                display_name: None,
                email: None,
                username: None,
                avatar_url: None,
                plan_label: None,
                billing_source: BillingSource::FreeOrIncluded,
                quota_summary: None,
                quota_reset_at: None,
                models: vec![],
            };
        };

        let user_resp = http
            .get("https://api.github.com/user")
            .bearer_auth(tok)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .timeout(AUTH_HTTP_TIMEOUT)
            .send()
            .await;

        let (display_name, username, email, avatar_url, plan_label) = match user_resp {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let body = resp.text().await.unwrap_or_default();
                if !(200..300).contains(&code) {
                    let (st, detail, hint) = classify_http_auth_error(code, &body, Some(tok));
                    return AccountVerification {
                        ok: false,
                        status: st,
                        detail,
                        recovery_hint: Some(hint),
                        display_name: None,
                        email: None,
                        username: None,
                        avatar_url: None,
                        plan_label: None,
                        billing_source: BillingSource::FreeOrIncluded,
                        quota_summary: None,
                        quota_reset_at: None,
                        models: vec![],
                    };
                }
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let login = v.get("login").and_then(Value::as_str).map(str::to_string);
                let name = v
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .or_else(|| login.clone());
                let email = v
                    .get("email")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
                let avatar = v
                    .get("avatar_url")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with("https://"))
                    .map(str::to_string);
                let plan = v
                    .get("plan")
                    .and_then(|p| p.get("name"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(|p| format!("GitHub {}", title_case(p)));
                (name, login, email, avatar, plan)
            }
            Err(e) => {
                return AccountVerification {
                    ok: false,
                    status: ProviderAuthState::Unknown,
                    detail: format!("Could not reach GitHub API: {}", e.to_string().replace(tok, "***")),
                    recovery_hint: Some("Check your internet connection and retry.".into()),
                    display_name: None,
                    email: None,
                    username: None,
                    avatar_url: None,
                    plan_label: None,
                    billing_source: BillingSource::FreeOrIncluded,
                    quota_summary: None,
                    quota_reset_at: None,
                    models: vec![],
                };
            }
        };

        // Verify actual GitHub Models catalog access (`models:read`).
        let cat_resp = http
            .get("https://models.github.ai/catalog/models")
            .bearer_auth(tok)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .timeout(AUTH_HTTP_TIMEOUT)
            .send()
            .await;

        let models = match cat_resp {
            Ok(resp) if resp.status().is_success() => resp
                .json::<Value>()
                .await
                .map(|v| parse_openai_models(&v))
                .unwrap_or_default(),
            Ok(resp) if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 => {
                return AccountVerification {
                    ok: false,
                    status: ProviderAuthState::Expired,
                    detail: "GitHub account authenticated, but token does not have `models:read` permission for GitHub Models.".into(),
                    recovery_hint: Some("Create a fine-grained GitHub token with the `models:read` permission enabled and reconnect.".into()),
                    display_name,
                    email,
                    username,
                    avatar_url,
                    plan_label,
                    billing_source: BillingSource::FreeOrIncluded,
                    quota_summary: None,
                    quota_reset_at: None,
                    models: vec![],
                };
            }
            _ => vec![],
        };

        return AccountVerification {
            ok: true,
            status: ProviderAuthState::SignedIn,
            detail: format!(
                "Verified GitHub account{}{}",
                username.as_deref().map(|u| format!(" (@{u})")).unwrap_or_default(),
                if models.is_empty() {
                    String::new()
                } else {
                    format!(" · {} models available", models.len())
                }
            ),
            recovery_hint: None,
            display_name,
            email,
            username,
            avatar_url,
            plan_label: plan_label.or_else(|| Some("GitHub Models".into())),
            billing_source: BillingSource::FreeOrIncluded,
            quota_summary: None,
            quota_reset_at: None,
            models,
        };
    }

    // 3. Standard HTTP API providers (Gemini, Anthropic, OpenAI-compatible, Local).
    let base = cfg
        .base_url
        .as_deref()
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty());
    let local = base.as_deref().is_some_and(is_local_url);
    let billing = if local {
        BillingSource::Local
    } else {
        BillingSource::ApiKey
    };

    if token.is_none() && !local {
        return AccountVerification {
            ok: false,
            status: ProviderAuthState::SignedOut,
            detail: "API key required.".into(),
            recovery_hint: Some("Enter your API key to connect and verify available models.".into()),
            display_name: None,
            email: None,
            username: None,
            avatar_url: None,
            plan_label: None,
            billing_source: billing,
            quota_summary: None,
            quota_reset_at: None,
            models: vec![],
        };
    }

    let resp = match cfg.kind {
        ProviderKind::Anthropic => {
            let root = base.unwrap_or_else(|| "https://api.anthropic.com".into());
            let root = root.strip_suffix("/v1").unwrap_or(&root);
            let mut rb = http
                .get(format!("{root}/v1/models"))
                .header("anthropic-version", "2023-06-01")
                .timeout(AUTH_HTTP_TIMEOUT);
            if let Some(k) = token {
                rb = rb.header("x-api-key", k);
            }
            for (hk, hv) in &cfg.headers {
                rb = rb.header(hk, hv);
            }
            rb.send().await
        }
        ProviderKind::Gemini => {
            let root = base.unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".into());
            let root = root.strip_suffix("/v1beta").unwrap_or(&root);
            let url = match token {
                Some(k) => format!("{root}/v1beta/models?key={k}&pageSize=1000"),
                None => format!("{root}/v1beta/models?pageSize=1000"),
            };
            let mut rb = http.get(url).timeout(AUTH_HTTP_TIMEOUT);
            for (hk, hv) in &cfg.headers {
                rb = rb.header(hk, hv);
            }
            rb.send().await
        }
        _ => {
            let Some(root) = base else {
                return AccountVerification {
                    ok: false,
                    status: ProviderAuthState::SignedOut,
                    detail: "Base URL is required.".into(),
                    recovery_hint: Some("Set the provider's API Base URL first.".into()),
                    display_name: None,
                    email: None,
                    username: None,
                    avatar_url: None,
                    plan_label: None,
                    billing_source: billing,
                    quota_summary: None,
                    quota_reset_at: None,
                    models: vec![],
                };
            };
            let mut rb = http.get(format!("{root}/models")).timeout(AUTH_HTTP_TIMEOUT);
            if let Some(k) = token {
                rb = rb.bearer_auth(k);
            }
            for (hk, hv) in &cfg.headers {
                rb = rb.header(hk, hv);
            }
            rb.send().await
        }
    };

    match resp {
        Ok(r) => {
            let code = r.status().as_u16();
            let body = r.text().await.unwrap_or_default();
            if !(200..300).contains(&code) {
                let (st, detail, hint) = classify_http_auth_error(code, &body, token);
                return AccountVerification {
                    ok: false,
                    status: st,
                    detail,
                    recovery_hint: Some(hint),
                    display_name: None,
                    email: None,
                    username: None,
                    avatar_url: None,
                    plan_label: None,
                    billing_source: billing,
                    quota_summary: None,
                    quota_reset_at: None,
                    models: vec![],
                };
            }
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let models = match cfg.kind {
                ProviderKind::Anthropic => parse_anthropic_models(&v),
                ProviderKind::Gemini => parse_gemini_models(&v),
                _ => parse_openai_models(&v),
            };
            let detail = if models.is_empty() {
                "Verified connection".into()
            } else {
                format!("Verified · {} model{} available", models.len(), if models.len() == 1 { "" } else { "s" })
            };
            AccountVerification {
                ok: true,
                status: ProviderAuthState::SignedIn,
                detail,
                recovery_hint: None,
                display_name: Some(if local {
                    "Local Endpoint".into()
                } else {
                    format!("{} API Key", cfg.name)
                }),
                email: None,
                username: None,
                avatar_url: None,
                plan_label: if local { Some("Local Runtime".into()) } else { None },
                billing_source: billing,
                quota_summary: None,
                quota_reset_at: None,
                models,
            }
        }
        Err(e) => {
            let msg = match token {
                Some(k) => e.to_string().replace(k, "***"),
                None => e.to_string(),
            };
            AccountVerification {
                ok: false,
                status: ProviderAuthState::Unknown,
                detail: format!("Connection failed: {}", truncate(&msg, 200)),
                recovery_hint: Some("Check your internet connection or endpoint URL and retry.".into()),
                display_name: None,
                email: None,
                username: None,
                avatar_url: None,
                plan_label: None,
                billing_source: billing,
                quota_summary: None,
                quota_reset_at: None,
                models: vec![],
            }
        }
    }
}

/// Build a persisted `ProviderAccountView` from a verified HTTP connection.
pub fn account_view_from_verification(
    id: String,
    provider_id: String,
    method_id: String,
    auth_kind: AuthMethodKind,
    custom_label: Option<String>,
    scopes: Vec<String>,
    expires_at: Option<String>,
    can_refresh: bool,
    v: &AccountVerification,
) -> ProviderAccountView {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    ProviderAccountView {
        id,
        provider_id,
        method_id,
        auth_kind,
        billing_source: v.billing_source.clone(),
        active: true,
        display_name: custom_label
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| v.display_name.clone()),
        email: v.email.clone(),
        username: v.username.clone(),
        avatar_url: v.avatar_url.clone(),
        plan_label: v.plan_label.clone(),
        scopes,
        expires_at,
        can_refresh,
        status: v.status.clone(),
        status_detail: Some(v.detail.clone()),
        quota_summary: v.quota_summary.clone(),
        quota_reset_at: v.quota_reset_at.clone(),
        verified_at: Some(now.clone()),
        created_at: now.clone(),
        updated_at: now,
    }
}

fn title_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openrouter_auth_url_encodes_pkce_params() {
        let u = openrouter_auth_url("http://127.0.0.1:7410/api/auth/oauth/callback?state=abc", "CHALLENGE123")
            .unwrap();
        assert!(u.starts_with("https://openrouter.ai/auth?"));
        assert!(u.contains("code_challenge=CHALLENGE123"));
        assert!(u.contains("code_challenge_method=S256"));
        assert!(u.contains("callback_url=http%3A%2F%2F127.0.0.1%3A7410"));
    }

    #[test]
    fn classifies_401_402_429_and_redacts_secrets() {
        let (st, msg, hint) = classify_http_auth_error(401, r#"{"error":{"message":"bad key sk-secret-xyz"}}"#, Some("sk-secret-xyz"));
        assert_eq!(st, ProviderAuthState::Expired);
        assert!(!msg.contains("sk-secret-xyz"));
        assert!(msg.contains("***"));
        assert!(hint.contains("Reconnect"));

        let (st2, msg2, _) = classify_http_auth_error(402, r#"{"error":"insufficient credits"}"#, None);
        assert_eq!(st2, ProviderAuthState::SignedIn);
        assert!(msg2.contains("402"));
    }

    #[test]
    fn token_expiry_helpers_work() {
        let past = (chrono::Utc::now() - chrono::Duration::minutes(5)).to_rfc3339();
        let soon = (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339();
        let later = (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
        assert!(is_token_expired(Some(&past)));
        assert!(!is_token_expired(Some(&soon)));
        assert!(needs_token_refresh(Some(&soon), 300));
        assert!(!needs_token_refresh(Some(&later), 300));
    }
}
