use crate::routes::spawn_terminal_task;
use crate::state::AppState;
use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use star_protocol::{ClientCommand, ServerEvent};
use star_workspace::{PtyOutput, PtySession, SshTerminalSession};
use std::path::PathBuf;

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();

    // Buffer events while the snapshot is collected and sent.
    let mut rx = state.events_tx.subscribe();
    if let Ok(snapshot) = state.bootstrap_snapshot() {
        let hello = ServerEvent::Hello { snapshot };
        if let Ok(text) = serde_json::to_string(&hello) {
            if sender.send(Message::Text(text.into())).await.is_err() {
                return;
            }
        }
    }

    let mut send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Ok(text) = serde_json::to_string(&event) {
                        if sender.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                }
                // Reconnect for a fresh snapshot rather than silently losing updates.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    while let Some(Ok(msg)) = tokio::select! {
        _ = &mut send_task => return,
        msg = receiver.next() => msg,
    } {
        match msg {
            Message::Text(text) => {
                if let Ok(cmd) = serde_json::from_str::<ClientCommand>(&text) {
                    match cmd {
                        ClientCommand::Ping => {}
                        ClientCommand::SubscribeThread { thread_id } => {
                            if let Ok(thread) = state.store.get_thread(&thread_id) {
                                state.broadcast(ServerEvent::ThreadUpdated { thread });
                            }
                        }
                        ClientCommand::RunTerminalCommand {
                            session_id,
                            cwd,
                            command,
                        } => {
                            if !command.trim().is_empty() {
                                spawn_terminal_task(state.clone(), session_id, cwd, command);
                            }
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
}

#[derive(Debug, Deserialize, Default)]
pub struct TerminalWsQuery {
    pub shell: Option<String>,
    pub cwd: Option<String>,
    #[serde(rename = "sshHostId")]
    pub ssh_host_id: Option<String>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum TerminalClientMsg {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
    Ping,
}

enum ActiveTerminal {
    Local(PtySession),
    Ssh(SshTerminalSession),
}

impl ActiveTerminal {
    fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        match self {
            Self::Local(p) => p.write(data),
            Self::Ssh(s) => s.write(data),
        }
    }

    fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        match self {
            Self::Local(p) => p.resize(cols, rows),
            Self::Ssh(s) => s.resize(cols, rows),
        }
    }

    fn close(&self) {
        match self {
            Self::Local(p) => p.close(),
            Self::Ssh(s) => s.close(),
        }
    }
}

pub async fn terminal_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Query(query): Query<TerminalWsQuery>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_terminal_socket(socket, state, query))
}

async fn handle_terminal_socket(socket: WebSocket, state: AppState, query: TerminalWsQuery) {
    let (mut sender, mut receiver) = socket.split();

    let cols = query.cols.unwrap_or(100).clamp(20, 500);
    let rows = query.rows.unwrap_or(24).clamp(5, 200);

    let (term, mut rx, shell_label, display_cwd) = if let Some(host_id) = query
        .ssh_host_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let host = match state.store.get_ssh_host(host_id) {
            Ok(h) => h,
            Err(err) => {
                let msg = json!({ "type": "error", "message": format!("SSH server not found: {err}") }).to_string();
                let _ = sender.send(Message::Text(msg.into())).await;
                return;
            }
        };
        let (ssh_term, rx, label, fp) = match SshTerminalSession::spawn(&host, cols, rows).await {
            Ok(res) => res,
            Err(err) => {
                let msg = json!({ "type": "error", "message": format!("{err:#}") }).to_string();
                let _ = sender.send(Message::Text(msg.into())).await;
                return;
            }
        };
        let now = star_store::now_rfc3339();
        let _ = state
            .store
            .update_ssh_host_probe(&host.id, fp.as_deref(), None, None, Some(&now));
        state.broadcast_ssh_hosts();
        let remote_label = format!("ssh://{}@{}:{}", host.username, host.host, host.port);
        (ActiveTerminal::Ssh(ssh_term), rx, label, Some(remote_label))
    } else {
        let cwd_path = query
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .or_else(|| std::env::current_dir().ok());
        let (pty, rx, label) =
            match PtySession::spawn(query.shell.as_deref(), cwd_path.as_deref(), cols, rows) {
                Ok(res) => res,
                Err(err) => {
                    let msg = json!({ "type": "error", "message": format!("{err:#}") }).to_string();
                    let _ = sender.send(Message::Text(msg.into())).await;
                    return;
                }
            };
        let cwd_str = cwd_path.as_ref().map(|p| p.to_string_lossy().to_string());
        (ActiveTerminal::Local(pty), rx, label, cwd_str)
    };

    let ready = json!({
        "type": "ready",
        "shell": shell_label,
        "cwd": display_cwd,
    })
    .to_string();
    if sender.send(Message::Text(ready.into())).await.is_err() {
        return;
    }

    let mut send_task = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            match ev {
                PtyOutput::Data(bytes) => {
                    if sender.send(Message::Binary(bytes.into())).await.is_err() {
                        break;
                    }
                }
                PtyOutput::Exit(code) => {
                    let msg = json!({ "type": "exit", "code": code }).to_string();
                    let _ = sender.send(Message::Text(msg.into())).await;
                    break;
                }
            }
        }
    });

    while let Some(Ok(msg)) = tokio::select! {
        _ = &mut send_task => None,
        msg = receiver.next() => msg,
    } {
        match msg {
            Message::Binary(bytes) => {
                if term.write(&bytes).is_err() {
                    break;
                }
            }
            Message::Text(text) => {
                if let Ok(cmd) = serde_json::from_str::<TerminalClientMsg>(&text) {
                    match cmd {
                        TerminalClientMsg::Input { data } => {
                            if term.write(data.as_bytes()).is_err() {
                                break;
                            }
                        }
                        TerminalClientMsg::Resize { cols, rows } => {
                            let _ = term.resize(cols.clamp(20, 500), rows.clamp(5, 200));
                        }
                        TerminalClientMsg::Ping => {}
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    term.close();
    send_task.abort();
}
