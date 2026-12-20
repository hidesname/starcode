//! Star Code persistence layer: a thread-safe SQLite store (WAL mode, foreign keys ON).
//!
//! All public methods take `&self`; the underlying connection is guarded by a mutex so a
//! single `StarStore` (typically wrapped in an `Arc`) can be shared across tasks/threads.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Serialize, de::DeserializeOwned};
use star_protocol::{
    AddProjectScriptRequest, AppSettings, ApprovalRequest, ApprovalState, AuthMethodKind,
    BillingSource, ChatMessage, Checkpoint, ConnectorItem, CreateIdeaRequest, CreateProjectRequest,
    CreateScheduledTaskRequest, CreateThreadRequest, IdeaItem, MessageAttachment, MessageRole,
    ModelDescriptor, ModelSelection, ModelUsageStat, OwnerConfigView, PermissionMode, Project,
    ProjectScript, ProviderAccountSecret, ProviderAccountView, ProviderAuthState,
    ProviderCapabilities, ProviderConfig, ProviderKind, ScheduledTask, SshAuthKind, SshHostConfig,
    SshHostView, ThreadDetail, ThreadStatus, ThreadSummary, ToolStep, TurnMode, UpdateIdeaRequest,
    UpdateProjectRequest, UpdateScheduledTaskRequest, UpsertConnectorRequest,
    UpsertProviderRequest, UpsertSshHostRequest,
};
use star_workspace::instructions::normalize_workspace_key;
use star_workspace::vault::{SecretVault, is_protected_marker};

/// Typed error for lookups that found nothing. Returned inside `anyhow::Error`;
/// callers can `err.downcast_ref::<StoreError>()` to map to HTTP 404.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{kind} not found: {id}")]
    NotFound { kind: &'static str, id: String },
}

fn not_found(kind: &'static str, id: &str) -> anyhow::Error {
    StoreError::NotFound { kind, id: id.to_string() }.into()
}

/// Returns true when the error is a [`StoreError::NotFound`].
pub fn is_not_found(err: &anyhow::Error) -> bool {
    matches!(err.downcast_ref::<StoreError>(), Some(StoreError::NotFound { .. }))
}

