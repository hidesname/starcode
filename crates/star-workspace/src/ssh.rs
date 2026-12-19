//! Native async SSH client built on pure-Rust `russh` (`ring` crypto backend).
//!
//! Provides:
//! - Connection probing & TOFU host-key fingerprint verification
//! - Non-interactive command execution (`exec`) with optional `sudo -S` password piping
//! - Cross-distro package installation (`apt`, `dnf`, `yum`, `apk`, `pacman`, `zypper`, `brew`)
//! - Remote file read/write (base64 stdin streaming, immune to quoting/newline issues)
//! - Real interactive PTY terminal sessions (`request_pty` + `request_shell` + `window_change`)
//! - `~/.ssh/config` host discovery for one-click import

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use russh::client::{self, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, load_secret_key};
use russh::{ChannelMsg, Disconnect};
use star_protocol::{
    SshAuthKind, SshConfigCandidate, SshExecResult, SshHostConfig, SshTestResult,
};
use tokio::sync::mpsc;

use crate::pty::PtyOutput;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_EXEC_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_CAPTURE_BYTES: usize = 256 * 1024;

// ====================================================================== Handler & connection

struct StarSshHandler {
    expected_fingerprint: Option<String>,
    observed_fingerprint: Arc<Mutex<Option<String>>>,
}

impl client::Handler for StarSshHandler {
    type Error = russh::Error;

    fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> impl std::future::Future<Output = Result<bool, Self::Error>> + Send {
        let fp = format!(
            "{}",
            server_public_key.public_key().fingerprint(HashAlg::Sha256)
        );
        if let Ok(mut guard) = self.observed_fingerprint.lock() {
            *guard = Some(fp.clone());
        }
        let ok = match &self.expected_fingerprint {
            Some(expected) => expected == &fp,
            None => true,
        };
        async move { Ok(ok) }
    }
}

async fn connect_and_auth(host: &SshHostConfig) -> Result<(Handle<StarSshHandler>, Option<String>)> {
    let mut cfg = client::Config::default();
    cfg.keepalive_interval = Some(Duration::from_secs(20));
    cfg.keepalive_max = 3;
    cfg.inactivity_timeout = Some(Duration::from_secs(600));
    let config = Arc::new(cfg);

    let observed = Arc::new(Mutex::new(None::<String>));
    let handler = StarSshHandler {
        expected_fingerprint: host.host_fingerprint.clone(),
        observed_fingerprint: observed.clone(),
    };

    let addr = (host.host.as_str(), host.port);
    let mut session = match tokio::time::timeout(CONNECT_TIMEOUT, client::connect(config, addr, handler)).await {
        Ok(Ok(s)) => s,
        Ok(Err(err)) => {
            let obs_fp = observed.lock().ok().and_then(|g| g.clone());
            if let (Some(exp), Some(got)) = (&host.host_fingerprint, &obs_fp) {
                if exp != got {
                    bail!(
                        "Host key fingerprint mismatch for {}:{} (expected {}, server presented {}). If this server was rebuilt, use Reset key and try again.",
                        host.host,
                        host.port,
                        exp,
                        got
                    );
                }
            }
            return Err(anyhow!(
                "SSH connection to {}:{} failed: {err}",
                host.host,
                host.port
            ));
        }
        Err(_) => bail!("Timed out connecting to {}:{} after {}s", host.host, host.port, CONNECT_TIMEOUT.as_secs()),
    };

    let fingerprint = observed.lock().ok().and_then(|g| g.clone());
    authenticate(&mut session, host).await?;
    Ok((session, fingerprint))
}

async fn authenticate(session: &mut Handle<StarSshHandler>, host: &SshHostConfig) -> Result<()> {
    let mut errors: Vec<String> = Vec::new();
    match host.auth_kind {
        SshAuthKind::Key => {
            if try_key_auth(session, host, &mut errors).await? {
                return Ok(());
            }
            if host.password.as_deref().is_some_and(|p| !p.is_empty())
                && try_password_auth(session, host, &mut errors).await?
            {
                return Ok(());
            }
        }
        SshAuthKind::Password => {
            if try_password_auth(session, host, &mut errors).await? {
                return Ok(());
            }
            if host.private_key_path.as_deref().is_some_and(|p| !p.trim().is_empty())
                && try_key_auth(session, host, &mut errors).await?
            {
                return Ok(());
            }
        }
    }

    if errors.is_empty() {
        bail!(
            "SSH authentication failed for {}@{} (no matching key or password configured)",
            host.username,
            host.host
        );
    }
    bail!(
        "SSH authentication failed for {}@{}: {}",
        host.username,
        host.host,
        errors.join("; ")
    )
}

async fn try_key_auth(
    session: &mut Handle<StarSshHandler>,
    host: &SshHostConfig,
    errors: &mut Vec<String>,
) -> Result<bool> {
    let candidates = resolve_key_candidates(host.private_key_path.as_deref());
    if candidates.is_empty() {
        errors.push("no SSH private key found in ~/.ssh".into());
        return Ok(false);
    }
    let rsa_hash = session
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();

    for path in candidates {
        match load_secret_key(&path, host.passphrase.as_deref()) {
            Ok(key) => {
                let hash_alg = if key.algorithm().is_rsa() {
                    rsa_hash.or(Some(HashAlg::Sha256))
                } else {
                    None
                };
                let with_alg = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
                match session.authenticate_publickey(&host.username, with_alg).await {
                    Ok(res) if res.success() => return Ok(true),
                    Ok(_) => errors.push(format!("key {} rejected", path.display())),
                    Err(e) => errors.push(format!("key {} error: {e}", path.display())),
                }
            }
            Err(e) => {
                if host.private_key_path.is_some() {
                    errors.push(format!("failed to load key {}: {e}", path.display()));
                }
            }
        }
    }
    Ok(false)
}

