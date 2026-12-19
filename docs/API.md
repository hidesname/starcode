# Star Code HTTP & WebSocket API Contract

All JSON fields use `camelCase` (matching `crates/star-protocol/src/lib.rs`).
Enum variants use `kebab-case` (`ProviderKind`, `PermissionMode`, `ThreadStatus`, `MessageRole`, `ToolStepStatus`, `ApprovalState`), except `ServerEvent` and `ClientCommand` tagged types which use `snake_case`.

## WebSocket
- `GET /ws` — Upgrades to WebSocket.
  - Immediately sends `{ "type": "hello", "snapshot": BootstrapSnapshot }`.
  - Streams `ServerEvent` JSON objects (`host_telemetry`, `projects_updated`, `providers_updated`, `settings_updated`, `thread_updated`, `thread_deleted`, `message_added`, `text_delta`, `reasoning_delta`, `tool_step_updated`, `approval_updated`, `checkpoint_added`, `run_finished`, `run_error`, `terminal_output`).
  - Accepts `ClientCommand` JSON (`{ "type": "ping" }`, `{ "type": "subscribe_thread", "thread_id": "..." }`, `{ "type": "run_terminal_command", "session_id": "...", "cwd": "...", "command": "..." }`).

## HTTP REST Endpoints
- `GET /api/bootstrap` -> `BootstrapSnapshot` (`{ host, projects, threads, providers, settings }`)
- `GET /api/telemetry` -> `HostTelemetry`
- `GET /api/projects` -> `Project[]`
- `POST /api/projects` body `{ name, path }` -> `Project`
- `DELETE /api/projects/{id}` -> `{ ok: true }`
- `POST /api/projects/{id}/scripts` body `{ name, command }` -> `Project`
- `GET /api/threads` -> `ThreadSummary[]`
- `POST /api/threads` body `{ projectId?, title?, modelSelection?, permissionMode?, createWorktree? }` -> `ThreadDetail`
- `GET /api/threads/{id}` -> `ThreadDetail` (`{ summary, messages, approvals, checkpoints }`)
- `PATCH /api/threads/{id}` body `{ title?, status?, modelSelection?, permissionMode? }` -> `ThreadSummary`
- `DELETE /api/threads/{id}` -> `{ ok: true }`
- `POST /api/threads/{id}/messages` body `{ text, modelSelection?, permissionMode? }` -> `{ userMessage, runId }` (streams reply live via WebSocket!)
- `POST /api/threads/{id}/stop` -> `{ ok: true }`
- `POST /api/threads/{id}/settle` -> `ThreadSummary`
- `POST /api/threads/{id}/checkpoints/{checkpointId}/rollback` -> `{ ok: true }`
- `GET /api/threads/{id}/diff` -> `GitWorkspaceDiff` (`{ branch, isGitRepo, files: [{ path, additions, deletions, status }], unifiedDiff }`)
- `POST /api/approvals/{id}` body `{ approved: boolean }` -> `ApprovalRequest`
- `GET /api/providers` -> `ProviderView[]`
- `POST /api/providers` body `UpsertProviderRequest` -> `ProviderView` (creates or updates ANY custom AI provider / model / CLI harness)
- `DELETE /api/providers/{id}` -> `{ ok: true }`
- `POST /api/providers/{id}/test` -> `{ ok: boolean, detail: string, models?: ModelDescriptor[] }` (probes OpenAI-compatible `/models` or CLI `--version`!)
- `GET /api/settings` -> `AppSettings`
- `PUT /api/settings` body `AppSettings` -> `AppSettings`
- `POST /api/workspace/open-explorer` body `{ path?: string }` -> `{ ok: true }`
- `POST /api/terminal/run` body `{ sessionId, cwd?, command }` -> `{ ok: true }` (streams `terminal_output` events over WS)
