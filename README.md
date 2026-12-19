# Star Code

A fast, open-source, Rust-powered native desktop control plane for coding agents—supporting both **wrapped CLI harnesses** (Claude Code, Codex, OpenCode, ACP) and **any custom AI API provider** (OpenAI-compatible custom URLs, OpenRouter, Ollama, LM Studio, Anthropic, Gemini) behind a calm, matte-dark Starsides interface.

## Workspace Architecture

- `crates/star-protocol` — Typed domain & wire contracts (projects, threads, messages, approvals, checkpoints, providers, host telemetry, WebSocket events).
- `crates/star-store` — Embedded SQLite durable store (`rusqlite` bundled, WAL mode) for projects, threads, chat history, approvals, checkpoints, custom providers, and settings.
- `crates/star-providers` — Multi-provider streaming engine (OpenAI-compatible / Anthropic / Gemini native agent loops with tool calls + approval gates, plus wrapped Claude / Codex / OpenCode / ACP CLI harnesses).
- `crates/star-workspace` — Live host telemetry, Git diffs, worktrees, hidden-ref checkpoints & rollback, OS File Explorer integration, and streaming shell terminal runner.
- `crates/star-server` — Embedded Axum HTTP + WebSocket daemon serving the real-time orchestration API, the Starsides frontend (`web/`), and live `web/` change notifications.
- `crates/star-desktop` — Native Windows WebView2 desktop shell (`tao` + `wry` + Windows 11 dark titlebar chrome) embedding `star-server` in-process and compiled to `Star Code.exe`.
- `web/` — Zero-bundler ES-module frontend built with the Starsides design system (`#040404` pure matte black canvas, Tabler icons, flush split `Model | Effort` capsule, `#004dff` Send orb, 2-pane Settings modal).

## Running the Desktop App

```powershell
.\starcode.cmd
```

This compiles `star-desktop`, updates `Star Code.exe` in the repo root, and launches the native desktop window. You can also double-click `Star Code.exe` directly.

### Auto-Updating on Code Changes

- **UI / CSS / JS edits (`web/`):** The running desktop app watches `web/` automatically — CSS changes hot-swap in place with zero flash, and JS/HTML changes reload the window automatically (preserving the active thread).
- **Rust backend/desktop edits (`crates/`):** Run `.\starcode.cmd` (or `.\starcode.cmd sync`) to recompile, update `Star Code.exe`, and relaunch the app—or run `.\starcode.cmd watch` to auto-rebuild and relaunch whenever any Rust file changes.
- **Optimized release build:** `.\starcode.cmd release`
- **Tests:** `.\starcode.cmd test --workspace`
- **Headless server only:** `.\starcode.cmd server`