async fn try_password_auth(
    session: &mut Handle<StarSshHandler>,
    host: &SshHostConfig,
    errors: &mut Vec<String>,
) -> Result<bool> {
    let Some(password) = host.password.as_deref().filter(|p| !p.is_empty()) else {
        errors.push("password is not set".into());
        return Ok(false);
    };
    match session.authenticate_password(&host.username, password).await {
        Ok(res) if res.success() => return Ok(true),
        Ok(_) => {}
        Err(e) => errors.push(format!("password auth error: {e}")),
    }

    // Many Linux VPSes disable direct password auth and use PAM keyboard-interactive.
    match session
        .authenticate_keyboard_interactive_start(&host.username, None::<String>)
        .await
    {
        Ok(mut resp) => {
            for _ in 0..4 {
                match resp {
                    KeyboardInteractiveAuthResponse::Success => return Ok(true),
                    KeyboardInteractiveAuthResponse::Failure { .. } => {
                        errors.push("password rejected by server".into());
                        return Ok(false);
                    }
                    KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                        let answers = vec![password.to_string(); prompts.len()];
                        match session
                            .authenticate_keyboard_interactive_respond(answers)
                            .await
                        {
                            Ok(next) => resp = next,
                            Err(e) => {
                                errors.push(format!("keyboard-interactive error: {e}"));
                                return Ok(false);
                            }
                        }
                    }
                }
            }
        }
        Err(_) => {
            errors.push("password rejected by server".into());
        }
    }
    Ok(false)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    } else if trimmed == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    }
    PathBuf::from(trimmed)
}

fn resolve_key_candidates(configured: Option<&str>) -> Vec<PathBuf> {
    if let Some(p) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        return vec![expand_tilde(p)];
    }
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let ssh_dir = home.join(".ssh");
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .into_iter()
        .map(|name| ssh_dir.join(name))
        .filter(|p| p.is_file())
        .collect()
}

// ====================================================================== Command exec

/// POSIX single-quote escaping (`'` -> `'\''`).
pub fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Execute a remote command on `host`, returning `(SshExecResult, observed_fingerprint)`.
pub async fn exec_command(
    host: &SshHostConfig,
    command: &str,
    cwd: Option<&str>,
    use_sudo: bool,
    timeout: Option<Duration>,
) -> Result<(SshExecResult, Option<String>)> {
    let cmd_trimmed = command.trim();
    if cmd_trimmed.is_empty() {
        bail!("SSH command cannot be empty");
    }
    let effective_cwd = cwd
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| host.default_path.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    let inner = match effective_cwd {
        Some(dir) => format!("cd {} && {cmd_trimmed}", shell_quote(dir)),
        None => cmd_trimmed.to_string(),
    };

    let (full_cmd, stdin_bytes): (String, Option<Vec<u8>>) =
        if use_sudo && !host.username.eq_ignore_ascii_case("root") {
            if let Some(pw) = host.password.as_deref().filter(|p| !p.is_empty()) {
                (
                    format!("sudo -S -p '' sh -c {}", shell_quote(&inner)),
                    Some(format!("{pw}\n").into_bytes()),
                )
            } else {
                (format!("sudo -n sh -c {}", shell_quote(&inner)), None)
            }
        } else {
            (inner, None)
        };

    exec_raw(host, &full_cmd, stdin_bytes.as_deref(), timeout.unwrap_or(DEFAULT_EXEC_TIMEOUT)).await
}

async fn exec_raw(
    host: &SshHostConfig,
    remote_cmd: &str,
    stdin_payload: Option<&[u8]>,
    timeout: Duration,
) -> Result<(SshExecResult, Option<String>)> {
    let started = Instant::now();
    let (session, fingerprint) = connect_and_auth(host).await?;
    let mut channel = session
        .channel_open_session()
        .await
        .context("failed to open SSH session channel")?;
    channel
        .exec(true, remote_cmd.as_bytes())
        .await
        .context("failed to execute remote SSH command")?;

    if let Some(payload) = stdin_payload {
        for chunk in payload.chunks(16 * 1024) {
            channel
                .data(chunk)
                .await
                .context("failed to write stdin to SSH channel")?;
        }
        let _ = channel.eof().await;
    }

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut exit_code: i32 = 0;

    let read_fut = async {
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    if stdout.len() < MAX_CAPTURE_BYTES {
                        let remain = MAX_CAPTURE_BYTES - stdout.len();
                        stdout.extend_from_slice(&data[..data.len().min(remain)]);
                    }
                }
                ChannelMsg::ExtendedData { data, ext } => {
                    if ext == 1 && stderr.len() < MAX_CAPTURE_BYTES {
                        let remain = MAX_CAPTURE_BYTES - stderr.len();
                        stderr.extend_from_slice(&data[..data.len().min(remain)]);
                    }
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    exit_code = exit_status as i32;
                }
                ChannelMsg::Close => break,
                _ => {}
            }
        }
    };

    let timed_out = tokio::time::timeout(timeout, read_fut).await.is_err();
    let _ = channel.close().await;
    let _ = session
        .disconnect(Disconnect::ByApplication, "", "en")
        .await;

    let mut out_s = String::from_utf8_lossy(&stdout).into_owned();
    let mut err_s = String::from_utf8_lossy(&stderr).into_owned();
    if timed_out {
        exit_code = -1;
        if !err_s.is_empty() && !err_s.ends_with('\n') {
            err_s.push('\n');
        }
        err_s.push_str(&format!("[timed out after {}s]", timeout.as_secs()));
    }
    if stdout.len() >= MAX_CAPTURE_BYTES {
        out_s.push_str("\n...[stdout truncated at 256 KB]");
    }
    if stderr.len() >= MAX_CAPTURE_BYTES {
        err_s.push_str("\n...[stderr truncated at 256 KB]");
    }

    Ok((
        SshExecResult {
            exit_code,
            stdout: out_s,
            stderr: err_s,
            duration_ms: started.elapsed().as_millis() as u64,
        },
        fingerprint,
    ))
}

// ====================================================================== Probe, Install & Files

const PROBE_SCRIPT: &str = r#"printf 'HOST:%s\n' "$(hostname 2>/dev/null || uname -n)"
printf 'UNAME:%s\n' "$(uname -sr 2>/dev/null)"
if [ -r /etc/os-release ]; then . /etc/os-release 2>/dev/null; printf 'OS:%s\n' "${PRETTY_NAME:-$NAME}"; fi
for pm in apt-get dnf yum apk pacman zypper brew; do command -v "$pm" >/dev/null 2>&1 && { printf 'PM:%s\n' "$pm"; break; }; done
printf 'UPTIME:%s\n' "$(uptime -p 2>/dev/null || uptime 2>/dev/null | sed 's/^ *//')"
printf 'DISK:%s\n' "$(df -h / 2>/dev/null | awk 'NR==2{print $3"/"$2" ("$5")"}')"
"#;

