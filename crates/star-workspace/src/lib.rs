pub mod files;
pub mod git;
pub mod hub;
pub mod instructions;
pub mod process;
pub mod pty;
pub mod ssh;
pub mod telemetry;
pub mod terminal;
pub mod vault;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub use files::{list_workspace_files, search_workspace_files};
pub use git::{
    capture_checkpoint, create_worktree, inspect_diff, remove_worktree, rollback_checkpoint,
};
pub use hub::{
    create_skill, delete_skill_by_id, discover_external_connectors, discover_skills,
    inspect_project_prs,
};
pub use instructions::{
    DEFAULT_MAX_RULE_BYTES, LoadedRule, SkillSummary, WorkspaceInstructions,
    discover_workspace_instructions, find_repo_root, load_skill_by_name, normalize_workspace_key,
};
pub use process::JobGuard;
pub use pty::{PtyOutput, PtySession, ShellInfo, available_shells};
pub use ssh::SshTerminalSession;
pub use telemetry::TelemetryMonitor;
pub use terminal::{TerminalEvent, run_terminal_command};
pub use vault::SecretVault;

/// Friendly name of the active OS file manager (e.g. `"File Pilot"`, `"File Explorer"`, `"Finder"`).
pub fn detect_file_manager_name() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Some(exe) = win_shell::detect_custom_file_manager_exe() {
            return win_shell::friendly_file_manager_name(&exe);
        }
        "File Explorer".to_string()
    }
    #[cfg(target_os = "macos")]
    {
        "Finder".to_string()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "Files".to_string()
    }
}

/// Open a directory or file in the user's default file manager (respecting Windows third-party
/// file managers such as File Pilot, falling back to native shell open / File Explorer).
pub fn open_in_file_explorer(path: &Path) -> Result<()> {
    let target = if path.exists() {
        path.to_path_buf()
    } else {
        std::env::current_dir().context("resolve current directory")?
    };

    #[cfg(target_os = "windows")]
    {
        // Prefer the user's configured default directory file manager (e.g. File Pilot) directly
        // when opening a folder, otherwise delegate to Windows Shell (`ShellExecuteW` -> explorer).
        if target.is_dir() {
            if let Some(exe) = win_shell::detect_custom_file_manager_exe() {
                if std::process::Command::new(&exe).arg(&target).spawn().is_ok() {
                    return Ok(());
                }
            }
        }
        if win_shell::shell_open_path(&target) {
            return Ok(());
        }
        std::process::Command::new("explorer.exe")
            .arg(&target)
            .spawn()
            .with_context(|| format!("failed to open File Explorer at {}", target.display()))?;
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&target)
            .spawn()
            .with_context(|| format!("failed to open Finder at {}", target.display()))?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .with_context(|| format!("failed to open file manager at {}", target.display()))?;
    }

    Ok(())
}

/// Open a native OS folder selection dialog and return the chosen directory path (or `None` if cancelled).
pub fn pick_folder(initial_dir: Option<&Path>) -> Result<Option<PathBuf>> {
    pick_folder_with_owner(initial_dir, None)
}

