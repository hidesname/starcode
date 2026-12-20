# Star Code

**A fast, open-source, MIT-licensed Rust desktop control plane for AI coding agents.**

Star Code brings **CLI agent harnesses** (Claude Code, OpenAI Codex, OpenCode, Google Antigravity, ACP) and **any custom or local AI API** (OpenAI-compatible endpoints, Anthropic, Google Gemini, OpenRouter, Ollama, LM Studio, vLLM, and 40+ catalog providers) into one calm, native desktop workspace — with built-in Git worktrees, untracked-safe checkpoints, live MCP tool servers, and native SSH server management.

## Download for Windows

> **Windows 10 (1809+) / Windows 11 (x64)** — macOS and Linux support is planned for a future release.

- **[Download Windows Installer (`StarCode-Setup-x64.exe`)](https://github.com/hidesname/starcode/releases/latest)** — recommended; per-user install (no admin required), Start Menu & Desktop shortcuts, and built-in 1-click auto-updates.
- **[Download Portable Bundle (`star-code-windows-x64.zip`)](https://github.com/hidesname/starcode/releases/latest)** — unzip anywhere and run `Star Code.exe`.

---

## What Star Code Is For

Modern AI-assisted development is fragmented across half a dozen terminals, browser tabs, CLI tools, and vendor-locked editors:

- One terminal for Claude Code or Codex, another for local Ollama models, another SSH window for your VPS, and manual `git stash` gymnastics whenever an agent touches the wrong files.
- Most desktop AI shells wrap heavy Electron bundles or tie you to a single model vendor and subscription.

**Star Code** solves this by acting as your local **mission control** for coding agents:

- Run multiple projects and concurrent threads side by side (each optionally isolated in its own Git worktree).
- Switch freely between subscription CLIs, cloud APIs, and local models per thread or per turn without changing tools.
- Inspect every tool call, approve or auto-accept edits and commands, rewind broken edits safely (including untracked files), fork conversations, and manage remote Linux servers directly from chat or the integrated terminal.

---

## Where the Ideas Came From

Star Code is written cleanly from scratch in Rust and vanilla JavaScript under the **MIT License**, combining visual polish with battle-tested agent patterns from across the open-source and commercial coding-agent ecosystem:

### Design & UX Inspiration
- **[T3 Code](https://t3.chat):** Inspired the calm, thread-first multi-project orchestration layout, live working rail, and fast project/thread switching.
- **macOS Settings & Aside:** Inspired the categorized two-pane Settings dialog with colored squircle badges, pill search, and clean disclosure rows.
- **Starsides Visual Language:** A custom pure matte-obsidian palette (`#040404` canvas stepping gently through `#0b0b0b`, `#141414`, and `#1a1a1a` surfaces) that relies on luminance contrast and generous spacing rather than harsh borders or visual noise.

### Engineering & Agent Architecture Inspiration
Every subsystem in Star Code was designed after studying what works in practice across both open-source and commercial coding tools:

- **OpenCode:** Multi-pass Unicode/whitespace fuzzy file editing, line-number prefix stripping, and Managed Tool Output Spilling to disk so huge command logs never flood the context window.
- **OpenAI Codex:** Atomic multi-file `apply_patch` (`*** Begin Patch`) updates and ratio-clamped conversation compaction.
- **Claude Code:** Read-only **Plan Mode** with 1-click approval to execute, progressive-disclosure `SKILL.md` playbooks, and **3-way Rewind** (*Code & conversation*, *Code only*, *Conversation only*).
- **Cline & Roo Code:** Granular permission modes (*Supervised*, *Auto-accept edits*, *Full access*) and live structured task checklists.
- **OpenHands:** O(20) sliding-window stuck-loop detection so autonomous turns recover or stop cleanly instead of burning tokens in circles.
- **Amp:** Clean `/handoff` context transfer into fresh threads and explicit **Workspace Trust** gating before executing repo instructions.
- **Aider & Zed:** Git-first safety discipline and native Rust performance without Electron overhead.

---

## Project Goals & Principles

1. **Zero Vendor Lock-In** — Mix CLI subscriptions, direct API keys, OAuth PKCE/Device Code accounts, and local Ollama/LM Studio/vLLM servers in the same workspace.
2. **Native Rust Speed, Zero Build-Tool Bloat** — Embedded Axum daemon, bundled SQLite (WAL mode), native Windows WebView2 shell (`tao` + `wry`), native Win32 ConPTY terminals, and a zero-bundler ES-module frontend with instant hot-reload.
3. **Safe Autonomy by Default** — Explicit Workspace Trust before loading `AGENTS.md` / `CLAUDE.md` / `.cursor/rules/*.mdc` or project skills; OS Credential Manager vault for API keys & OAuth tokens; Win32 Job Objects to kill orphan process trees on cancel; scratch-index Git checkpoints that never touch your working Git index or stash.
4. **Local + Remote (SSH) + MCP in One Workspace** — First-class pure-Rust SSH (`russh`) tools and interactive remote terminal tabs alongside a live pure-Rust MCP client pool (`stdio` and Streamable HTTP/SSE).
5. **Calm, Focused Craft** — Clean typography, keyboard-first shortcuts (`Ctrl+K`, `Ctrl+\``, `Alt+Left/Right`), privacy-friendly email masking, and rich features that stay out of your way until you need them.

---

## Key Features (`v0.2.0`)

### Multi-Provider Agent Runtime
- **Wrapped CLI Harnesses:** Claude Code, OpenAI Codex, OpenCode, Google Antigravity, and generic ACP stdio agents.
- **Native Rust Agent Loops:** OpenAI-compatible (OpenAI, OpenRouter, Groq, DeepSeek, Ollama, LM Studio, vLLM, custom URLs), Anthropic Messages API, and Google Gemini API with SSE streaming, extended thinking/reasoning, and multimodal **Vision** image support.
- **High-Precision Built-In Tools (18+):**
  - `edit_file` (4-pass fuzzy seek, CRLF/BOM preservation, read-before-edit guard, atomic multi-edits, omission-placeholder blocking, unified diff previews)
  - `apply_patch` (atomic multi-file add/update/move/delete)
  - `grep_search` & `glob` (pure-Rust `.gitignore`-aware search powered by `ignore` + `grep-searcher`)
  - `read_file`, `write_file`, `list_dir`, `run_command` (with Win32 Job Object containment & output spilling), `web_search`, `spawn_subagent`, `load_skill`, `update_todo_list`
  - Built-in SSH tools (`ssh_list_hosts`, `ssh_exec`, `ssh_install`, `ssh_read_file`, `ssh_write_file`, `ssh_edit_file`) — also bridged to CLI harnesses over loopback `/mcp/ssh`

### Workspace Intelligence & Safety
- **Workspace Trust & Project Rules:** Bounded discovery of `AGENTS.md`, `AGENTS.override.md`, `CLAUDE.md`, `CLAUDE.local.md`, `.starcode/rules.md`, and glob-scoped `.cursor/rules/*.mdc` / `.claude/rules/*.md` — strictly blocked until you click **Trust workspace**.
- **Untracked-Safe Checkpoints & 3-Way Rewind:** Captures both tracked and non-ignored untracked files using a scratch Git index (`refs/star-code/checkpoints/<id>`) without mutating your real Git index or stash; rewind *Code & conversation*, *Code only*, or *Conversation only*.
- **Thread Forking, Context Epochs & `/handoff`:** Fork from any assistant message, automatically compact long threads at 80% context window while preserving full scrollback in SQLite, or run `/handoff [goal]` to jump into a fresh thread with a crisp brief.
- **Loop & Stagnation Guard:** Catches repeating errors, identical tool loops, and alternating cycles before they waste tokens.

### Rich Interactive Workspace
- **Smart Composer:** Inline fuzzy `@file` and `$skill` autocomplete, clipboard `Ctrl+V` / drag-drop screenshot attachments, **Plan Mode** read-only toggle with 1-click **Approve & execute**, live **Todo checklist** bar, and **Queued follow-up** messages while streaming.
- **Live External MCP Client Pool:** Connects `stdio` and Streamable HTTP/SSE MCP servers from the **Connectors** Hub, displays live connection status & discovered tools, and automatically defers tools (`mcp_search_tools` / `mcp_call_tool`) when >24 tools are registered.
- **Workspace Hubs:** Dedicated views for **Pull Requests**, **Scheduled Tasks**, **Ideas**, **Skills (`SKILL.md`)**, **Connectors (MCP)**, and **SSH Servers** (with `~/.ssh/config` discovery, TOFU host fingerprints, smart package installation, and interactive SSH terminals).
- **Categorized Settings:** 12 organized sections covering 40+ persisted preferences, deep `/` search, custom backgrounds, glass sidebar, and OS Credential Manager account management.
- **Built-In GitHub Auto-Updater & Minimal Privacy Telemetry:** 1-click SHA-256 verified updates directly from GitHub Releases (`Stable` version tags or `Latest (main)` builds), plus strictly minimal, anonymous, opt-out install telemetry (`DO_NOT_TRACK` honored, with an in-app JSON payload inspector).

---

## Repository Structure

```text
star-code/
├── Cargo.toml                 # Rust 2024 workspace manifest (v0.2.0, MIT)
├── LICENSE                    # MIT License
├── starcode.cmd               # Convenience launcher & build helper (Windows)
├── crates/
│   ├── star-protocol/         # Shared domain & wire contracts (HTTP, WS, settings)
│   ├── star-store/            # Bundled SQLite store (WAL mode, migrations, vault refs)
│   ├── star-workspace/        # Git diffs/worktrees/checkpoints, ConPTY, SSH, rules, files, JobGuard
│   ├── star-providers/        # Native API loops, CLI/ACP wrappers, edit/search/MCP/compaction/auth
│   ├── star-server/           # Embedded Axum HTTP + WebSocket daemon & loopback /mcp/ssh
│   └── star-desktop/          # Native Windows WebView2 shell (tao + wry -> Star Code.exe)
├── web/                       # Zero-bundler vanilla ES-module frontend
│   ├── index.html
│   ├── assets/                # Tabler icon sprites, Starsides mark & official model/provider SVGs
│   ├── styles/                # tokens.css, layout.css, components.css
│   ├── vendor/xterm/          # Bundled xterm.js + fit/web-links addons
│   └── src/
│       ├── app.js             # Entry point, routing, keyboard shortcuts & hot-reload
│       ├── core/              # actions.js, api.js, store.js, util.js, markdown.js
│       ├── lib/               # backgrounds.js, modelLogos.js, projectIcon.js, providerCatalog.js
│       └── components/        # sidebar, topbar, chat, composer, drawers, terminal, hubView, infoCard
│           └── modals/        # modal, settingsModal, authFlowModal, usageModal, ownerModal, addProject, confirmModal
├── services/
│   └── owner-telemetry/       # Optional self-hosted Node.js collector & private analytics dashboard
├── .github/workflows/
│   └── release.yml            # Automated Windows x64 builds (Stable v* tags + rolling main nightly)
├── docs/
│   ├── API.md                 # Complete HTTP REST, WebSocket & /mcp/ssh contract
│   └── ARCHITECTURE.md        # System design, security boundaries & runtime data flows
├── installer/
│   └── starcode.iss           # Inno Setup 6 Windows x64 per-user installer script
└── scripts/
    ├── sync-desktop.ps1       # Compile star-desktop, replace Star Code.exe & launch
    └── build-release.ps1      # Build release binary, portable zip, Windows installer & SHA256SUMS
```

---

## Quick Start

### Prerequisites (Windows)
- [Rust toolchain](https://rustup.rs/) (Cargo + `rustc`)
- Windows 10/11 (WebView2 runtime is built into Windows 11)
- Optional: CLI agents you want to wrap (`claude`, `codex`, `opencode`, `agy`), Git, and `gh` CLI for live PR listing.

### Build & Launch the Desktop App

```powershell
.\starcode.cmd
```

This compiles `star-desktop`, updates `Star Code.exe` in the repository root, and launches the native desktop window. After the first build, you can also double-click `Star Code.exe` directly.

### Development Commands

| Command | What it does |
| --- | --- |
| `.\starcode.cmd` | Build & launch `Star Code.exe` |
| `.\starcode.cmd build-app` | Build & update `Star Code.exe` without launching |
| `.\starcode.cmd watch` | Auto-rebuild & relaunch whenever Rust crates change |
| `.\starcode.cmd release` | Build optimized release `Star Code.exe` |
| `.\scripts\build-release.ps1` | Build release `StarCode-Setup-x64.exe`, `star-code-windows-x64.zip` & `SHA256SUMS.txt` |
| `.\starcode.cmd server` | Run headless HTTP + WebSocket daemon only (`http://127.0.0.1:7410`) |
| `.\starcode.cmd test --workspace` | Run the full Rust unit & integration test suite |

> **Instant frontend hot-reload:** While the desktop app is running, edits under `web/` hot-swap CSS in place with zero flash and automatically reload JS/HTML while preserving your open thread.

---

## Documentation

- [API Contract (`docs/API.md`)](docs/API.md) — HTTP REST endpoints, WebSocket events, and loopback `/mcp/ssh` JSON-RPC protocol.
- [Architecture Guide (`docs/ARCHITECTURE.md`)](docs/ARCHITECTURE.md) — Crate boundaries, security model, Context Epochs, and checkpoint internals.

---

## Roadmap

- **v0.3 — Review & Multi-Agent Depth:** Inline diff review comments, side-by-side split diff viewer, richer subagent orchestration panels, and workspace symbol search.
- **v0.4 — Cross-Platform Parity:** First-class macOS and Linux desktop packaging alongside Windows-first velocity.
- **Ongoing — Open Extensibility:** Community skills templates, custom provider presets, and smoother OAuth/MCP discovery.

---

## License

Star Code is open-source software licensed under the [MIT License](LICENSE).