/// Partial update for a thread (matches `PATCH /api/threads/{id}` plus server-side fields).
/// `None` means "leave unchanged".
#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadUpdate {
    pub title: Option<String>,
    pub status: Option<ThreadStatus>,
    pub model_selection: Option<ModelSelection>,
    pub permission_mode: Option<PermissionMode>,
    pub branch: Option<String>,
    pub worktree_path: Option<String>,
}

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS schema_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS projects (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    path       TEXT NOT NULL,
    badge      TEXT NOT NULL,
    icon       TEXT,
    scripts    TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS threads (
    id              TEXT PRIMARY KEY,
    project_id      TEXT REFERENCES projects(id) ON DELETE CASCADE,
    title           TEXT NOT NULL,
    branch          TEXT,
    worktree_path   TEXT,
    status          TEXT NOT NULL,
    provider_id     TEXT NOT NULL,
    model_id        TEXT NOT NULL,
    effort          TEXT,
    permission_mode TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_threads_project ON threads(project_id);
CREATE TABLE IF NOT EXISTS messages (
    id            TEXT PRIMARY KEY,
    thread_id     TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    run_id        TEXT,
    role          TEXT NOT NULL,
    text          TEXT NOT NULL,
    reasoning     TEXT,
    reasoning_ms  INTEGER,
    tool_steps    TEXT NOT NULL DEFAULT '[]',
    model_label   TEXT,
    input_tokens  INTEGER,
    output_tokens INTEGER,
    cost_usd      REAL,
    duration_ms   INTEGER,
    tokens_per_sec REAL,
    attachments_json TEXT,
    parent_id     TEXT,
    turn_mode     TEXT,
    is_compaction INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    seq           INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id, seq);
CREATE TABLE IF NOT EXISTS approvals (
    id         TEXT PRIMARY KEY,
    thread_id  TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    run_id     TEXT NOT NULL,
    title      TEXT NOT NULL,
    command    TEXT NOT NULL,
    detail     TEXT,
    state      TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_approvals_thread ON approvals(thread_id);
CREATE TABLE IF NOT EXISTS checkpoints (
    id         TEXT PRIMARY KEY,
    thread_id  TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    run_id     TEXT NOT NULL,
    label      TEXT NOT NULL,
    git_ref    TEXT,
    message_id TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_checkpoints_thread ON checkpoints(thread_id);
CREATE TABLE IF NOT EXISTS trusted_workspaces (
    path       TEXT PRIMARY KEY,
    trusted_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS providers (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    kind         TEXT NOT NULL,
    enabled      INTEGER NOT NULL,
    base_url     TEXT,
    api_key      TEXT,
    command      TEXT,
    args         TEXT NOT NULL DEFAULT '[]',
    headers      TEXT NOT NULL DEFAULT '{}',
    models       TEXT NOT NULL DEFAULT '[]',
    capabilities TEXT NOT NULL DEFAULT '{}',
    sort_order   INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS scheduled_tasks (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL,
    prompt           TEXT NOT NULL,
    project_id       TEXT REFERENCES projects(id) ON DELETE SET NULL,
    interval_minutes INTEGER NOT NULL,
    schedule_label   TEXT NOT NULL,
    enabled          INTEGER NOT NULL DEFAULT 1,
    last_run_at      TEXT,
    next_run_at      TEXT,
    last_thread_id   TEXT,
    created_at       TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ideas (
    id         TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    notes      TEXT NOT NULL DEFAULT '',
    tag        TEXT NOT NULL DEFAULT 'Feature',
    status     TEXT NOT NULL DEFAULT 'open',
    project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
    thread_id  TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS connectors (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    transport   TEXT NOT NULL DEFAULT 'stdio',
    command     TEXT,
    args        TEXT NOT NULL DEFAULT '[]',
    url         TEXT,
    description TEXT NOT NULL DEFAULT '',
    enabled     INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ssh_hosts (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL,
    host              TEXT NOT NULL,
    port              INTEGER NOT NULL DEFAULT 22,
    username          TEXT NOT NULL,
    auth_kind         TEXT NOT NULL DEFAULT 'key',
    private_key_path  TEXT,
    passphrase        TEXT,
    password          TEXT,
    default_path      TEXT,
    host_fingerprint  TEXT,
    notes             TEXT NOT NULL DEFAULT '',
    last_connected_at TEXT,
    last_os           TEXT,
    last_pkg_manager  TEXT,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS provider_accounts (
    id             TEXT PRIMARY KEY,
    provider_id    TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    method_id      TEXT NOT NULL,
    auth_kind      TEXT NOT NULL DEFAULT 'api-key',
    billing_source TEXT NOT NULL DEFAULT 'api-key',
    active         INTEGER NOT NULL DEFAULT 0,
    display_name   TEXT,
    email          TEXT,
    username       TEXT,
    avatar_url     TEXT,
    plan_label     TEXT,
    scopes         TEXT NOT NULL DEFAULT '[]',
    expires_at     TEXT,
    can_refresh    INTEGER NOT NULL DEFAULT 0,
    status         TEXT NOT NULL DEFAULT 'signed-in',
    status_detail  TEXT,
    quota_summary  TEXT,
    quota_reset_at TEXT,
    verified_at    TEXT,
    secret_ref     TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_provider_accounts_provider ON provider_accounts(provider_id);
"#;

const SCHEMA_VERSION: i64 = 4;
const SETTINGS_KEY: &str = "app_settings";
const OWNER_URL_KEY: &str = "owner_server_url";
const OWNER_SECRET_REF_KEY: &str = "owner_admin_key_ref";
const OWNER_VAULT_KEY: &str = "owner:admin_key";

/// Thread-safe SQLite-backed store for all Star Code state.
pub struct StarStore {
    conn: Mutex<Connection>,
    vault: SecretVault,
}

impl std::fmt::Debug for StarStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StarStore").field("vault", &self.vault).finish_non_exhaustive()
    }
}

impl StarStore {
    /// Open (or create) the database at `path`, creating parent directories as needed,
    /// running migrations and seeding default providers on first launch.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating data dir {}", parent.display()))?;
            }
        }
        let conn = Connection::open(path)
            .with_context(|| format!("opening sqlite db {}", path.display()))?;
        Self::init(conn, SecretVault::os())
    }

    /// Alias of [`StarStore::open`].
    pub fn new(path: impl AsRef<Path>) -> Result<Self> {
        Self::open(path)
    }

    /// Fresh in-memory database (for tests).
    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, SecretVault::in_memory())
    }

    pub fn vault_backend_name(&self) -> &'static str {
        self.vault.backend_name()
    }

    fn init(conn: Connection, vault: SecretVault) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL is not supported for in-memory DBs (returns "memory"); that's fine.
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;")?;
        conn.execute_batch(SCHEMA)?;
        ensure_project_columns(&conn)?;
        ensure_message_columns(&conn)?;
        ensure_checkpoint_columns(&conn)?;
        let prev_version: i64 = conn
            .query_row("SELECT value FROM schema_meta WHERE key = 'version'", [], |r| r.get::<_, String>(0))
            .optional()?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        conn.execute(
            "INSERT INTO schema_meta(key, value) VALUES('version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SCHEMA_VERSION.to_string()],
        )?;
        let store = Self { conn: Mutex::new(conn), vault };
        store.seed_default_providers()?;
        if prev_version > 0 && prev_version < 2 {
            store.migrate_v2_add_antigravity()?;
        }
        let _ = store.migrate_legacy_provider_keys_to_vault();
        Ok(store)
    }

    /// Transparently move any legacy plaintext `providers.api_key` values into the OS credential
    /// vault, replacing the SQLite column with a non-secret vault marker.
    fn migrate_legacy_provider_keys_to_vault(&self) -> Result<()> {
        let rows: Vec<(String, String)> = {
            let conn = self.conn();
            let mut stmt = conn.prepare(
                "SELECT id, api_key FROM providers WHERE api_key IS NOT NULL AND TRIM(api_key) != ''",
            )?;
            let mapped = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (id, raw) in rows {
            if is_protected_marker(&raw) {
                continue;
            }
            if let Ok(marker) = self.vault.store(&provider_vault_key(&id), &raw) {
                let _ = self.conn().execute(
                    "UPDATE providers SET api_key = ?2 WHERE id = ?1",
                    params![id, marker],
                );
            }
        }
        Ok(())
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A poisoned lock only means another thread panicked mid-call; SQLite itself is
        // still consistent (statements are atomic), so keep going.
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    // ------------------------------------------------------------------ seeding

    fn seed_default_providers(&self) -> Result<()> {
        let conn = self.conn();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM providers", [], |r| r.get(0))?;
        if count > 0 {
            return Ok(());
        }
        let tx = conn.unchecked_transaction()?;
        for (order, p) in default_providers().iter().enumerate() {
            insert_provider(&tx, p, order as i64)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// One-time migration for existing v1 databases: add the built-in Antigravity CLI provider
    /// near the top of the provider list if not already present.
    fn migrate_v2_add_antigravity(&self) -> Result<()> {
        let conn = self.conn();
        let exists: Option<i64> = conn
            .query_row("SELECT 1 FROM providers WHERE id = 'antigravity-cli'", [], |r| r.get(0))
            .optional()?;
        if exists.is_some() {
            return Ok(());
        }
        if let Some(agy) = default_providers().into_iter().find(|p| p.id == "antigravity-cli") {
            let tx = conn.unchecked_transaction()?;
            tx.execute("UPDATE providers SET sort_order = sort_order + 1 WHERE sort_order >= 3", [])?;
            insert_provider(&tx, &agy, 3)?;
            tx.commit()?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ projects

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, path, badge, icon, scripts, created_at FROM projects ORDER BY created_at, name",
        )?;
        let rows = stmt.query_map([], row_to_project)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_project(&self, id: &str) -> Result<Project> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, name, path, badge, icon, scripts, created_at FROM projects WHERE id = ?1",
            params![id],
            row_to_project,
        )
        .optional()?
        .ok_or_else(|| not_found("project", id))
    }

    pub fn create_project(&self, req: &CreateProjectRequest) -> Result<Project> {
        let name = req.name.trim();
        let path = req.path.trim();
        if path.is_empty() {
            return Err(anyhow!("project path must not be empty"));
        }
        let name = if name.is_empty() {
            Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string())
        } else {
            name.to_string()
        };
        let icon = req
            .icon
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let project = Project {
            id: new_id(),
            badge: project_badge(&name),
            name,
            path: path.to_string(),
            icon,
            scripts: Vec::new(),
            created_at: now_rfc3339(),
        };
        self.conn().execute(
            "INSERT INTO projects(id, name, path, badge, icon, scripts, created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                project.id,
                project.name,
                project.path,
                project.badge,
                project.icon,
                to_json(&project.scripts)?,
                project.created_at
            ],
        )?;
        Ok(project)
    }

    pub fn update_project(&self, id: &str, req: &UpdateProjectRequest) -> Result<Project> {
        let mut project = self.get_project(id)?;
        if let Some(name) = req.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            project.name = name.to_string();
            project.badge = project_badge(name);
        }
        if let Some(path) = req.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            project.path = path.to_string();
        }
        if let Some(icon) = req.icon.as_deref() {
            let trimmed = icon.trim();
            project.icon = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        self.conn().execute(
            "UPDATE projects SET name = ?2, path = ?3, badge = ?4, icon = ?5 WHERE id = ?1",
            params![project.id, project.name, project.path, project.badge, project.icon],
        )?;
        Ok(project)
    }

    /// Deletes the project and (via cascade) its threads, messages, approvals and checkpoints.
    pub fn delete_project(&self, id: &str) -> Result<()> {
        let n = self.conn().execute("DELETE FROM projects WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(not_found("project", id));
        }
        Ok(())
    }

    pub fn add_project_script(&self, project_id: &str, req: &AddProjectScriptRequest) -> Result<Project> {
        if req.command.trim().is_empty() {
            return Err(anyhow!("script command must not be empty"));
        }
        let mut project = self.get_project(project_id)?;
        project.scripts.push(ProjectScript {
            id: new_id(),
            name: if req.name.trim().is_empty() { req.command.trim().to_string() } else { req.name.trim().to_string() },
            command: req.command.trim().to_string(),
        });
        self.conn().execute(
            "UPDATE projects SET scripts = ?2 WHERE id = ?1",
            params![project_id, to_json(&project.scripts)?],
        )?;
        Ok(project)
    }

    // ------------------------------------------------------------------ threads

    pub fn list_threads(&self) -> Result<Vec<ThreadSummary>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("{THREAD_SELECT} ORDER BY t.updated_at DESC"))?;
        let rows = stmt.query_map([], row_to_thread)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn list_threads_for_project(&self, project_id: &str) -> Result<Vec<ThreadSummary>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("{THREAD_SELECT} WHERE t.project_id = ?1 ORDER BY t.updated_at DESC"))?;
        let rows = stmt.query_map(params![project_id], row_to_thread)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_thread(&self, id: &str) -> Result<ThreadSummary> {
        let conn = self.conn();
        conn.query_row(&format!("{THREAD_SELECT} WHERE t.id = ?1"), params![id], row_to_thread)
            .optional()?
            .ok_or_else(|| not_found("thread", id))
    }

    pub fn get_thread_detail(&self, id: &str) -> Result<ThreadDetail> {
        Ok(ThreadDetail {
            summary: self.get_thread(id)?,
            messages: self.list_messages(id)?,
            approvals: self.list_approvals(id)?,
            checkpoints: self.list_checkpoints(id)?,
            todos: Vec::new(),
            queued_messages: Vec::new(),
        })
    }

    /// Create a thread. Missing model selection / permission mode fall back to the saved
    /// `AppSettings` defaults. Worktree creation is the server's job; set `branch` /
    /// `worktree_path` afterwards via [`StarStore::update_thread`].
    pub fn create_thread(&self, req: &CreateThreadRequest) -> Result<ThreadSummary> {
        if let Some(pid) = &req.project_id {
            self.get_project(pid)?;
        }
        let settings = self.get_settings()?;
        let selection = req.model_selection.clone().unwrap_or_else(|| ModelSelection {
            provider_id: settings.default_provider_id.clone(),
            model_id: settings.default_model_id.clone(),
            effort: Some(settings.default_effort.clone()).filter(|e| !e.is_empty()),
        });
        let mode = req.permission_mode.clone().unwrap_or(settings.default_permission_mode.clone());
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or("New thread")
            .to_string();
        let id = new_id();
        let now = now_rfc3339();
        self.conn().execute(
            "INSERT INTO threads(id, project_id, title, branch, worktree_path, status, provider_id,
                                 model_id, effort, permission_mode, created_at, updated_at)
             VALUES(?1,?2,?3,NULL,NULL,?4,?5,?6,?7,?8,?9,?9)",
            params![
                id,
                req.project_id,
                title,
                enum_str(&ThreadStatus::Idle)?,
                selection.provider_id,
                selection.model_id,
                selection.effort,
                enum_str(&mode)?,
                now
            ],
        )?;
        self.get_thread(&id)
    }

    pub fn update_thread(&self, id: &str, update: &ThreadUpdate) -> Result<ThreadSummary> {
        {
            let conn = self.conn();
            let tx = conn.unchecked_transaction()?;
            let exists: Option<i64> =
                tx.query_row("SELECT 1 FROM threads WHERE id = ?1", params![id], |r| r.get(0)).optional()?;
            if exists.is_none() {
                return Err(not_found("thread", id));
            }
            if let Some(title) = &update.title {
                tx.execute("UPDATE threads SET title = ?2 WHERE id = ?1", params![id, title])?;
            }
            if let Some(status) = &update.status {
                tx.execute("UPDATE threads SET status = ?2 WHERE id = ?1", params![id, enum_str(status)?])?;
            }
            if let Some(sel) = &update.model_selection {
                tx.execute(
                    "UPDATE threads SET provider_id = ?2, model_id = ?3, effort = ?4 WHERE id = ?1",
                    params![id, sel.provider_id, sel.model_id, sel.effort],
                )?;
            }
            if let Some(mode) = &update.permission_mode {
                tx.execute(
                    "UPDATE threads SET permission_mode = ?2 WHERE id = ?1",
                    params![id, enum_str(mode)?],
                )?;
            }
            if let Some(branch) = &update.branch {
                tx.execute("UPDATE threads SET branch = ?2 WHERE id = ?1", params![id, branch])?;
            }
            if let Some(wt) = &update.worktree_path {
                tx.execute("UPDATE threads SET worktree_path = ?2 WHERE id = ?1", params![id, wt])?;
            }
            tx.execute("UPDATE threads SET updated_at = ?2 WHERE id = ?1", params![id, now_rfc3339()])?;
            tx.commit()?;
        }
        self.get_thread(id)
    }

    /// Convenience: set just the status.
    pub fn set_thread_status(&self, id: &str, status: ThreadStatus) -> Result<ThreadSummary> {
        self.update_thread(id, &ThreadUpdate { status: Some(status), ..Default::default() })
    }

    pub fn settle_thread(&self, id: &str) -> Result<ThreadSummary> {
        self.set_thread_status(id, ThreadStatus::Settled)
    }

    pub fn delete_thread(&self, id: &str) -> Result<()> {
        let n = self.conn().execute("DELETE FROM threads WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(not_found("thread", id));
        }
        Ok(())
    }

    fn touch_thread(conn: &Connection, thread_id: &str) -> Result<()> {
        conn.execute("UPDATE threads SET updated_at = ?2 WHERE id = ?1", params![thread_id, now_rfc3339()])?;
        Ok(())
    }

    /// Atomically update a thread and insert both the user message and assistant placeholder
    /// in a single SQLite transaction so an intermediate failure never leaves a half-started turn.
    pub fn begin_turn(
        &self,
        thread_id: &str,
        update: &ThreadUpdate,
        user_msg: &ChatMessage,
        assistant_msg: &ChatMessage,
    ) -> Result<(ThreadSummary, ChatMessage, ChatMessage)> {
        let mut u = user_msg.clone();
        if u.id.is_empty() {
            u.id = new_id();
        }
        if u.created_at.is_empty() {
            u.created_at = now_rfc3339();
        }
        let mut a = assistant_msg.clone();
        if a.id.is_empty() {
            a.id = new_id();
        }
        if a.created_at.is_empty() {
            a.created_at = now_rfc3339();
        }

        {
            let conn = self.conn();
            let tx = conn.unchecked_transaction()?;
            let exists: Option<i64> = tx
                .query_row("SELECT 1 FROM threads WHERE id = ?1", params![thread_id], |r| r.get(0))
                .optional()?;
            if exists.is_none() {
                return Err(not_found("thread", thread_id));
            }
            if let Some(title) = &update.title {
                tx.execute("UPDATE threads SET title = ?2 WHERE id = ?1", params![thread_id, title])?;
            }
            if let Some(status) = &update.status {
                tx.execute(
                    "UPDATE threads SET status = ?2 WHERE id = ?1",
                    params![thread_id, enum_str(status)?],
                )?;
            }
            if let Some(sel) = &update.model_selection {
                tx.execute(
                    "UPDATE threads SET provider_id = ?2, model_id = ?3, effort = ?4 WHERE id = ?1",
                    params![thread_id, sel.provider_id, sel.model_id, sel.effort],
                )?;
            }
            if let Some(mode) = &update.permission_mode {
                tx.execute(
                    "UPDATE threads SET permission_mode = ?2 WHERE id = ?1",
                    params![thread_id, enum_str(mode)?],
                )?;
            }
            if let Some(branch) = &update.branch {
                tx.execute("UPDATE threads SET branch = ?2 WHERE id = ?1", params![thread_id, branch])?;
            }
            if let Some(wt) = &update.worktree_path {
                tx.execute("UPDATE threads SET worktree_path = ?2 WHERE id = ?1", params![thread_id, wt])?;
            }

            let base_seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE thread_id = ?1",
                params![thread_id],
                |r| r.get(0),
            )?;
            for (offset, m) in [(0i64, &u), (1i64, &a)] {
                let attachments_json = if m.attachments.is_empty() {
                    None
                } else {
                    Some(to_json(&m.attachments)?)
                };
                tx.execute(
                    "INSERT INTO messages(id, thread_id, run_id, role, text, reasoning, reasoning_ms, tool_steps,
                                          model_label, input_tokens, output_tokens, cost_usd, duration_ms,
                                          tokens_per_sec, attachments_json, parent_id, turn_mode, is_compaction,
                                          created_at, seq)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
                    params![
                        m.id,
                        m.thread_id,
                        m.run_id,
                        enum_str(&m.role)?,
                        m.text,
                        m.reasoning,
                        m.reasoning_ms.map(|v| v as i64),
                        to_json(&m.tool_steps)?,
                        m.model_label,
                        m.input_tokens.map(|v| v as i64),
                        m.output_tokens.map(|v| v as i64),
                        m.cost_usd,
                        m.duration_ms.map(|v| v as i64),
                        m.tokens_per_sec,
                        attachments_json,
                        m.parent_id,
                        enum_str(&m.turn_mode)?,
                        if m.is_compaction { 1i64 } else { 0i64 },
                        m.created_at,
                        base_seq + offset
                    ],
                )?;
            }
            Self::touch_thread(&tx, thread_id)?;
            tx.commit()?;
        }

        let summary = self.get_thread(thread_id)?;
        Ok((summary, u, a))
    }

    // ------------------------------------------------------------------ messages

    /// Insert a message (its `id` / `created_at` are used as given; empty values are filled in).
    pub fn add_message(&self, message: &ChatMessage) -> Result<ChatMessage> {
        let mut m = message.clone();
        if m.id.is_empty() {
            m.id = new_id();
        }
        if m.created_at.is_empty() {
            m.created_at = now_rfc3339();
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let exists: Option<i64> = tx
            .query_row("SELECT 1 FROM threads WHERE id = ?1", params![m.thread_id], |r| r.get(0))
            .optional()?;
        if exists.is_none() {
            return Err(not_found("thread", &m.thread_id));
        }
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE thread_id = ?1",
            params![m.thread_id],
            |r| r.get(0),
        )?;
        let attachments_json = if m.attachments.is_empty() {
            None
        } else {
            Some(to_json(&m.attachments)?)
        };
        tx.execute(
            "INSERT INTO messages(id, thread_id, run_id, role, text, reasoning, reasoning_ms, tool_steps,
                                  model_label, input_tokens, output_tokens, cost_usd, duration_ms,
                                  tokens_per_sec, attachments_json, parent_id, turn_mode, is_compaction,
                                  created_at, seq)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params![
                m.id,
                m.thread_id,
                m.run_id,
                enum_str(&m.role)?,
                m.text,
                m.reasoning,
                m.reasoning_ms.map(|v| v as i64),
                to_json(&m.tool_steps)?,
                m.model_label,
                m.input_tokens.map(|v| v as i64),
                m.output_tokens.map(|v| v as i64),
                m.cost_usd,
                m.duration_ms.map(|v| v as i64),
                m.tokens_per_sec,
                attachments_json,
                m.parent_id,
                enum_str(&m.turn_mode)?,
                if m.is_compaction { 1i64 } else { 0i64 },
                m.created_at,
                seq
            ],
        )?;
        Self::touch_thread(&tx, &m.thread_id)?;
        tx.commit()?;
        Ok(m)
    }

    /// Replace the mutable fields of an existing message (text, reasoning, tool steps, usage...).
    pub fn update_message(&self, message: &ChatMessage) -> Result<ChatMessage> {
        let conn = self.conn();
        let attachments_json = if message.attachments.is_empty() {
            None
        } else {
            Some(to_json(&message.attachments)?)
        };
        let n = conn.execute(
            "UPDATE messages SET run_id = ?2, role = ?3, text = ?4, reasoning = ?5, reasoning_ms = ?6,
                    tool_steps = ?7, model_label = ?8, input_tokens = ?9, output_tokens = ?10, cost_usd = ?11,
                    duration_ms = ?12, tokens_per_sec = ?13, attachments_json = ?14, parent_id = ?15,
                    turn_mode = ?16, is_compaction = ?17, created_at = ?18
             WHERE id = ?1",
            params![
                message.id,
                message.run_id,
                enum_str(&message.role)?,
                message.text,
                message.reasoning,
                message.reasoning_ms.map(|v| v as i64),
                to_json(&message.tool_steps)?,
                message.model_label,
                message.input_tokens.map(|v| v as i64),
                message.output_tokens.map(|v| v as i64),
                message.cost_usd,
                message.duration_ms.map(|v| v as i64),
                message.tokens_per_sec,
                attachments_json,
                message.parent_id,
                enum_str(&message.turn_mode)?,
                if message.is_compaction { 1i64 } else { 0i64 },
                message.created_at
            ],
        )?;
        if n == 0 {
            return Err(not_found("message", &message.id));
        }
        Self::touch_thread(&conn, &message.thread_id)?;
        drop(conn);
        self.get_message(&message.id)
    }

    pub fn get_message(&self, id: &str) -> Result<ChatMessage> {
        let conn = self.conn();
        conn.query_row(&format!("{MESSAGE_SELECT} WHERE id = ?1"), params![id], row_to_message)
            .optional()?
            .ok_or_else(|| not_found("message", id))
    }

    /// Messages of a thread in insertion order.
    pub fn list_messages(&self, thread_id: &str) -> Result<Vec<ChatMessage>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("{MESSAGE_SELECT} WHERE thread_id = ?1 ORDER BY seq"))?;
        let rows = stmt.query_map(params![thread_id], row_to_message)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Delete all messages strictly after `message_id` in `thread_id` (used for conversation rewind).
    /// Returns the number of removed messages.
    pub fn truncate_messages_after(&self, thread_id: &str, message_id: &str) -> Result<usize> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let target_seq: Option<i64> = tx
            .query_row(
                "SELECT seq FROM messages WHERE id = ?1 AND thread_id = ?2",
                params![message_id, thread_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(seq) = target_seq else {
            return Err(not_found("message", message_id));
        };
        let removed = tx.execute(
            "DELETE FROM messages WHERE thread_id = ?1 AND seq > ?2",
            params![thread_id, seq],
        )?;
        Self::touch_thread(&tx, thread_id)?;
        tx.commit()?;
        Ok(removed)
    }

    /// Fork `thread_id` at `message_id`: creates a new sibling thread with the same project,
    /// model selection, and permission mode, copying messages up to and including `message_id`.
    pub fn fork_thread_at_message(&self, thread_id: &str, message_id: &str) -> Result<ThreadDetail> {
        let src_thread = self.get_thread(thread_id)?;
        let src_messages = self.list_messages(thread_id)?;
        let Some(cut_idx) = src_messages.iter().position(|m| m.id == message_id) else {
            return Err(not_found("message", message_id));
        };
        let prefix = &src_messages[..=cut_idx];
        let fork_title = if src_thread.title.ends_with("(fork)") {
            src_thread.title.clone()
        } else {
            format!("{} (fork)", src_thread.title)
        };
        let new_thread_id = new_id();
        let now = now_rfc3339();
        {
            let conn = self.conn();
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO threads(id, project_id, title, branch, worktree_path, status, provider_id,
                                     model_id, effort, permission_mode, created_at, updated_at)
                 VALUES(?1,?2,?3,NULL,NULL,?4,?5,?6,?7,?8,?9,?9)",
                params![
                    new_thread_id,
                    src_thread.project_id,
                    fork_title,
                    enum_str(&ThreadStatus::Idle)?,
                    src_thread.model_selection.provider_id,
                    src_thread.model_selection.model_id,
                    src_thread.model_selection.effort,
                    enum_str(&src_thread.permission_mode)?,
                    now,
                ],
            )?;
            let mut prev_new_id: Option<String> = None;
            for (idx, m) in prefix.iter().enumerate() {
                let copied_id = new_id();
                let parent_ref = prev_new_id.clone().or_else(|| m.parent_id.clone());
                let attachments_json = if m.attachments.is_empty() {
                    None
                } else {
                    Some(to_json(&m.attachments)?)
                };
                tx.execute(
                    "INSERT INTO messages(id, thread_id, run_id, role, text, reasoning, reasoning_ms, tool_steps,
                                          model_label, input_tokens, output_tokens, cost_usd, duration_ms,
                                          tokens_per_sec, attachments_json, parent_id, turn_mode, is_compaction,
                                          created_at, seq)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
                    params![
                        copied_id,
                        new_thread_id,
                        m.run_id,
                        enum_str(&m.role)?,
                        m.text,
                        m.reasoning,
                        m.reasoning_ms.map(|v| v as i64),
                        to_json(&m.tool_steps)?,
                        m.model_label,
                        m.input_tokens.map(|v| v as i64),
                        m.output_tokens.map(|v| v as i64),
                        m.cost_usd,
                        m.duration_ms.map(|v| v as i64),
                        m.tokens_per_sec,
                        attachments_json,
                        parent_ref,
                        enum_str(&m.turn_mode)?,
                        if m.is_compaction { 1i64 } else { 0i64 },
                        m.created_at,
                        (idx + 1) as i64
                    ],
                )?;
                prev_new_id = Some(copied_id);
            }
            tx.commit()?;
        }
        self.get_thread_detail(&new_thread_id)
    }

    // ------------------------------------------------------------------ trusted workspaces

    pub fn is_workspace_trusted(&self, path: &str) -> Result<bool> {
        let key = normalize_workspace_key(Path::new(path));
        if key.is_empty() {
            return Ok(false);
        }
        let conn = self.conn();
        let found: Option<i64> = conn
            .query_row("SELECT 1 FROM trusted_workspaces WHERE path = ?1", params![key], |r| r.get(0))
            .optional()?;
        Ok(found.is_some())
    }

    pub fn set_workspace_trusted(&self, path: &str, trusted: bool) -> Result<Vec<String>> {
        let key = normalize_workspace_key(Path::new(path));
        if key.is_empty() {
            return Err(anyhow!("workspace path must not be empty"));
        }
        {
            let conn = self.conn();
            if trusted {
                conn.execute(
                    "INSERT INTO trusted_workspaces(path, trusted_at) VALUES(?1, ?2)
                     ON CONFLICT(path) DO UPDATE SET trusted_at = excluded.trusted_at",
                    params![key, now_rfc3339()],
                )?;
            } else {
                conn.execute("DELETE FROM trusted_workspaces WHERE path = ?1", params![key])?;
            }
        }
        self.list_trusted_workspaces()
    }

    pub fn list_trusted_workspaces(&self) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT path FROM trusted_workspaces ORDER BY path")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ------------------------------------------------------------------ approvals

    pub fn create_approval(&self, approval: &ApprovalRequest) -> Result<ApprovalRequest> {
        let mut a = approval.clone();
        if a.id.is_empty() {
            a.id = new_id();
        }
        if a.created_at.is_empty() {
            a.created_at = now_rfc3339();
        }
        let conn = self.conn();
        conn.execute(
            "INSERT INTO approvals(id, thread_id, run_id, title, command, detail, state, created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![a.id, a.thread_id, a.run_id, a.title, a.command, a.detail, enum_str(&a.state)?, a.created_at],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
                anyhow!("cannot create approval for thread {}: constraint violation", a.thread_id)
            }
            other => other.into(),
        })?;
        Self::touch_thread(&conn, &a.thread_id)?;
        Ok(a)
    }

    pub fn update_approval_state(&self, id: &str, state: ApprovalState) -> Result<ApprovalRequest> {
        let n = self
            .conn()
            .execute("UPDATE approvals SET state = ?2 WHERE id = ?1", params![id, enum_str(&state)?])?;
        if n == 0 {
            return Err(not_found("approval", id));
        }
        self.get_approval(id)
    }

    pub fn get_approval(&self, id: &str) -> Result<ApprovalRequest> {
        let conn = self.conn();
        conn.query_row(&format!("{APPROVAL_SELECT} WHERE id = ?1"), params![id], row_to_approval)
            .optional()?
            .ok_or_else(|| not_found("approval", id))
    }

    pub fn list_approvals(&self, thread_id: &str) -> Result<Vec<ApprovalRequest>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("{APPROVAL_SELECT} WHERE thread_id = ?1 ORDER BY created_at, rowid"))?;
        let rows = stmt.query_map(params![thread_id], row_to_approval)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Mark every still-pending approval of a thread as declined (e.g. when a run is stopped).
    pub fn decline_pending_approvals(&self, thread_id: &str) -> Result<Vec<ApprovalRequest>> {
        let pending: Vec<_> = self
            .list_approvals(thread_id)?
            .into_iter()
            .filter(|a| a.state == ApprovalState::Pending)
            .collect();
        let mut out = Vec::with_capacity(pending.len());
        for a in pending {
            out.push(self.update_approval_state(&a.id, ApprovalState::Declined)?);
        }
        Ok(out)
    }

    // ------------------------------------------------------------------ checkpoints

    pub fn add_checkpoint(&self, checkpoint: &Checkpoint) -> Result<Checkpoint> {
        let mut c = checkpoint.clone();
        if c.id.is_empty() {
            c.id = new_id();
        }
        if c.created_at.is_empty() {
            c.created_at = now_rfc3339();
        }
        self.conn().execute(
            "INSERT INTO checkpoints(id, thread_id, run_id, label, git_ref, message_id, created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![c.id, c.thread_id, c.run_id, c.label, c.git_ref, c.message_id, c.created_at],
        )?;
        Ok(c)
    }

    pub fn list_checkpoints(&self, thread_id: &str) -> Result<Vec<Checkpoint>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, thread_id, run_id, label, git_ref, message_id, created_at FROM checkpoints
             WHERE thread_id = ?1 ORDER BY created_at, rowid",
        )?;
        let rows = stmt.query_map(params![thread_id], row_to_checkpoint)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_checkpoint(&self, id: &str) -> Result<Checkpoint> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, thread_id, run_id, label, git_ref, message_id, created_at FROM checkpoints WHERE id = ?1",
            params![id],
            row_to_checkpoint,
        )
        .optional()?
        .ok_or_else(|| not_found("checkpoint", id))
    }

    // ------------------------------------------------------------------ providers

    fn hydrate_provider_secret(&self, mut cfg: ProviderConfig) -> ProviderConfig {
        let resolved = self
            .vault
            .load(&provider_vault_key(&cfg.id), cfg.api_key.as_deref())
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty());
        cfg.api_key = resolved;
        cfg
    }

    /// Full provider configs, INCLUDING resolved API keys from the OS credential vault.
    /// Never send these to clients directly; convert with `ProviderRunner::build_provider_views`.
    pub fn list_providers(&self) -> Result<Vec<ProviderConfig>> {
        let rows: Vec<ProviderConfig> = {
            let conn = self.conn();
            let mut stmt = conn.prepare(&format!("{PROVIDER_SELECT} ORDER BY sort_order, created_at, name"))?;
            let mapped = stmt.query_map([], row_to_provider)?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(rows.into_iter().map(|p| self.hydrate_provider_secret(p)).collect())
    }

    pub fn get_provider(&self, id: &str) -> Result<ProviderConfig> {
        let raw = {
            let conn = self.conn();
            conn.query_row(&format!("{PROVIDER_SELECT} WHERE id = ?1"), params![id], row_to_provider)
                .optional()?
                .ok_or_else(|| not_found("provider", id))?
        };
        Ok(self.hydrate_provider_secret(raw))
    }

    /// Create or update a provider.
    ///
    /// * `req.id == None` (or an unknown id) creates a provider; with no id one is derived
    ///   from the name (slug, de-duplicated).
    /// * On update, an `api_key` of `None` or `""` (after trimming) KEEPS the stored key.
    ///   Capabilities are preserved on update and defaulted from the kind on create.
    pub fn upsert_provider(&self, req: &UpsertProviderRequest) -> Result<ProviderConfig> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(anyhow!("provider name must not be empty"));
        }
        let requested_id = req.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let existing = match requested_id {
            Some(id) => match self.get_provider(id) {
                Ok(p) => Some(p),
                Err(e) if is_not_found(&e) => None,
                Err(e) => return Err(e),
            },
            None => None,
        };
        let new_key = req.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()).map(str::to_string);
        let clean_opt = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);

        match existing {
            Some(old) => {
                let effective_key = new_key.or(old.api_key.clone());
                let db_key_marker = match effective_key.as_deref() {
                    Some(secret) => Some(self.vault.store(&provider_vault_key(&old.id), secret)?),
                    None => None,
                };
                let updated = ProviderConfig {
                    id: old.id.clone(),
                    name: name.to_string(),
                    kind: req.kind.clone(),
                    enabled: req.enabled,
                    base_url: clean_opt(&req.base_url),
                    api_key: db_key_marker,
                    command: clean_opt(&req.command),
                    args: req.args.clone(),
                    headers: req.headers.clone().unwrap_or_else(|| old.headers.clone()),
                    models: req.models.clone(),
                    capabilities: if old.kind == req.kind {
                        old.capabilities.clone()
                    } else {
                        default_capabilities(&req.kind)
                    },
                };
                self.conn().execute(
                    "UPDATE providers SET name=?2, kind=?3, enabled=?4, base_url=?5, api_key=?6, command=?7,
                            args=?8, headers=?9, models=?10, capabilities=?11, updated_at=?12
                     WHERE id = ?1",
                    params![
                        updated.id,
                        updated.name,
                        enum_str(&updated.kind)?,
                        updated.enabled,
                        updated.base_url,
                        updated.api_key,
                        updated.command,
                        to_json(&updated.args)?,
                        to_json(&updated.headers)?,
                        to_json(&updated.models)?,
                        to_json(&updated.capabilities)?,
                        now_rfc3339()
                    ],
                )?;
                self.get_provider(&updated.id)
            }
            None => {
                let id = match requested_id {
                    Some(id) => id.to_string(),
                    None => self.unique_provider_id(&slugify(name))?,
                };
                let db_key_marker = match new_key.as_deref() {
                    Some(secret) => Some(self.vault.store(&provider_vault_key(&id), secret)?),
                    None => None,
                };
                let cfg = ProviderConfig {
                    id,
                    name: name.to_string(),
                    kind: req.kind.clone(),
                    enabled: req.enabled,
                    base_url: clean_opt(&req.base_url),
                    api_key: db_key_marker,
                    command: clean_opt(&req.command),
                    args: req.args.clone(),
                    headers: req.headers.clone().unwrap_or_default(),
                    models: req.models.clone(),
                    capabilities: default_capabilities(&req.kind),
                };
                let conn = self.conn();
                let order: i64 =
                    conn.query_row("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM providers", [], |r| r.get(0))?;
                insert_provider(&conn, &cfg, order)?;
                drop(conn);
                self.get_provider(&cfg.id)
            }
        }
    }

    /// Update only the discovered/available model list for a provider without touching secrets.
    pub fn update_provider_models(&self, id: &str, models: &[ModelDescriptor]) -> Result<ProviderConfig> {
        let n = self.conn().execute(
            "UPDATE providers SET models = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, to_json(models)?, now_rfc3339()],
        )?;
        if n == 0 {
            return Err(not_found("provider", id));
        }
        self.get_provider(id)
    }

    /// Remove a stored legacy provider-level API key from SQLite and OS Credential Manager.
    pub fn clear_provider_api_key(&self, id: &str) -> Result<()> {
        let _ = self.vault.delete(&provider_vault_key(id));
        self.conn().execute(
            "UPDATE providers SET api_key = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn delete_provider(&self, id: &str) -> Result<()> {
        let acct_ids: Vec<String> = self
            .list_provider_accounts(id)
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.id)
            .collect();
        let n = self.conn().execute("DELETE FROM providers WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(not_found("provider", id));
        }
        let _ = self.vault.delete(&provider_vault_key(id));
        for aid in acct_ids {
            let _ = self.vault.delete(&account_vault_key(&aid));
        }
        Ok(())
    }

    // ------------------------------------------------------------------ provider accounts

    pub fn list_provider_accounts(&self, provider_id: &str) -> Result<Vec<ProviderAccountView>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "{PROVIDER_ACCOUNT_SELECT} WHERE provider_id = ?1 ORDER BY active DESC, updated_at DESC"
        ))?;
        let rows = stmt.query_map(params![provider_id], row_to_provider_account)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn list_all_provider_accounts(&self) -> Result<Vec<ProviderAccountView>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "{PROVIDER_ACCOUNT_SELECT} ORDER BY active DESC, updated_at DESC"
        ))?;
        let rows = stmt.query_map([], row_to_provider_account)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_provider_account(&self, account_id: &str) -> Result<ProviderAccountView> {
        let conn = self.conn();
        conn.query_row(
            &format!("{PROVIDER_ACCOUNT_SELECT} WHERE id = ?1"),
            params![account_id],
            row_to_provider_account,
        )
        .optional()?
        .ok_or_else(|| not_found("provider_account", account_id))
    }

    pub fn get_active_provider_account(&self, provider_id: &str) -> Result<Option<ProviderAccountView>> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                &format!(
                    "{PROVIDER_ACCOUNT_SELECT} WHERE provider_id = ?1 AND active = 1 ORDER BY updated_at DESC LIMIT 1"
                ),
                params![provider_id],
                row_to_provider_account,
            )
            .optional()?)
    }

    pub fn get_provider_account_secret(&self, account_id: &str) -> Result<Option<ProviderAccountSecret>> {
        let secret_ref: Option<String> = {
            let conn = self.conn();
            conn.query_row(
                "SELECT secret_ref FROM provider_accounts WHERE id = ?1",
                params![account_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten()
        };
        let Some(raw) = self.vault.load(&account_vault_key(account_id), secret_ref.as_deref())? else {
            return Ok(None);
        };
        let parsed: ProviderAccountSecret = serde_json::from_str(&raw)
            .context("parse stored provider account secret")?;
        Ok(Some(parsed))
    }

    /// Insert or update a connected provider account and optionally store/update its secret in
    /// the OS credential vault. When `view.active` is `true`, sibling accounts for the same
    /// provider are deactivated atomically.
    pub fn upsert_provider_account(
        &self,
        view: &ProviderAccountView,
        secret: Option<&ProviderAccountSecret>,
    ) -> Result<ProviderAccountView> {
        let secret_marker = match secret {
            Some(sec) => {
                let json = serde_json::to_string(sec)?;
                Some(self.vault.store(&account_vault_key(&view.id), &json)?)
            }
            None => None,
        };
        let now = now_rfc3339();
        let created_at = if view.created_at.trim().is_empty() {
            now.clone()
        } else {
            view.created_at.clone()
        };
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        if view.active {
            tx.execute(
                "UPDATE provider_accounts SET active = 0 WHERE provider_id = ?1 AND id != ?2",
                params![view.provider_id, view.id],
            )?;
        }
        let existing_ref: Option<String> = tx
            .query_row(
                "SELECT secret_ref FROM provider_accounts WHERE id = ?1",
                params![view.id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let final_ref = secret_marker.or(existing_ref);
        tx.execute(
            "INSERT INTO provider_accounts(
                id, provider_id, method_id, auth_kind, billing_source, active,
                display_name, email, username, avatar_url, plan_label, scopes,
                expires_at, can_refresh, status, status_detail, quota_summary,
                quota_reset_at, verified_at, secret_ref, created_at, updated_at
             ) VALUES(
                ?1, ?2, ?3, ?4, ?5, ?6,
                ?7, ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20, ?21, ?22
             )
             ON CONFLICT(id) DO UPDATE SET
                method_id = excluded.method_id,
                auth_kind = excluded.auth_kind,
                billing_source = excluded.billing_source,
                active = excluded.active,
                display_name = excluded.display_name,
                email = excluded.email,
                username = excluded.username,
                avatar_url = excluded.avatar_url,
                plan_label = excluded.plan_label,
                scopes = excluded.scopes,
                expires_at = excluded.expires_at,
                can_refresh = excluded.can_refresh,
                status = excluded.status,
                status_detail = excluded.status_detail,
                quota_summary = excluded.quota_summary,
                quota_reset_at = excluded.quota_reset_at,
                verified_at = excluded.verified_at,
                secret_ref = COALESCE(excluded.secret_ref, provider_accounts.secret_ref),
                updated_at = excluded.updated_at",
            params![
                view.id,
                view.provider_id,
                view.method_id,
                enum_str(&view.auth_kind)?,
                enum_str(&view.billing_source)?,
                view.active,
                view.display_name,
                view.email,
                view.username,
                view.avatar_url,
                view.plan_label,
                to_json(&view.scopes)?,
                view.expires_at,
                view.can_refresh,
                enum_str(&view.status)?,
                view.status_detail,
                view.quota_summary,
                view.quota_reset_at,
                view.verified_at,
                final_ref,
                created_at,
                now,
            ],
        )?;
        tx.commit()?;
        drop(conn);
        self.get_provider_account(&view.id)
    }

    pub fn set_active_provider_account(
        &self,
        provider_id: &str,
        account_id: &str,
    ) -> Result<ProviderAccountView> {
        let acct = self.get_provider_account(account_id)?;
        if acct.provider_id != provider_id {
            return Err(not_found("provider_account", account_id));
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE provider_accounts SET active = 0 WHERE provider_id = ?1",
            params![provider_id],
        )?;
        tx.execute(
            "UPDATE provider_accounts SET active = 1, updated_at = ?2 WHERE id = ?1",
            params![account_id, now_rfc3339()],
        )?;
        tx.commit()?;
        drop(conn);
        self.get_provider_account(account_id)
    }

    pub fn update_provider_account_tokens(
        &self,
        account_id: &str,
        secret: &ProviderAccountSecret,
        expires_at: Option<String>,
        status: ProviderAuthState,
        detail: Option<String>,
    ) -> Result<ProviderAccountView> {
        let mut acct = self.get_provider_account(account_id)?;
        acct.expires_at = expires_at;
        acct.can_refresh = secret
            .refresh_token
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        acct.status = status;
        acct.status_detail = detail;
        acct.verified_at = Some(now_rfc3339());
        self.upsert_provider_account(&acct, Some(secret))
    }

    /// Delete a connected account and wipe its stored secret from the OS credential vault.
    pub fn delete_provider_account(&self, provider_id: &str, account_id: &str) -> Result<()> {
        let was_active = self
            .get_provider_account(account_id)
            .map(|a| a.provider_id == provider_id && a.active)
            .unwrap_or(false);
        let n = self.conn().execute(
            "DELETE FROM provider_accounts WHERE id = ?1 AND provider_id = ?2",
            params![account_id, provider_id],
        )?;
        if n == 0 {
            return Err(not_found("provider_account", account_id));
        }
        let _ = self.vault.delete(&account_vault_key(account_id));
        if was_active {
            // Promote the most recently updated remaining account if any exist.
            let next_id: Option<String> = self
                .conn()
                .query_row(
                    "SELECT id FROM provider_accounts WHERE provider_id = ?1 ORDER BY updated_at DESC LIMIT 1",
                    params![provider_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(nid) = next_id {
                let _ = self.set_active_provider_account(provider_id, &nid);
            }
        }
        Ok(())
    }

    fn unique_provider_id(&self, base: &str) -> Result<String> {
        let base = if base.is_empty() { "provider".to_string() } else { base.to_string() };
        let conn = self.conn();
        let mut candidate = base.clone();
        let mut n = 2;
        loop {
            let taken: Option<i64> = conn
                .query_row("SELECT 1 FROM providers WHERE id = ?1", params![candidate], |r| r.get(0))
                .optional()?;
            if taken.is_none() {
                return Ok(candidate);
            }
            candidate = format!("{base}-{n}");
            n += 1;
        }
    }

    // ------------------------------------------------------------------ settings

    /// Saved settings, or `AppSettings::default()` if none were saved yet.
    pub fn get_settings(&self) -> Result<AppSettings> {
        let conn = self.conn();
        let raw: Option<String> = conn
            .query_row("SELECT value FROM settings WHERE key = ?1", params![SETTINGS_KEY], |r| r.get(0))
            .optional()?;
        Ok(match raw {
            Some(json) => serde_json::from_str(&json).unwrap_or_default(),
            None => AppSettings::default(),
        })
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings> {
        self.conn().execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTINGS_KEY, to_json(settings)?],
        )?;
        self.get_settings()
    }

    // ------------------------------------------------------------------ owner portal config (vault-backed)

    pub fn get_owner_credentials(&self) -> Result<(Option<String>, Option<String>)> {
        let (url, marker) = {
            let conn = self.conn();
            let url: Option<String> = conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![OWNER_URL_KEY], |r| r.get(0))
                .optional()?
                .filter(|s: &String| !s.trim().is_empty());
            let marker: Option<String> = conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![OWNER_SECRET_REF_KEY], |r| r.get(0))
                .optional()?
                .filter(|s: &String| !s.trim().is_empty());
            (url, marker)
        };
        let key = match marker.as_deref() {
            Some(m) => self.vault.load(OWNER_VAULT_KEY, Some(m)).ok().flatten().filter(|s| !s.trim().is_empty()),
            None => None,
        };
        Ok((url, key))
    }

    pub fn get_owner_config_view(&self, repo: &str) -> Result<OwnerConfigView> {
        let (url, key) = self.get_owner_credentials()?;
        let has_key = key.is_some();
        Ok(OwnerConfigView {
            unlocked: has_key || url.is_some(),
            server_url: url,
            has_admin_key: has_key,
            repo: repo.to_string(),
        })
    }

    pub fn save_owner_config(
        &self,
        server_url: &str,
        admin_key: Option<&str>,
        repo: &str,
    ) -> Result<OwnerConfigView> {
        let clean_url = server_url.trim().trim_end_matches('/').to_string();
        let conn = self.conn();
        if clean_url.is_empty() {
            conn.execute("DELETE FROM settings WHERE key = ?1", params![OWNER_URL_KEY])?;
        } else {
            conn.execute(
                "INSERT INTO settings(key, value) VALUES(?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![OWNER_URL_KEY, clean_url],
            )?;
        }
        if let Some(raw_key) = admin_key.map(str::trim).filter(|s| !s.is_empty()) {
            let marker = self.vault.store(OWNER_VAULT_KEY, raw_key)?;
            conn.execute(
                "INSERT INTO settings(key, value) VALUES(?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![OWNER_SECRET_REF_KEY, marker],
            )?;
        }
        drop(conn);
        self.get_owner_config_view(repo)
    }

    pub fn clear_owner_config(&self) -> Result<()> {
        let _ = self.vault.delete(OWNER_VAULT_KEY);
        let conn = self.conn();
        conn.execute(
            "DELETE FROM settings WHERE key IN (?1, ?2)",
            params![OWNER_URL_KEY, OWNER_SECRET_REF_KEY],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------------ usage analytics

    /// Aggregate assistant response tokens, cost, speed, and turn counts per model.
    pub fn usage_by_model(&self, since_rfc3339: Option<&str>) -> Result<Vec<ModelUsageStat>> {
        let conn = self.conn();
        let sql = if since_rfc3339.is_some() {
            "SELECT
                COALESCE(NULLIF(TRIM(model_label), ''), 'Unknown model') AS model_name,
                COUNT(*) AS turns,
                COALESCE(SUM(input_tokens), 0) AS in_toks,
                COALESCE(SUM(output_tokens), 0) AS out_toks,
                COALESCE(SUM(cost_usd), 0.0) AS cost,
                AVG(CASE WHEN tokens_per_sec IS NOT NULL AND tokens_per_sec > 0 THEN tokens_per_sec END) AS avg_tps,
                COALESCE(SUM(duration_ms), 0) AS total_ms,
                MAX(created_at) AS last_used
             FROM messages
             WHERE role = 'assistant' AND created_at >= ?1
             GROUP BY model_name
             ORDER BY (in_toks + out_toks) DESC, turns DESC"
        } else {
            "SELECT
                COALESCE(NULLIF(TRIM(model_label), ''), 'Unknown model') AS model_name,
                COUNT(*) AS turns,
                COALESCE(SUM(input_tokens), 0) AS in_toks,
                COALESCE(SUM(output_tokens), 0) AS out_toks,
                COALESCE(SUM(cost_usd), 0.0) AS cost,
                AVG(CASE WHEN tokens_per_sec IS NOT NULL AND tokens_per_sec > 0 THEN tokens_per_sec END) AS avg_tps,
                COALESCE(SUM(duration_ms), 0) AS total_ms,
                MAX(created_at) AS last_used
             FROM messages
             WHERE role = 'assistant'
             GROUP BY model_name
             ORDER BY (in_toks + out_toks) DESC, turns DESC"
        };

        let map_row = |row: &Row<'_>| -> rusqlite::Result<ModelUsageStat> {
            Ok(ModelUsageStat {
                model_label: row.get(0)?,
                turns: row.get::<_, i64>(1)?.max(0) as u64,
                input_tokens: row.get::<_, i64>(2)?.max(0) as u64,
                output_tokens: row.get::<_, i64>(3)?.max(0) as u64,
                cost_usd: row.get::<_, f64>(4)?.max(0.0),
                avg_tokens_per_sec: row.get(5)?,
                total_duration_ms: row.get::<_, i64>(6)?.max(0) as u64,
                last_used_at: row.get(7)?,
            })
        };

        let mut stmt = conn.prepare(sql)?;
        let rows = if let Some(since) = since_rfc3339 {
            stmt.query_map(params![since], map_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            stmt.query_map([], map_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(rows)
    }

    // ------------------------------------------------------------------ scheduled tasks

    pub fn list_scheduled_tasks(&self) -> Result<Vec<ScheduledTask>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, prompt, project_id, interval_minutes, schedule_label, enabled,
                    last_run_at, next_run_at, last_thread_id, created_at
             FROM scheduled_tasks ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ScheduledTask {
                id: r.get(0)?,
                name: r.get(1)?,
                prompt: r.get(2)?,
                project_id: r.get(3)?,
                interval_minutes: r.get::<_, i64>(4)?.max(1) as u64,
                schedule_label: r.get(5)?,
                enabled: r.get::<_, i64>(6)? != 0,
                last_run_at: r.get(7)?,
                next_run_at: r.get(8)?,
                last_thread_id: r.get(9)?,
                created_at: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_scheduled_task(&self, id: &str) -> Result<ScheduledTask> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, name, prompt, project_id, interval_minutes, schedule_label, enabled,
                    last_run_at, next_run_at, last_thread_id, created_at
             FROM scheduled_tasks WHERE id = ?1",
            params![id],
            |r| {
                Ok(ScheduledTask {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    prompt: r.get(2)?,
                    project_id: r.get(3)?,
                    interval_minutes: r.get::<_, i64>(4)?.max(1) as u64,
                    schedule_label: r.get(5)?,
                    enabled: r.get::<_, i64>(6)? != 0,
                    last_run_at: r.get(7)?,
                    next_run_at: r.get(8)?,
                    last_thread_id: r.get(9)?,
                    created_at: r.get(10)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| not_found("scheduled task", id))
    }

    pub fn create_scheduled_task(&self, req: &CreateScheduledTaskRequest) -> Result<ScheduledTask> {
        let name = req.name.trim();
        let prompt = req.prompt.trim();
        if name.is_empty() || prompt.is_empty() {
            return Err(anyhow!("task name and prompt are required"));
        }
        let interval = req.interval_minutes.max(1);
        let label = req
            .schedule_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format_interval_label(interval));
        let enabled = req.enabled.unwrap_or(true);
        let now = chrono::Utc::now();
        let next = if enabled {
            Some((now + chrono::Duration::minutes(interval as i64)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        } else {
            None
        };
        let task = ScheduledTask {
            id: new_id(),
            name: name.to_string(),
            prompt: prompt.to_string(),
            project_id: req.project_id.clone(),
            interval_minutes: interval,
            schedule_label: label,
            enabled,
            last_run_at: None,
            next_run_at: next,
            last_thread_id: None,
            created_at: now_rfc3339(),
        };
        self.conn().execute(
            "INSERT INTO scheduled_tasks(id, name, prompt, project_id, interval_minutes, schedule_label, enabled, last_run_at, next_run_at, last_thread_id, created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                task.id,
                task.name,
                task.prompt,
                task.project_id,
                task.interval_minutes as i64,
                task.schedule_label,
                task.enabled as i64,
                task.last_run_at,
                task.next_run_at,
                task.last_thread_id,
                task.created_at
            ],
        )?;
        Ok(task)
    }

    pub fn update_scheduled_task(&self, id: &str, req: &UpdateScheduledTaskRequest) -> Result<ScheduledTask> {
        let mut t = self.get_scheduled_task(id)?;
        if let Some(n) = req.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            t.name = n.to_string();
        }
        if let Some(p) = req.prompt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            t.prompt = p.to_string();
        }
        if let Some(pid) = &req.project_id {
            t.project_id = pid.clone();
        }
        if let Some(iv) = req.interval_minutes {
            t.interval_minutes = iv.max(1);
            if req.schedule_label.is_none() {
                t.schedule_label = format_interval_label(t.interval_minutes);
            }
        }
        if let Some(lbl) = req.schedule_label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            t.schedule_label = lbl.to_string();
        }
        if let Some(en) = req.enabled {
            t.enabled = en;
            if en && t.next_run_at.is_none() {
                t.next_run_at = Some(
                    (chrono::Utc::now() + chrono::Duration::minutes(t.interval_minutes as i64))
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                );
            } else if !en {
                t.next_run_at = None;
            }
        }
        self.conn().execute(
            "UPDATE scheduled_tasks SET name=?2, prompt=?3, project_id=?4, interval_minutes=?5,
                schedule_label=?6, enabled=?7, next_run_at=?8 WHERE id=?1",
            params![
                t.id,
                t.name,
                t.prompt,
                t.project_id,
                t.interval_minutes as i64,
                t.schedule_label,
                t.enabled as i64,
                t.next_run_at
            ],
        )?;
        Ok(t)
    }

    pub fn mark_scheduled_task_ran(&self, id: &str, thread_id: Option<&str>) -> Result<ScheduledTask> {
        let mut t = self.get_scheduled_task(id)?;
        let now = chrono::Utc::now();
        t.last_run_at = Some(now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        t.next_run_at = if t.enabled {
            Some(
                (now + chrono::Duration::minutes(t.interval_minutes as i64))
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            )
        } else {
            None
        };
        if let Some(tid) = thread_id {
            t.last_thread_id = Some(tid.to_string());
        }
        self.conn().execute(
            "UPDATE scheduled_tasks SET last_run_at=?2, next_run_at=?3, last_thread_id=?4 WHERE id=?1",
            params![t.id, t.last_run_at, t.next_run_at, t.last_thread_id],
        )?;
        Ok(t)
    }

    pub fn delete_scheduled_task(&self, id: &str) -> Result<()> {
        let n = self.conn().execute("DELETE FROM scheduled_tasks WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(not_found("scheduled task", id));
        }
        Ok(())
    }

    // ------------------------------------------------------------------ ideas

    pub fn list_ideas(&self) -> Result<Vec<IdeaItem>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, notes, tag, status, project_id, thread_id, created_at, updated_at
             FROM ideas ORDER BY CASE status WHEN 'in-progress' THEN 0 WHEN 'open' THEN 1 ELSE 2 END, updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(IdeaItem {
                id: r.get(0)?,
                title: r.get(1)?,
                notes: r.get(2)?,
                tag: r.get(3)?,
                status: r.get(4)?,
                project_id: r.get(5)?,
                thread_id: r.get(6)?,
                created_at: r.get(7)?,
                updated_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_idea(&self, id: &str) -> Result<IdeaItem> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, title, notes, tag, status, project_id, thread_id, created_at, updated_at
             FROM ideas WHERE id = ?1",
            params![id],
            |r| {
                Ok(IdeaItem {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    notes: r.get(2)?,
                    tag: r.get(3)?,
                    status: r.get(4)?,
                    project_id: r.get(5)?,
                    thread_id: r.get(6)?,
                    created_at: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| not_found("idea", id))
    }

    pub fn create_idea(&self, req: &CreateIdeaRequest) -> Result<IdeaItem> {
        let title = req.title.trim();
        if title.is_empty() {
            return Err(anyhow!("idea title is required"));
        }
        let now = now_rfc3339();
        let idea = IdeaItem {
            id: new_id(),
            title: title.to_string(),
            notes: req.notes.trim().to_string(),
            tag: req
                .tag
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Feature")
                .to_string(),
            status: "open".into(),
            project_id: req.project_id.clone(),
            thread_id: None,
            created_at: now.clone(),
            updated_at: now,
        };
        self.conn().execute(
            "INSERT INTO ideas(id, title, notes, tag, status, project_id, thread_id, created_at, updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                idea.id,
                idea.title,
                idea.notes,
                idea.tag,
                idea.status,
                idea.project_id,
                idea.thread_id,
                idea.created_at,
                idea.updated_at
            ],
        )?;
        Ok(idea)
    }

    pub fn update_idea(&self, id: &str, req: &UpdateIdeaRequest) -> Result<IdeaItem> {
        let mut idea = self.get_idea(id)?;
        if let Some(t) = req.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            idea.title = t.to_string();
        }
        if let Some(n) = &req.notes {
            idea.notes = n.trim().to_string();
        }
        if let Some(tag) = req.tag.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            idea.tag = tag.to_string();
        }
        if let Some(st) = req.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            idea.status = match st {
                "open" | "in-progress" | "done" => st.to_string(),
                _ => idea.status,
            };
        }
        if let Some(pid) = &req.project_id {
            idea.project_id = pid.clone();
        }
        if let Some(tid) = &req.thread_id {
            idea.thread_id = Some(tid.clone());
        }
        idea.updated_at = now_rfc3339();
        self.conn().execute(
            "UPDATE ideas SET title=?2, notes=?3, tag=?4, status=?5, project_id=?6, thread_id=?7, updated_at=?8 WHERE id=?1",
            params![
                idea.id,
                idea.title,
                idea.notes,
                idea.tag,
                idea.status,
                idea.project_id,
                idea.thread_id,
                idea.updated_at
            ],
        )?;
        Ok(idea)
    }

    pub fn delete_idea(&self, id: &str) -> Result<()> {
        let n = self.conn().execute("DELETE FROM ideas WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(not_found("idea", id));
        }
        Ok(())
    }

    // ------------------------------------------------------------------ connectors (MCP)

    pub fn list_connectors(&self) -> Result<Vec<ConnectorItem>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, transport, command, args, url, description, enabled, created_at
             FROM connectors ORDER BY created_at DESC, name",
        )?;
        let rows = stmt.query_map([], |r| {
            let args_json: String = r.get(4)?;
            Ok(ConnectorItem {
                id: r.get(0)?,
                name: r.get(1)?,
                transport: r.get(2)?,
                command: r.get(3)?,
                args: from_json(&args_json),
                url: r.get(5)?,
                description: r.get(6)?,
                enabled: r.get::<_, i64>(7)? != 0,
                source: "star-code".into(),
                editable: true,
                status: String::new(),
                tool_count: 0,
                tool_names: Vec::new(),
                status_detail: None,
                created_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn upsert_connector(&self, req: &UpsertConnectorRequest) -> Result<ConnectorItem> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(anyhow!("connector name is required"));
        }
        let id = req
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(new_id);
        let transport = if req.transport.eq_ignore_ascii_case("http") {
            "http".to_string()
        } else {
            "stdio".to_string()
        };
        let command = req
            .command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let url = req
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let now = now_rfc3339();
        let item = ConnectorItem {
            id: id.clone(),
            name: name.to_string(),
            transport,
            command,
            args: req.args.clone(),
            url,
            description: req.description.trim().to_string(),
            enabled: req.enabled,
            source: "star-code".into(),
            editable: true,
            status: String::new(),
            tool_count: 0,
            tool_names: Vec::new(),
            status_detail: None,
            created_at: now.clone(),
        };
        self.conn().execute(
            "INSERT INTO connectors(id, name, transport, command, args, url, description, enabled, created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(id) DO UPDATE SET
                name=excluded.name,
                transport=excluded.transport,
                command=excluded.command,
                args=excluded.args,
                url=excluded.url,
                description=excluded.description,
                enabled=excluded.enabled",
            params![
                item.id,
                item.name,
                item.transport,
                item.command,
                to_json(&item.args)?,
                item.url,
                item.description,
                item.enabled as i64,
                item.created_at
            ],
        )?;
        Ok(item)
    }

    pub fn delete_connector(&self, id: &str) -> Result<()> {
        let n = self.conn().execute("DELETE FROM connectors WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(not_found("connector", id));
        }
        Ok(())
    }

    // ------------------------------------------------------------------ SSH hosts

    pub fn list_ssh_hosts(&self) -> Result<Vec<SshHostConfig>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, host, port, username, auth_kind, private_key_path, passphrase,
                    password, default_path, host_fingerprint, notes, last_connected_at,
                    last_os, last_pkg_manager, created_at, updated_at
             FROM ssh_hosts ORDER BY lower(name) ASC, created_at DESC",
        )?;
        let rows = stmt.query_map([], row_to_ssh_host)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn list_ssh_host_views(&self) -> Result<Vec<SshHostView>> {
        Ok(self.list_ssh_hosts()?.iter().map(SshHostConfig::to_view).collect())
    }

    pub fn get_ssh_host(&self, id: &str) -> Result<SshHostConfig> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, name, host, port, username, auth_kind, private_key_path, passphrase,
                    password, default_path, host_fingerprint, notes, last_connected_at,
                    last_os, last_pkg_manager, created_at, updated_at
             FROM ssh_hosts WHERE id = ?1",
            params![id],
            row_to_ssh_host,
        )
        .optional()?
        .ok_or_else(|| not_found("ssh_host", id))
    }

    /// Match an SSH host by id, case-insensitive name, host/IP, or `user@host` / `user@host:port`.
    pub fn find_ssh_host(&self, query: &str) -> Result<Option<SshHostConfig>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(None);
        }
        let lower = q.to_ascii_lowercase();
        let hosts = self.list_ssh_hosts()?;
        if let Some(h) = hosts.iter().find(|h| h.id == q) {
            return Ok(Some(h.clone()));
        }
        if let Some(h) = hosts.iter().find(|h| h.name.to_ascii_lowercase() == lower) {
            return Ok(Some(h.clone()));
        }
        if let Some(h) = hosts.iter().find(|h| {
            let user_host = format!("{}@{}", h.username, h.host).to_ascii_lowercase();
            let user_host_port = format!("{}@{}:{}", h.username, h.host, h.port).to_ascii_lowercase();
            h.host.to_ascii_lowercase() == lower || user_host == lower || user_host_port == lower
        }) {
            return Ok(Some(h.clone()));
        }
        Ok(None)
    }

    pub fn upsert_ssh_host(&self, req: &UpsertSshHostRequest) -> Result<SshHostConfig> {
        let name = req.name.trim();
        let host = req.host.trim();
        let username = req.username.trim();
        if name.is_empty() {
            return Err(anyhow!("SSH server name is required"));
        }
        if host.is_empty() {
            return Err(anyhow!("SSH host/IP is required"));
        }
        if username.is_empty() {
            return Err(anyhow!("SSH username is required"));
        }
        let port = if req.port == 0 { 22 } else { req.port };
        let existing = req
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|id| self.get_ssh_host(id).ok());

        let now = now_rfc3339();
        let id = existing
            .as_ref()
            .map(|e| e.id.clone())
            .or_else(|| req.id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
            .unwrap_or_else(new_id);

        let clean_opt = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        // Preserve existing secrets when editing if caller passed `None` or empty string.
        let password = match req.password.as_deref() {
            Some(p) if !p.is_empty() => Some(p.to_string()),
            _ => existing.as_ref().and_then(|e| e.password.clone()),
        };
        let passphrase = match req.passphrase.as_deref() {
            Some(p) if !p.is_empty() => Some(p.to_string()),
            _ => existing.as_ref().and_then(|e| e.passphrase.clone()),
        };
        // Reset cached fingerprint if host or port changed.
        let host_changed = existing
            .as_ref()
            .is_some_and(|e| e.host != host || e.port != port);
        let host_fingerprint = if host_changed {
            None
        } else {
            existing.as_ref().and_then(|e| e.host_fingerprint.clone())
        };

        let cfg = SshHostConfig {
            id: id.clone(),
            name: name.to_string(),
            host: host.to_string(),
            port,
            username: username.to_string(),
            auth_kind: req.auth_kind.clone(),
            private_key_path: clean_opt(&req.private_key_path),
            passphrase,
            password,
            default_path: clean_opt(&req.default_path),
            host_fingerprint,
            notes: req.notes.trim().to_string(),
            last_connected_at: existing.as_ref().and_then(|e| e.last_connected_at.clone()),
            last_os: existing.as_ref().and_then(|e| e.last_os.clone()),
            last_pkg_manager: existing.as_ref().and_then(|e| e.last_pkg_manager.clone()),
            created_at: existing.as_ref().map(|e| e.created_at.clone()).unwrap_or_else(|| now.clone()),
            updated_at: now,
        };
        self.conn().execute(
            "INSERT INTO ssh_hosts(
                id, name, host, port, username, auth_kind, private_key_path, passphrase,
                password, default_path, host_fingerprint, notes, last_connected_at,
                last_os, last_pkg_manager, created_at, updated_at
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
             ON CONFLICT(id) DO UPDATE SET
                name=excluded.name,
                host=excluded.host,
                port=excluded.port,
                username=excluded.username,
                auth_kind=excluded.auth_kind,
                private_key_path=excluded.private_key_path,
                passphrase=excluded.passphrase,
                password=excluded.password,
                default_path=excluded.default_path,
                host_fingerprint=excluded.host_fingerprint,
                notes=excluded.notes,
                updated_at=excluded.updated_at",
            params![
                cfg.id,
                cfg.name,
                cfg.host,
                cfg.port as i64,
                cfg.username,
                enum_str(&cfg.auth_kind)?,
                cfg.private_key_path,
                cfg.passphrase,
                cfg.password,
                cfg.default_path,
                cfg.host_fingerprint,
                cfg.notes,
                cfg.last_connected_at,
                cfg.last_os,
                cfg.last_pkg_manager,
                cfg.created_at,
                cfg.updated_at
            ],
        )?;
        Ok(cfg)
    }

    pub fn update_ssh_host_probe(
        &self,
        id: &str,
        fingerprint: Option<&str>,
        os: Option<&str>,
        pkg_manager: Option<&str>,
        connected_at: Option<&str>,
    ) -> Result<SshHostConfig> {
        let mut cfg = self.get_ssh_host(id)?;
        if let Some(fp) = fingerprint.filter(|s| !s.is_empty()) {
            cfg.host_fingerprint = Some(fp.to_string());
        }
        if let Some(o) = os.filter(|s| !s.is_empty()) {
            cfg.last_os = Some(o.to_string());
        }
        if let Some(pm) = pkg_manager.filter(|s| !s.is_empty()) {
            cfg.last_pkg_manager = Some(pm.to_string());
        }
        if let Some(ts) = connected_at.filter(|s| !s.is_empty()) {
            cfg.last_connected_at = Some(ts.to_string());
        }
        cfg.updated_at = now_rfc3339();
        self.conn().execute(
            "UPDATE ssh_hosts
             SET host_fingerprint=?2, last_os=?3, last_pkg_manager=?4, last_connected_at=?5, updated_at=?6
             WHERE id=?1",
            params![
                cfg.id,
                cfg.host_fingerprint,
                cfg.last_os,
                cfg.last_pkg_manager,
                cfg.last_connected_at,
                cfg.updated_at
            ],
        )?;
        Ok(cfg)
    }

    pub fn reset_ssh_host_fingerprint(&self, id: &str) -> Result<SshHostConfig> {
        let mut cfg = self.get_ssh_host(id)?;
        cfg.host_fingerprint = None;
        cfg.updated_at = now_rfc3339();
        self.conn().execute(
            "UPDATE ssh_hosts SET host_fingerprint = NULL, updated_at = ?2 WHERE id = ?1",
            params![cfg.id, cfg.updated_at],
        )?;
        Ok(cfg)
    }

    pub fn delete_ssh_host(&self, id: &str) -> Result<()> {
        let n = self.conn().execute("DELETE FROM ssh_hosts WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(not_found("ssh_host", id));
        }
        Ok(())
    }
}

