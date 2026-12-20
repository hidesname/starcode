// src/components/settingsModal.js — Rich, categorized Starsides settings dialog:
// Deep cross-tab search (`/`), breadcrumb header with per-section Restore defaults,
// General (Notifications, Sidebar, Confirmations), Appearance & Backgrounds,
// Chat, Diffs & Git, Terminal, Keybindings, Providers & Models, Defaults & safety,
// Projects, SSH & remote, Maintenance (Export/Import/Reset), and About.

import {
  state, on, setUI, setConfirmDeleteThread, setAvailableUpdate, providerById, saveJSON,
  EFFORTS, PERMISSION_MODES, PERMISSION_LABEL, ALL_SIDEBAR_NAV_IDS,
} from '../../core/store.js'
import {
  saveSettings, openHub, openExplorer, fileManagerName, deleteProject,
} from '../../core/actions.js'
import { api } from '../../core/api.js'
import { icon, esc, el, openDropdown, openPopover, closePopover, armed, toast } from '../../core/util.js'
import { openModal } from './modal.js'
import { openOwnerPortal } from './ownerModal.js'
import { openAddProject, openEditProject } from './addProject.js'
import { HUB_ITEMS, HUB_ICONS } from '../hubView.js'
import { projectTileHtml, isImageProjectIcon } from '../../lib/projectIcon.js'
import {
  openAuthFlowModal, renderAccountCardHtml, billingMeta,
  emailBlurHtml, maskEmailsHtml, redactEmailsPlain, cleanAccountText, handleEmailBlurClick,
} from './authFlowModal.js'
import { modelLogoHtml, providerLogoHtml } from '../../lib/modelLogos.js'
import { CATALOG_CATEGORIES, OFFICIAL_PROVIDERS } from '../../lib/providerCatalog.js'
import {
  BACKGROUND_PRESETS, BACKGROUND_PLACEMENTS, SIDEBAR_GLASS_MODES, SIDEBAR_GLASS_TONES,
  customBgUrl, applyAppearance, getSidebarGlass, setSidebarGlass,
} from '../../lib/backgrounds.js'

export const PROVIDER_KINDS = [
  { value: 'openai-compatible', label: 'OpenAI-Compatible', sub: 'OpenAI, OpenRouter, Groq, DeepSeek, xAI, Ollama, LM Studio, vLLM, custom URL', http: true, url: 'https://api.openai.com/v1' },
  { value: 'anthropic', label: 'Anthropic', sub: 'Messages API', http: true, url: 'https://api.anthropic.com' },
  { value: 'gemini', label: 'Gemini', sub: 'Google Generative Language API', http: true, url: 'https://generativelanguage.googleapis.com/v1beta' },
  { value: 'claude-cli', label: 'Claude CLI', sub: 'claude -p --output-format stream-json', cli: 'claude' },
  { value: 'codex-cli', label: 'Codex CLI', sub: 'codex exec --json', cli: 'codex' },
  { value: 'opencode-cli', label: 'OpenCode CLI', sub: 'opencode run --format json', cli: 'opencode' },
  { value: 'antigravity-cli', label: 'Antigravity CLI', sub: 'agy --output-format stream-json (Gemini 4 Neon, Carbon, Hydrogen)', cli: 'agy' },
  { value: 'acp-stdio', label: 'ACP Stdio', sub: 'Any Agent Client Protocol agent over stdio', cli: 'npx @zed-industries/claude-code-acp' },
]
const kindInfo = (k) => PROVIDER_KINDS.find((x) => x.value === k) || PROVIDER_KINDS[0]
const isHttp = (k) => !!kindInfo(k).http

const TABS = [
  { id: 'general', label: 'General', icon: 'settings', badge: 'slate', group: '' },
  { id: 'appearance', label: 'Appearance', icon: 'palette', badge: 'indigo', group: '' },
  { id: 'chat', label: 'Chat', icon: 'message', badge: 'blue', group: '' },
  { id: 'diffs', label: 'Diffs & Git', icon: 'file-diff', badge: 'teal', group: '' },
  { id: 'terminal', label: 'Terminal', icon: 'terminal-2', badge: 'graphite', group: '' },
  { id: 'shortcuts', label: 'Keybindings', icon: 'command', badge: 'green', group: '' },
  { id: 'providers', label: 'Providers', icon: 'cpu', badge: 'violet', group: 'Agents' },
  { id: 'agents', label: 'Defaults & safety', icon: 'shield-lock', badge: 'amber', group: 'Agents' },
  { id: 'projects', label: 'Projects', icon: 'folder', badge: 'orange', group: 'Code' },
  { id: 'connections', label: 'SSH & remote', icon: 'server', badge: 'cyan', group: 'Code' },
  { id: 'maintenance', label: 'Maintenance', icon: 'adjustments', badge: 'rose', group: 'App' },
  { id: 'about', label: 'About', icon: 'info-circle', badge: 'sky', group: 'App' },
]

const PROJECT_ORDER_OPTIONS = [
  { value: 'recent', label: 'Last activity', sub: 'Projects with newest threads appear first' },
  { value: 'name', label: 'Name (A–Z)', sub: 'Alphabetical by project name' },
  { value: 'created', label: 'Date added', sub: 'Order in which projects were added' },
]

const SCROLLBACK_OPTIONS = [
  { value: '1000', label: '1,000 lines' },
  { value: '5000', label: '5,000 lines' },
  { value: '10000', label: '10,000 lines' },
  { value: '25000', label: '25,000 lines' },
]

const SSH_TIMEOUT_OPTIONS = [
  { value: '15', label: '15 seconds' },
  { value: '30', label: '30 seconds' },
  { value: '60', label: '60 seconds' },
  { value: '120', label: '2 minutes' },
  { value: '300', label: '5 minutes' },
]

const TAB_DEFAULTS = {
  general: () => ({
    inAppNotifications: true,
    desktopNotifications: false,
    sidebarNavItems: [...ALL_SIDEBAR_NAV_IDS],
    projectOrder: 'recent',
    workingSection: true,
    showSettledSection: true,
    showHostTelemetry: true,
    confirmDeleteThread: true,
    confirmSettleThread: false,
    confirmDeleteProject: true,
    confirmCloseTerminal: false,
  }),
  appearance: () => ({
    chatFontSize: 15,
    compactDensity: false,
    reducedMotion: false,
    blurEmails: true,
    backgroundPreset: 'none',
    backgroundPlacement: 'sidebar-header',
    backgroundOpacity: 85,
  }),
  chat: () => ({
    sendKey: 'enter',
    showContextRing: true,
    expandWorkByDefault: false,
    showMessageMeta: true,
    showTimestamps: true,
  }),
  diffs: () => ({
    autoCheckpoints: true,
    defaultWorktree: false,
    autoOpenDiffOnFinish: false,
    diffWrapLines: false,
  }),
  terminal: () => ({
    terminalDefaultShell: '',
    terminalFontSize: 13,
    terminalCursorStyle: 'bar',
    terminalCursorBlink: true,
    terminalScrollback: 5000,
  }),
  agents: () => ({
    defaultEffort: 'High',
    defaultPermissionMode: 'supervised',
    customInstructions: '',
  }),
  connections: () => ({
    enableSshTools: true,
    sshDefaultTimeoutSecs: 60,
  }),
}

/** Deep searchable index so typing in Settings search finds any preference across all tabs. */
const SETTINGS_INDEX = [
  // General
  { tab: 'general', key: 'desktopNotifications', section: 'Notifications', title: 'Desktop notifications', sub: 'System alerts when a thread finishes, fails, or needs approval while unfocused', keywords: 'alerts os banner system notify' },
  { tab: 'general', key: 'inAppNotifications', section: 'Notifications', title: 'In-app notifications', sub: 'Show a toast when another thread finishes, fails, or needs approval', keywords: 'toast alert notify background thread' },
  { tab: 'general', key: 'sidebarNavItems', section: 'Sidebar', title: 'Navigation entries', sub: 'Choose which workspace hub links appear in the sidebar', keywords: 'prs scheduled ideas skills connectors ssh nav links menu' },
  { tab: 'general', key: 'projectOrder', section: 'Sidebar', title: 'Project order', sub: 'Order of projects in the sidebar and command palette', keywords: 'sort alphabetical recent created' },
  { tab: 'general', key: 'workingSection', section: 'Sidebar', title: 'Working section', sub: 'Surface running and waiting-approval threads at the top of the sidebar', keywords: 'active running inbox fold' },
  { tab: 'general', key: 'showSettledSection', section: 'Sidebar', title: 'Settled section', sub: 'Show the collapsible Settled archive drawer in the sidebar footer', keywords: 'archive settled footer' },
  { tab: 'general', key: 'showHostTelemetry', section: 'Sidebar', title: 'Show host telemetry', sub: 'CPU, memory and disk bars in the top-right info card', keywords: 'cpu ram memory disk info card' },
  { tab: 'general', key: 'confirmSettleThread', section: 'Confirmations', title: 'Archive / settle confirmation', sub: 'Require a second click on the inline settle action', keywords: 'archive settle second click' },
  { tab: 'general', key: 'confirmDeleteThread', section: 'Confirmations', title: 'Delete thread confirmation', sub: 'Ask before permanently deleting a thread and its history', keywords: 'delete remove prompt modal' },
  { tab: 'general', key: 'confirmDeleteProject', section: 'Confirmations', title: 'Remove project confirmation', sub: 'Require a second click before removing a project', keywords: 'delete project confirm' },
  { tab: 'general', key: 'confirmCloseTerminal', section: 'Confirmations', title: 'Terminal close confirmation', sub: 'Ask before closing active terminal tabs with running shells', keywords: 'shell close tab confirm' },
  // Appearance
  { tab: 'appearance', key: 'chatFontSize', section: 'Typography & density', title: 'Chat text size', sub: 'Scale message prose and user prompt typography', keywords: 'font size zoom scale text' },
  { tab: 'appearance', key: 'compactDensity', section: 'Typography & density', title: 'Interface density', sub: 'Switch between comfortable and compact sidebar & chat spacing', keywords: 'compact dense spacing rows' },
  { tab: 'appearance', key: 'reducedMotion', section: 'Typography & density', title: 'Reduced motion', sub: 'Turn off transitions, animations, and shimmer effects', keywords: 'animation accessibility motion' },
  { tab: 'appearance', key: 'blurEmails', section: 'Privacy', title: 'Blur email addresses', sub: 'Mask emails across Providers, Accounts, and Usage until clicked', keywords: 'privacy hide mask email stream' },
  { tab: 'appearance', key: 'sidebarGlass', section: 'Window frame & sidebar glass', title: 'Window frame glass effect', sub: 'Windows Acrylic / Mica frosted translucency and tint opacity', keywords: 'acrylic mica glass blur tint wallpaper window frame sidebar' },
  { tab: 'appearance', key: 'backgroundPreset', section: 'Background', title: 'Workspace background & presets', sub: 'Atmospheric presets, placement, intensity, or custom image upload', keywords: 'wallpaper theme nebula image upload custom' },
  // Chat
  { tab: 'chat', key: 'sendKey', section: 'Composer', title: 'Send shortcut', sub: 'Choose Enter or Ctrl+Enter to submit messages', keywords: 'enter ctrl shift submit newline composer' },
  { tab: 'chat', key: 'showContextRing', section: 'Composer', title: 'Context window meter', sub: 'Display the live token usage ring inside the composer', keywords: 'tokens budget context ring usage' },
  { tab: 'chat', key: 'expandWorkByDefault', section: 'Messages & timeline', title: 'Expand activity log by default', sub: 'Keep completed Worked timelines expanded instead of collapsed', keywords: 'thinking timeline tools work log expand collapse' },
  { tab: 'chat', key: 'showMessageMeta', section: 'Messages & timeline', title: 'Show response metadata', sub: 'Model badge, input/output tokens, speed, and cost under replies', keywords: 'tokens cost speed model footer' },
  { tab: 'chat', key: 'showTimestamps', section: 'Messages & timeline', title: 'Show timestamps', sub: 'Show relative times on sidebar threads and message clock times', keywords: 'time clock date relative' },
  // Diffs & Git
  { tab: 'diffs', key: 'autoCheckpoints', section: 'Checkpoints & worktrees', title: 'Auto-capture Git checkpoints', sub: 'Save a non-intrusive hidden Git checkpoint after every completed turn', keywords: 'rollback snapshot git restore' },
  { tab: 'diffs', key: 'defaultWorktree', section: 'Checkpoints & worktrees', title: 'Default to Git worktree', sub: 'Pre-enable isolated Git worktree creation for new threads', keywords: 'branch worktree isolated git' },
  { tab: 'diffs', key: 'autoOpenDiffOnFinish', section: 'Changes viewer', title: 'Auto-open Changes on finish', sub: 'Open the Changes drawer automatically when a run finishes in a Git repo', keywords: 'diff drawer auto open changes' },
  { tab: 'diffs', key: 'diffWrapLines', section: 'Changes viewer', title: 'Wrap long diff lines', sub: 'Soft-wrap wide lines inside the unified diff viewer', keywords: 'word wrap horizontal scroll diff' },
  // Terminal
  { tab: 'terminal', key: 'terminalDefaultShell', section: 'Shell & appearance', title: 'Default shell', sub: 'Preferred local shell for new terminal tabs', keywords: 'powershell cmd pwsh bash wsl shell' },
  { tab: 'terminal', key: 'terminalFontSize', section: 'Shell & appearance', title: 'Terminal font size', sub: 'Monospace text size inside the integrated terminal', keywords: 'xterm font size mono' },
  { tab: 'terminal', key: 'terminalCursorStyle', section: 'Shell & appearance', title: 'Cursor style', sub: 'Bar, block, or underline cursor in the integrated terminal', keywords: 'cursor bar block underline' },
  { tab: 'terminal', key: 'terminalCursorBlink', section: 'Shell & appearance', title: 'Cursor blink', sub: 'Animate the integrated terminal cursor', keywords: 'blink cursor' },
  { tab: 'terminal', key: 'terminalScrollback', section: 'Shell & appearance', title: 'Scrollback buffer', sub: 'Maximum lines retained in terminal history', keywords: 'history lines buffer scrollback' },
  // Keybindings
  { tab: 'shortcuts', key: 'keybindings', section: 'Keyboard', title: 'Keyboard shortcuts', sub: 'Command palette, terminal toggle, navigation, and settings shortcuts', keywords: 'hotkeys ctrl k keys shortcuts' },
  // Providers
  { tab: 'providers', key: 'providersList', section: 'Providers', title: 'AI Providers & Models', sub: 'Connect subscriptions, OAuth accounts, CLI harnesses, or API keys', keywords: 'claude openai gemini codex antigravity openrouter ollama api key oauth login' },
  // Defaults & safety
  { tab: 'agents', key: 'defaultProviderId', section: 'New thread defaults', title: 'Default provider & model', sub: 'Provider, model, and reasoning effort used for new threads', keywords: 'model provider effort default' },
  { tab: 'agents', key: 'defaultPermissionMode', section: 'Permissions', title: 'Default permission mode', sub: 'Supervised, Auto-accept edits, or Full access for new threads', keywords: 'supervised auto-accept full access safety approval' },
  { tab: 'agents', key: 'customInstructions', section: 'Custom instructions', title: 'Global agent instructions', sub: 'Persistent system instructions applied to every agent turn across providers', keywords: 'system prompt instructions rules persona' },
  // Projects
  { tab: 'projects', key: 'projectsList', section: 'Projects', title: 'Configured projects', sub: 'Manage workspace folders, icons, and quick actions', keywords: 'folders repositories workspace add edit remove' },
  // SSH & remote
  { tab: 'connections', key: 'enableSshTools', section: 'Agent remote access', title: 'Enable SSH tools for agents', sub: 'Allow AI agents to access saved SSH servers via built-in MCP tools', keywords: 'ssh vps mcp remote servers' },
  { tab: 'connections', key: 'sshDefaultTimeoutSecs', section: 'Agent remote access', title: 'Default SSH timeout', sub: 'Maximum execution time for SSH commands when not specified', keywords: 'ssh timeout seconds command' },
  // Maintenance
  { tab: 'maintenance', key: 'updateChannel', section: 'App updates', title: 'GitHub updates & release channel', sub: 'Check for updates and switch between Stable releases and Latest (main) builds', keywords: 'update github release nightly main stable version download install' },
  { tab: 'maintenance', key: 'autoCheckUpdates', section: 'App updates', title: 'Auto-check for updates on launch', sub: 'Check GitHub Releases automatically when Star Code starts', keywords: 'auto update check launch startup' },
  { tab: 'maintenance', key: 'telemetryEnabled', section: 'Privacy telemetry', title: 'Anonymous usage telemetry', sub: 'Minimal non-PII heartbeat (random UUID, version, OS/arch, channel) with payload inspector', keywords: 'telemetry privacy analytics anonymous opt-out do not track payload' },
  { tab: 'maintenance', key: 'exportSettings', section: 'Backup & portability', title: 'Export / Import settings JSON', sub: 'Back up or transfer your Star Code settings across machines', keywords: 'backup json export import' },
  { tab: 'maintenance', key: 'resetAll', section: 'Workspace state', title: 'Reset UI layout or restore all defaults', sub: 'Reset collapsed sidebar groups, drawer sizes, or restore defaults', keywords: 'reset restore clear cache defaults' },
  // About
  { tab: 'about', key: 'aboutInfo', section: 'About', title: 'About Star Code', sub: 'Host details, daemon connection, and workspace counts', keywords: 'version host os daemon' },
]

