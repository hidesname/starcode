// src/actions.js — user intents shared by components (navigation, sending,
// thread/project mutations). Components never call each other directly.

import { api, socket } from './api.js'
import {
  state, emit, on, setUI, setConfirmDeleteThread, setAppModeState, isChatMode, isChatThread,
  pushHistory, stepHistory, setDetail, threadById, activeSummary,
  composerSelection, composerPermission, contextCwd, pruneHistory, saveJSON,
} from './store.js'
import { toast, basename } from './util.js'
import { t, bidi } from './i18n.js'
import { confirmDeleteThreadModal } from '../components/modals/confirmModal.js'

let loadSeq = 0
const lastRouteByMode = { code: null, chat: null }

export function setAppMode(nextMode) {
  const next = nextMode === 'chat' ? 'chat' : 'code'
  const prev = state.appMode
  if (next === prev) return
  lastRouteByMode[prev] = state.route
  setAppModeState(next)

  if (next === 'chat') {
    if (state.ui.terminalDrawer || state.ui.diffDrawer || state.ui.infoCard) {
      setUI({ terminalDrawer: false, diffDrawer: false, infoCard: false })
    }
    state.draft.createWorktree = false
    state.draft.turnMode = 'normal'
    const remembered = lastRouteByMode.chat
    if (remembered && remembered.type === 'thread' && isChatThread(threadById(remembered.id))) {
      navigate(remembered, { push: true })
    } else {
      navigate({ type: 'new', projectId: null }, { push: true })
    }
  } else {
    const remembered = lastRouteByMode.code
    if (remembered && remembered.type === 'thread' && threadById(remembered.id) && !isChatThread(threadById(remembered.id))) {
      navigate(remembered, { push: true })
    } else if (remembered && (remembered.type === 'hub' || remembered.type === 'new')) {
      navigate(remembered, { push: true })
    } else {
      navigate({ type: 'new', projectId: null }, { push: true })
    }
  }
}

export async function navigate(route, { push = true } = {}) {
  if (route.type === 'hub' && isChatMode()) {
    setAppModeState('code')
  } else if (route.type === 'thread') {
    const known = threadById(route.id)
    if (known) {
      const targetMode = isChatThread(known) ? 'chat' : 'code'
      if (state.appMode !== targetMode) {
        setAppModeState(targetMode)
        if (targetMode === 'chat' && (state.ui.terminalDrawer || state.ui.diffDrawer || state.ui.infoCard)) {
          setUI({ terminalDrawer: false, diffDrawer: false, infoCard: false })
        }
      }
    }
  } else if (route.type === 'new' && isChatMode() && route.projectId) {
    route = { type: 'new', projectId: null }
  }

  state.route = route
  lastRouteByMode[state.appMode] = route
  if (push) pushHistory(route)
  if (state.ui.sidebarOpen) setUI({ sidebarOpen: false })

  if (route.type === 'thread') {
    const changed = state.activeThreadId !== route.id
    state.activeThreadId = route.id
    if (changed) {
      state.detail = null
      state.detailLoading = true
    }
    emit('route', route)
    if (changed) emit('active')
    const seq = ++loadSeq
    try {
      const detail = await api.thread(route.id)
      if (seq !== loadSeq || state.activeThreadId !== route.id) return
      const loadedMode = isChatThread(detail?.summary) ? 'chat' : 'code'
      if (state.appMode !== loadedMode) {
        setAppModeState(loadedMode)
        if (loadedMode === 'chat' && (state.ui.terminalDrawer || state.ui.diffDrawer || state.ui.infoCard)) {
          setUI({ terminalDrawer: false, diffDrawer: false, infoCard: false })
        }
        lastRouteByMode[loadedMode] = route
      }
      socket.subscribeThread(route.id)
      setDetail(detail)
    } catch (err) {
      if (seq !== loadSeq) return
      state.detailLoading = false
      toast(err.status === 404 ? t('actions.thread.gone') : t('actions.thread.openFailed', { error: bidi(err.message) }), 'error')
      if (err.status === 404) {
        pruneHistory(route.id)
        navigate({ type: 'new', projectId: null }, { push: false })
      } else {
        emit('active')
      }
    }
  } else if (route.type === 'hub') {
    loadSeq++
    state.activeThreadId = null
    state.detail = null
    state.detailLoading = false
    emit('route', route)
    emit('active')
  } else {
    loadSeq++
    state.activeThreadId = null
    state.detail = null
    state.detailLoading = false
    state.draft.createWorktree = isChatMode() ? false : !!state.settings?.defaultWorktree
    if (isChatMode()) state.draft.turnMode = 'normal'
    emit('route', route)
    emit('active')
    emit('composer:focus')
  }
}