fn row_to_ssh_host(r: &Row<'_>) -> rusqlite::Result<SshHostConfig> {
    let auth_raw: String = r.get(5)?;
    let auth_kind: SshAuthKind = enum_parse(&auth_raw).unwrap_or_default();
    let port_i: i64 = r.get(3)?;
    Ok(SshHostConfig {
        id: r.get(0)?,
        name: r.get(1)?,
        host: r.get(2)?,
        port: u16::try_from(port_i).unwrap_or(22),
        username: r.get(4)?,
        auth_kind,
        private_key_path: r.get(6)?,
        passphrase: r.get(7)?,
        password: r.get(8)?,
        default_path: r.get(9)?,
        host_fingerprint: r.get(10)?,
        notes: r.get(11)?,
        last_connected_at: r.get(12)?,
        last_os: r.get(13)?,
        last_pkg_manager: r.get(14)?,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
    })
}

fn format_interval_label(minutes: u64) -> String {
    if minutes < 60 {
        format!("Every {minutes}m")
    } else if minutes == 60 {
        "Every hour".into()
    } else if minutes % 10080 == 0 {
        let w = minutes / 10080;
        if w == 1 { "Weekly".into() } else { format!("Every {w} weeks") }
    } else if minutes % 1440 == 0 {
        let d = minutes / 1440;
        if d == 1 { "Daily".into() } else { format!("Every {d} days") }
    } else if minutes % 60 == 0 {
        format!("Every {}h", minutes / 60)
    } else {
        format!("Every {minutes}m")
    }
}