/// Test SSH connectivity & inspect remote OS, hostname, package manager, uptime, and disk.
pub async fn test_connection(host: &SshHostConfig) -> SshTestResult {
    match exec_raw(host, PROBE_SCRIPT, None, Duration::from_secs(20)).await {
        Ok((res, fingerprint)) => {
            let mut hostname = None;
            let mut uname = None;
            let mut os = None;
            let mut pkg_manager = None;
            let mut uptime = None;
            let mut disk = None;
            for line in res.stdout.lines() {
                if let Some(v) = line.strip_prefix("HOST:").map(str::trim).filter(|s| !s.is_empty()) {
                    hostname = Some(v.to_string());
                } else if let Some(v) = line.strip_prefix("UNAME:").map(str::trim).filter(|s| !s.is_empty()) {
                    uname = Some(v.to_string());
                } else if let Some(v) = line.strip_prefix("OS:").map(str::trim).filter(|s| !s.is_empty()) {
                    os = Some(v.to_string());
                } else if let Some(v) = line.strip_prefix("PM:").map(str::trim).filter(|s| !s.is_empty()) {
                    pkg_manager = Some(if v == "apt-get" { "apt".into() } else { v.to_string() });
                } else if let Some(v) = line.strip_prefix("UPTIME:").map(str::trim).filter(|s| !s.is_empty()) {
                    uptime = Some(v.to_string());
                } else if let Some(v) = line.strip_prefix("DISK:").map(str::trim).filter(|s| !s.is_empty()) {
                    disk = Some(v.to_string());
                }
            }
            let os_final = os.or(uname);
            let detail = match (&hostname, &os_final) {
                (Some(h), Some(o)) => format!("Connected to {h} ({o}) in {}ms", res.duration_ms),
                (Some(h), None) => format!("Connected to {h} in {}ms", res.duration_ms),
                _ => format!("Connected to {}:{} in {}ms", host.host, host.port, res.duration_ms),
            };
            SshTestResult {
                ok: true,
                detail,
                fingerprint,
                os: os_final,
                hostname,
                pkg_manager,
                uptime,
                disk,
            }
        }
        Err(err) => SshTestResult {
            ok: false,
            detail: format!("{err:#}"),
            fingerprint: None,
            os: None,
            hostname: None,
            pkg_manager: None,
            uptime: None,
            disk: None,
        },
    }
}

/// Validate package names so shell interpolation stays strictly safe.
pub fn validate_package_name(pkg: &str) -> Result<String> {
    let p = pkg.trim();
    if p.is_empty() || p.len() > 128 || p.starts_with('-') {
        bail!("invalid package name: '{pkg}'");
    }
    if !p
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '@' | ':' | '/'))
    {
        bail!("package name contains disallowed characters: '{pkg}'");
    }
    Ok(p.to_string())
}

/// Build a deterministic, self-healing POSIX install script (no AI involved) that:
/// 1. Detects the remote package manager, distro, and CPU architecture.
/// 2. Repairs broken/locked apt/dpkg states and refreshes stale package indexes automatically.
/// 3. Maps cross-distro package names (e.g. `redis-server`, `build-essential`, `fd`, `bat`).
/// 4. Inspects exit codes & output per package; if a native repo lacks a package (such as
///    `fastfetch`, `neofetch`, `docker`, `caddy`, `tailscale`, `lazygit`, `bun`, `uv`,
///    `speedtest-cli`), installs prerequisites (`curl`, `ca-certificates`, `tar`, `unzip`, PPA/EPEL)
///    and executes the official fallback installation automatically, then verifies the binary.
pub fn build_smart_install_script(safe_pkgs: &[String], update_index: bool) -> String {
    let pkg_args = safe_pkgs
        .iter()
        .map(|p| shell_quote(p))
        .collect::<Vec<_>>()
        .join(" ");
    let do_update = if update_index { "1" } else { "0" };

    format!(
        r#"set -u
PM=""
for cand in apt-get dnf yum apk pacman zypper brew; do
  if command -v "$cand" >/dev/null 2>&1; then PM="$cand"; break; fi
done
if [ -z "$PM" ]; then
  echo "[error] No supported package manager found (apt-get, dnf, yum, apk, pacman, zypper, brew)." >&2
  exit 127
fi

OS_ID=""
if [ -r /etc/os-release ]; then
  . /etc/os-release 2>/dev/null || true
  OS_ID="${{ID:-}}"
fi
RAW_ARCH="$(uname -m 2>/dev/null || echo x86_64)"
case "$RAW_ARCH" in
  x86_64|amd64) ARCH="amd64"; GH_ARCH="amd64"; RUST_ARCH="x86_64" ;;
  aarch64|arm64) ARCH="arm64"; GH_ARCH="aarch64"; RUST_ARCH="aarch64" ;;
  armv7l|armhf) ARCH="armhf"; GH_ARCH="armv7l"; RUST_ARCH="armv7" ;;
  *) ARCH="$RAW_ARCH"; GH_ARCH="$RAW_ARCH"; RUST_ARCH="$RAW_ARCH" ;;
esac
echo "[info] Detected OS=${{OS_ID:-linux}} PM=$PM ARCH=$ARCH"

APT_UPDATED=0
EPEL_TRIED=0
UNIVERSE_TRIED=0

pm_update() {{
  case "$PM" in
    apt-get)
      DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 update -y || true
      APT_UPDATED=1
      ;;
    dnf) dnf makecache -y >/dev/null 2>&1 || true ;;
    yum) yum makecache -y >/dev/null 2>&1 || true ;;
    apk) apk update >/dev/null 2>&1 || true ;;
    pacman) pacman -Sy --noconfirm >/dev/null 2>&1 || true ;;
    zypper) zypper --non-interactive refresh >/dev/null 2>&1 || true ;;
    brew) brew update >/dev/null 2>&1 || true ;;
  esac
}}

