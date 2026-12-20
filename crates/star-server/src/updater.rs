//! Built-in GitHub Releases auto-updater (`stable` version tags + `nightly` rolling `main` builds)
//! with SHA-256 verification (`ring::digest::SHA256`), atomic Windows `.exe` + `web/` self-swap,
//! and live GitHub repository/release metrics for the Owner Dashboard.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use ring::digest::{Context as ShaContext, SHA256};
use serde_json::{Value, json};
use star_protocol::{InstallUpdateResult, UpdateCheckResult};

pub const DEFAULT_GITHUB_REPO: &str = "hidesname/starcode";
const BUILD_COMMIT_SHA: Option<&str> = option_env!("STAR_CODE_BUILD_SHA");

pub fn github_repo() -> String {
    std::env::var("STAR_CODE_UPDATE_REPO")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.contains('/'))
        .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string())
}

/// Remove any leftover `Star Code.exe.old*` / `WebView2Loader.dll.old*` backups and stale
/// `stage-*` update directories created during previous in-app self-updates.
pub fn cleanup_old_binary(app_root: &Path, data_dir: &Path) {
    sweep_old_binaries_in(app_root);
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir != app_root {
                sweep_old_binaries_in(dir);
            }
        }
    }
    let updates_dir = data_dir.join("updates");
    if let Ok(rd) = std::fs::read_dir(&updates_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("stage-") && entry.path().is_dir() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

fn sweep_old_binaries_in(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("star code.exe.old")
            || name.starts_with("star-code.exe.old")
            || name.starts_with("webview2loader.dll.old")
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

struct StagingGuard(PathBuf);

impl Drop for StagingGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Determine the current build's short Git commit SHA (from compile-time env or local `.git/HEAD`).
pub fn current_commit_sha(app_root: &Path) -> Option<String> {
    if let Some(sha) = BUILD_COMMIT_SHA.map(str::trim).filter(|s| s.len() >= 7) {
        return Some(sha.chars().take(12).collect());
    }
    let git_entry = app_root.join(".git");
    let git_dir = if git_entry.is_dir() {
        git_entry
    } else if git_entry.is_file() {
        let raw = std::fs::read_to_string(&git_entry).ok()?;
        let rel = raw.trim().strip_prefix("gitdir:")?.trim();
        let p = PathBuf::from(rel);
        if p.is_absolute() { p } else { app_root.join(p) }
    } else {
        return None;
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(ref_name) = head.strip_prefix("ref:") {
        let ref_path = git_dir.join(ref_name.trim());
        if let Ok(sha) = std::fs::read_to_string(ref_path) {
            let s = sha.trim();
            if s.len() >= 7 {
                return Some(s.chars().take(12).collect());
            }
        }
        return None;
    }
    if head.len() >= 7 {
        Some(head.chars().take(12).collect())
    } else {
        None
    }
}

/// Parse a semver tuple `(major, minor, patch)` from strings like `"v0.2.1"` or `"0.3.0-nightly"`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(a), Some(b)) => b.cmp(&a) == Ordering::Greater,
        _ => false,
    }
}

fn pick_windows_asset(assets: &[Value]) -> (Option<String>, Option<String>, Option<u64>, Option<String>) {
    let mut download_url = None;
    let mut asset_name = None;
    let mut asset_size = None;
    let mut checksum_url = None;

    for a in assets {
        let name = a.get("name").and_then(Value::as_str).unwrap_or("");
        let url = a.get("browser_download_url").and_then(Value::as_str).unwrap_or("");
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.contains("sha256") || lower.ends_with(".sha256") {
            checksum_url = Some(url.to_string());
            continue;
        }
        if lower.contains("windows") && lower.ends_with(".zip") {
            download_url = Some(url.to_string());
            asset_name = Some(name.to_string());
            asset_size = a.get("size").and_then(Value::as_u64);
        } else if download_url.is_none() && (lower.ends_with(".zip") || lower.ends_with(".exe")) {
            download_url = Some(url.to_string());
            asset_name = Some(name.to_string());
            asset_size = a.get("size").and_then(Value::as_u64);
        }
    }
    (download_url, asset_name, asset_size, checksum_url)
}

fn extract_commit_from_release(rel: &Value) -> Option<String> {
    if let Some(body) = rel.get("body").and_then(Value::as_str) {
        for line in body.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed
                .strip_prefix("Commit:")
                .or_else(|| trimmed.strip_prefix("commit:"))
                .or_else(|| trimmed.strip_prefix("**Commit:**"))
            {
                let tok = rest.trim().trim_matches('`').split_whitespace().next().unwrap_or("");
                if tok.len() >= 7 && tok.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Some(tok.chars().take(12).collect());
                }
            }
        }
    }
    rel.get("target_commitish")
        .and_then(Value::as_str)
        .filter(|s| s.len() >= 7 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|s| s.chars().take(12).collect())
}