// ====================================================================== defaults

fn model(id: &str, label: &str, context: Option<u64>, efforts: &[&str], default_effort: Option<&str>) -> ModelDescriptor {
    ModelDescriptor {
        id: id.into(),
        label: label.into(),
        context_window: context,
        input_cost_per_m: None,
        output_cost_per_m: None,
        effort_levels: efforts.iter().map(|s| s.to_string()).collect(),
        default_effort: default_effort.map(str::to_string),
    }
}

/// Sensible capability defaults per provider kind.
pub fn default_capabilities(kind: &ProviderKind) -> ProviderCapabilities {
    let efforts = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match kind {
        ProviderKind::OpenaiCompatible => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: false,
            effort_levels: efforts(&["Low", "Medium", "High"]),
            supports_approval: true,
            supports_interrupt: true,
        },
        ProviderKind::Anthropic => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: true,
            effort_levels: efforts(&["Low", "Medium", "High", "Max"]),
            supports_approval: true,
            supports_interrupt: true,
        },
        ProviderKind::Gemini => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: true,
            effort_levels: efforts(&["Low", "Medium", "High"]),
            supports_approval: true,
            supports_interrupt: true,
        },
        ProviderKind::ClaudeCli => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: false,
            effort_levels: efforts(&["Low", "Medium", "High", "Max"]),
            supports_approval: false,
            supports_interrupt: true,
        },
        ProviderKind::CodexCli => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: false,
            effort_levels: efforts(&["Low", "Medium", "High"]),
            supports_approval: false,
            supports_interrupt: true,
        },
        ProviderKind::OpencodeCli => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: false,
            effort_levels: Vec::new(),
            supports_approval: false,
            supports_interrupt: true,
        },
        ProviderKind::AntigravityCli => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: true,
            effort_levels: efforts(&["Low", "Medium", "High", "Extra"]),
            supports_approval: false,
            supports_interrupt: true,
        },
        ProviderKind::AcpStdio => ProviderCapabilities {
            streaming: true,
            reasoning: true,
            tools: true,
            vision: false,
            effort_levels: Vec::new(),
            supports_approval: true,
            supports_interrupt: true,
        },
    }
}

