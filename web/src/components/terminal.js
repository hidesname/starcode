// src/components/terminal.js — real interactive xterm.js CLI drawer backed by
// native Windows ConPTY over /ws/terminal, with multiple tabs, shell switcher,
// live drag-to-resize, fit-to-container, web links, and smart clipboard handling.

import { state, on, setUI, contextCwd, saveJSON } from '../core/store.js'
import { api } from '../core/api.js'
import { icon, esc, el, basename, clamp, copyText, openDropdown, armed, toast } from '../core/util.js'

const XTERM_THEME = {
  background: '#0b0b0b',
  foreground: '#e4e4e4',
  cursor: '#f2f2f2',
  cursorAccent: '#0b0b0b',
  selectionBackground: 'rgba(82, 155, 255, 0.30)',
  selectionForeground: '#ffffff',
  black: '#1a1a1a',
  red: '#f87171',
  green: '#4ade80',
  yellow: '#fbbf24',
  blue: '#60a5fa',
  magenta: '#c084fc',
  cyan: '#22d3ee',
  white: '#d4d4d4',
  brightBlack: '#666666',
  brightRed: '#fca5a5',
  brightGreen: '#86efac',
  brightYellow: '#fde68a',
  brightBlue: '#93c5fd',
  brightMagenta: '#d8b4fe',
  brightCyan: '#67e8f9',
  brightWhite: '#ffffff',
}

let termController = null

export function getTerminalController() {
  return termController
}