export function providerStatus(p) {
  if (!p.enabled) return { label: 'Disabled', cls: '' }
  if (p.authState === 'pending') return { label: 'Signing in…', cls: 'info' }
  if (p.authState === 'expired') return { label: 'Expired', cls: 'danger' }
  if (p.authSupported && p.authState === 'signed-out') return { label: 'Sign in required', cls: 'warn' }
  if (p.available) return { label: 'Connected', cls: 'ok' }
  if (!isHttp(p.kind)) return { label: 'CLI not found', cls: 'warn' }
  if (!p.hasApiKey && !/localhost|127\.0\.0\.1|0\.0\.0\.0/.test(p.baseUrl || '')) return { label: 'Not connected', cls: 'warn' }
  return { label: 'Unavailable', cls: 'danger' }
}

function authMeta(kind) {
  if (kind === 'antigravity-cli') {
    return {
      btn: 'Sign in with Google',
      shortBtn: 'Sign in with Google',
      logo: '/assets/models/google.svg',
      invertOnLight: false,
      signedOutTitle: 'Google account not connected',
      signedOutSub: 'Sign in with your Google account to use your Google AI Pro, Ultra, or Workspace subscription.',
      pendingTitle: 'Waiting for Google sign-in…',
      pendingSub: 'Complete sign-in in your browser window — Star Code will connect automatically.',
      signedInTitle: 'Connected to Google',
    }
  }
  if (kind === 'claude-cli') {
    return {
      btn: 'Sign in with Anthropic',
      shortBtn: 'Sign in',
      logo: '/assets/models/claude.svg',
      invertOnLight: false,
      signedOutTitle: 'Anthropic account not connected',
      signedOutSub: 'Sign in with your Claude account to use your Pro or Max subscription.',
      pendingTitle: 'Waiting for Anthropic sign-in…',
      pendingSub: 'Complete sign-in in your browser window — Star Code will connect automatically.',
      signedInTitle: 'Connected to Anthropic',
    }
  }
  if (kind === 'codex-cli') {
    return {
      btn: 'Sign in with OpenAI',
      shortBtn: 'Sign in',
      logo: '/assets/models/openai.svg',
      invertOnLight: true,
      signedOutTitle: 'OpenAI account not connected',
      signedOutSub: 'Sign in with your ChatGPT account to use your OpenAI subscription.',
      pendingTitle: 'Waiting for OpenAI sign-in…',
      pendingSub: 'Complete sign-in in your browser window — Star Code will connect automatically.',
      signedInTitle: 'Connected to OpenAI',
    }
  }
  return null
}

function tabLabel(id) {
  return TABS.find((t) => t.id === id)?.label || 'Settings'
}

