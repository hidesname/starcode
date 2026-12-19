//! Declarative provider authentication registry: defines each provider's officially
//! supported authentication methods, billing sources, companion subscription CLI bridges,
//! and transparent policy limitations.

use star_protocol::{
    AuthMethodDescriptor, AuthMethodKind, BillingSource, ProviderAccountView, ProviderAuthState,
    ProviderConfig, ProviderKind,
};

use crate::auth::ProviderAuthInfo;
use crate::discovery::{default_command, find_executable, is_local_url};

pub fn is_openrouter(cfg: &ProviderConfig) -> bool {
    cfg.kind == ProviderKind::OpenaiCompatible
        && (cfg.id == "openrouter"
            || cfg.base_url.as_deref().is_some_and(|u| u.to_ascii_lowercase().contains("openrouter.ai")))
}

pub fn is_github_models(cfg: &ProviderConfig) -> bool {
    cfg.kind == ProviderKind::OpenaiCompatible
        && (cfg.id == "github-models"
            || cfg
                .base_url
                .as_deref()
                .is_some_and(|u| {
                    let l = u.to_ascii_lowercase();
                    l.contains("models.github.ai") || l.contains("models.inference.ai.azure.com")
                }))
}

pub fn is_openai_api(cfg: &ProviderConfig) -> bool {
    cfg.kind == ProviderKind::OpenaiCompatible
        && cfg
            .base_url
            .as_deref()
            .is_some_and(|u| u.to_ascii_lowercase().contains("api.openai.com"))
}

pub fn is_copilot_acp(cfg: &ProviderConfig) -> bool {
    cfg.kind == ProviderKind::AcpStdio
        && cfg
            .command
            .as_deref()
            .is_some_and(|c| c.to_ascii_lowercase().contains("copilot"))
}

fn cli_installed(cfg: &ProviderConfig) -> bool {
    let cmd = cfg
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .or_else(|| default_command(&cfg.kind));
    cmd.and_then(find_executable).is_some()
}

fn find_companion_id(all: &[ProviderConfig], kind: ProviderKind) -> Option<String> {
    all.iter().find(|p| p.kind == kind).map(|p| p.id.clone())
}