export function goBack() {
  const r = stepHistory(-1)
  if (r) navigate(r, { push: false })
}

export function goForward() {
  const r = stepHistory(1)
  if (r) navigate(r, { push: false })
}

export function newThread(projectId = null) {
  navigate({ type: 'new', projectId: isChatMode() ? null : projectId })
}

export function openThread(id) {
  navigate({ type: 'thread', id })
}

export function openHub(hub) {
  navigate({ type: 'hub', hub })
}

/** Navigate to a new thread for the given project and prefill the composer with text. */
export function draftInNewThread(projectId, promptText) {
  navigate({ type: 'new', projectId: projectId || null })
  if (promptText) {
    requestAnimationFrame(() => {
      emit('composer:insert', promptText)
      emit('composer:focus')
    })
  }
}

/** Send a prompt: into the active thread, or create one first from the hero. */
export async function send(text, onCreated, opts = {}) {
  const origin = state.route
  const navigation = loadSeq
  const body = (text || '').trim()
  const attachments = Array.isArray(opts.attachments) ? opts.attachments : []
  const chatMode = isChatMode() || (state.route.type === 'thread' && isChatThread(activeSummary()))
  const turnMode = chatMode ? 'normal' : (opts.turnMode || state.draft.turnMode || 'normal')
  const queueIfRunning = !!opts.queueIfRunning
  if ((!body && !attachments.length) || state.sending) return false

  // Intercept `/handoff [goal]` on an active thread to create a clean fresh handoff thread.
  if (!chatMode && state.route.type === 'thread' && state.activeThreadId && /^\/handoff(?:\s|$)/i.test(body)) {
    const goal = body.replace(/^\/handoff\s*/i, '').trim()
    await handoffThread(state.activeThreadId, goal || null)
    return true
  }

  const modelSelection = composerSelection()
  const permissionMode = composerPermission()
  if (!modelSelection) {
    toast(t('actions.send.noProvider'), 'error')
    setUI({ settings: true, settingsTab: 'providers' })
    return false
  }
  state.sending = true
  emit('sending', true)
  try {
    let threadId = state.route.type === 'thread' ? state.activeThreadId : null
    if (!threadId) {
      const titleSource = body || (attachments.length ? t('actions.send.titleImage') : (chatMode ? t('actions.send.titleNewChat') : t('actions.send.titleNew')))
      const title = titleSource.replace(/\s+/g, ' ').slice(0, 64).replace(/[\uD800-\uDBFF]$/, '')
      const detail = await api.createThread({
        projectId: chatMode ? null : (state.route.projectId || null),
        kind: chatMode ? 'chat' : 'code',
        title,
        modelSelection,
        permissionMode,
        createWorktree: chatMode ? false : !!state.draft.createWorktree,
      })
      threadId = detail.summary.id
      if (navigation === loadSeq && state.route === origin) {
        state.route = { type: 'thread', id: threadId }
        lastRouteByMode[state.appMode] = state.route
        state.activeThreadId = threadId
        pushHistory(state.route)
        socket.subscribeThread(threadId)
        setDetail(detail)
        emit('route', state.route)
        onCreated?.(threadId)
      }
    }
    const resp = await api.sendMessage(threadId, {
      text: body,
      modelSelection,
      permissionMode,
      attachments,
      turnMode,
      queueIfRunning,
    })
    if (resp?.queued) {
      toast(t('actions.send.queued'), 'ok')
    }
    return true
  } catch (err) {
    toast(t('actions.send.failed', { error: bidi(err.message) }), 'error')
    return false
  } finally {
    state.sending = false
    emit('sending', false)
  }
}

export async function rewindThread(threadId, checkpointId, mode = 'both') {
  try {
    const detail = await api.rewindThread(threadId, checkpointId, mode)
    if (detail && state.activeThreadId === threadId) {
      setDetail(detail)
    }
    const label = mode === 'code-only'
      ? t('actions.rewind.codeOnly')
      : mode === 'conversation-only'
        ? t('actions.rewind.conversationOnly')
        : t('actions.rewind.both')
    toast(label, 'ok')
    return detail
  } catch (err) {
    toast(t('actions.rewind.failed', { error: bidi(err.message) }), 'error')
    return null
  }
}