/// The providers seeded into an empty database.
pub fn default_providers() -> Vec<ProviderConfig> {
    let cfg = |id: &str,
               name: &str,
               kind: ProviderKind,
               enabled: bool,
               base_url: Option<&str>,
               command: Option<&str>,
               models: Vec<ModelDescriptor>| ProviderConfig {
        id: id.into(),
        name: name.into(),
        capabilities: default_capabilities(&kind),
        kind,
        enabled,
        base_url: base_url.map(str::to_string),
        api_key: None,
        command: command.map(str::to_string),
        args: Vec::new(),
        headers: BTreeMap::new(),
        models,
    };
    let lmh: &[&str] = &["Low", "Medium", "High"];
    let lmhm: &[&str] = &["Low", "Medium", "High", "Max"];
    let lmhe: &[&str] = &["Low", "Medium", "High", "Extra"];
    vec![
        cfg(
            "claude-cli",
            "Claude Code",
            ProviderKind::ClaudeCli,
            true,
            None,
            Some("claude"),
            vec![
                model("claude-opus-4-6", "Claude Opus 4.6", Some(200_000), lmhm, Some("High")),
                model("claude-sonnet-4-6", "Claude Sonnet 4.6", Some(200_000), lmhm, Some("High")),
                model("claude-haiku-4-5", "Claude Haiku 4.5", Some(200_000), lmh, Some("Medium")),
            ],
        ),
        cfg(
            "codex-cli",
            "Codex",
            ProviderKind::CodexCli,
            true,
            None,
            Some("codex"),
            vec![
                model("gpt-5.4", "GPT-5.4", Some(400_000), lmh, Some("Medium")),
                model("gpt-5.3-codex", "GPT-5.3 Codex", Some(400_000), lmh, Some("Medium")),
            ],
        ),
        cfg(
            "opencode-cli",
            "OpenCode",
            ProviderKind::OpencodeCli,
            true,
            None,
            Some("opencode"),
            vec![
                model("opencode/deepseek-v4-pro", "DeepSeek V4 Pro (OpenCode)", None, &[], None),
                model("openai/gpt-5.4", "GPT-5.4 (OpenCode)", None, &[], None),
            ],
        ),
        cfg(
            "antigravity-cli",
            "Antigravity",
            ProviderKind::AntigravityCli,
            true,
            None,
            Some("agy"),
            vec![
                model("gemini-4-neon", "Gemini 4 Neon", Some(1_000_000), lmhe, Some("High")),
                model("gemini-4-carbon", "Gemini 4 Carbon", Some(1_000_000), lmh, Some("Medium")),
                model("gemini-4-hydrogen", "Gemini 4 Hydrogen", Some(1_000_000), lmhe, Some("High")),
                model("gemini-helium", "Gemini Helium", Some(1_000_000), lmh, Some("Medium")),
                model("gemini-pro-orchestrator", "Orchestrator", Some(1_000_000), lmhe, Some("High")),
                model("claude-opus-5-5", "Claude Opus 5.5 (Antigravity)", Some(200_000), lmhm, Some("High")),
                model("claude-sonnet-5-5", "Claude Sonnet 5.5 (Antigravity)", Some(200_000), lmhm, Some("High")),
            ],
        ),
        cfg(
            "openai-compatible",
            "OpenAI Compatible / Custom",
            ProviderKind::OpenaiCompatible,
            false,
            Some("https://api.openai.com/v1"),
            None,
            vec![
                model("gpt-4.1", "GPT-4.1", Some(1_047_576), &[], None),
                model("gpt-5.4", "GPT-5.4", Some(400_000), lmh, Some("Medium")),
            ],
        ),
        cfg(
            "openrouter",
            "OpenRouter",
            ProviderKind::OpenaiCompatible,
            false,
            Some("https://openrouter.ai/api/v1"),
            None,
            vec![
                model("anthropic/claude-sonnet-4.5", "Claude Sonnet 4.5 (OpenRouter)", Some(200_000), &[], None),
                model("google/gemini-2.5-pro", "Gemini 2.5 Pro (OpenRouter)", Some(1_048_576), &[], None),
                model("deepseek/deepseek-r1", "DeepSeek R1 (OpenRouter)", Some(128_000), &[], None),
            ],
        ),
        cfg(
            "ollama",
            "Ollama (Local)",
            ProviderKind::OpenaiCompatible,
            true,
            Some("http://127.0.0.1:11434/v1"),
            None,
            vec![
                model("qwen2.5-coder:14b", "Qwen2.5 Coder 14B", Some(32_768), &[], None),
                model("llama3.3", "Llama 3.3", Some(131_072), &[], None),
            ],
        ),
        cfg(
            "anthropic",
            "Anthropic API",
            ProviderKind::Anthropic,
            false,
            Some("https://api.anthropic.com"),
            None,
            vec![
                model("claude-sonnet-4-5-20250929", "Claude Sonnet 4.5", Some(200_000), lmhm, Some("Medium")),
                model("claude-opus-4-1-20250805", "Claude Opus 4.1", Some(200_000), lmhm, Some("Medium")),
            ],
        ),
        cfg(
            "gemini",
            "Google Gemini API",
            ProviderKind::Gemini,
            false,
            Some("https://generativelanguage.googleapis.com"),
            None,
            vec![
                model("gemini-2.5-pro", "Gemini 2.5 Pro", Some(1_048_576), lmh, Some("Medium")),
                model("gemini-2.5-flash", "Gemini 2.5 Flash", Some(1_048_576), lmh, Some("Low")),
            ],
        ),
    ]
}

