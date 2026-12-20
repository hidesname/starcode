//! Executable discovery (PATH + common install locations, Windows shim handling) and
//! client-safe provider views.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use star_protocol::{
    AuthFlowSessionView, ProviderAccountView, ProviderAuthState, ProviderConfig, ProviderKind,
    ProviderView,
};

use crate::auth::registry::{
    provider_auth_limitation, provider_auth_methods, provider_billing_source,
    supports_interactive_auth,
};
use crate::auth::{ProviderAuthInfo, supports_cli_auth};

/// How to actually spawn a resolved command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCommand {
    /// Program to execute.
    pub program: PathBuf,
    /// Arguments that must precede the user's arguments (e.g. the JS entry point when an npm
    /// `.cmd` shim is unwrapped to `node <script>`, or `-File script.ps1` for PowerShell).
    pub prefix_args: Vec<String>,
    /// The file that was found (shim or binary), for display.
    pub found_at: PathBuf,
}

impl ResolvedCommand {
    pub fn direct(path: PathBuf) -> Self {
        Self { program: path.clone(), prefix_args: Vec::new(), found_at: path }
    }
}

/// Default command for CLI harness kinds.
pub fn default_command(kind: &ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::ClaudeCli => Some("claude"),
        ProviderKind::CodexCli => Some("codex"),
        ProviderKind::OpencodeCli => Some("opencode"),
        ProviderKind::AntigravityCli => Some("agy"),
        _ => None,
    }
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home_dir() -> Option<PathBuf> {
    env_path("USERPROFILE").or_else(|| env_path("HOME"))
}

/// Install locations checked in addition to `PATH`.
pub fn extra_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = home_dir();
    if cfg!(windows) {
        if let Some(h) = &home {
            dirs.push(h.join(".local").join("bin"));
            dirs.push(h.join(".agy").join("bin"));
            dirs.push(h.join(".claude").join("local"));
            dirs.push(h.join(".opencode").join("bin"));
            dirs.push(h.join(".bun").join("bin"));
            dirs.push(h.join("scoop").join("shims"));
        }
        if let Some(appdata) = env_path("APPDATA") {
            dirs.push(appdata.join("npm"));
        }
        if let Some(local) = env_path("LOCALAPPDATA") {
            dirs.push(local.join("agy").join("bin"));
            let codex = local.join("Programs").join("OpenAI").join("Codex");
            dirs.push(codex.join("bin"));
            dirs.push(codex);
            dirs.push(local.join("pnpm"));
            dirs.push(local.join("Volta").join("bin"));
            dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
        }
    } else {
        if let Some(h) = &home {
            dirs.push(h.join(".local").join("bin"));
            dirs.push(h.join(".agy").join("bin"));
            dirs.push(h.join(".claude").join("local"));
            dirs.push(h.join(".opencode").join("bin"));
            dirs.push(h.join(".bun").join("bin"));
            dirs.push(h.join(".npm-global").join("bin"));
            dirs.push(h.join(".cargo").join("bin"));
        }
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
    }
    dirs
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).filter(|d| !d.as_os_str().is_empty()).collect())
        .unwrap_or_default();
    for d in extra_search_dirs() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

fn candidate_exts() -> &'static [&'static str] {
    if cfg!(windows) { &[".exe", ".cmd", ".bat", ".com", ".ps1", ""] } else { &[""] }
}

fn is_executable_file(p: &Path) -> bool {
    match std::fs::metadata(p) {
        Ok(m) if m.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                m.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                // An extension-less file on Windows is not runnable (e.g. npm's sh shim).
                p.extension().is_some()
            }
        }
        _ => false,
    }
}

/// Locate an executable by name or path (PATH + [`extra_search_dirs`]).
pub fn find_executable(cmd: &str) -> Option<PathBuf> {
    find_executable_in(cmd, &search_dirs())
}

