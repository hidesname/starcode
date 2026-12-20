// src/components/composer.js — sculpted #1a1a1a composer: auto-growing
// textarea, `+` quick actions, flush split Model | Effort capsule with a
// custom model picker, Stop orb while running and the #004dff Send orb.

import {
  state, on, emit, setUI, composerSelection, composerPermission, modelLabel, modelOf, providerById, effortLevels,
  isRunning, activeSummary, PERMISSION_MODES, PERMISSION_LABEL,
} from '../store.js'
import { send, stop, setSelection, setPermission, openSettings, navigate } from '../actions.js'
import { api, socket } from '../api.js'
import { icon, esc, el, fmtNum, fmtTps, clamp, frame, openPopover, closePopover, hasPopover, repositionPopover, toast } from '../util.js'
import { modelLogoHtml, providerLogoHtml } from '../modelLogos.js'
import {
  openAuthFlowModal, billingMeta, authMethodLabel,
  maskEmailsHtml, redactEmailsPlain, cleanAccountText, handleEmailBlurClick,
} from './authFlowModal.js'

const SLASH_COMMANDS = [
  { cmd: '/subagent', desc: 'Delegate a focused task to a subagent' },
  { cmd: '/plan', desc: 'Outline an approach before editing' },
  { cmd: '/review', desc: 'Review the current changes' },
  { cmd: '/explain', desc: 'Explain how something works' },
  { cmd: '/test', desc: 'Write or run tests' },
  { cmd: '/fix', desc: 'Find and fix a bug' },
  { cmd: '/refactor', desc: 'Restructure without changing behaviour' },
  { cmd: '/commit', desc: 'Draft a commit message' },
  { cmd: '/init', desc: 'Summarize this repo into AGENTS.md' },
]

const PERMISSION_ICON = {
  supervised: 'shield-lock',
  'auto-accept-edits': 'edit',
  'full-access': 'lock-open',
}

const PERMISSION_SHORT = {
  supervised: 'Supervised',
  'auto-accept-edits': 'Auto-accept',
  'full-access': 'Full access',
}

const PERMISSION_DESC = {
  supervised: 'Ask before edits & commands',
  'auto-accept-edits': 'Auto-edit files, ask for shell',
  'full-access': 'Run edits & commands freely',
}

const drafts = new Map()
const routeKey = () => (state.route.type === 'thread' ? `t:${state.route.id}` : `n:${state.route.projectId || ''}`)

const SEND_GLYPH = `<svg class="send-glyph" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 14L21 3"/><path d="M21 3l-6.5 18a.55 .55 0 0 1 -1 0l-3.5 -7l-7 -3.5a.55 .55 0 0 1 0 -1l18 -6.5"/></svg>`
const STOP_GLYPH = `<svg class="stop-glyph" viewBox="0 0 16 16" fill="none" aria-hidden="true"><rect x="3.25" y="3.25" width="9.5" height="9.5" rx="2.4" fill="currentColor"/></svg>`
const CTX_RING_R = 7.2
const CTX_CIRC = +(2 * Math.PI * CTX_RING_R).toFixed(3)

function inferContextWindow(modelId, label) {
  const s = `${modelId || ''} ${label || ''}`.toLowerCase()
  if (/gemini/.test(s)) return 1_000_000
  if (/claude|sonnet|opus|haiku|gpt-5|gpt-6|codex|\bo[134]\b/.test(s)) return 200_000
  return 128_000
}

function estimateMsgTokens(m) {
  let chars = (m.text ? m.text.length : 0) + (m.reasoning ? m.reasoning.length : 0)
  if (m.toolSteps && m.toolSteps.length) {
    for (const s of m.toolSteps) {
      chars += (s.summary ? s.summary.length : 0) + (s.input ? s.input.length : 0) + (s.output ? s.output.length : 0)
    }
  }
  return chars > 0 ? Math.ceil(chars / 4) : 0
}

function fmtPct(p) {
  if (!Number.isFinite(p) || p <= 0) return '0%'
  if (p < 0.1) return '<0.1%'
  if (p < 10) return `${p.toFixed(1)}%`
  return `${Math.round(p)}%`
}

function fmtExact(n) {
  return Math.max(0, Math.round(n || 0)).toLocaleString()
}

function fmtCost(usd) {
  if (!usd || usd <= 0) return ''
  return usd >= 0.01 ? `$${usd.toFixed(2)}` : `$${usd.toFixed(4)}`
}