fn gh_get(http: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
    let mut rb = http
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(15));
    if let Ok(tok) = std::env::var("GITHUB_TOKEN") {
        let t = tok.trim();
        if !t.is_empty() {
            rb = rb.bearer_auth(t);
        }
    }
    rb
}

/// Check GitHub Releases (and `main` commit for `nightly` channel) for a newer Star Code update.
pub async fn check_for_updates(
    http: &reqwest::Client,
    app_root: &Path,
    channel: &str,
) -> Result<UpdateCheckResult> {
    let channel = if channel.eq_ignore_ascii_case("nightly") {
        "nightly"
    } else {
        "stable"
    };
    let repo = github_repo();
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let current_commit = current_commit_sha(app_root);

    let list_url = format!("https://api.github.com/repos/{repo}/releases?per_page=15");
    let resp = gh_get(http, &list_url)
        .send()
        .await
        .context("contacting GitHub Releases API")?;

    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        bail!("GitHub Releases API returned HTTP {code}: {}", crate::updater::trim_err(&body));
    }
    let releases: Vec<Value> = resp.json().await.unwrap_or_default();

    let chosen = if channel == "nightly" {
        releases
            .iter()
            .find(|r| {
                r.get("tag_name")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.eq_ignore_ascii_case("nightly"))
            })
            .or_else(|| {
                releases
                    .iter()
                    .find(|r| r.get("prerelease").and_then(Value::as_bool).unwrap_or(false))
            })
            .or_else(|| releases.first())
    } else {
        releases
            .iter()
            .find(|r| {
                !r.get("draft").and_then(Value::as_bool).unwrap_or(false)
                    && !r.get("prerelease").and_then(Value::as_bool).unwrap_or(false)
            })
    };

    if let Some(rel) = chosen {
        let tag = rel.get("tag_name").and_then(Value::as_str).unwrap_or("").to_string();
        let published_at = rel.get("published_at").and_then(Value::as_str).map(str::to_string);
        let release_url = rel.get("html_url").and_then(Value::as_str).map(str::to_string);
        let release_notes = rel.get("body").and_then(Value::as_str).map(|s| s.trim().to_string());
        let assets = rel.get("assets").and_then(Value::as_array).cloned().unwrap_or_default();
        let (download_url, asset_name, asset_size_bytes, checksum_url) = pick_windows_asset(&assets);
        let latest_commit = extract_commit_from_release(rel);

        let update_available = if channel == "nightly" {
            match (&current_commit, &latest_commit) {
                (Some(cur), Some(lat)) => !lat.starts_with(cur) && !cur.starts_with(lat),
                _ => download_url.is_some() && !tag.is_empty(),
            }
        } else {
            is_newer_version(&current_version, &tag)
        };

        let can_self_update = cfg!(windows) && download_url.is_some();
        let latest_version = if tag.eq_ignore_ascii_case("nightly") {
            latest_commit
                .as_deref()
                .map(|c| format!("nightly ({})", &c[..c.len().min(7)]))
                .or_else(|| Some("nightly".into()))
        } else {
            Some(tag.trim_start_matches(['v', 'V']).to_string())
        };

        return Ok(UpdateCheckResult {
            current_version,
            current_commit,
            channel: channel.to_string(),
            update_available,
            latest_version,
            latest_tag: Some(tag),
            latest_commit,
            published_at,
            release_url,
            download_url,
            checksum_url,
            asset_name,
            asset_size_bytes,
            release_notes,
            can_self_update,
            note: None,
        });
    }

    // No GitHub Releases published yet: check latest commit on `main` so owner/users get honest feedback.
    let mut latest_commit: Option<String> = None;
    let mut commit_url: Option<String> = None;
    let commit_api = format!("https://api.github.com/repos/{repo}/commits/main");
    if let Ok(r) = gh_get(http, &commit_api).send().await {
        if r.status().is_success() {
            if let Ok(v) = r.json::<Value>().await {
                latest_commit = v
                    .get("sha")
                    .and_then(Value::as_str)
                    .map(|s| s.chars().take(12).collect());
                commit_url = v.get("html_url").and_then(Value::as_str).map(str::to_string);
            }
        }
    }

    let ahead = match (&current_commit, &latest_commit) {
        (Some(cur), Some(lat)) => !lat.starts_with(cur) && !cur.starts_with(lat),
        _ => false,
    };

    Ok(UpdateCheckResult {
        current_version,
        current_commit,
        channel: channel.to_string(),
        update_available: channel == "nightly" && ahead,
        latest_version: latest_commit
            .as_deref()
            .map(|c| format!("main@{}", &c[..c.len().min(7)])),
        latest_tag: None,
        latest_commit,
        published_at: None,
        release_url: commit_url.or_else(|| Some(format!("https://github.com/{repo}/releases"))),
        download_url: None,
        checksum_url: None,
        asset_name: None,
        asset_size_bytes: None,
        release_notes: None,
        can_self_update: false,
        note: Some(if channel == "stable" {
            "No stable GitHub Release tags published yet. Push a tag like v0.2.1 (or switch channel to Latest (main)) to enable 1-click updates.".into()
        } else {
            "Waiting for the GitHub Actions release build on `main` to finish publishing its Windows bundle.".into()
        }),
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut ctx = ShaContext::new(&SHA256);
    ctx.update(bytes);
    let digest = ctx.finish();
    let mut out = String::with_capacity(64);
    for b in digest.as_ref() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn parse_checksum_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim().to_ascii_lowercase();
    for line in sums_text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            let hash = parts[0].trim();
            let file = parts[1].trim().trim_start_matches('*').to_ascii_lowercase();
            if hash.len() == 64
                && hash.chars().all(|c| c.is_ascii_hexdigit())
                && (file == target || file.ends_with(&format!("/{target}")))
            {
                return Some(hash.to_ascii_lowercase());
            }
        }
    }
    None
}