pm_repair() {{
  case "$PM" in
    apt-get)
      echo "[repair] Checking dpkg/apt state and refreshing index..."
      DEBIAN_FRONTEND=noninteractive dpkg --configure -a 2>&1 || true
      DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 install -f -y 2>&1 || true
      if [ "$UNIVERSE_TRIED" = "0" ] && [ "$OS_ID" = "ubuntu" ]; then
        UNIVERSE_TRIED=1
        if ! command -v add-apt-repository >/dev/null 2>&1; then
          DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 install -y software-properties-common >/dev/null 2>&1 || true
        fi
        if command -v add-apt-repository >/dev/null 2>&1; then
          echo "[repair] Enabling Ubuntu universe repository..."
          add-apt-repository -y universe >/dev/null 2>&1 || true
        fi
      fi
      pm_update
      ;;
    dnf|yum)
      if [ "$EPEL_TRIED" = "0" ]; then
        EPEL_TRIED=1
        echo "[repair] Enabling epel-release repository..."
        "$PM" install -y epel-release >/dev/null 2>&1 || true
        pm_update
      fi
      ;;
    apk) pm_update ;;
    pacman) pm_update ;;
    zypper) pm_update ;;
  esac
}}

pm_install_raw() {{
  case "$PM" in
    apt-get) DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 install -y "$@" ;;
    dnf) dnf install -y "$@" ;;
    yum) yum install -y "$@" ;;
    apk) apk add --no-cache "$@" ;;
    pacman) pacman -Sy --noconfirm --needed "$@" ;;
    zypper) zypper --non-interactive install "$@" ;;
    brew) brew install "$@" ;;
  esac
}}

ensure_tool() {{
  TOOL="$1"
  PKG="${{2:-$1}}"
  if command -v "$TOOL" >/dev/null 2>&1; then return 0; fi
  echo "[prereq] Installing prerequisite: $PKG"
  if [ "$PM" = "apt-get" ] && [ "$APT_UPDATED" = "0" ]; then pm_update; fi
  pm_install_raw "$PKG" >/dev/null 2>&1 || {{ pm_repair; pm_install_raw "$PKG" >/dev/null 2>&1; }}
  command -v "$TOOL" >/dev/null 2>&1
}}

ensure_curl() {{
  ensure_tool curl curl || ensure_tool wget wget
  if [ "$PM" = "apt-get" ]; then
    pm_install_raw ca-certificates >/dev/null 2>&1 || true
  fi
}}

fetch_to() {{
  URL="$1"
  DEST="$2"
  ensure_curl
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$URL" -o "$DEST"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$DEST" "$URL"
  else
    echo "[error] Neither curl nor wget could be installed to download $URL" >&2
    return 1
  fi
}}

map_pkg_name() {{
  P="$1"
  case "$P" in
    docker|docker.io)
      if [ "$PM" = "apt-get" ]; then echo "docker.io"; else echo "docker"; fi ;;
    redis|redis-server)
      if [ "$PM" = "apt-get" ]; then echo "redis-server"; else echo "redis"; fi ;;
    postgres|postgresql)
      echo "postgresql" ;;
    fd|fd-find)
      case "$PM" in
        apt-get|dnf|yum) echo "fd-find" ;;
        *) echo "fd" ;;
      esac ;;
    rg|ripgrep) echo "ripgrep" ;;
    build-essential)
      case "$PM" in
        apt-get) echo "build-essential" ;;
        apk) echo "build-base" ;;
        pacman) echo "base-devel" ;;
        *) echo "gcc" ;;
      esac ;;
    python3-pip)
      case "$PM" in
        apk) echo "py3-pip" ;;
        pacman) echo "python-pip" ;;
        *) echo "python3-pip" ;;
      esac ;;
    python3-venv)
      if [ "$PM" = "apt-get" ]; then echo "python3-venv"; else echo "__SKIP__"; fi ;;
    *) echo "$P" ;;
  esac
}}

install_fastfetch_fallback() {{
  echo "[fallback] fastfetch not in default repo — installing official release..."
  if [ "$PM" = "apt-get" ] && [ "$OS_ID" = "ubuntu" ]; then
    ensure_tool add-apt-repository software-properties-common || true
    if command -v add-apt-repository >/dev/null 2>&1; then
      if add-apt-repository -y ppa:zhangsongcui3371/fastfetch 2>&1 && pm_update && pm_install_raw fastfetch 2>&1; then
        return 0
      fi
    fi
  fi
  ensure_curl
  TMPD="$(mktemp -d)"
  if [ "$PM" = "apt-get" ]; then
    DEB_URL="https://github.com/fastfetch-cli/fastfetch/releases/latest/download/fastfetch-linux-${{GH_ARCH}}.deb"
    echo "[fallback] Downloading $DEB_URL"
    if fetch_to "$DEB_URL" "$TMPD/fastfetch.deb"; then
      DEBIAN_FRONTEND=noninteractive dpkg -i "$TMPD/fastfetch.deb" 2>&1 || DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 install -f -y 2>&1
      rm -rf "$TMPD"
      command -v fastfetch >/dev/null 2>&1 && return 0
    fi
  fi
  TGZ_URL="https://github.com/fastfetch-cli/fastfetch/releases/latest/download/fastfetch-linux-${{GH_ARCH}}.tar.gz"
  echo "[fallback] Downloading $TGZ_URL"
  ensure_tool tar tar || true
  if fetch_to "$TGZ_URL" "$TMPD/fastfetch.tar.gz" && tar -xzf "$TMPD/fastfetch.tar.gz" -C "$TMPD"; then
    BIN="$(find "$TMPD" -type f -name fastfetch 2>/dev/null | head -n 1)"
    if [ -n "$BIN" ]; then
      install -m 0755 "$BIN" /usr/local/bin/fastfetch
      rm -rf "$TMPD"
      command -v fastfetch >/dev/null 2>&1 && return 0
    fi
  fi
  rm -rf "$TMPD"
  return 1
}}

install_neofetch_fallback() {{
  echo "[fallback] neofetch not in default repo — installing official script to /usr/local/bin/neofetch..."
  ensure_curl
  TMPF="$(mktemp)"
  if fetch_to "https://raw.githubusercontent.com/dylanaraps/neofetch/master/neofetch" "$TMPF"; then
    install -m 0755 "$TMPF" /usr/local/bin/neofetch
    rm -f "$TMPF"
    command -v neofetch >/dev/null 2>&1 && return 0
  fi
  rm -f "$TMPF"
  return 1
}}