// ====================================================================== helpers

/// Short uppercase badge for a project, e.g. "Star Code" -> "SC", "web" -> "WE".
pub fn project_badge(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let badge: String = match words.len() {
        0 => "PR".into(),
        1 => words[0].chars().take(2).collect(),
        _ => words.iter().take(2).filter_map(|w| w.chars().next()).collect(),
    };
    badge.to_uppercase()
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

fn to_json<T: Serialize + ?Sized>(v: &T) -> Result<String> {
    Ok(serde_json::to_string(v)?)
}

fn from_json<T: DeserializeOwned + Default>(s: &str) -> T {
    serde_json::from_str(s).unwrap_or_default()
}

/// Serialize a unit enum to its serde string form (kebab-case per protocol).
fn enum_str<T: Serialize>(v: &T) -> Result<String> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(anyhow!("expected string enum, got {other}")),
    }
}

fn enum_parse<T: DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

fn conv_err(idx: usize, msg: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, msg.into())
}

fn parse_col<T: DeserializeOwned>(row: &Row<'_>, idx: usize) -> rusqlite::Result<T> {
    let s: String = row.get(idx)?;
    enum_parse(&s).ok_or_else(|| conv_err(idx, format!("invalid enum value {s:?}")))
}

fn opt_u64(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<u64>> {
    Ok(row.get::<_, Option<i64>>(idx)?.map(|v| v.max(0) as u64))
}

fn insert_provider(conn: &Connection, p: &ProviderConfig, order: i64) -> Result<()> {
    let now = now_rfc3339();
    conn.execute(
        "INSERT INTO providers(id, name, kind, enabled, base_url, api_key, command, args, headers, models,
                               capabilities, sort_order, created_at, updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?13)",
        params![
            p.id,
            p.name,
            enum_str(&p.kind)?,
            p.enabled,
            p.base_url,
            p.api_key,
            p.command,
            to_json(&p.args)?,
            to_json(&p.headers)?,
            to_json(&p.models)?,
            to_json(&p.capabilities)?,
            order,
            now
        ],
    )?;
    Ok(())
}