pub(crate) fn find_executable_in(cmd: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let cmd = cmd.trim().trim_matches('"');
    if cmd.is_empty() {
        return None;
    }
    let as_path = Path::new(cmd);
    let has_ext = as_path.extension().is_some();
    let with_exts = |base: &Path| -> Option<PathBuf> {
        if has_ext && is_executable_file(base) {
            return Some(base.to_path_buf());
        }
        for ext in candidate_exts() {
            let mut s = base.as_os_str().to_os_string();
            s.push(ext);
            let p = PathBuf::from(s);
            if is_executable_file(&p) {
                return Some(p);
            }
        }
        None
    };
    if as_path.is_absolute() || cmd.contains('/') || cmd.contains('\\') {
        return with_exts(as_path);
    }
    dirs.iter().find_map(|d| with_exts(&d.join(cmd)))
}

/// Resolve a command into something spawnable, unwrapping Windows npm `.cmd` shims into
/// `node <script>` (or the target `.exe`) so arguments never pass through `cmd.exe`
/// quoting, and running `.ps1` scripts through PowerShell.
pub fn resolve_command(cmd: &str) -> Option<ResolvedCommand> {
    let found = find_executable(cmd)?;
    Some(resolve_found(found))
}

pub(crate) fn resolve_found(found: PathBuf) -> ResolvedCommand {
    let ext = found.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "cmd" | "bat" => {
            if let Some(r) = unwrap_cmd_shim(&found) {
                return r;
            }
            ResolvedCommand::direct(found)
        }
        "ps1" => {
            let ps = find_executable("pwsh").or_else(|| find_executable("powershell")).unwrap_or_else(|| PathBuf::from("powershell"));
            ResolvedCommand {
                program: ps,
                prefix_args: vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-ExecutionPolicy".into(),
                    "Bypass".into(),
                    "-File".into(),
                    found.to_string_lossy().to_string(),
                ],
                found_at: found,
            }
        }
        _ => ResolvedCommand::direct(found),
    }
}

/// Parse an npm / pnpm / bun style `.cmd` shim and return the real target.
pub(crate) fn unwrap_cmd_shim(shim: &Path) -> Option<ResolvedCommand> {
    let content = std::fs::read_to_string(shim).ok()?;
    let dir = shim.parent()?;
    let target = shim_target(&content)?;
    let target_path = dir.join(target.replace('\\', std::path::MAIN_SEPARATOR_STR));
    let target_path = normalize(&target_path);
    if !target_path.is_file() {
        return None;
    }
    let ext = target_path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "exe" {
        return Some(ResolvedCommand { program: target_path, prefix_args: vec![], found_at: shim.to_path_buf() });
    }
    // Some npm CLIs (notably `@openai/codex/bin/codex.js`) are thin Node wrappers that spawn a
    // native `.exe` without `windowsHide: true`, which flashes an empty CMD window on Windows
    // when invoked from a GUI app. Resolve straight to the native `.exe` when present.
    if ext == "js" || ext == "mjs" || ext == "cjs" {
        if let Some(native_exe) = unwrap_native_js_launcher(&target_path) {
            return Some(ResolvedCommand {
                program: native_exe,
                prefix_args: vec![],
                found_at: shim.to_path_buf(),
            });
        }
    }
    let node = [dir.join("node.exe"), dir.join("node")]
        .into_iter()
        .find(|p| p.is_file())
        .or_else(|| find_executable("node"))?;
    Some(ResolvedCommand {
        program: node,
        prefix_args: vec![target_path.to_string_lossy().to_string()],
        found_at: shim.to_path_buf(),
    })
}

