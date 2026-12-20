use crate::auth_manager::AuthFlowManager;
use async_trait::async_trait;
use star_protocol::{
    AnswerQuestionRequest, ApprovalId, ApprovalRequest, ApprovalState, AuthMethodKind,
    BillingSource, BootstrapSnapshot, ChatMessage, ProviderAccountView, ProviderAuthState,
    ProviderId, ProviderQuotaSnapshot, ProviderView, QuestionPrompt, QueuedMessageView,
    SendMessageRequest, ServerEvent, ThreadId, ThreadStatus, TodoItem, UpdateCheckResult,
};
use star_providers::auth::oauth::{is_token_expired, needs_token_refresh, refresh_oauth_token};
use star_providers::auth::registry::is_github_models;
use star_providers::{
    ApprovalGate, McpClientPool, ProviderAuthInfo, ProviderRunner, SshMcpEndpoint,
    supports_cli_auth,
};
use star_store::StarStore;
use star_workspace::TelemetryMonitor;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{broadcast, oneshot, watch};

static LOGIN_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct QueuedTurn {
    pub id: String,
    pub req: SendMessageRequest,
    pub created_at: String,
}

impl QueuedTurn {
    pub fn to_view(&self) -> QueuedMessageView {
        QueuedMessageView {
            id: self.id.clone(),
            text: self.req.text.clone(),
            turn_mode: self.req.turn_mode.clone(),
            attachments_count: self.req.attachments.len(),
            created_at: self.created_at.clone(),
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<StarStore>,
    pub runner: ProviderRunner,
    pub telemetry: TelemetryMonitor,
    pub mcp_pool: Arc<McpClientPool>,
    pub events_tx: broadcast::Sender<ServerEvent>,
    pub active_runs: Arc<Mutex<HashMap<ThreadId, watch::Sender<bool>>>>,
    pub live_messages: Arc<Mutex<HashMap<ThreadId, Arc<Mutex<ChatMessage>>>>>,
    pub thread_todos: Arc<Mutex<HashMap<ThreadId, Vec<TodoItem>>>>,
    pub queued_turns: Arc<Mutex<HashMap<ThreadId, Vec<QueuedTurn>>>>,
    pub pending_approvals: Arc<Mutex<HashMap<ApprovalId, oneshot::Sender<bool>>>>,
    pub pending_questions: Arc<Mutex<HashMap<String, (QuestionPrompt, oneshot::Sender<AnswerQuestionRequest>)>>>,
    pub provider_auth: Arc<Mutex<HashMap<ProviderId, ProviderAuthInfo>>>,
    pub provider_quotas: Arc<Mutex<HashMap<ProviderId, u8>>>,
    pub quota_snapshots: Arc<Mutex<Vec<ProviderQuotaSnapshot>>>,
    pub quota_last_refresh: Arc<Mutex<Option<Instant>>>,
    pub quota_refreshing: Arc<AtomicBool>,
    pub active_logins: Arc<Mutex<HashMap<ProviderId, (u64, watch::Sender<bool>)>>>,
    pub auth_flows: AuthFlowManager,
    pub server_origin: Arc<Mutex<String>>,
    pub latest_update: Arc<Mutex<Option<UpdateCheckResult>>>,
    pub updating: Arc<AtomicBool>,
    pub mcp_token: String,
    pub app_root: PathBuf,
    pub web_dir: PathBuf,
    pub data_dir: PathBuf,
}

fn load_or_create_mcp_token(data_dir: &std::path::Path) -> String {
    let path = data_dir.join("mcp.token");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 24 {
            return trimmed.to_string();
        }
    }
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(&path, &token);
    token
}

impl AppState {
    pub fn new(store: Arc<StarStore>, web_dir: PathBuf) -> Self {
        let data_dir = web_dir
            .parent()
            .map(|p| p.join(".star-data"))
            .unwrap_or_else(|| PathBuf::from(".star-data"));
        Self::with_data_dir(store, web_dir, data_dir)
    }