fn ensure_project_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(projects)")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !cols.iter().any(|c| c == "icon") {
        conn.execute("ALTER TABLE projects ADD COLUMN icon TEXT", [])?;
    }
    Ok(())
}

fn row_to_project(row: &Row<'_>) -> rusqlite::Result<Project> {
    let scripts: String = row.get(5)?;
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        badge: row.get(3)?,
        icon: row.get(4)?,
        scripts: from_json(&scripts),
        created_at: row.get(6)?,
    })
}

const THREAD_SELECT: &str = "SELECT t.id, t.project_id, t.title, t.branch, t.worktree_path, t.status, t.provider_id,
        t.model_id, t.effort, t.permission_mode, t.updated_at, t.created_at,
        (SELECT COUNT(*) FROM approvals a WHERE a.thread_id = t.id AND a.state = 'pending') AS pending
     FROM threads t";

fn row_to_thread(row: &Row<'_>) -> rusqlite::Result<ThreadSummary> {
    Ok(ThreadSummary {
        id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        branch: row.get(3)?,
        worktree_path: row.get(4)?,
        status: parse_col(row, 5)?,
        model_selection: ModelSelection { provider_id: row.get(6)?, model_id: row.get(7)?, effort: row.get(8)? },
        permission_mode: parse_col(row, 9)?,
        updated_at: row.get(10)?,
        created_at: row.get(11)?,
        pending_approvals: row.get::<_, i64>(12)?.max(0) as u32,
    })
}