/// Download, SHA-256 verify, extract, and atomically swap `Star Code.exe` + `web/` on Windows.
pub async fn download_and_install_update(
    http: &reqwest::Client,
    app_root: &Path,
    data_dir: &Path,
    channel: &str,
) -> Result<InstallUpdateResult> {
    let info = check_for_updates(http, app_root, channel).await?;
    let download_url = info.download_url.clone().ok_or_else(|| {
        anyhow!(
            "{}",
            info.note
                .unwrap_or_else(|| "No downloadable release package found for this platform.".into())
        )
    })?;
    let asset_name = info
        .asset_name
        .clone()
        .unwrap_or_else(|| "star-code-windows-x64.zip".into());

    let staging = data_dir
        .join("updates")
        .join(format!("stage-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&staging)
        .await
        .context("creating update staging dir")?;
    let staging_guard = StagingGuard(staging.clone());

    // 1. Download archive bytes over HTTPS
    let resp = http
        .get(&download_url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .context("downloading Star Code update package")?;
    if !resp.status().is_success() {
        bail!("Download failed with HTTP {}", resp.status().as_u16());
    }
    let bytes = resp.bytes().await.context("reading update bytes")?;
    if bytes.len() < 1024 {
        bail!("Downloaded update package appears truncated ({} bytes)", bytes.len());
    }

    // 2. Verify SHA-256 checksum when SHA256SUMS.txt is attached to the release
    if let Some(ref sum_url) = info.checksum_url {
        let sum_resp = http
            .get(sum_url)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .context("downloading SHA256SUMS.txt")?;
        if sum_resp.status().is_success() {
            let text = sum_resp.text().await.unwrap_or_default();
            if let Some(expected) = parse_checksum_for_asset(&text, &asset_name) {
                let actual = sha256_hex(&bytes);
                if actual != expected {
                    bail!("SHA-256 checksum mismatch! Expected {expected}, got {actual}. Update aborted.");
                }
            }
        }
    }

    let archive_path = staging.join(&asset_name);
    tokio::fs::write(&archive_path, &bytes)
        .await
        .context("writing downloaded update archive")?;

    let extract_dir = staging.join("extracted");
    tokio::fs::create_dir_all(&extract_dir).await?;

    if asset_name.to_ascii_lowercase().ends_with(".zip") {
        extract_zip(&archive_path, &extract_dir).await?;
    } else if asset_name.to_ascii_lowercase().ends_with(".exe") {
        tokio::fs::copy(&archive_path, extract_dir.join("Star Code.exe")).await?;
    } else {
        bail!("Unsupported update archive format: {asset_name}");
    }

    // Locate extracted binary, optional `WebView2Loader.dll`, & `web/` directory (flat or 1-level nested).
    let payload = find_extracted_payload(&extract_dir);
    let new_exe = payload.exe.ok_or_else(|| {
        anyhow!("Update archive did not contain 'Star Code.exe' (or 'star-code.exe')")
    })?;

    // Swap the executable FIRST using a unique `.old.<pid>.<id>` backup name so we never collide
    // with a still-locked `.old` file and never leave `web/` mismatched if replacing the exe fails.
    let target_exe = app_root.join("Star Code.exe");
    let exe_backup = swap_file_atomic(&target_exe, &new_exe, "Star Code.exe")?;

    if let Some(ref src_dll) = payload.webview2_dll {
        let target_dll = app_root.join("WebView2Loader.dll");
        if let Err(err) = swap_file_atomic(&target_dll, src_dll, "WebView2Loader.dll") {
            rollback_swap(&target_exe, exe_backup.as_deref());
            return Err(err);
        }
    }

    if let Some(ref src_web) = payload.web {
        let dst_web = app_root.join("web");
        if let Err(err) = copy_dir_recursive(src_web, &dst_web)
            .with_context(|| format!("updating web assets in {}", dst_web.display()))
        {
            rollback_swap(&target_exe, exe_backup.as_deref());
            return Err(err);
        }
    }

    // Clean staging immediately before spawning the replacement process.
    drop(staging_guard);

    // Launch the freshly installed desktop app with `--wait-pid <current_pid>` so it waits for
    // this instance to exit cleanly before binding port 7410, opening WebView2, and sweeping `.old` files.
    let restarted = spawn_relaunch(&target_exe, app_root, std::process::id());
    if restarted {
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_millis(450)).await;
            std::process::exit(0);
        });
    }

    Ok(InstallUpdateResult {
        ok: true,
        message: if restarted {
            format!(
                "Updated to {} — relaunching Star Code…",
                info.latest_version.as_deref().unwrap_or("latest")
            )
        } else {
            "Update installed. Please restart Star Code to use the new version.".into()
        },
        restarted,
        installed_version: info.latest_version,
    })
}