install_docker_fallback() {{
  echo "[fallback] Installing Docker via official get.docker.com installer..."
  ensure_curl
  TMPF="$(mktemp)"
  if fetch_to "https://get.docker.com" "$TMPF" && sh "$TMPF" 2>&1; then
    rm -f "$TMPF"
    if command -v systemctl >/dev/null 2>&1; then systemctl enable --now docker >/dev/null 2>&1 || true; fi
    command -v docker >/dev/null 2>&1 && return 0
  fi
  rm -f "$TMPF"
  return 1
}}

install_caddy_fallback() {{
  if [ "$PM" = "apt-get" ]; then
    echo "[fallback] Adding official Caddy stable apt repository..."
    ensure_curl
    ensure_tool gpg gnupg || true
    pm_install_raw debian-keyring debian-archive-keyring apt-transport-https >/dev/null 2>&1 || true
    mkdir -p /usr/share/keyrings
    if fetch_to "https://dl.cloudsmith.io/public/caddy/stable/gpg.key" /tmp/caddy.gpg.key; then
      if command -v gpg >/dev/null 2>&1; then
        gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg /tmp/caddy.gpg.key 2>/dev/null || cp /tmp/caddy.gpg.key /usr/share/keyrings/caddy-stable-archive-keyring.gpg
      else
        cp /tmp/caddy.gpg.key /usr/share/keyrings/caddy-stable-archive-keyring.gpg
      fi
      rm -f /tmp/caddy.gpg.key
      fetch_to "https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt" /etc/apt/sources.list.d/caddy-stable.list && pm_update && pm_install_raw caddy 2>&1 && return 0
    fi
  fi
  return 1
}}

install_tailscale_fallback() {{
  if command -v tailscale >/dev/null 2>&1; then return 0; fi
  echo "[install] Running official Tailscale installer..."
  ensure_curl
  TMPF="$(mktemp)"
  if fetch_to "https://tailscale.com/install.sh" "$TMPF" && sh "$TMPF" 2>&1; then
    rm -f "$TMPF"
    command -v tailscale >/dev/null 2>&1 && return 0
  fi
  rm -f "$TMPF"
  return 1
}}

install_bun_fallback() {{
  if command -v bun >/dev/null 2>&1; then return 0; fi
  echo "[install] Installing Bun runtime..."
  ensure_curl
  ensure_tool unzip unzip || true
  ensure_tool bash bash || true
  TMPF="$(mktemp)"
  BUN_SH="sh"
  command -v bash >/dev/null 2>&1 && BUN_SH="bash"
  if fetch_to "https://bun.sh/install" "$TMPF" && "$BUN_SH" "$TMPF" 2>&1; then
    rm -f "$TMPF"
    if [ -x "$HOME/.bun/bin/bun" ] && [ ! -e /usr/local/bin/bun ]; then
      ln -sf "$HOME/.bun/bin/bun" /usr/local/bin/bun || true
    fi
    command -v bun >/dev/null 2>&1 || [ -x "$HOME/.bun/bin/bun" ] && return 0
  fi
  rm -f "$TMPF"
  return 1
}}

install_uv_fallback() {{
  if command -v uv >/dev/null 2>&1; then return 0; fi
  echo "[install] Installing Astral uv..."
  ensure_curl
  TMPF="$(mktemp)"
  if fetch_to "https://astral.sh/uv/install.sh" "$TMPF" && sh "$TMPF" 2>&1; then
    rm -f "$TMPF"
    for p in "$HOME/.local/bin/uv" "$HOME/.cargo/bin/uv"; do
      if [ -x "$p" ] && [ ! -e /usr/local/bin/uv ]; then ln -sf "$p" /usr/local/bin/uv || true; fi
    done
    command -v uv >/dev/null 2>&1 || [ -x "$HOME/.local/bin/uv" ] && return 0
  fi
  rm -f "$TMPF"
  return 1
}}

install_lazygit_fallback() {{
  echo "[fallback] Installing lazygit official release..."
  ensure_curl
  ensure_tool tar tar || true
  TMPD="$(mktemp -d)"
  LG_ARCH="$RUST_ARCH"
  [ "$ARCH" = "arm64" ] && LG_ARCH="arm64"
  VER=""
  if fetch_to "https://api.github.com/repos/jesseduffield/lazygit/releases/latest" "$TMPD/rel.json" 2>/dev/null; then
    VER="$(sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' "$TMPD/rel.json" | head -n 1)"
  fi
  if [ -n "$VER" ]; then
    URL="https://github.com/jesseduffield/lazygit/releases/download/v${{VER}}/lazygit_${{VER}}_Linux_${{LG_ARCH}}.tar.gz"
    if fetch_to "$URL" "$TMPD/lg.tar.gz" && tar -xzf "$TMPD/lg.tar.gz" -C "$TMPD" lazygit; then
      install -m 0755 "$TMPD/lazygit" /usr/local/bin/lazygit
      rm -rf "$TMPD"
      command -v lazygit >/dev/null 2>&1 && return 0
    fi
  fi
  rm -rf "$TMPD"
  return 1
}}

install_speedtest_fallback() {{
  echo "[fallback] Installing speedtest-cli script to /usr/local/bin/speedtest-cli..."
  ensure_curl
  ensure_tool python3 python3 || true
  TMPF="$(mktemp)"
  if fetch_to "https://raw.githubusercontent.com/sivel/speedtest-cli/master/speedtest.py" "$TMPF"; then
    install -m 0755 "$TMPF" /usr/local/bin/speedtest-cli
    rm -f "$TMPF"
    command -v speedtest-cli >/dev/null 2>&1 && return 0
  fi
  rm -f "$TMPF"
  return 1
}}

post_link_helpers() {{
  case "$1" in
    fd|fd-find)
      if ! command -v fd >/dev/null 2>&1 && command -v fdfind >/dev/null 2>&1; then
        ln -sf "$(command -v fdfind)" /usr/local/bin/fd || true
      fi ;;
    bat)
      if ! command -v bat >/dev/null 2>&1 && command -v batcat >/dev/null 2>&1; then
        ln -sf "$(command -v batcat)" /usr/local/bin/bat || true
      fi ;;
  esac
}}

