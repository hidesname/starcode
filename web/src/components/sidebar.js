// src/components/sidebar.js — full-height #0b0b0b sidebar: brand + history
// capsule, search, add project / new thread, project groups with threads,
// Settled section and bottom utility icons.

import { state, on, setUI, canBack, canForward, projectById, ALL_SIDEBAR_NAV_IDS } from '../core/store.js'
import {
  goBack, goForward, newThread, openThread, openHub, deleteThread, settleThread, reopenThread,
  deleteProject, toggleCollapsed, openSettings, toggleUI,
} from '../core/actions.js'
import { icon, esc, relTime, armed } from '../core/util.js'
import { openAddProject, openEditProject } from './modals/addProject.js'
import { openUsageModal, USAGE_ICON } from './modals/usageModal.js'
import { HUB_ITEMS, HUB_ICONS } from './hubView.js'
import { projectTileHtml, isImageProjectIcon } from '../lib/projectIcon.js'

export function mountSidebar(root) {
  root.innerHTML = `
    <div class="sb-bg-layer" data-sb-bg aria-hidden="true"></div>
    <div class="sb-head">
      <img class="sb-brand" src="/assets/starsides.svg" alt="Star Code" width="24" height="24" />
      <div class="capsule sb-hist" role="group" aria-label="History">
        <button type="button" data-act="back" title="Back (Alt+Left)" aria-label="Back">${icon('chevron-left')}</button>
        <span class="sep"></span>
        <button type="button" data-act="forward" title="Forward (Alt+Right)" aria-label="Forward">${icon('chevron-right')}</button>
      </div>
    </div>
    <div class="sb-tools">
      <label class="sb-search">
        ${icon('search')}
        <input type="search" placeholder="Search" aria-label="Search threads and projects" autocomplete="off" spellcheck="false" />
      </label>
      <button type="button" class="icon-btn sm" data-act="add-project" title="Add project" aria-label="Add project">${icon('folder-plus')}</button>
      <button type="button" class="icon-btn sm" data-act="new-thread" title="New thread" aria-label="New thread">${icon('edit')}</button>
    </div>
    <nav class="sb-nav" data-hub-nav aria-label="Workspace sections">
      ${HUB_ITEMS.map((item) => `
        <button type="button" class="sb-nav-item" data-act="open-hub" data-hub="${esc(item.id)}" title="${esc(item.label)}">
          <span class="sb-nav-ic">${HUB_ICONS[item.id]}</span>
          <span class="sb-nav-label truncate">${esc(item.label)}</span>
        </button>
      `).join('')}
    </nav>
    <nav class="sb-scroll" data-list></nav>
    <div class="sb-foot">
      <div data-settled></div>
      <div class="sb-utility">
        <button type="button" class="icon-btn" data-act="settings" title="Settings" aria-label="Settings">${icon('settings')}</button>
        <button type="button" class="icon-btn" data-act="providers" title="Providers & models" aria-label="Providers">${icon('cpu')}</button>
        <button type="button" class="icon-btn" data-act="usage" title="Model usage & quotas" aria-label="Model usage and quotas">${USAGE_ICON}</button>
        <button type="button" class="icon-btn" data-act="diff" title="Changes" aria-label="Toggle diff drawer">${icon('file-diff')}</button>
        <button type="button" class="icon-btn" data-act="telemetry" title="Host telemetry" aria-label="Toggle info card">${icon('gauge')}</button>
        <span class="conn-note" data-conn></span>
      </div>
    </div>`

  const list = root.querySelector('[data-list]')
  const settledBox = root.querySelector('[data-settled]')
  const search = root.querySelector('input[type="search"]')
  const back = root.querySelector('[data-act="back"]')
  const fwd = root.querySelector('[data-act="forward"]')
  const conn = root.querySelector('[data-conn]')

  search.addEventListener('input', () => setUI({ search: search.value }))
  search.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && search.value) {
      e.stopPropagation()
      search.value = ''
      setUI({ search: '' })
    }
  })

  root.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-act]')
    if (!btn || !root.contains(btn)) return
    const act = btn.dataset.act
    const id = btn.closest('[data-id]')?.dataset.id
    switch (act) {
      case 'back': goBack(); break
      case 'forward': goForward(); break
      case 'add-project': openAddProject(); break
      case 'new-thread': newThread(state.route.type === 'new' ? state.route.projectId : contextProjectId()); break
      case 'open-hub': if (btn.dataset.hub) openHub(btn.dataset.hub); break
      case 'settings': openSettings('general'); break
      case 'providers': openSettings('providers'); break
      case 'usage': openUsageModal(); break
      case 'diff': toggleUI('diffDrawer'); break
      case 'telemetry': toggleUI('infoCard'); break
      case 'toggle-project': toggleCollapsed(btn.closest('[data-pid]').dataset.pid || '__none'); break
      case 'project-new-thread': e.stopPropagation(); newThread(btn.closest('[data-pid]').dataset.pid || null); break
      case 'project-edit': {
        e.stopPropagation()
        const proj = projectById(btn.closest('[data-pid]').dataset.pid)
        if (proj) openEditProject(proj)
        break
      }
      case 'project-delete':
        e.stopPropagation()
        if (state.settings?.confirmDeleteProject === false || armed(btn)) {
          deleteProject(btn.closest('[data-pid]').dataset.pid)
        }
        break
      case 'open-thread': openThread(id); break
      case 'thread-settle':
        e.stopPropagation()
        if (!state.settings?.confirmSettleThread || armed(btn)) settleThread(id)
        break
      case 'thread-reopen': e.stopPropagation(); reopenThread(id); break
      case 'thread-delete':
        e.stopPropagation()
        deleteThread(id)
        break
      case 'toggle-settled': setUI({ settledOpen: !state.ui.settledOpen }); break
      default: break
    }
  })

  root.addEventListener('keydown', (e) => {
    if ((e.key === 'Enter' || e.key === ' ') && e.target.matches('[data-act="open-thread"], [data-act="toggle-project"]')) {
      e.preventDefault()
      e.target.click()
    }
  })

  function contextProjectId() {
    if (state.route.type === 'thread') {
      const t = state.threads.find((x) => x.id === state.activeThreadId)
      return t ? t.projectId : null
    }
    return null
  }

  function threadRow(t, settled = false) {
    const active = t.id === state.activeThreadId
    const showTimes = state.settings?.showTimestamps !== false
    let meta
    if (t.status === 'running') meta = '<span class="thread-time shimmer-text">Working</span>'
    else if (t.status === 'waiting-approval' || t.pendingApprovals > 0) meta = '<span class="pill-pending">Approval</span>'
    else if (t.status === 'error') meta = `<span class="thread-time err">Error</span>`
    else meta = showTimes ? `<span class="thread-time" data-time="${esc(t.updatedAt)}">${relTime(t.updatedAt)}</span>` : ''
    const actions = settled
      ? `<button type="button" class="icon-btn xs" data-act="thread-reopen" title="Reopen" aria-label="Reopen thread">${icon('arrow-back-up')}</button>`
      : `<button type="button" class="icon-btn xs" data-act="thread-settle" title="Settle" aria-label="Settle thread">${icon('archive')}</button>`
    return `<div class="thread-row${active ? ' active' : ''}" data-id="${esc(t.id)}" data-act="open-thread" role="link" tabindex="0" aria-current="${active ? 'page' : 'false'}" title="${esc(t.title)}">
      <span class="thread-title truncate">${esc(t.title || 'Untitled thread')}</span>
      <span class="thread-meta">${meta}</span>
      <span class="thread-actions">
        ${actions}
        <button type="button" class="icon-btn xs" data-act="thread-delete" title="Delete" aria-label="Delete thread">${icon('trash')}</button>
      </span>
    </div>`
  }

  function currentProjectId() {
    if (state.route.type === 'hub') return null
    if (state.route.type === 'new') return state.route.projectId || '__none'
    const t = state.threads.find((x) => x.id === state.activeThreadId)
    return t ? (t.projectId || '__none') : null
  }

  function renderHubNav() {
    const activeHub = state.route.type === 'hub' ? state.route.hub : null
    const navEl = root.querySelector('[data-hub-nav]')
    const visible = new Set(
      Array.isArray(state.settings?.sidebarNavItems) ? state.settings.sidebarNavItems : ALL_SIDEBAR_NAV_IDS,
    )
    let shown = 0
    for (const btn of root.querySelectorAll('[data-hub-nav] [data-hub]')) {
      const keep = visible.has(btn.dataset.hub)
      btn.classList.toggle('hidden', !keep)
      if (keep) shown++
      const on = btn.dataset.hub === activeHub
      btn.classList.toggle('active', on)
      btn.setAttribute('aria-current', on ? 'page' : 'false')
    }
    if (navEl) navEl.classList.toggle('hidden', shown === 0)
  }

  function sortProjectGroups(groups) {
    const order = state.settings?.projectOrder || 'recent'
    if (order === 'name') {
      groups.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }))
    } else if (order === 'created') {
      groups.sort((a, b) => Date.parse(b.project?.createdAt || 0) - Date.parse(a.project?.createdAt || 0))
    } else {
      // recent: sort by most recent thread updatedAt (fallback to project createdAt)
      const latest = (g) => {
        const ts = g.threads.length ? Math.max(...g.threads.map((t) => Date.parse(t.updatedAt) || 0)) : 0
        return ts || Date.parse(g.project?.createdAt || 0) || 0
      }
      groups.sort((a, b) => latest(b) - latest(a))
    }
  }

  function render() {
    renderHubNav()
    const q = state.ui.search.trim().toLowerCase()
    const open = state.threads.filter((t) => t.status !== 'settled')
    const settled = state.threads.filter((t) => t.status === 'settled')
    const cur = currentProjectId()
    const match = (t) => !q || (t.title || '').toLowerCase().includes(q)

    const workingOn = !q && state.settings?.workingSection !== false
    const workingThreads = workingOn
      ? open.filter((t) => t.status === 'running' || t.status === 'waiting-approval' || t.pendingApprovals > 0)
      : []

    const groups = state.projects.map((p) => ({
      id: p.id,
      project: p,
      name: p.name,
      badge: p.badge || p.name.slice(0, 2),
      threads: open.filter((t) => t.projectId === p.id),
      nameMatch: !q || p.name.toLowerCase().includes(q) || (p.path || '').toLowerCase().includes(q),
    }))
    sortProjectGroups(groups)
    const orphan = open.filter((t) => !t.projectId || !projectById(t.projectId))
    if (orphan.length || !state.projects.length) {
      groups.push({ id: '', project: null, name: 'No project', badge: null, threads: orphan, nameMatch: !q || 'no project'.includes(q) })
    }

    let html = ''
    if (workingThreads.length) {
      const colW = !!state.ui.collapsed.__working
      html += `<section class="proj proj-working${colW ? ' collapsed' : ''}" data-pid="__working">
        <div class="proj-row no-project" data-act="toggle-project" role="button" tabindex="0" aria-expanded="${!colW}">
          <span class="proj-tile">${icon('bolt')}</span>
          <span class="proj-name truncate">Working</span>
          <span class="sb-count">${workingThreads.length}</span>
          ${icon('chevron-down', 'proj-chev')}
        </div>
        <div class="proj-threads">
          <div class="proj-threads-inner">
            ${workingThreads.map((t) => threadRow(t)).join('')}
          </div>
        </div>
      </section>`
    }

    let shown = 0
    for (const g of groups) {
      const threads = g.nameMatch && q ? g.threads : g.threads.filter(match)
      if (q && !g.nameMatch && !threads.length) continue
      shown++
      const key = g.id || '__none'
      const collapsed = !q && state.ui.collapsed[key]
      const hasImg = g.project && isImageProjectIcon(g.project.icon)
      const tile = g.project ? projectTileHtml(g.project) : icon('folder')
      html += `<section class="proj${collapsed ? ' collapsed' : ''}" data-pid="${esc(g.id)}">
        <div class="proj-row${cur === key ? ' current' : ''}${g.id ? '' : ' no-project'}" data-act="toggle-project" role="button" tabindex="0" aria-expanded="${!collapsed}">
          <span class="proj-tile${hasImg ? ' has-img' : ''}">${tile}</span>
          <span class="proj-name truncate">${esc(g.name)}</span>
          <span class="proj-actions">
            <button type="button" class="icon-btn xs" data-act="project-new-thread" title="New thread in ${esc(g.name)}" aria-label="New thread in project">${icon('plus')}</button>
            ${g.id ? `<button type="button" class="icon-btn xs" data-act="project-edit" title="Edit project & icon" aria-label="Edit project">${icon('edit')}</button>` : ''}
            ${g.id ? `<button type="button" class="icon-btn xs" data-act="project-delete" title="Remove project" aria-label="Remove project">${icon('trash')}</button>` : ''}
          </span>
          ${icon('chevron-down', 'proj-chev')}
        </div>
        <div class="proj-threads">
          <div class="proj-threads-inner">
            ${threads.length ? threads.map((t) => threadRow(t)).join('') : `<div class="sb-empty">${q ? 'No matching threads' : 'No threads yet'}</div>`}
          </div>
        </div>
      </section>`
    }
    if (!shown) {
      html = q
        ? `<div class="sb-empty">Nothing matches “${esc(state.ui.search)}”.</div>`
        : `<div class="sb-empty">Add a project folder to get started, or start a thread without one.</div>`
    }
    list.innerHTML = html

    // Settled section
    if (state.settings?.showSettledSection === false) {
      settledBox.className = 'hidden'
      settledBox.innerHTML = ''
    } else {
      const settledShown = settled.filter(match)
      const openS = state.ui.settledOpen
      settledBox.className = openS ? 'settled-open' : ''
      settledBox.innerHTML = `
        <button type="button" class="sb-section-head" data-act="toggle-settled" aria-expanded="${openS}">
          <span class="grow">Settled</span>
          <span class="sb-count">${settled.length}</span>
          <span class="sb-chev-orb">${icon('chevron-down')}</span>
        </button>
        ${openS ? `<div class="settled-list">${settledShown.length ? settledShown.map((t) => threadRow(t, true)).join('') : '<div class="sb-empty">Nothing settled yet</div>'}</div>` : ''}`
    }
  }

  function renderHistory() {
    back.disabled = !canBack()
    fwd.disabled = !canForward()
  }

  function renderConn() {
    const s = state.connection
    conn.className = 'conn-note' + (s === 'offline' ? ' offline' : '')
    conn.innerHTML = s === 'offline' ? `${icon('alert-triangle', 'ti-xs')}Offline` : s === 'connecting' ? 'Connecting' : ''
  }

  function tickTimes() {
    for (const node of root.querySelectorAll('[data-time]')) node.textContent = relTime(node.dataset.time)
  }

  on('projects', render)
  on('threads', render)
  on('route', render)
  on('settings', render)
  on('ui', (patch) => {
    if ('search' in patch || 'settledOpen' in patch) {
      render()
    } else if ('collapsed' in patch && !state.ui.search.trim()) {
      for (const sec of list.querySelectorAll('section.proj[data-pid]')) {
        const key = sec.dataset.pid || '__none'
        const isCol = !!state.ui.collapsed[key]
        sec.classList.toggle('collapsed', isCol)
        sec.querySelector('.proj-row')?.setAttribute('aria-expanded', String(!isCol))
      }
    }
    if ('sidebarOpen' in patch) document.getElementById('app').classList.toggle('sb-open', state.ui.sidebarOpen)
  })
  on('history', renderHistory)
  on('connection', renderConn)
  setInterval(tickTimes, 30000)

  render()
  renderHistory()
  renderConn()

  return { focusSearch: () => search.focus() }
}