    pub fn with_data_dir(store: Arc<StarStore>, web_dir: PathBuf, data_dir: PathBuf) -> Self {
        let (events_tx, _) = broadcast::channel(512);
        let mcp_token = load_or_create_mcp_token(&data_dir);
        let runner = ProviderRunner::new();
        let mcp_pool = Arc::new(McpClientPool::new(runner.http_client().clone()));
        let app_root = web_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(crate::resolve_app_root);
        Self {
            store,
            runner,
            telemetry: TelemetryMonitor::new(),
            mcp_pool,
            events_tx,
            active_runs: Arc::new(Mutex::new(HashMap::new())),
            live_messages: Arc::new(Mutex::new(HashMap::new())),
            thread_todos: Arc::new(Mutex::new(HashMap::new())),
            queued_turns: Arc::new(Mutex::new(HashMap::new())),
            pending_approvals: Arc::new(Mutex::new(HashMap::new())),
            pending_questions: Arc::new(Mutex::new(HashMap::new())),
            provider_auth: Arc::new(Mutex::new(HashMap::new())),
            provider_quotas: Arc::new(Mutex::new(HashMap::new())),
            quota_snapshots: Arc::new(Mutex::new(Vec::new())),
            quota_last_refresh: Arc::new(Mutex::new(None)),
            quota_refreshing: Arc::new(AtomicBool::new(false)),
            active_logins: Arc::new(Mutex::new(HashMap::new())),
            auth_flows: AuthFlowManager::new(),
            server_origin: Arc::new(Mutex::new("http://127.0.0.1:7410".into())),
            latest_update: Arc::new(Mutex::new(None)),
            updating: Arc::new(AtomicBool::new(false)),
            mcp_token,
            app_root,
            web_dir,
            data_dir,
        }
    }

    pub fn set_latest_update(&self, update: UpdateCheckResult) {
        if let Ok(mut guard) = self.latest_update.lock() {
            *guard = Some(update);
        }
    }

    pub fn latest_update(&self) -> Option<UpdateCheckResult> {
        self.latest_update.lock().ok().and_then(|g| g.clone())
    }

    pub fn is_updating(&self) -> bool {
        self.updating.load(Ordering::SeqCst)
    }

    pub fn try_begin_update(&self) -> bool {
        self.updating
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn finish_update(&self) {
        self.updating.store(false, Ordering::SeqCst);
    }

    pub fn get_thread_todos(&self, thread_id: &str) -> Vec<TodoItem> {
        self.thread_todos
            .lock()
            .ok()
            .and_then(|m| m.get(thread_id).cloned())
            .unwrap_or_default()
    }

    pub fn set_thread_todos(&self, thread_id: &str, todos: Vec<TodoItem>) {
        if let Ok(mut map) = self.thread_todos.lock() {
            map.insert(thread_id.to_string(), todos.clone());
        }
        self.broadcast(ServerEvent::TodosUpdated {
            thread_id: thread_id.to_string(),
            todos,
        });
    }

    pub fn list_queued_views(&self, thread_id: &str) -> Vec<QueuedMessageView> {
        self.queued_turns
            .lock()
            .ok()
            .and_then(|m| m.get(thread_id).map(|v| v.iter().map(QueuedTurn::to_view).collect()))
            .unwrap_or_default()
    }

    pub fn enqueue_turn(&self, thread_id: &str, req: SendMessageRequest) -> QueuedMessageView {
        let item = QueuedTurn {
            id: star_store::new_id(),
            req,
            created_at: star_store::now_rfc3339(),
        };
        let view = item.to_view();
        let all_views = if let Ok(mut map) = self.queued_turns.lock() {
            let q = map.entry(thread_id.to_string()).or_default();
            q.push(item);
            q.iter().map(QueuedTurn::to_view).collect()
        } else {
            vec![view.clone()]
        };
        self.broadcast(ServerEvent::QueueUpdated {
            thread_id: thread_id.to_string(),
            queued: all_views,
        });
        view
    }

    pub fn pop_next_queued_turn(&self, thread_id: &str) -> Option<QueuedTurn> {
        let (popped, remaining) = {
            let mut map = self.queued_turns.lock().ok()?;
            let q = map.get_mut(thread_id)?;
            if q.is_empty() {
                return None;
            }
            let first = q.remove(0);
            let views: Vec<QueuedMessageView> = q.iter().map(QueuedTurn::to_view).collect();
            if q.is_empty() {
                map.remove(thread_id);
            }
            (first, views)
        };
        self.broadcast(ServerEvent::QueueUpdated {
            thread_id: thread_id.to_string(),
            queued: remaining,
        });
        Some(popped)
    }

    pub fn remove_queued_turn(&self, thread_id: &str, queue_id: &str) -> bool {
        let (removed, remaining) = {
            let Ok(mut map) = self.queued_turns.lock() else {
                return false;
            };
            let Some(q) = map.get_mut(thread_id) else {
                return false;
            };
            let before = q.len();
            q.retain(|item| item.id != queue_id);
            let removed = q.len() < before;
            let views: Vec<QueuedMessageView> = q.iter().map(QueuedTurn::to_view).collect();
            if q.is_empty() {
                map.remove(thread_id);
            }
            (removed, views)
        };
        if removed {
            self.broadcast(ServerEvent::QueueUpdated {
                thread_id: thread_id.to_string(),
                queued: remaining,
            });
        }
        removed
    }

    pub async fn sync_mcp_connectors(&self) {
        let mut all = self.store.list_connectors().unwrap_or_default();
        let ext = tokio::task::spawn_blocking(star_workspace::discover_external_connectors)
            .await
            .unwrap_or_default();
        all.extend(ext);
        // Never self-connect to Star Code's own loopback `star-ssh` endpoint
        let self_url = self.ssh_mcp_endpoint().url;
        all.retain(|c| c.url.as_deref() != Some(self_url.as_str()) && c.name != "star-ssh");
        self.mcp_pool.sync_connectors(&all).await;
    }

    pub fn ssh_mcp_endpoint(&self) -> SshMcpEndpoint {
        SshMcpEndpoint {
            url: format!("{}/mcp/ssh", self.server_origin().trim_end_matches('/')),
            bearer_token: self.mcp_token.clone(),
        }
    }

    pub fn set_server_origin(&self, origin: String) {
        if let Ok(mut guard) = self.server_origin.lock() {
            *guard = origin;
        }
    }

    pub fn server_origin(&self) -> String {
        self.server_origin
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "http://127.0.0.1:7410".into())
    }

