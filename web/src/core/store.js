// src/store.js — reactive client state store.
// Topic-based pub/sub: components subscribe to the slices they render and are
// notified with precise payloads (so streaming deltas patch only one message).

import { t, has } from './i18n.js'

const listeners = new Map()

export const EFFORTS = ['Low', 'Medium', 'High', 'Extra']
export const PERMISSION_MODES = ['supervised', 'auto-accept-edits', 'full-access']
export const ALL_SIDEBAR_NAV_IDS = ['prs', 'scheduled', 'ideas', 'skills', 'connectors', 'ssh']

const PERMISSION_KEYS = {
  supervised: 'store.permission.supervised',
  'auto-accept-edits': 'store.permission.autoAcceptEdits',
  'full-access': 'store.permission.fullAccess',
}

export function permissionLabel(mode) {
  const key = PERMISSION_KEYS[mode]
  return key ? t(key) : String(mode ?? '')
}

export function effortLabel(effort) {
  if (!effort) return ''
  const key = `store.effort.${String(effort).trim().toLowerCase()}`
  return has(key) ? t(key) : String(effort)
}

export const PERMISSION_LABEL = {
  get supervised() { return t('store.permission.supervised') },
  get 'auto-accept-edits'() { return t('store.permission.autoAcceptEdits') },
  get 'full-access'() { return t('store.permission.fullAccess') },
}

export const state = {
  connection: 'connecting', // connecting | online | offline
  booted: false,
  host: null, // HostTelemetry
  projects: [],
  threads: [], // ThreadSummary[]
  providers: [], // ProviderView[]
  quotas: [], // ProviderQuotaSnapshot[]
  sshHosts: [], // SshHostView[]
  trustedWorkspaces: [], // normalized trusted paths
  settings: null, // AppSettings
  availableUpdate: null, // UpdateCheckResult | null
  appVersion: null, // string | null
  appMode: loadAppMode(), // 'code' | 'chat'

  // Routing & history stack
  route: { type: 'new', projectId: null }, // {type:'thread', id} | {type:'new', projectId} | {type:'hub', hub}
  history: { stack: [], index: -1 },

  // Active thread
  activeThreadId: null,
  detail: null, // ThreadDetail of active thread
  detailLoading: false,
  runErrors: {}, // threadId -> error string (last run)
  authFlows: {}, // providerId -> AuthFlowSessionView
  pendingQuestions: {}, // threadId -> QuestionPrompt[]

  // Composer draft (new-thread context)
  draft: {
    selection: null, // ModelSelection
    permissionMode: null,
    createWorktree: false,
    turnMode: 'normal', // 'normal' | 'plan'
  },
  sending: false,

  // UI flags
  ui: {
    infoCard: false,
    diffDrawer: false,
    terminalDrawer: false,
    settings: false,
    settingsTab: 'providers',
    palette: false,
    addProject: false,
    search: '',
    collapsed: loadJSON('sc.collapsed', {}),
    confirmDeleteThread: loadJSON('sc.confirmDeleteThread', true) !== false,
    settledOpen: false,
    sidebarOpen: false,
  },

  terminal: {
    sessionId: 'term-' + Math.random().toString(36).slice(2, 10),
    lines: [], // {kind:'cmd'|'out'|'exit', text, code?}
    running: false,
  },
}

function loadAppMode() {
  try {
    return localStorage.getItem('sc.appMode') === 'chat' ? 'chat' : 'code'
  } catch {
    return 'code'
  }
}

function loadJSON(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key)) ?? fallback } catch { return fallback }
}

export function saveJSON(key, value) {
  try { localStorage.setItem(key, JSON.stringify(value)) } catch { /* ignore */ }
}

export const isChatMode = () => state.appMode === 'chat'
export const isChatThread = (th) => !!th && th.kind === 'chat'

export function setAppModeState(mode) {
  const next = mode === 'chat' ? 'chat' : 'code'
  const changed = state.appMode !== next
  state.appMode = next
  try { localStorage.setItem('sc.appMode', next) } catch { /* ignore */ }
  if (typeof document !== 'undefined') document.documentElement.dataset.appMode = next
  if (changed) emit('appMode', next)
  return changed
}

if (typeof document !== 'undefined') {
  document.documentElement.dataset.appMode = state.appMode
}

export function on(topic, fn) {
  if (!listeners.has(topic)) listeners.set(topic, new Set())
  listeners.get(topic).add(fn)
  return () => listeners.get(topic).delete(fn)
}

export function emit(topic, payload) {
  const set = listeners.get(topic)
  if (set) for (const fn of [...set]) {
    try { fn(payload) } catch (err) { console.error(`[store:${topic}]`, err) }
  }
}

