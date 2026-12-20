// src/components/contextMenu.js — custom Starsides matte right-click context menu
// replacing the browser/WebView2 native menu with frame-aware actions.

import {
  state, setUI, emit, threadById, projectById, activeSummary, contextProject, contextCwd,
} from '../core/store.js'
import {
  newThread, openThread, settleThread, reopenThread, deleteThread, deleteProject,
  openExplorer, fileManagerName, openSettings, toggleUI, decide,
} from '../core/actions.js'
import { icon, esc, el, clamp, copyText, closePopover, toast } from '../core/util.js'
import { openAddProject, openEditProject } from './modals/addProject.js'
import { openUsageModal } from './modals/usageModal.js'
import { getTerminalController } from './terminal.js'

let activeMenu = null

export function closeContextMenu() {
  if (!activeMenu) return false
  const m = activeMenu
  activeMenu = null
  m.cleanup()
  return true
}

export function hasContextMenu() {
  return !!activeMenu
}

function selectedText() {
  const active = document.activeElement
  if (active && (active.tagName === 'TEXTAREA' || active.tagName === 'INPUT')) {
    const start = active.selectionStart ?? 0
    const end = active.selectionEnd ?? 0
    if (end > start) return active.value.slice(start, end)
  }
  const sel = window.getSelection()
  return sel ? sel.toString() : ''
}

function insertTextIntoField(field, text) {
  field.focus()
  if (field.isContentEditable) {
    document.execCommand('insertText', false, text)
    return
  }
  const start = field.selectionStart ?? field.value.length
  const end = field.selectionEnd ?? field.value.length
  const next = field.value.slice(0, start) + text + field.value.slice(end)
  field.value = next
  const pos = start + text.length
  field.setSelectionRange(pos, pos)
  field.dispatchEvent(new Event('input', { bubbles: true }))
}

function cutSelectionFromField(field) {
  field.focus()
  const start = field.selectionStart ?? 0
  const end = field.selectionEnd ?? 0
  if (end <= start) return
  const slice = field.value.slice(start, end)
  copyText(slice)
  field.value = field.value.slice(0, start) + field.value.slice(end)
  field.setSelectionRange(start, start)
  field.dispatchEvent(new Event('input', { bubbles: true }))
}

async function pasteIntoField(field) {
  try {
    const text = await navigator.clipboard.readText()
    if (text) insertTextIntoField(field, text)
  } catch {
    field.focus()
    try { document.execCommand('paste') } catch { toast('Clipboard read blocked', 'error') }
  }
}

function quoteInComposer(raw) {
  const clean = String(raw || '').trim()
  if (!clean) return
  const quoted = clean.split('\n').map((l) => `> ${l}`).join('\n') + '\n\n'
  emit('composer:insert', quoted)
}