    pub fn broadcast(&self, event: ServerEvent) {
        let _ = self.events_tx.send(event);
    }

    pub fn provider_views(&self) -> anyhow::Result<Vec<ProviderView>> {
        let configs = self.store.list_providers()?;
        let auth = self
            .provider_auth
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default();
        let quotas = self
            .provider_quotas
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default();
        let sessions = self.auth_flows.snapshot_views();
        let all_accounts = self.store.list_all_provider_accounts().unwrap_or_default();
        let mut accounts_by_provider: HashMap<String, Vec<ProviderAccountView>> = HashMap::new();
        for acct in all_accounts {
            accounts_by_provider
                .entry(acct.provider_id.clone())
                .or_default()
                .push(acct);
        }
        // Synthesize a clean non-secret account profile for legacy provider-level API keys
        // (stored in Windows Credential Manager) so existing providers automatically appear
        // in the connected account management UI with zero manual migration.
        for cfg in &configs {
            if !supports_cli_auth(&cfg.kind)
                && cfg.api_key.as_deref().is_some_and(|k| !k.trim().is_empty())
                && !accounts_by_provider.contains_key(&cfg.id)
            {
                let billing = if is_github_models(cfg) {
                    BillingSource::FreeOrIncluded
                } else {
                    BillingSource::ApiKey
                };
                accounts_by_provider.insert(
                    cfg.id.clone(),
                    vec![ProviderAccountView {
                        id: format!("legacy-{}", cfg.id),
                        provider_id: cfg.id.clone(),
                        method_id: "api-key".into(),
                        auth_kind: AuthMethodKind::ApiKey,
                        billing_source: billing,
                        active: true,
                        display_name: Some(format!("{} API Key", cfg.name)),
                        email: None,
                        username: None,
                        avatar_url: None,
                        plan_label: None,
                        scopes: vec![],
                        expires_at: None,
                        can_refresh: false,
                        status: ProviderAuthState::SignedIn,
                        status_detail: Some(format!(
                            "Stored securely in {}",
                            self.store.vault_backend_name()
                        )),
                        quota_summary: None,
                        quota_reset_at: None,
                        verified_at: None,
                        created_at: String::new(),
                        updated_at: String::new(),
                    }],
                );
            }
        }
        let mut views =
            ProviderRunner::build_provider_views_full(&configs, &auth, &accounts_by_provider, &sessions);
        for v in &mut views {
            if let Some(&pct) = quotas.get(&v.id) {
                v.quota_percent = Some(pct);
            }
        }
        Ok(views)
    }

    pub fn set_provider_quota(&self, provider_id: &str, pct: u8) {
        if let Ok(mut map) = self.provider_quotas.lock() {
            map.insert(provider_id.to_string(), pct);
        }
    }

