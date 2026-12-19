//! Native interactive PTY terminal sessions (Windows ConPTY via `kernel32.dll`).
//!
//! Spawns a real interactive shell (`pwsh` / `powershell` / `cmd` / `bash`) attached to a
//! headless Windows Pseudo Console (`CreatePseudoConsole`), supporting full VT100/ANSI/24-bit
//! color, arrow keys, Tab completion, Ctrl+C, interactive TUIs, and dynamic `ResizePseudoConsole`.

use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

/// Events emitted by an active PTY session to its WebSocket / UI client.
#[derive(Debug, Clone)]
pub enum PtyOutput {
    Data(Vec<u8>),
    Exit(i32),
}

/// Available shell descriptor for the terminal shell picker.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellInfo {
    pub id: String,
    pub label: String,
}

/// List interactive shells installed on this machine.
pub fn available_shells() -> Vec<ShellInfo> {
    #[cfg(windows)]
    {
        win_conpty::available_shells()
    }
    #[cfg(not(windows))]
    {
        vec![ShellInfo {
            id: "sh".into(),
            label: "Shell".into(),
        }]
    }
}

/// Handle to a running interactive PTY session. Dropping or closing terminates the shell
/// and releases the pseudo console cleanly.
pub struct PtySession {
    #[cfg(windows)]
    inner: std::sync::Arc<std::sync::Mutex<win_conpty::PtyControl>>,
    #[cfg(not(windows))]
    _unsupported: (),
}

impl PtySession {
    /// Spawn a new interactive shell inside a pseudo terminal at `cwd` with initial `cols × rows`.
    pub fn spawn(
        shell: Option<&str>,
        cwd: Option<&Path>,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PtyOutput>, String)> {
        #[cfg(windows)]
        {
            win_conpty::spawn_conpty(shell, cwd, cols.max(10), rows.max(4))
        }
        #[cfg(not(windows))]
        {
            let _ = (shell, cwd, cols, rows);
            Err(anyhow!("interactive PTY is only implemented for Windows ConPTY in this build"))
        }
    }

    /// Write raw UTF-8/VT input bytes (keystrokes, paste, Ctrl+C `\x03`, etc.) to the shell.
    pub fn write(&self, data: &[u8]) -> Result<()> {
        #[cfg(windows)]
        {
            win_conpty::write_pty(&self.inner, data)
        }
        #[cfg(not(windows))]
        {
            let _ = data;
            Ok(())
        }
    }