export function setUI(patch) {
  Object.assign(state.ui, patch)
  emit('ui', patch)
}

export function setConfirmDeleteThread(enabled) {
  const next = !!enabled
  saveJSON('sc.confirmDeleteThread', next)
  setUI({ confirmDeleteThread: next })
}

export function setAvailableUpdate(update) {
  state.availableUpdate = update || null
  emit('update', state.availableUpdate)
}

// ───────────── Selectors ─────────────
export const projectById = (id) => state.projects.find((p) => p.id === id) || null
export const threadById = (id) => state.threads.find((t) => t.id === id) || null
export const providerById = (id) => state.providers.find((p) => p.id === id) || null

export function activeSummary() {
  if (state.detail && state.detail.summary.id === state.activeThreadId) return state.detail.summary
  return state.activeThreadId ? threadById(state.activeThreadId) : null
}

/** The project in context: active thread's project or the draft's project. */
export function contextProject() {
  if (state.route.type === 'thread') {
    const s = activeSummary()
    return s && s.projectId ? projectById(s.projectId) : null
  }
  return state.route.projectId ? projectById(state.route.projectId) : null
}

export function contextCwd() {
  const s = state.route.type === 'thread' ? activeSummary() : null
  if (s && s.worktreePath) return s.worktreePath
  const p = contextProject()
  return p ? p.path : null
}

export function normalizePathKey(raw) {
  if (!raw) return ''
  return String(raw).replace(/^\\\\\?\\/, '').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase()
}

export function isWorkspaceTrusted(path) {
  const key = normalizePathKey(path)
  if (!key) return false
  return (state.trustedWorkspaces || []).some((p) => normalizePathKey(p) === key)
}

export function isRunning(summary = activeSummary()) {
  return !!summary && (summary.status === 'running' || summary.status === 'waiting-approval')
}

export function modelOf(selection) {
  if (!selection) return null
  const p = providerById(selection.providerId)
  return p ? p.models.find((m) => m.id === selection.modelId) || null : null
}

export function modelLabel(selection) {
  if (!selection) return t('store.model.choose')
  const m = modelOf(selection)
  return m ? m.label || m.id : selection.modelId || t('store.model.choose')
}

export function effortLevels(selection) {
  const m = modelOf(selection)
  return m && m.effortLevels && m.effortLevels.length ? m.effortLevels : EFFORTS
}

/** Default selection from settings, falling back to the first ready model. */
export function defaultSelection() {
  const s = state.settings
  if (s && s.defaultProviderId) {
    const p = providerById(s.defaultProviderId)
    if (p && p.enabled && p.models.length) {
      const modelId = p.models.some((m) => m.id === s.defaultModelId) ? s.defaultModelId : p.models[0].id
      return { providerId: p.id, modelId, effort: s.defaultEffort || 'High' }
    }
  }
  const p = state.providers.find((x) => x.enabled && x.available && x.models.length) ||
    state.providers.find((x) => x.enabled && x.models.length)
  if (p) return { providerId: p.id, modelId: p.models[0].id, effort: p.models[0].defaultEffort || s?.defaultEffort || 'High' }
  return null
}

/** Selection + permission currently shown in the composer. */
export function composerSelection() {
  if (state.route.type === 'thread') {
    const s = activeSummary()
    if (s) return s.modelSelection
  }
  return state.draft.selection || defaultSelection()
}

export function composerPermission() {
  if (state.route.type === 'thread') {
    const s = activeSummary()
    if (s) return s.permissionMode
  }
  return state.draft.permissionMode || state.settings?.defaultPermissionMode || 'supervised'
}

function sortThreads() {
  state.threads.sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt))
}

// ───────────── History stack ─────────────
function sameRoute(a, b) {
  if (!a || !b || a.type !== b.type) return false
  if (a.type === 'thread') return a.id === b.id
  if (a.type === 'hub') return a.hub === b.hub
  return a.projectId === b.projectId
}

export function pushHistory(route) {
  const h = state.history
  if (sameRoute(h.stack[h.index], route)) return
  h.stack = h.stack.slice(0, h.index + 1)
  h.stack.push(route)
  if (h.stack.length > 100) h.stack.shift()
  h.index = h.stack.length - 1
  emit('history')
}

export function canBack() { return state.history.index > 0 }
export function canForward() { return state.history.index < state.history.stack.length - 1 }

export function stepHistory(dir) {
  const h = state.history
  const next = h.index + dir
  if (next < 0 || next >= h.stack.length) return null
  h.index = next
  emit('history')
  return h.stack[next]
}