    pub fn cached_quotas(&self) -> Vec<ProviderQuotaSnapshot> {
        self.quota_snapshots
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    /// Single-flight cached live quota refresh across enabled providers.
    /// Avoids duplicate CLI probes and broadcasts `QuotasUpdated` whenever values change.
    pub async fn refresh_provider_quotas(&self, force: bool) -> Vec<ProviderQuotaSnapshot> {
        if !force {
            let fresh = self
                .quota_last_refresh
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_some_and(|t| t.elapsed().as_secs() < 30);
            if fresh {
                let cached = self.cached_quotas();
                if !cached.is_empty() {
                    return cached;
                }
            }
        }
        if self
            .quota_refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return self.cached_quotas();
        }
        struct ResetFlag(Arc<AtomicBool>);
        impl Drop for ResetFlag {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = ResetFlag(self.quota_refreshing.clone());

        let Ok(configs) = self.store.list_providers() else {
            return self.cached_quotas();
        };
        let auth_snap = self
            .provider_auth
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default();
        let mut tasks = Vec::new();
        for (idx, cfg) in configs.into_iter().enumerate() {
            if !cfg.enabled {
                continue;
            }
            let account = auth_snap.get(&cfg.id).and_then(|a| a.account.clone());
            tasks.push(tokio::spawn(async move {
                (idx, ProviderRunner::fetch_provider_quota(&cfg, account).await)
            }));
        }

        let mut indexed = Vec::new();
        for t in tasks {
            if let Ok((idx, Some(snap))) = t.await {
                indexed.push((idx, snap));
            }
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        let quotas: Vec<ProviderQuotaSnapshot> = indexed.into_iter().map(|(_, s)| s).collect();

        let mut updated_min = false;
        for snap in &quotas {
            if let Some(min_pct) = snap.items.iter().map(|i| i.remaining_percent).min() {
                let prev = self
                    .provider_quotas
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&snap.provider_id).copied());
                if prev != Some(min_pct) {
                    self.set_provider_quota(&snap.provider_id, min_pct);
                    updated_min = true;
                }
            }
        }

        let prev_json = serde_json::to_string(&self.cached_quotas()).unwrap_or_default();
        let next_json = serde_json::to_string(&quotas).unwrap_or_default();
        if let Ok(mut slot) = self.quota_snapshots.lock() {
            *slot = quotas.clone();
        }
        if let Ok(mut ts) = self.quota_last_refresh.lock() {
            *ts = Some(Instant::now());
        }
        if prev_json != next_json {
            self.broadcast(ServerEvent::QuotasUpdated {
                quotas: quotas.clone(),
            });
        }
        if updated_min {
            self.broadcast_providers();
        }
        quotas
    }

    pub fn broadcast_providers(&self) {
        if let Ok(providers) = self.provider_views() {
            self.broadcast(ServerEvent::ProvidersUpdated { providers });
        }
    }

    pub fn broadcast_ssh_hosts(&self) {
        if let Ok(hosts) = self.store.list_ssh_host_views() {
            self.broadcast(ServerEvent::SshHostsUpdated { hosts });
        }
    }

    pub fn set_provider_auth(&self, provider_id: &str, info: ProviderAuthInfo) {
        if let Ok(mut map) = self.provider_auth.lock() {
            map.insert(provider_id.to_string(), info);
        }
    }

    pub fn register_login(&self, provider_id: &str) -> (u64, watch::Receiver<bool>) {
        let seq = LOGIN_SEQ.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = watch::channel(false);
        if let Ok(mut map) = self.active_logins.lock() {
            if let Some((_, prev_tx)) = map.insert(provider_id.to_string(), (seq, tx)) {
                let _ = prev_tx.send(true);
            }
        }
        (seq, rx)
    }

    pub fn is_login_current(&self, provider_id: &str, seq: u64) -> bool {
        self.active_logins
            .lock()
            .ok()
            .and_then(|m| m.get(provider_id).map(|(s, _)| *s == seq))
            .unwrap_or(false)
    }

    pub fn clear_login_if_current(&self, provider_id: &str, seq: u64) -> bool {
        if let Ok(mut map) = self.active_logins.lock() {
            if map.get(provider_id).is_some_and(|(s, _)| *s == seq) {
                map.remove(provider_id);
                return true;
            }
        }
        false
    }

    pub fn cancel_provider_login(&self, provider_id: &str) -> bool {
        if let Ok(mut map) = self.active_logins.lock() {
            if let Some((_, tx)) = map.remove(provider_id) {
                let _ = tx.send(true);
                return true;
            }
        }
        false
    }

    pub async fn refresh_provider_auth(&self, provider_id: &str) -> Option<ProviderAuthInfo> {
        let cfg = self.store.get_provider(provider_id).ok()?;
        if !supports_cli_auth(&cfg.kind) {
            return None;
        }
        let info = ProviderRunner::check_provider_auth(&cfg).await;
        // Do not overwrite an active Pending browser login flow.
        let is_pending = self
            .active_logins
            .lock()
            .map(|m| m.contains_key(provider_id))
            .unwrap_or(false);
        if !is_pending {
            self.set_provider_auth(provider_id, info.clone());
            self.broadcast_providers();
        }
        Some(info)
    }