export function mountTerminalDrawer(root) {
  let shells = [
    { id: 'powershell', label: 'PowerShell' },
    { id: 'cmd', label: 'Command Prompt' },
  ]
  let defaultShell = 'powershell'
  let nextTabNum = 1
  const tabs = [] // { id, num, shellId, label, cwd, el, term, fit, ws, alive, pendingCmds: string[] }
  let activeId = null
  let expanded = false

  const savedHeight = (() => {
    try { return Number(JSON.parse(localStorage.getItem('sc.termHeight'))) || 300 } catch { return 300 }
  })()
  let drawerHeight = clamp(savedHeight, 170, Math.max(300, Math.round(innerHeight * 0.75)))

  root.innerHTML = `
    <div class="term-resizer" data-resizer title="Drag to resize terminal"></div>
    <div class="term-head">
      <div class="term-tabs" data-tabs role="tablist" aria-label="Terminal sessions"></div>
      <div class="term-new-group">
        <button type="button" class="icon-btn xs" data-act="new" title="New terminal tab" aria-label="New terminal tab">${icon('plus')}</button>
        <button type="button" class="icon-btn xs" data-act="shell-menu" title="Choose shell" aria-label="Choose shell">${icon('chevron-down')}</button>
      </div>
      <span class="grow"></span>
      <span class="term-cwd truncate" data-cwd></span>
      <div class="term-controls">
        <button type="button" class="icon-btn xs" data-act="clear" title="Clear terminal (Ctrl+L)" aria-label="Clear terminal">${icon('trash')}</button>
        <button type="button" class="icon-btn xs" data-act="restart" title="Restart shell" aria-label="Restart shell">${icon('refresh')}</button>
        <button type="button" class="icon-btn xs" data-act="expand" title="Expand height" aria-label="Toggle terminal height">${icon('arrow-up')}</button>
        <button type="button" class="icon-btn xs" data-act="close" title="Close terminal (Ctrl+\`)" aria-label="Close terminal">${icon('x')}</button>
      </div>
    </div>
    <div class="term-stage" data-stage></div>
  `

  const resizer = root.querySelector('[data-resizer]')
  const tabsBar = root.querySelector('[data-tabs]')
  const stage = root.querySelector('[data-stage]')
  const cwdEl = root.querySelector('[data-cwd]')
  const expandBtn = root.querySelector('[data-act="expand"]')

  api.terminalShells().then((list) => {
    if (Array.isArray(list) && list.length) {
      shells = list
      const pref = state.settings?.terminalDefaultShell
      defaultShell = pref && list.some((s) => s.id === pref) ? pref : list[0].id
    }
  }).catch(() => {})

  function activeTab() {
    return tabs.find((t) => t.id === activeId) || null
  }

  const maxDrawerHeight = () => {
    const parentH = root.parentElement?.clientHeight || innerHeight
    return Math.max(220, Math.min(Math.round(parentH * 0.78), parentH - 110))
  }

  function applyHeight() {
    const cap = maxDrawerHeight()
    if (expanded) {
      root.style.height = `${Math.min(cap, Math.round((root.parentElement?.clientHeight || innerHeight) * 0.68))}px`
    } else {
      root.style.height = `${clamp(drawerHeight, 170, cap)}px`
    }
    expandBtn.classList.toggle('is-expanded', expanded)
    expandBtn.title = expanded ? 'Restore height' : 'Expand height'
  }

  function fitActive() {
    const t = activeTab()
    if (!t || !state.ui.terminalDrawer) return
    try {
      t.fit.fit()
      sendResize(t)
    } catch { /* ignore while hidden */ }
  }

  function sendResize(tab) {
    if (!tab.ws || tab.ws.readyState !== WebSocket.OPEN) return
    const cols = tab.term.cols || 100
    const rows = tab.term.rows || 24
    tab.ws.send(JSON.stringify({ type: 'resize', cols, rows }))
  }

  function sendInput(tab, data) {
    if (!data) return
    if (tab.ws && tab.ws.readyState === WebSocket.OPEN) {
      tab.ws.send(JSON.stringify({ type: 'input', data }))
    }
  }

  function wsUrl(tab) {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:'
    const params = new URLSearchParams()
    if (tab.sshHostId) {
      params.set('sshHostId', tab.sshHostId)
    } else {
      if (tab.shellId) params.set('shell', tab.shellId)
      if (tab.cwd) params.set('cwd', tab.cwd)
    }
    params.set('cols', String(tab.term.cols || 100))
    params.set('rows', String(tab.term.rows || 24))
    return `${proto}//${location.host}/ws/terminal?${params.toString()}`
  }

  function connectTab(tab) {
    if (tab.ws) {
      try { tab.ws.close() } catch { /* ignore */ }
      tab.ws = null
    }
    tab.alive = false
    const ws = new WebSocket(wsUrl(tab))
    ws.binaryType = 'arraybuffer'
    tab.ws = ws

    ws.addEventListener('open', () => {
      if (tab.ws !== ws) return
      tab.alive = true
      sendResize(tab)
      renderTabs()
    })

    ws.addEventListener('message', (ev) => {
      if (tab.ws !== ws) return
      if (ev.data instanceof ArrayBuffer) {
        tab.term.write(new Uint8Array(ev.data))
        return
      }
      let msg
      try { msg = JSON.parse(ev.data) } catch { return }
      if (msg.type === 'ready') {
        if (msg.shell) tab.label = msg.shell
        if (msg.cwd) tab.cwd = msg.cwd
        tab.alive = true
        renderTabs()
        renderCwd()
        if (tab.pendingCmds.length) {
          const cmds = tab.pendingCmds.splice(0)
          setTimeout(() => {
            if (tab.ws !== ws || !tab.alive) return
            for (const c of cmds) sendInput(tab, `${c}\r`)
          }, 260)
        }
      } else if (msg.type === 'exit') {
        tab.alive = false
        tab.term.write(`\r\n\x1b[90m[Process exited with code ${msg.code ?? 0} — press Enter to restart]\x1b[0m\r\n`)
        renderTabs()
      } else if (msg.type === 'error') {
        tab.alive = false
        tab.term.write(`\r\n\x1b[31m${msg.message || 'Terminal error'}\x1b[0m\r\n`)
        renderTabs()
      }
    })

    ws.addEventListener('close', () => {
      if (tab.ws !== ws) return
      const wasAlive = tab.alive
      tab.alive = false
      tab.ws = null
      if (wasAlive) {
        tab.term.write('\r\n\x1b[90m[Disconnected — press Enter to reconnect]\x1b[0m\r\n')
      }
      renderTabs()
    })
  }

  function termPrefs() {
    const s = state.settings
    return {
      shell: s?.terminalDefaultShell || '',
      fontSize: Number.isFinite(s?.terminalFontSize) ? clamp(s.terminalFontSize, 11, 18) : 13,
      cursorStyle: ['bar', 'block', 'underline'].includes(s?.terminalCursorStyle) ? s.terminalCursorStyle : 'bar',
      cursorBlink: s?.terminalCursorBlink !== false,
      scrollback: Number.isFinite(s?.terminalScrollback) ? clamp(s.terminalScrollback, 500, 50000) : 5000,
    }
  }

  function applyTerminalSettings() {
    const prefs = termPrefs()
    if (prefs.shell && shells.some((sh) => sh.id === prefs.shell)) {
      defaultShell = prefs.shell
    }
    for (const t of tabs) {
      t.term.options.fontSize = prefs.fontSize
      t.term.options.cursorStyle = prefs.cursorStyle
      t.term.options.cursorBlink = prefs.cursorBlink
      t.term.options.scrollback = prefs.scrollback
    }
    requestAnimationFrame(fitActive)
  }

  function createTab({ shellId = null, cwd = contextCwd(), initialCommand = null, sshHost = null } = {}) {
    if (!window.Terminal || !window.FitAddon) {
      toast('xterm.js assets failed to load', 'error')
      return null
    }
    const prefs = termPrefs()
    const chosenShell = shellId || (prefs.shell && shells.some((sh) => sh.id === prefs.shell) ? prefs.shell : defaultShell)
    const id = `term-${Date.now()}-${nextTabNum}`
    const num = nextTabNum++
    const shellMeta = shells.find((s) => s.id === chosenShell) || shells[0]
    const pane = el(`<div class="term-pane" data-pane="${esc(id)}"></div>`)
    stage.appendChild(pane)

    const term = new window.Terminal({
      theme: XTERM_THEME,
      fontFamily: "'JetBrains Mono', 'Cascadia Code', 'Cascadia Mono', Consolas, 'Courier New', monospace",
      fontSize: prefs.fontSize,
      lineHeight: 1.28,
      letterSpacing: 0,
      cursorBlink: prefs.cursorBlink,
      cursorStyle: prefs.cursorStyle,
      cursorWidth: 2,
      scrollback: prefs.scrollback,
      smoothScrollDuration: 90,
      allowProposedApi: true,
      macOptionIsMeta: true,
      windowsMode: false,
    })

    const fit = new window.FitAddon.FitAddon()
    term.loadAddon(fit)
    if (window.WebLinksAddon?.WebLinksAddon) {
      term.loadAddon(new window.WebLinksAddon.WebLinksAddon((_ev, uri) => {
        window.open(uri, '_blank', 'noopener,noreferrer')
      }))
    }
    term.open(pane)

    const tab = {
      id,
      num,
      sshHostId: sshHost ? sshHost.id : null,
      shellId: sshHost ? null : (shellMeta?.id || chosenShell),
      label: sshHost ? `${sshHost.username}@${sshHost.name}` : (shellMeta?.label || 'PowerShell'),
      cwd: sshHost ? `ssh://${sshHost.username}@${sshHost.host}:${sshHost.port}` : (cwd || null),
      el: pane,
      term,
      fit,
      ws: null,
      alive: false,
      pendingCmds: initialCommand ? [initialCommand] : [],
    }
    if (sshHost) {
      term.write(`\x1b[90mConnecting to ${sshHost.username}@${sshHost.host}:${sshHost.port}…\x1b[0m\r\n`)
    }

    // Smart clipboard shortcuts: Ctrl+C copies when text is selected, otherwise sends real SIGINT.
    term.attachCustomKeyEventHandler((ev) => {
      if (ev.type !== 'keydown') return true
      const mod = ev.ctrlKey || ev.metaKey
      const k = ev.key.toLowerCase()
      if (mod && !ev.altKey && k === 'c' && (ev.shiftKey || term.hasSelection())) {
        const text = term.getSelection()
        if (text) {
          copyText(text)
          term.clearSelection()
          return false
        }
        return !ev.shiftKey
      }
      if (mod && !ev.altKey && k === 'v') {
        const socket = tab.ws
        navigator.clipboard?.readText?.().then((txt) => {
          if (txt && socket === tab.ws && tab.alive) term.paste(txt)
        }).catch(() => {})
        return false
      }
      if (mod && !ev.shiftKey && !ev.altKey && k === 'l') {
        term.clear()
        return false
      }
      // Allow global Ctrl+K palette and Ctrl+` toggle to bubble out of xterm.
      if (mod && !ev.shiftKey && !ev.altKey && (k === 'k' || ev.key === '`' || ev.code === 'Backquote')) {
        return false
      }
      return true
    })

    term.onData((data) => {
      if (!tab.alive) {
        if (tab.ws?.readyState === WebSocket.CONNECTING) return
        if (data === '\r' || data === '\n') {
          tab.term.reset()
          connectTab(tab)
        }
        return
      }
      sendInput(tab, data)
    })

    term.onResize(({ cols, rows }) => {
      if (tab.ws && tab.ws.readyState === WebSocket.OPEN) {
        tab.ws.send(JSON.stringify({ type: 'resize', cols, rows }))
      }
    })

    tabs.push(tab)
    selectTab(id)
    requestAnimationFrame(() => {
      fitActive()
      connectTab(tab)
      term.focus()
    })
    return tab
  }

  function selectTab(id) {
    activeId = id
    for (const t of tabs) {
      t.el.classList.toggle('active', t.id === id)
    }
    renderTabs()
    renderCwd()
    requestAnimationFrame(() => {
      fitActive()
      activeTab()?.term.focus()
    })
  }

  function closeTab(id) {
    const idx = tabs.findIndex((t) => t.id === id)
    if (idx < 0) return
    const [tab] = tabs.splice(idx, 1)
    if (tab.ws) {
      try { tab.ws.close() } catch { /* ignore */ }
      tab.ws = null
    }
    tab.term.dispose()
    tab.el.remove()
    if (!tabs.length) {
      activeId = null
      setUI({ terminalDrawer: false })
      renderTabs()
      return
    }
    if (activeId === id) {
      const next = tabs[Math.min(idx, tabs.length - 1)]
      selectTab(next.id)
    } else {
      renderTabs()
    }
  }

  function restartActive() {
    const t = activeTab()
    if (!t) { createTab(); return }
    if (!t.sshHostId) t.cwd = contextCwd() || t.cwd
    t.term.reset()
    if (t.sshHostId) t.term.write(`\x1b[90mReconnecting to ${t.label}…\x1b[0m\r\n`)
    connectTab(t)
    t.term.focus()
  }

  function clearActive() {
    const t = activeTab()
    if (!t) return
    t.term.clear()
    t.term.focus()
  }

  function renderTabs() {
    tabsBar.innerHTML = tabs.map((t) => `
      <div class="term-tab${t.id === activeId ? ' active' : ''}" data-tab="${esc(t.id)}" role="tab" aria-selected="${t.id === activeId}" tabindex="0">
        ${icon(t.sshHostId ? 'server' : 'terminal-2', 'ti-xs')}
        <span class="truncate">${esc(t.label)}${tabs.length > 1 && !t.sshHostId ? ` ${t.num}` : ''}</span>
        <button type="button" class="term-tab-x" data-close-tab="${esc(t.id)}" title="Close tab" aria-label="Close tab">${icon('x', 'ti-xs')}</button>
      </div>`).join('')
  }

  function renderCwd() {
    const t = activeTab()
    if (t?.sshHostId) {
      cwdEl.textContent = t.cwd || t.label
      cwdEl.title = t.cwd || t.label
      return
    }
    const p = t?.cwd || contextCwd() || ''
    cwdEl.textContent = p ? basename(p) || p : '~'
    cwdEl.title = p || 'Daemon working directory'
  }

  // Click handlers
  root.addEventListener('click', (e) => {
    const closeBtn = e.target.closest('[data-close-tab]')
    if (closeBtn) {
      e.stopPropagation()
      const targetTab = tabs.find((t) => t.id === closeBtn.dataset.closeTab)
      if (state.settings?.confirmCloseTerminal && targetTab?.alive) {
        if (!armed(closeBtn)) return
      }
      closeTab(closeBtn.dataset.closeTab)
      return
    }
    const tabEl = e.target.closest('[data-tab]')
    if (tabEl) {
      selectTab(tabEl.dataset.tab)
      return
    }
    const actBtn = e.target.closest('[data-act]')
    if (!actBtn) return
    const act = actBtn.dataset.act
    if (act === 'close') setUI({ terminalDrawer: false })
    else if (act === 'new') createTab()
    else if (act === 'clear') clearActive()
    else if (act === 'restart') restartActive()
    else if (act === 'expand') {
      expanded = !expanded
      applyHeight()
      requestAnimationFrame(fitActive)
    } else if (act === 'shell-menu') {
      const items = [
        ...shells.map((s) => ({ value: `shell:${s.id}`, label: s.label, group: 'Local shells' })),
        ...(state.sshHosts || []).map((h) => ({
          value: `ssh:${h.id}`,
          label: h.name,
          sub: `${h.username}@${h.host}:${h.port}`,
          group: 'SSH servers',
        })),
      ]
      const curVal = activeTab()?.sshHostId
        ? `ssh:${activeTab().sshHostId}`
        : `shell:${activeTab()?.shellId || defaultShell}`
      openDropdown(
        actBtn,
        items,
        curVal,
        (val) => {
          if (val.startsWith('ssh:')) {
            const hid = val.slice(4)
            const host = (state.sshHosts || []).find((h) => h.id === hid)
            if (host) createTab({ sshHost: host })
          } else {
            const shellId = val.startsWith('shell:') ? val.slice(6) : val
            defaultShell = shellId
            createTab({ shellId })
          }
        },
        { placement: 'top', align: 'start' },
      )
    }
  })

  // Drag-to-resize top border
  resizer.addEventListener('mousedown', (e) => {
    if (e.button !== 0) return
    e.preventDefault()
    expanded = false
    const startY = e.clientY
    const startH = root.getBoundingClientRect().height
    document.body.classList.add('resizing-term')
    const onMove = (mv) => {
      const next = clamp(Math.round(startH + (startY - mv.clientY)), 170, maxDrawerHeight())
      drawerHeight = next
      root.style.height = `${next}px`
      fitActive()
    }
    const onUp = () => {
      document.body.classList.remove('resizing-term')
      window.removeEventListener('mousemove', onMove)
      window.removeEventListener('mouseup', onUp)
      saveJSON('sc.termHeight', drawerHeight)
      fitActive()
    }
    window.addEventListener('mousemove', onMove)
    window.addEventListener('mouseup', onUp)
  })

  // Auto-fit when window or drawer resizes
  let fitTimer = null
  const ro = new ResizeObserver(() => {
    if (!state.ui.terminalDrawer) return
    clearTimeout(fitTimer)
    fitTimer = setTimeout(fitActive, 24)
  })
  ro.observe(stage)

  function toggle() {
    const open = !!state.ui.terminalDrawer
    root.classList.toggle('hidden', !open)
    if (open) {
      applyHeight()
      if (!tabs.length) {
        createTab()
      } else {
        requestAnimationFrame(() => {
          fitActive()
          activeTab()?.term.focus()
        })
      }
    }
  }

  on('ui', (patch) => { if ('terminalDrawer' in patch) toggle() })
  on('route', renderCwd)
  on('active', renderCwd)
  on('settings', applyTerminalSettings)
  on('terminal:exec', ({ command, cwd }) => {
    if (!command) return
    let t = activeTab()
    if (!t || !t.alive || (cwd && t.cwd && t.cwd !== cwd)) {
      t = createTab({ cwd: cwd || contextCwd(), initialCommand: command })
      return
    }
    sendInput(t, `${command}\r`)
    t.term.focus()
  })

  termController = {
    hasSelection: () => !!activeTab()?.term.hasSelection(),
    copySelection: () => {
      const t = activeTab()
      const s = t?.term.getSelection() || ''
      if (s) { copyText(s); t.term.clearSelection(); return true }
      return false
    },
    paste: async () => {
      const t = activeTab()
      if (!t) return
      try {
        const txt = await navigator.clipboard.readText()
        if (txt) sendInput(t, txt)
      } catch { /* ignore */ }
      t.term.focus()
    },
    selectAll: () => activeTab()?.term.selectAll(),
    clear: clearActive,
    restart: restartActive,
    newTab: () => createTab(),
    openSshTab: (host) => {
      if (!host) return null
      root.classList.remove('hidden')
      applyHeight()
      const tab = createTab({ sshHost: host })
      if (!state.ui.terminalDrawer) setUI({ terminalDrawer: true })
      return tab
    },
  }

  toggle()
}