/// Resolve known Node.js launcher scripts (such as `@openai/codex/bin/codex.js`) directly to
/// their bundled native Windows `.exe` so we avoid spawning `node.exe` as a console middleman.
fn unwrap_native_js_launcher(script_path: &Path) -> Option<PathBuf> {
    let file_name = script_path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if file_name == "codex.js" {
        let pkg_root = script_path.parent()?.parent()?;
        let (pkg_name, triple) = if cfg!(target_arch = "aarch64") {
            ("codex-win32-arm64", "aarch64-pc-windows-msvc")
        } else {
            ("codex-win32-x64", "x86_64-pc-windows-msvc")
        };
        let candidates = [
            pkg_root
                .join("node_modules")
                .join("@openai")
                .join(pkg_name)
                .join("vendor")
                .join(triple)
                .join("bin")
                .join("codex.exe"),
            pkg_root
                .parent()
                .map(|p| {
                    p.join(pkg_name)
                        .join("vendor")
                        .join(triple)
                        .join("bin")
                        .join("codex.exe")
                })
                .unwrap_or_default(),
            pkg_root
                .join("vendor")
                .join(triple)
                .join("bin")
                .join("codex.exe"),
        ];
        for cand in candidates {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Extract the relative script/binary path from shim text (`"%dp0%\..."` / `"%~dp0\..."`).
pub(crate) fn shim_target(content: &str) -> Option<String> {
    let mut best: Option<String> = None;
    for quoted in content.split('"').skip(1).step_by(2) {
        let rest = quoted
            .strip_prefix("%dp0%\\")
            .or_else(|| quoted.strip_prefix("%~dp0\\"))
            .or_else(|| quoted.strip_prefix("%dp0%/"))
            .or_else(|| quoted.strip_prefix("%~dp0/"));
        let Some(rest) = rest else { continue };
        let lower = rest.to_ascii_lowercase();
        if lower.is_empty() || lower == "node.exe" || lower == "node" || lower.ends_with("\\node.exe") {
            continue;
        }
        best = Some(rest.to_string());
    }
    best
}

fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `localhost`, loopback and private-LAN URLs don't need an API key.
pub fn is_local_url(url: &str) -> bool {
    let rest = url.trim().split("://").nth(1).unwrap_or(url.trim());
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    }
    .to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host == "::1"
        || host == "0.0.0.0"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host
            .strip_prefix("172.")
            .and_then(|r| r.split('.').next())
            .and_then(|o| o.parse::<u8>().ok())
            .is_some_and(|o| (16..=31).contains(&o))
        || host == "host.docker.internal"
}

fn has_key(cfg: &ProviderConfig) -> bool {
    cfg.api_key.as_deref().is_some_and(|k| !k.trim().is_empty())
}

/// Availability + status line for one provider (without redaction concerns).
pub(crate) fn availability(cfg: &ProviderConfig) -> (bool, String) {
    let base_url = cfg.base_url.as_deref().map(str::trim).filter(|u| !u.is_empty());
    let (ready, detail) = match cfg.kind {
        ProviderKind::ClaudeCli
        | ProviderKind::CodexCli
        | ProviderKind::OpencodeCli
        | ProviderKind::AntigravityCli
        | ProviderKind::AcpStdio => {
            let cmd = cfg
                .command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .or_else(|| default_command(&cfg.kind));
            match cmd {
                None => (false, "No command configured".to_string()),
                Some(cmd) => match find_executable(cmd) {
                    Some(p) => (true, format!("Found {}", p.display())),
                    None => (false, format!("`{cmd}` not found on PATH")),
                },
            }
        }
        ProviderKind::OpenaiCompatible => match base_url {
            None => (false, "Base URL required".to_string()),
            Some(url) if is_local_url(url) => (true, format!("Local endpoint {url}")),
            Some(url) if has_key(cfg) => (true, format!("API key set · {url}")),
            Some(_) => (false, "API key required".to_string()),
        },
        ProviderKind::Anthropic | ProviderKind::Gemini => {
            if has_key(cfg) {
                (true, "API key set".to_string())
            } else if base_url.is_some_and(is_local_url) {
                (true, "Local endpoint".to_string())
            } else {
                (false, "API key required".to_string())
            }
        }
    };
    if !cfg.enabled {
        let suffix = if ready { String::new() } else { format!(" · {detail}") };
        return (false, format!("Disabled{suffix}"));
    }
    (ready, detail)
}

/// Build the redacted, client-facing views.
pub fn build_provider_views(configs: &[ProviderConfig]) -> Vec<ProviderView> {
    build_provider_views_full(configs, &HashMap::new(), &HashMap::new(), &HashMap::new())
}

/// Build client-facing views overlaid with cached CLI auth status.
pub fn build_provider_views_with_auth(
    configs: &[ProviderConfig],
    auth_map: &HashMap<String, ProviderAuthInfo>,
) -> Vec<ProviderView> {
    build_provider_views_full(configs, auth_map, &HashMap::new(), &HashMap::new())
}

/// Build rich client-facing views overlaid with live auth status, connected account profiles,
/// active interactive auth sessions, billing sources, and declarative auth method manifests.
pub fn build_provider_views_full(
    configs: &[ProviderConfig],
    auth_map: &HashMap<String, ProviderAuthInfo>,
    accounts_map: &HashMap<String, Vec<ProviderAccountView>>,
    sessions_map: &HashMap<String, AuthFlowSessionView>,
) -> Vec<ProviderView> {
    configs
        .iter()
        .map(|c| {
            provider_view_full(
                c,
                configs,
                auth_map.get(&c.id),
                accounts_map.get(&c.id).map(Vec::as_slice).unwrap_or(&[]),
                sessions_map.get(&c.id).cloned(),
            )
        })
        .collect()
}

pub fn provider_view(cfg: &ProviderConfig) -> ProviderView {
    provider_view_with_auth(cfg, None)
}

pub fn provider_view_with_auth(
    cfg: &ProviderConfig,
    auth: Option<&ProviderAuthInfo>,
) -> ProviderView {
    provider_view_full(cfg, std::slice::from_ref(cfg), auth, &[], None)
}

pub fn provider_view_full(
    cfg: &ProviderConfig,
    all_configs: &[ProviderConfig],
    auth: Option<&ProviderAuthInfo>,
    saved_accounts: &[ProviderAccountView],
    active_auth_session: Option<AuthFlowSessionView>,
) -> ProviderView {
    let (mut available, mut detail) = availability(cfg);
    let cli_binary_found = match cfg.kind {
        ProviderKind::AntigravityCli
        | ProviderKind::ClaudeCli
        | ProviderKind::CodexCli
        | ProviderKind::OpencodeCli => {
            let cmd = cfg
                .command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .or_else(|| default_command(&cfg.kind));
            cmd.and_then(find_executable).is_some()
        }
        _ => false,
    };

    let cli_auth_supported = supports_cli_auth(&cfg.kind) && cli_binary_found;
    let interactive_supported = cli_auth_supported
        || (!supports_cli_auth(&cfg.kind) && supports_interactive_auth(cfg));

    let mut accounts: Vec<ProviderAccountView> = saved_accounts.to_vec();
    if cli_auth_supported {
        if let Some(info) = auth {
            if let Some(cli_acct) = info.to_cli_account_view(cfg) {
                if !accounts.iter().any(|a| a.id == cli_acct.id) {
                    accounts.insert(0, cli_acct);
                }
            }
        }
    }

    let active_account = accounts
        .iter()
        .find(|a| a.active)
        .or_else(|| accounts.first())
        .cloned();
    let active_account_id = active_account.as_ref().map(|a| a.id.clone());

    let mut has_api_key = has_key(cfg);
    if !cli_auth_supported && active_account.is_some() {
        has_api_key = true;
    }

    let mut auth_state = if cli_auth_supported {
        ProviderAuthState::Unknown
    } else if let Some(acct) = &active_account {
        acct.status.clone()
    } else if has_api_key {
        ProviderAuthState::SignedIn
    } else if interactive_supported {
        ProviderAuthState::SignedOut
    } else {
        ProviderAuthState::NotApplicable
    };

    let mut auth_account = active_account.as_ref().and_then(|a| {
        match (&a.plan_label, &a.email, &a.username, &a.display_name) {
            (Some(p), Some(e), _, _) => Some(format!("{p} · {e}")),
            (Some(p), None, Some(u), _) => Some(format!("{p} · @{u}")),
            (None, Some(e), _, _) => Some(e.clone()),
            (None, None, Some(u), _) => Some(format!("@{u}")),
            (_, _, _, Some(d)) => Some(d.clone()),
            _ => None,
        }
    });
    let mut auth_url = active_auth_session.as_ref().and_then(|s| s.auth_url.clone());

    if cli_auth_supported {
        if let Some(info) = auth {
            auth_state = info.state.clone();
            if info.account.is_some() {
                auth_account = info.account.clone();
            }
            if info.auth_url.is_some() {
                auth_url = info.auth_url.clone();
            }
            if cfg.enabled {
                match info.state {
                    ProviderAuthState::SignedOut => {
                        available = false;
                        detail = info
                            .detail
                            .clone()
                            .unwrap_or_else(|| "Sign in required".to_string());
                    }
                    ProviderAuthState::Expired => {
                        available = false;
                        detail = info
                            .detail
                            .clone()
                            .unwrap_or_else(|| "Session expired — reconnect required".to_string());
                    }
                    ProviderAuthState::Pending => {
                        available = false;
                        detail = info
                            .detail
                            .clone()
                            .unwrap_or_else(|| "Waiting for browser sign-in…".to_string());
                    }
                    ProviderAuthState::SignedIn => {
                        if let Some(d) = &info.detail {
                            detail = d.clone();
                        }
                    }
                    _ => {}
                }
            }
        }
    } else if cfg.enabled {
        if let Some(sess) = &active_auth_session {
            use star_protocol::AuthSessionStage;
            if matches!(
                sess.stage,
                AuthSessionStage::Starting
                    | AuthSessionStage::AwaitingBrowser
                    | AuthSessionStage::AwaitingCode
                    | AuthSessionStage::AwaitingDevice
                    | AuthSessionStage::Exchanging
                    | AuthSessionStage::Verifying
            ) {
                auth_state = ProviderAuthState::Pending;
                if active_account.is_none() && !has_key(cfg) {
                    available = false;
                }
                detail = sess.title.clone();
            }
        }
        if let Some(acct) = &active_account {
            match acct.status {
                ProviderAuthState::SignedIn => {
                    available = true;
                    if let Some(d) = &acct.status_detail {
                        detail = d.clone();
                    } else if let Some(lbl) = &auth_account {
                        detail = format!("Connected · {lbl}");
                    }
                }
                ProviderAuthState::Expired => {
                    // Never silently fall back to another billing credential when active account expired.
                    available = false;
                    detail = acct
                        .status_detail
                        .clone()
                        .unwrap_or_else(|| "Credentials expired — click Reconnect".to_string());
                }
                _ => {}
            }
        }
    }

    let auth_methods = provider_auth_methods(cfg, all_configs);
    let billing_source = provider_billing_source(cfg, auth, active_account.as_ref());
    let auth_limitation = provider_auth_limitation(cfg);

    ProviderView {
        id: cfg.id.clone(),
        name: cfg.name.clone(),
        kind: cfg.kind.clone(),
        enabled: cfg.enabled,
        available,
        status_detail: Some(detail),
        has_api_key,
        base_url: cfg.base_url.clone(),
        command: cfg.command.clone(),
        args: cfg.args.clone(),
        models: cfg.models.clone(),
        capabilities: cfg.capabilities.clone(),
        quota_percent: None,
        auth_supported: interactive_supported,
        auth_state,
        auth_account,
        auth_url,
        auth_methods,
        billing_source,
        accounts,
        active_account_id,
        auth_limitation,
        active_auth_session,
    }
}
