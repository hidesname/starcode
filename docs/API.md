# Star Code HTTP, WebSocket & MCP API Contract (`v0.2.0`)

All JSON payloads use `camelCase` (matching `crates/star-protocol/src/lib.rs`).
Unit enum variants use `kebab-case` (`ProviderKind`, `PermissionMode`, `ThreadStatus`, `MessageRole`, `ToolStepStatus`, `ApprovalState`, `TurnMode`, `RewindMode`, `TodoStatus`), while tagged `ServerEvent` and `ClientCommand` envelopes use `snake_case`.

---

## WebSockets

### `GET /ws` — Primary Event Stream
- Immediately sends `{ "type": "hello", "snapshot": BootstrapSnapshot }` containing `host`, `projects`, `threads`, `providers`, `settings`, `sshHosts`, and `trustedWorkspaces`.
- Streams `ServerEvent` messages:
  - `host_telemetry`, `projects_updated`, `providers_updated`, `auth_flow_updated`, `settings_updated`, `ssh_hosts_updated`, `trusted_workspaces_updated`
  - `thread_updated`, `thread_deleted`, `thread_rewound`
  - `message_added`, `text_delta`, `text_replaced`, `reasoning_delta`, `tool_step_updated`
  - `approval_updated`, `checkpoint_added`, `todos_updated`, `queue_updated`
  - `run_finished`, `run_error`, `terminal_output`, `update_available`, `reload_ui`
- Accepts `ClientCommand` messages:
  - `{ "type": "ping" }`
  - `{ "type": "subscribe_thread", "thread_id": "..." }`
  - `{ "type": "run_terminal_command", "session_id": "...", "cwd": "...", "command": "..." }`

### `GET /ws/terminal` — Interactive PTY / SSH Terminal Stream
- Query parameters: `shell`, `cwd`, `cols`, `rows`, or `sshHostId` for interactive remote SSH shells.
- Streams raw terminal output frames and accepts keystroke input & resize JSON commands.

---

## HTTP REST Endpoints

### Bootstrap, Telemetry, Updates & Usage
- `GET /api/bootstrap` → `BootstrapSnapshot`
- `GET /api/telemetry` → `HostTelemetry`
- `GET /api/telemetry/preview` → `TelemetryPreview` (exact anonymous JSON payload & field descriptions)
- `GET /api/updates/check?channel=stable|nightly` → `UpdateCheckResult` (checks GitHub Releases / rolling `nightly`)
- `POST /api/updates/install` body `{ channel? }` → `InstallUpdateResult` (downloads, SHA-256 verifies, swaps `Star Code.exe` + `web/`, and relaunches)
- `GET /api/owner/config`, `POST /api/owner/config`, `DELETE /api/owner/config` → `OwnerConfigView` (vault-backed private Owner Portal configuration)
- `GET /api/owner/stats` → merged GitHub release downloads + authenticated self-hosted telemetry overview
- `GET /api/usage?range=24h|7d|30d|all` → `UsageSummary` (per-model tokens, cost, tok/s & live CLI quota snapshots)

### Projects & Workspace Files
- `GET /api/projects` → `Project[]`
- `POST /api/projects` body `{ name, path, icon? }` → `Project`
- `PATCH /api/projects/{id}` body `{ name?, path?, icon? }` → `Project`
- `DELETE /api/projects/{id}` → `{ ok: true }`
- `POST /api/projects/{id}/scripts` body `{ name, command }` → `Project`
- `GET /api/projects/{id}/files?q=...&limit=25` → `WorkspaceFileEntry[]` (fuzzy `.gitignore`-aware search for `@file` autocomplete)
- `POST /api/projects/icons` (binary image body) → `{ icon: "/api/projects/icons/..." }`
- `GET /api/projects/icons/{file}` → image bytes

### Threads, Messaging, Rewind, Fork & Handoff
- `GET /api/threads` → `ThreadSummary[]`
- `POST /api/threads` body `{ projectId?, title?, modelSelection?, permissionMode?, createWorktree? }` → `ThreadDetail`
- `GET /api/threads/{id}` → `ThreadDetail` (`{ summary, messages, approvals, checkpoints, todos, queuedMessages }`)
- `PATCH /api/threads/{id}` body `ThreadUpdate` → `ThreadSummary`
- `DELETE /api/threads/{id}` → `{ ok: true }` (also cleans up associated Git worktree if created)
- `POST /api/threads/{id}/messages` body `{ text, modelSelection?, permissionMode?, attachments?, turnMode?, queueIfRunning? }` → `{ userMessage, runId, queued: false }` or `{ queued: true, queuedItem }`
- `DELETE /api/threads/{id}/queue/{queueId}` → `{ ok: boolean }`
- `POST /api/threads/{id}/stop` → `{ ok: true }`
- `POST /api/threads/{id}/settle` → `ThreadSummary`
- `GET /api/threads/{id}/files?q=...&limit=25` → `WorkspaceFileEntry[]`
- `GET /api/threads/{id}/diff` → `GitWorkspaceDiff`
- `POST /api/threads/{id}/checkpoints/{checkpointId}/rollback` → `{ ok: true }` (legacy code-only rollback)
- `POST /api/threads/{id}/rewind` body `{ checkpointId, mode: "both" | "code-only" | "conversation-only" }` → `ThreadDetail`
- `POST /api/threads/{id}/fork` body `{ messageId }` → `ThreadDetail` (new forked thread)
- `POST /api/threads/{id}/handoff` body `{ goal? }` → `ThreadDetail` (new fresh thread seeded with Context Epoch summary)

