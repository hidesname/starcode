mod auth_manager;
mod error;
mod mcp_ssh;
mod orchestrator;
mod routes;
pub mod state;
pub mod telemetry_client;
pub mod updater;
mod ws;

use axum::{
    Router,
    extract::Request,
    http::{HeaderValue, header},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use star_protocol::{CreateProjectRequest, ServerEvent};
use star_store::StarStore;
use state::AppState;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use tokio::sync::oneshot;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tracing::info;

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub port: Option<u16>,
    /// When true, if the preferred port is busy, fall back to an ephemeral loopback port.
    pub fallback_ephemeral: bool,
    pub web_dir: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    /// Poll `web/` for edits and broadcast `ServerEvent::ReloadUi` to open clients.
    pub watch_web: bool,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            port: None,
            fallback_ephemeral: false,
            web_dir: None,
            db_path: None,
            watch_web: true,
        }
    }
}

pub struct RunningServer {
    pub addr: SocketAddr,
    pub url: String,
    pub web_dir: PathBuf,
    pub db_path: PathBuf,
    pub state: AppState,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl RunningServer {
    pub fn shutdown(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    pub async fn wait(mut self) -> anyhow::Result<()> {
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        Ok(())
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

async fn no_cache_middleware(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    resp
}

pub fn build_app(state: AppState) -> Router {
    let index_html = state.web_dir.join("index.html");
    let static_service = ServeDir::new(&state.web_dir).fallback(ServeFile::new(index_html));

    Router::new()
        .route("/ws", get(ws::ws_handler))
        .route("/ws/terminal", get(ws::terminal_ws_handler))
        .route(
            "/mcp/ssh",
            post(mcp_ssh::post_handler)
                .get(mcp_ssh::get_handler)
                .delete(mcp_ssh::delete_handler),
        )
        .nest("/api", routes::api_router())
        .fallback_service(static_service)
        .layer(middleware::from_fn(no_cache_middleware))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

/// Resolve the Star Code root directory containing `web/`.
/// Checks: executable's directory (for `Star Code.exe`), current directory, then workspace root.
pub fn resolve_app_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("web").join("index.html").exists() {
                return dir.to_path_buf();
            }
            // When running from target/debug or target/release inside the repo:
            if let Some(repo) = dir.parent().and_then(|p| p.parent()) {
                if repo.join("web").join("index.html").exists() {
                    return repo.to_path_buf();
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("web").join("index.html").exists() {
            return cwd;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

pub fn resolve_web_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("STAR_CODE_WEB_DIR") {
        let p = PathBuf::from(env_dir);
        if p.exists() {
            return p;
        }
    }
    resolve_app_root().join("web")
}

pub fn resolve_db_path() -> PathBuf {
    if let Ok(env_db) = std::env::var("STAR_CODE_DB") {
        return PathBuf::from(env_db);
    }
    resolve_app_root().join(".star-data").join("star-code.db")
}

pub fn resolve_data_dir() -> PathBuf {
    resolve_db_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| resolve_app_root().join(".star-data"))
}

pub async fn start_server(opts: ServerOptions) -> anyhow::Result<RunningServer> {
    let db_path = opts.db_path.unwrap_or_else(resolve_db_path);
    let web_dir = opts.web_dir.unwrap_or_else(resolve_web_dir);
    let store = Arc::new(StarStore::open(&db_path)?);

    // Seed workspace root as default project on first launch only when running from a dev git checkout,
    // never when installed into an application folder like `%LOCALAPPDATA%\Programs\Star Code`.
    if store.list_projects()?.is_empty() {
        let default_dir = resolve_app_root();
        if default_dir.join(".git").exists() {
            let name = default_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Star Code")
                .to_string();
            let _ = store.create_project(&CreateProjectRequest {
                name,
                path: default_dir.to_string_lossy().to_string(),
                icon: None,
            });
        }
    }

    let data_dir = db_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(resolve_data_dir);
    let state = AppState::with_data_dir(store, web_dir.clone(), data_dir);

    // Clean up any leftover `Star Code.exe.old*` binaries and stale staging dirs from previous self-updates.
    updater::cleanup_old_binary(&state.app_root, &state.data_dir);

    // Non-blocking minimal anonymous telemetry heartbeat (strictly opt-out & respects DO_NOT_TRACK).
    telemetry_client::spawn_telemetry_loop(state.clone());

    // Non-blocking startup check for newer GitHub Releases (respects `auto_check_updates`).
    let upd_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let Ok(settings) = upd_state.store.get_settings() else {
            return;
        };
        if !settings.auto_check_updates {
            return;
        }
        if let Ok(info) = updater::check_for_updates(
            upd_state.runner.http_client(),
            &upd_state.app_root,
            &settings.update_channel,
        )
        .await
        {
            let has_update = info.update_available;
            upd_state.set_latest_update(info.clone());
            if has_update {
                upd_state.broadcast(ServerEvent::UpdateAvailable { update: info });
            }
        }
    });

    // Periodic host telemetry probe & broadcast (non-blocking startup).
    let telem_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(4));
        loop {
            interval.tick().await;
            let host = telem_state.telemetry.refresh().await;
            telem_state.broadcast(ServerEvent::HostTelemetry { host });
        }
    });

    // Non-blocking startup auth check + initial live Plan Quota fetch, followed by a
    // lightweight 90s refresh loop so the Info Card and Usage dialog stay fresh automatically.
    let auth_state = state.clone();
    tokio::spawn(async move {
        auth_state.refresh_all_provider_auth().await;
        auth_state.refresh_provider_quotas(true).await;
        let mut interval = tokio::time::interval(Duration::from_secs(90));
        interval.tick().await;
        loop {
            interval.tick().await;
            auth_state.refresh_provider_quotas(false).await;
        }
    });

    // Non-blocking startup sync of enabled external MCP connectors into the live client pool.
    let mcp_state = state.clone();
    tokio::spawn(async move {
        mcp_state.sync_mcp_connectors().await;
    });

    // Lightweight 30s background loop for due scheduled tasks.
    let sched_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        // Skip immediate startup tick so launching the app doesn't surprise-fire before UI mounts.
        interval.tick().await;
        loop {
            interval.tick().await;
            let Ok(tasks) = sched_state.store.list_scheduled_tasks() else {
                continue;
            };
            let now = chrono::Utc::now();
            for task in tasks {
                if !task.enabled {
                    continue;
                }
                let Some(ref next_str) = task.next_run_at else {
                    continue;
                };
                let Ok(due) = chrono::DateTime::parse_from_rfc3339(next_str) else {
                    continue;
                };
                if due <= now {
                    let s = sched_state.clone();
                    let id = task.id.clone();
                    tokio::spawn(async move {
                        let _ = routes::execute_scheduled_task(s, &id).await;
                    });
                }
            }
        }
    });

    if opts.watch_web && web_dir.exists() {
        spawn_web_watcher(web_dir.clone(), state.clone());
    }

    let preferred_port: u16 = opts.port.unwrap_or_else(|| {
        std::env::var("STAR_CODE_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(7410)
    });

    let listener = match tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], preferred_port))).await {
        Ok(l) => l,
        Err(_) if opts.fallback_ephemeral => {
            tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?
        }
        Err(e) => return Err(e.into()),
    };

    let addr = listener.local_addr()?;
    let url = format!("http://{addr}");
    state.set_server_origin(url.clone());

    // Pre-register Star Code's loopback `star-ssh` MCP server in Antigravity CLI only when the
    // user has actually added & enabled an Antigravity provider (avoid unnecessary CLI spawns at startup).
    let has_antigravity = state
        .store
        .list_providers()
        .map(|list| {
            list.iter()
                .any(|p| p.enabled && p.kind == star_protocol::ProviderKind::AntigravityCli)
        })
        .unwrap_or(false);
    if has_antigravity {
        let agy_ep = state.ssh_mcp_endpoint();
        tokio::spawn(async move {
            if let Some(resolved) = star_providers::resolve_command("agy") {
                star_providers::sync_agy_ssh_mcp(&resolved, &agy_ep).await;
            }
        });
    }

    info!(
        "Star Code daemon listening on {} (web: {}, db: {})",
        url,
        web_dir.display(),
        db_path.display()
    );

    let app = build_app(state.clone());
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    Ok(RunningServer {
        addr,
        url,
        web_dir,
        db_path,
        state,
        shutdown: Some(shutdown_tx),
        task: Some(task),
    })
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, (u64, u128)> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<PathBuf, (u64, u128)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                walk(&path, root, out);
            } else if meta.is_file() {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                out.insert(rel, (meta.len(), mtime));
            }
        }
    }
    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

