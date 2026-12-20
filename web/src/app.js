// src/app.js — wires store, API/WebSocket and components together; binds
// keyboard shortcuts (Ctrl+K, Esc, Alt+Left/Right) and offline handling.

import { api, socket } from './core/api.js'
import {
  BOOT_HINT_KEY, initI18n, setLocale, onLocaleChange, applyStaticI18n, t, has, bidi,
} from './core/i18n.js'
import {
  state, on, emit, setUI, applySnapshot, applyServerEvent, setConnection, threadById, activeSummary, isRunning,
  isChatMode, isChatThread,
} from './core/store.js'
import { navigate, goBack, goForward, onThreadGone } from './core/actions.js'
import { toast, closePopover, hasPopover } from './core/util.js'
import { mountSidebar } from './components/sidebar.js'
import { mountTopbar } from './components/topbar.js'
import { mountChat } from './components/chat.js'
import { mountComposer } from './components/composer.js'
import { mountInfoCard } from './components/infoCard.js'
import { mountSettings } from './components/modals/settingsModal.js'
import { mountDiffDrawer, mountTerminalDrawer, mountPalette } from './components/drawers.js'
import { mountHubView, HUB_META } from './components/hubView.js'
import { mountContextMenu, closeContextMenu, hasContextMenu } from './components/contextMenu.js'
import { closeTopModal, hasModal } from './components/modals/modal.js'
import { openOwnerPortal } from './components/modals/ownerModal.js'
import { applyAppearance, applySidebarGlass } from './lib/backgrounds.js'
import { syncEmailBlurGlobal } from './components/modals/authFlowModal.js'

const $id = (id) => document.getElementById(id)

