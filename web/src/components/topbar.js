// src/components/topbar.js — fully custom Starsides topbar: project/thread
// breadcrumb, branch indicator, draggable desktop titlebar region, workspace
// toggles (Terminal / Changes / Info), and custom desktop window controls.

import { state, on, setUI, activeSummary, contextProject } from '../core/store.js'
import { renameThread, toggleUI } from '../core/actions.js'
import { icon, esc } from '../core/util.js'
import { projectTileHtml, isImageProjectIcon } from '../lib/projectIcon.js'
import { HUB_META, HUB_ICONS } from './hubView.js'

const WIN_ICON_MIN = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><line x1="2" y1="6" x2="10" y2="6" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>`
const WIN_ICON_MAX = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><rect x="2.25" y="2.25" width="7.5" height="7.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`
const WIN_ICON_RESTORE = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><path d="M4 3.5V2.8A1.3 1.3 0 0 1 5.3 1.5h3.9a1.3 1.3 0 0 1 1.3 1.3v3.9A1.3 1.3 0 0 1 9.2 8h-.7" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/><rect x="1.75" y="3.75" width="6.5" height="6.5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`
const WIN_ICON_CLOSE = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 2.5l7 7M9.5 2.5l-7 7" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>`

export function mountTopbar(root) {
  const isDesktop = !!window.__STAR_DESKTOP__

  root.innerHTML = `
    <button type="button" class="icon-btn menu-toggle" data-act="menu" aria-label="Open sidebar">${icon('menu-2')}</button>
    <div class="crumb" data-crumb></div>
    <div class="topbar-actions">
      <button type="button" class="topbar-update-pill hidden" data-update-pill title="A newer Star Code version is available"></button>
      <button type="button" class="icon-btn" data-act="terminalDrawer" title="Terminal" aria-label="Toggle terminal">${icon('terminal-2')}</button>
      <button type="button" class="icon-btn" data-act="diffDrawer" title="Changes" aria-label="Toggle changes">${icon('file-diff')}</button>
      <button type="button" class="icon-btn" data-act="infoCard" title="Workspace info" aria-label="Toggle workspace info">${icon('layout-sidebar-right')}</button>
    </div>
    ${isDesktop ? `
      <span class="win-sep" aria-hidden="true"></span>
      <div class="win-controls" role="group" aria-label="Window controls">
        <button type="button" class="win-btn" data-win="min" title="Minimize" aria-label="Minimize">${WIN_ICON_MIN}</button>
        <button type="button" class="win-btn" data-win="max" title="Maximize" aria-label="Maximize">${WIN_ICON_MAX}</button>
        <button type="button" class="win-btn win-close" data-win="close" title="Close" aria-label="Close">${WIN_ICON_CLOSE}</button>
      </div>` : ''}`

  const crumb = root.querySelector('[data-crumb]')
  const maxBtn = root.querySelector('[data-win="max"]')
  const updatePill = root.querySelector('[data-update-pill]')

  if (isDesktop) {
    window.__starSyncMaximized = (maximized) => {
      document.documentElement.classList.toggle('is-maximized', !!maximized)
      if (maxBtn) {
        maxBtn.innerHTML = maximized ? WIN_ICON_RESTORE : WIN_ICON_MAX
        maxBtn.title = maximized ? 'Restore' : 'Maximize'
        maxBtn.setAttribute('aria-label', maximized ? 'Restore' : 'Maximize')
      }
    }
  }

  const winGroup = root.querySelector('.win-controls')
  if (winGroup) {
    // Prevent topbar drag/dblclick listeners from intercepting clicks on window buttons.
    winGroup.addEventListener('mousedown', (e) => e.stopPropagation())
    winGroup.addEventListener('dblclick', (e) => e.stopPropagation())
  }

  root.addEventListener('click', (e) => {
    const winBtn = e.target.closest('[data-win]')
    if (winBtn && window.__starDesktop) {
      e.preventDefault()
      e.stopPropagation()
      const cmd = winBtn.dataset.win
      if (cmd === 'min') window.__starDesktop.minimize()
      else if (cmd === 'max') window.__starDesktop.toggleMaximize()
      else if (cmd === 'close') window.__starDesktop.close()
      return
    }
    if (e.target.closest('[data-update-pill]')) {
      setUI({ settings: true, settingsTab: 'maintenance' })
      return
    }
    const b = e.target.closest('[data-act]')
    if (!b) return
    if (b.dataset.act === 'menu') setUI({ sidebarOpen: !state.ui.sidebarOpen })
    else toggleUI(b.dataset.act)
  })

  crumb.addEventListener('dblclick', (e) => {
    const t = e.target.closest('.crumb-title')
    if (!t || state.route.type !== 'thread') return
    e.stopPropagation()
    startRename(t)
  })

  function startRename(node) {
    const s = activeSummary()
    if (!s) return
    node.contentEditable = 'true'
    node.focus()
    const range = document.createRange()
    range.selectNodeContents(node)
    const sel = getSelection()
    sel.removeAllRanges()
    sel.addRange(range)
    const finish = (commit) => {
      node.contentEditable = 'false'
      node.removeEventListener('keydown', onKey)
      node.removeEventListener('blur', onBlur)
      if (commit) renameThread(s.id, node.textContent || '')
      else node.textContent = s.title
    }
    const onKey = (ev) => {
      if (ev.key === 'Enter') { ev.preventDefault(); finish(true) }
      if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); finish(false) }
    }
    const onBlur = () => finish(true)
    node.addEventListener('keydown', onKey)
    node.addEventListener('blur', onBlur)
  }

  function render() {
    if (crumb.querySelector('[contenteditable="true"]')) return
    if (state.route.type === 'hub') {
      const meta = HUB_META[state.route.hub]
      crumb.innerHTML = `
        <span class="crumb-hub-ic">${HUB_ICONS[state.route.hub] || ''}</span>
        <span class="crumb-proj">Workspace</span>
        <span class="crumb-sep">/</span>
        <span class="crumb-title">${esc(meta ? meta.label : state.route.hub)}</span>`
      return
    }
    const p = contextProject()
    const s = state.route.type === 'thread' ? activeSummary() : null
    const title = s ? (s.title || 'Untitled thread') : 'New thread'
    const hasImg = p && isImageProjectIcon(p.icon)
    crumb.innerHTML = `
      <span class="crumb-tile${hasImg ? ' has-img' : ''}">${p ? projectTileHtml(p) : ''}</span>
      <span class="crumb-proj" title="${esc(p ? p.path : '')}">${esc(p ? p.name : 'No project')}</span>
      <span class="crumb-sep">/</span>
      <span class="crumb-title" title="${s ? 'Double-click to rename' : ''}">${esc(title)}</span>
      ${s && s.branch ? `<span class="crumb-branch">${icon('git-branch')}${esc(s.branch)}</span>` : ''}`
  }

  function renderToggles() {
    for (const b of root.querySelectorAll('.topbar-actions [data-act]')) {
      const on = !!state.ui[b.dataset.act]
      b.classList.toggle('active', on)
      b.setAttribute('aria-pressed', String(on))
    }
  }

  function renderUpdatePill() {
    if (!updatePill) return
    const u = state.availableUpdate
    if (u && u.updateAvailable) {
      const label = u.latestVersion ? `Update ${u.latestVersion}` : 'Update available'
      updatePill.innerHTML = `${icon('download', 'ti-xs')}<span>${esc(label)}</span>`
      updatePill.classList.remove('hidden')
    } else {
      updatePill.classList.add('hidden')
    }
  }

  on('route', render)
  on('active', render)
  on('active:summary', render)
  on('threads', render)
  on('projects', render)
  on('ui', renderToggles)
  on('update', renderUpdatePill)
  render()
  renderToggles()
  renderUpdatePill()
}