export function mountComposer({ heroSlot, dockSlot }) {
  const root = el(`
    <div class="composer-wrap">
      <form class="composer" autocomplete="off">
        <label class="sr-only" for="composer-input">Message</label>
        <textarea id="composer-input" rows="1" placeholder="Ask anything. @ files, $ skills, / commands" spellcheck="true"></textarea>
        <div class="composer-chips"></div>
        <div class="composer-bar">
          <div class="composer-left">
            <button type="button" class="plus-orb" aria-haspopup="menu" aria-expanded="false" aria-label="Quick actions" title="Quick actions">${icon('plus')}</button>
            <button type="button" class="perm-btn" data-perm aria-haspopup="menu" aria-expanded="false" title="Choose permission mode"></button>
          </div>
          <span class="grow"></span>
          <div class="model-capsule" role="group" aria-label="Context, model and effort">
            <button type="button" class="ctx-btn" data-ctx data-level="empty" aria-label="Context window" aria-expanded="false">
              <svg class="ctx-ring" viewBox="0 0 20 20" aria-hidden="true">
                <circle class="ctx-ring-track" cx="10" cy="10" r="${CTX_RING_R}" />
                <circle class="ctx-ring-fill" cx="10" cy="10" r="${CTX_RING_R}" stroke-dasharray="${CTX_CIRC}" stroke-dashoffset="${CTX_CIRC}" />
              </svg>
            </button>
            <button type="button" class="mc-model" aria-haspopup="menu" aria-expanded="false" title="Choose model"><span class="mc-logo">${icon('sparkles')}</span><span class="label"></span></button>
            <button type="button" class="mc-effort" aria-haspopup="menu" aria-expanded="false" title="Choose reasoning effort"></button>
          </div>
          <button type="button" class="stop-orb hidden" aria-label="Stop" title="Stop run">${STOP_GLYPH}</button>
          <button type="submit" class="send-orb" aria-label="Send" title="Send (Enter)">${SEND_GLYPH}</button>
        </div>
      </form>
      <div class="composer-meta">
        <button type="button" class="meta-btn" data-host title="Workspace info">${icon('device-desktop')}<span class="truncate" data-hostname></span></button>
      </div>
    </div>`)

  const form = root.querySelector('form')
  const ta = root.querySelector('textarea')
  const chips = root.querySelector('.composer-chips')
  const plus = root.querySelector('.plus-orb')
  const ctxBtn = root.querySelector('[data-ctx]')
  const ctxFill = ctxBtn.querySelector('.ctx-ring-fill')
  const mcModel = root.querySelector('.mc-model')
  const mcEffort = root.querySelector('.mc-effort')
  const stopBtn = root.querySelector('.stop-orb')
  const sendBtn = root.querySelector('.send-orb')
  const hostBtn = root.querySelector('[data-host]')
  const hostName = root.querySelector('[data-hostname]')
  const permBtn = root.querySelector('[data-perm]')

  let currentKey = routeKey()

  // ── Textarea ──
  function grow() {
    ta.style.height = 'auto'
    ta.style.height = `${Math.min(ta.scrollHeight, 240)}px`
    renderSendState()
  }
  ta.addEventListener('input', () => {
    drafts.set(currentKey, ta.value)
    grow()
    frame('ctx-ring', renderContext)
  })
  ta.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return
    if (e.key !== 'Enter') return
    const modEnter = state.settings?.sendKey === 'mod-enter'
    if (modEnter) {
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault()
        submit()
      }
    } else if (!e.shiftKey) {
      e.preventDefault()
      submit()
    }
  })

  form.addEventListener('submit', (e) => { e.preventDefault(); submit() })

  async function submit() {
    const text = ta.value
    if (!text.trim() || state.sending || isRunning()) return
    const keyAtSend = currentKey
    ta.value = ''
    drafts.delete(keyAtSend)
    grow()
    let restoreKey = keyAtSend
    const ok = await send(text, (id) => { restoreKey = `t:${id}` })
    if (!ok) {
      const newer = drafts.get(restoreKey)
      const restored = newer ? `${text}\n${newer}` : text
      drafts.set(restoreKey, restored)
      if (currentKey === restoreKey) {
        ta.value = restored
        grow()
      }
    }
  }

  stopBtn.addEventListener('click', () => stop())

  // ── Model & Effort controls ──
  mcModel.addEventListener('click', () => {
    hideContextPop(true)
    if (mcModel.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    openModelPicker(mcModel)
  })
  mcEffort.addEventListener('click', () => {
    hideContextPop(true)
    if (mcEffort.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    const sel = composerSelection()
    if (!sel) { openSettings('providers'); return }
    openEffortPicker(mcEffort, sel)
  })

  const EFFORT_DESC = {
    Low: 'Fast, light thinking',
    Medium: 'Balanced speed & depth',
    High: 'Deep reasoning',
    Extra: 'Extended thinking budget',
    Max: 'Maximum reasoning depth',
  }

  function openEffortPicker(anchor, sel) {
    const levels = effortLevels(sel)
    const current = sel.effort || 'High'
    const box = el(`
      <div class="effort-picker">
        <div class="effort-picker-head">Reasoning effort</div>
        <div class="effort-picker-list" role="listbox" aria-label="Reasoning effort"></div>
      </div>
    `)
    const listEl = box.querySelector('.effort-picker-list')
    const buttons = []

    for (const lvl of levels) {
      const active = lvl === current
      const desc = EFFORT_DESC[lvl] || ''
      const item = el(`
        <button type="button" class="effort-item" role="menuitemradio" aria-checked="${active}">
          <span class="grow">
            <span class="effort-item-name">${esc(lvl)}</span>
            ${desc ? `<span class="effort-item-sub">${esc(desc)}</span>` : ''}
          </span>
          ${active ? icon('check', 'picker-check') : ''}
        </button>
      `)
      item.addEventListener('click', () => {
        closePopover()
        setSelection({ ...sel, effort: lvl })
      })
      listEl.appendChild(item)
      buttons.push(item)
    }

    let idx = Math.max(0, levels.indexOf(current))
    const onKey = (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        idx = (idx + 1) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        idx = (idx - 1 + buttons.length) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        closePopover()
        ta.focus({ preventScroll: true })
      }
    }
    box.addEventListener('keydown', onKey)
    openPopover(anchor, box, { placement: 'top', align: 'end', className: 'popover-effort' })
    requestAnimationFrame(() => buttons[idx]?.focus({ preventScroll: true }))
  }

  function openModelPicker(anchor) {
    const sel = composerSelection()
    const providers = state.providers.filter((p) => p.enabled)
    const box = el(`
      <div class="picker">
        <div class="picker-head">
          <label class="picker-search">
            ${icon('search')}
            <input type="search" placeholder="Search models…" aria-label="Search models" autocomplete="off" spellcheck="false" />
            <button type="button" class="picker-clear hidden" aria-label="Clear search">${icon('x')}</button>
          </label>
          ${providers.length > 1 ? `<div class="picker-tabs" role="group" aria-label="Filter by provider"></div>` : ''}
        </div>
        <div class="picker-list" role="listbox" aria-label="Models"></div>
        <div class="picker-foot">
          <button type="button" class="menu-item" data-manage>
            ${icon('adjustments')}
            <span class="grow">Manage providers</span>
            ${icon('chevron-right', 'picker-foot-chev')}
          </button>
        </div>
      </div>
    `)

    const searchInput = box.querySelector('.picker-search input')
    const clearBtn = box.querySelector('.picker-clear')
    const tabsEl = box.querySelector('.picker-tabs')
    const listEl = box.querySelector('.picker-list')
    const manageBtn = box.querySelector('[data-manage]')

    let query = ''
    let activeProvider = 'all'
    let focusIndex = -1
    let rowButtons = []

    function pickModel(p, m) {
      if (!p.available) {
        closePopover()
        if (Array.isArray(p.authMethods) && p.authMethods.length) {
          openAuthFlowModal(p, { mode: p.authState === 'expired' ? 'reconnect' : 'connect' })
        } else {
          openSettings('providers')
        }
        return
      }
      closePopover()
      const levels = m.effortLevels && m.effortLevels.length ? m.effortLevels : null
      let effort = sel?.effort || m.defaultEffort || state.settings?.defaultEffort || 'High'
      if (levels && !levels.includes(effort)) effort = m.defaultEffort || levels[levels.length - 1]
      setSelection({ providerId: p.id, modelId: m.id, effort })
    }

    function renderTabs() {
      if (!tabsEl) return
      tabsEl.innerHTML = ''
      const makeTab = (id, html) => {
        const b = el(`<button type="button" class="picker-tab" aria-pressed="${activeProvider === id}">${html}</button>`)
        b.addEventListener('click', () => {
          activeProvider = id
          renderTabs()
          renderList()
          repositionPopover()
          searchInput.focus({ preventScroll: true })
        })
        tabsEl.appendChild(b)
      }
      makeTab('all', '<span>All</span>')
      for (const p of providers) {
        makeTab(p.id, `${providerLogoHtml(p, 'cpu', 'brand-logo-xs')}<span class="truncate">${esc(p.name)}</span>`)
      }
    }

    function setFocus(idx, scroll = true) {
      rowButtons.forEach((b) => b.classList.remove('kbd'))
      if (!rowButtons.length || idx < 0) { focusIndex = -1; return }
      focusIndex = ((idx % rowButtons.length) + rowButtons.length) % rowButtons.length
      const target = rowButtons[focusIndex]
      target.classList.add('kbd')
      if (scroll) target.scrollIntoView({ block: 'nearest' })
    }

    function matchesQuery(p, m, tokens) {
      if (!tokens.length) return true
      const hay = `${m.label || ''} ${m.id || ''} ${p.name || ''}`.toLowerCase()
      return tokens.every((t) => hay.includes(t))
    }

    function renderList() {
      listEl.innerHTML = ''
      rowButtons = []
      focusIndex = -1
      const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
      const visibleProviders = activeProvider === 'all'
        ? providers
        : providers.filter((p) => p.id === activeProvider)

      if (!visibleProviders.length) {
        listEl.appendChild(el(`<div class="picker-empty"><span>No enabled providers</span></div>`))
        return
      }

      let totalMatches = 0
      let renderedGroups = 0

      for (const p of visibleProviders) {
        const matched = p.models.filter((m) => matchesQuery(p, m, tokens))
        if (tokens.length && !matched.length) continue
        const canAuth = Array.isArray(p.authMethods) && p.authMethods.length > 0
        const needsSignIn = !p.available && canAuth
        const status = p.available ? '' : (p.statusDetail || 'Unavailable')
        const bill = billingMeta(p.billingSource)
        const showHeader = activeProvider === 'all' || !!status

        if (showHeader) {
          const activeAcct = (p.accounts || []).find((a) => a.active) || (p.accounts || [])[0]
          const acctTip = redactEmailsPlain(cleanAccountText(activeAcct?.planLabel || activeAcct?.displayName || p.authAccount || ''))
          const header = el(`
            <div class="picker-group${renderedGroups > 0 ? ' spaced' : ''}" title="${esc(acctTip ? `${p.name} · ${acctTip} (${bill.label})` : `${p.name} · ${bill.label}`)}">
              ${providerLogoHtml(p, 'cpu', 'brand-logo-xs')}
              <span class="grow truncate">${esc(p.name)}</span>
              <span class="billing-pill xs ${bill.cls}">${esc(bill.short)}</span>
              ${status
                ? (needsSignIn
                  ? `<button type="button" class="badge ${p.authState === 'pending' ? 'info' : p.authState === 'expired' ? 'danger' : 'warn'} badge-btn" data-open-auth>${esc(shortStatus(p))}</button>`
                  : `<span class="badge warn">${esc(shortStatus(p))}</span>`)
                : `<span class="picker-group-count">${matched.length}</span>`}
            </div>
          `)
          const authBtn = header.querySelector('[data-open-auth]')
          if (authBtn) {
            authBtn.addEventListener('click', (e) => {
              e.stopPropagation()
              closePopover()
              openAuthFlowModal(p, { mode: p.authState === 'expired' ? 'reconnect' : 'connect' })
            })
          }
          listEl.appendChild(header)
        }
        renderedGroups++

        if (!matched.length) {
          listEl.appendChild(el(`<div class="picker-item" aria-disabled="true"><span class="grow"><span class="picker-item-name muted">No models configured</span></span></div>`))
          continue
        }

        for (const m of matched) {
          totalMatches++
          const selected = !!(sel && sel.providerId === p.id && sel.modelId === m.id)
          const label = m.label || m.id
          // Only show raw model id as a quiet second line if the search specifically matched the id (not the label).
          const showSub = tokens.length > 0 && label !== m.id && !tokens.every((t) => label.toLowerCase().includes(t))
          const ctxLabel = m.contextWindow ? fmtNum(m.contextWindow) : ''
          const item = el(`
            <button type="button" class="picker-item" role="menuitemradio" aria-checked="${selected}" ${p.available ? '' : 'aria-disabled="true"'} title="${esc(m.id)}">
              <span class="picker-icon">${modelLogoHtml(m.id, label, p)}</span>
              <span class="grow">
                <span class="picker-item-name truncate">${esc(label)}</span>
                ${showSub ? `<span class="picker-item-sub truncate">${esc(m.id)}</span>` : ''}
              </span>
              ${ctxLabel ? `<span class="picker-ctx">${esc(ctxLabel)}</span>` : ''}
              ${selected ? icon('check', 'picker-check') : ''}
            </button>
          `)
          item.addEventListener('click', () => pickModel(p, m))
          item.addEventListener('pointerenter', () => {
            const idx = rowButtons.indexOf(item)
            if (idx >= 0) setFocus(idx, false)
          })
          listEl.appendChild(item)
          if (p.available) rowButtons.push(item)
        }
      }

      if (!totalMatches && tokens.length) {
        const empty = el(`
          <div class="picker-empty">
            <span>No models match "${esc(query.trim())}"</span>
            <button type="button" class="btn sm btn-ghost" data-reset-q>Clear search</button>
          </div>
        `)
        empty.querySelector('[data-reset-q]').addEventListener('click', () => {
          query = ''
          searchInput.value = ''
          clearBtn.classList.add('hidden')
          renderList()
          repositionPopover()
          searchInput.focus({ preventScroll: true })
        })
        listEl.appendChild(empty)
      } else if (tokens.length && rowButtons.length) {
        setFocus(0, false)
      }
    }

    searchInput.addEventListener('input', () => {
      query = searchInput.value
      clearBtn.classList.toggle('hidden', !query)
      renderList()
      repositionPopover()
    })

    clearBtn.addEventListener('click', () => {
      query = ''
      searchInput.value = ''
      clearBtn.classList.add('hidden')
      renderList()
      repositionPopover()
      searchInput.focus({ preventScroll: true })
    })

    searchInput.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setFocus(focusIndex < 0 ? 0 : focusIndex + 1)
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        setFocus(focusIndex < 0 ? rowButtons.length - 1 : focusIndex - 1)
      } else if (e.key === 'Enter') {
        e.preventDefault()
        const btn = focusIndex >= 0 ? rowButtons[focusIndex] : rowButtons[0]
        if (btn) btn.click()
      } else if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        if (query) {
          query = ''
          searchInput.value = ''
          clearBtn.classList.add('hidden')
          renderList()
          repositionPopover()
        } else {
          closePopover()
          ta.focus({ preventScroll: true })
        }
      }
    })

    manageBtn.addEventListener('click', () => {
      closePopover()
      openSettings('providers')
    })

    renderTabs()
    renderList()
    openPopover(anchor, box, { placement: 'top', align: 'end', className: 'popover-picker' })
    requestAnimationFrame(() => {
      const selectedEl = listEl.querySelector('[aria-checked="true"]')
      if (selectedEl) selectedEl.scrollIntoView({ block: 'nearest' })
      searchInput.focus({ preventScroll: true })
    })
  }

  // ── Quick actions (+) ──
  plus.addEventListener('click', () => {
    hideContextPop(true)
    if (plus.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    openQuickActions()
  })

  function openQuickActions() {
    const box = document.createElement('div')
    box.style.width = '268px'
    const inThread = state.route.type === 'thread'
    const wtOn = !inThread && state.draft.createWorktree
    box.innerHTML = `
      <button type="button" class="menu-item" data-q="attach">${icon('paperclip')}<span class="grow">Attach file path<span class="sub">Reference a file with @path</span></span></button>
      <button type="button" class="menu-item" data-q="worktree">${icon('git-branch')}<span class="grow">${inThread ? 'New worktree thread' : 'Create worktree'}<span class="sub">${inThread ? 'Branch off into an isolated git worktree' : 'Run this thread in its own git worktree'}</span></span>${wtOn ? icon('check', 'check') : ''}</button>
      <button type="button" class="menu-item" data-q="slash">${icon('slash')}<span class="grow">Insert slash command<span class="sub">/plan, /review, /test…</span></span>${icon('chevron-right')}</button>`
    box.addEventListener('click', (e) => {
      const q = e.target.closest('[data-q]')?.dataset.q
      if (q === 'attach') showAttach(box)
      else if (q === 'slash') showSlash(box)
      else if (q === 'worktree') {
        closePopover()
        if (inThread) createWorktreeThread()
        else {
          state.draft.createWorktree = !state.draft.createWorktree
          renderChips()
        }
      }
    })
    openPopover(plus, box, { placement: 'top', align: 'start' })
  }

  function showAttach(box) {
    box.innerHTML = `
      <div class="menu-label">${icon('paperclip', 'ti-sm')}<span class="grow">Attach file path</span></div>
      <form class="menu-form">
        <input class="input mono" placeholder="src/main.rs" autofocus spellcheck="false" />
        <div class="row">
          <button type="button" class="btn sm btn-ghost" data-cancel>Cancel</button>
          <button type="submit" class="btn sm btn-light">Attach</button>
        </div>
      </form>`
    const input = box.querySelector('input')
    box.querySelector('[data-cancel]').addEventListener('click', () => closePopover())
    box.querySelector('form').addEventListener('submit', (e) => {
      e.preventDefault()
      const v = input.value.trim()
      if (!v) return
      closePopover()
      insertAtCursor(`@${/\s/.test(v) ? `"${v}"` : v} `)
    })
    repositionPopover()
    input.focus()
  }

  function showSlash(box) {
    box.innerHTML = `<div class="menu-label">${icon('slash', 'ti-sm')}<span class="grow">Slash commands</span></div>` +
      SLASH_COMMANDS.map((c) => `<button type="button" class="menu-item" data-cmd="${esc(c.cmd)}"><span class="grow"><span class="mono">${esc(c.cmd)}</span><span class="sub" style="font-family:var(--font)">${esc(c.desc)}</span></span></button>`).join('')
    box.addEventListener('click', (e) => {
      const b = e.target.closest('[data-cmd]')
      if (!b) return
      closePopover()
      const cmd = b.dataset.cmd + ' '
      ta.value = ta.value.startsWith('/') ? ta.value.replace(/^\/\S*\s?/, cmd) : cmd + ta.value
      drafts.set(currentKey, ta.value)
      grow()
      ta.focus()
      ta.setSelectionRange(cmd.length, cmd.length)
    })
    repositionPopover()
  }

  async function createWorktreeThread() {
    const s = activeSummary()
    try {
      const detail = await api.createThread({
        projectId: s?.projectId || null,
        modelSelection: composerSelection(),
        permissionMode: composerPermission(),
        createWorktree: true,
      })
      socket.subscribeThread(detail.summary.id)
      navigate({ type: 'thread', id: detail.summary.id })
      toast(detail.summary.branch ? `Worktree ready on ${detail.summary.branch}` : 'Worktree thread created', 'ok')
    } catch (err) {
      toast(`Could not create worktree: ${err.message}`, 'error')
    }
  }

  function insertAtCursor(text) {
    const start = ta.selectionStart ?? ta.value.length
    const end = ta.selectionEnd ?? ta.value.length
    const before = ta.value.slice(0, start)
    const pad = before && !/\s$/.test(before) ? ' ' : ''
    ta.value = before + pad + text + ta.value.slice(end)
    const pos = (before + pad + text).length
    drafts.set(currentKey, ta.value)
    grow()
    ta.focus()
    ta.setSelectionRange(pos, pos)
  }

  function renderChips() {
    const inThread = state.route.type === 'thread'
    chips.innerHTML = !inThread && state.draft.createWorktree
      ? `<span class="chip">${icon('git-branch')}New worktree<button type="button" aria-label="Remove worktree" data-x>${icon('x', 'ti-xs')}</button></span>`
      : ''
    const x = chips.querySelector('[data-x]')
    if (x) x.addEventListener('click', () => { state.draft.createWorktree = false; renderChips() })
  }

  // ── Meta row: host + permission picker ──
  hostBtn.addEventListener('click', () => setUI({ infoCard: !state.ui.infoCard }))
  permBtn.addEventListener('click', () => {
    hideContextPop(true)
    if (permBtn.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    openPermissionPicker(permBtn)
  })

  // ── Context window indicator & hover popout ──
  let ctxPop = null
  let ctxPinned = false
  let ctxOpenTimer = null
  let ctxCloseTimer = null

  function computeContextMetrics() {
    const sel = composerSelection()
    const prov = sel ? providerById(sel.providerId) : null
    const model = sel ? modelOf(sel) : null
    const label = modelLabel(sel)
    const limitInferred = !(model && model.contextWindow > 0)
    const limit = limitInferred ? inferContextWindow(sel?.modelId, label) : model.contextWindow

    const msgs = (state.route.type === 'thread' && state.detail && state.detail.summary.id === state.route.id)
      ? (state.detail.messages || [])
      : []

    let totalIn = 0
    let totalOut = 0
    let totalCost = 0
    let toolSteps = 0
    let turns = 0
    let lastMeasuredIdx = -1
    let lastSpeed = 0

    for (let i = 0; i < msgs.length; i++) {
      const m = msgs[i]
      if (m.role === 'assistant') turns++
      if (m.inputTokens > 0) totalIn += m.inputTokens
      if (m.outputTokens > 0) totalOut += m.outputTokens
      if (m.costUsd > 0) totalCost += m.costUsd
      if (m.toolSteps && m.toolSteps.length) {
        for (const s of m.toolSteps) if (s.name !== '__progress__') toolSteps++
      }
      if (m.inputTokens > 0) lastMeasuredIdx = i
      if (m.tokensPerSec > 0) lastSpeed = m.tokensPerSec
    }

    let convTokens = 0
    let usageEstimated = false
    let lastIn = 0
    let lastOut = 0
    if (lastMeasuredIdx >= 0) {
      const lastM = msgs[lastMeasuredIdx]
      lastIn = lastM.inputTokens || 0
      lastOut = lastM.outputTokens || 0
      convTokens = lastIn + lastOut
      for (let i = lastMeasuredIdx + 1; i < msgs.length; i++) {
        convTokens += estimateMsgTokens(msgs[i])
      }
    } else if (msgs.length > 0) {
      for (const m of msgs) convTokens += estimateMsgTokens(m)
      usageEstimated = convTokens > 0
    }

    const draftText = ta.value.trim()
    const draftTokens = draftText ? Math.ceil(draftText.length / 4) : 0
    const usedTokens = convTokens + draftTokens
    const remaining = Math.max(0, limit - usedTokens)
    const pct = limit > 0 ? (usedTokens / limit) * 100 : 0
    const convPct = limit > 0 ? Math.min(100, (convTokens / limit) * 100) : 0
    const draftPct = limit > 0 ? Math.min(Math.max(0, 100 - convPct), (draftTokens / limit) * 100) : 0
    const level = usedTokens === 0 ? 'empty' : pct >= 85 ? 'high' : pct >= 65 ? 'warn' : 'ok'

    return {
      sel, prov, model, label, limit, limitInferred,
      msgsCount: msgs.length, turns, toolSteps,
      convTokens, draftTokens, usedTokens, remaining,
      pct, convPct, draftPct, level, usageEstimated,
      lastIn, lastOut, totalIn, totalOut, totalCost, lastSpeed,
    }
  }

  function renderContextPopContent(pop, m) {
    pop.dataset.level = m.level
    const isEst = m.usageEstimated || m.limitInferred
    const sessionParts = []
    if (m.totalIn + m.totalOut > 0) sessionParts.push(`${fmtNum(m.totalIn + m.totalOut)} tok`)
    if (m.turns > 0) sessionParts.push(`${m.turns} turn${m.turns === 1 ? '' : 's'}`)
    const costStr = fmtCost(m.totalCost)
    if (costStr) sessionParts.push(costStr)
    const speedStr = fmtTps(m.lastSpeed)

    const rows = []
    rows.push(`
      <div class="ctx-row">
        <span class="ctx-k">Model</span>
        <span class="ctx-v ctx-model-v">${modelLogoHtml(m.sel?.modelId, m.label, m.prov)}<span class="truncate">${esc(m.label)}</span></span>
      </div>`)
    rows.push(`
      <div class="ctx-row">
        <span class="ctx-k">Window</span>
        <span class="ctx-v num">${esc(fmtExact(m.limit))} tok${m.limitInferred ? '<span class="muted"> est.</span>' : ''}</span>
      </div>`)
    if (m.msgsCount > 0) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">Conversation</span>
          <span class="ctx-v num">${esc(fmtExact(m.convTokens))} tok${m.usageEstimated ? '<span class="muted"> est.</span>' : ''}</span>
        </div>`)
    }
    if (m.draftTokens > 0) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">Unsent draft</span>
          <span class="ctx-v num ctx-v-draft">+${esc(fmtExact(m.draftTokens))} tok</span>
        </div>`)
    }
    if (m.lastIn > 0) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">Last turn</span>
          <span class="ctx-v num">${esc(fmtNum(m.lastIn))} in · ${esc(fmtNum(m.lastOut))} out</span>
        </div>`)
    }
    if (sessionParts.length) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">Thread total</span>
          <span class="ctx-v num">${esc(sessionParts.join(' · '))}</span>
        </div>`)
    }
    if (speedStr) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">Last speed</span>
          <span class="ctx-v num">${esc(speedStr)}</span>
        </div>`)
    }
    const activeSel = composerSelection()
    const activeProv = activeSel ? providerById(activeSel.providerId) : null
    if (activeProv) {
      const bill = billingMeta(activeProv.billingSource)
      const acct = (activeProv.accounts || []).find((a) => a.active) || (activeProv.accounts || [])[0]
      const acctName = acct?.email || acct?.displayName || activeProv.authAccount || ''
      const methodTxt = acct ? authMethodLabel(acct.authKind, acct.methodId) : ''
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">Billing</span>
          <span class="ctx-v"><span class="billing-pill xs ${bill.cls}">${esc(bill.label)}</span></span>
        </div>`)
      if (acctName || methodTxt) {
        const cleanAcct = cleanAccountText(acctName)
        rows.push(`
          <div class="ctx-row">
            <span class="ctx-k">Account</span>
            <span class="ctx-v truncate" title="${esc(redactEmailsPlain([cleanAcct, methodTxt].filter(Boolean).join(' · ')))}">${maskEmailsHtml(cleanAcct || methodTxt)}</span>
          </div>`)
      }
    }
    rows.push(`
      <div class="ctx-row">
        <span class="ctx-k">Messages</span>
        <span class="ctx-v num">${m.msgsCount === 0 ? 'Empty thread' : `${m.msgsCount} msg${m.msgsCount === 1 ? '' : 's'}${m.toolSteps ? ` · ${m.toolSteps} tool${m.toolSteps === 1 ? '' : 's'}` : ''}`}</span>
      </div>`)

    pop.innerHTML = `
      <div class="ctx-head">
        <span class="ctx-title">Context window${isEst ? '<span class="ctx-est">Est.</span>' : ''}</span>
        <span class="ctx-pct num">${esc(fmtPct(m.pct))}</span>
      </div>
      <div class="ctx-meter">
        <div class="ctx-meter-nums">
          <span><strong class="num">${esc(fmtNum(m.usedTokens))}</strong><span class="muted num"> / ${esc(fmtNum(m.limit))}</span></span>
          <span class="ctx-rem num">${esc(fmtNum(m.remaining))} left</span>
        </div>
        <div class="ctx-bar" role="progressbar" aria-valuenow="${Math.min(100, Math.round(m.pct))}" aria-valuemin="0" aria-valuemax="100">
          <i class="ctx-bar-conv" style="width:${m.convPct.toFixed(2)}%"></i>
          ${m.draftPct > 0 ? `<i class="ctx-bar-draft" style="width:${m.draftPct.toFixed(2)}%"></i>` : ''}
        </div>
      </div>
      <div class="ctx-rows">${rows.join('')}</div>
      ${m.pct >= 80 ? `<div class="ctx-hint">${icon('alert-triangle', 'ti-xs')}<span>Near context limit — consider starting a new thread.</span></div>` : ''}
    `
  }

  function placeContextPop() {
    if (!ctxPop) return
    const r = ctxBtn.getBoundingClientRect()
    const pw = ctxPop.offsetWidth
    const ph = ctxPop.offsetHeight
    const gap = 10
    const top = r.top - ph - gap >= 8 ? r.top - ph - gap : r.bottom + gap
    const left = clamp(r.left + r.width / 2 - pw / 2, 8, innerWidth - pw - 8)
    ctxPop.style.left = `${Math.round(left)}px`
    ctxPop.style.top = `${Math.round(clamp(top, 8, innerHeight - ph - 8))}px`
    ctxPop.classList.toggle('from-top', top > r.top)
  }

  function onCtxOutsideDown(e) {
    if (!ctxPop) return
    if (ctxPop.contains(e.target) || ctxBtn.contains(e.target)) return
    hideContextPop(true)
  }
  function onCtxKey(e) {
    if (e.key === 'Escape' && ctxPop) {
      e.preventDefault()
      hideContextPop(true)
    }
  }
  function onCtxResize() { hideContextPop(true) }

  function showContextPop(pin = false) {
    clearTimeout(ctxOpenTimer)
    clearTimeout(ctxCloseTimer)
    if (!pin && hasPopover()) return
    if (pin) closePopover()
    if (ctxPop) {
      if (pin) ctxPinned = true
      renderContextPopContent(ctxPop, computeContextMetrics())
      placeContextPop()
      return
    }
    ctxPinned = pin
    const layer = document.getElementById('layer-popovers') || document.body
    const pop = document.createElement('div')
    pop.className = 'popover ctx-pop'
    pop.setAttribute('role', 'tooltip')
    renderContextPopContent(pop, computeContextMetrics())
    layer.appendChild(pop)
    ctxPop = pop
    ctxBtn.setAttribute('aria-expanded', 'true')
    placeContextPop()

    pop.addEventListener('click', (e) => { handleEmailBlurClick(e) })
    pop.addEventListener('pointerenter', () => clearTimeout(ctxCloseTimer))
    pop.addEventListener('pointerleave', () => { if (!ctxPinned) scheduleHideContextPop() })
    document.addEventListener('pointerdown', onCtxOutsideDown, true)
    document.addEventListener('keydown', onCtxKey, true)
    addEventListener('resize', onCtxResize)
  }

  function scheduleHideContextPop() {
    clearTimeout(ctxOpenTimer)
    clearTimeout(ctxCloseTimer)
    ctxCloseTimer = setTimeout(() => {
      if (!ctxPinned) hideContextPop()
    }, 150)
  }

  function hideContextPop(immediate = false) {
    clearTimeout(ctxOpenTimer)
    clearTimeout(ctxCloseTimer)
    ctxPinned = false
    if (!ctxPop) return
    const pop = ctxPop
    ctxPop = null
    ctxBtn.setAttribute('aria-expanded', 'false')
    document.removeEventListener('pointerdown', onCtxOutsideDown, true)
    document.removeEventListener('keydown', onCtxKey, true)
    removeEventListener('resize', onCtxResize)
    const reduced = immediate || document.documentElement.classList.contains('reduced') ||
      (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)
    if (reduced) {
      pop.remove()
    } else {
      pop.classList.add('closing')
      setTimeout(() => pop.remove(), 115)
    }
  }

  ctxBtn.addEventListener('pointerenter', () => {
    clearTimeout(ctxCloseTimer)
    if (ctxPop || hasPopover()) return
    ctxOpenTimer = setTimeout(() => showContextPop(false), 70)
  })
  ctxBtn.addEventListener('pointerleave', () => {
    clearTimeout(ctxOpenTimer)
    if (!ctxPinned) scheduleHideContextPop()
  })
  ctxBtn.addEventListener('focus', () => {
    if (!ctxPop && !hasPopover()) showContextPop(false)
  })
  ctxBtn.addEventListener('blur', () => {
    if (!ctxPinned) scheduleHideContextPop()
  })
  ctxBtn.addEventListener('click', (e) => {
    e.stopPropagation()
    if (ctxPop && ctxPinned) hideContextPop()
    else showContextPop(true)
  })

  function renderContext() {
    const m = computeContextMetrics()
    ctxBtn.dataset.level = m.level
    const visualPct = m.usedTokens === 0 ? 0 : Math.min(100, Math.max(3.5, m.pct))
    const offset = +(CTX_CIRC * (1 - visualPct / 100)).toFixed(3)
    ctxFill.setAttribute('stroke-dashoffset', String(offset))
    ctxBtn.setAttribute('aria-label', `Context window: ${fmtPct(m.pct)} used (${fmtNum(m.usedTokens)} of ${fmtNum(m.limit)} tokens)`)
    if (ctxPop) {
      renderContextPopContent(ctxPop, m)
      placeContextPop()
    }
  }

  function openPermissionPicker(anchor) {
    const current = composerPermission()
    const box = el(`
      <div class="effort-picker">
        <div class="effort-picker-head">Permission mode</div>
        <div class="effort-picker-list" role="menu" aria-label="Permission mode"></div>
      </div>
    `)
    const listEl = box.querySelector('.effort-picker-list')
    const buttons = []

    for (const mode of PERMISSION_MODES) {
      const active = mode === current
      const desc = PERMISSION_DESC[mode] || ''
      const item = el(`
        <button type="button" class="effort-item perm-item" data-mode="${esc(mode)}" role="menuitemradio" aria-checked="${active}">
          <span class="perm-item-ic">${icon(PERMISSION_ICON[mode] || 'shield-lock')}</span>
          <span class="grow">
            <span class="effort-item-name">${esc(PERMISSION_LABEL[mode] || mode)}</span>
            ${desc ? `<span class="effort-item-sub">${esc(desc)}</span>` : ''}
          </span>
          ${active ? icon('check', 'picker-check') : ''}
        </button>
      `)
      item.addEventListener('click', () => {
        closePopover()
        setPermission(mode)
      })
      listEl.appendChild(item)
      buttons.push(item)
    }

    let idx = Math.max(0, PERMISSION_MODES.indexOf(current))
    box.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        idx = (idx + 1) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        idx = (idx - 1 + buttons.length) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        closePopover()
        ta.focus({ preventScroll: true })
      }
    })
    openPopover(anchor, box, { placement: 'top', align: 'start', className: 'popover-effort popover-perm' })
    requestAnimationFrame(() => buttons[idx]?.focus({ preventScroll: true }))
  }

  function shortStatus(p) {
    if (p.authState === 'pending') return 'Signing in…'
    if (p.authState === 'expired') return 'Expired · Reconnect'
    if (p.authSupported && p.authState === 'signed-out') return 'Connect'
    if (!p.available && /cli|acp/.test(p.kind)) return 'CLI not found'
    if (!p.hasApiKey && /openai|anthropic|gemini/.test(p.kind)) return 'Connect'
    return 'Unavailable'
  }

  // ── Render ──
  function renderSendState() {
    const running = state.route.type === 'thread' && isRunning()
    stopBtn.classList.toggle('hidden', !running)
    sendBtn.classList.toggle('hidden', running)
    sendBtn.disabled = !ta.value.trim() || state.sending || running
    sendBtn.title = state.settings?.sendKey === 'mod-enter' ? 'Send (Ctrl+Enter)' : 'Send (Enter)'
  }

  function renderControls() {
    const showCtx = state.settings?.showContextRing !== false
    ctxBtn.classList.toggle('hidden', !showCtx)
    if (!showCtx) hideContextPop(true)
    const sel = composerSelection()
    const prov = sel ? providerById(sel.providerId) : null
    const model = sel ? modelOf(sel) : null
    mcModel.querySelector('.mc-logo').innerHTML = modelLogoHtml(sel?.modelId, model?.label || sel?.modelId, prov)
    mcModel.querySelector('.label').textContent = modelLabel(sel)
    if (prov) {
      const bill = billingMeta(prov.billingSource)
      const who = prov.authAccount ? ` · ${redactEmailsPlain(cleanAccountText(prov.authAccount))}` : ''
      mcModel.title = `${modelLabel(sel)} (${prov.name} · ${bill.label}${who})`
    } else {
      mcModel.title = 'Choose model'
    }
    mcEffort.textContent = sel?.effort || 'High'
    const perm = composerPermission()
    const fullLabel = PERMISSION_LABEL[perm] || perm
    const shortLabel = PERMISSION_SHORT[perm] || fullLabel
    const permDesc = PERMISSION_DESC[perm] || ''
    permBtn.dataset.mode = perm
    permBtn.title = permDesc ? `Permission: ${fullLabel} — ${permDesc}` : `Permission: ${fullLabel}`
    permBtn.setAttribute('aria-label', `Permission mode: ${fullLabel}`)
    permBtn.innerHTML = `${icon(PERMISSION_ICON[perm] || 'shield-lock')}<span class="perm-label">${esc(shortLabel)}</span>`
    renderContext()
    renderSendState()
  }

  function renderHost() {
    hostName.textContent = state.host?.hostname || (state.connection === 'online' ? 'Local host' : 'Offline')
  }

  function place() {
    const target = state.route.type === 'thread' ? dockSlot : heroSlot
    if (root.parentElement !== target) {
      const hadFocus = document.activeElement === ta
      target.appendChild(root)
      if (hadFocus) ta.focus({ preventScroll: true })
    }
  }

  function onRoute() {
    hideContextPop(true)
    const key = routeKey()
    if (key !== currentKey) {
      if (ta.value) drafts.set(currentKey, ta.value)
      currentKey = key
      ta.value = drafts.get(key) || ''
      grow()
    }
    place()
    renderChips()
    renderControls()
  }

  on('route', onRoute)
  on('active', renderControls)
  on('active:summary', renderControls)
  on('providers', renderControls)
  on('settings', () => {
    if (state.route.type === 'new' && !ta.value.trim()) {
      state.draft.createWorktree = !!state.settings?.defaultWorktree
      renderChips()
    }
    renderControls()
  })
  on('draft', renderControls)
  on('message:add', () => frame('ctx-ring', renderContext))
  on('message:update', () => frame('ctx-ring', renderContext))
  on('run:finished', () => frame('ctx-ring', renderContext))
  on('sending', renderSendState)
  on('threads', renderSendState)
  on('host', renderHost)
  on('connection', renderHost)
  on('composer:focus', () => requestAnimationFrame(() => ta.focus({ preventScroll: true })))
  on('composer:insert', (text) => insertAtCursor(text))

  onRoute()
  renderHost()
  grow()

  return {
    focus: () => ta.focus(),
    element: root,
  }
}

/** Ask the composer to focus (used by shortcuts). */
export function focusComposer() { emit('composer:focus') }