function buildItems(target) {
  const items = []
  const sep = () => {
    if (items.length && items[items.length - 1].type !== 'sep') items.push({ type: 'sep' })
  }
  const add = (label, ic, run, opts = {}) => {
    items.push({ type: 'item', label, icon: ic, run, ...opts })
  }
  const labelRow = (text) => items.push({ type: 'label', text })

  const sel = selectedText()
  const isDesktop = !!window.__STAR_DESKTOP__

  // 1. Editable input / textarea / contenteditable
  const editable = target.closest('textarea, input:not([type="checkbox"]):not([type="radio"]):not([type="range"]):not([type="file"]), [contenteditable="true"]')
  if (editable) {
    const isField = editable.tagName === 'TEXTAREA' || editable.tagName === 'INPUT'
    const hasSel = isField
      ? (editable.selectionEnd ?? 0) > (editable.selectionStart ?? 0)
      : sel.length > 0
    const ro = editable.readOnly || editable.disabled

    add('Cut', 'copy', () => isField ? cutSelectionFromField(editable) : document.execCommand('cut'), { kbd: 'Ctrl+X', disabled: !hasSel || ro })
    add('Copy', 'copy', () => copyText(hasSel ? (isField ? editable.value.slice(editable.selectionStart, editable.selectionEnd) : sel) : ''), { kbd: 'Ctrl+C', disabled: !hasSel })
    add('Paste', 'file-text', () => pasteIntoField(editable), { kbd: 'Ctrl+V', disabled: ro })
    sep()
    add('Select all', 'check', () => {
      editable.focus()
      if (isField) editable.select()
      else {
        const range = document.createRange()
        range.selectNodeContents(editable)
        const s = window.getSelection()
        s.removeAllRanges()
        s.addRange(range)
      }
    }, { kbd: 'Ctrl+A' })

    if (editable.id === 'composer-input') {
      sep()
      add('Reference file (@path)', 'paperclip', () => emit('composer:insert', '@'))
      if (editable.value.trim()) {
        add('Clear draft', 'trash', () => {
          editable.value = ''
          editable.dispatchEvent(new Event('input', { bubbles: true }))
          editable.focus()
        })
      }
      add('Manage providers…', 'cpu', () => openSettings('providers'))
    }
    return items
  }

  // 2. Link anywhere
  const link = target.closest('a[href]')
  if (link) {
    const href = link.href
    add('Open link', 'arrow-up', () => window.open(href, '_blank', 'noopener,noreferrer'))
    add('Copy link address', 'copy', () => copyText(href).then(() => toast('Link copied', 'ok', 1800)))
    sep()
  }

  // 3. Sidebar: Thread row
  const threadRow = target.closest('.thread-row[data-id]')
  if (threadRow) {
    const t = threadById(threadRow.dataset.id)
    if (t) {
      labelRow(t.title || 'Thread')
      add('Open thread', 'message', () => openThread(t.id))
      add('Rename thread', 'edit', () => {
        openThread(t.id).then(() => {
          setTimeout(() => {
            const node = document.querySelector('#topbar .crumb-title')
            if (node) node.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
          }, 80)
        })
      })
      add('Copy title', 'copy', () => copyText(t.title || '').then(() => toast('Title copied', 'ok', 1600)))
      sep()
      if (t.status === 'settled') {
        add('Reopen thread', 'arrow-back-up', () => reopenThread(t.id))
      } else {
        add('Settle thread', 'archive', () => settleThread(t.id))
      }
      add('Delete thread', 'trash', () => deleteThread(t.id), { danger: true })
      return items
    }
  }

  // 4. Sidebar: Project group header
  const projRow = target.closest('.proj-row')
  if (projRow) {
    const pid = projRow.closest('[data-pid]')?.dataset.pid || ''
    const p = pid ? projectById(pid) : null
    labelRow(p ? p.name : 'No project')
    add(`New thread${p ? ` in ${p.name}` : ''}`, 'plus', () => newThread(p ? p.id : null))
    if (p) {
      add('Edit project & icon…', 'edit', () => openEditProject(p))
      add(`Open in ${fileManagerName()}`, 'folder-open', () => openExplorer(p.path))
      add('Copy folder path', 'copy', () => copyText(p.path).then(() => toast('Path copied', 'ok', 1600)))
      sep()
      add('Remove project', 'trash', () => deleteProject(p.id), { danger: true })
    }
    return items
  }

  // 5. Sidebar general area
  if (target.closest('#sidebar')) {
    add('New thread', 'edit', () => newThread(contextProject()?.id || null))
    add('Add project…', 'folder-plus', () => openAddProject())
    add('Search threads', 'search', () => document.querySelector('#sidebar input[type="search"]')?.focus(), { kbd: 'Ctrl+Shift+F' })
    sep()
    add('Appearance & backgrounds…', 'palette', () => openSettings('appearance'))
    add('Providers & models…', 'cpu', () => openSettings('providers'))
    add('Model usage & quotas…', 'gauge', () => openUsageModal())
    add('Settings…', 'settings', () => openSettings('general'))
    return items
  }

  // 6. Code block inside chat
  const codeBlock = target.closest('.code-block')
  if (codeBlock) {
    const codeText = codeBlock.querySelector('pre')?.innerText || ''
    if (sel) add('Copy selection', 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    add('Copy code', 'copy', () => copyText(codeText).then(() => toast('Code copied', 'ok', 1600)))
    add('Select code block', 'code', () => {
      const pre = codeBlock.querySelector('pre')
      if (!pre) return
      const r = document.createRange()
      r.selectNodeContents(pre)
      const s = window.getSelection()
      s.removeAllRanges()
      s.addRange(r)
    })
    add('Insert into composer', 'arrow-up', () => emit('composer:insert', '```\n' + codeText.trim() + '\n```\n'))
    return items
  }

  // 7. Approval card
  const approvalCard = target.closest('.approval[data-approval]')
  if (approvalCard) {
    const id = approvalCard.dataset.approval
    const cmd = approvalCard.querySelector('.approval-cmd')?.textContent || ''
    if (approvalCard.classList.contains('pending')) {
      add('Approve & apply', 'check', () => decide(id, true))
      add('Decline', 'ban', () => decide(id, false), { danger: true })
      sep()
    }
    if (cmd) add('Copy command', 'copy', () => copyText(cmd).then(() => toast('Command copied', 'ok', 1600)))
    return items
  }

  // 8. Chat message turn
  const turn = target.closest('.turn[data-mid]')
  if (turn) {
    const mid = turn.dataset.mid
    const msg = state.detail?.messages?.find((m) => m.id === mid)
    if (sel) add('Copy selection', 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    if (msg && msg.text) {
      add('Copy message', 'copy', () => copyText(msg.text).then(() => toast('Message copied', 'ok', 1600)))
      add('Quote in composer', 'message', () => quoteInComposer(sel || msg.text))
    }
    sep()
    add('Toggle Changes', 'file-diff', () => toggleUI('diffDrawer'))
    add('Toggle Terminal', 'terminal-2', () => toggleUI('terminalDrawer'))
    add('New thread', 'edit', () => newThread(contextProject()?.id || null))
    return items
  }

  // 9. Terminal drawer (real xterm.js CLI)
  if (target.closest('#terminal-drawer')) {
    const termCtl = getTerminalController()
    if (termCtl?.hasSelection()) {
      add('Copy', 'copy', () => termCtl.copySelection(), { kbd: 'Ctrl+C' })
    }
    add('Paste', 'file-text', () => termCtl?.paste(), { kbd: 'Ctrl+V' })
    add('Select all', 'code', () => termCtl?.selectAll())
    sep()
    add('New terminal tab', 'plus', () => termCtl?.newTab())
    add('Clear terminal', 'trash', () => termCtl?.clear(), { kbd: 'Ctrl+L' })
    add('Restart shell', 'refresh', () => termCtl?.restart())
    sep()
    add(`Open in ${fileManagerName()}`, 'folder-open', () => openExplorer(contextCwd()))
    add('Close terminal', 'x', () => setUI({ terminalDrawer: false }), { kbd: 'Ctrl+`' })
    return items
  }

  // 10. Diff / Checkpoints drawer
  if (target.closest('#diff-drawer')) {
    const diffFile = target.closest('.diff-file[data-file]')
    if (diffFile) {
      add('Copy file path', 'copy', () => copyText(diffFile.dataset.file).then(() => toast('Path copied', 'ok', 1600)))
      sep()
    }
    if (sel) {
      add('Copy selection', 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
      sep()
    }
    add('Refresh changes', 'refresh', () => document.querySelector('#diff-drawer [data-act="refresh"]')?.click())
    add(`Open in ${fileManagerName()}`, 'folder-open', () => openExplorer(contextCwd()))
    add('Close changes', 'x', () => setUI({ diffDrawer: false }))
    return items
  }

  // 11. Workspace info card
  if (target.closest('#info-card')) {
    add(`Open in ${fileManagerName()}`, 'folder-open', () => openExplorer(contextCwd()))
    if (contextProject()) {
      add('Add project script', 'plus', () => document.querySelector('#info-card [data-act="add-script"]')?.click())
    }
    sep()
    add('Appearance & backgrounds…', 'palette', () => openSettings('appearance'))
    add('Hide workspace info', 'x', () => setUI({ infoCard: false }))
    return items
  }

  // 12. Modals / Settings
  if (target.closest('#layer-modals')) {
    if (sel) add('Copy selection', 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    if (isDesktop) {
      if (sel) sep()
      add('Developer Tools', 'code', () => window.__starDesktop?.devtools(), { kbd: 'F12' })
    }
    return items
  }

  // 13. Topbar, Hero, or open main canvas
  if (sel) {
    add('Copy selection', 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    sep()
  }
  const s = activeSummary()
  add('New thread', 'edit', () => newThread(contextProject()?.id || null))
  add('Command palette', 'command', () => setUI({ palette: true }), { kbd: 'Ctrl+K' })
  sep()
  add(state.ui.terminalDrawer ? 'Hide Terminal' : 'Show Terminal', 'terminal-2', () => toggleUI('terminalDrawer'))
  add(state.ui.diffDrawer ? 'Hide Changes' : 'Show Changes', 'file-diff', () => toggleUI('diffDrawer'))
  add(state.ui.infoCard ? 'Hide Workspace Info' : 'Show Workspace Info', 'layout-sidebar-right', () => toggleUI('infoCard'))
  add(`Open in ${fileManagerName()}`, 'folder-open', () => openExplorer(contextCwd()))
  if (s && s.status !== 'settled') {
    sep()
    add('Settle thread', 'archive', () => settleThread(s.id))
  }
  sep()
  add('Appearance & backgrounds…', 'palette', () => openSettings('appearance'))
  add('Providers & models…', 'cpu', () => openSettings('providers'))
  if (isDesktop) {
    sep()
    add('Reload interface', 'refresh', () => location.reload())
    add('Developer Tools', 'code', () => window.__starDesktop?.devtools(), { kbd: 'F12' })
  }
  return items
}

function openMenu(x, y, items) {
  closeContextMenu()
  closePopover()
  if (!items.length) return

  const layer = document.getElementById('layer-popovers') || document.body
  const menu = document.createElement('div')
  menu.className = 'popover ctx-menu'
  menu.setAttribute('role', 'menu')

  const buttons = []
  for (const it of items) {
    if (it.type === 'sep') {
      menu.appendChild(el('<div class="menu-sep"></div>'))
    } else if (it.type === 'label') {
      menu.appendChild(el(`<div class="menu-label"><span class="truncate">${esc(it.text)}</span></div>`))
    } else {
      const btn = el(`<button type="button" class="menu-item${it.danger ? ' danger' : ''}" role="menuitem" ${it.disabled ? 'aria-disabled="true" disabled' : ''}>
        ${icon(it.icon)}
        <span class="grow truncate">${esc(it.label)}</span>
        ${it.kbd ? `<span class="ctx-kbd">${esc(it.kbd)}</span>` : ''}
      </button>`)
      btn.addEventListener('click', (e) => {
        e.preventDefault()
        e.stopPropagation()
        if (it.disabled) return
        closeContextMenu()
        try { it.run() } catch (err) { console.error('[contextMenu]', err) }
      })
      menu.appendChild(btn)
      if (!it.disabled) buttons.push(btn)
    }
  }

  layer.appendChild(menu)

  const mw = menu.offsetWidth
  const mh = menu.offsetHeight
  const left = clamp(x + mw > innerWidth - 8 ? x - mw : x, 8, Math.max(8, innerWidth - mw - 8))
  const top = clamp(y + mh > innerHeight - 8 ? y - mh : y, 8, Math.max(8, innerHeight - mh - 8))
  menu.style.left = `${Math.round(left)}px`
  menu.style.top = `${Math.round(top)}px`
  if (top < y) menu.classList.remove('from-top')
  else menu.classList.add('from-top')

  let focusIdx = -1
  const moveFocus = (delta) => {
    if (!buttons.length) return
    focusIdx = (focusIdx + delta + buttons.length) % buttons.length
    buttons[focusIdx].focus()
  }

  const onPointerDown = (e) => {
    if (menu.contains(e.target)) return
    closeContextMenu()
  }
  const onKeyDown = (e) => {
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeContextMenu(); return }
    if (e.key === 'ArrowDown') { e.preventDefault(); moveFocus(1) }
    else if (e.key === 'ArrowUp') { e.preventDefault(); moveFocus(-1) }
  }
  const onBlur = () => closeContextMenu()

  const attachTimer = setTimeout(() => {
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('resize', onBlur)
    window.addEventListener('blur', onBlur)
  }, 0)

  activeMenu = {
    el: menu,
    cleanup() {
      clearTimeout(attachTimer)
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('resize', onBlur)
      window.removeEventListener('blur', onBlur)
      const reduced = document.documentElement.classList.contains('reduced') ||
        (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)
      if (reduced) {
        menu.remove()
      } else {
        menu.classList.add('closing')
        setTimeout(() => menu.remove(), 110)
      }
    },
  }
}

export function mountContextMenu() {
  document.addEventListener('contextmenu', (e) => {
    e.preventDefault()
    const items = buildItems(e.target)
    if (items.length) openMenu(e.clientX, e.clientY, items)
    else closeContextMenu()
  }, true)
}
