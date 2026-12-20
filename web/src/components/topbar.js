// src/components/topbar.js — fully custom Starsides topbar: project/thread
// breadcrumb, branch indicator, draggable desktop titlebar region, workspace
// toggles (Terminal / Changes / Info), and custom desktop window controls.

import { state, on, setUI, activeSummary, contextProject, isChatMode, isChatThread } from '../core/store.js'
import { renameThread, toggleUI } from '../core/actions.js'
import { icon, esc } from '../core/util.js'
import { t, has } from '../core/i18n.js'
import { projectTileHtml, isImageProjectIcon } from '../lib/projectIcon.js'
import { HUB_META, HUB_ICONS } from './hubView.js'

const WIN_ICON_MIN = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><line x1="2" y1="6" x2="10" y2="6" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>`
const WIN_ICON_MAX = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><rect x="2.25" y="2.25" width="7.5" height="7.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`
const WIN_ICON_RESTORE = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><path d="M4 3.5V2.8A1.3 1.3 0 0 1 5.3 1.5h3.9a1.3 1.3 0 0 1 1.3 1.3v3.9A1.3 1.3 0 0 1 9.2 8h-.7" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/><rect x="1.75" y="3.75" width="6.5" height="6.5" rx="1.3" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`
const WIN_ICON_CLOSE = `<svg class="win-glyph" viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 2.5l7 7M9.5 2.5l-7 7" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>`

