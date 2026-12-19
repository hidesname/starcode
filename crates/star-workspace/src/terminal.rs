use anyhow::{Context, Result};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct TerminalEvent {
    pub session_id: String,
    pub chunk: String,
    pub exited: Option<i32>,
}

/// Run a shell command in `cwd` and stream stdout/stderr lines in real time to `tx`.
pub async fn run_terminal_command(
    session_id: String,
    cwd: Option<&Path>,
    command: String,
    tx: mpsc::UnboundedSender<TerminalEvent>,
) -> Result<()> {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &command]);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-lc", &command]);
        c
    };

    if let Some(dir) = cwd {
        if dir.exists() {
            cmd.current_dir(dir);
        }
    }

    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn command: {command}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let tx_out = tx.clone();
    let sid_out = session_id.clone();
    let out_task = tokio::spawn(async move {
        if let Some(stream) = stdout {
            let mut reader = BufReader::new(stream).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let _ = tx_out.send(TerminalEvent {
                    session_id: sid_out.clone(),
                    chunk: format!("{line}\n"),
                    exited: None,
                });
            }
        }
    });

    let tx_err = tx.clone();
    let sid_err = session_id.clone();
    let err_task = tokio::spawn(async move {
        if let Some(stream) = stderr {
            let mut reader = BufReader::new(stream).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let _ = tx_err.send(TerminalEvent {
                    session_id: sid_err.clone(),
                    chunk: format!("{line}\n"),
                    exited: None,
                });
            }
        }
    });

    let status = child.wait().await?;
    let _ = out_task.await;
    let _ = err_task.await;

    let code = status.code().unwrap_or(-1);
    let _ = tx.send(TerminalEvent {
        session_id,
        chunk: String::new(),
        exited: Some(code),
    });

    Ok(())
}