/// Open a native OS folder selection dialog optionally owned by a native window handle.
/// When `owner_hwnd` is provided on Windows, the caller must invoke this on the UI STA thread
/// that owns `owner_hwnd` so the dialog stays modal and strictly on top of the app window.
pub fn pick_folder_with_owner(
    initial_dir: Option<&Path>,
    owner_hwnd: Option<isize>,
) -> Result<Option<PathBuf>> {
    #[cfg(target_os = "windows")]
    {
        if owner_hwnd.is_some() {
            win_shell::pick_folder_dialog_sta(initial_dir, owner_hwnd)
        } else {
            // Spawn a dedicated fresh OS thread so COM STA initialization never collides with
            // an MTA-initialized tokio blocking worker thread.
            let initial_owned = initial_dir.map(|p| p.to_path_buf());
            std::thread::Builder::new()
                .name("star-folder-picker".into())
                .spawn(move || win_shell::pick_folder_dialog_sta(initial_owned.as_deref(), None))
                .context("spawn folder picker thread")?
                .join()
                .map_err(|_| anyhow::anyhow!("folder picker thread panicked"))?
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (initial_dir, owner_hwnd);
        Ok(None)
    }
}

#[cfg(target_os = "windows")]
mod win_shell {
    use anyhow::{Result, anyhow};
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
        IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH, ShellExecuteW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};

    fn read_hkcu_default_string(subkey: &str) -> Option<String> {
        let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let mut size: u32 = 0;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        if rc.0 != 0 || size < 2 {
            return None;
        }
        let mut buf: Vec<u16> = vec![0; (size as usize + 1) / 2];
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size),
            )
        };
        if rc.0 != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    /// Extract the executable path from a Windows shell command line like
    /// `"C:\Users\...\FPilot.exe" "%1"`.
    pub(crate) fn extract_exe_from_command(cmd: &str) -> Option<PathBuf> {
        let trimmed = cmd.trim();
        let raw = if let Some(rest) = trimmed.strip_prefix('"') {
            rest.split('"').next()?
        } else {
            trimmed.split_whitespace().next()?
        };
        let p = PathBuf::from(raw.trim());
        if p.is_file() { Some(p) } else { None }
    }

    pub(crate) fn detect_custom_file_manager_exe() -> Option<PathBuf> {
        // 1. Check user's Windows Directory\shell\open\command (used by File Pilot, Files, DOpus, etc.).
        for key in [
            "Software\\Classes\\Directory\\shell\\open\\command",
            "Software\\Classes\\Folder\\shell\\open\\command",
        ] {
            if let Some(cmd) = read_hkcu_default_string(key) {
                if let Some(exe) = extract_exe_from_command(&cmd) {
                    let lower = exe.to_string_lossy().to_ascii_lowercase();
                    if !lower.ends_with("\\explorer.exe") {
                        return Some(exe);
                    }
                }
            }
        }
        None
    }

    pub(crate) fn friendly_file_manager_name(exe: &Path) -> String {
        let lower = exe.to_string_lossy().to_ascii_lowercase();
        if lower.contains("fpilot") || lower.contains("filepilot") {
            return "File Pilot".to_string();
        }
        if lower.contains("onecommander") {
            return "OneCommander".to_string();
        }
        if lower.contains("dopus") {
            return "Directory Opus".to_string();
        }
        if lower.contains("sigma") {
            return "Sigma File Manager".to_string();
        }
        if lower.contains("files.exe") || lower.contains("files.app") {
            return "Files".to_string();
        }
        exe.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "File Explorer".to_string())
    }

    pub(crate) fn shell_open_path(path: &Path) -> bool {
        let wide: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let res = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        (res.0 as isize) > 32
    }

    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    pub(crate) fn pick_folder_dialog_sta(
        initial_dir: Option<&Path>,
        owner_hwnd: Option<isize>,
    ) -> Result<Option<PathBuf>> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let _guard = if hr.is_ok() { Some(ComGuard) } else { None };

            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| anyhow!("failed to create folder dialog: {e}"))?;

            let opts = dialog
                .GetOptions()
                .map_err(|e| anyhow!("GetOptions failed: {e}"))?;
            dialog
                .SetOptions(
                    opts | FOS_PICKFOLDERS
                        | FOS_FORCEFILESYSTEM
                        | FOS_PATHMUSTEXIST
                        | FOS_NOCHANGEDIR,
                )
                .map_err(|e| anyhow!("SetOptions failed: {e}"))?;
            let _ = dialog.SetTitle(w!("Select Project Folder"));
            let _ = dialog.SetOkButtonLabel(w!("Select Folder"));

            let start_dir = initial_dir
                .filter(|p| p.is_dir())
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("USERPROFILE").map(|home| {
                        let docs = PathBuf::from(&home).join("Documents");
                        if docs.is_dir() { docs } else { PathBuf::from(home) }
                    })
                });

            if let Some(dir) = start_dir.filter(|p| p.exists()) {
                let wide: Vec<u16> = dir
                    .as_os_str()
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                    PCWSTR(wide.as_ptr()),
                    None,
                ) {
                    if initial_dir.is_some_and(|p| p.is_dir()) {
                        let _ = dialog.SetFolder(&item);
                    } else {
                        let _ = dialog.SetDefaultFolder(&item);
                    }
                }
            }

            let owner = owner_hwnd
                .filter(|&h| h != 0)
                .map(|h| HWND(h as *mut core::ffi::c_void));

            match dialog.Show(owner) {
                Ok(()) => {}
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
                Err(e) => return Err(anyhow!("folder picker failed: {e}")),
            }

            let item = dialog
                .GetResult()
                .map_err(|e| anyhow!("GetResult failed: {e}"))?;
            let raw = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|e| anyhow!("GetDisplayName failed: {e}"))?;
            let path = raw
                .to_string()
                .map_err(|e| anyhow!("invalid UTF-16 path: {e}"))?;
            CoTaskMemFree(Some(raw.0 as *const core::ffi::c_void));
            Ok(Some(PathBuf::from(path)))
        }
    }
}
