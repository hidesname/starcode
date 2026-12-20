// src/api.js — HTTP helpers for every endpoint in docs/API.md and an
// auto-reconnecting WebSocket client for /ws.

import { t } from './i18n.js'

export class ApiError extends Error {
  constructor(status, message, body) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.body = body
  }
}

async function request(method, url, body) {
  const opts = { method, headers: { Accept: 'application/json' } }
  if (body !== undefined) {
    opts.headers['Content-Type'] = 'application/json'
    opts.body = JSON.stringify(body)
  }
  let resp
  try {
    resp = await fetch(url, opts)
  } catch (err) {
    throw new ApiError(0, t('api.error.unreachable'), null)
  }
  const text = await resp.text()
  let data = null
  if (text) {
    try { data = JSON.parse(text) } catch { data = text }
  }
  if (!resp.ok) {
    const msg = (data && typeof data === 'object' && (data.error || data.message)) ||
      (typeof data === 'string' && data) || t('api.error.http', { status: resp.status, statusText: resp.statusText })
    throw new ApiError(resp.status, String(msg), data)
  }
  return data
}

const enc = encodeURIComponent

export const api = {
  // Bootstrap & host
  bootstrap: () => request('GET', '/api/bootstrap'),
  telemetry: () => request('GET', '/api/telemetry'),
  telemetryPreview: () => request('GET', '/api/telemetry/preview'),
  checkUpdates: (channel = null) => request('GET', channel ? `/api/updates/check?channel=${enc(channel)}` : '/api/updates/check'),
  installUpdate: (channel = null) => request('POST', '/api/updates/install', { channel: channel || null }),
  ownerConfig: () => request('GET', '/api/owner/config'),
  saveOwnerConfig: (serverUrl, adminKey = null) => request('POST', '/api/owner/config', { serverUrl, adminKey: adminKey || null }),
  clearOwnerConfig: () => request('DELETE', '/api/owner/config'),
  ownerStats: (skipGithub = false) => request('GET', skipGithub ? '/api/owner/stats?skipGithub=1' : '/api/owner/stats'),
  subagentTranscript: (conversationId) => request('GET', `/api/subagents/${enc(conversationId)}`),
  quotas: (force = false) => request('GET', force ? '/api/quotas?force=1' : '/api/quotas'),
  usage: (range = 'all') => request('GET', `/api/usage?range=${enc(range)}`),

  // Projects
  projects: () => request('GET', '/api/projects'),
  createProject: (name, path, icon = null) => request('POST', '/api/projects', { name, path, icon: icon || null }),
  updateProject: (id, body) => request('PATCH', `/api/projects/${enc(id)}`, body),
  deleteProject: (id) => request('DELETE', `/api/projects/${enc(id)}`),
  addProjectScript: (id, name, command) => request('POST', `/api/projects/${enc(id)}/scripts`, { name, command }),
  projectFiles: (id, q = '', limit = 25) => request('GET', `/api/projects/${enc(id)}/files?q=${enc(q)}&limit=${limit}`),
  uploadProjectIcon: async (file) => {
    const type = file.type || (file.name?.toLowerCase().endsWith('.svg') ? 'image/svg+xml' : file.name?.toLowerCase().endsWith('.ico') ? 'image/x-icon' : 'image/png')
    const resp = await fetch('/api/projects/icons', {
      method: 'POST',
      headers: { 'Content-Type': type, Accept: 'application/json' },
      body: file,
    })
    const text = await resp.text()
    let data = null
    if (text) { try { data = JSON.parse(text) } catch { data = text } }
    if (!resp.ok) {
      const msg = (data && typeof data === 'object' && (data.error || data.message)) || t('api.error.http', { status: resp.status, statusText: resp.statusText })
      throw new ApiError(resp.status, String(msg), data)
    }
    return data
  },

  // Threads
  threads: () => request('GET', '/api/threads'),
  /** @param {{projectId?: string|null, title?: string, modelSelection?: object, permissionMode?: string, createWorktree?: boolean}} body */
  createThread: (body) => request('POST', '/api/threads', body),
  thread: (id) => request('GET', `/api/threads/${enc(id)}`),
  patchThread: (id, body) => request('PATCH', `/api/threads/${enc(id)}`, body),
  deleteThread: (id) => request('DELETE', `/api/threads/${enc(id)}`),
  sendMessage: (id, body) => request('POST', `/api/threads/${enc(id)}/messages`, body),
  threadFiles: (id, q = '', limit = 25) => request('GET', `/api/threads/${enc(id)}/files?q=${enc(q)}&limit=${limit}`),
  rewindThread: (id, checkpointId, mode = 'both') => request('POST', `/api/threads/${enc(id)}/rewind`, { checkpointId, mode }),
  forkThread: (id, messageId) => request('POST', `/api/threads/${enc(id)}/fork`, { messageId }),
  handoffThread: (id, goal = null) => request('POST', `/api/threads/${enc(id)}/handoff`, { goal: goal || null }),
  cancelQueued: (id, queueId) => request('DELETE', `/api/threads/${enc(id)}/queue/${enc(queueId)}`),
  stopThread: (id) => request('POST', `/api/threads/${enc(id)}/stop`),
  settleThread: (id) => request('POST', `/api/threads/${enc(id)}/settle`),
  rollback: (id, checkpointId) => request('POST', `/api/threads/${enc(id)}/checkpoints/${enc(checkpointId)}/rollback`),
  diff: (id) => request('GET', `/api/threads/${enc(id)}/diff`),

  // Approvals & Questions
  decide: (approvalId, approved) => request('POST', `/api/approvals/${enc(approvalId)}`, { approved }),
  answerQuestion: (questionId, body) => request('POST', `/api/questions/${enc(questionId)}`, body),

  // Providers & Authentication
  providers: () => request('GET', '/api/providers'),
  upsertProvider: (body) => request('POST', '/api/providers', body),
  deleteProvider: (id) => request('DELETE', `/api/providers/${enc(id)}`),
  testProvider: (id) => request('POST', `/api/providers/${enc(id)}/test`),
  refreshProviderAuth: (id) => request('POST', `/api/providers/${enc(id)}/auth`),
  startProviderAuth: (id, body) => request('POST', `/api/providers/${enc(id)}/auth/start`, body),
  completeProviderAuth: (id, sessionId, code) => request('POST', `/api/providers/${enc(id)}/auth/complete`, { sessionId, code }),
  cancelProviderAuth: (id, sessionId = null) => request('POST', `/api/providers/${enc(id)}/auth/cancel`, { sessionId }),
  providerAccounts: (id) => request('GET', `/api/providers/${enc(id)}/accounts`),
  activateProviderAccount: (id, accountId) => request('POST', `/api/providers/${enc(id)}/accounts/${enc(accountId)}/activate`),
  testProviderAccount: (id, accountId) => request('POST', `/api/providers/${enc(id)}/accounts/${enc(accountId)}/test`),
  disconnectProviderAccount: (id, accountId) => request('DELETE', `/api/providers/${enc(id)}/accounts/${enc(accountId)}`),
  loginProvider: (id) => request('POST', `/api/providers/${enc(id)}/login`),
  cancelProviderLogin: (id) => request('POST', `/api/providers/${enc(id)}/login/cancel`),
  logoutProvider: (id) => request('POST', `/api/providers/${enc(id)}/logout`),

  // Settings & appearance
  settings: () => request('GET', '/api/settings'),
  saveSettings: (settings) => request('PUT', '/api/settings', settings),
  uploadBackground: async (file) => {
    const resp = await fetch('/api/appearance/background', {
      method: 'POST',
      headers: { 'Content-Type': file.type || 'image/png', Accept: 'application/json' },
      body: file,
    })
    const text = await resp.text()
    let data = null
    if (text) { try { data = JSON.parse(text) } catch { data = text } }
    if (!resp.ok) {
      const msg = (data && typeof data === 'object' && (data.error || data.message)) || t('api.error.http', { status: resp.status, statusText: resp.statusText })
      throw new ApiError(resp.status, String(msg), data)
    }
    return data
  },
  deleteBackground: () => request('DELETE', '/api/appearance/background'),

  // Workspace & terminal
  openExplorer: (path) => request('POST', '/api/workspace/open-explorer', { path: path ?? null }),
  pickFolder: (initialPath = null) => request('POST', '/api/workspace/pick-folder', { initialPath: initialPath || null }),
  workspacePrs: (projectId = null) => request('GET', projectId ? `/api/workspace/prs?projectId=${enc(projectId)}` : '/api/workspace/prs'),
  workspaceTrust: (path) => request('GET', `/api/workspace/trust?path=${enc(path)}`),
  setWorkspaceTrust: (path, trusted) => request('POST', '/api/workspace/trust', { path, trusted: !!trusted }),
  scheduledTasks: () => request('GET', '/api/scheduled'),
  createScheduledTask: (body) => request('POST', '/api/scheduled', body),
  updateScheduledTask: (id, body) => request('PATCH', `/api/scheduled/${enc(id)}`, body),
  deleteScheduledTask: (id) => request('DELETE', `/api/scheduled/${enc(id)}`),
  runScheduledTask: (id) => request('POST', `/api/scheduled/${enc(id)}/run`),
  ideas: () => request('GET', '/api/ideas'),
  createIdea: (body) => request('POST', '/api/ideas', body),
  updateIdea: (id, body) => request('PATCH', `/api/ideas/${enc(id)}`, body),
  deleteIdea: (id) => request('DELETE', `/api/ideas/${enc(id)}`),
  skills: () => request('GET', '/api/skills'),
  createSkill: (body) => request('POST', '/api/skills', body),
  deleteSkill: (id) => request('DELETE', `/api/skills/${enc(id)}`),
  connectors: () => request('GET', '/api/connectors'),
  refreshConnectors: () => request('POST', '/api/connectors/refresh'),
  upsertConnector: (body) => request('POST', '/api/connectors', body),
  deleteConnector: (id) => request('DELETE', `/api/connectors/${enc(id)}`),
  sshHosts: () => request('GET', '/api/ssh/hosts'),
  discoverSshHosts: () => request('GET', '/api/ssh/discover'),
  upsertSshHost: (body) => request('POST', '/api/ssh/hosts', body),
  deleteSshHost: (id) => request('DELETE', `/api/ssh/hosts/${enc(id)}`),
  testSshHost: (id) => request('POST', `/api/ssh/hosts/${enc(id)}/test`),
  resetSshHostKey: (id) => request('POST', `/api/ssh/hosts/${enc(id)}/reset-key`),
  execSshHost: (id, body) => request('POST', `/api/ssh/hosts/${enc(id)}/exec`, body),
  installSshPackages: (id, packages, updateIndex = true) => request('POST', `/api/ssh/hosts/${enc(id)}/install`, { packages, updateIndex }),
  terminalShells: () => request('GET', '/api/terminal/shells'),
  runTerminal: (sessionId, command, cwd) => request('POST', '/api/terminal/run', { sessionId, cwd: cwd ?? null, command }),
}