verify_installed() {{
  case "$1" in
    fastfetch) command -v fastfetch >/dev/null 2>&1 && fastfetch --version 2>/dev/null | head -n 1 ;;
    neofetch) command -v neofetch >/dev/null 2>&1 && neofetch --version 2>/dev/null | head -n 1 ;;
    docker|docker.io) command -v docker >/dev/null 2>&1 && docker --version 2>/dev/null | head -n 1 ;;
    docker-compose-plugin) docker compose version 2>/dev/null | head -n 1 || docker-compose --version 2>/dev/null | head -n 1 ;;
    caddy) command -v caddy >/dev/null 2>&1 && caddy version 2>/dev/null | head -n 1 ;;
    tailscale) command -v tailscale >/dev/null 2>&1 && tailscale version 2>/dev/null | head -n 1 ;;
    bun) command -v bun >/dev/null 2>&1 && bun --version 2>/dev/null | head -n 1 ;;
    uv) command -v uv >/dev/null 2>&1 && uv --version 2>/dev/null | head -n 1 ;;
    lazygit) command -v lazygit >/dev/null 2>&1 && lazygit --version 2>/dev/null | head -n 1 ;;
    nodejs) command -v node >/dev/null 2>&1 && node --version 2>/dev/null | head -n 1 ;;
    ripgrep|rg) command -v rg >/dev/null 2>&1 && rg --version 2>/dev/null | head -n 1 ;;
    fd|fd-find) command -v fd >/dev/null 2>&1 && fd --version 2>/dev/null | head -n 1 ;;
    redis|redis-server) command -v redis-server >/dev/null 2>&1 && redis-server --version 2>/dev/null | head -n 1 ;;
    postgresql|postgres) command -v psql >/dev/null 2>&1 && psql --version 2>/dev/null | head -n 1 ;;
    build-essential) command -v gcc >/dev/null 2>&1 && gcc --version 2>/dev/null | head -n 1 ;;
    speedtest|speedtest-cli) command -v speedtest-cli >/dev/null 2>&1 && speedtest-cli --version 2>/dev/null | head -n 1 ;;
    *) command -v "$1" >/dev/null 2>&1 && command -v "$1" ;;
  esac
}}

install_one() {{
  REQ="$1"
  echo ">>> Installing $REQ"

  # Direct official installers for tools not distributed via standard system repos
  case "$REQ" in
    tailscale) install_tailscale_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] $REQ ${{VER:+($VER)}}"; return 0; }} || return 1 ;;
    bun) install_bun_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] $REQ ${{VER:+($VER)}}"; return 0; }} || return 1 ;;
    uv) install_uv_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] $REQ ${{VER:+($VER)}}"; return 0; }} || return 1 ;;
    docker-compose-plugin)
      if docker compose version >/dev/null 2>&1; then
        echo "[ok] docker compose already available ($(docker compose version 2>/dev/null | head -n 1))"
        return 0
      fi ;;
  esac

  MAPPED="$(map_pkg_name "$REQ")"
  if [ "$MAPPED" = "__SKIP__" ]; then
    echo "[ok] $REQ (included with base package on $PM)"
    return 0
  fi

  # Extra build tools on RPM distros when build-essential requested
  EXTRA_PKGS=""
  if [ "$REQ" = "build-essential" ] && {{ [ "$PM" = "dnf" ] || [ "$PM" = "yum" ]; }}; then
    EXTRA_PKGS="gcc-c++ make"
  fi

  # Attempt 1: standard native package manager — inspect exit code AND output deterministically
  OUT=""
  if OUT="$(pm_install_raw "$MAPPED" $EXTRA_PKGS 2>&1)"; then
    [ -n "$OUT" ] && printf '%s\n' "$OUT"
    post_link_helpers "$REQ"
    VER="$(verify_installed "$REQ" || true)"
    echo "[ok] Installed $REQ via $PM ${{VER:+($VER)}}"
    return 0
  fi
  [ -n "$OUT" ] && printf '%s\n' "$OUT"

  # Inspect failure output for broken PM state / missing index / lock errors first
  case "$OUT" in
    *"dpkg was interrupted"*|*"Unmet dependencies"*|*"held broken packages"*|*"404"*|*"Temporary failure"*|*"Could not get lock"*|*"unable to fetch"*)
      echo "[check] Detected package manager/index issue in output — repairing automatically..."
      pm_repair
      if pm_install_raw "$MAPPED" $EXTRA_PKGS 2>&1; then
        post_link_helpers "$REQ"
        VER="$(verify_installed "$REQ" || true)"
        echo "[ok] Installed $REQ after package manager repair ${{VER:+($VER)}}"
        return 0
      fi ;;
  esac

  # Attempt 2: deterministic package-specific official fallback (installs prereqs first)
  case "$REQ" in
    fastfetch) install_fastfetch_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] Installed fastfetch ${{VER:+($VER)}}"; return 0; }} ;;
    neofetch) install_neofetch_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] Installed neofetch ${{VER:+($VER)}}"; return 0; }} ;;
    docker|docker.io) install_docker_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] Installed docker ${{VER:+($VER)}}"; return 0; }} ;;
    docker-compose-plugin)
      if docker compose version >/dev/null 2>&1 || pm_install_raw docker-compose 2>&1; then
        VER="$(verify_installed "$REQ" || true)"
        echo "[ok] Installed docker-compose ${{VER:+($VER)}}"
        return 0
      fi ;;
    caddy) install_caddy_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] Installed caddy ${{VER:+($VER)}}"; return 0; }} ;;
    lazygit) install_lazygit_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] Installed lazygit ${{VER:+($VER)}}"; return 0; }} ;;
    speedtest|speedtest-cli) install_speedtest_fallback && {{ VER="$(verify_installed "$REQ" || true)"; echo "[ok] Installed speedtest-cli ${{VER:+($VER)}}"; return 0; }} ;;
  esac

  # Attempt 3: self-heal package manager (dpkg --configure -a, apt -f, universe/EPEL, refresh) & retry
  echo "[check] Native install failed for $REQ — enabling extra repos, refreshing index, and retrying..."
  pm_repair
  if pm_install_raw "$MAPPED" $EXTRA_PKGS 2>&1; then
    post_link_helpers "$REQ"
    VER="$(verify_installed "$REQ" || true)"
    echo "[ok] Installed $REQ after package manager recovery ${{VER:+($VER)}}"
    return 0
  fi

  echo "[failed] Could not install $REQ automatically." >&2
  return 1
}}