/** Drop history entries pointing to a deleted thread. */
export function pruneHistory(threadId) {
  const h = state.history
  const cur = h.stack[h.index]
  h.stack = h.stack.filter((r) => !(r.type === 'thread' && r.id === threadId))
  h.index = Math.max(0, Math.min(h.stack.length - 1, cur ? h.stack.indexOf(cur) : h.stack.length - 1))
  emit('history')
}

// ───────────── Snapshot & server events ─────────────
export function applySnapshot(snap) {
  if (!snap) return
  state.host = snap.host || state.host
  state.projects = snap.projects || []
  state.threads = snap.threads || []
  state.providers = snap.providers || []
  if (Array.isArray(snap.quotas)) state.quotas = snap.quotas
  state.sshHosts = snap.sshHosts || []
  state.trustedWorkspaces = snap.trustedWorkspaces || []
  state.settings = snap.settings || state.settings
  if (snap.availableUpdate) state.availableUpdate = snap.availableUpdate
  if (snap.appVersion) state.appVersion = snap.appVersion
  if (state.settings && typeof state.settings.confirmDeleteThread === 'boolean') {
    state.ui.confirmDeleteThread = state.settings.confirmDeleteThread
  }
  sortThreads()
  state.booted = true
  emit('host', state.host)
  emit('projects')
  emit('threads')
  emit('providers')
  emit('quotas', state.quotas)
  emit('sshHosts')
  emit('trust')
  emit('settings')
  emit('update', state.availableUpdate)
}

export function setDetail(detail) {
  state.detail = detail
  state.detailLoading = false
  if (detail) {
    upsertThread(detail.summary, false)
    if (Array.isArray(detail.pendingQuestions)) {
      if (detail.pendingQuestions.length) state.pendingQuestions[detail.summary.id] = detail.pendingQuestions
      else delete state.pendingQuestions[detail.summary.id]
      emit('questions', detail.summary.id)
    }
  }
  emit('active')
}

function upsertThread(summary, notify = true) {
  const i = state.threads.findIndex((t) => t.id === summary.id)
  if (i >= 0) state.threads[i] = summary
  else state.threads.push(summary)
  sortThreads()
  if (notify) emit('threads')
}

function activeMessages(threadId) {
  if (!state.detail || state.detail.summary.id !== threadId) return null
  return state.detail.messages
}