    pub async fn refresh_all_provider_auth(&self) {
        let Ok(configs) = self.store.list_providers() else {
            return;
        };
        let mut tasks = Vec::new();
        for cfg in configs {
            if !supports_cli_auth(&cfg.kind) {
                continue;
            }
            let id = cfg.id.clone();
            tasks.push(tokio::spawn(async move {
                let info = ProviderRunner::check_provider_auth(&cfg).await;
                (id, info)
            }));
        }
        let mut changed = false;
        for t in tasks {
            if let Ok((id, info)) = t.await {
                if info.state == ProviderAuthState::NotApplicable {
                    continue;
                }
                let is_pending = self
                    .active_logins
                    .lock()
                    .map(|m| m.contains_key(&id))
                    .unwrap_or(false);
                if !is_pending {
                    self.set_provider_auth(&id, info);
                    changed = true;
                }
            }
        }
        // Check saved HTTP OAuth accounts for impending/past token expiry and refresh silently
        // when a refresh token is available.
        if let Ok(accounts) = self.store.list_all_provider_accounts() {
            for mut acct in accounts {
                if !acct.active {
                    continue;
                }
                if needs_token_refresh(acct.expires_at.as_deref(), 300) {
                    if let Ok(Some(secret)) = self.store.get_provider_account_secret(&acct.id) {
                        if secret.refresh_token.as_deref().is_some_and(|s| !s.trim().is_empty())
                            && secret.token_endpoint.as_deref().is_some_and(|s| !s.trim().is_empty())
                        {
                            match refresh_oauth_token(self.runner.http_client(), &secret).await {
                                Ok((refreshed, new_exp)) => {
                                    let _ = self.store.update_provider_account_tokens(
                                        &acct.id,
                                        &refreshed,
                                        new_exp,
                                        ProviderAuthState::SignedIn,
                                        Some("Session refreshed automatically".into()),
                                    );
                                    changed = true;
                                }
                                Err(_) if is_token_expired(acct.expires_at.as_deref()) => {
                                    acct.status = ProviderAuthState::Expired;
                                    acct.status_detail = Some("Session expired — click Reconnect.".into());
                                    let _ = self.store.upsert_provider_account(&acct, None);
                                    changed = true;
                                }
                                Err(_) => {}
                            }
                        } else if is_token_expired(acct.expires_at.as_deref())
                            && acct.status != ProviderAuthState::Expired
                        {
                            acct.status = ProviderAuthState::Expired;
                            acct.status_detail = Some("Session expired — click Reconnect.".into());
                            let _ = self.store.upsert_provider_account(&acct, None);
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            self.broadcast_providers();
        }
    }

    pub fn bootstrap_snapshot(&self) -> anyhow::Result<BootstrapSnapshot> {
        Ok(BootstrapSnapshot {
            host: self.telemetry.sample(),
            projects: self.store.list_projects()?,
            threads: self.store.list_threads()?,
            providers: self.provider_views()?,
            settings: self.store.get_settings()?,
            ssh_hosts: self.store.list_ssh_host_views()?,
            trusted_workspaces: self.store.list_trusted_workspaces()?,
            available_update: self.latest_update().filter(|u| u.update_available),
            quotas: self.cached_quotas(),
            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        })
    }

    pub fn set_live_message(&self, thread_id: &str, msg: Arc<Mutex<ChatMessage>>) {
        if let Ok(mut map) = self.live_messages.lock() {
            map.insert(thread_id.to_string(), msg);
        }
    }

    pub fn clear_live_message(&self, thread_id: &str, message_id: &str) {
        if let Ok(mut map) = self.live_messages.lock() {
            let matches = map
                .get(thread_id)
                .and_then(|entry| entry.lock().ok().map(|m| m.id == message_id))
                .unwrap_or(false);
            if matches {
                map.remove(thread_id);
            }
        }
    }

    pub fn live_message_snapshot(&self, thread_id: &str) -> Option<ChatMessage> {
        let entry = self.live_messages.lock().ok()?.get(thread_id).cloned()?;
        let snap = entry.lock().ok()?.clone();
        Some(snap)
    }

    /// Resolve a thread's working directory strictly:
    /// - Threads bound to a worktree or project require that directory to exist on disk
    ///   (never silently falling back to the daemon directory).
    /// - Intentionally projectless threads fall back to the daemon's current directory.
    pub fn resolve_thread_cwd_checked(&self, thread_id: &str) -> anyhow::Result<Option<PathBuf>> {
        let thread = self.store.get_thread(thread_id)?;
        if let Some(wt) = thread.worktree_path.as_deref().filter(|s| !s.trim().is_empty()) {
            let p = PathBuf::from(wt);
            if p.is_dir() {
                return Ok(Some(p));
            }
            anyhow::bail!(
                "Thread worktree folder '{}' no longer exists on disk. Reopen or recreate the worktree before running workspace actions.",
                wt
            );
        }
        if let Some(pid) = thread.project_id.as_deref().filter(|s| !s.trim().is_empty()) {
            let project = self.store.get_project(pid).map_err(|_| {
                anyhow::anyhow!("The project assigned to this thread no longer exists.")
            })?;
            let p = PathBuf::from(&project.path);
            if p.is_dir() {
                return Ok(Some(p));
            }
            anyhow::bail!(
                "Project folder '{}' no longer exists on disk. Update the project path in the sidebar before continuing.",
                project.path
            );
        }
        Ok(std::env::current_dir().ok())
    }

    pub fn resolve_thread_cwd(&self, thread_id: &str) -> Option<PathBuf> {
        self.resolve_thread_cwd_checked(thread_id).ok().flatten()
    }

    pub fn resolve_approval(&self, approval_id: &str, approved: bool) -> anyhow::Result<ApprovalRequest> {
        let _runs = self.active_runs.lock().map_err(|_| anyhow::anyhow!("Run registry unavailable"))?;
        let current = self.store.get_approval(approval_id)?;
        if current.state != ApprovalState::Pending {
            return Ok(current);
        }
        let state = if approved {
            ApprovalState::Approved
        } else {
            ApprovalState::Declined
        };
        let updated = self.store.update_approval_state(approval_id, state)?;
        if let Ok(mut map) = self.pending_approvals.lock() {
            if let Some(tx) = map.remove(approval_id) {
                let _ = tx.send(approved);
            }
        }
        self.broadcast(ServerEvent::ApprovalUpdated {
            approval: updated.clone(),
        });
        if let Ok(thread) = self.store.get_thread(&updated.thread_id) {
            self.broadcast(ServerEvent::ThreadUpdated { thread });
        }
        Ok(updated)
    }

    pub fn pending_questions_for_thread(&self, thread_id: &str) -> Vec<QuestionPrompt> {
        let Ok(map) = self.pending_questions.lock() else {
            return Vec::new();
        };
        let mut out: Vec<QuestionPrompt> = map
            .values()
            .filter(|(p, _)| p.thread_id == thread_id)
            .map(|(p, _)| p.clone())
            .collect();
        out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        out
    }

    pub fn active_thread_id_hint(&self) -> Option<String> {
        let runs = self.active_runs.lock().ok()?;
        if runs.len() == 1 {
            return runs.keys().next().cloned();
        }
        runs.keys().next().cloned()
    }

    pub fn cancel_rx_for_thread(&self, thread_id: &str) -> Option<watch::Receiver<bool>> {
        self.active_runs
            .lock()
            .ok()
            .and_then(|runs| runs.get(thread_id).map(|tx| tx.subscribe()))
    }

    pub fn resolve_question(&self, question_id: &str, answer: AnswerQuestionRequest) -> anyhow::Result<QuestionPrompt> {
        let entry = self
            .pending_questions
            .lock()
            .map_err(|_| anyhow::anyhow!("Question registry unavailable"))?
            .remove(question_id);
        let Some((prompt, tx)) = entry else {
            anyhow::bail!("Question not found or already answered: {question_id}");
        };
        let _ = tx.send(answer);
        self.broadcast(ServerEvent::QuestionResolved {
            thread_id: prompt.thread_id.clone(),
            question_id: prompt.id.clone(),
        });
        Ok(prompt)
    }

    pub fn cancel_questions_for_thread(&self, thread_id: &str) {
        let removed: Vec<(QuestionPrompt, oneshot::Sender<AnswerQuestionRequest>)> = {
            let Ok(mut map) = self.pending_questions.lock() else {
                return;
            };
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, (p, _))| p.thread_id == thread_id)
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter().filter_map(|id| map.remove(&id)).collect()
        };
        for (prompt, tx) in removed {
            let _ = tx.send(AnswerQuestionRequest {
                answers: Vec::new(),
                dismissed: true,
            });
            self.broadcast(ServerEvent::QuestionResolved {
                thread_id: prompt.thread_id,
                question_id: prompt.id,
            });
        }
    }

    pub async fn ask_user_question(
        &self,
        mut prompt: QuestionPrompt,
        cancel: Option<watch::Receiver<bool>>,
    ) -> Option<AnswerQuestionRequest> {
        if let Some(ref rx) = cancel {
            if *rx.borrow() {
                return None;
            }
        }
        if prompt.id.is_empty() {
            prompt.id = star_store::new_id();
        }
        if prompt.created_at.is_empty() {
            prompt.created_at = star_store::now_rfc3339();
        }
        let qid = prompt.id.clone();
        let tid = prompt.thread_id.clone();
        let (tx, rx) = oneshot::channel();
        {
            let Ok(mut map) = self.pending_questions.lock() else {
                return None;
            };
            map.insert(qid.clone(), (prompt.clone(), tx));
        }
        self.broadcast(ServerEvent::QuestionPrompt { prompt });

        let timeout = tokio::time::sleep(std::time::Duration::from_secs(900));
        tokio::pin!(timeout);

        let result = match cancel {
            Some(mut cancel_rx) => {
                tokio::select! {
                    res = rx => res.ok(),
                    _ = async {
                        while !*cancel_rx.borrow() {
                            if cancel_rx.changed().await.is_err() {
                                break;
                            }
                        }
                    } => None,
                    _ = &mut timeout => None,
                }
            }
            None => {
                tokio::select! {
                    res = rx => res.ok(),
                    _ = &mut timeout => None,
                }
            }
        };

        let still_present = self
            .pending_questions
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&qid))
            .is_some();
        if still_present {
            self.broadcast(ServerEvent::QuestionResolved {
                thread_id: tid,
                question_id: qid,
            });
        }
        result
    }
}

/// Bridges `star_providers::ApprovalGate` into SQLite persistence + live WebSocket approval cards.
pub struct ServerApprovalGate {
    state: AppState,
    cancel: watch::Receiver<bool>,
}

impl ServerApprovalGate {
    pub fn new(state: AppState, cancel: watch::Receiver<bool>) -> Self {
        Self { state, cancel }
    }