/// Declare every officially supported authentication method for `cfg`.
pub fn provider_auth_methods(
    cfg: &ProviderConfig,
    all_providers: &[ProviderConfig],
) -> Vec<AuthMethodDescriptor> {
    match cfg.kind {
        ProviderKind::AntigravityCli => {
            let installed = cli_installed(cfg);
            let reason = if installed {
                None
            } else {
                Some("Install the official Google Antigravity CLI (`agy`) first.".into())
            };
            vec![
                AuthMethodDescriptor {
                    id: "cli-oauth".into(),
                    kind: AuthMethodKind::CliOauth,
                    label: "Continue with Google".into(),
                    description: "Open your browser to sign in with Google AI Pro, Ultra, or Workspace — uses your subscription directly.".into(),
                    billing_source: BillingSource::Subscription,
                    recommended: true,
                    available: installed,
                    unavailable_reason: reason.clone(),
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
                AuthMethodDescriptor {
                    id: "cli-manual-code".into(),
                    kind: AuthMethodKind::CliManualCode,
                    label: "Manual authorization code".into(),
                    description: "Copy the official Google sign-in link and paste the authorization code back into Star Code.".into(),
                    billing_source: BillingSource::Subscription,
                    recommended: false,
                    available: installed,
                    unavailable_reason: reason,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::ClaudeCli => {
            let installed = cli_installed(cfg);
            let reason = if installed {
                None
            } else {
                Some("Install the official Claude Code CLI (`claude`) first.".into())
            };
            vec![
                AuthMethodDescriptor {
                    id: "cli-oauth".into(),
                    kind: AuthMethodKind::CliOauth,
                    label: "Continue with Claude".into(),
                    description: "Sign in with your Claude Pro or Max subscription via Claude Code — no pay-as-you-go API charges.".into(),
                    billing_source: BillingSource::Subscription,
                    recommended: true,
                    available: installed,
                    unavailable_reason: reason.clone(),
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
                AuthMethodDescriptor {
                    id: "cli-console".into(),
                    kind: AuthMethodKind::CliOauth,
                    label: "Anthropic Console account".into(),
                    description: "Sign in with an Anthropic Console developer account (API usage billing).".into(),
                    billing_source: BillingSource::ApiKey,
                    recommended: false,
                    available: installed,
                    unavailable_reason: reason,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::CodexCli => {
            let installed = cli_installed(cfg);
            let reason = if installed {
                None
            } else {
                Some("Install the official OpenAI Codex CLI (`codex`) first.".into())
            };
            vec![
                AuthMethodDescriptor {
                    id: "cli-oauth".into(),
                    kind: AuthMethodKind::CliOauth,
                    label: "Continue with ChatGPT".into(),
                    description: "Sign in with your ChatGPT Plus, Pro, or Team subscription in your browser.".into(),
                    billing_source: BillingSource::Subscription,
                    recommended: true,
                    available: installed,
                    unavailable_reason: reason.clone(),
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
                AuthMethodDescriptor {
                    id: "cli-device-code".into(),
                    kind: AuthMethodKind::CliDeviceCode,
                    label: "Sign in with device code".into(),
                    description: "Use OpenAI's official device authorization code if automatic browser redirect is unavailable.".into(),
                    billing_source: BillingSource::Subscription,
                    recommended: false,
                    available: installed,
                    unavailable_reason: reason,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::OpencodeCli => {
            let installed = cli_installed(cfg);
            let reason = if installed {
                None
            } else {
                Some("Install the OpenCode CLI (`opencode`) first.".into())
            };
            vec![AuthMethodDescriptor {
                id: "cli-status".into(),
                kind: AuthMethodKind::CliOauth,
                label: "Verify OpenCode integrations".into(),
                description: "Reads active accounts connected inside OpenCode (including OpenCode Console and supported OAuth plans).".into(),
                billing_source: BillingSource::Subscription,
                recommended: true,
                available: installed,
                unavailable_reason: reason,
                requires_client_id: false,
                redirect_provider_id: None,
            }]
        }
        ProviderKind::Gemini => {
            let mut methods = Vec::new();
            let agy_id = find_companion_id(all_providers, ProviderKind::AntigravityCli);
            let agy_installed = find_executable("agy").is_some();
            methods.push(AuthMethodDescriptor {
                id: "google-subscription-bridge".into(),
                kind: AuthMethodKind::CliOauth,
                label: "Continue with Google (AI Pro / Ultra)".into(),
                description: "Use your existing Google AI Pro or Ultra subscription via Google Antigravity CLI without buying Gemini API credits.".into(),
                billing_source: BillingSource::Subscription,
                recommended: agy_installed,
                available: agy_installed,
                unavailable_reason: if agy_installed {
                    None
                } else {
                    Some("Install Google Antigravity CLI (`agy`) to connect a Google AI Pro/Ultra subscription.".into())
                },
                requires_client_id: false,
                redirect_provider_id: agy_id.or_else(|| Some("antigravity-cli".into())),
            });
            methods.push(AuthMethodDescriptor {
                id: "api-key".into(),
                kind: AuthMethodKind::ApiKey,
                label: "Connect with Gemini API Key".into(),
                description: "Use a Google AI Studio API key (free tier or pay-as-you-go API billing).".into(),
                billing_source: BillingSource::ApiKey,
                recommended: !agy_installed,
                available: true,
                unavailable_reason: None,
                requires_client_id: false,
                redirect_provider_id: None,
            });
            methods
        }
        ProviderKind::Anthropic => {
            let claude_id = find_companion_id(all_providers, ProviderKind::ClaudeCli);
            let claude_installed = find_executable("claude").is_some();
            vec![
                AuthMethodDescriptor {
                    id: "claude-subscription-bridge".into(),
                    kind: AuthMethodKind::CliOauth,
                    label: "Continue with Claude (Pro / Max)".into(),
                    description: "Use your Claude Pro or Max subscription via the official Claude Code CLI — no API billing.".into(),
                    billing_source: BillingSource::Subscription,
                    recommended: claude_installed,
                    available: claude_installed,
                    unavailable_reason: if claude_installed {
                        None
                    } else {
                        Some("Install Claude Code CLI (`claude`) to use your Claude Pro/Max subscription.".into())
                    },
                    requires_client_id: false,
                    redirect_provider_id: claude_id.or_else(|| Some("claude-cli".into())),
                },
                AuthMethodDescriptor {
                    id: "api-key".into(),
                    kind: AuthMethodKind::ApiKey,
                    label: "Connect with Anthropic API Key".into(),
                    description: "Use an Anthropic Console API key (pay-as-you-go API billing).".into(),
                    billing_source: BillingSource::ApiKey,
                    recommended: !claude_installed,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::OpenaiCompatible if is_openrouter(cfg) => {
            vec![
                AuthMethodDescriptor {
                    id: "oauth-pkce".into(),
                    kind: AuthMethodKind::OauthPkce,
                    label: "Continue with OpenRouter".into(),
                    description: "Official OAuth 2.0 PKCE sign-in in your browser — connects automatically using your OpenRouter account credits or free models.".into(),
                    billing_source: BillingSource::FreeOrIncluded,
                    recommended: true,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
                AuthMethodDescriptor {
                    id: "manual-code".into(),
                    kind: AuthMethodKind::ManualCode,
                    label: "Manual authorization code".into(),
                    description: "Open OpenRouter's OAuth page and paste the authorization code into Star Code if automatic redirect is blocked.".into(),
                    billing_source: BillingSource::FreeOrIncluded,
                    recommended: false,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
                AuthMethodDescriptor {
                    id: "api-key".into(),
                    kind: AuthMethodKind::ApiKey,
                    label: "Connect with API Key".into(),
                    description: "Paste an existing OpenRouter API key (stored in OS credential storage).".into(),
                    billing_source: BillingSource::ApiKey,
                    recommended: false,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::OpenaiCompatible if is_github_models(cfg) => {
            vec![
                AuthMethodDescriptor {
                    id: "api-key".into(),
                    kind: AuthMethodKind::ApiKey,
                    label: "Connect with GitHub Token".into(),
                    description: "Use a GitHub Personal Access Token with `models:read` permission (included with GitHub Free, Pro, and Copilot plans).".into(),
                    billing_source: BillingSource::FreeOrIncluded,
                    recommended: true,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
                AuthMethodDescriptor {
                    id: "device-code".into(),
                    kind: AuthMethodKind::DeviceCode,
                    label: "Sign in with GitHub Device Flow".into(),
                    description: "Official RFC 8628 GitHub Device Authorization using your GitHub OAuth App Client ID.".into(),
                    billing_source: BillingSource::FreeOrIncluded,
                    recommended: false,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: true,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::OpenaiCompatible if is_openai_api(cfg) => {
            let codex_id = find_companion_id(all_providers, ProviderKind::CodexCli);
            let codex_installed = find_executable("codex").is_some();
            vec![
                AuthMethodDescriptor {
                    id: "chatgpt-subscription-bridge".into(),
                    kind: AuthMethodKind::CliOauth,
                    label: "Continue with ChatGPT (Plus / Pro)".into(),
                    description: "Use your ChatGPT Plus, Pro, or Team subscription via the official OpenAI Codex CLI — no API credits required.".into(),
                    billing_source: BillingSource::Subscription,
                    recommended: codex_installed,
                    available: codex_installed,
                    unavailable_reason: if codex_installed {
                        None
                    } else {
                        Some("Install OpenAI Codex CLI (`codex`) to connect your ChatGPT subscription.".into())
                    },
                    requires_client_id: false,
                    redirect_provider_id: codex_id.or_else(|| Some("codex-cli".into())),
                },
                AuthMethodDescriptor {
                    id: "api-key".into(),
                    kind: AuthMethodKind::ApiKey,
                    label: "Connect with OpenAI API Key".into(),
                    description: "Use an OpenAI Platform API key (pay-as-you-go API billing).".into(),
                    billing_source: BillingSource::ApiKey,
                    recommended: !codex_installed,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::OpenaiCompatible if cfg.base_url.as_deref().is_some_and(is_local_url) => {
            vec![
                AuthMethodDescriptor {
                    id: "none".into(),
                    kind: AuthMethodKind::None,
                    label: "Local endpoint (no login needed)".into(),
                    description: "Connect directly to your local model server with zero cloud billing.".into(),
                    billing_source: BillingSource::Local,
                    recommended: true,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
                AuthMethodDescriptor {
                    id: "api-key".into(),
                    kind: AuthMethodKind::ApiKey,
                    label: "Optional bearer token".into(),
                    description: "Provide an optional API key if your local server requires authentication.".into(),
                    billing_source: BillingSource::Local,
                    recommended: false,
                    available: true,
                    unavailable_reason: None,
                    requires_client_id: false,
                    redirect_provider_id: None,
                },
            ]
        }
        ProviderKind::AcpStdio => {
            vec![AuthMethodDescriptor {
                id: "none".into(),
                kind: AuthMethodKind::None,
                label: "Managed by ACP agent".into(),
                description: if is_copilot_acp(cfg) {
                    "Uses your official GitHub Copilot CLI (`copilot --acp --stdio`) login or `COPILOT_GITHUB_TOKEN`.".into()
                } else {
                    "Authentication is managed directly by the configured ACP stdio agent.".into()
                },
                billing_source: if is_copilot_acp(cfg) {
                    BillingSource::Subscription
                } else {
                    BillingSource::Unknown
                },
                recommended: true,
                available: cli_installed(cfg),
                unavailable_reason: if cli_installed(cfg) {
                    None
                } else {
                    Some("Configured ACP executable was not found on PATH.".into())
                },
                requires_client_id: false,
                redirect_provider_id: None,
            }]
        }
        ProviderKind::OpenaiCompatible => {
            vec![AuthMethodDescriptor {
                id: "api-key".into(),
                kind: AuthMethodKind::ApiKey,
                label: "Connect with API Key".into(),
                description: "Authenticate using an API key from this provider (stored securely in your OS credential vault).".into(),
                billing_source: BillingSource::ApiKey,
                recommended: true,
                available: true,
                unavailable_reason: None,
                requires_client_id: false,
                redirect_provider_id: None,
            }]
        }
    }
}

/// Transparent explanation of provider third-party OAuth / subscription rules (never hidden).
pub fn provider_auth_limitation(cfg: &ProviderConfig) -> Option<String> {
    match cfg.kind {
        ProviderKind::Gemini => Some(
            "Google restricts direct third-party OAuth for consumer Google AI Pro/Ultra plans to closed pilot partners. To use your Google AI Pro or Ultra subscription inside Star Code without paying for Gemini API credits, connect via Google Antigravity CLI; or use a Google AI Studio API key for direct Gemini API access.".into()
        ),
        ProviderKind::Anthropic => Some(
            "Anthropic policy prohibits routing consumer Claude Pro/Max OAuth tokens directly to api.anthropic.com from third-party apps. To use your Claude Pro or Max subscription compliantly, connect through the official Claude Code CLI; or use an Anthropic Console API key for direct API billing.".into()
        ),
        ProviderKind::OpenaiCompatible if is_openai_api(cfg) => Some(
            "Direct api.openai.com requests require pay-as-you-go OpenAI Platform API billing. To use your ChatGPT Plus, Pro, or Team subscription instead, connect via the official OpenAI Codex CLI.".into()
        ),
        ProviderKind::OpenaiCompatible if is_github_models(cfg) => Some(
            "GitHub Copilot's internal VS Code endpoints are undocumented and restricted to official clients. Star Code connects compliantly via official GitHub Models (`models:read` token or GitHub OAuth App Device Flow) or the official GitHub Copilot CLI over ACP (`copilot --acp --stdio`).".into()
        ),
        _ => None,
    }
}

/// Determine the honest, verified active billing source for a provider.
pub fn provider_billing_source(
    cfg: &ProviderConfig,
    auth: Option<&ProviderAuthInfo>,
    active_account: Option<&ProviderAccountView>,
) -> BillingSource {
    if let Some(acct) = active_account {
        return acct.billing_source.clone();
    }
    if let Some(info) = auth {
        if info.state == ProviderAuthState::SignedIn && info.billing_source != BillingSource::Unknown {
            return info.billing_source.clone();
        }
    }
    match cfg.kind {
        ProviderKind::AntigravityCli | ProviderKind::ClaudeCli | ProviderKind::CodexCli | ProviderKind::OpencodeCli => {
            BillingSource::Subscription
        }
        ProviderKind::OpenaiCompatible if cfg.base_url.as_deref().is_some_and(is_local_url) => {
            BillingSource::Local
        }
        ProviderKind::OpenaiCompatible if is_github_models(cfg) => BillingSource::FreeOrIncluded,
        ProviderKind::AcpStdio if is_copilot_acp(cfg) => BillingSource::Subscription,
        ProviderKind::AcpStdio => BillingSource::Unknown,
        _ => BillingSource::ApiKey,
    }
}

/// True if this provider supports interactive account auth (CLI OAuth/device/manual, OAuth PKCE, or Device Flow).
pub fn supports_interactive_auth(cfg: &ProviderConfig) -> bool {
    matches!(
        cfg.kind,
        ProviderKind::AntigravityCli
            | ProviderKind::ClaudeCli
            | ProviderKind::CodexCli
            | ProviderKind::OpencodeCli
    ) || is_openrouter(cfg)
        || is_github_models(cfg)
}