export function applyServerEvent(ev) {
  switch (ev.type) {
    case 'hello':
      applySnapshot(ev.snapshot)
      emit('hello')
      break

    case 'host_telemetry':
      state.host = ev.host
      emit('host', ev.host)
      break

    case 'projects_updated':
      state.projects = ev.projects || []
      emit('projects')
      break

    case 'providers_updated':
      state.providers = ev.providers || []
      for (const p of state.providers) {
        if (p.activeAuthSession) state.authFlows[p.id] = p.activeAuthSession
      }
      emit('providers')
      break

    case 'quotas_updated':
      state.quotas = ev.quotas || []
      emit('quotas', state.quotas)
      break

    case 'auth_flow_updated':
      if (ev.session?.providerId) {
        state.authFlows[ev.session.providerId] = ev.session
        emit('authFlow', ev.session)
      }
      break

    case 'settings_updated':
      state.settings = ev.settings
      if (state.settings && typeof state.settings.confirmDeleteThread === 'boolean') {
        state.ui.confirmDeleteThread = state.settings.confirmDeleteThread
      }
      emit('settings')
      break

    case 'ssh_hosts_updated':
      state.sshHosts = ev.hosts || []
      emit('sshHosts')
      break

    case 'thread_updated': {
      const t = ev.thread
      upsertThread(t)
      if (state.detail && state.detail.summary.id === t.id) {
        state.detail.summary = t
        emit('active:summary', t)
      }
      break
    }

    case 'thread_deleted': {
      delete state.runErrors[ev.thread_id]
      emit('thread:deleted', ev.thread_id)
      break
    }

    case 'message_added': {
      if (ev.message.role === 'user') delete state.runErrors[ev.thread_id]
      const msgs = activeMessages(ev.thread_id)
      if (msgs && !msgs.some((m) => m.id === ev.message.id)) {
        msgs.push(ev.message)
        emit('message:add', ev.message)
      }
      break
    }

    case 'text_delta':
    case 'reasoning_delta': {
      const msgs = activeMessages(ev.thread_id)
      const m = msgs && msgs.find((x) => x.id === ev.message_id)
      if (!m) break
      if (ev.type === 'text_delta') {
        if (!m.text && m.reasoning && m._reasoningStart && m.reasoningMs == null) {
          m.reasoningMs = Date.now() - m._reasoningStart
        }
        m.text = (m.text || '') + ev.delta
        emit('message:update', { id: m.id, part: 'text' })
      } else {
        if (!m.reasoning) m._reasoningStart = Date.now()
        m.reasoning = (m.reasoning || '') + ev.delta
        emit('message:update', { id: m.id, part: 'reasoning' })
      }
      break
    }

    case 'text_replaced': {
      const msgs = activeMessages(ev.thread_id)
      const m = msgs && msgs.find((x) => x.id === ev.message_id)
      if (!m) break
      m.text = ev.text || ''
      emit('message:update', { id: m.id, part: 'text' })
      break
    }

    case 'tool_step_updated': {
      const msgs = activeMessages(ev.thread_id)
      const m = msgs && msgs.find((x) => x.id === ev.message_id)
      if (!m) break
      m.toolSteps = m.toolSteps || []
      const i = m.toolSteps.findIndex((s) => s.id === ev.step.id)
      if (i >= 0) m.toolSteps[i] = ev.step
      else m.toolSteps.push(ev.step)
      emit('message:update', { id: m.id, part: 'tools' })
      break
    }

    case 'run_finished': {
      const msgs = activeMessages(ev.thread_id)
      if (msgs) {
        const i = msgs.findIndex((x) => x.id === ev.message.id)
        if (i >= 0) msgs[i] = ev.message
        else msgs.push(ev.message)
        emit('message:update', { id: ev.message.id, part: 'all' })
      }
      emit('run:finished', ev)
      break
    }

    case 'run_error':
      state.runErrors[ev.thread_id] = ev.error
      emit('run:error', ev)
      break

    case 'approval_updated': {
      const a = ev.approval
      if (state.detail && state.detail.summary.id === a.threadId) {
        const list = state.detail.approvals
        const i = list.findIndex((x) => x.id === a.id)
        if (i >= 0) list[i] = a
        else list.push(a)
        emit('approval', a)
      }
      break
    }

    case 'question_prompt': {
      const p = ev.prompt
      if (!p || !p.threadId) break
      const list = state.pendingQuestions[p.threadId] || []
      const i = list.findIndex((x) => x.id === p.id)
      if (i >= 0) list[i] = p
      else list.push(p)
      state.pendingQuestions[p.threadId] = list
      if (state.detail && state.detail.summary.id === p.threadId) {
        state.detail.pendingQuestions = list.slice()
      }
      emit('questions', p.threadId)
      break
    }

    case 'question_resolved': {
      const tid = ev.thread_id
      const qid = ev.question_id
      const list = state.pendingQuestions[tid]
      if (list) {
        const next = list.filter((x) => x.id !== qid)
        if (next.length) state.pendingQuestions[tid] = next
        else delete state.pendingQuestions[tid]
      }
      if (state.detail && state.detail.summary.id === tid) {
        state.detail.pendingQuestions = (state.pendingQuestions[tid] || []).slice()
      }
      emit('questions', tid)
      break
    }

    case 'checkpoint_added': {
      const c = ev.checkpoint
      if (state.detail && state.detail.summary.id === c.threadId) {
        if (!state.detail.checkpoints.some((x) => x.id === c.id)) state.detail.checkpoints.push(c)
        emit('checkpoints')
      }
      break
    }

    case 'todos_updated': {
      if (state.detail && state.detail.summary.id === ev.thread_id) {
        state.detail.todos = ev.todos || []
        emit('todos', state.detail.todos)
      }
      break
    }

    case 'queue_updated': {
      if (state.detail && state.detail.summary.id === ev.thread_id) {
        state.detail.queuedMessages = ev.queued || []
        emit('queue', state.detail.queuedMessages)
      }
      break
    }

    case 'trusted_workspaces_updated': {
      state.trustedWorkspaces = ev.paths || []
      emit('trust', state.trustedWorkspaces)
      break
    }

    case 'update_available': {
      state.availableUpdate = ev.update || null
      emit('update', state.availableUpdate)
      break
    }

    case 'thread_rewound': {
      emit('thread:rewound', ev.thread_id)
      break
    }

    case 'terminal_output': {
      if (ev.session_id !== state.terminal.sessionId) break
      const lines = state.terminal.lines
      if (ev.chunk) lines.push({ kind: 'out', text: ev.chunk })
      if (ev.exited !== null && ev.exited !== undefined) {
        lines.push({ kind: 'exit', code: ev.exited })
        state.terminal.running = false
      }
      if (lines.length > 4000) lines.splice(0, lines.length - 4000)
      emit('terminal', ev)
      break
    }

    default:
      break
  }
}

export function setConnection(status) {
  state.connection = status
  emit('connection', status)
}