    fn register(&self, req: ApprovalRequest) -> Option<(ApprovalRequest, oneshot::Receiver<bool>)> {
        let _runs = self.state.active_runs.lock().ok()?;
        if *self.cancel.borrow() { return None; }
        let (tx, rx) = oneshot::channel();
        let mut pending = self.state.pending_approvals.lock().ok()?;
        let saved = self.state.store.create_approval(&req).ok()?;
        pending.insert(saved.id.clone(), tx);
        drop(pending);

        if let Ok(thread) = self
            .state
            .store
            .set_thread_status(&saved.thread_id, ThreadStatus::WaitingApproval)
        {
            self.state.broadcast(ServerEvent::ThreadUpdated { thread });
        }
        self.state.broadcast(ServerEvent::ApprovalUpdated {
            approval: saved.clone(),
        });

        Some((saved, rx))
    }
}

#[async_trait]
impl ApprovalGate for ServerApprovalGate {
    async fn request_approval(&self, req: ApprovalRequest) -> bool {
        let Some((saved, rx)) = self.register(req) else { return false };
        let mut cancel_rx = self.cancel.clone();
        let approved = tokio::select! {
            res = rx => res.unwrap_or(false),
            _ = async {
                while !*cancel_rx.borrow() {
                    if cancel_rx.changed().await.is_err() {
                        break;
                    }
                }
            } => {
                if let Ok(mut map) = self.state.pending_approvals.lock() {
                    map.remove(&saved.id);
                }
                false
            }
        };

        let Ok(_runs) = self.state.active_runs.lock() else { return false };
        if *self.cancel.borrow() { return false; }
        if let Ok(thread) = self.state.store.set_thread_status(&saved.thread_id, ThreadStatus::Running)
        {
            self.state.broadcast(ServerEvent::ThreadUpdated { thread });
        }

        approved
    }