if [ "{do_update}" = "1" ]; then
  pm_update
fi

FAILED=""
for P in {pkg_args}; do
  if ! install_one "$P"; then
    FAILED="$FAILED $P"
  fi
done

if [ -n "$FAILED" ]; then
  echo "[done] Completed with failures:$FAILED" >&2
  exit 1
fi
echo "[done] All requested packages installed and verified."
"#
    )
}

/// Install one or more packages on `host` using the deterministic self-healing remote installer.
pub async fn install_packages(
    host: &SshHostConfig,
    packages: &[String],
    update_index: bool,
) -> Result<(SshExecResult, Option<String>)> {
    if packages.is_empty() {
        bail!("at least one package name is required");
    }
    let mut safe_pkgs = Vec::with_capacity(packages.len());
    for raw in packages {
        safe_pkgs.push(validate_package_name(raw)?);
    }
    let script = build_smart_install_script(&safe_pkgs, update_index);
    let need_sudo = !host.username.eq_ignore_ascii_case("root");
    exec_command(host, &script, None, need_sudo, Some(Duration::from_secs(600))).await
}

/// Read a remote UTF-8 file (optionally restricted to 1-based inclusive line range).
pub async fn read_remote_file(
    host: &SshHostConfig,
    path: &str,
    start_line: Option<u64>,
    end_line: Option<u64>,
) -> Result<String> {
    let path = path.trim();
    if path.is_empty() {
        bail!("remote file path is required");
    }
    let q = shell_quote(path);
    let cmd = match (start_line, end_line) {
        (Some(s), Some(e)) => format!("sed -n '{},{}p' -- {q}", s.max(1), e.max(s.max(1))),
        (Some(s), None) => format!("sed -n '{},$p' -- {q}", s.max(1)),
        (None, Some(e)) => format!("sed -n '1,{}p' -- {q}", e.max(1)),
        (None, None) => format!("cat -- {q}"),
    };
    let (res, _) = exec_command(host, &cmd, None, false, Some(Duration::from_secs(30))).await?;
    if res.exit_code != 0 {
        bail!(
            "Failed to read {} on {}: {}",
            path,
            host.name,
            if res.stderr.trim().is_empty() {
                format!("exit code {}", res.exit_code)
            } else {
                res.stderr.trim().to_string()
            }
        );
    }
    Ok(res.stdout)
}

/// Create or overwrite a remote file cleanly using base64 stdin streaming.
pub async fn write_remote_file(
    host: &SshHostConfig,
    path: &str,
    content: &str,
    use_sudo: bool,
) -> Result<String> {
    let path = path.trim();
    if path.is_empty() {
        bail!("remote file path is required");
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(content.as_bytes());
    let q = shell_quote(path);
    let cmd = if use_sudo && !host.username.eq_ignore_ascii_case("root") {
        // Embed base64 safely via a quoted heredoc when sudo consumes stdin for the password.
        format!(
            "mkdir -p -- \"$(dirname -- {q})\" && printf '%s' {} | base64 -d > {q}",
            shell_quote(&encoded)
        )
    } else {
        format!("mkdir -p -- \"$(dirname -- {q})\" && base64 -d > {q}")
    };
    let (res, _) = if use_sudo && !host.username.eq_ignore_ascii_case("root") {
        exec_command(host, &cmd, None, true, Some(Duration::from_secs(30))).await?
    } else {
        exec_raw(host, &cmd, Some(encoded.as_bytes()), Duration::from_secs(30)).await?
    };
    if res.exit_code != 0 {
        bail!(
            "Failed to write {} on {}: {}",
            path,
            host.name,
            if res.stderr.trim().is_empty() {
                format!("exit code {}", res.exit_code)
            } else {
                res.stderr.trim().to_string()
            }
        );
    }
    Ok(format!(
        "Wrote {} bytes to {}:{}",
        content.len(),
        host.name,
        path
    ))
}

// ====================================================================== Interactive SSH PTY

enum SshTermCmd {
    Input(Vec<u8>),
    Resize(u16, u16),
    Close,
}

/// Interactive remote SSH PTY session compatible with Star Code's xterm.js `/ws/terminal` route.
pub struct SshTerminalSession {
    cmd_tx: mpsc::UnboundedSender<SshTermCmd>,
}

impl SshTerminalSession {
    pub async fn spawn(
        host: &SshHostConfig,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PtyOutput>, String, Option<String>)> {
        let cols = cols.max(10);
        let rows = rows.max(4);
        let (session, fingerprint) = connect_and_auth(host).await?;
        let mut channel = session
            .channel_open_session()
            .await
            .context("failed to open SSH terminal channel")?;
        channel
            .request_pty(true, "xterm-256color", cols as u32, rows as u32, 0, 0, &[])
            .await
            .context("failed to allocate remote PTY")?;
        channel
            .request_shell(true)
            .await
            .context("failed to start remote interactive shell")?;

        if let Some(dir) = host
            .default_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let cd_cmd = format!("cd {} && clear\n", shell_quote(dir));
            let _ = channel.data(cd_cmd.as_bytes()).await;
        }

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<SshTermCmd>();
        let (out_tx, out_rx) = mpsc::unbounded_channel::<PtyOutput>();

        tokio::spawn(async move {
            let mut exit_code: i32 = 0;
            loop {
                tokio::select! {
                    biased;
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(SshTermCmd::Input(bytes)) => {
                                if !bytes.is_empty() && channel.data(&bytes[..]).await.is_err() {
                                    break;
                                }
                            }
                            Some(SshTermCmd::Resize(c, r)) => {
                                let _ = channel.window_change(c as u32, r as u32, 0, 0).await;
                            }
                            Some(SshTermCmd::Close) | None => {
                                let _ = channel.close().await;
                                break;
                            }
                        }
                    }
                    msg = channel.wait() => {
                        match msg {
                            Some(ChannelMsg::Data { data }) => {
                                if out_tx.send(PtyOutput::Data(data.to_vec())).is_err() {
                                    break;
                                }
                            }
                            Some(ChannelMsg::ExtendedData { data, .. }) => {
                                if out_tx.send(PtyOutput::Data(data.to_vec())).is_err() {
                                    break;
                                }
                            }
                            Some(ChannelMsg::ExitStatus { exit_status }) => {
                                exit_code = exit_status as i32;
                            }
                            Some(ChannelMsg::Close) | None => break,
                            _ => {}
                        }
                    }
                }
            }
            let _ = session
                .disconnect(Disconnect::ByApplication, "", "en")
                .await;
            let _ = out_tx.send(PtyOutput::Exit(exit_code));
        });

        let label = format!("{}@{}", host.username, host.name);
        Ok((Self { cmd_tx }, out_rx, label, fingerprint))
    }

    pub fn write(&self, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        self.cmd_tx
            .send(SshTermCmd::Input(data.to_vec()))
            .map_err(|_| anyhow!("SSH terminal session is closed"))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let _ = self
            .cmd_tx
            .send(SshTermCmd::Resize(cols.max(10), rows.max(4)));
        Ok(())
    }

    pub fn close(&self) {
        let _ = self.cmd_tx.send(SshTermCmd::Close);
    }
}