async fn extract_zip(archive: &Path, dest: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut tar = tokio::process::Command::new("tar.exe");
        tar.args([
            "-xf",
            &archive.to_string_lossy(),
            "-C",
            &dest.to_string_lossy(),
        ]);
        tar.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        if let Ok(st) = tar.status().await {
            if st.success() {
                return Ok(());
            }
        }
        let mut ps = tokio::process::Command::new("powershell");
        ps.args([
            "-NoProfile",
            "-Command",
            &format!(
                "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                archive.to_string_lossy().replace('\'', "''"),
                dest.to_string_lossy().replace('\'', "''")
            ),
        ]);
        ps.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        let st = ps.status().await.context("extracting zip via PowerShell")?;
        if !st.success() {
            bail!("Failed to extract update archive");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let st = tokio::process::Command::new("unzip")
            .args(["-o", &archive.to_string_lossy(), "-d", &dest.to_string_lossy()])
            .status()
            .await?;
        if !st.success() {
            bail!("Failed to extract update archive");
        }
        Ok(())
    }
}

struct ExtractedPayload {
    exe: Option<PathBuf>,
    web: Option<PathBuf>,
    webview2_dll: Option<PathBuf>,
}

fn find_extracted_payload(root: &Path) -> ExtractedPayload {
    let check_dir = |d: &Path| -> ExtractedPayload {
        let exe = ["Star Code.exe", "star-code.exe"]
            .iter()
            .map(|n| d.join(n))
            .find(|p| p.is_file());
        let web = {
            let w = d.join("web");
            if w.join("index.html").is_file() { Some(w) } else { None }
        };
        let webview2_dll = {
            let dll = d.join("WebView2Loader.dll");
            if dll.is_file() { Some(dll) } else { None }
        };
        ExtractedPayload {
            exe,
            web,
            webview2_dll,
        }
    };
    let top = check_dir(root);
    if top.exe.is_some() {
        return top;
    }
    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.flatten() {
            if entry.path().is_dir() {
                let nested = check_dir(&entry.path());
                if nested.exe.is_some() {
                    return ExtractedPayload {
                        exe: nested.exe,
                        web: nested.web.or(top.web),
                        webview2_dll: nested.webview2_dll.or(top.webview2_dll),
                    };
                }
            }
        }
    }
    top
}