    /// Resize the pseudo console viewport (`cols × rows`).
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        #[cfg(windows)]
        {
            win_conpty::resize_pty(&self.inner, cols.max(10), rows.max(4))
        }
        #[cfg(not(windows))]
        {
            let _ = (cols, rows);
            Ok(())
        }
    }

    /// Terminate the shell process and close the pseudo console immediately.
    pub fn close(&self) {
        #[cfg(windows)]
        {
            win_conpty::close_pty(&self.inner);
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(windows)]
mod win_conpty {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::{Arc, Mutex};

    type Handle = isize;
    type Hpcon = isize;
    const INVALID_HANDLE_VALUE: Handle = -1;
    const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const INFINITE: u32 = 0xFFFF_FFFF;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: Handle,
        h_std_output: Handle,
        h_std_error: Handle,
    }

    #[repr(C)]
    struct StartupInfoExW {
        startup_info: StartupInfoW,
        lp_attribute_list: *mut c_void,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ProcessInformation {
        h_process: Handle,
        h_thread: Handle,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreatePipe(
            h_read_pipe: *mut Handle,
            h_write_pipe: *mut Handle,
            lp_pipe_attributes: *const c_void,
            n_size: u32,
        ) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut c_void,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn WriteFile(
            h_file: Handle,
            lp_buffer: *const c_void,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn CreatePseudoConsole(
            size: Coord,
            h_input: Handle,
            h_output: Handle,
            dw_flags: u32,
            ph_pc: *mut Hpcon,
        ) -> i32;
        fn ResizePseudoConsole(hpc: Hpcon, size: Coord) -> i32;
        fn ClosePseudoConsole(hpc: Hpcon);
        fn InitializeProcThreadAttributeList(
            lp_attribute_list: *mut c_void,
            dw_attribute_count: u32,
            dw_flags: u32,
            lp_size: *mut usize,
        ) -> i32;
        fn UpdateProcThreadAttribute(
            lp_attribute_list: *mut c_void,
            dw_flags: u32,
            attribute: usize,
            lp_value: *mut c_void,
            cb_size: usize,
            lp_previous_value: *mut c_void,
            lp_return_size: *mut usize,
        ) -> i32;
        fn DeleteProcThreadAttributeList(lp_attribute_list: *mut c_void);
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *const c_void,
            lp_thread_attributes: *const c_void,
            b_inherit_handles: i32,
            dw_creation_flags: u32,
            lp_environment: *const c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *mut StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> i32;
        fn TerminateProcess(h_process: Handle, u_exit_code: u32) -> i32;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: Handle, lp_exit_code: *mut u32) -> i32;
        fn GetLastError() -> u32;
    }

    pub(super) struct PtyControl {
        hpc: Hpcon,
        in_write: Handle,
        h_process: Handle,
        closed: bool,
    }

    fn find_on_path(exe: &str) -> Option<PathBuf> {
        let p = Path::new(exe);
        if p.is_absolute() && p.is_file() {
            return Some(p.to_path_buf());
        }
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(exe);
            if cand.is_file() {
                return Some(cand);
            }
        }
        None
    }

    fn find_git_bash() -> Option<PathBuf> {
        for cand in [
            r"C:\Program Files\Git\bin\bash.exe",
            r"C:\Program Files (x86)\Git\bin\bash.exe",
        ] {
            let p = PathBuf::from(cand);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let p = PathBuf::from(local).join("Programs").join("Git").join("bin").join("bash.exe");
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    pub(super) fn available_shells() -> Vec<ShellInfo> {
        let mut list = Vec::new();
        if find_on_path("pwsh.exe").is_some() {
            list.push(ShellInfo { id: "pwsh".into(), label: "PowerShell 7".into() });
        }
        list.push(ShellInfo { id: "powershell".into(), label: "PowerShell".into() });
        list.push(ShellInfo { id: "cmd".into(), label: "Command Prompt".into() });
        if find_git_bash().is_some() {
            list.push(ShellInfo { id: "bash".into(), label: "Git Bash".into() });
        }
        list
    }

    fn resolve_shell_command(requested: Option<&str>) -> (String, String) {
        let req = requested.unwrap_or("").trim().to_ascii_lowercase();
        match req.as_str() {
            "cmd" => ("cmd.exe".into(), "Command Prompt".into()),
            "bash" | "git-bash" => {
                if let Some(gb) = find_git_bash() {
                    (format!("\"{}\" --login -i", gb.display()), "Git Bash".into())
                } else {
                    ("powershell.exe -NoLogo".into(), "PowerShell".into())
                }
            }
            "pwsh" => {
                if let Some(pwsh) = find_on_path("pwsh.exe") {
                    (format!("\"{}\" -NoLogo", pwsh.display()), "PowerShell 7".into())
                } else {
                    ("powershell.exe -NoLogo".into(), "PowerShell".into())
                }
            }
            "powershell" => ("powershell.exe -NoLogo".into(), "PowerShell".into()),
            _ => {
                if let Some(pwsh) = find_on_path("pwsh.exe") {
                    (format!("\"{}\" -NoLogo", pwsh.display()), "PowerShell 7".into())
                } else {
                    ("powershell.exe -NoLogo".into(), "PowerShell".into())
                }
            }
        }
    }

    /// Build a clean UTF-16 double-null-terminated environment block for the interactive shell,
    /// stripping leaked parent-harness vars and enabling 256-color / truecolor VT output.
    fn build_env_block() -> Vec<u16> {
        let mut vars: std::collections::BTreeMap<String, String> = std::env::vars().collect();
        for key in [
            "AGY_ACP_FORCE_FILE_STORAGE",
            "AGY_CLI_DISABLE_AUTO_UPDATE",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "SSH_CONNECTION",
            "SSH_CLIENT",
            "SSH_TTY",
        ] {
            vars.remove(key);
        }
        if vars
            .get("BROWSER")
            .is_some_and(|v| v.to_ascii_lowercase().contains("t3code") || v.contains("process.stderr"))
        {
            vars.remove("BROWSER");
        }
        vars.insert("TERM".into(), "xterm-256color".into());
        vars.insert("COLORTERM".into(), "truecolor".into());
        vars.insert("TERM_PROGRAM".into(), "StarCode".into());

        let mut block: Vec<u16> = Vec::with_capacity(4096);
        for (k, v) in vars {
            if k.is_empty() || k.contains('=') {
                continue;
            }
            block.extend(k.encode_utf16());
            block.push('=' as u16);
            block.extend(v.encode_utf16());
            block.push(0);
        }
        block.push(0);
        block
    }

    fn safe_close(h: Handle) {
        if h != 0 && h != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(h);
            }
        }
    }

    pub(super) fn spawn_conpty(
        shell: Option<&str>,
        cwd: Option<&Path>,
        cols: u16,
        rows: u16,
    ) -> Result<(PtySession, mpsc::UnboundedReceiver<PtyOutput>, String)> {
        let (cmd_str, shell_label) = resolve_shell_command(shell);
        let mut pty_in_read: Handle = INVALID_HANDLE_VALUE;
        let mut pty_in_write: Handle = INVALID_HANDLE_VALUE;
        let mut pty_out_read: Handle = INVALID_HANDLE_VALUE;
        let mut pty_out_write: Handle = INVALID_HANDLE_VALUE;

        unsafe {
            if CreatePipe(&mut pty_in_read, &mut pty_in_write, null(), 0) == 0 {
                return Err(anyhow!("CreatePipe(in) failed (err {})", GetLastError()));
            }
            if CreatePipe(&mut pty_out_read, &mut pty_out_write, null(), 0) == 0 {
                safe_close(pty_in_read);
                safe_close(pty_in_write);
                return Err(anyhow!("CreatePipe(out) failed (err {})", GetLastError()));
            }

            let size = Coord {
                x: cols.min(i16::MAX as u16) as i16,
                y: rows.min(i16::MAX as u16) as i16,
            };
            let mut hpc: Hpcon = 0;
            let hr = CreatePseudoConsole(size, pty_in_read, pty_out_write, 0, &mut hpc);
            // Close the child ends in our process once ConPTY has taken ownership.
            safe_close(pty_in_read);
            safe_close(pty_out_write);
            if hr < 0 || hpc == 0 {
                safe_close(pty_in_write);
                safe_close(pty_out_read);
                return Err(anyhow!("CreatePseudoConsole failed (HRESULT 0x{:08x})", hr as u32));
            }

            let mut attr_size: usize = 0;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
            let mut attr_buf: Vec<u64> = vec![0; (attr_size + 7) / 8];
            let attr_ptr = attr_buf.as_mut_ptr() as *mut c_void;
            if InitializeProcThreadAttributeList(attr_ptr, 1, 0, &mut attr_size) == 0 {
                let err = GetLastError();
                ClosePseudoConsole(hpc);
                safe_close(pty_in_write);
                safe_close(pty_out_read);
                return Err(anyhow!("InitializeProcThreadAttributeList failed (err {err})"));
            }

            if UpdateProcThreadAttribute(
                attr_ptr,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                hpc as *mut c_void,
                std::mem::size_of::<Hpcon>(),
                null_mut(),
                null_mut(),
            ) == 0
            {
                let err = GetLastError();
                DeleteProcThreadAttributeList(attr_ptr);
                ClosePseudoConsole(hpc);
                safe_close(pty_in_write);
                safe_close(pty_out_read);
                return Err(anyhow!("UpdateProcThreadAttribute failed (err {err})"));
            }

            let mut si: StartupInfoExW = std::mem::zeroed();
            si.startup_info.cb = std::mem::size_of::<StartupInfoExW>() as u32;
            // Setting STARTF_USESTDHANDLES with NULL handles prevents CreateProcessW from copying
            // a redirected parent pipe (e.g. under `cargo test` or redirected shells) so the child
            // attaches cleanly to the pseudo console's CONIN$/CONOUT$.
            si.startup_info.dw_flags = STARTF_USESTDHANDLES;
            si.lp_attribute_list = attr_ptr;

            let mut cmd_w: Vec<u16> = cmd_str.encode_utf16().chain(std::iter::once(0)).collect();
            let env_block = build_env_block();
            let cwd_w: Option<Vec<u16>> = cwd
                .filter(|p| p.exists())
                .map(|p| p.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect());
            let cwd_ptr = cwd_w.as_ref().map(|v| v.as_ptr()).unwrap_or(null());

            let mut pi = ProcessInformation::default();
            let ok = CreateProcessW(
                null(),
                cmd_w.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env_block.as_ptr() as *const c_void,
                cwd_ptr,
                &mut si.startup_info,
                &mut pi,
            );
            let last_err = if ok == 0 { GetLastError() } else { 0 };
            DeleteProcThreadAttributeList(attr_ptr);

            if ok == 0 {
                ClosePseudoConsole(hpc);
                safe_close(pty_in_write);
                safe_close(pty_out_read);
                return Err(anyhow!("CreateProcessW({cmd_str}) failed (err {last_err})"));
            }

            safe_close(pi.h_thread);

            let control = Arc::new(Mutex::new(PtyControl {
                hpc,
                in_write: pty_in_write,
                h_process: pi.h_process,
                closed: false,
            }));

            let (tx, rx) = mpsc::unbounded_channel();

            // Background reader thread streaming raw ConPTY bytes to Tokio channel.
            let tx_read = tx.clone();
            let read_handle = std::thread::Builder::new()
                .name("star-pty-read".into())
                .spawn(move || {
                    let mut buf = [0u8; 4096];
                    loop {
                        let mut read_bytes: u32 = 0;
                        let ok = ReadFile(
                            pty_out_read,
                            buf.as_mut_ptr() as *mut c_void,
                            buf.len() as u32,
                            &mut read_bytes,
                            null_mut(),
                        );
                        if ok == 0 || read_bytes == 0 {
                            break;
                        }
                        if tx_read
                            .send(PtyOutput::Data(buf[..read_bytes as usize].to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                    safe_close(pty_out_read);
                })?;

            // Background exit watcher: sole owner of closing `h_process` so `WaitForSingleObject`
            // never races with `CloseHandle`. Wait for `star-pty-read` to drain the pipe after
            // `ClosePseudoConsole` flushes pending VT output so `Exit` never overtakes final data.
            let ctl_wait = control.clone();
            let h_proc_wait = pi.h_process;
            std::thread::Builder::new()
                .name("star-pty-wait".into())
                .spawn(move || {
                    WaitForSingleObject(h_proc_wait, INFINITE);
                    let mut code: u32 = 0;
                    GetExitCodeProcess(h_proc_wait, &mut code);
                    close_pty(&ctl_wait);
                    safe_close(h_proc_wait);
                    let _ = read_handle.join();
                    let _ = tx.send(PtyOutput::Exit(code as i32));
                })?;

            Ok((PtySession { inner: control }, rx, shell_label))
        }
    }

    pub(super) fn write_pty(inner: &Arc<Mutex<PtyControl>>, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.closed || guard.in_write == INVALID_HANDLE_VALUE {
            return Err(anyhow!("terminal session is closed"));
        }
        let mut written_total = 0usize;
        while written_total < data.len() {
            let chunk = &data[written_total..];
            let mut written: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    guard.in_write,
                    chunk.as_ptr() as *const c_void,
                    chunk.len() as u32,
                    &mut written,
                    null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                return Err(anyhow!("WriteFile to PTY failed"));
            }
            written_total += written as usize;
        }
        Ok(())
    }

    pub(super) fn resize_pty(inner: &Arc<Mutex<PtyControl>>, cols: u16, rows: u16) -> Result<()> {
        let guard = inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.closed || guard.hpc == 0 {
            return Ok(());
        }
        let size = Coord {
            x: cols.min(i16::MAX as u16) as i16,
            y: rows.min(i16::MAX as u16) as i16,
        };
        let hr = unsafe { ResizePseudoConsole(guard.hpc, size) };
        if hr < 0 {
            return Err(anyhow!("ResizePseudoConsole failed (HRESULT 0x{:08x})", hr as u32));
        }
        Ok(())
    }

    pub(super) fn close_pty(inner: &Arc<Mutex<PtyControl>>) {
        let (hpc, in_write, h_process) = {
            let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.closed {
                return;
            }
            guard.closed = true;
            let hpc = guard.hpc;
            let in_write = guard.in_write;
            let h_process = guard.h_process;
            guard.hpc = 0;
            guard.in_write = INVALID_HANDLE_VALUE;
            guard.h_process = INVALID_HANDLE_VALUE;
            (hpc, in_write, h_process)
        };
        unsafe {
            if h_process != 0 && h_process != INVALID_HANDLE_VALUE {
                let mut code: u32 = 0;
                // STILL_ACTIVE == 259; `star-pty-wait` owns `CloseHandle(h_process)`.
                if GetExitCodeProcess(h_process, &mut code) != 0 && code == 259 {
                    let _ = TerminateProcess(h_process, 0);
                }
            }
            if hpc != 0 {
                ClosePseudoConsole(hpc);
            }
            safe_close(in_write);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn conpty_spawns_runs_command_resizes_and_exits() {
        let (pty, mut rx, label) = PtySession::spawn(Some("cmd"), None, 80, 24).expect("spawn conpty");
        assert_eq!(label, "Command Prompt");
        pty.resize(100, 30).expect("resize conpty");
        pty.write(b"echo STAR_PTY_VERIFIED\r\nexit\r\n").expect("write to conpty");

        let mut collected = String::new();
        let mut saw_exit = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
                Ok(Some(PtyOutput::Data(bytes))) => {
                    collected.push_str(&String::from_utf8_lossy(&bytes));
                }
                Ok(Some(PtyOutput::Exit(_))) => {
                    saw_exit = true;
                    break;
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }
        assert!(collected.contains("STAR_PTY_VERIFIED"), "output was: {collected:?}");
        assert!(saw_exit, "expected clean PTY exit");
    }
}
