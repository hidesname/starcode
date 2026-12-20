# Star Code Architecture (`v0.2.0`)

Star Code is a local-first Rust workspace split into six focused crates plus a zero-bundler vanilla ES-module web UI.

```text
┌─────────────────────────────────────────────────────────────────────────┐
│  crates/star-desktop (tao + wry WebView2 -> Star Code.exe)              │
│   └─ mounts WebView pointed at embedded 127.0.0.1 star-server           │
├─────────────────────────────────────────────────────────────────────────┤
│  web/ (Zero-bundler ES modules: app.js -> core/ + lib/ + components/)   │
│   └─ HTTP REST + /ws live event stream + /ws/terminal xterm.js PTY/SSH  │
├─────────────────────────────────────────────────────────────────────────┤
│  crates/star-server (Axum HTTP/WS daemon + orchestrator + /mcp/ssh)     │
│   ├─ crates/star-store      (SQLite WAL + OS Credential Vault refs)     │
│   ├─ crates/star-providers  (Native APIs, CLIs, ACP, MCP client, tools) │
│   └─ crates/star-workspace  (Git checkpoints/worktrees, ConPTY, SSH)    │
├─────────────────────────────────────────────────────────────────────────┤
│  crates/star-protocol (Typed serde structs & enums shared everywhere)   │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## Crate Responsibilities

### 1. `crates/star-protocol`
Single source of truth for every wire type (`Project`, `ThreadSummary`, `ThreadDetail`, `ChatMessage`, `MessageAttachment`, `TodoItem`, `QueuedMessageView`, `Checkpoint`, `RewindMode`, `ProviderView`, `ConnectorItem`, `SshHostView`, `AppSettings`, `ServerEvent`, `ClientCommand`). Contains zero I/O or runtime dependencies beyond `serde`.

### 2. `crates/star-store`
Thread-safe embedded SQLite database (`rusqlite` bundled, `WAL` mode, foreign keys enforced, additive schema migrations):
- Persists projects, threads, messages (with multimodal attachments, `parent_id`, `turn_mode`, and `is_compaction` flags), approvals, checkpoints (`message_id` linkage), trusted workspaces, providers, connected accounts, scheduled tasks, ideas, connectors, SSH hosts, and settings.
- Stores sensitive API keys and OAuth tokens in the OS Credential Manager (`star_workspace::vault::SecretVault`), writing only non-secret vault markers into SQLite.

### 3. `crates/star-workspace`
Host, filesystem, Git, and remote-machine primitives:
- **`git.rs`:** Sanitizes inherited `GIT_*` env vars; creates checkpoints using a dedicated scratch `GIT_INDEX_FILE` (`refs/star-code/checkpoints/<id>`) that captures both tracked and non-ignored untracked files without modifying the user's real Git index, stash, or branch; synchronizes worktree creation via per-repo async mutexes and auto-excludes `.star-worktrees/`.
- **`instructions.rs`:** Bounded `[repo_root ..= cwd]` discovery for `AGENTS.md`, `CLAUDE.md`, `.starcode/rules.md`, glob-scoped `.cursor/rules/*.mdc` / `.claude/rules/*.md`, and progressive `SKILL.md` summaries — strictly gated by **Workspace Trust**.
- **`files.rs`:** Cached `.gitignore`-aware workspace file indexer (`ignore`) and boundary-weighted fuzzy ranker powering `@file` autocomplete.
- **`process.rs`:** `JobGuard` using Win32 `CreateJobObjectW` + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (with Unix process-group fallback) so cancelled/timed-out tools and CLI agents never leak orphan child processes.
- **`pty.rs` & `ssh.rs`:** Zero-dependency Win32 ConPTY local terminal engine and pure-Rust `russh` SSH client (key + password auth, TOFU host fingerprints, remote exec/read/write, and distro-aware package installation).

### 4. `crates/star-providers`
Unified streaming agent runtime behind `ProviderRunner::run_turn`:
- **Native HTTP Loops (`openai.rs`, `anthropic.rs`, `gemini.rs`):** SSE streaming, reasoning/thinking deltas, multimodal Vision image payloads, parallel read-only tool batches, `StuckDetector` O(20) loop guard, and approval gating.
- **CLI & ACP Harnesses (`cli.rs`, `acp.rs`):** Line-streaming parsers for Claude Code, Codex, OpenCode, Antigravity CLI, and ACP stdio agents, bridged to Star Code's SSH tools via loopback `/mcp/ssh`.
- **Surgical Editing & Search (`edit.rs`, `search.rs`):** Per-file locks, read-before-edit tracking, 4-pass Unicode/whitespace fuzzy seek, CRLF/BOM preservation, line-number stripping, omission-placeholder blocking, atomic `apply_patch`, and pure-Rust `grep_search` / `glob`.
- **MCP Client Pool (`mcp_client.rs`):** Pure-Rust JSON-RPC 2.0 client supporting `stdio` (with `JobGuard`) and Streamable HTTP/SSE transports, live tool discovery, and automatic tool deferral (`mcp_search_tools` / `mcp_call_tool`) when >24 tools are connected.
- **Compaction (`compaction.rs`):** Context Epochs (`is_compaction` markers keep full history intact in SQLite while slicing active provider context), ratio-clamped tail compaction at 80% window, and `/handoff` summary generation.

### 5. `crates/star-server`
Embedded Axum daemon coordinating `AppState`, live turn orchestration (`orchestrator.rs`), queued follow-up draining, OAuth token auto-refresh (`auth_manager.rs`), REST API (`routes.rs`), WebSockets (`ws.rs`), loopback `/mcp/ssh` (`mcp_ssh.rs`), scheduled task runner, and live `web/` hot-reload watcher.

### 6. `crates/star-desktop`
Native Windows WebView2 shell (`tao` + `wry`) embedding `star-server` in-process, applying Windows 11 dark/translucent window chrome, frameless drag/resize regions, and native OS file/folder dialogs.

---

## Frontend Architecture (`web/`)

Star Code intentionally avoids a JavaScript build step so frontend edits hot-reload in milliseconds:

- `web/src/app.js` — Mounts components, binds WebSocket events, keyboard shortcuts, and desktop window chrome.
- `web/src/core/` — Reactive pub/sub store (`store.js`), HTTP/WS client (`api.js`), user intents (`actions.js`), safe markdown renderer (`markdown.js`), and DOM/popover/toast utilities (`util.js`).
- `web/src/lib/` — Background presets (`backgrounds.js`), official SVG model/provider logo resolver (`modelLogos.js`), project icon renderer (`projectIcon.js`), and 40+ official provider catalog (`providerCatalog.js`).
- `web/src/components/` — Main workspace views (`sidebar.js`, `topbar.js`, `chat.js`, `composer.js`, `drawers.js`, `terminal.js`, `hubView.js`, `infoCard.js`, `contextMenu.js`).
- `web/src/components/modals/` — Overlay dialogs (`modal.js`, `settingsModal.js`, `authFlowModal.js`, `usageModal.js`, `addProject.js`, `confirmModal.js`).

---

## Security & Privacy Boundaries

1. **Workspace Trust Gate:** Repository rules (`AGENTS.md`, `CLAUDE.md`, `.cursor/rules/*`) and project-local skills are never injected into prompts until the user explicitly trusts that workspace path.
2. **OS Credential Isolation:** Provider API keys and OAuth tokens are stored in Windows Credential Manager (never returned in `/api/providers` or `/api/bootstrap`).
3. **Loopback-Only MCP Bridge:** `/mcp/ssh` listens strictly on `127.0.0.1` and requires a per-installation random bearer token (`mcp.token`, gitignored).
4. **Process Containment:** Subprocesses spawned by `run_command`, wrapped CLIs, and `stdio` MCP servers are attached to a `JobGuard` so termination tears down the entire process tree.
5. **Privacy-First UI:** Email addresses across Providers, Accounts, and Context popouts are blurred by default until clicked.