### Approvals
- `POST /api/approvals/{id}` body `{ approved: boolean }` → `ApprovalRequest`

### Providers, Accounts & OAuth Flows
- `GET /api/providers` → `ProviderView[]` (secrets redacted)
- `POST /api/providers` body `UpsertProviderRequest` → `ProviderView`
- `DELETE /api/providers/{id}` → `{ ok: true }`
- `POST /api/providers/{id}/test` → `ProbeResult`
- `POST /api/providers/{id}/auth` → `ProviderAuthActionResult`
- `POST /api/providers/{id}/auth/start` body `StartProviderAuthRequest` → `AuthFlowSessionView`
- `POST /api/providers/{id}/auth/complete` body `{ sessionId, code }` → `AuthFlowSessionView`
- `POST /api/providers/{id}/auth/cancel` body `{ sessionId? }` → `{ ok: true, session? }`
- `GET /api/providers/{id}/accounts` → `ProviderAccountView[]`
- `POST /api/providers/{id}/accounts/{accountId}/activate` → `ProviderAccountView`
- `POST /api/providers/{id}/accounts/{accountId}/test` → `{ ok, detail, account }`
- `DELETE /api/providers/{id}/accounts/{accountId}` → `{ ok: true }`
- `POST /api/providers/{id}/login`, `POST /api/providers/{id}/login/cancel`, `POST /api/providers/{id}/logout`
- `GET /api/auth/oauth/callback` — loopback OAuth PKCE redirect handler

### Workspace Trust, OS Helpers & Hub Sections
- `GET /api/workspace/trust?path=...` → `WorkspaceTrustStatus` (`{ path, trusted, ruleFiles, skillCount }`)
- `POST /api/workspace/trust` body `{ path, trusted }` → `WorkspaceTrustStatus`
- `POST /api/workspace/open-explorer` body `{ path? }` → `{ ok: true }`
- `POST /api/workspace/pick-folder` body `{ initialPath? }` → `{ path }`
- `GET /api/workspace/prs?projectId=...` → `ProjectPullRequests[]`
- `GET /api/scheduled`, `POST /api/scheduled`, `PATCH /api/scheduled/{id}`, `DELETE /api/scheduled/{id}`, `POST /api/scheduled/{id}/run`
- `GET /api/ideas`, `POST /api/ideas`, `PATCH /api/ideas/{id}`, `DELETE /api/ideas/{id}`
- `GET /api/skills`, `POST /api/skills`, `DELETE /api/skills/{id}`
- `GET /api/connectors`, `POST /api/connectors`, `DELETE /api/connectors/{id}`, `POST /api/connectors/refresh`

### SSH Servers & Terminal
- `GET /api/ssh/hosts`, `POST /api/ssh/hosts`, `DELETE /api/ssh/hosts/{id}`
- `GET /api/ssh/discover` → `SshConfigCandidate[]` (parsed from `~/.ssh/config`)
- `POST /api/ssh/hosts/{id}/test`, `POST /api/ssh/hosts/{id}/reset-key`
- `POST /api/ssh/hosts/{id}/exec`, `POST /api/ssh/hosts/{id}/install`
- `GET /api/terminal/shells` → `ShellInfo[]`
- `POST /api/terminal/run` body `{ sessionId, cwd?, command }` → `{ ok: true }`

### Settings & Appearance
- `GET /api/settings` → `AppSettings`
- `PUT /api/settings` body `AppSettings` → `AppSettings`
- `GET /api/appearance/background`, `POST /api/appearance/background`, `DELETE /api/appearance/background`

---

## Loopback SSH MCP Endpoint

- `POST /mcp/ssh` (requires `Authorization: Bearer <mcp_token>`, bound strictly to `127.0.0.1`)
- Speaks Streamable HTTP JSON-RPC 2.0 (`initialize`, `ping`, `tools/list`, `tools/call`) exposing `ssh_list_hosts`, `ssh_exec`, `ssh_install`, `ssh_read_file`, `ssh_write_file`, and `ssh_edit_file` to wrapped CLI harnesses (`claude`, `codex`, `opencode`, `agy`).