/**
 * Auto-reconnecting WebSocket client.
 * Emits parsed ServerEvent objects to listeners and connection status changes
 * ('connecting' | 'online' | 'offline') to status listeners.
 */
export class Socket {
  constructor(path = '/ws') {
    this.path = path
    this.ws = null
    this.status = 'offline'
    this.queue = []
    this.listeners = new Set()
    this.statusListeners = new Set()
    this.retry = 0
    this.timer = null
    this.pingTimer = null
    this.closedByUser = false
  }

  url() {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:'
    return `${proto}//${location.host}${this.path}`
  }

  setStatus(s) {
    if (this.status === s) return
    this.status = s
    for (const fn of this.statusListeners) fn(s)
  }

  connect() {
    if (this.ws && (this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING)) return
    this.closedByUser = false
    clearTimeout(this.timer)
    this.setStatus('connecting')
    let ws
    try {
      ws = new WebSocket(this.url())
    } catch {
      this.scheduleReconnect()
      return
    }
    this.ws = ws
    ws.addEventListener('open', () => {
      if (this.ws !== ws || this.closedByUser) return
      this.retry = 0
      this.setStatus('online')
      const pending = this.queue.splice(0)
      for (const msg of pending) ws.send(JSON.stringify(msg))
      clearInterval(this.pingTimer)
      this.pingTimer = setInterval(() => this.send({ type: 'ping' }), 25000)
    })
    ws.addEventListener('message', (e) => {
      if (this.ws !== ws || this.closedByUser) return
      let data
      try { data = JSON.parse(e.data) } catch { return }
      if (!data || typeof data.type !== 'string') return
      for (const fn of this.listeners) {
        try { fn(data) } catch (err) { console.error('[ws listener]', err) }
      }
    })
    ws.addEventListener('close', () => {
      if (this.ws !== ws) return
      clearInterval(this.pingTimer)
      this.ws = null
      if (!this.closedByUser) this.scheduleReconnect()
    })
    ws.addEventListener('error', () => { /* close follows */ })
  }

  scheduleReconnect() {
    this.setStatus('offline')
    clearTimeout(this.timer)
    const delay = Math.min(8000, 400 * 2 ** this.retry) + Math.random() * 250
    this.retry = Math.min(this.retry + 1, 6)
    this.timer = setTimeout(() => this.connect(), delay)
  }

  reconnectNow() {
    this.retry = 0
    clearTimeout(this.timer)
    this.connect()
  }

  close() {
    this.closedByUser = true
    clearTimeout(this.timer)
    clearInterval(this.pingTimer)
    if (this.ws) this.ws.close()
    this.setStatus('offline')
  }

  /** Send a ClientCommand; queued until the socket is open. */
  send(msg) {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg))
    } else {
      if (msg.type !== 'ping') this.queue.push(msg)
      this.connect()
    }
  }

  subscribeThread(threadId) {
    if (threadId) this.send({ type: 'subscribe_thread', thread_id: threadId })
  }

  onEvent(fn) { this.listeners.add(fn); return () => this.listeners.delete(fn) }
  onStatus(fn) { this.statusListeners.add(fn); return () => this.statusListeners.delete(fn) }
}

export const socket = new Socket('/ws')