fn spawn_web_watcher(web_dir: PathBuf, state: AppState) {
    tokio::spawn(async move {
        let mut prev = snapshot_tree(&web_dir);
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        loop {
            interval.tick().await;
            // Pause web hot-reload broadcasts while an in-app self-update is replacing `web/`
            // so the WebView doesn't reload mid-update and abort the install request.
            if state.is_updating() {
                continue;
            }
            let dir = web_dir.clone();
            let Ok(curr) = tokio::task::spawn_blocking(move || snapshot_tree(&dir)).await else {
                continue;
            };
            if state.is_updating() {
                prev = curr;
                continue;
            }
            if curr != prev {
                let mut changed_non_css = false;
                for (path, stamp) in &curr {
                    if prev.get(path) != Some(stamp) {
                        let is_css = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("css"))
                            .unwrap_or(false);
                        if !is_css {
                            changed_non_css = true;
                        }
                    }
                }
                for path in prev.keys() {
                    if !curr.contains_key(path) {
                        let is_css = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("css"))
                            .unwrap_or(false);
                        if !is_css {
                            changed_non_css = true;
                        }
                    }
                }
                prev = curr;
                let css_only = !changed_non_css;
                info!("web/ changed (css_only={css_only}) -> broadcasting reload_ui");
                state.broadcast(ServerEvent::ReloadUi { css_only });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::json;
    use tower::ServiceExt;

    async fn send_json(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let req_builder = Request::builder().method(method).uri(uri);
        let req = match body {
            Some(v) => req_builder
                .header("content-type", "application/json")
                .body(Body::from(v.to_string()))
                .unwrap(),
            None => req_builder.body(Body::empty()).unwrap(),
        };
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let val = serde_json::from_slice(&bytes).unwrap_or(json!({}));
        (status, val)
    }

    #[tokio::test]
    async fn bootstrap_and_custom_provider_roundtrip() {
        let store = Arc::new(StarStore::in_memory().unwrap());
        let state = AppState::new(store, PathBuf::from("web"));
        let app = build_app(state);

        let (status, boot) = send_json(&app, "GET", "/api/bootstrap", None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(boot["providers"].as_array().unwrap().is_empty());

        // Add a custom OpenAI-compatible provider with a secret key and verify it is redacted.
        let (status, created) = send_json(
            &app,
            "POST",
            "/api/providers",
            Some(json!({
                "name": "My Custom Groq",
                "kind": "openai-compatible",
                "enabled": true,
                "baseUrl": "https://api.groq.com/openai/v1",
                "apiKey": "gsk_super_secret_123",
                "models": [{
                    "id": "llama-3.3-70b-versatile",
                    "label": "Llama 3.3 70B",
                    "effortLevels": ["Low", "Medium", "High"]
                }]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(created["hasApiKey"], true);
        assert!(created.get("apiKey").is_none());

        // Create a project and a thread inside it.
        let (status, project) = send_json(
            &app,
            "POST",
            "/api/projects",
            Some(json!({ "name": "Star Code", "path": "." })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let pid = project["id"].as_str().unwrap().to_string();

        let (status, detail) = send_json(
            &app,
            "POST",
            "/api/threads",
            Some(json!({ "projectId": pid, "title": "Bootstrap UI" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["summary"]["title"], "Bootstrap UI");
    }

    #[tokio::test]
    async fn responses_disable_stale_webview_cache() {
        let store = Arc::new(StarStore::in_memory().unwrap());
        let state = AppState::new(store, resolve_web_dir());
        let app = build_app(state);

        let req = Request::builder().method("GET").uri("/").body(Body::empty()).unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cc = resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(cc.contains("no-store"));
    }

    #[tokio::test]
    async fn custom_background_upload_fetch_and_delete() {
        let dir = std::env::temp_dir().join(format!("star-bg-test-{}", uuid::Uuid::new_v4()));
        let store = Arc::new(StarStore::in_memory().unwrap());
        let state = AppState::with_data_dir(store, resolve_web_dir(), dir.clone());
        let app = build_app(state);

        // Minimal valid PNG header bytes.
        let png_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        let req = Request::builder()
            .method("POST")
            .uri("/api/appearance/background")
            .header("content-type", "image/png")
            .body(Body::from(png_bytes.clone()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(saved["backgroundPreset"], "custom");
        assert!(saved["customBackgroundVersion"].as_u64().is_some());

        let get_resp = app
            .clone()
            .oneshot(Request::builder().method("GET").uri("/api/appearance/background").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(get_resp.status(), StatusCode::OK);
        assert_eq!(get_resp.headers().get(header::CONTENT_TYPE).unwrap(), "image/png");
        let got_bytes = axum::body::to_bytes(get_resp.into_body(), 64 * 1024).await.unwrap();
        assert_eq!(got_bytes.as_ref(), png_bytes.as_slice());

        let del_resp = app
            .clone()
            .oneshot(Request::builder().method("DELETE").uri("/api/appearance/background").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);

        let missing = app
            .oneshot(Request::builder().method("GET").uri("/api/appearance/background").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hub_endpoints_roundtrip() {
        let dir = std::env::temp_dir().join(format!("star-hub-api-{}", uuid::Uuid::new_v4()));
        let store = Arc::new(StarStore::in_memory().unwrap());
        let state = AppState::with_data_dir(store, resolve_web_dir(), dir.clone());
        let app = build_app(state);

        // Scheduled task CRUD
        let (st, created_task) = send_json(
            &app,
            "POST",
            "/api/scheduled",
            Some(json!({
                "name": "Nightly lint",
                "prompt": "Run cargo clippy and report warnings",
                "intervalMinutes": 1440
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let tid = created_task["id"].as_str().unwrap().to_string();

        let (st, toggled) = send_json(
            &app,
            "PATCH",
            &format!("/api/scheduled/{tid}"),
            Some(json!({ "enabled": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(toggled["enabled"], false);

        let (st, _) = send_json(&app, "DELETE", &format!("/api/scheduled/{tid}"), None).await;
        assert_eq!(st, StatusCode::OK);

        // Ideas CRUD
        let (st, idea) = send_json(
            &app,
            "POST",
            "/api/ideas",
            Some(json!({ "title": "Add diff minimap", "tag": "Feature" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let iid = idea["id"].as_str().unwrap().to_string();
        let (st, updated_idea) = send_json(
            &app,
            "PATCH",
            &format!("/api/ideas/{iid}"),
            Some(json!({ "status": "done" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(updated_idea["status"], "done");
        let (st, _) = send_json(&app, "DELETE", &format!("/api/ideas/{iid}"), None).await;
        assert_eq!(st, StatusCode::OK);

        // Skills create & delete
        let (st, skill) = send_json(
            &app,
            "POST",
            "/api/skills",
            Some(json!({
                "name": "Fast Refactor",
                "description": "Keep patches minimal",
                "content": "Prefer small targeted edits."
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let sid = skill["id"].as_str().unwrap().to_string();
        let (st, _) = send_json(&app, "DELETE", &format!("/api/skills/{sid}"), None).await;
        assert_eq!(st, StatusCode::OK);

        // Connectors upsert & delete
        let (st, conn) = send_json(
            &app,
            "POST",
            "/api/connectors",
            Some(json!({
                "name": "Context7",
                "transport": "stdio",
                "command": "npx",
                "args": ["-y", "@upstash/context7-mcp"],
                "description": "Live library docs"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let cid = conn["id"].as_str().unwrap().to_string();
        let (st, _) = send_json(&app, "DELETE", &format!("/api/connectors/{cid}"), None).await;
        assert_eq!(st, StatusCode::OK);

        // PRs endpoint responds cleanly even with no projects
        let (st, prs) = send_json(&app, "GET", "/api/workspace/prs", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(prs.is_array());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn provider_auth_pkce_accounts_switching_and_no_silent_billing_fallback() {
        use star_protocol::{
            AuthMethodKind, BillingSource, ProviderAccountSecret, ProviderAccountView,
            ProviderAuthState,
        };

        let dir = std::env::temp_dir().join(format!("star-auth-api-{}", uuid::Uuid::new_v4()));
        let store = Arc::new(StarStore::in_memory().unwrap());
        // Add OpenRouter & Gemini explicitly (fresh installs start with zero auto-seeded providers).
        let _ = store
            .upsert_provider(&star_protocol::UpsertProviderRequest {
                id: Some("openrouter".into()),
                name: "OpenRouter".into(),
                kind: star_protocol::ProviderKind::OpenaiCompatible,
                enabled: true,
                base_url: Some("https://openrouter.ai/api/v1".into()),
                api_key: None,
                command: None,
                args: vec![],
                headers: None,
                models: vec![],
            })
            .unwrap();
        let _ = store
            .upsert_provider(&star_protocol::UpsertProviderRequest {
                id: Some("gemini".into()),
                name: "Google Gemini".into(),
                kind: star_protocol::ProviderKind::Gemini,
                enabled: false,
                base_url: Some("https://generativelanguage.googleapis.com".into()),
                api_key: None,
                command: None,
                args: vec![],
                headers: None,
                models: vec![],
            })
            .unwrap();
        let state = AppState::with_data_dir(store.clone(), resolve_web_dir(), dir.clone());
        let app = build_app(state.clone());

        // 1. Added providers expose declarative auth methods and honest billing sources.
        let (st, providers) = send_json(&app, "GET", "/api/providers", None).await;
        assert_eq!(st, StatusCode::OK);
        let list = providers.as_array().unwrap();
        let openrouter = list.iter().find(|p| p["id"] == "openrouter").expect("openrouter added");
        assert!(openrouter["authMethods"].as_array().unwrap().iter().any(|m| m["id"] == "oauth-pkce"));
        assert!(openrouter["authMethods"].as_array().unwrap().iter().any(|m| m["id"] == "manual-code"));
        let gemini = list.iter().find(|p| p["id"] == "gemini").expect("gemini added");
        assert!(gemini["authLimitation"].as_str().unwrap().contains("Google"));

        // 2. Start OpenRouter manual PKCE flow -> returns S256 authUrl, acceptsManualCode, expiresAt.
        let (st, session) = send_json(
            &app,
            "POST",
            "/api/providers/openrouter/auth/start",
            Some(json!({ "methodId": "manual-code" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(session["stage"], "awaiting-code");
        assert_eq!(session["acceptsManualCode"], true);
        let auth_url = session["authUrl"].as_str().unwrap();
        assert!(auth_url.starts_with("https://openrouter.ai/auth?"));
        assert!(auth_url.contains("code_challenge_method=S256"));
        let parsed = url::Url::parse(auth_url).unwrap();
        let cb = parsed.query_pairs().find(|(k, _)| k == "callback_url").unwrap().1.to_string();
        let cb_url = url::Url::parse(&cb).unwrap();
        let csrf_state = cb_url.query_pairs().find(|(k, _)| k == "state").unwrap().1.to_string();

        // 3. Simulate user denying authorization on callback -> cleanly marks session Denied.
        let denied_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/auth/oauth/callback?state={csrf_state}&error=access_denied"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied_resp.status(), StatusCode::OK);
        let after_deny = state.auth_flows.get_view("openrouter").unwrap();
        assert_eq!(after_deny.stage, star_protocol::AuthSessionStage::Denied);

        // 4. Cancel clears session cleanly.
        let (st, _) = send_json(&app, "POST", "/api/providers/openrouter/auth/cancel", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        assert!(state.auth_flows.get_view("openrouter").is_none());

        // 5. Multi-account persistence, vault secret isolation, switching, and strict non-fallback.
        let now = chrono::Utc::now().to_rfc3339();
        let acct1 = ProviderAccountView {
            id: "acct-sub".into(),
            provider_id: "openrouter".into(),
            method_id: "oauth-pkce".into(),
            auth_kind: AuthMethodKind::OauthPkce,
            billing_source: BillingSource::FreeOrIncluded,
            active: true,
            display_name: Some("Primary OAuth".into()),
            email: Some("user@example.com".into()),
            username: None,
            avatar_url: None,
            plan_label: Some("OpenRouter Free Tier".into()),
            scopes: vec![],
            expires_at: None,
            can_refresh: false,
            status: ProviderAuthState::SignedIn,
            status_detail: Some("Connected".into()),
            quota_summary: None,
            quota_reset_at: None,
            verified_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        store
            .upsert_provider_account(
                &acct1,
                Some(&ProviderAccountSecret {
                    api_key: Some("sk-or-primary-secret".into()),
                    ..Default::default()
                }),
            )
            .unwrap();

        // Store an expired OAuth account with NO refresh token; resolve_provider_for_run MUST fail
        // rather than silently falling back to any other key.
        let mut acct2 = acct1.clone();
        acct2.id = "acct-expired".into();
        acct2.display_name = Some("Expired OAuth".into());
        acct2.expires_at = Some("2020-01-01T00:00:00Z".into());
        acct2.active = true;
        store
            .upsert_provider_account(
                &acct2,
                Some(&ProviderAccountSecret {
                    access_token: Some("tok-expired".into()),
                    ..Default::default()
                }),
            )
            .unwrap();

        let err_res = auth_manager::resolve_provider_for_run(&state, "openrouter").await;
        assert!(err_res.is_err(), "expired active account must block run rather than falling back silently");

        // Switch back to acct-sub via REST endpoint -> succeeds and resolves primary secret!
        let (st, switched) = send_json(
            &app,
            "POST",
            "/api/providers/openrouter/accounts/acct-sub/activate",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(switched["id"], "acct-sub");
        let resolved = auth_manager::resolve_provider_for_run(&state, "openrouter").await.unwrap();
        assert_eq!(resolved.api_key.as_deref(), Some("sk-or-primary-secret"));

        // Verify raw secret is NEVER leaked in GET /api/providers response.
        let (st, provs_after) = send_json(&app, "GET", "/api/providers", None).await;
        assert_eq!(st, StatusCode::OK);
        let serialized = serde_json::to_string(&provs_after).unwrap();
        assert!(!serialized.contains("sk-or-primary-secret"));
        assert!(!serialized.contains("tok-expired"));

        // Disconnect acct-sub -> wipes its secret from the vault and promotes remaining account.
        let (st, _) = send_json(
            &app,
            "DELETE",
            "/api/providers/openrouter/accounts/acct-sub",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(store.get_provider_account_secret("acct-sub").unwrap().is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn oauth_token_auto_refreshes_against_token_endpoint() {
        use axum::routing::post;
        use star_protocol::{
            AuthMethodKind, BillingSource, ProviderAccountSecret, ProviderAccountView,
            ProviderAuthState,
        };

        // Spin up a real local mock OAuth 2.0 token refresh endpoint.
        let mock_router = Router::new().route(
            "/oauth/token",
            post(|| async {
                axum::Json(json!({
                    "access_token": "fresh-access-token-999",
                    "refresh_token": "rotated-refresh-token-888",
                    "expires_in": 7200
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, mock_router).await;
        });

        let store = Arc::new(StarStore::in_memory().unwrap());
        let _ = store
            .upsert_provider(&star_protocol::UpsertProviderRequest {
                id: Some("openrouter".into()),
                name: "OpenRouter".into(),
                kind: star_protocol::ProviderKind::OpenaiCompatible,
                enabled: true,
                base_url: Some("https://openrouter.ai/api/v1".into()),
                api_key: None,
                command: None,
                args: vec![],
                headers: None,
                models: vec![],
            })
            .unwrap();
        let state = AppState::with_data_dir(store.clone(), resolve_web_dir(), std::env::temp_dir());
        let now = chrono::Utc::now().to_rfc3339();
        let soon = (chrono::Utc::now() + chrono::Duration::seconds(30)).to_rfc3339();
        let acct = ProviderAccountView {
            id: "acct-refresh".into(),
            provider_id: "openrouter".into(),
            method_id: "device-code".into(),
            auth_kind: AuthMethodKind::DeviceCode,
            billing_source: BillingSource::FreeOrIncluded,
            active: true,
            display_name: Some("Auto Refresh Acct".into()),
            email: None,
            username: None,
            avatar_url: None,
            plan_label: None,
            scopes: vec![],
            expires_at: Some(soon),
            can_refresh: true,
            status: ProviderAuthState::SignedIn,
            status_detail: None,
            quota_summary: None,
            quota_reset_at: None,
            verified_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now,
        };
        store
            .upsert_provider_account(
                &acct,
                Some(&ProviderAccountSecret {
                    access_token: Some("old-expiring-token".into()),
                    refresh_token: Some("valid-refresh-token".into()),
                    token_endpoint: Some(format!("http://{addr}/oauth/token")),
                    client_id: Some("test-client".into()),
                    ..Default::default()
                }),
            )
            .unwrap();

        let resolved = auth_manager::resolve_provider_for_run(&state, "openrouter").await.unwrap();
        assert_eq!(resolved.api_key.as_deref(), Some("fresh-access-token-999"));
        let saved_sec = store.get_provider_account_secret("acct-refresh").unwrap().unwrap();
        assert_eq!(saved_sec.refresh_token.as_deref(), Some("rotated-refresh-token-888"));

        srv.abort();
    }

    #[tokio::test]
    async fn mcp_ssh_endpoint_authenticates_lists_and_calls_tools() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use star_protocol::{SshAuthKind, UpsertSshHostRequest};
        use tower::ServiceExt;

        let tmp = std::env::temp_dir().join(format!("star-mcp-ssh-{}", uuid::Uuid::new_v4().simple()));
        let store = Arc::new(StarStore::in_memory().unwrap());
        store
            .upsert_ssh_host(&UpsertSshHostRequest {
                id: None,
                name: "ProdBox".into(),
                host: "10.20.30.40".into(),
                port: 22,
                username: "root".into(),
                auth_kind: SshAuthKind::Password,
                private_key_path: None,
                passphrase: None,
                password: Some("super-secret-pw-99".into()),
                default_path: Some("/srv".into()),
                notes: "test box".into(),
            })
            .unwrap();
        let state = AppState::with_data_dir(store, resolve_web_dir(), tmp.clone());
        let token = state.mcp_token.clone();
        let app = build_app(state);

        // 1) Missing bearer token -> 401 Unauthorized
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp/ssh")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // 2) initialize -> 200 OK + Mcp-Session-Id
        let init = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp/ssh")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(init.status(), StatusCode::OK);
        assert!(init.headers().contains_key("mcp-session-id"));

        // 3) tools/list -> all 5 SSH tools
        let list = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp/ssh")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::from(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list.status(), StatusCode::OK);
        let list_body = axum::body::to_bytes(list.into_body(), 1024 * 1024).await.unwrap();
        let list_json: serde_json::Value = serde_json::from_slice(&list_body).unwrap();
        let names: Vec<&str> = list_json["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(names.len(), 7);
        assert!(names.contains(&"ask_question"));
        assert!(names.contains(&"ssh_list_hosts"));
        assert!(names.contains(&"ssh_exec"));
        assert!(names.contains(&"ssh_install"));
        assert!(names.contains(&"ssh_edit_file"));

        // 4) tools/call ssh_list_hosts -> returns ProdBox without leaking password
        let call = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp/ssh")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ssh_list_hosts","arguments":{}}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(call.status(), StatusCode::OK);
        let call_body = axum::body::to_bytes(call.into_body(), 1024 * 1024).await.unwrap();
        let call_str = String::from_utf8_lossy(&call_body);
        assert!(call_str.contains("ProdBox"));
        assert!(call_str.contains("10.20.30.40"));
        assert!(!call_str.contains("super-secret-pw-99"));

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn v02_trust_file_search_fork_rewind_and_handoff() {
        let tmp = std::env::temp_dir().join(format!("star-v02-api-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("AGENTS.md"), "Always test everything.\n").unwrap();
        std::fs::write(tmp.join("src").join("orchestrator.rs"), "fn main() {}\n").unwrap();

        let store = Arc::new(StarStore::in_memory().unwrap());
        let state = AppState::with_data_dir(store.clone(), resolve_web_dir(), tmp.join(".data"));
        let app = build_app(state);

        // 1) Create project & check untrusted status detects AGENTS.md
        let (st, proj) = send_json(
            &app,
            "POST",
            "/api/projects",
            Some(json!({ "name": "Demo", "path": tmp.to_string_lossy() })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let pid = proj["id"].as_str().unwrap().to_string();

        let encoded = url::form_urlencoded::byte_serialize(tmp.to_string_lossy().as_bytes())
            .collect::<String>();
        let (st, trust) = send_json(&app, "GET", &format!("/api/workspace/trust?path={encoded}"), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(trust["trusted"], false);
        assert!(trust["ruleFiles"].as_array().unwrap().iter().any(|v| v == "AGENTS.md"));

        // 2) Trust workspace
        let (st, trusted) = send_json(
            &app,
            "POST",
            "/api/workspace/trust",
            Some(json!({ "path": tmp.to_string_lossy(), "trusted": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(trusted["trusted"], true);

        // 3) Fuzzy file search for @mention autocomplete
        let (st, files) = send_json(&app, "GET", &format!("/api/projects/{pid}/files?q=orch"), None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(files.as_array().unwrap().iter().any(|f| f["path"] == "src/orchestrator.rs"));

        // 4) Create thread, seed messages, fork, rewind conversation, and handoff
        let (st, detail) = send_json(
            &app,
            "POST",
            "/api/threads",
            Some(json!({ "projectId": pid, "title": "Feature X" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let tid = detail["summary"]["id"].as_str().unwrap().to_string();

        let mk = |role: star_protocol::MessageRole, text: &str| star_protocol::ChatMessage {
            id: String::new(),
            thread_id: tid.clone(),
            run_id: Some("r1".into()),
            role,
            text: text.into(),
            reasoning: None,
            reasoning_ms: None,
            tool_steps: vec![],
            model_label: None,
            input_tokens: None,
            output_tokens: None,
            cost_usd: None,
            duration_ms: None,
            tokens_per_sec: None,
            attachments: vec![],
            parent_id: None,
            turn_mode: star_protocol::TurnMode::Normal,
            is_compaction: false,
            created_at: String::new(),
        };
        let _m1 = store.add_message(&mk(star_protocol::MessageRole::User, "step 1")).unwrap();
        let m2 = store.add_message(&mk(star_protocol::MessageRole::Assistant, "done 1")).unwrap();
        let _m3 = store.add_message(&mk(star_protocol::MessageRole::User, "step 2")).unwrap();
        let cp = store
            .add_checkpoint(&star_protocol::Checkpoint {
                id: String::new(),
                thread_id: tid.clone(),
                run_id: "r1".into(),
                label: "CP 1".into(),
                git_ref: None,
                message_id: Some(m2.id.clone()),
                created_at: String::new(),
            })
            .unwrap();

        let (st, forked) = send_json(
            &app,
            "POST",
            &format!("/api/threads/{tid}/fork"),
            Some(json!({ "messageId": m2.id })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(forked["messages"].as_array().unwrap().len(), 2);

        let (st, rewound) = send_json(
            &app,
            "POST",
            &format!("/api/threads/{tid}/rewind"),
            Some(json!({ "checkpointId": cp.id, "mode": "conversation-only" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(rewound["messages"].as_array().unwrap().len(), 2);

        let (st, handed) = send_json(
            &app,
            "POST",
            &format!("/api/threads/{tid}/handoff"),
            Some(json!({ "goal": "Finish phase 2" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(handed["summary"]["title"], "Finish phase 2");
        assert_eq!(handed["messages"][0]["isCompaction"], true);

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn telemetry_preview_and_owner_portal_config_proxy() {
        let tmp = std::env::temp_dir().join(format!("star-owner-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();

        // Spin up a mock self-hosted Owner Telemetry server to verify bearer auth & proxy.
        let expected_key = "owner-secret-key-test-123";
        let mock_key = expected_key.to_string();
        let mock_vps = Router::new().route(
            "/api/owner/overview",
            get(move |headers: axum::http::HeaderMap| {
                let expected = format!("Bearer {mock_key}");
                async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != expected {
                        return (StatusCode::UNAUTHORIZED, axum::Json(json!({ "error": "unauthorized" })));
                    }
                    (
                        StatusCode::OK,
                        axum::Json(json!({
                            "kpis": {
                                "totalInstalls": 42,
                                "activeNow": 5,
                                "dau": 14,
                                "wau": 29,
                                "mau": 40
                            },
                            "daily30d": [],
                            "versions": [{ "version": "0.2.0", "count": 42 }],
                            "os": [{ "os": "windows", "count": 42 }],
                            "channels": [{ "channel": "stable", "count": 40 }],
                            "recentInstalls": []
                        })),
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = listener.local_addr().unwrap();
        let mock_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, mock_vps).await;
        });

        let store = Arc::new(StarStore::in_memory().unwrap());
        let state = AppState::with_data_dir(store.clone(), resolve_web_dir(), tmp.clone());
        let app = build_app(state);

        // 1) Minimal telemetry preview exposes exact non-PII payload.
        let (st, preview) = send_json(&app, "GET", "/api/telemetry/preview", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(preview["payload"]["os"], std::env::consts::OS);
        assert!(preview["installId"].as_str().unwrap().len() >= 16);

        // 2) Owner config starts locked with no admin key.
        let (st, cfg0) = send_json(&app, "GET", "/api/owner/config", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(cfg0["unlocked"], false);
        assert_eq!(cfg0["hasAdminKey"], false);

        // 3) Save Owner VPS URL + admin key; verify admin key is NEVER returned in JSON.
        let vps_url = format!("http://{mock_addr}");
        let (st, saved) = send_json(
            &app,
            "POST",
            "/api/owner/config",
            Some(json!({ "serverUrl": vps_url, "adminKey": expected_key })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(saved["unlocked"], true);
        assert_eq!(saved["hasAdminKey"], true);
        assert!(!serde_json::to_string(&saved).unwrap().contains(expected_key));

        // 4) Fetch /api/owner/stats?skipGithub=1 -> proxies Bearer key to mock VPS cleanly.
        let (st, stats) = send_json(&app, "GET", "/api/owner/stats?skipGithub=1", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(stats["connected"], true);
        assert_eq!(stats["telemetry"]["kpis"]["totalInstalls"], 42);
        assert_eq!(stats["telemetry"]["kpis"]["activeNow"], 5);
        assert!(!serde_json::to_string(&stats).unwrap().contains(expected_key));

        // 5) Clear Owner config wipes vault secret cleanly.
        let (st, cleared) = send_json(&app, "DELETE", "/api/owner/config", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(cleared["unlocked"], false);
        assert_eq!(cleared["hasAdminKey"], false);

        mock_handle.abort();
        let _ = std::fs::remove_dir_all(tmp);
    }
}