export async function forkThread(threadId, messageId) {
  try {
    const detail = await api.forkThread(threadId, messageId)
    if (detail?.summary?.id) {
      socket.subscribeThread(detail.summary.id)
      state.route = { type: 'thread', id: detail.summary.id }
      state.activeThreadId = detail.summary.id
      pushHistory(state.route)
      setDetail(detail)
      emit('route', state.route)
      toast(t('actions.fork.done'), 'ok')
    }
    return detail
  } catch (err) {
    toast(t('actions.fork.failed', { error: bidi(err.message) }), 'error')
    return null
  }
}

export async function handoffThread(threadId, goal = null) {
  try {
    const detail = await api.handoffThread(threadId, goal)
    if (detail?.summary?.id) {
      socket.subscribeThread(detail.summary.id)
      state.route = { type: 'thread', id: detail.summary.id }
      state.activeThreadId = detail.summary.id
      pushHistory(state.route)
      setDetail(detail)
      emit('route', state.route)
      toast(t('actions.handoff.done'), 'ok')
    }
    return detail
  } catch (err) {
    toast(t('actions.handoff.failed', { error: bidi(err.message) }), 'error')
    return null
  }
}

export async function cancelQueuedMessage(threadId, queueId) {
  try {
    await api.cancelQueued(threadId, queueId)
  } catch (err) {
    toast(t('actions.queue.removeFailed', { error: bidi(err.message) }), 'error')
  }
}

export async function setWorkspaceTrusted(path, trusted) {
  try {
    const res = await api.setWorkspaceTrust(path, trusted)
    toast(trusted ? t('actions.trust.granted') : t('actions.trust.revoked'), 'ok')
    return res
  } catch (err) {
    toast(t('actions.trust.failed', { error: bidi(err.message) }), 'error')
    return null
  }
}

on('thread:rewound', async (tid) => {
  if (state.activeThreadId === tid) {
    try {
      const detail = await api.thread(tid)
      if (state.activeThreadId === tid) setDetail(detail)
    } catch { /* ignore */ }
  }
})

export async function stop() {
  const id = state.activeThreadId
  if (!id) return
  try {
    await api.stopThread(id)
  } catch (err) {
    toast(t('actions.stop.failed', { error: bidi(err.message) }), 'error')
  }
}

export async function setSelection(selection) {
  if (state.route.type === 'thread' && activeSummary()) {
    const s = activeSummary()
    const prev = s.modelSelection
    s.modelSelection = selection
    emit('active:summary', s)
    try {
      await api.patchThread(s.id, { modelSelection: selection })
    } catch (err) {
      s.modelSelection = prev
      emit('active:summary', s)
      toast(t('actions.model.switchFailed', { error: bidi(err.message) }), 'error')
    }
  } else {
    state.draft.selection = selection
    emit('draft')
  }
}

export async function setPermission(mode) {
  if (state.route.type === 'thread' && activeSummary()) {
    const s = activeSummary()
    const prev = s.permissionMode
    s.permissionMode = mode
    emit('active:summary', s)
    try {
      await api.patchThread(s.id, { permissionMode: mode })
    } catch (err) {
      s.permissionMode = prev
      emit('active:summary', s)
      toast(t('actions.permission.changeFailed', { error: bidi(err.message) }), 'error')
    }
  } else {
    state.draft.permissionMode = mode
    emit('draft')
  }
}

export async function renameThread(id, title) {
  const th = threadById(id)
  const clean = title.trim()
  if (!th || !clean || clean === th.title) return
  try {
    await api.patchThread(id, { title: clean })
  } catch (err) {
    toast(t('actions.thread.renameFailed', { error: bidi(err.message) }), 'error')
  }
}

export async function deleteThread(id) {
  const shouldConfirm = state.settings
    ? state.settings.confirmDeleteThread !== false
    : state.ui.confirmDeleteThread !== false
  if (shouldConfirm) {
    const th = threadById(id)
    const { confirmed, neverAsk } = await confirmDeleteThreadModal(th)
    if (!confirmed) return
    if (neverAsk) {
      setConfirmDeleteThread(false)
      saveSettings({ confirmDeleteThread: false })
    }
  }
  try {
    await api.deleteThread(id)
    onThreadGone(id)
  } catch (err) {
    toast(t('actions.thread.deleteFailed', { error: bidi(err.message) }), 'error')
  }
}

export function onThreadGone(id) {
  state.threads = state.threads.filter((th) => th.id !== id)
  emit('threads')
  pruneHistory(id)
  if (state.activeThreadId === id) navigate({ type: 'new', projectId: state.route.projectId || null }, { push: false })
}