impl Drop for SshTerminalSession {
    fn drop(&mut self) {
        self.close();
    }
}

// ====================================================================== ~/.ssh/config discovery

/// Parse `~/.ssh/config` for non-wildcard host aliases so users can import them in one click.
pub fn discover_ssh_config_hosts() -> Vec<SshConfigCandidate> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let path = home.join(".ssh").join("config");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_ssh_config(&raw)
}

pub fn parse_ssh_config(raw: &str) -> Vec<SshConfigCandidate> {
    let mut out = Vec::new();
    let mut current: Option<SshConfigCandidate> = None;

    let flush = |cur: &mut Option<SshConfigCandidate>, out: &mut Vec<SshConfigCandidate>| {
        if let Some(mut c) = cur.take() {
            if c.host.is_empty() {
                c.host = c.alias.clone();
            }
            if c.username.is_empty() {
                c.username = std::env::var("USERNAME")
                    .or_else(|_| std::env::var("USER"))
                    .unwrap_or_else(|_| "root".into());
            }
            if !c.alias.is_empty() && !c.host.is_empty() {
                out.push(c);
            }
        }
    };

    for line in raw.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let key = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let val = parts.next().unwrap_or("").trim().trim_start_matches('=').trim();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "host" => {
                flush(&mut current, &mut out);
                let first_alias = val.split_whitespace().next().unwrap_or("");
                if !first_alias.is_empty()
                    && !first_alias.contains('*')
                    && !first_alias.contains('?')
                    && !first_alias.starts_with('!')
                {
                    current = Some(SshConfigCandidate {
                        alias: first_alias.to_string(),
                        host: String::new(),
                        port: 22,
                        username: String::new(),
                        private_key_path: None,
                    });
                }
            }
            "hostname" => {
                if let Some(c) = current.as_mut() {
                    c.host = val.to_string();
                }
            }
            "user" => {
                if let Some(c) = current.as_mut() {
                    c.username = val.to_string();
                }
            }
            "port" => {
                if let (Some(c), Ok(p)) = (current.as_mut(), val.parse::<u16>()) {
                    if p > 0 {
                        c.port = p;
                    }
                }
            }
            "identityfile" => {
                if let Some(c) = current.as_mut() {
                    if c.private_key_path.is_none() {
                        c.private_key_path = Some(val.trim_matches('"').to_string());
                    }
                }
            }
            _ => {}
        }
    }
    flush(&mut current, &mut out);
    out
}

/// Helper to check whether a local SSH key file exists at `path`.
pub fn key_file_exists(path: &str) -> bool {
    let p = expand_tilde(path);
    Path::new(&p).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_handles_single_quotes_and_spaces() {
        assert_eq!(shell_quote("/var/www/my app"), "'/var/www/my app'");
        assert_eq!(shell_quote("it's ok"), "'it'\\''s ok'");
    }

    #[test]
    fn package_validation_blocks_injection() {
        assert_eq!(validate_package_name("nginx").unwrap(), "nginx");
        assert_eq!(validate_package_name("docker.io").unwrap(), "docker.io");
        assert_eq!(validate_package_name("g++").unwrap(), "g++");
        assert!(validate_package_name("").is_err());
        assert!(validate_package_name("-y").is_err());
        assert!(validate_package_name("nginx; rm -rf /").is_err());
        assert!(validate_package_name("$(whoami)").is_err());
    }

    #[test]
    fn parses_ssh_config_entries_and_skips_wildcards() {
        let cfg = r#"
# Global defaults
Host *
    ServerAliveInterval 60

Host prod-vps
    HostName 203.0.113.10
    User root
    Port 2222
    IdentityFile ~/.ssh/id_ed25519

Host staging
    HostName 10.0.0.5
    User ubuntu
"#;
        let items = parse_ssh_config(cfg);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].alias, "prod-vps");
        assert_eq!(items[0].host, "203.0.113.10");
        assert_eq!(items[0].username, "root");
        assert_eq!(items[0].port, 2222);
        assert_eq!(items[0].private_key_path.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(items[1].alias, "staging");
        assert_eq!(items[1].port, 22);
    }

    #[test]
    fn smart_install_script_includes_fallbacks_repairs_and_safe_quoting() {
        let pkgs = vec![
            "fastfetch".to_string(),
            "neofetch".to_string(),
            "btop".to_string(),
            "tailscale".to_string(),
        ];
        let script = build_smart_install_script(&pkgs, true);
        assert!(script.contains("install_fastfetch_fallback"));
        assert!(script.contains("install_neofetch_fallback"));
        assert!(script.contains("install_docker_fallback"));
        assert!(script.contains("install_tailscale_fallback"));
        assert!(script.contains("DPkg::Lock::Timeout=60"));
        assert!(script.contains("dpkg --configure -a"));
        assert!(script.contains("verify_installed"));
        assert!(script.contains("'fastfetch' 'neofetch' 'btop' 'tailscale'"));
        assert!(script.contains("if [ \"1\" = \"1\" ]; then"));
        // Verify balanced single-quote / brace expansion has no unescaped format remnants
        assert!(!script.contains("{{"));
        assert!(!script.contains("}}"));
    }
}