/// Atomically replace `target` with `source` on Windows by renaming the active file to a unique
/// `.old.<pid>.<short_id>` backup first (so a locked legacy `.old` file can never cause `os error 5`).
fn swap_file_atomic(target: &Path, source: &Path, label: &str) -> Result<Option<PathBuf>> {
    let backup = if target.exists() {
        let parent = target
            .parent()
            .ok_or_else(|| anyhow!("target path has no parent directory: {}", target.display()))?;
        let file_name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(label);
        let short_id = &uuid::Uuid::new_v4().simple().to_string()[..8];
        let backup_path = parent.join(format!("{file_name}.old.{}.{short_id}", std::process::id()));
        if let Err(err) = std::fs::rename(target, &backup_path) {
            if err.kind() == std::io::ErrorKind::PermissionDenied {
                return Err(err).with_context(|| {
                    format!(
                        "Permission denied replacing {label} in {}. Close any other running Star Code windows or run StarCode-Setup-x64.exe to update",
                        parent.display()
                    )
                });
            }
            return Err(err).with_context(|| {
                format!(
                    "renaming active {label} to {}",
                    backup_path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                )
            });
        }
        Some(backup_path)
    } else {
        None
    };

    if let Err(err) = std::fs::copy(source, target) {
        rollback_swap(target, backup.as_deref());
        return Err(err).with_context(|| format!("installing new {label}"));
    }
    Ok(backup)
}

fn rollback_swap(target: &Path, backup: Option<&Path>) {
    if let Some(backup_path) = backup {
        let _ = std::fs::remove_file(target);
        let _ = std::fs::rename(backup_path, target);
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

fn spawn_relaunch(exe: &Path, cwd: &Path, wait_pid: u32) -> bool {
    let wait_arg = wait_pid.to_string();
    let mut cmd = std::process::Command::new(exe);
    cmd.current_dir(cwd).arg("--wait-pid").arg(&wait_arg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    match cmd.spawn() {
        Ok(_) => true,
        #[cfg(windows)]
        Err(err) if err.raw_os_error() == Some(740) => {
            // ERROR_ELEVATION_REQUIRED: caller is unelevated while `Star Code.exe` requests
            // `requireAdministrator`, so relaunch via ShellExecuteW ("runas") to trigger UAC cleanly.
            shell_execute_elevated(exe, cwd, &format!("--wait-pid {wait_arg}"))
        }
        Err(_) => false,
    }
}

#[cfg(windows)]
fn shell_execute_elevated(exe: &Path, cwd: &Path, args: &str) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }
    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }
    let verb = to_wide(OsStr::new("runas"));
    let file = to_wide(exe.as_os_str());
    let params = to_wide(OsStr::new(args));
    let dir = to_wide(cwd.as_os_str());
    let rc = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            dir.as_ptr(),
            1, // SW_SHOWNORMAL
        )
    };
    rc > 32
}

/// Fetch live GitHub repository + release download statistics directly from GitHub API
/// so the Owner Portal always has live download numbers even before/alongside VPS telemetry.
pub async fn fetch_github_owner_metrics(http: &reqwest::Client) -> Value {
    let repo = github_repo();
    let repo_url = format!("https://api.github.com/repos/{repo}");
    let rel_url = format!("https://api.github.com/repos/{repo}/releases?per_page=30");

    let (repo_res, rel_res) = tokio::join!(
        gh_get(http, &repo_url).send(),
        gh_get(http, &rel_url).send(),
    );

    let repo_json: Value = match repo_res {
        Ok(r) if r.status().is_success() => r.json().await.unwrap_or_else(|_| json!({})),
        _ => json!({}),
    };
    let releases_raw: Vec<Value> = match rel_res {
        Ok(r) if r.status().is_success() => r.json().await.unwrap_or_default(),
        _ => Vec::new(),
    };

    let mut total_downloads: u64 = 0;
    let mut releases_out = Vec::new();
    for rel in releases_raw {
        let mut rel_dl: u64 = 0;
        let mut assets_out = Vec::new();
        if let Some(assets) = rel.get("assets").and_then(Value::as_array) {
            for a in assets {
                let dl = a.get("download_count").and_then(Value::as_u64).unwrap_or(0);
                rel_dl += dl;
                assets_out.push(json!({
                    "name": a.get("name").and_then(Value::as_str).unwrap_or(""),
                    "downloads": dl,
                    "size": a.get("size").and_then(Value::as_u64).unwrap_or(0),
                }));
            }
        }
        total_downloads += rel_dl;
        releases_out.push(json!({
            "tag": rel.get("tag_name").and_then(Value::as_str).unwrap_or(""),
            "name": rel.get("name").and_then(Value::as_str).unwrap_or(""),
            "prerelease": rel.get("prerelease").and_then(Value::as_bool).unwrap_or(false),
            "publishedAt": rel.get("published_at").and_then(Value::as_str),
            "url": rel.get("html_url").and_then(Value::as_str),
            "downloads": rel_dl,
            "assets": assets_out,
        }));
    }

    json!({
        "repo": repo,
        "stars": repo_json.get("stargazers_count").and_then(Value::as_u64).unwrap_or(0),
        "forks": repo_json.get("forks_count").and_then(Value::as_u64).unwrap_or(0),
        "watchers": repo_json.get("subscribers_count").and_then(Value::as_u64).unwrap_or(0),
        "openIssues": repo_json.get("open_issues_count").and_then(Value::as_u64).unwrap_or(0),
        "totalDownloads": total_downloads,
        "releases": releases_out,
    })
}