fn ensure_message_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(messages)")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !cols.iter().any(|c| c == "duration_ms") {
        conn.execute("ALTER TABLE messages ADD COLUMN duration_ms INTEGER", [])?;
    }
    if !cols.iter().any(|c| c == "tokens_per_sec") {
        conn.execute("ALTER TABLE messages ADD COLUMN tokens_per_sec REAL", [])?;
    }
    if !cols.iter().any(|c| c == "attachments_json") {
        conn.execute("ALTER TABLE messages ADD COLUMN attachments_json TEXT", [])?;
    }
    if !cols.iter().any(|c| c == "parent_id") {
        conn.execute("ALTER TABLE messages ADD COLUMN parent_id TEXT", [])?;
    }
    if !cols.iter().any(|c| c == "turn_mode") {
        conn.execute("ALTER TABLE messages ADD COLUMN turn_mode TEXT", [])?;
    }
    if !cols.iter().any(|c| c == "is_compaction") {
        conn.execute("ALTER TABLE messages ADD COLUMN is_compaction INTEGER NOT NULL DEFAULT 0", [])?;
    }
    Ok(())
}

fn ensure_checkpoint_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(checkpoints)")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !cols.iter().any(|c| c == "message_id") {
        conn.execute("ALTER TABLE checkpoints ADD COLUMN message_id TEXT", [])?;
    }
    Ok(())
}

const MESSAGE_SELECT: &str = "SELECT id, thread_id, run_id, role, text, reasoning, reasoning_ms, tool_steps, model_label,
        input_tokens, output_tokens, cost_usd, duration_ms, tokens_per_sec, attachments_json, parent_id, turn_mode, is_compaction, created_at FROM messages";

fn row_to_message(row: &Row<'_>) -> rusqlite::Result<ChatMessage> {
    let steps: String = row.get(7)?;
    let role: MessageRole = parse_col(row, 3)?;
    let attachments_raw: Option<String> = row.get(14)?;
    let attachments: Vec<MessageAttachment> = attachments_raw
        .as_deref()
        .map(from_json)
        .unwrap_or_default();
    let turn_mode_raw: Option<String> = row.get(16)?;
    let turn_mode: TurnMode = turn_mode_raw
        .as_deref()
        .and_then(enum_parse)
        .unwrap_or_default();
    let is_compaction = row.get::<_, Option<i64>>(17)?.unwrap_or(0) != 0;
    Ok(ChatMessage {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        run_id: row.get(2)?,
        role,
        text: row.get(4)?,
        reasoning: row.get(5)?,
        reasoning_ms: opt_u64(row, 6)?,
        tool_steps: from_json::<Vec<ToolStep>>(&steps),
        model_label: row.get(8)?,
        input_tokens: opt_u64(row, 9)?,
        output_tokens: opt_u64(row, 10)?,
        cost_usd: row.get(11)?,
        duration_ms: opt_u64(row, 12)?,
        tokens_per_sec: row.get(13)?,
        attachments,
        parent_id: row.get(15)?,
        turn_mode,
        is_compaction,
        created_at: row.get(18)?,
    })
}

const APPROVAL_SELECT: &str =
    "SELECT id, thread_id, run_id, title, command, detail, state, created_at FROM approvals";

fn row_to_approval(row: &Row<'_>) -> rusqlite::Result<ApprovalRequest> {
    Ok(ApprovalRequest {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        run_id: row.get(2)?,
        title: row.get(3)?,
        command: row.get(4)?,
        detail: row.get(5)?,
        state: parse_col(row, 6)?,
        created_at: row.get(7)?,
    })
}

fn row_to_checkpoint(row: &Row<'_>) -> rusqlite::Result<Checkpoint> {
    Ok(Checkpoint {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        run_id: row.get(2)?,
        label: row.get(3)?,
        git_ref: row.get(4)?,
        message_id: row.get(5)?,
        created_at: row.get(6)?,
    })
}

const PROVIDER_SELECT: &str = "SELECT id, name, kind, enabled, base_url, api_key, command, args, headers, models,
        capabilities FROM providers";

fn row_to_provider(row: &Row<'_>) -> rusqlite::Result<ProviderConfig> {
    let kind: ProviderKind = parse_col(row, 2)?;
    let args: String = row.get(7)?;
    let headers: String = row.get(8)?;
    let models: String = row.get(9)?;
    let caps: String = row.get(10)?;
    Ok(ProviderConfig {
        id: row.get(0)?,
        name: row.get(1)?,
        capabilities: serde_json::from_str(&caps).unwrap_or_else(|_| default_capabilities(&kind)),
        kind,
        enabled: row.get(3)?,
        base_url: row.get(4)?,
        api_key: row.get(5)?,
        command: row.get(6)?,
        args: from_json(&args),
        headers: from_json(&headers),
        models: from_json(&models),
    })
}

fn provider_vault_key(provider_id: &str) -> String {
    format!("provider:{provider_id}")
}

fn account_vault_key(account_id: &str) -> String {
    format!("account:{account_id}")
}

const PROVIDER_ACCOUNT_SELECT: &str = "SELECT id, provider_id, method_id, auth_kind, billing_source,
        active, display_name, email, username, avatar_url, plan_label, scopes, expires_at,
        can_refresh, status, status_detail, quota_summary, quota_reset_at, verified_at,
        created_at, updated_at
     FROM provider_accounts";

fn row_to_provider_account(row: &Row<'_>) -> rusqlite::Result<ProviderAccountView> {
    let auth_kind: AuthMethodKind = parse_col(row, 3).unwrap_or_default();
    let billing_source: BillingSource = parse_col(row, 4).unwrap_or_default();
    let scopes_raw: String = row.get(11)?;
    let status: ProviderAuthState = parse_col(row, 14).unwrap_or_default();
    Ok(ProviderAccountView {
        id: row.get(0)?,
        provider_id: row.get(1)?,
        method_id: row.get(2)?,
        auth_kind,
        billing_source,
        active: row.get::<_, i64>(5)? != 0,
        display_name: row.get(6)?,
        email: row.get(7)?,
        username: row.get(8)?,
        avatar_url: row.get(9)?,
        plan_label: row.get(10)?,
        scopes: from_json(&scopes_raw),
        expires_at: row.get(12)?,
        can_refresh: row.get::<_, i64>(13)? != 0,
        status,
        status_detail: row.get(15)?,
        quota_summary: row.get(16)?,
        quota_reset_at: row.get(17)?,
        verified_at: row.get(18)?,
        created_at: row.get(19)?,
        updated_at: row.get(20)?,
    })
}

#[cfg(test)]
mod tests;