function parseHash() {
  try { decodeURIComponent(location.hash) } catch { return null }
  const m = location.hash.match(/^#\/thread\/([^/?#]+)/)
  if (m) return { type: 'thread', id: decodeURIComponent(m[1]) }
  const h = location.hash.match(/^#\/hub\/([^/?#]+)/)
  if (h) {
    const id = decodeURIComponent(h[1])
    if (Object.hasOwn(HUB_META, id)) return { type: 'hub', hub: id }
  }
  const p = location.hash.match(/^#\/new(?:\/([^/?#]+))?/)
  if (p) return { type: 'new', projectId: p[1] ? decodeURIComponent(p[1]) : null }
  return null
}

function writeHash(route) {
  const hash = route.type === 'thread'
    ? `#/thread/${encodeURIComponent(route.id)}`
    : route.type === 'hub'
      ? `#/hub/${encodeURIComponent(route.hub)}`
      : `#/new${route.projectId ? '/' + encodeURIComponent(route.projectId) : ''}`
  if (location.hash !== hash) history.replaceState(null, '', hash)
}

function readBootHint() {
  try {
    const raw = localStorage.getItem(BOOT_HINT_KEY)
    if (!raw) return 'auto'
    const parsed = JSON.parse(raw)
    return parsed && typeof parsed.pref === 'string' ? parsed.pref : 'auto'
  } catch {
    return 'auto'
  }
}

function syncLocaleFromSettings() {
  if (!state.settings) return
  void setLocale(state.settings.locale || 'en')
}

function applySettingsPreferences() {
  const s = state.settings
  const doc = document.documentElement
  doc.classList.toggle('reduced', !!s?.reducedMotion)
  doc.classList.toggle('compact', !!s?.compactDensity)
  doc.classList.toggle('diff-wrap', !!s?.diffWrapLines)
  const chatPx = Number.isFinite(s?.chatFontSize) ? Math.max(13, Math.min(18, s.chatFontSize)) : 15
  doc.style.setProperty('--chat-font-size', `${chatPx}px`)
  applyAppearance(s)
  syncEmailBlurGlobal()
  syncLocaleFromSettings()
}

function notifyThreadEvent(threadId, kind, fallbackMsg) {
  const s = state.settings
  const th = threadById(threadId)
  const rawTitle = th?.title || t('app.notify.untitledThread')
  const safeTitle = bidi(rawTitle)
  const isCurrent = state.route.type === 'thread' && state.activeThreadId === threadId
  const hidden = document.hidden

  if (s?.inAppNotifications !== false && (!isCurrent || hidden)) {
    const msg = kind === 'error'
      ? t('app.notify.runError', { title: safeTitle })
      : kind === 'approval'
        ? t('app.notify.approvalNeeded', { title: safeTitle })
        : kind === 'question'
          ? t('app.notify.questionNeeded', { title: safeTitle })
          : t('app.notify.runFinished', { title: safeTitle })
    toast(msg || fallbackMsg, kind === 'error' ? 'error' : (kind === 'approval' || kind === 'question') ? 'info' : 'ok', 4200)
  }

  if (s?.desktopNotifications && hidden && typeof Notification !== 'undefined' && Notification.permission === 'granted') {
    const appName = t('app.title')
    const heading = kind === 'error'
      ? t('app.desktopNotify.runFailed', { app: appName })
      : kind === 'approval'
        ? t('app.desktopNotify.approvalNeeded', { app: appName })
        : kind === 'question'
          ? t('app.desktopNotify.questionNeeded', { app: appName })
          : t('app.desktopNotify.runFinished', { app: appName })
    try {
      const n = new Notification(heading, { body: safeTitle, tag: `sc-${kind}-${threadId}` })
      n.onclick = () => {
        try { window.focus() } catch { /* ignore */ }
        if (threadById(threadId)) navigate({ type: 'thread', id: threadId })
        n.close()
      }
    } catch { /* ignore */ }
  }
}

function syncDocumentTitle() {
  const appTitle = t('app.title')
  if (state.route.type === 'hub') {
    const hubId = state.route.hub
    const meta = HUB_META[hubId]
    if (meta) {
      const key = meta.labelKey || `hub.${hubId}.title`
      const page = has(key) ? t(key) : meta.label
      document.title = t('app.docTitle.withPage', { page, app: appTitle })
    } else {
      document.title = appTitle
    }
    return
  }
  const s = state.route.type === 'thread' ? activeSummary() : null
  document.title = s && s.title
    ? t('app.docTitle.withPage', { page: bidi(s.title), app: appTitle })
    : appTitle
}

function hotSwapStyles() {
  const stamp = Date.now()
  for (const link of document.querySelectorAll('link[rel="stylesheet"]')) {
    const href = link.getAttribute('href')
    if (!href) continue
    const clean = href.split('?')[0]
    link.setAttribute('href', `${clean}?v=${stamp}`)
  }
}

function mountDesktopChrome() {
  if (!window.__STAR_DESKTOP__ || !window.__starDesktop) return
  document.documentElement.classList.add('is-desktop')
  applySidebarGlass()

  // Seamless drag (after 4px threshold so double-click maximize never gets eaten)
  // across both the sidebar header and custom topbar.
  const bindDragRegion = (el) => {
    if (!el) return
    el.classList.add('drag-region')

    el.addEventListener('dblclick', (e) => {
      if (e.target.closest('button, a, input, textarea, [contenteditable="true"], .capsule, .win-controls')) return
      if (e.target.closest('.crumb-title') && state.route.type === 'thread') return
      e.preventDefault()
      window.__starDesktop.toggleMaximize()
    })

    el.addEventListener('mousedown', (e) => {
      if (e.button !== 0 || e.detail > 1) return
      if (e.target.closest('button, a, input, textarea, [contenteditable="true"], .capsule, .win-controls')) return
      if (e.target.closest('.crumb-title') && state.route.type === 'thread') return

      const sx = e.screenX
      const sy = e.screenY
      let started = false
      const cleanup = () => {
        window.removeEventListener('mousemove', onMove, true)
        window.removeEventListener('mouseup', cleanup, true)
        window.removeEventListener('blur', cleanup)
      }
      const onMove = (mv) => {
        if (started) return
        if (Math.hypot(mv.screenX - sx, mv.screenY - sy) >= 4) {
          started = true
          cleanup()
          window.__starDesktop.drag()
        }
      }
      window.addEventListener('mousemove', onMove, true)
      window.addEventListener('mouseup', cleanup, true)
      window.addEventListener('blur', cleanup)
    })
  }
  bindDragRegion($id('topbar'))
  bindDragRegion(document.querySelector('#sidebar .sb-head'))

  // Also allow dragging / double-clicking the outer frame bezel around the floating main canvas
  // (critical when maximized so slamming the pointer to y=0 still Aero-Snap drags or restores).
  const appEl = $id('app')
  if (appEl) {
    appEl.addEventListener('dblclick', (e) => {
      if (e.target !== appEl) return
      e.preventDefault()
      window.__starDesktop.toggleMaximize()
    })
    appEl.addEventListener('mousedown', (e) => {
      if (e.target !== appEl || e.button !== 0 || e.detail > 1) return
      e.preventDefault()
      const sx = e.screenX
      const sy = e.screenY
      let started = false
      const cleanup = () => {
        window.removeEventListener('mousemove', onMove, true)
        window.removeEventListener('mouseup', cleanup, true)
        window.removeEventListener('blur', cleanup)
      }
      const onMove = (mv) => {
        if (started) return
        if (Math.hypot(mv.screenX - sx, mv.screenY - sy) >= 4) {
          started = true
          cleanup()
          window.__starDesktop.drag()
        }
      }
      window.addEventListener('mousemove', onMove, true)
      window.addEventListener('mouseup', cleanup, true)
      window.addEventListener('blur', cleanup)
    })
  }

  // 8-direction invisible edge resize handles for the frameless desktop window.
  const edges = ['n', 's', 'e', 'w', 'nw', 'ne', 'sw', 'se']
  const frame = document.createElement('div')
  frame.className = 'win-resize-layer'
  frame.setAttribute('aria-hidden', 'true')
  for (const dir of edges) {
    const h = document.createElement('div')
    h.className = `win-resize win-resize-${dir}`
    h.addEventListener('mousedown', (e) => {
      if (e.button !== 0) return
      e.preventDefault()
      e.stopPropagation()
      window.__starDesktop.resize(dir)
    })
    frame.appendChild(h)
  }
  document.body.appendChild(frame)
}

function mount() {
  const sidebar = mountSidebar($id('sidebar'))
  mountTopbar($id('topbar'))
  mountDesktopChrome()
  mountChat({
    main: $id('main'),
    scroller: $id('chat-scroll'),
    column: $id('chat'),
    heroSub: $id('hero-sub'),
  })
  mountComposer({ heroSlot: $id('hero-composer-slot'), dockSlot: $id('composer-dock') })
  mountHubView($id('hub-view'))
  mountInfoCard($id('info-card'))
  mountDiffDrawer($id('diff-drawer'))
  mountTerminalDrawer($id('terminal-drawer'))
  mountSettings()
  mountPalette()
  mountContextMenu()
  return { sidebar }
}

function bindKeys({ sidebar }) {
  // Disable Windows/Chromium middle-click 360-degree autoscroll pan so vertical panes stay locked to up/down.
  document.addEventListener('mousedown', (e) => {
    if (e.button === 1) e.preventDefault()
  }, true)

  document.addEventListener('keydown', (e) => {
    const mod = e.ctrlKey || e.metaKey
    const keyLower = typeof e.key === 'string' ? e.key.toLowerCase() : ''
    const isK = keyLower === 'k' || e.code === 'KeyK'
    const isF = keyLower === 'f' || e.code === 'KeyF'
    const isO = keyLower === 'o' || e.code === 'KeyO'

    if (hasModal() && e.key !== 'Escape' && !(state.ui.palette && mod && isK)) return

    if (mod && !e.shiftKey && !e.altKey && isK) {
      e.preventDefault()
      closePopover()
      setUI({ palette: !state.ui.palette })
      return
    }

    if (mod && e.shiftKey && isF) {
      e.preventDefault()
      sidebar.focusSearch()
      return
    }

    if (mod && e.shiftKey && !e.altKey && isO) {
      e.preventDefault()
      closePopover()
      openOwnerPortal()
      return
    }

    if (e.altKey && !mod && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      e.preventDefault()
      if (e.key === 'ArrowLeft') goBack()
      else goForward()
      return
    }

    if (mod && !e.shiftKey && !e.altKey && (e.key === '`' || e.code === 'Backquote')) {
      if (isChatMode()) return
      e.preventDefault()
      setUI({ terminalDrawer: !state.ui.terminalDrawer })
      return
    }

    if (e.key === 'Escape') {
      if (hasContextMenu()) { e.preventDefault(); closeContextMenu(); return }
      if (hasPopover()) { e.preventDefault(); closePopover(); return }
      if (hasModal()) { e.preventDefault(); closeTopModal(); return }
      if (state.ui.sidebarOpen) { setUI({ sidebarOpen: false }); return }
      if (state.ui.infoCard) { setUI({ infoCard: false }); return }
      if (state.ui.diffDrawer) { setUI({ diffDrawer: false }); return }
    }
  })
}

function bindSocket() {
  let helloCount = 0
  let offlineToastShown = false
  let pendingReload = false

  socket.onStatus((s) => {
    setConnection(s)
    if (s === 'offline' && state.booted && !offlineToastShown) {
      offlineToastShown = true
      toast(t('app.socket.lost'), 'error', 5000)
    }
  })

  socket.onEvent((ev) => {
    if (ev.type === 'reload_ui') {
      if (ev.css_only) {
        hotSwapStyles()
      } else if (isRunning()) {
        pendingReload = true
      } else {
        location.reload()
      }
      return
    }
    applyServerEvent(ev)
    if (ev.type === 'run_finished') {
      notifyThreadEvent(ev.thread_id, 'done', t('app.notify.fallback.runFinished'))
      if (
        !isChatMode() &&
        state.settings?.autoOpenDiffOnFinish &&
        ev.thread_id === state.activeThreadId &&
        !state.ui.diffDrawer
      ) {
        const th = threadById(ev.thread_id)
        if (th && !isChatThread(th) && (th.projectId || th.worktreePath)) setUI({ diffDrawer: true })
      }
    } else if (ev.type === 'run_error') {
      notifyThreadEvent(ev.thread_id, 'error', t('app.notify.fallback.runFailed'))
    } else if (ev.type === 'approval_updated' && ev.approval?.state === 'pending') {
      notifyThreadEvent(ev.approval.threadId, 'approval', t('app.notify.fallback.approvalNeeded'))
    } else if (ev.type === 'question_prompt' && ev.prompt?.threadId) {
      notifyThreadEvent(ev.prompt.threadId, 'question', t('app.notify.fallback.questionNeeded'))
    } else if (ev.type === 'update_available' && ev.update?.updateAvailable) {
      const rawVer = ev.update.latestVersion || ev.update.latestTag
      const ver = rawVer ? bidi(rawVer) : t('app.update.newBuild')
      toast(t('app.update.available', { version: ver }), 'info', 6000)
    }
    if (pendingReload && (ev.type === 'run_finished' || ev.type === 'run_error')) {
      pendingReload = false
      setTimeout(() => location.reload(), 120)
    }
    if (ev.type === 'hello') {
      helloCount++
      if (helloCount > 1 || offlineToastShown) {
        if (offlineToastShown) toast(t('app.socket.reconnected'), 'ok', 2000)
        offlineToastShown = false
        // Resync the open thread after a reconnect.
        if (state.route.type === 'thread' && state.activeThreadId) {
          if (threadById(state.activeThreadId)) navigate(state.route, { push: false })
          else onThreadGone(state.activeThreadId)
        }
      }
      if (state.activeThreadId) socket.subscribeThread(state.activeThreadId)
    }
  })

  on('thread:deleted', (id) => onThreadGone(id))
  socket.connect()
}

async function boot() {
  await initI18n(readBootHint())

  const refs = mount()
  bindKeys(refs)

  onLocaleChange((code) => {
    closePopover()
    closeContextMenu()
    applyStaticI18n(document)
    syncDocumentTitle()
    emit('locale', code)
  })

  on('settings', applySettingsPreferences)
  on('route', (r) => { writeHash(r); syncDocumentTitle() })
  on('active', syncDocumentTitle)
  on('active:summary', syncDocumentTitle)

  bindSocket()

  try {
    const snap = await api.bootstrap()
    if (!state.booted) applySnapshot(snap)
  } catch (err) {
    if (!state.booted) {
      setConnection('offline')
      toast(t('app.boot.unreachable'), 'error', 5200)
    }
  }

  syncLocaleFromSettings()
  applySettingsPreferences()
  const initial = parseHash()
  if (initial && initial.type === 'thread' && (!state.booted || threadById(initial.id))) {
    navigate(initial)
  } else {
    navigate(initial && initial.type !== 'thread' ? initial : { type: 'new', projectId: null })
  }

  // If boot failed, keep retrying the snapshot until the daemon comes up.
  if (!state.booted) {
    const retry = async () => {
      if (state.booted) return
      try {
        const snapshot = await api.bootstrap()
        if (state.booted) return
        applySnapshot(snapshot)
        if (state.route.type === 'thread') navigate(state.route, { push: false })
      } catch { setTimeout(retry, 4000) }
    }
    setTimeout(retry, 4000)
  }
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot)
else boot()