fn trim_err(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() <= 240 {
        trimmed.to_string()
    } else {
        format!("{}...", &trimmed[..240])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_and_checksum_parsing() {
        assert!(is_newer_version("0.2.0", "v0.2.1"));
        assert!(is_newer_version("0.2.0", "0.3.0"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.2.1", "v0.2.0"));

        let h = sha256_hex(b"star code");
        assert_eq!(h.len(), 64);
        let sums = format!("{h}  star-code-windows-x64.zip\n");
        assert_eq!(
            parse_checksum_for_asset(&sums, "star-code-windows-x64.zip").as_deref(),
            Some(h.as_str())
        );
    }

    #[test]
    fn swap_file_atomic_uses_unique_backup_and_cleanup_sweeps_all() {
        let root = std::env::temp_dir().join(format!(
            "starcode-updater-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let data_dir = root.join(".star-data");
        let stale_stage = data_dir.join("updates").join("stage-stale123");
        std::fs::create_dir_all(&stale_stage).unwrap();
        std::fs::write(stale_stage.join("archive.zip"), b"stale").unwrap();

        let target = root.join("Star Code.exe");
        let legacy_old = root.join("Star Code.exe.old");
        let new_src = root.join("new-bin.exe");
        std::fs::write(&target, b"v0.2.0").unwrap();
        std::fs::write(&legacy_old, b"locked-legacy").unwrap();
        std::fs::write(&new_src, b"v0.2.3").unwrap();

        let backup = swap_file_atomic(&target, &new_src, "Star Code.exe")
            .unwrap()
            .expect("backup path created");
        assert_ne!(backup, legacy_old);
        assert_eq!(std::fs::read(&target).unwrap(), b"v0.2.3");
        assert_eq!(std::fs::read(&backup).unwrap(), b"v0.2.0");
        assert_eq!(std::fs::read(&legacy_old).unwrap(), b"locked-legacy");

        cleanup_old_binary(&root, &data_dir);
        assert!(!legacy_old.exists(), "legacy .old file should be removed");
        assert!(!backup.exists(), "unique .old.<pid>.<id> file should be removed");
        assert!(!stale_stage.exists(), "stale stage-* directory should be removed");
        assert!(target.exists(), "active Star Code.exe must remain untouched");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn find_extracted_payload_detects_exe_web_and_dll() {
        let root = std::env::temp_dir().join(format!(
            "starcode-payload-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let nested = root.join("star-code-windows-x64");
        std::fs::create_dir_all(nested.join("web")).unwrap();
        std::fs::write(nested.join("Star Code.exe"), b"exe").unwrap();
        std::fs::write(nested.join("WebView2Loader.dll"), b"dll").unwrap();
        std::fs::write(nested.join("web").join("index.html"), b"<html></html>").unwrap();

        let payload = find_extracted_payload(&root);
        assert_eq!(payload.exe, Some(nested.join("Star Code.exe")));
        assert_eq!(payload.web, Some(nested.join("web")));
        assert_eq!(payload.webview2_dll, Some(nested.join("WebView2Loader.dll")));

        let _ = std::fs::remove_dir_all(&root);
    }
}