export function mountSettings() {
  let modal = null
  let shell = null
  let body = null
  let crumbCur = null
  let restoreBtn = null
  let searchInput = null
  let nav = { stack: [], index: -1 }
  let navFilter = ''
  let editor = null
  let availableShells = [
    { id: 'powershell', label: 'PowerShell' },
    { id: 'cmd', label: 'Command Prompt' },
  ]
  let customInstructionsDraft = null
  let customInstructionsDirty = false
  let pendingHighlightKey = null
  let updateInfo = state.availableUpdate
  let updateBusy = false
  let updateInstalling = false
  let updateError = ''
  let telemetryPreview = null
  let telemetryPreviewOpen = false
  let telemetryEndpointDraft = null
  let aboutVerClicks = 0
  let aboutVerTimer = null
  const authBusy = new Set()
  const prevAuthState = new Map()
  const expandedAccounts = new Set()

  function loadShells() {
    api.terminalShells().then((list) => {
      if (Array.isArray(list) && list.length) {
        availableShells = list
        if (modal && state.ui.settingsTab === 'terminal') renderBody()
      }
    }).catch(() => {})
  }

  function open(tab) {
    if (modal) { go(tab); return }
    navFilter = ''
    customInstructionsDraft = null
    customInstructionsDirty = false
    loadShells()

    shell = el(`<div class="settings">
      <aside class="set-nav">
        <div class="set-nav-head">Settings</div>
        <label class="set-search">
          ${icon('search')}
          <input type="search" placeholder="Search" aria-label="Search settings" autocomplete="off" spellcheck="false" />
          <kbd class="set-search-kbd" aria-hidden="true">/</kbd>
        </label>
        <div class="set-nav-scroll" data-nav></div>
      </aside>
      <section class="set-pane">
        <div class="set-top">
          <div class="capsule" role="group" aria-label="Settings history">
            <button type="button" data-hist="-1" aria-label="Back">${icon('chevron-left')}</button>
            <span class="sep"></span>
            <button type="button" data-hist="1" aria-label="Forward">${icon('chevron-right')}</button>
          </div>
          <div class="set-top-title" data-crumb-cur></div>
          <div class="set-top-right">
            <button type="button" class="btn sm btn-ghost set-restore-btn hidden" data-restore-tab title="Restore default values for this section">${icon('refresh', 'ti-xs')}<span>Reset</span></button>
            <button type="button" class="close-orb" data-close aria-label="Close settings">${icon('x')}</button>
          </div>
        </div>
        <div class="set-body"></div>
      </section>
    </div>`)

    body = shell.querySelector('.set-body')
    crumbCur = shell.querySelector('[data-crumb-cur]')
    restoreBtn = shell.querySelector('[data-restore-tab]')
    searchInput = shell.querySelector('.set-search input')
    nav = { stack: [], index: -1 }

    shell.querySelector('[data-close]').addEventListener('click', () => setUI({ settings: false }))
    shell.querySelectorAll('[data-hist]').forEach((b) => b.addEventListener('click', () => step(Number(b.dataset.hist))))
    restoreBtn.addEventListener('click', () => restoreCurrentTabDefaults())

    searchInput.addEventListener('input', () => {
      navFilter = searchInput.value.trim().toLowerCase()
      renderAll()
    })
    searchInput.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && searchInput.value) {
        e.preventDefault()
        e.stopPropagation()
        searchInput.value = ''
        navFilter = ''
        renderAll()
      } else if (e.key === 'Enter' && navFilter) {
        const firstHit = body.querySelector('[data-search-jump]')
        if (firstHit) { e.preventDefault(); firstHit.click() }
      }
    })

    shell.addEventListener('keydown', (e) => {
      if (e.key === '/' && !e.ctrlKey && !e.metaKey && !e.altKey) {
        const tag = document.activeElement?.tagName
        if (tag !== 'INPUT' && tag !== 'TEXTAREA' && !document.activeElement?.isContentEditable) {
          e.preventDefault()
          searchInput.focus()
          searchInput.select()
        }
      }
    })

    shell.querySelector('[data-nav]').addEventListener('click', (e) => {
      const b = e.target.closest('[data-tab]')
      if (b) {
        if (navFilter) {
          navFilter = ''
          searchInput.value = ''
        }
        go(b.dataset.tab)
      }
    })

    body.addEventListener('click', onBodyClick)
    body.addEventListener('input', onBodyInput)
    body.addEventListener('change', onBodyChange)
    body.addEventListener('dragover', onBodyDragOver)
    body.addEventListener('dragleave', onBodyDragLeave)
    body.addEventListener('drop', onBodyDrop)
    body.addEventListener('submit', (e) => e.preventDefault())

    modal = openModal(shell, {
      label: 'Settings',
      onClose: () => {
        modal = null
        editor = null
        navFilter = ''
        customInstructionsDraft = null
        customInstructionsDirty = false
        if (state.ui.settings) setUI({ settings: false })
      },
    })
    go(tab, false)
  }

  function close() {
    if (modal) modal.close()
  }

  function go(tab, animateBack = false) {
    const t = TABS.some((x) => x.id === tab) ? tab : 'general'
    if (nav.stack[nav.index] !== t) {
      nav.stack = nav.stack.slice(0, nav.index + 1)
      nav.stack.push(t)
      nav.index = nav.stack.length - 1
    }
    state.ui.settingsTab = t
    renderAll(animateBack)
  }

  function step(dir) {
    const next = nav.index + dir
    if (next < 0 || next >= nav.stack.length) return
    nav.index = next
    state.ui.settingsTab = nav.stack[next]
    renderAll(dir < 0)
  }

  function matchingEntries(q) {
    if (!q) return []
    const tokens = q.split(/\s+/).filter(Boolean)
    return SETTINGS_INDEX.filter((item) => {
      const tab = TABS.find((t) => t.id === item.tab)
      const hay = `${item.title} ${item.sub} ${item.section} ${item.keywords || ''} ${tab?.label || ''}`.toLowerCase()
      return tokens.every((tok) => hay.includes(tok))
    })
  }

  function renderAll(back = false) {
    renderNav()
    renderBody(back)
  }

  function renderNav() {
    if (!shell) return
    const box = shell.querySelector('[data-nav]')
    const hits = navFilter ? matchingEntries(navFilter) : []
    const hitCounts = new Map()
    for (const h of hits) hitCounts.set(h.tab, (hitCounts.get(h.tab) || 0) + 1)

    let html = ''
    let group = null
    let rendered = 0
    for (const t of TABS) {
      const labelMatch = !navFilter || t.label.toLowerCase().includes(navFilter) || t.id.includes(navFilter)
      const count = hitCounts.get(t.id) || 0
      if (navFilter && !labelMatch && !count) continue
      if (t.group !== group) {
        group = t.group
        if (group) {
          html += `<div class="set-group-label">${esc(group)}</div>`
        }
      }
      const isActive = !navFilter && state.ui.settingsTab === t.id
      html += `<button type="button" class="set-nav-item${isActive ? ' active' : ''}" data-tab="${t.id}">
        <span class="set-badge ${t.badge || 'slate'}">${icon(t.icon)}</span>
        <span class="truncate grow">${esc(t.label)}</span>
        ${navFilter && count ? `<span class="set-nav-count num">${count}</span>` : ''}
      </button>`
      rendered++
    }
    box.innerHTML = rendered ? html : `<div class="set-group-label">No matches</div>`

    const [b, f] = shell.querySelectorAll('[data-hist]')
    b.disabled = nav.index <= 0
    f.disabled = nav.index >= nav.stack.length - 1
  }

  function renderBody(back = false) {
    if (!shell) return
    const tab = state.ui.settingsTab
    if (navFilter) {
      crumbCur.textContent = 'Search'
      restoreBtn.classList.add('hidden')
      body.dataset.tab = '__search__'
      body.innerHTML = searchResultsHtml(navFilter)
      body.scrollTop = 0
      return
    }

    crumbCur.textContent = tabLabel(tab)
    const canRestore = Object.hasOwn(TAB_DEFAULTS, tab) && !!state.settings
    restoreBtn.classList.toggle('hidden', !canRestore)
    if (restoreBtn.dataset.armed) {
      delete restoreBtn.dataset.armed
      restoreBtn.classList.remove('is-armed')
      restoreBtn.innerHTML = `${icon('refresh', 'ti-xs')}<span>Reset</span>`
    }

    const scroll = body.scrollTop
    const keep = body.dataset.tab === tab
    body.dataset.tab = tab

    if (tab === 'general') body.innerHTML = generalHtml()
    else if (tab === 'appearance') body.innerHTML = appearanceHtml()
    else if (tab === 'chat') body.innerHTML = chatHtml()
    else if (tab === 'diffs') body.innerHTML = diffsHtml()
    else if (tab === 'terminal') body.innerHTML = terminalHtml()
    else if (tab === 'shortcuts') body.innerHTML = shortcutsHtml()
    else if (tab === 'providers') body.innerHTML = providersHtml()
    else if (tab === 'agents') body.innerHTML = agentsHtml()
    else if (tab === 'projects') body.innerHTML = projectsHtml()
    else if (tab === 'connections') body.innerHTML = connectionsHtml()
    else if (tab === 'maintenance') body.innerHTML = maintenanceHtml()
    else body.innerHTML = aboutHtml()

    if (keep) {
      body.scrollTop = scroll
    } else {
      body.scrollTop = 0
      body.classList.remove('back')
      body.style.animation = 'none'
      void body.offsetWidth
      body.style.animation = ''
      body.classList.toggle('back', back)
    }

    if (pendingHighlightKey) {
      const k = pendingHighlightKey
      pendingHighlightKey = null
      requestAnimationFrame(() => {
        const target = body.querySelector(`[data-setting-key="${CSS.escape(k)}"]`)
        if (target) {
          target.scrollIntoView({ block: 'center', behavior: 'smooth' })
          target.classList.remove('is-flash')
          void target.offsetWidth
          target.classList.add('is-flash')
        }
      })
    }
  }

  function restoreCurrentTabDefaults() {
    const tab = state.ui.settingsTab
    const fn = TAB_DEFAULTS[tab]
    if (!fn || !state.settings) return
    if (!armed(restoreBtn, `${icon('refresh', 'ti-xs')}<span>Confirm</span>`)) return
    const patch = fn()
    if (tab === 'appearance') {
      setSidebarGlass({ mode: 'acrylic', tone: 'black', tint: 80 })
    }
    if (tab === 'general') {
      setConfirmDeleteThread(true)
    }
    if (tab === 'agents') {
      customInstructionsDraft = ''
      customInstructionsDirty = false
    }
    saveSettings(patch).then(() => {
      toast(`Restored default ${tabLabel(tab)} settings`, 'ok')
      renderBody()
    })
  }

  // ═════════ Search Results ═════════
  function searchResultsHtml(q) {
    const hits = matchingEntries(q)
    if (!hits.length) {
      return `<div class="set-search-empty">
        ${icon('search')}
        <div class="set-row-title">No settings match “${esc(q)}”</div>
        <div class="set-row-sub">Try searching for notifications, sidebar, worktree, terminal, providers, or privacy.</div>
      </div>`
    }
    const grouped = new Map()
    for (const h of hits) {
      if (!grouped.has(h.tab)) grouped.set(h.tab, [])
      grouped.get(h.tab).push(h)
    }
    let html = `<p class="set-desc" style="margin-top:6px">${hits.length} matching setting${hits.length === 1 ? '' : 's'} — click any item to jump right to it.</p>`
    for (const [tid, items] of grouped) {
      const meta = TABS.find((t) => t.id === tid)
      html += `<h2 class="set-h">${meta ? icon(meta.icon, 'ti-sm') : ''}<span>${esc(meta?.label || tid)}</span></h2>
        <div class="set-card">
          ${items.map((it) => `
            <button type="button" class="set-row set-search-hit" data-search-jump="${esc(it.tab)}" data-jump-key="${esc(it.key)}">
              <div class="grow">
                <div class="set-row-title">${esc(it.title)}<span class="set-hit-sec">${esc(it.section)}</span></div>
                <div class="set-row-sub">${esc(it.sub)}</div>
              </div>
              <span class="set-row-ctl">${icon('chevron-right', 'ti-sm')}</span>
            </button>`).join('')}
        </div>`
    }
    return html
  }

  // ═════════ 1. General ═════════
  function generalHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`

    const visibleNav = Array.isArray(s.sidebarNavItems) ? s.sidebarNavItems : ALL_SIDEBAR_NAV_IDS
    const navOnCount = HUB_ITEMS.filter((it) => visibleNav.includes(it.id)).length
    const orderOpt = PROJECT_ORDER_OPTIONS.find((o) => o.value === s.projectOrder) || PROJECT_ORDER_OPTIONS[0]
    const notifPerm = typeof Notification !== 'undefined' ? Notification.permission : 'unsupported'
    const desktopSub = notifPerm === 'denied'
      ? 'Notifications are blocked by your OS/browser — enable them in system settings first.'
      : 'System alerts when a thread finishes, fails, or needs approval while Star Code is unfocused.'

    const readyProvs = state.providers.filter((p) => p.enabled && p.available).length
    return `
      <div class="set-card">
        <button type="button" class="set-row set-link-row" data-jump-tab="providers">
          <span class="set-row-ic">${icon('cpu')}</span>
          <div class="grow">
            <div class="set-row-title">Providers &amp; Models</div>
            <div class="set-row-sub">${readyProvs} of ${state.providers.length} connected · ${esc(state.host?.hostname || 'Local host')}</div>
          </div>
          <span class="set-row-ctl"><span class="set-link-pill">Manage</span>${icon('chevron-right', 'set-row-chev')}</span>
        </button>
        <button type="button" class="set-row set-link-row" data-jump-tab="about">
          <span class="set-row-ic">${icon('info-circle')}</span>
          <div class="grow"><div class="set-row-title">About</div></div>
          <span class="set-row-ctl">${icon('chevron-right', 'set-row-chev')}</span>
        </button>
        <button type="button" class="set-row set-link-row" data-jump-tab="shortcuts">
          <span class="set-row-ic">${icon('command')}</span>
          <div class="grow"><div class="set-row-title">Keyboard shortcuts</div></div>
          <span class="set-row-ctl">${icon('chevron-right', 'set-row-chev')}</span>
        </button>
        <button type="button" class="set-row set-link-row" data-jump-tab="appearance">
          <span class="set-row-ic">${icon('palette')}</span>
          <div class="grow"><div class="set-row-title">Appearance &amp; backgrounds</div></div>
          <span class="set-row-ctl">${icon('chevron-right', 'set-row-chev')}</span>
        </button>
      </div>

      <h2 class="set-h">Notifications</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="desktopNotifications">
          <div class="grow">
            <div class="set-row-title">Desktop notifications</div>
            <div class="set-row-sub">${esc(desktopSub)}</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.desktopNotifications}" data-g="desktopNotifications" aria-label="Desktop notifications" ${notifPerm === 'unsupported' ? 'disabled' : ''}></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="inAppNotifications">
          <div class="grow">
            <div class="set-row-title">In-app notifications</div>
            <div class="set-row-sub">Show a toast when another thread finishes, fails, or needs approval while Star Code has focus.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.inAppNotifications !== false}" data-g="inAppNotifications" aria-label="In-app notifications"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Sidebar</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="sidebarNavItems">
          <div class="grow">
            <div class="set-row-title">Navigation entries</div>
            <div class="set-row-sub">Choose which workspace links appear in the sidebar. Settings always stays visible.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="sidebarNavItems" aria-haspopup="menu" aria-expanded="false">
              <span class="label">${navOnCount} of ${HUB_ITEMS.length} on</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="set-row" data-setting-key="projectOrder">
          <div class="grow">
            <div class="set-row-title">Project order</div>
            <div class="set-row-sub">Order of projects in the sidebar and command palette.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="projectOrder">
              <span class="label">${esc(orderOpt.label)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="set-row" data-setting-key="workingSection">
          <div class="grow">
            <div class="set-row-title">Working section</div>
            <div class="set-row-sub">Fold running and approval-waiting threads into a Working section at the top of the sidebar.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.workingSection !== false}" data-g="workingSection" aria-label="Working section"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showSettledSection">
          <div class="grow">
            <div class="set-row-title">Settled section</div>
            <div class="set-row-sub">Show the collapsible Settled archive drawer at the bottom of the sidebar.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showSettledSection !== false}" data-g="showSettledSection" aria-label="Settled section"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showHostTelemetry">
          <div class="grow">
            <div class="set-row-title">Show host telemetry</div>
            <div class="set-row-sub">Display live CPU, memory, and disk meters in the top-right workspace info card.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showHostTelemetry !== false}" data-g="showHostTelemetry" aria-label="Show host telemetry"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Confirmations</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="confirmSettleThread">
          <div class="grow">
            <div class="set-row-title">Archive confirmation</div>
            <div class="set-row-sub">Require a second click on the inline settle action before a thread is settled.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.confirmSettleThread}" data-g="confirmSettleThread" aria-label="Archive confirmation"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="confirmDeleteThread">
          <div class="grow">
            <div class="set-row-title">Delete confirmation</div>
            <div class="set-row-sub">Ask before permanently deleting a thread and its chat history.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.confirmDeleteThread !== false}" data-g="confirmDeleteThread" aria-label="Delete confirmation"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="confirmDeleteProject">
          <div class="grow">
            <div class="set-row-title">Remove project confirmation</div>
            <div class="set-row-sub">Require a second click before removing a project from the sidebar.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.confirmDeleteProject !== false}" data-g="confirmDeleteProject" aria-label="Remove project confirmation"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="confirmCloseTerminal">
          <div class="grow">
            <div class="set-row-title">Terminal close confirmation</div>
            <div class="set-row-sub">Ask before closing an active terminal tab and stopping its running shell.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.confirmCloseTerminal}" data-g="confirmCloseTerminal" aria-label="Terminal close confirmation"></button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 2. Appearance & Backgrounds ═════════
  let uploadingBg = false

  function appearanceHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    const activePreset = s.backgroundPreset || 'none'
    const placement = s.backgroundPlacement || 'sidebar-header'
    const opacity = Number.isFinite(s.backgroundOpacity) ? s.backgroundOpacity : 85
    const chatFontSize = Number.isFinite(s.chatFontSize) ? s.chatFontSize : 15
    const customUrl = customBgUrl(s)

    const swatchCard = (id, name, bgStyle, bgSize = '') => {
      const sel = activePreset === id
      const styleAttr = id === 'none'
        ? 'background:#0b0b0b'
        : `background-image:${bgStyle};${bgSize ? `background-size:${bgSize};` : 'background-size:cover;'}background-position:center;`
      return `<button type="button" class="bg-swatch${sel ? ' active' : ''}" data-bg-preset="${esc(id)}" aria-pressed="${sel}">
        <span class="bg-thumb" style="${esc(styleAttr)}">
          <img class="bg-thumb-mark" src="/assets/starsides.svg" alt="" />
          ${sel ? `<span class="bg-check">${icon('check', 'ti-xs')}</span>` : ''}
        </span>
        <span class="bg-name truncate">${esc(name)}</span>
      </button>`
    }

    const customTile = customUrl
      ? swatchCard('custom', 'Custom image', `url('${customUrl}')`, 'cover')
      : ''
    const glass = getSidebarGlass()

    return `
      <h2 class="set-h">Typography &amp; density</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="chatFontSize">
          <div class="grow">
            <div class="set-row-title">Chat text size</div>
            <div class="set-row-sub">Scale conversation prose and prompt bubbles</div>
          </div>
          <div class="set-row-ctl bg-slider-ctl">
            <input type="range" class="bg-slider" data-chat-font min="13" max="18" step="1" value="${chatFontSize}" aria-label="Chat text size" />
            <span class="bg-slider-val num" data-chat-font-val>${chatFontSize}px</span>
          </div>
        </div>
        <div class="set-row" data-setting-key="compactDensity">
          <div class="grow">
            <div class="set-row-title">Interface density</div>
            <div class="set-row-sub">Tighter sidebar rows and chat spacing to fit more on screen</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Interface density">
              <button type="button" data-g="density" data-v="comfortable" aria-pressed="${!s.compactDensity}">Comfortable</button>
              <button type="button" data-g="density" data-v="compact" aria-pressed="${!!s.compactDensity}">Compact</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="reducedMotion">
          <div class="grow">
            <div class="set-row-title">Reduced motion</div>
            <div class="set-row-sub">Turn off transitions, animations, and shimmer</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.reducedMotion}" data-g="reducedMotion" aria-label="Reduced motion"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Privacy</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="blurEmails">
          <div class="grow">
            <div class="set-row-title">Blur email addresses by default</div>
            <div class="set-row-sub">Mask account emails across Providers, Accounts, and Usage — click any email to toggle</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.blurEmails !== false}" data-g="blurEmails" aria-label="Blur email addresses by default"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Window frame &amp; sidebar glass</h2>
      <p class="set-desc">Let your desktop wallpaper softly shine through the outer window frame and sidebar with native Windows frosted glass while keeping the floating workspace crisp.</p>
      <div class="set-card" data-setting-key="sidebarGlass">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Glass effect</div><div class="set-row-sub">Acrylic blurs behind the window frame; Mica tints with your wallpaper</div></div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Window frame glass effect">
              ${SIDEBAR_GLASS_MODES.map((m) => `<button type="button" data-glass-mode="${m.id}" aria-pressed="${glass.mode === m.id}">${esc(m.label)}</button>`).join('')}
            </div>
          </div>
        </div>
        ${glass.mode !== 'solid' ? `
          <div class="set-row">
            <div class="grow"><div class="set-row-title">Glass tint</div><div class="set-row-sub">Smoked black, dark charcoal, or graphite</div></div>
            <div class="set-row-ctl">
              <div class="seg" role="group" aria-label="Window frame glass tint">
                ${SIDEBAR_GLASS_TONES.map((t) => `<button type="button" data-glass-tone="${t.id}" aria-pressed="${glass.tone === t.id}">${esc(t.label)}</button>`).join('')}
              </div>
            </div>
          </div>
          <div class="set-row">
            <div class="grow"><div class="set-row-title">Tint opacity</div><div class="set-row-sub">Lower lets more background through; higher makes it darker</div></div>
            <div class="set-row-ctl bg-slider-ctl">
              <input type="range" class="bg-slider" data-glass-tint min="25" max="94" step="1" value="${glass.tint}" aria-label="Window frame tint opacity" />
              <span class="bg-slider-val num" data-glass-tint-val>${glass.tint}%</span>
            </div>
          </div>` : ''}
      </div>

      <h2 class="set-h">Background</h2>
      <p class="set-desc">Add a subtle atmospheric backdrop to the sidebar header, the full sidebar, or across the whole app—or upload your own image.</p>
      <div class="set-card" data-setting-key="backgroundPreset">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Placement</div><div class="set-row-sub">Where the background appears</div></div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Background placement">
              ${BACKGROUND_PLACEMENTS.map((p) => `<button type="button" data-bg-place="${p.id}" aria-pressed="${placement === p.id}">${esc(p.label)}</button>`).join('')}
            </div>
          </div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Intensity</div><div class="set-row-sub">Keep text crisp over brighter wallpapers</div></div>
          <div class="set-row-ctl bg-slider-ctl">
            <input type="range" class="bg-slider" data-bg-opacity min="15" max="100" step="1" value="${opacity}" aria-label="Background intensity" />
            <span class="bg-slider-val num" data-bg-opacity-val>${opacity}%</span>
          </div>
        </div>
      </div>

      <h2 class="set-h">Upload your own</h2>
      <div class="set-card">
        <div class="bg-upload" data-bg-drop>
          <input type="file" class="sr-only" id="bg-file-input" data-bg-file accept="image/png,image/jpeg,image/webp,image/gif,image/avif" />
          ${customUrl ? `<span class="bg-upload-thumb" style="background-image:url('${esc(customUrl)}')"></span>` : `<span class="bg-upload-icon">${icon('palette')}</span>`}
          <div class="grow">
            <div class="set-row-title">${uploadingBg ? 'Uploading background…' : customUrl ? 'Custom image saved' : 'Drop an image here or browse'}</div>
            <div class="set-row-sub">PNG, JPEG, WebP, GIF, or AVIF up to 16 MB</div>
          </div>
          <div class="set-row-ctl">
            ${customUrl ? `<button type="button" class="btn sm btn-danger" data-bg-remove ${uploadingBg ? 'disabled' : ''}>${icon('trash')}Remove</button>` : ''}
            <label for="bg-file-input" class="btn sm btn-light${uploadingBg ? ' disabled' : ''}">${icon('plus')}${customUrl ? 'Replace' : 'Choose image'}</label>
          </div>
        </div>
      </div>

      <h2 class="set-h">Presets</h2>
      <div class="bg-grid">
        ${customTile}
        ${BACKGROUND_PRESETS.map((p) => swatchCard(p.id, p.name, p.css, p.size || '100% 100%')).join('')}
      </div>`
  }

  async function handleBackgroundUpload(file) {
    if (!file || uploadingBg) return
    if (file.size > 16 * 1024 * 1024) {
      toast('Image must be 16 MB or smaller', 'error')
      return
    }
    uploadingBg = true
    renderBody()
    try {
      const saved = await api.uploadBackground(file)
      if (saved) {
        state.settings = saved
        applyAppearance(saved)
      }
      toast('Custom background applied', 'ok')
    } catch (err) {
      toast(`Upload failed: ${err.message}`, 'error')
    } finally {
      uploadingBg = false
      renderBody()
    }
  }

  // ═════════ 3. Chat ═════════
  function chatHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    const sendKey = s.sendKey === 'mod-enter' ? 'mod-enter' : 'enter'
    return `
      <h2 class="set-h">Composer</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="sendKey">
          <div class="grow">
            <div class="set-row-title">Send message shortcut</div>
            <div class="set-row-sub">${sendKey === 'mod-enter' ? 'Press Ctrl+Enter to send; Enter inserts a new line.' : 'Press Enter to send; Shift+Enter inserts a new line.'}</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Send message shortcut">
              <button type="button" data-g="sendKey" data-v="enter" aria-pressed="${sendKey === 'enter'}">Enter</button>
              <button type="button" data-g="sendKey" data-v="mod-enter" aria-pressed="${sendKey === 'mod-enter'}">Ctrl+Enter</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="showContextRing">
          <div class="grow">
            <div class="set-row-title">Context window meter</div>
            <div class="set-row-sub">Show the live token budget ring and hover breakdown inside the composer bar.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showContextRing !== false}" data-g="showContextRing" aria-label="Context window meter"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Messages &amp; timeline</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="expandWorkByDefault">
          <div class="grow">
            <div class="set-row-title">Expand activity log by default</div>
            <div class="set-row-sub">Keep completed “Worked for …” tool &amp; thinking timelines expanded instead of collapsing.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.expandWorkByDefault}" data-g="expandWorkByDefault" aria-label="Expand activity log by default"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showMessageMeta">
          <div class="grow">
            <div class="set-row-title">Show response metadata</div>
            <div class="set-row-sub">Display model tag, token usage, throughput (tok/s), and estimated cost below replies.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showMessageMeta !== false}" data-g="showMessageMeta" aria-label="Show response metadata"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="showTimestamps">
          <div class="grow">
            <div class="set-row-title">Show timestamps</div>
            <div class="set-row-sub">Display relative times on sidebar thread rows and clock timestamps on messages.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.showTimestamps !== false}" data-g="showTimestamps" aria-label="Show timestamps"></button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 4. Diffs & Git ═════════
  function diffsHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    return `
      <h2 class="set-h">Checkpoints &amp; worktrees</h2>
      <p class="set-desc">Control how Star Code snapshots changes and isolates Git branches across runs.</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="autoCheckpoints">
          <div class="grow">
            <div class="set-row-title">Auto-capture Git checkpoints</div>
            <div class="set-row-sub">Automatically save a hidden Git ref checkpoint after each completed agent turn so you can roll back safely.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.autoCheckpoints !== false}" data-g="autoCheckpoints" aria-label="Auto-capture Git checkpoints"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="defaultWorktree">
          <div class="grow">
            <div class="set-row-title">Default to Git worktree</div>
            <div class="set-row-sub">Pre-select isolated Git worktree creation when starting a new thread (still toggleable per thread).</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.defaultWorktree}" data-g="defaultWorktree" aria-label="Default to Git worktree"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Changes viewer</h2>
      <div class="set-card">
        <div class="set-row" data-setting-key="autoOpenDiffOnFinish">
          <div class="grow">
            <div class="set-row-title">Auto-open Changes on finish</div>
            <div class="set-row-sub">Automatically open the Changes drawer when an agent run finishes in a Git project.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.autoOpenDiffOnFinish}" data-g="autoOpenDiffOnFinish" aria-label="Auto-open Changes on finish"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="diffWrapLines">
          <div class="grow">
            <div class="set-row-title">Wrap long diff lines</div>
            <div class="set-row-sub">Soft-wrap wide lines inside the unified diff viewer instead of horizontal scrolling.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${!!s.diffWrapLines}" data-g="diffWrapLines" aria-label="Wrap long diff lines"></button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 5. Terminal ═════════
  function terminalHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    const shellId = s.terminalDefaultShell || ''
    const shellLabel = shellId
      ? (availableShells.find((x) => x.id === shellId)?.label || shellId)
      : 'Auto (system default)'
    const fontSize = Number.isFinite(s.terminalFontSize) ? s.terminalFontSize : 13
    const cursorStyle = s.terminalCursorStyle || 'bar'
    const scrollback = Number(s.terminalScrollback) || 5000
    const sbLabel = SCROLLBACK_OPTIONS.find((o) => Number(o.value) === scrollback)?.label || `${scrollback.toLocaleString()} lines`

    return `
      <h2 class="set-h">Shell &amp; appearance</h2>
      <p class="set-desc">Applied immediately to all open integrated terminal tabs and new ConPTY / SSH sessions.</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="terminalDefaultShell">
          <div class="grow">
            <div class="set-row-title">Default shell</div>
            <div class="set-row-sub">Preferred shell profile when opening a new local terminal tab.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="terminalDefaultShell">
              <span class="label">${esc(shellLabel)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalFontSize">
          <div class="grow">
            <div class="set-row-title">Font size</div>
            <div class="set-row-sub">Monospace font size inside the integrated terminal.</div>
          </div>
          <div class="set-row-ctl bg-slider-ctl">
            <input type="range" class="bg-slider" data-term-font min="11" max="18" step="1" value="${fontSize}" aria-label="Terminal font size" />
            <span class="bg-slider-val num" data-term-font-val>${fontSize}px</span>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalCursorStyle">
          <div class="grow">
            <div class="set-row-title">Cursor style</div>
            <div class="set-row-sub">Shape of the terminal input cursor.</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Terminal cursor style">
              <button type="button" data-g="terminalCursorStyle" data-v="bar" aria-pressed="${cursorStyle === 'bar'}">Bar</button>
              <button type="button" data-g="terminalCursorStyle" data-v="block" aria-pressed="${cursorStyle === 'block'}">Block</button>
              <button type="button" data-g="terminalCursorStyle" data-v="underline" aria-pressed="${cursorStyle === 'underline'}">Underline</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalCursorBlink">
          <div class="grow">
            <div class="set-row-title">Cursor blink</div>
            <div class="set-row-sub">Animate the active cursor inside terminal tabs.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.terminalCursorBlink !== false}" data-g="terminalCursorBlink" aria-label="Cursor blink"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="terminalScrollback">
          <div class="grow">
            <div class="set-row-title">Scrollback buffer</div>
            <div class="set-row-sub">Maximum lines of output retained per terminal session.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="terminalScrollback">
              <span class="label">${esc(sbLabel)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 6. Keybindings ═════════
  function shortcutsHtml() {
    const modEnter = state.settings?.sendKey === 'mod-enter'
    const groups = [
      {
        title: 'Navigation',
        rows: [
          ['Command palette', ['Ctrl', 'K']],
          ['Focus sidebar search', ['Ctrl', 'Shift', 'F']],
          ['Navigate back', ['Alt', 'Left']],
          ['Navigate forward', ['Alt', 'Right']],
          ['Close popover or dialog', ['Esc']],
        ],
      },
      {
        title: 'Chat & Composer',
        rows: [
          ['Send message', modEnter ? ['Ctrl', 'Enter'] : ['Enter']],
          ['Insert new line', modEnter ? ['Enter'] : ['Shift', 'Enter']],
          ['Rename active thread', ['Double-click title']],
        ],
      },
      {
        title: 'Terminal & Settings',
        rows: [
          ['Toggle integrated terminal', ['Ctrl', '`']],
          ['Clear active terminal', ['Ctrl', 'L']],
          ['Copy terminal selection', ['Ctrl', 'Shift', 'C']],
          ['Focus Settings search', ['/']],
        ],
      },
    ]
    return groups.map((g) => `
      <h2 class="set-h">${esc(g.title)}</h2>
      <div class="set-card" data-setting-key="keybindings">
        ${g.rows.map(([label, keys]) => `
          <div class="set-row" style="min-height:46px">
            <div class="kbd-row grow">
              <span>${esc(label)}</span>
              <span class="kbd-keys">${keys.map((k) => `<span class="kbd-hint">${esc(k)}</span>`).join('')}</span>
            </div>
          </div>`).join('')}
      </div>`).join('')
  }

  // ═════════ 7. Providers & Models ═════════
  function providerTileIcon(kind) {
    if (kind === 'acp-stdio') return 'puzzle'
    if (!isHttp(kind)) return 'terminal-2'
    return kind === 'openai-compatible' ? 'cloud' : 'sparkles'
  }

  function providerSubHtml(p) {
    const accounts = Array.isArray(p.accounts) ? p.accounts : []
    const active = accounts.find((a) => a.active) || accounts[0] || null
    const modelStr = `${p.models.length} model${p.models.length === 1 ? '' : 's'}`

    if (p.enabled && active) {
      const parts = []
      const plan = (active.planLabel || '').trim()
      const email = (active.email || '').trim()
      if (plan) parts.push(esc(plan))
      if (email) {
        parts.push(emailBlurHtml(email))
      } else if (active.username) {
        parts.push(esc(`@${active.username}`))
      } else {
        const cleanName = cleanAccountText(active.displayName)
        if (cleanName && cleanName.toLowerCase() !== plan.toLowerCase() && cleanName.toLowerCase() !== p.name.toLowerCase()) {
          parts.push(maskEmailsHtml(cleanName))
        }
      }
      parts.push(esc(modelStr))
      if (p.quotaPercent != null) parts.push(esc(`${p.quotaPercent}% left`))
      return parts.join('<span class="prov-sep" aria-hidden="true">·</span>')
    }

    const parts = [esc(kindInfo(p.kind).label), esc(modelStr)]
    const detail = cleanAccountText(p.statusDetail)
    if (detail && detail.toLowerCase() !== 'disabled') {
      parts.push(maskEmailsHtml(detail))
    }
    return parts.join('<span class="prov-sep" aria-hidden="true">·</span>')
  }

  function providersHtml() {
    const list = state.providers
    let html = `<h2 class="set-h" data-setting-key="providersList"><span class="grow">Providers</span>
      ${editor && !editor.id ? '' : `<span class="set-h-actions"><button type="button" class="btn sm btn-light" data-p="catalog">${icon('plus')}Add provider</button><button type="button" class="btn sm btn-quiet" data-p="new">${icon('plus')}Add custom provider</button></span>`}</h2>
      <p class="set-desc">Connect your existing AI subscriptions (Google AI Pro/Ultra, Claude Pro/Max, ChatGPT Plus/Pro, OpenRouter OAuth) or API keys. Credentials stay in your OS credential vault; click any blurred email to reveal or hide it.</p>`

    if (editor && !editor.id) html += `<div class="set-card">${editorHtml()}</div>`

    if (!list.length) {
      html += `<div class="set-card"><div class="set-row"><span class="grow set-row-sub" style="white-space:normal">No providers yet. Add one to start chatting.</span></div></div>`
    }
    for (const p of list) {
      const st = providerStatus(p)
      const bill = billingMeta(p.billingSource)
      const editing = editor && editor.id === p.id
      const busy = authBusy.has(p.id)
      const accounts = Array.isArray(p.accounts) ? p.accounts : []
      const hasAccounts = accounts.length > 0
      const activeAcct = accounts.find((a) => a.active) || accounts[0] || null
      const hasMethods = Array.isArray(p.authMethods) && p.authMethods.length > 0
      const acctExpanded = !editing && p.enabled && hasAccounts && expandedAccounts.has(p.id)
      const isExpired = p.enabled && (p.authState === 'expired' || activeAcct?.status === 'expired')

      let quickAuth = ''
      if (!editing && p.enabled && hasMethods) {
        if (p.authState === 'pending') {
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="connect" ${busy ? 'disabled' : ''}>${icon('world')}Continue sign-in</button><button type="button" class="btn sm btn-ghost" data-p="login-cancel" ${busy ? 'disabled' : ''}>Cancel</button>`
        } else if (isExpired) {
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="reconnect" ${busy ? 'disabled' : ''}>${icon('refresh')}Reconnect</button>`
        } else if (!hasAccounts && (p.authState === 'signed-out' || !p.available)) {
          const primaryLabel = p.kind === 'antigravity-cli'
            ? 'Continue with Google'
            : p.kind === 'claude-cli'
              ? 'Continue with Claude'
              : p.kind === 'codex-cli'
                ? 'Continue with ChatGPT'
                : 'Connect'
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="connect" ${busy ? 'disabled' : ''}>${esc(primaryLabel)}</button>`
        } else if (hasAccounts) {
          quickAuth = `<button type="button" class="btn sm btn-ghost prov-acct-toggle${acctExpanded ? ' is-open' : ''}" data-p="acct-toggle" aria-expanded="${acctExpanded}" title="Manage account & session"><span>Account</span>${icon('chevron-down', 'ti-xs')}</button>`
        }
      }

      const expiredBanner = !editing && !acctExpanded && isExpired && activeAcct?.statusDetail
        ? `<div class="prov-inline-alert danger">${icon('alert-triangle', 'ti-xs')}<span>${maskEmailsHtml(activeAcct.statusDetail)}</span></div>`
        : ''
      const accountCard = acctExpanded
        ? renderAccountCardHtml(p, { busyId: busy ? p.id : null })
        : ''

      html += `<div class="set-card prov-card${acctExpanded || editing ? ' is-expanded' : ''}" data-pid="${esc(p.id)}">
        <div class="set-row">
          <span class="prov-tile">${providerLogoHtml(p, providerTileIcon(p.kind), 'brand-logo-lg')}</span>
          <div class="grow min-w-0">
            <div class="set-row-title">
              <span class="truncate">${esc(p.name)}</span>
              <span class="badge ${st.cls}" data-prov-badge>${esc(st.label)}</span>
              ${p.enabled ? `<span class="billing-pill sm ${bill.cls}" title="${esc(bill.desc)}">${esc(bill.label)}</span>` : ''}
            </div>
            <div class="set-row-sub prov-sub-line" data-prov-sub title="${esc(redactEmailsPlain(cleanAccountText(p.statusDetail || '')))}">${providerSubHtml(p)}</div>
          </div>
          <div class="set-row-ctl">
            ${quickAuth}
            <button type="button" class="btn sm btn-ghost" data-p="edit">${editing ? 'Close' : 'Edit'}</button>
            <button type="button" class="switch" role="switch" aria-checked="${p.enabled}" aria-label="Enable ${esc(p.name)}" data-p="toggle"></button>
          </div>
        </div>
        ${expiredBanner}
        ${accountCard}
        ${editing ? editorHtml() : ''}
      </div>`
    }
    return html
  }

  function authPanelHtml(p, kind) {
    const am = authMeta(kind)
    if (!am) return ''
    if (!p) {
      return `<div class="prov-auth" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title">${esc(am.signedOutTitle)}</div>
          <div class="prov-auth-sub">Save this provider first to sign in with your account.</div>
        </div>
      </div>`
    }
    if (!p.authSupported) {
      return `<div class="prov-auth" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title">CLI executable not detected</div>
          <div class="prov-auth-sub">Install or point Command to the CLI binary, then save to enable account sign-in.</div>
        </div>
      </div>`
    }
    const busy = authBusy.has(p.id)
    if (p.authState === 'signed-in') {
      return `<div class="prov-auth ok" data-prov-auth>
        <span class="prov-auth-icon ok">${icon('circle-check')}</span>
        <div class="grow">
          <div class="prov-auth-title">${esc(am.signedInTitle)}</div>
          <div class="prov-auth-sub">${maskEmailsHtml(cleanAccountText(p.authAccount || 'Active CLI subscription session'))}</div>
        </div>
        <div class="prov-auth-actions">
          <button type="button" class="btn sm" data-p="login" ${busy ? 'disabled' : ''}>Switch account</button>
          <button type="button" class="btn sm btn-ghost" data-p="logout" ${busy ? 'disabled' : ''}>Sign out</button>
        </div>
      </div>`
    }
    if (p.authState === 'pending') {
      return `<div class="prov-auth pending" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title shimmer-text">${esc(am.pendingTitle)}</div>
          <div class="prov-auth-sub">${esc(am.pendingSub)}</div>
        </div>
        <div class="prov-auth-actions">
          ${p.authUrl ? `<a class="btn sm btn-light" href="${esc(p.authUrl)}" target="_blank" rel="noopener noreferrer">${icon('world')}Open sign-in page</a>` : ''}
          <button type="button" class="btn sm" data-p="auth-check" ${busy ? 'disabled' : ''} title="Re-check login status">${icon('refresh')}Check</button>
          <button type="button" class="btn sm btn-ghost" data-p="login-cancel" ${busy ? 'disabled' : ''}>Cancel</button>
        </div>
      </div>`
    }
    return `<div class="prov-auth warn" data-prov-auth>
      <img class="brand-logo" src="${am.logo}" alt="" />
      <div class="grow">
        <div class="prov-auth-title">${esc(am.signedOutTitle)}</div>
        <div class="prov-auth-sub">${esc(am.signedOutSub)}</div>
      </div>
      <div class="prov-auth-actions">
        <button type="button" class="btn sm btn-light" data-p="login" ${busy ? 'disabled' : ''}><img class="brand-logo brand-logo-xs${am.invertOnLight ? ' logo-on-light' : ''}" src="${am.logo}" alt="" />${busy ? 'Opening…' : esc(am.btn)}</button>
        <button type="button" class="icon-btn sm" data-p="auth-check" ${busy ? 'disabled' : ''} title="Refresh sign-in status" aria-label="Refresh sign-in status">${icon('refresh')}</button>
      </div>
    </div>`
  }

  function editorFrom(p) {
    if (!p) {
      const k = PROVIDER_KINDS[0]
      return { id: null, kind: k.value, name: '', baseUrl: k.url, apiKey: '', command: '', args: '', models: [], modelsText: '', fetched: null, selected: new Set(), test: null, busy: false, enabled: true }
    }
    return {
      id: p.id, kind: p.kind, name: p.name, baseUrl: p.baseUrl || '', apiKey: '', command: p.command || '', args: (p.args || []).join(' '),
      models: p.models.slice(), modelsText: p.models.map((m) => m.id).join(', '), fetched: null, selected: new Set(), test: null, busy: false,
      hasApiKey: p.hasApiKey, enabled: p.enabled,
    }
  }

  function editorHtml() {
    const e = editor
    const k = kindInfo(e.kind)
    const http = isHttp(e.kind)
    const liveProv = e.id ? providerById(e.id) : null
    const acctBlock = liveProv && liveProv.accounts?.length
      ? renderAccountCardHtml(liveProv, { busyId: authBusy.has(liveProv.id) ? liveProv.id : null })
      : liveProv && liveProv.authMethods?.length
        ? `<div class="prov-auth warn" data-prov-auth>
            ${providerLogoHtml(liveProv, providerTileIcon(liveProv.kind), 'brand-logo')}
            <div class="grow">
              <div class="prov-auth-title">Connect ${esc(liveProv.name)}</div>
              <div class="prov-auth-sub">${esc(liveProv.authLimitation || 'Choose an official sign-in method (subscription, OAuth, device flow, or API key).')}</div>
            </div>
            <div class="prov-auth-actions">
              <button type="button" class="btn sm btn-light" data-p="connect">Connect…</button>
            </div>
          </div>`
        : (!http ? authPanelHtml(liveProv, e.kind) : '')
    return `<form class="prov-form" data-editor autocomplete="off">
      ${acctBlock}
      <div class="form-grid">
        <div class="field">
          <span class="field-label">Kind</span>
          <button type="button" class="dropdown-btn" data-p="kind"><span class="label">${esc(k.label)}</span>${icon('chevron-down')}</button>
        </div>
        <div class="field">
          <label for="pf-name">Name</label>
          <input id="pf-name" class="input" data-f="name" value="${esc(e.name)}" placeholder="${esc(k.label)}" spellcheck="false" />
        </div>
        ${http ? `
        <div class="field span-2">
          <label for="pf-url">Base URL</label>
          <input id="pf-url" class="input mono" data-f="baseUrl" value="${esc(e.baseUrl)}" placeholder="${esc(k.url)}" spellcheck="false" />
          <span class="field-hint">${esc(k.sub)}</span>
        </div>
        <div class="field span-2">
          <label for="pf-key">API key</label>
          <input id="pf-key" class="input mono" type="password" data-f="apiKey" value="${esc(e.apiKey)}" placeholder="${e.hasApiKey ? 'Stored — leave blank to keep the current key' : 'sk-…'}" spellcheck="false" autocomplete="new-password" />
        </div>` : `
        <div class="field">
          <label for="pf-cmd">Command</label>
          <input id="pf-cmd" class="input mono" data-f="command" value="${esc(e.command)}" placeholder="${esc(k.cli || '')}" spellcheck="false" />
        </div>
        <div class="field">
          <label for="pf-args">Arguments</label>
          <input id="pf-args" class="input mono" data-f="args" value="${esc(e.args)}" placeholder="--flag value" spellcheck="false" />
        </div>
        <div class="field span-2"><span class="field-hint">${esc(k.sub)}. Leave the command blank to use the default on your PATH.</span></div>`}
        <div class="field span-2">
          <label for="pf-models">Models</label>
          <input id="pf-models" class="input mono" data-f="modelsText" value="${esc(e.modelsText)}" placeholder="model-a, model-b" spellcheck="false" />
          <span class="field-hint">Comma-separated model ids, or use Test &amp; Fetch Models to discover them.</span>
        </div>
        ${e.fetched ? `<div class="field span-2">
          <span class="field-label">Discovered models · ${e.selected.size} of ${e.fetched.length} selected</span>
          <div class="model-pills">${e.fetched.map((m) => `<button type="button" class="model-pill" data-model="${esc(m.id)}" aria-pressed="${e.selected.has(m.id)}">${modelLogoHtml(m.id, m.label, e, 'brand-logo-xs')}<span>${esc(m.label && m.label !== m.id ? m.label : m.id)}</span></button>`).join('')}</div>
        </div>` : ''}
      </div>
      ${e.test ? `<div class="test-result ${e.test.ok ? 'ok' : 'bad'}">${icon(e.test.ok ? 'circle-check' : 'alert-triangle')}<span>${esc(e.test.detail || (e.test.ok ? 'Connection works' : 'Test failed'))}</span></div>` : ''}
      <div class="prov-form-actions">
        <button type="button" class="btn sm" data-p="test" ${e.busy ? 'disabled' : ''}>${icon('refresh')}${e.busy === 'test' ? 'Testing…' : 'Test &amp; Fetch Models'}</button>
        <span class="grow"></span>
        ${e.id ? `<button type="button" class="btn sm btn-danger" data-p="delete">${icon('trash')}Delete</button>` : ''}
        <button type="button" class="btn sm btn-ghost" data-p="cancel">Cancel</button>
        <button type="button" class="btn sm btn-light" data-p="save" ${e.busy ? 'disabled' : ''}>${icon('device-floppy')}${e.busy === 'save' ? 'Saving…' : 'Save'}</button>
      </div>
    </form>`
  }

  function parseModels(e) {
    const ids = e.modelsText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean)
    const known = new Map([...(e.models || []), ...(e.fetched || [])].map((m) => [m.id, m]))
    const seen = new Set()
    const out = []
    for (const id of ids) {
      if (seen.has(id)) continue
      seen.add(id)
      out.push(known.get(id) || { id, label: id, contextWindow: null, inputCostPerM: null, outputCostPerM: null, effortLevels: [], defaultEffort: null })
    }
    return out
  }

  function upsertBody(e) {
    const http = isHttp(e.kind)
    const k = kindInfo(e.kind)
    return {
      id: e.id || null,
      name: e.name.trim() || k.label,
      kind: e.kind,
      enabled: e.enabled !== false,
      baseUrl: http ? (e.baseUrl.trim() || k.url) : null,
      apiKey: http && e.apiKey.trim() ? e.apiKey.trim() : null,
      command: !http && e.command.trim() ? e.command.trim() : null,
      args: !http && e.args.trim() ? e.args.trim().split(/\s+/) : [],
      models: parseModels(e),
    }
  }

  async function saveEditor({ keepOpen = false } = {}) {
    const e = editor
    e.busy = 'save'
    renderBody()
    try {
      const view = await api.upsertProvider(upsertBody(e))
      if (view) {
        const i = state.providers.findIndex((p) => p.id === view.id)
        if (i >= 0) state.providers[i] = view
        else state.providers.push(view)
        e.id = view.id
        e.hasApiKey = view.hasApiKey
        e.apiKey = ''
        e.models = view.models
      }
      e.busy = false
      if (!keepOpen) { editor = null; toast(`Saved ${view?.name || 'provider'}`, 'ok') }
      renderBody()
      return view
    } catch (err) {
      e.busy = false
      e.test = { ok: false, detail: err.message }
      renderBody()
      return null
    }
  }

  async function testEditor() {
    const e = editor
    const view = await saveEditor({ keepOpen: true })
    if (!view) return
    e.busy = 'test'
    renderBody()
    try {
      const res = await api.testProvider(view.id)
      e.test = { ok: !!res?.ok, detail: res?.detail || '' }
      if (res?.models && res.models.length) {
        e.fetched = res.models
        const current = new Set(parseModels(e).map((m) => m.id))
        e.selected = new Set(current.size ? res.models.filter((m) => current.has(m.id)).map((m) => m.id) : res.models.map((m) => m.id))
        if (!e.selected.size) e.selected = new Set(res.models.map((m) => m.id))
        e.modelsText = [...e.selected].join(', ')
      }
    } catch (err) {
      e.test = { ok: false, detail: err.message }
    }
    e.busy = false
    renderBody()
  }

  async function toggleProvider(p, btn) {
    const next = !p.enabled
    btn.setAttribute('aria-checked', String(next))
    try {
      const view = await api.upsertProvider({
        id: p.id, name: p.name, kind: p.kind, enabled: next, baseUrl: p.baseUrl ?? null, apiKey: null,
        command: p.command ?? null, args: p.args || [], models: p.models,
      })
      if (view) {
        const i = state.providers.findIndex((x) => x.id === view.id)
        if (i >= 0) state.providers[i] = view
      }
      renderBody()
    } catch (err) {
      btn.setAttribute('aria-checked', String(p.enabled))
      toast(`Could not update ${p.name}: ${err.message}`, 'error')
    }
  }

  // ═════════ 8. Defaults & safety (Agents) ═════════
  function agentsHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    const prov = providerById(s.defaultProviderId)
    const model = prov?.models.find((m) => m.id === s.defaultModelId)
    const levels = model?.effortLevels?.length ? model.effortLevels : EFFORTS
    const instrVal = customInstructionsDraft !== null ? customInstructionsDraft : (s.customInstructions || '')

    return `
      <h2 class="set-h">New thread defaults</h2>
      <p class="set-desc">Used for every new thread. You can still switch model, effort, and permissions per thread from the composer.</p>
      <div class="set-card" data-setting-key="defaultProviderId">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Default provider</div><div class="set-row-sub">Where new threads run</div></div>
          <div class="set-row-ctl"><button type="button" class="dropdown-btn" data-g="provider"><span class="label">${esc(prov?.name || s.defaultProviderId || 'Choose provider')}</span>${icon('chevron-down')}</button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Default model</div><div class="set-row-sub">${esc(s.defaultModelId || '')}</div></div>
          <div class="set-row-ctl"><button type="button" class="dropdown-btn" data-g="model"><span class="label">${esc(model?.label || s.defaultModelId || 'Choose model')}</span>${icon('chevron-down')}</button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Default effort</div><div class="set-row-sub">Reasoning budget for supporting models</div></div>
          <div class="set-row-ctl"><div class="seg" role="group" aria-label="Default effort">${levels.map((l) => `<button type="button" data-g="effort" data-v="${esc(l)}" aria-pressed="${s.defaultEffort === l}">${esc(l)}</button>`).join('')}</div></div>
        </div>
      </div>

      <h2 class="set-h">Permissions</h2>
      <p class="set-desc">Supervised asks before every command and edit. Auto-accept applies file edits but still asks for commands. Full access runs everything without asking.</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="defaultPermissionMode">
          <div class="grow"><div class="set-row-title">Default permission mode</div></div>
          <div class="set-row-ctl"><div class="seg" role="group" aria-label="Default permission mode">${PERMISSION_MODES.map((m) => `<button type="button" data-g="perm" data-v="${m}" aria-pressed="${s.defaultPermissionMode === m}">${esc(PERMISSION_LABEL[m])}</button>`).join('')}</div></div>
        </div>
      </div>

      <h2 class="set-h">Custom instructions</h2>
      <p class="set-desc">Persistent preferences appended to every agent turn across native HTTP providers and CLI harnesses.</p>
      <div class="set-card">
        <div class="set-row stack" data-setting-key="customInstructions">
          <textarea class="textarea set-instructions" data-custom-instr rows="4" placeholder="e.g. Prefer concise answers. Run tests after editing Rust files. Never commit secrets." spellcheck="true">${esc(instrVal)}</textarea>
          <div class="set-instr-bar">
            <span class="set-row-sub num" data-instr-count>${instrVal.trim().length} chars${customInstructionsDirty ? ' · Unsaved changes' : ''}</span>
            <span class="grow"></span>
            ${instrVal ? `<button type="button" class="btn sm btn-ghost" data-g="clearInstructions">Clear</button>` : ''}
            <button type="button" class="btn sm btn-light" data-g="saveInstructions" ${customInstructionsDirty ? '' : 'disabled'}>${icon('device-floppy')}Save instructions</button>
          </div>
        </div>
      </div>`
  }

  // ═════════ 9. Projects ═════════
  function projectsHtml() {
    const projects = state.projects || []
    return `
      <h2 class="set-h" data-setting-key="projectsList">
        <span class="grow">Projects</span>
        <span class="set-h-actions">
          <button type="button" class="btn sm btn-light" data-proj="add">${icon('folder-plus')}Add project</button>
        </span>
      </h2>
      <p class="set-desc">Local folders registered in Star Code. Each project tracks its own threads, Git diffs, worktrees, and quick scripts.</p>
      ${projects.length ? `<div class="set-card">
        ${projects.map((p) => {
          const threadsCount = state.threads.filter((t) => t.projectId === p.id && t.status !== 'settled').length
          const scriptsCount = (p.scripts || []).length
          const hasImg = isImageProjectIcon(p.icon)
          return `<div class="set-row" data-proj-id="${esc(p.id)}">
            <span class="proj-tile${hasImg ? ' has-img' : ''}">${projectTileHtml(p)}</span>
            <div class="grow min-w-0">
              <div class="set-row-title">
                <span class="truncate">${esc(p.name)}</span>
                <span class="badge">${threadsCount} thread${threadsCount === 1 ? '' : 's'}</span>
                ${scriptsCount ? `<span class="badge">${scriptsCount} script${scriptsCount === 1 ? '' : 's'}</span>` : ''}
              </div>
              <div class="set-row-sub mono" title="${esc(p.path)}">${esc(p.path)}</div>
            </div>
            <div class="set-row-ctl">
              <button type="button" class="icon-btn sm" data-proj="explorer" title="Open in ${esc(fileManagerName())}" aria-label="Open folder">${icon('folder-open')}</button>
              <button type="button" class="btn sm btn-ghost" data-proj="edit">Edit</button>
              <button type="button" class="icon-btn sm" data-proj="delete" title="Remove project" aria-label="Remove project">${icon('trash')}</button>
            </div>
          </div>`
        }).join('')}
      </div>` : `<div class="set-card"><div class="set-row"><span class="grow set-row-sub" style="white-space:normal">No projects added yet. Click “Add project” to connect a local repository or folder.</span></div></div>`}`
  }

  // ═════════ 10. SSH & remote ═════════
  function connectionsHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    const hosts = state.sshHosts || []
    const timeoutSecs = Number(s.sshDefaultTimeoutSecs) || 60
    const timeoutLbl = SSH_TIMEOUT_OPTIONS.find((o) => Number(o.value) === timeoutSecs)?.label || `${timeoutSecs}s`

    return `
      <h2 class="set-h">Agent remote access</h2>
      <p class="set-desc">Control how AI agents interact with your saved SSH servers through Star Code's built-in loopback MCP server.</p>
      <div class="set-card">
        <div class="set-row" data-setting-key="enableSshTools">
          <div class="grow">
            <div class="set-row-title">Enable SSH tools for agents</div>
            <div class="set-row-sub">Expose saved SSH servers and built-in tools (ssh_exec, ssh_install, file read/write) to native and CLI providers.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${s.enableSshTools !== false}" data-g="enableSshTools" aria-label="Enable SSH tools for agents"></button>
          </div>
        </div>
        <div class="set-row" data-setting-key="sshDefaultTimeoutSecs">
          <div class="grow">
            <div class="set-row-title">Default command timeout</div>
            <div class="set-row-sub">Maximum time a remote SSH command may run when no explicit timeout is passed.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="dropdown-btn sm-dd" data-g="sshDefaultTimeoutSecs">
              <span class="label">${esc(timeoutLbl)}</span>${icon('chevron-down')}
            </button>
          </div>
        </div>
      </div>

      <h2 class="set-h">
        <span class="grow">Saved SSH servers</span>
        <span class="set-h-actions">
          <button type="button" class="btn sm btn-light" data-g="openSshHub">${icon('server')}Open SSH Manager</button>
        </span>
      </h2>
      ${hosts.length ? `<div class="set-card">
        ${hosts.map((h) => `
          <div class="set-row">
            <span class="prov-tile">${icon('server')}</span>
            <div class="grow min-w-0">
              <div class="set-row-title">
                <span class="truncate">${esc(h.name)}</span>
                ${h.lastOs ? `<span class="badge">${esc(h.lastOs)}</span>` : ''}
                ${h.lastPkgManager ? `<span class="badge">${esc(h.lastPkgManager)}</span>` : ''}
              </div>
              <div class="set-row-sub mono">${esc(`${h.username}@${h.host}:${h.port}`)}${h.defaultPath ? ` · ${esc(h.defaultPath)}` : ''}</div>
            </div>
            <div class="set-row-ctl">
              <span class="badge ${h.hostFingerprint ? 'ok' : ''}">${h.hostFingerprint ? 'Verified' : 'Unverified'}</span>
            </div>
          </div>`).join('')}
      </div>` : `<div class="set-card"><div class="set-row"><span class="grow set-row-sub" style="white-space:normal">No SSH servers configured yet. Open SSH Manager to add a VPS or remote host.</span></div></div>`}`
  }

  async function checkUpdatesNow(channelOverride = null) {
    if (updateBusy) return
    updateBusy = true
    updateError = ''
    renderBody()
    try {
      const ch = channelOverride || state.settings?.updateChannel || 'stable'
      const res = await api.checkUpdates(ch)
      updateInfo = res
      setAvailableUpdate(res)
      if (res.updateAvailable) {
        toast(`Update available: ${res.latestVersion || res.latestTag || 'new build'}`, 'info', 4000)
      } else if (!res.note) {
        toast(`Star Code v${res.currentVersion} is up to date`, 'ok', 2800)
      }
    } catch (err) {
      updateError = err.message || 'Could not reach GitHub Releases'
      toast(`Update check failed: ${updateError}`, 'error')
    } finally {
      updateBusy = false
      renderBody()
    }
  }

  async function installUpdateNow() {
    if (updateInstalling) return
    updateInstalling = true
    updateError = ''
    renderBody()
    try {
      const ch = state.settings?.updateChannel || 'stable'
      const res = await api.installUpdate(ch)
      toast(res?.message || 'Update installed — restarting Star Code…', 'ok', 6000)
    } catch (err) {
      updateError = err.message || 'Update installation failed'
      toast(`Install failed: ${updateError}`, 'error', 5000)
    } finally {
      updateInstalling = false
      renderBody()
    }
  }

  async function toggleTelemetryPreview() {
    telemetryPreviewOpen = !telemetryPreviewOpen
    if (telemetryPreviewOpen) {
      try {
        telemetryPreview = await api.telemetryPreview()
      } catch (err) {
        toast(`Could not load telemetry preview: ${err.message}`, 'error')
        telemetryPreviewOpen = false
      }
    }
    renderBody()
  }

  // ═════════ 11. Maintenance ═════════
  function maintenanceHtml() {
    const s = state.settings
    const ready = state.providers.filter((p) => p.enabled && p.available).length
    const openThreads = state.threads.filter((t) => t.status !== 'settled').length
    const settledThreads = state.threads.length - openThreads
    const channel = s?.updateChannel === 'nightly' ? 'nightly' : 'stable'
    const autoCheck = s ? s.autoCheckUpdates !== false : true
    const telemOn = s ? s.telemetryEnabled !== false : true
    const epVal = telemetryEndpointDraft !== null ? telemetryEndpointDraft : (s?.telemetryEndpoint || '')
    const u = updateInfo || state.availableUpdate
    const curVer = u?.currentVersion || '0.2.0'
    const curCommit = u?.currentCommit ? ` (${u.currentCommit.slice(0, 7)})` : ''
    const statusBadge = updateBusy
      ? `<span class="badge info">Checking…</span>`
      : u?.updateAvailable
        ? `<span class="badge info">Update: ${esc(u.latestVersion || u.latestTag || 'available')}</span>`
        : u
          ? `<span class="badge ok">Up to date</span>`
          : `<span class="badge">v${esc(curVer)}</span>`

    return `
      <h2 class="set-h">App updates</h2>
      <p class="set-desc">Update Star Code directly from GitHub Releases whenever a new release or commit is pushed. Packages are SHA-256 verified before replacing your binary.</p>
      <div class="set-card" data-setting-key="updateChannel">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">
              <span>Star Code v${esc(curVer)}${esc(curCommit)}</span>
              ${statusBadge}
            </div>
            <div class="set-row-sub">${
              u?.updateAvailable
                ? `Newer build ready on the ${channel === 'nightly' ? 'Latest (main)' : 'Stable'} channel.`
                : 'Checks GitHub Releases (hidesname/starcode) for newer Windows builds.'
            }</div>
          </div>
          <div class="set-row-ctl">
            ${u?.updateAvailable && u?.canSelfUpdate ? `
              <button type="button" class="btn sm btn-light" data-maint="install-update" ${updateInstalling ? 'disabled' : ''}>${icon('download', 'ti-xs')}${updateInstalling ? 'Installing…' : 'Download & Install'}</button>
            ` : ''}
            <button type="button" class="btn sm btn-quiet" data-maint="check-update" ${updateBusy || updateInstalling ? 'disabled' : ''}>${icon('refresh', 'ti-xs')}${updateBusy ? 'Checking…' : 'Check now'}</button>
          </div>
        </div>
        ${(u?.note || updateError || u?.releaseNotes || u?.releaseUrl) ? `
          <div class="set-row stack upd-detail-row">
            ${updateError ? `<div class="test-result bad">${icon('alert-triangle', 'ti-xs')}<span>${esc(updateError)}</span></div>` : ''}
            ${!updateError && u?.note ? `<div class="set-row-sub">${esc(u.note)}</div>` : ''}
            ${u?.releaseNotes ? `<pre class="upd-notes">${esc(u.releaseNotes.slice(0, 600))}</pre>` : ''}
            ${u?.releaseUrl ? `<div><a class="cat-key-link" href="${esc(u.releaseUrl)}" target="_blank" rel="noopener noreferrer">View on GitHub ${icon('world', 'ti-xs')}</a></div>` : ''}
          </div>` : ''}
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">Update channel</div>
            <div class="set-row-sub">${channel === 'nightly' ? 'Latest (main) updates on every push to GitHub main.' : 'Stable installs tagged GitHub releases (v*).'}</div>
          </div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Update channel">
              <button type="button" data-g="updateChannel" data-v="stable" aria-pressed="${channel === 'stable'}">Stable</button>
              <button type="button" data-g="updateChannel" data-v="nightly" aria-pressed="${channel === 'nightly'}">Latest (main)</button>
            </div>
          </div>
        </div>
        <div class="set-row" data-setting-key="autoCheckUpdates">
          <div class="grow">
            <div class="set-row-title">Auto-check on launch</div>
            <div class="set-row-sub">Silently check GitHub Releases shortly after Star Code starts.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${autoCheck}" data-g="autoCheckUpdates" aria-label="Auto-check on launch"></button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Minimal privacy telemetry</h2>
      <p class="set-desc">Helps measure active installs and version adoption with zero personal data. Respects the <code>DO_NOT_TRACK=1</code> environment variable and can be turned off at any time.</p>
      <div class="set-card" data-setting-key="telemetryEnabled">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">Anonymous usage telemetry</div>
            <div class="set-row-sub">Sends only a random install UUID, app version, OS/arch, and channel (never prompts, emails, paths, or IPs).</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="switch" role="switch" aria-checked="${telemOn}" data-g="telemetryEnabled" aria-label="Anonymous usage telemetry"></button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">Inspect exact telemetry payload</div>
            <div class="set-row-sub">Verify the exact JSON Star Code sends — nothing hidden.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-quiet" data-maint="inspect-telemetry">${telemetryPreviewOpen ? 'Hide payload' : 'Inspect payload'}</button>
          </div>
        </div>
        ${telemetryPreviewOpen && telemetryPreview ? `
          <div class="set-row stack">
            <div class="telem-preview-box">
              <div class="telem-meta-row">
                <span class="badge ${telemetryPreview.enabled ? 'ok' : ''}">${telemetryPreview.doNotTrack ? 'Disabled via DO_NOT_TRACK' : telemetryPreview.enabled ? 'Enabled' : 'Opted out'}</span>
                <span class="secondary">${telemetryPreview.endpointConfigured ? 'Collector endpoint configured' : 'No collector endpoint configured (local-only)'}</span>
              </div>
              <pre class="telem-json">${esc(JSON.stringify(telemetryPreview.payload, null, 2))}</pre>
              <ul class="telem-fields">
                ${(telemetryPreview.fieldsExplanation || []).map((f) => `<li>${esc(f)}</li>`).join('')}
              </ul>
            </div>
          </div>` : ''}
        <div class="set-row stack">
          <div class="set-row-title">Custom telemetry endpoint <span class="secondary" style="font-weight:400;font-size:12px">(optional)</span></div>
          <div class="telem-ep-row">
            <input type="url" class="input mono" data-telem-ep value="${esc(epVal)}" placeholder="Default release endpoint (leave empty unless self-hosting)" spellcheck="false" />
            <button type="button" class="btn sm btn-quiet" data-maint="save-telem-ep">Save</button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Backup &amp; portability</h2>
      <p class="set-desc">Export your Star Code preferences (excluding API keys, OAuth tokens, and SSH credentials) or restore from a JSON backup.</p>
      <div class="set-card" data-setting-key="exportSettings">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">Export settings</div>
            <div class="set-row-sub">Download current preferences and window glass config as JSON.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-quiet" data-maint="export">${icon('download')}Export JSON</button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">Import settings</div>
            <div class="set-row-sub">Apply preferences from a previously exported Star Code settings file.</div>
          </div>
          <div class="set-row-ctl">
            <input type="file" class="sr-only" id="settings-import-file" data-maint-import accept="application/json,.json" />
            <label for="settings-import-file" class="btn sm btn-quiet">${icon('file-plus')}Import JSON</label>
          </div>
        </div>
      </div>

      <h2 class="set-h">Workspace state</h2>
      <div class="set-card" data-setting-key="resetAll">
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">Reset local UI layout</div>
            <div class="set-row-sub">Expand all collapsed project groups and reset saved terminal drawer height and window glass.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-quiet" data-maint="reset-ui">Reset layout</button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow">
            <div class="set-row-title">Restore all default settings</div>
            <div class="set-row-sub">Reset every preference to factory defaults. Your providers, projects, SSH servers, and threads are kept.</div>
          </div>
          <div class="set-row-ctl">
            <button type="button" class="btn sm btn-danger" data-maint="reset-all">${icon('refresh')}Restore all</button>
          </div>
        </div>
      </div>

      <h2 class="set-h">Diagnostics</h2>
      <div class="set-card">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Daemon status</div><div class="set-row-sub">Local Rust server and WebSocket stream</div></div>
          <div class="set-row-ctl">
            <span class="badge ${state.connection === 'online' ? 'ok' : 'warn'}">${state.connection === 'online' ? 'Connected' : state.connection === 'connecting' ? 'Connecting' : 'Offline'}</span>
            <button type="button" class="btn sm btn-ghost" data-maint="reload">${icon('refresh')}Sync</button>
          </div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Local workspace inventory</div><div class="set-row-sub">Stored in SQLite under .star-data</div></div>
          <div class="set-row-ctl">
            <span class="secondary num" style="font-size:12.5px">${state.projects.length} projects · ${openThreads} active / ${settledThreads} settled · ${ready}/${state.providers.length} providers · ${(state.sshHosts || []).length} SSH</span>
          </div>
        </div>
      </div>`
  }

  // ═════════ 12. About ═════════
  function aboutHtml() {
    const h = state.host
    const ready = state.providers.filter((p) => p.enabled && p.available).length
    return `<div class="about-hero" data-setting-key="aboutInfo">
        <img src="/assets/starsides.svg" alt="" />
        <span class="name">Star Code</span>
        <button type="button" class="about-ver-pill mono" data-about-ver>v0.2.0</button>
        <span class="tag">A local-first coding agent workspace. Bring any model API or agent CLI, keep every thread, diff, checkpoint, and SSH host on your machine.</span>
      </div>
      <div class="set-card">
        <div class="set-row"><div class="grow"><div class="set-row-title">Host</div></div><span class="secondary" style="font-size:13px">${esc(h?.hostname || 'Unknown')}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Operating system</div></div><span class="secondary" style="font-size:13px">${esc(h?.os || 'Unknown')}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">File manager</div></div><span class="secondary" style="font-size:13px">${esc(fileManagerName())}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Daemon connection</div></div><span class="badge ${state.connection === 'online' ? 'ok' : 'warn'}">${state.connection === 'online' ? 'Connected' : state.connection === 'connecting' ? 'Connecting' : 'Offline'}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Providers ready</div></div><span class="secondary num" style="font-size:13px">${ready} of ${state.providers.length}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Projects · Threads · SSH</div></div><span class="secondary num" style="font-size:13px">${state.projects.length} · ${state.threads.length} · ${(state.sshHosts || []).length}</span></div>
      </div>`
  }

  // ═════════ Multi-select Navigation Entries Popover ═════════
  function openNavEntriesPopover(anchor) {
    if (!state.settings) return
    const current = new Set(
      Array.isArray(state.settings.sidebarNavItems) ? state.settings.sidebarNavItems : ALL_SIDEBAR_NAV_IDS,
    )
    const box = el(`<div class="nav-picker">
      <div class="nav-picker-head">Sidebar navigation</div>
      <div class="nav-picker-list"></div>
      <div class="nav-picker-foot">
        <button type="button" class="btn sm btn-ghost" data-np-all>Show all</button>
        <button type="button" class="btn sm btn-ghost" data-np-none>Hide all</button>
      </div>
    </div>`)
    const listEl = box.querySelector('.nav-picker-list')

    function paintList() {
      listEl.innerHTML = HUB_ITEMS.map((item) => {
        const on = current.has(item.id)
        return `<button type="button" class="nav-picker-item" data-np-id="${esc(item.id)}" role="menuitemcheckbox" aria-checked="${on}">
          <span class="nav-picker-ic">${HUB_ICONS[item.id]}</span>
          <span class="grow truncate">${esc(item.label)}</span>
          <span class="nav-picker-check${on ? ' on' : ''}">${icon('check', 'ti-xs')}</span>
        </button>`
      }).join('')
    }

    function commit() {
      const ordered = HUB_ITEMS.map((i) => i.id).filter((id) => current.has(id))
      saveSettings({ sidebarNavItems: ordered })
      const lbl = anchor.querySelector('.label')
      if (lbl) lbl.textContent = `${ordered.length} of ${HUB_ITEMS.length} on`
    }

    box.addEventListener('click', (e) => {
      const row = e.target.closest('[data-np-id]')
      if (row) {
        const id = row.dataset.npId
        if (current.has(id)) current.delete(id)
        else current.add(id)
        paintList()
        commit()
        return
      }
      if (e.target.closest('[data-np-all]')) {
        HUB_ITEMS.forEach((i) => current.add(i.id))
        paintList()
        commit()
      } else if (e.target.closest('[data-np-none]')) {
        current.clear()
        paintList()
        commit()
      }
    })

    paintList()
    openPopover(anchor, box, { placement: 'bottom', align: 'end', className: 'popover-nav-picker' })
  }

  // ═════════ Export / Import Maintenance ═════════
  function exportSettingsJson() {
    if (!state.settings) return
    const payload = {
      schema: 'star-code-settings-v1',
      exportedAt: new Date().toISOString(),
      settings: { ...state.settings, customBackgroundVersion: null },
      sidebarGlass: getSidebarGlass(),
    }
    const blob = new Blob([JSON.stringify(payload, null, 2)], { type: 'application/json' })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = `star-code-settings-${new Date().toISOString().slice(0, 10)}.json`
    document.body.appendChild(a)
    a.click()
    a.remove()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
    toast('Settings exported', 'ok')
  }

  async function importSettingsFile(file) {
    if (!file || !state.settings) return
    try {
      const text = await file.text()
      const parsed = JSON.parse(text)
      const incoming = parsed?.settings && typeof parsed.settings === 'object' ? parsed.settings : parsed
      if (!incoming || typeof incoming !== 'object') throw new Error('Invalid settings JSON')
      const allowed = {}
      for (const k of Object.keys(state.settings)) {
        if (k === 'customBackgroundVersion') continue
        if (Object.hasOwn(incoming, k) && incoming[k] !== undefined) allowed[k] = incoming[k]
      }
      if (parsed?.sidebarGlass && typeof parsed.sidebarGlass === 'object') {
        setSidebarGlass(parsed.sidebarGlass)
      }
      await saveSettings(allowed)
      if (typeof allowed.confirmDeleteThread === 'boolean') setConfirmDeleteThread(allowed.confirmDeleteThread)
      toast('Settings imported', 'ok')
      renderBody()
    } catch (err) {
      toast(`Import failed: ${err.message}`, 'error')
    }
  }

  // ═════════ Events ═════════
  function onBodyInput(e) {
    if (e.target.matches('[data-glass-tint]')) {
      const v = Number(e.target.value)
      const valEl = body.querySelector('[data-glass-tint-val]')
      if (valEl) valEl.textContent = `${v}%`
      setSidebarGlass({ tint: v })
      return
    }
    if (e.target.matches('[data-bg-opacity]') && state.settings) {
      const v = Number(e.target.value)
      state.settings.backgroundOpacity = v
      const valEl = body.querySelector('[data-bg-opacity-val]')
      if (valEl) valEl.textContent = `${v}%`
      applyAppearance(state.settings)
      return
    }
    if (e.target.matches('[data-chat-font]') && state.settings) {
      const v = Number(e.target.value)
      state.settings.chatFontSize = v
      const valEl = body.querySelector('[data-chat-font-val]')
      if (valEl) valEl.textContent = `${v}px`
      document.documentElement.style.setProperty('--chat-font-size', `${v}px`)
      return
    }
    if (e.target.matches('[data-term-font]') && state.settings) {
      const v = Number(e.target.value)
      state.settings.terminalFontSize = v
      const valEl = body.querySelector('[data-term-font-val]')
      if (valEl) valEl.textContent = `${v}px`
      return
    }
    if (e.target.matches('[data-custom-instr]')) {
      customInstructionsDraft = e.target.value
      customInstructionsDirty = customInstructionsDraft !== (state.settings?.customInstructions || '')
      const cnt = body.querySelector('[data-instr-count]')
      if (cnt) cnt.textContent = `${customInstructionsDraft.trim().length} chars${customInstructionsDirty ? ' · Unsaved changes' : ''}`
      const saveBtn = body.querySelector('[data-g="saveInstructions"]')
      if (saveBtn) saveBtn.disabled = !customInstructionsDirty
      return
    }
    if (e.target.matches('[data-telem-ep]')) {
      telemetryEndpointDraft = e.target.value
      return
    }
    const f = e.target.dataset.f
    if (f && editor) {
      editor[f] = e.target.value
      if (f === 'modelsText' && editor.fetched) {
        const ids = new Set(editor.modelsText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean))
        editor.selected = new Set(editor.fetched.filter((m) => ids.has(m.id)).map((m) => m.id))
        body.querySelectorAll('[data-model]').forEach((b) => b.setAttribute('aria-pressed', String(editor.selected.has(b.dataset.model))))
      }
    }
  }

  function onBodyChange(e) {
    if (e.target.matches('[data-bg-opacity]')) {
      saveSettings({ backgroundOpacity: Number(e.target.value) })
      return
    }
    if (e.target.matches('[data-chat-font]')) {
      saveSettings({ chatFontSize: Number(e.target.value) })
      return
    }
    if (e.target.matches('[data-term-font]')) {
      saveSettings({ terminalFontSize: Number(e.target.value) })
      return
    }
    if (e.target.matches('[data-bg-file]')) {
      const file = e.target.files?.[0]
      e.target.value = ''
      if (file) handleBackgroundUpload(file)
      return
    }
    if (e.target.matches('[data-maint-import]')) {
      const file = e.target.files?.[0]
      e.target.value = ''
      if (file) importSettingsFile(file)
    }
  }

  function onBodyDragOver(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (!zone) return
    e.preventDefault()
    zone.classList.add('dragover')
  }

  function onBodyDragLeave(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (zone && !zone.contains(e.relatedTarget)) zone.classList.remove('dragover')
  }

  function onBodyDrop(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (!zone) return
    e.preventDefault()
    zone.classList.remove('dragover')
    const file = e.dataTransfer?.files?.[0]
    if (file) handleBackgroundUpload(file)
  }

  function onBodyClick(e) {
    if (handleEmailBlurClick(e)) return

    const jumpTab = e.target.closest('[data-jump-tab]')
    if (jumpTab) {
      go(jumpTab.dataset.jumpTab)
      return
    }

    const jumpBtn = e.target.closest('[data-search-jump]')
    if (jumpBtn) {
      const targetTab = jumpBtn.dataset.searchJump
      pendingHighlightKey = jumpBtn.dataset.jumpKey || null
      navFilter = ''
      if (searchInput) searchInput.value = ''
      go(targetTab)
      return
    }

    const glassMode = e.target.closest('[data-glass-mode]')
    if (glassMode) {
      setSidebarGlass({ mode: glassMode.dataset.glassMode })
      renderBody()
      return
    }
    const glassTone = e.target.closest('[data-glass-tone]')
    if (glassTone) {
      setSidebarGlass({ tone: glassTone.dataset.glassTone })
      renderBody()
      return
    }
    const bgPreset = e.target.closest('[data-bg-preset]')
    if (bgPreset && state.settings) {
      saveSettings({ backgroundPreset: bgPreset.dataset.bgPreset })
      return
    }
    const bgPlace = e.target.closest('[data-bg-place]')
    if (bgPlace && state.settings) {
      saveSettings({ backgroundPlacement: bgPlace.dataset.bgPlace })
      return
    }
    const bgRemove = e.target.closest('[data-bg-remove]')
    if (bgRemove) {
      api.deleteBackground().then((saved) => {
        if (saved) { state.settings = saved; applyAppearance(saved) }
        renderBody()
        toast('Custom background removed', 'ok')
      }).catch((err) => toast(`Could not remove background: ${err.message}`, 'error'))
      return
    }

    const projBtn = e.target.closest('[data-proj]')
    if (projBtn) {
      const act = projBtn.dataset.proj
      const pid = projBtn.closest('[data-proj-id]')?.dataset.projId
      const proj = state.projects.find((x) => x.id === pid)
      if (act === 'add') openAddProject()
      else if (act === 'edit' && proj) openEditProject(proj)
      else if (act === 'explorer' && proj) openExplorer(proj.path)
      else if (act === 'delete' && proj) {
        const needsConfirm = state.settings?.confirmDeleteProject !== false
        if (needsConfirm && !armed(projBtn)) return
        deleteProject(proj.id)
      }
      return
    }

    if (e.target.closest('[data-about-ver]')) {
      aboutVerClicks += 1
      clearTimeout(aboutVerTimer)
      if (aboutVerClicks >= 5) {
        aboutVerClicks = 0
        setUI({ settings: false })
        openOwnerPortal()
      } else {
        aboutVerTimer = setTimeout(() => { aboutVerClicks = 0 }, 2500)
      }
      return
    }

    const maintBtn = e.target.closest('[data-maint]')
    if (maintBtn) {
      const act = maintBtn.dataset.maint
      if (act === 'check-update') checkUpdatesNow()
      else if (act === 'install-update') installUpdateNow()
      else if (act === 'inspect-telemetry') toggleTelemetryPreview()
      else if (act === 'save-telem-ep') {
        const val = (telemetryEndpointDraft !== null ? telemetryEndpointDraft : (state.settings?.telemetryEndpoint || '')).trim()
        if (val && !/^https?:\/\//i.test(val)) {
          toast('Telemetry endpoint must be empty or start with https:// or http://', 'error')
          return
        }
        saveSettings({ telemetryEndpoint: val }).then(() => {
          telemetryEndpointDraft = null
          toast('Telemetry endpoint saved', 'ok')
          if (telemetryPreviewOpen) api.telemetryPreview().then((p) => { telemetryPreview = p; renderBody() }).catch(() => {})
        })
      }
      else if (act === 'export') exportSettingsJson()
      else if (act === 'reset-ui') {
        saveJSON('sc.collapsed', {})
        try { localStorage.removeItem('sc.termHeight') } catch { /* ignore */ }
        setSidebarGlass({ mode: 'acrylic', tone: 'black', tint: 80 })
        setUI({ collapsed: {} })
        toast('Local UI layout reset', 'ok')
      } else if (act === 'reset-all') {
        if (!armed(maintBtn, `${icon('refresh')}Confirm restore`)) return
        const merged = {}
        for (const fn of Object.values(TAB_DEFAULTS)) Object.assign(merged, fn())
        setSidebarGlass({ mode: 'acrylic', tone: 'black', tint: 80 })
        setConfirmDeleteThread(true)
        customInstructionsDraft = ''
        customInstructionsDirty = false
        saveSettings(merged).then(() => {
          toast('All settings restored to defaults', 'ok')
          renderBody()
        })
      } else if (act === 'reload') {
        api.bootstrap().then((snap) => {
          if (snap?.settings) { state.settings = snap.settings; applyAppearance(snap.settings) }
          toast('Synced with local daemon', 'ok')
          renderBody()
        }).catch((err) => toast(`Sync failed: ${err.message}`, 'error'))
      }
      return
    }

    const acctBtn = e.target.closest('[data-acct]')
    if (acctBtn) {
      const act = acctBtn.dataset.acct
      const aid = acctBtn.dataset.aid
      const pid = acctBtn.closest('[data-pid]')?.dataset.pid
      const p = pid ? providerById(pid) : null
      if (p) handleAccountAction(p, act, aid, acctBtn)
      return
    }

    const pBtn = e.target.closest('[data-p]')
    const gBtn = e.target.closest('[data-g]')
    const modelPill = e.target.closest('[data-model]')

    if (modelPill && editor) {
      const id = modelPill.dataset.model
      if (editor.selected.has(id)) editor.selected.delete(id)
      else editor.selected.add(id)
      const typed = editor.modelsText.split(/[,\n]/).map((s) => s.trim()).filter((s) => s && !(editor.fetched || []).some((m) => m.id === s))
      editor.modelsText = [...typed, ...editor.fetched.filter((m) => editor.selected.has(m.id)).map((m) => m.id)].join(', ')
      renderBody()
      return
    }

    if (pBtn) {
      const act = pBtn.dataset.p
      const pid = pBtn.closest('[data-pid]')?.dataset.pid
      const p = pid ? providerById(pid) : null
      if (act === 'catalog') { openProviderCatalog() }
      else if (act === 'new') { editor = editorFrom(null); renderBody(); body.querySelector('#pf-name')?.focus() }
      else if (act === 'acct-toggle' && p) {
        if (expandedAccounts.has(p.id)) expandedAccounts.delete(p.id)
        else expandedAccounts.add(p.id)
        renderBody()
      }
      else if (act === 'edit' && p) { editor = editor && editor.id === p.id ? null : editorFrom(p); renderBody() }
      else if (act === 'toggle' && p) toggleProvider(p, pBtn)
      else if (act === 'cancel') { editor = null; renderBody() }
      else if (act === 'save') saveEditor()
      else if (act === 'test') testEditor()
      else if (act === 'connect' && p) { openAuthFlowModal(p, { mode: 'connect' }) }
      else if (act === 'reconnect' && p) { openAuthFlowModal(p, { mode: 'reconnect' }) }
      else if (act === 'login' && p) { openAuthFlowModal(p, { mode: 'connect' }) }
      else if (act === 'login-cancel' && p) cancelLogin(p)
      else if (act === 'logout' && p) logoutProv(p)
      else if (act === 'auth-check' && p) refreshAuth(p)
      else if (act === 'delete' && editor?.id) {
        if (!armed(pBtn, `${icon('trash')}Confirm delete`)) return
        const id = editor.id
        api.deleteProvider(id).then(() => {
          state.providers = state.providers.filter((x) => x.id !== id)
          editor = null
          renderBody()
          toast('Provider deleted', 'ok')
        }).catch((err) => toast(`Delete failed: ${err.message}`, 'error'))
      } else if (act === 'kind' && editor) {
        openDropdown(pBtn, PROVIDER_KINDS.map((k) => ({ value: k.value, label: k.label, sub: k.sub })), editor.kind, (v) => {
          const prevKind = kindInfo(editor.kind)
          const next = kindInfo(v)
          editor.kind = v
          if (!editor.baseUrl || editor.baseUrl === prevKind.url) editor.baseUrl = next.url || ''
          if (!editor.name || editor.name === prevKind.label) editor.name = ''
          editor.test = null
          renderBody()
        })
      }
      return
    }

    if (gBtn && state.settings) {
      const g = gBtn.dataset.g
      const s = state.settings

      if (g === 'sidebarNavItems') {
        if (gBtn.getAttribute('aria-expanded') === 'true') { closePopover(); return }
        openNavEntriesPopover(gBtn)
      } else if (g === 'projectOrder') {
        openDropdown(gBtn, PROJECT_ORDER_OPTIONS, s.projectOrder || 'recent', (v) => saveSettings({ projectOrder: v }))
      } else if (g === 'terminalDefaultShell') {
        const items = [
          { value: '', label: 'Auto (system default)', sub: 'Uses the first available local shell' },
          ...availableShells.map((sh) => ({ value: sh.id, label: sh.label, sub: sh.id })),
        ]
        openDropdown(gBtn, items, s.terminalDefaultShell || '', (v) => saveSettings({ terminalDefaultShell: v }))
      } else if (g === 'terminalScrollback') {
        openDropdown(gBtn, SCROLLBACK_OPTIONS, String(s.terminalScrollback || 5000), (v) => saveSettings({ terminalScrollback: Number(v) }))
      } else if (g === 'terminalCursorStyle') {
        saveSettings({ terminalCursorStyle: gBtn.dataset.v })
      } else if (g === 'sshDefaultTimeoutSecs') {
        openDropdown(gBtn, SSH_TIMEOUT_OPTIONS, String(s.sshDefaultTimeoutSecs || 60), (v) => saveSettings({ sshDefaultTimeoutSecs: Number(v) }))
      } else if (g === 'openSshHub') {
        setUI({ settings: false })
        openHub('ssh')
      } else if (g === 'density') {
        saveSettings({ compactDensity: gBtn.dataset.v === 'compact' })
      } else if (g === 'sendKey') {
        saveSettings({ sendKey: gBtn.dataset.v })
      } else if (g === 'updateChannel') {
        const nextCh = gBtn.dataset.v === 'nightly' ? 'nightly' : 'stable'
        saveSettings({ updateChannel: nextCh }).then(() => {
          if (telemetryPreviewOpen) api.telemetryPreview().then((p) => { telemetryPreview = p; renderBody() }).catch(() => {})
          checkUpdatesNow(nextCh)
        })
      } else if (g === 'provider') {
        const items = state.providers.map((p) => ({ value: p.id, label: p.name, sub: `${kindInfo(p.kind).label} · ${providerStatus(p).label}`, disabled: !p.enabled }))
        openDropdown(gBtn, items, s.defaultProviderId, (v) => {
          const p = providerById(v)
          const model = p?.models.find((m) => m.id === s.defaultModelId) || p?.models[0]
          saveSettings({ defaultProviderId: v, defaultModelId: model ? model.id : s.defaultModelId })
        }, { empty: 'No providers configured' })
      } else if (g === 'model') {
        const p = providerById(s.defaultProviderId)
        const items = (p?.models || []).map((m) => ({ value: m.id, label: m.label || m.id, sub: m.id }))
        openDropdown(gBtn, items, s.defaultModelId, (v) => saveSettings({ defaultModelId: v }), { empty: 'This provider has no models' })
      } else if (g === 'effort') {
        saveSettings({ defaultEffort: gBtn.dataset.v })
      } else if (g === 'perm') {
        saveSettings({ defaultPermissionMode: gBtn.dataset.v })
      } else if (g === 'saveInstructions') {
        const val = customInstructionsDraft !== null ? customInstructionsDraft : (s.customInstructions || '')
        customInstructionsDirty = false
        saveSettings({ customInstructions: val }).then(() => {
          toast('Custom instructions saved', 'ok')
          renderBody()
        })
      } else if (g === 'clearInstructions') {
        customInstructionsDraft = ''
        customInstructionsDirty = false
        saveSettings({ customInstructions: '' }).then(() => {
          toast('Custom instructions cleared', 'ok')
          renderBody()
        })
      } else if (g === 'desktopNotifications') {
        const next = !s.desktopNotifications
        if (next && typeof Notification !== 'undefined' && Notification.permission === 'default') {
          Notification.requestPermission().then((perm) => {
            if (perm === 'granted') {
              saveSettings({ desktopNotifications: true })
            } else {
              toast('Desktop notification permission was not granted', 'info')
              renderBody()
            }
          }).catch(() => saveSettings({ desktopNotifications: false }))
        } else {
          gBtn.setAttribute('aria-checked', String(next))
          saveSettings({ desktopNotifications: next })
        }
      } else if (g === 'confirmDeleteThread') {
        const next = s.confirmDeleteThread === false
        gBtn.setAttribute('aria-checked', String(next))
        setConfirmDeleteThread(next)
        saveSettings({ confirmDeleteThread: next })
      } else {
        // Generic boolean toggle keys in AppSettings
        const boolDefaults = {
          inAppNotifications: true,
          workingSection: true,
          showSettledSection: true,
          showHostTelemetry: true,
          confirmSettleThread: false,
          confirmDeleteProject: true,
          confirmCloseTerminal: false,
          reducedMotion: false,
          blurEmails: true,
          showContextRing: true,
          expandWorkByDefault: false,
          showMessageMeta: true,
          showTimestamps: true,
          autoCheckpoints: true,
          defaultWorktree: false,
          autoOpenDiffOnFinish: false,
          diffWrapLines: false,
          terminalCursorBlink: true,
          enableSshTools: true,
          autoCheckUpdates: true,
          telemetryEnabled: true,
        }
        if (Object.hasOwn(boolDefaults, g)) {
          const cur = s[g] === undefined ? boolDefaults[g] : !!s[g]
          const next = !cur
          gBtn.setAttribute('aria-checked', String(next))
          saveSettings({ [g]: next }).then(() => {
            if (g === 'telemetryEnabled' && telemetryPreviewOpen) {
              api.telemetryPreview().then((p) => { telemetryPreview = p; renderBody() }).catch(() => {})
            }
          })
        }
      }
    }
  }

  function findExistingCatalogProviders(item) {
    const normUrl = (u) => String(u || '').trim().replace(/\/+$/, '').toLowerCase()
    const itemUrl = normUrl(item.baseUrl)
    const itemName = item.name.toLowerCase()
    return state.providers.filter((p) => {
      if (!isHttp(item.kind)) return p.kind === item.kind
      if (itemUrl && normUrl(p.baseUrl) === itemUrl) return true
      const pname = (p.name || '').toLowerCase()
      return (pname === itemName || pname.startsWith(`${itemName} `)) && p.kind === item.kind
    })
  }

  function nextProviderInstanceName(baseName) {
    const clean = String(baseName || 'Provider').replace(/\s+\d+$/, '').trim()
    const taken = new Set(state.providers.map((p) => (p.name || '').trim().toLowerCase()))
    if (!taken.has(clean.toLowerCase())) return clean
    let n = 2
    while (taken.has(`${clean} ${n}`.toLowerCase())) n += 1
    return `${clean} ${n}`
  }

  function editorFromCatalog(item, existing = null, typedApiKey = '', typedBaseUrl = '') {
    const http = isHttp(item.kind)
    const models = (existing?.models?.length ? existing.models : item.models || []).slice()
    return {
      id: existing?.id || null,
      kind: item.kind,
      name: existing?.name || item.name,
      baseUrl: http ? (typedBaseUrl || existing?.baseUrl || item.baseUrl || '') : '',
      apiKey: typedApiKey || '',
      command: !http ? (existing?.command || item.command || '') : '',
      args: !http ? (existing?.args || []).join(' ') : '',
      models,
      modelsText: models.map((m) => m.id).join(', '),
      fetched: null,
      selected: new Set(),
      test: null,
      busy: false,
      hasApiKey: !!existing?.hasApiKey,
      enabled: true,
    }
  }

  function openProviderCatalog() {
    let query = ''
    let category = 'all'
    let picked = null
    let instanceMode = 'new' // 'new' | 'update'
    let draftKey = ''
    let draftUrl = ''
    let draftName = ''
    let busy = false
    let status = null
    let catModal = null

    const box = el(`<div class="modal modal-catalog"></div>`)

    function matches(item, tokens) {
      if (category !== 'all' && item.category !== category) return false
      if (!tokens.length) return true
      const hay = [
        item.name, item.subtitle, item.aliases, item.slug, item.baseUrl, item.kind,
        ...(item.models || []).flatMap((m) => [m.id, m.label]),
      ].filter(Boolean).join(' ').toLowerCase()
      return tokens.every((t) => hay.includes(t))
    }

    function selectProvider(item) {
      const existingList = findExistingCatalogProviders(item)
      const existing = existingList[0] || null
      picked = item
      instanceMode = 'new'
      draftKey = ''
      draftUrl = existing?.baseUrl || item.baseUrl || ''
      draftName = existingList.length ? nextProviderInstanceName(item.name) : item.name
      busy = false
      status = null
      renderCatalog()
      requestAnimationFrame(() => {
        const inp = box.querySelector('[data-cat-key], [data-cat-name], [data-cat-url], [data-cat-connect]')
        inp?.focus({ preventScroll: true })
      })
    }

    async function addAndOpenAuthFlow(item) {
      if (!item || busy) return
      const existingList = findExistingCatalogProviders(item)
      const targetExisting = instanceMode === 'update' ? (existingList[0] || null) : null
      const http = isHttp(item.kind)
      busy = true
      status = null
      renderCatalog()
      try {
        const saved = targetExisting || await api.upsertProvider({
          id: null,
          name: draftName.trim() || nextProviderInstanceName(item.name),
          kind: item.kind,
          enabled: true,
          baseUrl: http ? (draftUrl.trim() || item.baseUrl) : null,
          apiKey: null,
          command: !http ? (item.command || null) : null,
          args: !http ? (item.args || []) : [],
          models: item.models || [],
        })
        if (saved) {
          const i = state.providers.findIndex((p) => p.id === saved.id)
          if (i >= 0) state.providers[i] = saved
          else state.providers.push(saved)
        }
        busy = false
        catModal?.close()
        renderBody()
        if (saved) {
          openAuthFlowModal(saved, { mode: 'connect' })
        }
      } catch (err) {
        busy = false
        status = { ok: false, detail: err.message || 'Could not add provider' }
        renderCatalog()
      }
    }

    async function connectPicked({ testAfter = true } = {}) {
      if (!picked || busy) return
      const item = picked
      const existingList = findExistingCatalogProviders(item)
      const existing = instanceMode === 'update' ? (existingList[0] || null) : null
      const http = isHttp(item.kind)
      const needsKey = http && !item.local
      if (needsKey && !draftKey.trim() && !existing?.hasApiKey) {
        status = { ok: false, detail: `Enter your ${item.name} API key to connect, or choose Sign in with Account.` }
        renderCatalog()
        box.querySelector('[data-cat-key]')?.focus()
        return
      }
      busy = true
      status = null
      renderCatalog()
      try {
        const saved = await api.upsertProvider({
          id: existing?.id || null,
          name: draftName.trim() || (existing ? existing.name : nextProviderInstanceName(item.name)),
          kind: item.kind,
          enabled: true,
          baseUrl: http ? (draftUrl.trim() || item.baseUrl) : null,
          apiKey: http && draftKey.trim() ? draftKey.trim() : null,
          command: !http ? (existing?.command || item.command || null) : null,
          args: !http ? (existing?.args || item.args || []) : [],
          models: existing?.models?.length ? existing.models : (item.models || []),
        })
        if (saved) {
          const i = state.providers.findIndex((p) => p.id === saved.id)
          if (i >= 0) state.providers[i] = saved
          else state.providers.push(saved)
        }
        if (testAfter && http && saved) {
          const res = await api.testProvider(saved.id)
          if (!res?.ok) {
            busy = false
            status = { ok: false, detail: res?.detail || 'Connection test failed — check your API key or base URL.' }
            renderCatalog()
            return
          }
          if (res.models && res.models.length && (!saved.models.length || item.local)) {
            const updated = await api.upsertProvider({
              id: saved.id,
              name: saved.name,
              kind: saved.kind,
              enabled: true,
              baseUrl: saved.baseUrl,
              apiKey: null,
              command: null,
              args: [],
              models: res.models,
            })
            if (updated) {
              const i = state.providers.findIndex((p) => p.id === updated.id)
              if (i >= 0) state.providers[i] = updated
            }
          }
          const count = res.models?.length || saved.models.length
          toast(`Connected ${saved.name}${count ? ` · ${count} model${count === 1 ? '' : 's'} ready` : ''}`, 'ok')
        } else if (saved) {
          toast(`Added ${saved.name}`, 'ok')
        }
        busy = false
        catModal?.close()
        renderBody()
        if (!http && saved && saved.authMethods?.length) {
          openAuthFlowModal(saved, { mode: 'connect' })
        }
      } catch (err) {
        busy = false
        status = { ok: false, detail: err.message || 'Could not connect provider' }
        renderCatalog()
      }
    }

    function renderGrid(gridEl) {
      const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
      const list = OFFICIAL_PROVIDERS.filter((item) => matches(item, tokens))
      if (!list.length) {
        gridEl.innerHTML = `<div class="cat-empty">
          <span>No official providers match "${esc(query.trim())}"</span>
          <div class="cat-empty-actions">
            <button type="button" class="btn sm btn-ghost" data-cat-reset>Clear search</button>
            <button type="button" class="btn sm btn-light" data-cat-custom>${icon('plus')}Add custom provider</button>
          </div>
        </div>`
        return
      }
      gridEl.innerHTML = list.map((item) => {
        const existingList = findExistingCatalogProviders(item)
        const count = existingList.length
        return `<button type="button" class="cat-card${count ? ' is-added' : ''}" data-cat-pick="${esc(item.slug)}">
          <span class="cat-logo"><img class="brand-logo brand-logo-lg" src="/assets/models/${esc(item.logo)}.svg" alt="" loading="lazy" decoding="async" /></span>
          <span class="cat-info">
            <span class="cat-name-row">
              <span class="cat-name truncate">${esc(item.name)}</span>
              ${count ? `<span class="badge ok">${count > 1 ? `${count} added` : 'Added'}</span>` : `<span class="cat-tag">${esc(item.badge)}</span>`}
            </span>
            <span class="cat-sub truncate">${esc(item.subtitle)}</span>
          </span>
          ${icon('chevron-right', 'cat-chev')}
        </button>`
      }).join('')
    }

    function renderCatalog() {
      if (!picked) {
        const counts = { all: OFFICIAL_PROVIDERS.length }
        for (const item of OFFICIAL_PROVIDERS) counts[item.category] = (counts[item.category] || 0) + 1

        box.innerHTML = `
          <div class="modal-head cat-head">
            <div>
              <h2 class="modal-title">Add a provider</h2>
              <p class="cat-head-sub">Connect an official AI lab, fast router, coding CLI, or local runtime.</p>
            </div>
            <button type="button" class="close-orb" data-cat-close aria-label="Close">${icon('x')}</button>
          </div>
          <div class="cat-toolbar">
            <label class="cat-search">
              ${icon('search')}
              <input type="search" data-cat-search placeholder="Search ChatGPT, Claude, Gemini, Grok, DeepSeek, Ollama…" value="${esc(query)}" autocomplete="off" spellcheck="false" autofocus />
              <button type="button" class="picker-clear${query ? '' : ' hidden'}" data-cat-clear aria-label="Clear search">${icon('x')}</button>
            </label>
            <div class="cat-tabs" role="tablist" aria-label="Provider categories">
              ${CATALOG_CATEGORIES.map((c) => `
                <button type="button" class="hub-pill${category === c.id ? ' active' : ''}" role="tab" aria-selected="${category === c.id}" data-cat-tab="${esc(c.id)}">${esc(c.label)} <span class="cat-tab-n">${counts[c.id] || 0}</span></button>
              `).join('')}
            </div>
          </div>
          <div class="cat-grid" data-cat-grid></div>
          <div class="cat-foot">
            <span class="cat-foot-hint">Using a private proxy or self-hosted endpoint?</span>
            <button type="button" class="btn sm btn-ghost" data-cat-custom>${icon('plus')}Add custom provider</button>
          </div>`
        renderGrid(box.querySelector('[data-cat-grid]'))
        return
      }

      const item = picked
      const existingList = findExistingCatalogProviders(item)
      const firstExisting = existingList[0] || null
      const existing = instanceMode === 'update' ? firstExisting : null
      const http = isHttp(item.kind)
      const needsKey = http && !item.local
      const previewModels = (item.models || []).slice(0, 6)

      box.innerHTML = `
        <div class="modal-head cat-head">
          <div class="cat-connect-head">
            <button type="button" class="icon-btn sm" data-cat-back title="Back to all providers" aria-label="Back">${icon('arrow-left')}</button>
            <span class="cat-logo"><img class="brand-logo brand-logo-lg" src="/assets/models/${esc(item.logo)}.svg" alt="" /></span>
            <div class="min-w-0">
              <h2 class="modal-title">${esc(item.name)}</h2>
              <p class="cat-head-sub">${esc(item.subtitle)}</p>
            </div>
          </div>
          <button type="button" class="close-orb" data-cat-close aria-label="Close">${icon('x')}</button>
        </div>
        <form class="cat-connect-body" data-cat-form autocomplete="off">
          ${firstExisting ? `
            <div class="cat-note" style="justify-content:space-between;flex-wrap:wrap">
              <span>${existingList.length} ${esc(item.name)} instance${existingList.length === 1 ? '' : 's'} configured</span>
              <div class="seg" role="group" aria-label="Instance mode">
                <button type="button" data-cat-mode="new" aria-pressed="${instanceMode === 'new'}">Add new account</button>
                <button type="button" data-cat-mode="update" aria-pressed="${instanceMode === 'update'}">Update ${esc(firstExisting.name)}</button>
              </div>
            </div>` : ''}
          ${item.supportsAccountAuth || item.slug === 'github-models' ? `
            <div class="cat-oauth-banner">
              <div class="grow">
                <div class="cat-cli-title">Sign in with your ${instanceMode === 'new' && firstExisting ? 'additional ' : 'existing '}${esc(item.name)} account</div>
                <p class="cat-cli-sub">${!http && instanceMode === 'new' && firstExisting ? 'Creates an isolated sign-in profile so this account has its own independent login and quota.' : 'Choose between subscription / OAuth sign-in or API key authentication with full live verification.'}</p>
              </div>
              <button type="button" class="btn sm btn-light" data-cat-oauth ${busy ? 'disabled' : ''}>Choose auth method</button>
            </div>
          ` : ''}
          ${needsKey ? `
            <div class="field">
              <div class="cat-label-row">
                <label for="cat-key">API key</label>
                ${item.keyUrl ? `<a class="cat-key-link" href="${esc(item.keyUrl)}" target="_blank" rel="noopener noreferrer">Get API key ${icon('world', 'ti-xs')}</a>` : ''}
              </div>
              <input id="cat-key" class="input mono" type="password" data-cat-key value="${esc(draftKey)}" placeholder="${existing?.hasApiKey ? 'Stored — leave blank to keep current key' : esc(item.keyPlaceholder || 'sk-…')}" autocomplete="new-password" spellcheck="false" />
            </div>
          ` : ''}
          ${http ? `
            <div class="cat-two-col">
              <div class="field">
                <label for="cat-name">Display name</label>
                <input id="cat-name" class="input" data-cat-name value="${esc(draftName)}" placeholder="${esc(item.name)}" spellcheck="false" />
              </div>
              <div class="field">
                <label for="cat-url">Endpoint URL</label>
                <input id="cat-url" class="input mono" data-cat-url value="${esc(draftUrl)}" placeholder="${esc(item.baseUrl || '')}" spellcheck="false" />
              </div>
            </div>
          ` : `
            <div class="field">
              <label for="cat-name">Account / Display name</label>
              <input id="cat-name" class="input" data-cat-name value="${esc(draftName)}" placeholder="${esc(nextProviderInstanceName(item.name))}" spellcheck="false" />
            </div>
            <div class="cat-cli-box">
              <div class="cat-cli-title">Uses your local <code class="mono">${esc(item.command || item.kind)}</code> CLI</div>
              <p class="cat-cli-sub">${firstExisting && instanceMode === 'new'
                ? 'This new instance gets its own isolated CLI login folder so you can sign into a separate account with separate quotas alongside your existing one.'
                : `After adding, Star Code connects to your installed CLI${authMeta(item.kind) ? ' and lets you sign in with your account subscription in one click' : ''}.`}</p>
            </div>
          `}
          ${previewModels.length ? `
            <div class="field">
              <span class="field-label">Included flagship models</span>
              <div class="cat-model-chips">
                ${previewModels.map((m) => `<span class="cat-model-chip">${modelLogoHtml(m.id, m.label, item, 'brand-logo-xs')}<span>${esc(m.label || m.id)}</span></span>`).join('')}
              </div>
            </div>
          ` : ''}
          ${status ? `<div class="test-result ${status.ok ? 'ok' : 'bad'}">${icon(status.ok ? 'circle-check' : 'alert-triangle')}<span>${esc(status.detail)}</span></div>` : ''}
          <div class="cat-connect-actions">
            <button type="button" class="btn sm btn-ghost" data-cat-customize ${busy ? 'disabled' : ''}>Customize fields</button>
            <span class="grow"></span>
            <button type="button" class="btn sm btn-ghost" data-cat-back ${busy ? 'disabled' : ''}>Back</button>
            <button type="submit" class="btn sm btn-light" data-cat-connect ${busy ? 'disabled' : ''}>
              ${busy ? 'Connecting…' : (http ? (item.local ? 'Connect & fetch models' : 'Connect & verify') : 'Add provider')}
            </button>
          </div>
        </form>`
    }

    box.addEventListener('input', (e) => {
      if (e.target.matches('[data-cat-search]')) {
        query = e.target.value
        box.querySelector('[data-cat-clear]')?.classList.toggle('hidden', !query)
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
      } else if (e.target.matches('[data-cat-key]')) {
        draftKey = e.target.value
      } else if (e.target.matches('[data-cat-url]')) {
        draftUrl = e.target.value
      } else if (e.target.matches('[data-cat-name]')) {
        draftName = e.target.value
      }
    })

    box.addEventListener('submit', (e) => {
      if (e.target.matches('[data-cat-form]')) {
        e.preventDefault()
        connectPicked({ testAfter: true })
      }
    })

    box.addEventListener('click', (e) => {
      if (e.target.closest('[data-cat-close]')) { catModal?.close(); return }
      if (e.target.closest('[data-cat-clear]') || e.target.closest('[data-cat-reset]')) {
        query = ''
        const inp = box.querySelector('[data-cat-search]')
        if (inp) { inp.value = ''; inp.focus() }
        box.querySelector('[data-cat-clear]')?.classList.add('hidden')
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
        return
      }
      const tabBtn = e.target.closest('[data-cat-tab]')
      if (tabBtn) {
        category = tabBtn.dataset.catTab || 'all'
        box.querySelectorAll('[data-cat-tab]').forEach((b) => {
          const on = b.dataset.catTab === category
          b.classList.toggle('active', on)
          b.setAttribute('aria-selected', String(on))
        })
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
        return
      }
      const pickBtn = e.target.closest('[data-cat-pick]')
      if (pickBtn) {
        const item = OFFICIAL_PROVIDERS.find((x) => x.slug === pickBtn.dataset.catPick)
        if (item) selectProvider(item)
        return
      }
      if (e.target.closest('[data-cat-back]')) {
        picked = null
        status = null
        renderCatalog()
        requestAnimationFrame(() => box.querySelector('[data-cat-search]')?.focus({ preventScroll: true }))
        return
      }
      const modeBtn = e.target.closest('[data-cat-mode]')
      if (modeBtn && picked) {
        instanceMode = modeBtn.dataset.catMode === 'update' ? 'update' : 'new'
        const existingList = findExistingCatalogProviders(picked)
        const firstExisting = existingList[0] || null
        draftName = instanceMode === 'update' && firstExisting ? firstExisting.name : nextProviderInstanceName(picked.name)
        renderCatalog()
        return
      }
      if (e.target.closest('[data-cat-oauth]') && picked) {
        addAndOpenAuthFlow(picked)
        return
      }
      if (e.target.closest('[data-cat-customize]') && picked) {
        const item = picked
        const existingList = findExistingCatalogProviders(item)
        const existing = instanceMode === 'update' ? (existingList[0] || null) : null
        catModal?.close()
        editor = editorFromCatalog(item, existing, draftKey, draftUrl)
        if (draftName.trim()) editor.name = draftName.trim()
        renderBody()
        body.querySelector(isHttp(item.kind) ? '#pf-key' : '#pf-name')?.focus()
        return
      }
      if (e.target.closest('[data-cat-custom]')) {
        catModal?.close()
        editor = editorFrom(null)
        renderBody()
        body.querySelector('#pf-name')?.focus()
      }
    })

    renderCatalog()
    catModal = openModal(box, { label: 'Add a provider' })
  }

  async function handleAccountAction(p, act, aid, btn) {
    if (act === 'add-another') {
      if (!isHttp(p.kind)) {
        authBusy.add(p.id)
        renderBody()
        try {
          const nextName = nextProviderInstanceName(p.name)
          const saved = await api.upsertProvider({
            id: null,
            name: nextName,
            kind: p.kind,
            enabled: true,
            baseUrl: null,
            apiKey: null,
            command: p.command || null,
            args: p.args || [],
            models: p.models || [],
          })
          if (saved) {
            state.providers.push(saved)
            toast(`Created isolated profile “${saved.name}” — sign in to connect your account`, 'ok', 4200)
            renderBody()
            openAuthFlowModal(saved, { mode: 'connect' })
          }
        } catch (err) {
          toast(`Could not create second account: ${err.message}`, 'error')
        } finally {
          authBusy.delete(p.id)
          renderBody()
        }
        return
      }
      openAuthFlowModal(p, { mode: 'switch' })
      return
    }
    if (act === 'switch') {
      openAuthFlowModal(p, { mode: 'switch' })
      return
    }
    if (act === 'reconnect') {
      const active = (p.accounts || []).find((a) => a.id === aid) || (p.accounts || [])[0]
      openAuthFlowModal(p, { mode: 'reconnect', initialMethodId: active?.methodId || null })
      return
    }
    if (act === 'disconnect') {
      if (!armed(btn, 'Confirm disconnect')) return
      authBusy.add(p.id)
      renderBody()
      try {
        await api.disconnectProviderAccount(p.id, aid)
        toast(`Disconnected ${p.name} account`, 'ok')
      } catch (err) {
        toast(`Disconnect failed: ${err.message}`, 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
      return
    }
    if (act === 'activate') {
      authBusy.add(p.id)
      renderBody()
      try {
        await api.activateProviderAccount(p.id, aid)
        toast(`Switched active ${p.name} account`, 'ok')
      } catch (err) {
        toast(`Could not switch account: ${err.message}`, 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
      return
    }
    if (act === 'test') {
      authBusy.add(p.id)
      renderBody()
      try {
        const res = await api.testProviderAccount(p.id, aid)
        const msg = res?.detail ? redactEmailsPlain(res.detail) : (res?.ok ? `${p.name} connection verified` : 'Connection check failed')
        toast(msg, res?.ok ? 'ok' : 'error')
      } catch (err) {
        toast(`Connection test failed: ${err.message}`, 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
    }
  }

  async function cancelLogin(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      await api.cancelProviderAuth(p.id)
      toast('Sign-in cancelled', 'info')
    } catch (err) {
      toast(`Could not cancel sign-in: ${err.message}`, 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  async function logoutProv(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      const res = await api.logoutProvider(p.id)
      toast(res?.ok ? `Signed out of ${p.name}` : (res?.detail || 'Sign-out failed'), res?.ok ? 'ok' : 'error')
    } catch (err) {
      toast(`Sign-out failed: ${err.message}`, 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  async function refreshAuth(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      const res = await api.refreshProviderAuth(p.id)
      if (res?.state === 'signed-in') {
        toast(`Connected to ${p.name}`, 'ok')
      } else {
        toast(`${p.name}: not signed in yet`, 'info')
      }
    } catch (err) {
      toast(`Could not check status: ${err.message}`, 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  function updateAuthInPlace(pid) {
    if (!modal || state.ui.settingsTab !== 'providers') return
    if (!editor) { renderBody(); return }
    const p = providerById(pid)
    const card = body.querySelector(`[data-pid="${CSS.escape(pid)}"]`)
    if (!card || !p) return
    const st = providerStatus(p)
    const badge = card.querySelector('[data-prov-badge]')
    if (badge) { badge.className = `badge ${st.cls}`; badge.textContent = st.label }
    const sub = card.querySelector('[data-prov-sub]')
    if (sub) {
      sub.title = redactEmailsPlain(cleanAccountText(p.statusDetail || ''))
      sub.innerHTML = providerSubHtml(p)
    }
    const slot = card.querySelector('[data-prov-auth]')
    if (slot) {
      const next = el(authPanelHtml(p, editor.kind))
      if (next) slot.replaceWith(next)
    }
  }

  function onProvidersUpdate() {
    for (const p of state.providers) {
      const prev = prevAuthState.get(p.id)
      if (prev === 'pending' && p.authState === 'signed-in') {
        toast(`Signed in to ${p.name}`, 'ok')
      }
      prevAuthState.set(p.id, p.authState)
    }
    if (!modal) return
    const tab = state.ui.settingsTab
    if (tab === 'providers' && editor) {
      if (editor.id) updateAuthInPlace(editor.id)
      return
    }
    if (!navFilter) renderBody()
  }

  function refresh() {
    if (!modal) return
    const tab = state.ui.settingsTab
    if (navFilter) return
    if (tab === 'providers' && editor) return
    if (tab === 'agents' && customInstructionsDirty) return
    renderBody()
  }

  on('ui', (patch) => {
    if ('settings' in patch || 'settingsTab' in patch) {
      if (state.ui.settings) open(state.ui.settingsTab)
      else close()
    }
  })
  on('providers', onProvidersUpdate)
  on('projects', () => { if (modal && !navFilter && state.ui.settingsTab === 'projects') renderBody() })
  on('sshHosts', () => { if (modal && !navFilter && state.ui.settingsTab === 'connections') renderBody() })
  on('settings', refresh)
  on('update', (u) => {
    updateInfo = u
    if (modal && !navFilter && state.ui.settingsTab === 'maintenance') renderBody()
  })
  on('connection', () => { renderNav(); refresh() })
}
