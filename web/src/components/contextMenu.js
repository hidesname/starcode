// src/components/contextMenu.js — custom Starsides matte right-click context menu
// replacing the browser/WebView2 native menu with frame-aware actions.

import {
  state, on, setUI, emit, threadById, projectById, activeSummary, contextProject, contextCwd, isChatMode,
} from '../core/store.js'
import {
  newThread, openThread, settleThread, reopenThread, deleteThread, deleteProject,
  openExplorer, fileManagerName, openSettings, toggleUI, decide,
} from '../core/actions.js'
import { icon, esc, el, clamp, copyText, closePopover, toast } from '../core/util.js'
import { t, isRTL, bidi } from '../core/i18n.js'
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
    try { document.execCommand('paste') } catch { toast(t('ctx.toast.clipboardBlocked'), 'error') }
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

    add(t('ctx.edit.cut'), 'copy', () => isField ? cutSelectionFromField(editable) : document.execCommand('cut'), { kbd: 'Ctrl+X', disabled: !hasSel || ro })
    add(t('common.copy'), 'copy', () => copyText(hasSel ? (isField ? editable.value.slice(editable.selectionStart, editable.selectionEnd) : sel) : ''), { kbd: 'Ctrl+C', disabled: !hasSel })
    add(t('common.paste'), 'file-text', () => pasteIntoField(editable), { kbd: 'Ctrl+V', disabled: ro })
    sep()
    add(t('common.selectAll'), 'check', () => {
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
      if (!isChatMode()) {
        add(t('ctx.composer.referenceFile'), 'paperclip', () => emit('composer:insert', '@'))
      }
      if (editable.value.trim()) {
        add(t('ctx.composer.clearDraft'), 'trash', () => {
          editable.value = ''
          editable.dispatchEvent(new Event('input', { bubbles: true }))
          editable.focus()
        })
      }
      add(t('ctx.composer.manageProviders'), 'cpu', () => openSettings('providers'))
    }
    return items
  }

  // 2. Link anywhere
  const link = target.closest('a[href]')
  if (link) {
    const href = link.href
    add(t('ctx.link.open'), 'arrow-up', () => window.open(href, '_blank', 'noopener,noreferrer'))
    add(t('ctx.link.copyAddress'), 'copy', () => copyText(href).then(() => toast(t('ctx.toast.linkCopied'), 'ok', 1800)))
    sep()
  }

  // 3. Sidebar: Thread row
  const threadRow = target.closest('.thread-row[data-id]')
  if (threadRow) {
    const th = threadById(threadRow.dataset.id)
    if (th) {
      labelRow(th.title || t('ctx.thread.fallbackLabel'))
      add(t('ctx.thread.open'), 'message', () => openThread(th.id))
      add(t('ctx.thread.rename'), 'edit', () => {
        openThread(th.id).then(() => {
          setTimeout(() => {
            const node = document.querySelector('#topbar .crumb-title')
            if (node) node.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
          }, 80)
        })
      })
      add(t('ctx.thread.copyTitle'), 'copy', () => copyText(th.title || '').then(() => toast(t('ctx.toast.titleCopied'), 'ok', 1600)))
      sep()
      if (th.status === 'settled') {
        add(t('ctx.thread.reopen'), 'arrow-back-up', () => reopenThread(th.id))
      } else {
        add(t('ctx.thread.settle'), 'archive', () => settleThread(th.id))
      }
      add(t('ctx.thread.delete'), 'trash', () => deleteThread(th.id), { danger: true })
      return items
    }
  }

  // 4. Sidebar: Project group header
  const projRow = target.closest('.proj-row')
  if (projRow) {
    const pid = projRow.closest('[data-pid]')?.dataset.pid || ''
    const p = pid ? projectById(pid) : null
    labelRow(p ? p.name : t('common.noProject'))
    add(p ? t('ctx.project.newThreadIn', { name: bidi(p.name) }) : t('common.newThread'), 'plus', () => newThread(p ? p.id : null))
    if (p) {
      add(t('ctx.project.edit'), 'edit', () => openEditProject(p))
      add(t('common.openInFileManager', { app: fileManagerName() }), 'folder-open', () => openExplorer(p.path))
      add(t('ctx.project.copyPath'), 'copy', () => copyText(p.path).then(() => toast(t('ctx.toast.pathCopied'), 'ok', 1600)))
      sep()
      add(t('ctx.project.remove'), 'trash', () => deleteProject(p.id), { danger: true })
    }
    return items
  }

  // 5. Sidebar general area
  if (target.closest('#sidebar')) {
    add(t('common.newThread'), 'edit', () => newThread(contextProject()?.id || null))
    add(t('ctx.sidebar.addProject'), 'folder-plus', () => openAddProject())
    add(t('ctx.sidebar.searchThreads'), 'search', () => document.querySelector('#sidebar input[type="search"]')?.focus(), { kbd: 'Ctrl+Shift+F' })
    sep()
    add(t('ctx.settings.appearance'), 'palette', () => openSettings('appearance'))
    add(t('ctx.settings.providers'), 'cpu', () => openSettings('providers'))
    add(t('ctx.settings.usage'), 'gauge', () => openUsageModal())
    add(t('ctx.settings.general'), 'settings', () => openSettings('general'))
    return items
  }

  // 6. Code block inside chat
  const codeBlock = target.closest('.code-block')
  if (codeBlock) {
    const codeText = codeBlock.querySelector('pre')?.innerText || ''
    if (sel) add(t('ctx.copySelection'), 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    add(t('ctx.code.copy'), 'copy', () => copyText(codeText).then(() => toast(t('ctx.toast.codeCopied'), 'ok', 1600)))
    add(t('ctx.code.selectBlock'), 'code', () => {
      const pre = codeBlock.querySelector('pre')
      if (!pre) return
      const r = document.createRange()
      r.selectNodeContents(pre)
      const s = window.getSelection()
      s.removeAllRanges()
      s.addRange(r)
    })
    add(t('ctx.code.insertIntoComposer'), 'arrow-up', () => emit('composer:insert', '```\n' + codeText.trim() + '\n```\n'))
    return items
  }

  // 7. Approval card
  const approvalCard = target.closest('.approval[data-approval]')
  if (approvalCard) {
    const id = approvalCard.dataset.approval
    const cmd = approvalCard.querySelector('.approval-cmd')?.textContent || ''
    if (approvalCard.classList.contains('pending')) {
      add(t('chat.approval.approveApply'), 'check', () => decide(id, true))
      add(t('chat.approval.decline'), 'ban', () => decide(id, false), { danger: true })
      sep()
    }
    if (cmd) add(t('ctx.approval.copyCommand'), 'copy', () => copyText(cmd).then(() => toast(t('ctx.toast.commandCopied'), 'ok', 1600)))
    return items
  }

  // 8. Chat message turn
  const turn = target.closest('.turn[data-mid]')
  if (turn) {
    const mid = turn.dataset.mid
    const msg = state.detail?.messages?.find((m) => m.id === mid)
    if (sel) add(t('ctx.copySelection'), 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    if (msg && msg.text) {
      add(t('ctx.message.copy'), 'copy', () => copyText(msg.text).then(() => toast(t('ctx.toast.messageCopied'), 'ok', 1600)))
      add(t('ctx.message.quote'), 'message', () => quoteInComposer(sel || msg.text))
    }
    sep()
    add(t('ctx.view.toggleChanges'), 'file-diff', () => toggleUI('diffDrawer'))
    add(t('ctx.view.toggleTerminal'), 'terminal-2', () => toggleUI('terminalDrawer'))
    add(t('common.newThread'), 'edit', () => newThread(contextProject()?.id || null))
    return items
  }

  // 9. Terminal drawer (real xterm.js CLI)
  if (target.closest('#terminal-drawer')) {
    const termCtl = getTerminalController()
    if (termCtl?.hasSelection()) {
      add(t('common.copy'), 'copy', () => termCtl.copySelection(), { kbd: 'Ctrl+C' })
    }
    add(t('common.paste'), 'file-text', () => termCtl?.paste(), { kbd: 'Ctrl+V' })
    add(t('common.selectAll'), 'code', () => termCtl?.selectAll())
    sep()
    add(t('terminal.newTab'), 'plus', () => termCtl?.newTab())
    add(t('terminal.clear'), 'trash', () => termCtl?.clear(), { kbd: 'Ctrl+L' })
    add(t('terminal.restart'), 'refresh', () => termCtl?.restart())
    sep()
    add(t('common.openInFileManager', { app: fileManagerName() }), 'folder-open', () => openExplorer(contextCwd()))
    add(t('terminal.close'), 'x', () => setUI({ terminalDrawer: false }), { kbd: 'Ctrl+`' })
    return items
  }

  // 10. Diff / Checkpoints drawer
  if (target.closest('#diff-drawer')) {
    const diffFile = target.closest('.diff-file[data-file]')
    if (diffFile) {
      add(t('ctx.diff.copyFilePath'), 'copy', () => copyText(diffFile.dataset.file).then(() => toast(t('ctx.toast.pathCopied'), 'ok', 1600)))
      sep()
    }
    if (sel) {
      add(t('ctx.copySelection'), 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
      sep()
    }
    add(t('ctx.diff.refresh'), 'refresh', () => document.querySelector('#diff-drawer [data-act="refresh"]')?.click())
    add(t('common.openInFileManager', { app: fileManagerName() }), 'folder-open', () => openExplorer(contextCwd()))
    add(t('drawers.diff.closeAria'), 'x', () => setUI({ diffDrawer: false }))
    return items
  }

  // 11. Workspace info card
  if (target.closest('#info-card')) {
    add(t('common.openInFileManager', { app: fileManagerName() }), 'folder-open', () => openExplorer(contextCwd()))
    if (contextProject()) {
      add(t('infoCard.scripts.addRow'), 'plus', () => document.querySelector('#info-card [data-act="add-script"]')?.click())
    }
    sep()
    add(t('ctx.settings.appearance'), 'palette', () => openSettings('appearance'))
    add(t('ctx.info.hide'), 'x', () => setUI({ infoCard: false }))
    return items
  }

  // 12. Modals / Settings
  if (target.closest('#layer-modals')) {
    if (sel) add(t('ctx.copySelection'), 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    if (isDesktop) {
      if (sel) sep()
      add(t('ctx.devTools'), 'code', () => window.__starDesktop?.devtools(), { kbd: 'F12' })
    }
    return items
  }

  // 13. Topbar, Hero, or open main canvas
  if (sel) {
    add(t('ctx.copySelection'), 'copy', () => copyText(sel), { kbd: 'Ctrl+C' })
    sep()
  }
  const s = activeSummary()
  add(t('common.newThread'), 'edit', () => newThread(contextProject()?.id || null))
  add(t('drawers.palette.aria'), 'command', () => setUI({ palette: true }), { kbd: 'Ctrl+K' })
  sep()
  add(state.ui.terminalDrawer ? t('ctx.view.hideTerminal') : t('ctx.view.showTerminal'), 'terminal-2', () => toggleUI('terminalDrawer'))
  add(state.ui.diffDrawer ? t('ctx.view.hideChanges') : t('ctx.view.showChanges'), 'file-diff', () => toggleUI('diffDrawer'))
  add(state.ui.infoCard ? t('ctx.view.hideInfo') : t('ctx.view.showInfo'), 'layout-sidebar-right', () => toggleUI('infoCard'))
  add(t('common.openInFileManager', { app: fileManagerName() }), 'folder-open', () => openExplorer(contextCwd()))
  if (s && s.status !== 'settled') {
    sep()
    add(t('ctx.thread.settle'), 'archive', () => settleThread(s.id))
  }
  sep()
  add(t('ctx.settings.appearance'), 'palette', () => openSettings('appearance'))
  add(t('ctx.settings.providers'), 'cpu', () => openSettings('providers'))
  if (isDesktop) {
    sep()
    add(t('ctx.reloadInterface'), 'refresh', () => location.reload())
    add(t('ctx.devTools'), 'code', () => window.__starDesktop?.devtools(), { kbd: 'F12' })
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
      menu.appendChild(el(`<div class="menu-label"><span class="truncate" dir="auto">${esc(it.text)}</span></div>`))
    } else {
      const btn = el(`<button type="button" class="menu-item${it.danger ? ' danger' : ''}" role="menuitem" ${it.disabled ? 'aria-disabled="true" disabled' : ''}>
        ${icon(it.icon)}
        <span class="grow truncate">${esc(it.label)}</span>
        ${it.kbd ? `<span class="ctx-kbd" dir="ltr">${esc(it.kbd)}</span>` : ''}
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
  const rawLeft = isRTL()
    ? (x - mw >= 8 ? x - mw : x)
    : (x + mw > innerWidth - 8 ? x - mw : x)
  const left = clamp(rawLeft, 8, Math.max(8, innerWidth - mw - 8))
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
  on('locale', closeContextMenu)
  document.addEventListener('contextmenu', (e) => {
    e.preventDefault()
    const items = buildItems(e.target)
    if (items.length) openMenu(e.clientX, e.clientY, items)
    else closeContextMenu()
  }, true)
}