export function mountTopbar(root) {
  const isDesktop = !!window.__STAR_DESKTOP__
  let isMaximized = document.documentElement.classList.contains('is-maximized')

  function hubLabel(id) {
    const meta = HUB_META[id]
    if (meta?.labelKey) return t(meta.labelKey)
    if (has(`hub.${id}.title`)) return t(`hub.${id}.title`)
    return meta ? meta.label : id
  }

  root.innerHTML = `
    <button type="button" class="icon-btn menu-toggle" data-act="menu" aria-label="${esc(t('topbar.openSidebarAria'))}">${icon('menu-2')}</button>
    <div class="crumb" data-crumb></div>
    <div class="topbar-actions">
      <button type="button" class="topbar-update-pill hidden" data-update-pill title="${esc(t('topbar.update.title'))}"></button>
      <button type="button" class="icon-btn" data-act="terminalDrawer" title="${esc(t('topbar.terminalTitle'))}" aria-label="${esc(t('topbar.terminalAria'))}">${icon('terminal-2')}</button>
      <button type="button" class="icon-btn" data-act="diffDrawer" title="${esc(t('topbar.changesTitle'))}" aria-label="${esc(t('topbar.changesAria'))}">${icon('file-diff')}</button>
      <button type="button" class="icon-btn" data-act="infoCard" title="${esc(t('topbar.infoTitle'))}" aria-label="${esc(t('topbar.infoAria'))}">${icon('layout-sidebar-right')}</button>
    </div>
    ${isDesktop ? `
      <span class="win-sep" aria-hidden="true"></span>
      <div class="win-controls" role="group" aria-label="${esc(t('topbar.win.groupAria'))}">
        <button type="button" class="win-btn" data-win="min" title="${esc(t('topbar.win.minimize'))}" aria-label="${esc(t('topbar.win.minimize'))}">${WIN_ICON_MIN}</button>
        <button type="button" class="win-btn" data-win="max" title="${esc(t('topbar.win.maximize'))}" aria-label="${esc(t('topbar.win.maximize'))}">${WIN_ICON_MAX}</button>
        <button type="button" class="win-btn win-close" data-win="close" title="${esc(t('common.close'))}" aria-label="${esc(t('common.close'))}">${WIN_ICON_CLOSE}</button>
      </div>` : ''}`

  const crumb = root.querySelector('[data-crumb]')
  const menuBtn = root.querySelector('[data-act="menu"]')
  const termBtn = root.querySelector('[data-act="terminalDrawer"]')
  const diffBtn = root.querySelector('[data-act="diffDrawer"]')
  const infoBtn = root.querySelector('[data-act="infoCard"]')
  const minBtn = root.querySelector('[data-win="min"]')
  const maxBtn = root.querySelector('[data-win="max"]')
  const closeBtn = root.querySelector('[data-win="close"]')
  const updatePill = root.querySelector('[data-update-pill]')

  function syncMaxButton() {
    if (!maxBtn) return
    const lbl = isMaximized ? t('topbar.win.restore') : t('topbar.win.maximize')
    maxBtn.innerHTML = isMaximized ? WIN_ICON_RESTORE : WIN_ICON_MAX
    maxBtn.title = lbl
    maxBtn.setAttribute('aria-label', lbl)
  }

  function applyLocaleChrome() {
    menuBtn?.setAttribute('aria-label', t('topbar.openSidebarAria'))
    if (updatePill) updatePill.title = t('topbar.update.title')
    if (termBtn) {
      termBtn.title = t('topbar.terminalTitle')
      termBtn.setAttribute('aria-label', t('topbar.terminalAria'))
    }
    if (diffBtn) {
      diffBtn.title = t('topbar.changesTitle')
      diffBtn.setAttribute('aria-label', t('topbar.changesAria'))
    }
    if (infoBtn) {
      infoBtn.title = t('topbar.infoTitle')
      infoBtn.setAttribute('aria-label', t('topbar.infoAria'))
    }
    if (winGroup) winGroup.setAttribute('aria-label', t('topbar.win.groupAria'))
    if (minBtn) {
      minBtn.title = t('topbar.win.minimize')
      minBtn.setAttribute('aria-label', t('topbar.win.minimize'))
    }
    syncMaxButton()
    if (closeBtn) {
      closeBtn.title = t('common.close')
      closeBtn.setAttribute('aria-label', t('common.close'))
    }
  }

  if (isDesktop) {
    window.__starSyncMaximized = (maximized) => {
      isMaximized = !!maximized
      document.documentElement.classList.toggle('is-maximized', isMaximized)
      syncMaxButton()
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
    const chat = isChatMode()
    if (termBtn) termBtn.classList.toggle('hidden', chat)
    if (diffBtn) diffBtn.classList.toggle('hidden', chat)
    if (infoBtn) infoBtn.classList.toggle('hidden', chat)

    if (state.route.type === 'hub') {
      crumb.innerHTML = `
        <span class="crumb-hub-ic">${HUB_ICONS[state.route.hub] || ''}</span>
        <span class="crumb-proj">${esc(t('topbar.crumb.workspace'))}</span>
        <span class="crumb-sep">/</span>
        <span class="crumb-title" dir="auto">${esc(hubLabel(state.route.hub))}</span>`
      return
    }
    const s = state.route.type === 'thread' ? activeSummary() : null
    if (chat || isChatThread(s)) {
      const title = s ? (s.title || t('common.untitledChat')) : t('common.newChat')
      crumb.innerHTML = `
        <span class="crumb-hub-ic">${icon('message-2', 'ti-sm')}</span>
        <span class="crumb-proj">${esc(t('mode.chat'))}</span>
        <span class="crumb-sep">/</span>
        <span class="crumb-title" dir="auto" title="${s ? esc(t('topbar.crumb.renameHint')) : ''}">${esc(title)}</span>`
      return
    }
    const p = contextProject()
    const title = s ? (s.title || t('common.untitledThread')) : t('common.newThread')
    const hasImg = p && isImageProjectIcon(p.icon)
    crumb.innerHTML = `
      <span class="crumb-tile${hasImg ? ' has-img' : ''}">${p ? projectTileHtml(p) : ''}</span>
      <span class="crumb-proj" dir="auto" title="${esc(p ? p.path : '')}">${esc(p ? p.name : t('common.noProject'))}</span>
      <span class="crumb-sep">/</span>
      <span class="crumb-title" dir="auto" title="${s ? esc(t('topbar.crumb.renameHint')) : ''}">${esc(title)}</span>
      ${s && s.branch ? `<span class="crumb-branch" dir="ltr">${icon('git-branch')}${esc(s.branch)}</span>` : ''}`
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
      const label = u.latestVersion
        ? t('topbar.update.version', { version: u.latestVersion })
        : t('topbar.update.available')
      updatePill.innerHTML = `${icon('download', 'ti-xs')}<span>${esc(label)}</span>`
      updatePill.classList.remove('hidden')
    } else {
      updatePill.classList.add('hidden')
    }
  }

  on('route', render)
  on('appMode', render)
  on('active', render)
  on('active:summary', render)
  on('threads', render)
  on('projects', render)
  on('ui', renderToggles)
  on('update', renderUpdatePill)
  on('locale', () => {
    applyLocaleChrome()
    render()
    renderUpdatePill()
  })
  render()
  renderToggles()
  renderUpdatePill()
}