    async fn ask_question(&self, req: QuestionPrompt) -> Option<AnswerQuestionRequest> {
        self.state
            .ask_user_question(req, Some(self.cancel.clone()))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stopped_approval_cannot_revive_a_settled_thread_or_change_decision() {
        let store = Arc::new(StarStore::in_memory().unwrap());
        let thread = store.create_thread(&serde_json::from_str("{}").unwrap()).unwrap();
        let state = AppState::new(store, PathBuf::new());
        let (tx, rx) = watch::channel(false);
        state.active_runs.lock().unwrap().insert(thread.id.clone(), tx);
        let gate = ServerApprovalGate::new(state.clone(), rx);
        let req = ApprovalRequest {
            id: "test-approval".into(), thread_id: thread.id.clone(), run_id: "run".into(),
            title: "Test".into(), command: "test".into(), detail: None,
            state: ApprovalState::Pending, created_at: String::new(),
        };
        let mut events = state.events_tx.subscribe();
        let waiting = tokio::spawn(async move { gate.request_approval(req).await });
        assert!(matches!(events.recv().await.unwrap(), ServerEvent::ThreadUpdated { .. }));
        crate::orchestrator::stop_thread_run(&state, &thread.id);
        state.store.set_thread_status(&thread.id, ThreadStatus::Settled).unwrap();
        assert!(!waiting.await.unwrap());
        assert_eq!(state.store.get_thread(&thread.id).unwrap().status, ThreadStatus::Settled);
        assert_eq!(state.resolve_approval("test-approval", true).unwrap().state, ApprovalState::Declined);
        assert!(state.pending_approvals.lock().unwrap().is_empty());
    }

    #[test]
    fn missing_project_directory_does_not_fallback_to_daemon_cwd() {
        let store = Arc::new(StarStore::in_memory().unwrap());
        let missing_dir = std::env::temp_dir().join("star-code-definitely-missing-dir-9999");
        let _ = std::fs::remove_dir_all(&missing_dir);
        let project = store
            .create_project(&star_protocol::CreateProjectRequest {
                name: "Missing".into(),
                path: missing_dir.to_string_lossy().to_string(),
                icon: None,
            })
            .unwrap();
        let bound_thread = store
            .create_thread(&star_protocol::CreateThreadRequest {
                project_id: Some(project.id),
                kind: star_protocol::ThreadKind::Code,
                title: Some("Bound".into()),
                model_selection: None,
                permission_mode: None,
                create_worktree: None,
            })
            .unwrap();
        let projectless_thread = store
            .create_thread(&serde_json::from_str("{}").unwrap())
            .unwrap();
        let state = AppState::new(store, PathBuf::new());

        assert!(state.resolve_thread_cwd_checked(&bound_thread.id).is_err());
        assert!(state.resolve_thread_cwd_checked(&projectless_thread.id).is_ok());
    }

    #[tokio::test]
    async fn question_prompt_resolves_and_cancels_cleanly() {
        let store = Arc::new(StarStore::in_memory().unwrap());
        let thread = store.create_thread(&serde_json::from_str("{}").unwrap()).unwrap();
        let state = AppState::new(store, PathBuf::new());
        let mut events = state.events_tx.subscribe();

        let prompt = QuestionPrompt {
            id: "q-1".into(),
            thread_id: thread.id.clone(),
            run_id: "r-1".into(),
            questions: vec![star_protocol::QuestionItem {
                question: "Which mode?".into(),
                options: vec!["(Recommended) Fast".into(), "Deep".into()],
                is_multi_select: false,
            }],
            created_at: String::new(),
        };
        let state_bg = state.clone();
        let waiter = tokio::spawn(async move { state_bg.ask_user_question(prompt, None).await });

        match events.recv().await.unwrap() {
            ServerEvent::QuestionPrompt { prompt } => assert_eq!(prompt.id, "q-1"),
            other => panic!("expected QuestionPrompt, got {other:?}"),
        }
        assert_eq!(state.pending_questions_for_thread(&thread.id).len(), 1);

        state
            .resolve_question(
                "q-1",
                AnswerQuestionRequest {
                    answers: vec![star_protocol::QuestionAnswerItem {
                        question: "Which mode?".into(),
                        selected: vec!["Fast".into()],
                        custom_text: None,
                    }],
                    dismissed: false,
                },
            )
            .unwrap();

        let ans = waiter.await.unwrap().expect("answer received");
        assert!(!ans.dismissed);
        assert_eq!(ans.answers[0].selected, vec!["Fast".to_string()]);
        assert!(state.pending_questions_for_thread(&thread.id).is_empty());
    }

    #[test]
    fn live_message_snapshot_guards_against_stale_cleanup() {
        let store = Arc::new(StarStore::in_memory().unwrap());
        let state = AppState::new(store, PathBuf::new());
        let msg_a = Arc::new(Mutex::new(ChatMessage {
            id: "msg-a".into(),
            thread_id: "t1".into(),
            run_id: Some("r1".into()),
            role: star_protocol::MessageRole::Assistant,
            text: "streaming...".into(),
            reasoning: Some("thinking".into()),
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
        }));
        let msg_b = Arc::new(Mutex::new(ChatMessage {
            id: "msg-b".into(),
            thread_id: "t1".into(),
            run_id: Some("r2".into()),
            role: star_protocol::MessageRole::Assistant,
            text: "replacement".into(),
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
        }));

        state.set_live_message("t1", msg_a);
        assert_eq!(state.live_message_snapshot("t1").unwrap().text, "streaming...");

        state.set_live_message("t1", msg_b);
        // Stale cleanup for msg-a must not remove msg-b.
        state.clear_live_message("t1", "msg-a");
        assert_eq!(state.live_message_snapshot("t1").unwrap().id, "msg-b");

        state.clear_live_message("t1", "msg-b");
        assert!(state.live_message_snapshot("t1").is_none());
    }
}