export async function settleThread(id) {
  try {
    await api.settleThread(id)
  } catch (err) {
    toast(t('actions.thread.settleFailed', { error: bidi(err.message) }), 'error')
  }
}

export async function reopenThread(id) {
  try {
    await api.patchThread(id, { status: 'idle' })
  } catch (err) {
    toast(t('actions.thread.reopenFailed', { error: bidi(err.message) }), 'error')
  }
}

export async function decide(approvalId, approved) {
  try {
    const a = await api.decide(approvalId, approved)
    if (a && state.detail) {
      const list = state.detail.approvals
      const i = list.findIndex((x) => x.id === a.id)
      if (i >= 0) list[i] = a
      emit('approval', a)
    }
  } catch (err) {
    toast(t('actions.approval.failed', { error: bidi(err.message) }), 'error')
  }
}

export async function answerQuestion(questionId, { threadId = null, answers = [], dismissed = false } = {}) {
  try {
    await api.answerQuestion(questionId, { answers, dismissed })
    const tid = threadId || state.activeThreadId
    if (tid && state.pendingQuestions[tid]) {
      const next = state.pendingQuestions[tid].filter((q) => q.id !== questionId)
      if (next.length) state.pendingQuestions[tid] = next
      else delete state.pendingQuestions[tid]
      if (state.detail && state.detail.summary.id === tid) {
        state.detail.pendingQuestions = next.slice()
      }
      emit('questions', tid)
    }
    return true
  } catch (err) {
    toast(t('actions.question.failed', { error: bidi(err.message) }), 'error')
    return false
  }
}

export async function addProject(name, path, icon = null) {
  const p = path.trim()
  const n = name.trim() || basename(p)
  if (!p) throw new Error(t('actions.project.pathRequired'))
  const project = await api.createProject(n, p, icon)
  if (project && !state.projects.some((x) => x.id === project.id)) {
    state.projects.push(project)
    emit('projects')
  }
  return project
}

export async function updateProject(id, body) {
  const project = await api.updateProject(id, body)
  if (project) {
    const i = state.projects.findIndex((p) => p.id === project.id)
    if (i >= 0) state.projects[i] = project
    emit('projects')
  }
  return project
}

export function fileManagerName() {
  return state.host?.fileManager || t('actions.fileManager.default')
}

export async function deleteProject(id) {
  try {
    await api.deleteProject(id)
    state.projects = state.projects.filter((p) => p.id !== id)
    emit('projects')
  } catch (err) {
    toast(t('actions.project.removeFailed', { error: bidi(err.message) }), 'error')
  }
}

export async function addScript(projectId, name, command) {
  const project = await api.addProjectScript(projectId, name.trim(), command.trim())
  if (project) {
    const i = state.projects.findIndex((p) => p.id === project.id)
    if (i >= 0) state.projects[i] = project
    emit('projects')
  }
  return project
}

export async function runTerminal(command, cwd = contextCwd()) {
  const cmd = command.trim()
  if (!cmd) return
  if (!state.ui.terminalDrawer) setUI({ terminalDrawer: true })
  emit('terminal:exec', { command: cmd, cwd })
}

export async function openExplorer(path = contextCwd()) {
  try {
    await api.openExplorer(path)
  } catch (err) {
    toast(t('actions.explorer.openFailed', { error: bidi(err.message) }), 'error')
  }
}

let settingsSeq = 0
let settingsChain = Promise.resolve()

export function saveSettings(patch) {
  if (!state.settings) return Promise.resolve()
  const seq = ++settingsSeq
  const next = { ...state.settings, ...patch }
  const prev = state.settings
  state.settings = next
  emit('settings')

  const task = settingsChain.then(async () => {
    try {
      const saved = await api.saveSettings(next)
      // Only adopt the server copy when no newer optimistic edit has been queued.
      if (saved && seq === settingsSeq) {
        state.settings = saved
        emit('settings')
      }
    } catch (err) {
      if (seq === settingsSeq) {
        state.settings = prev
        emit('settings')
      }
      toast(t('actions.settings.saveFailed', { error: bidi(err.message) }), 'error')
    }
  })
  settingsChain = task.catch(() => {})
  return task
}

export function openSettings(tab = 'providers', extra = {}) {
  setUI({ settings: true, settingsTab: tab, ...extra })
}

export function toggleUI(key) {
  setUI({ [key]: !state.ui[key] })
}

export function toggleCollapsed(key) {
  const c = { ...state.ui.collapsed, [key]: !state.ui.collapsed[key] }
  saveJSON('sc.collapsed', c)
  setUI({ collapsed: c })
}
