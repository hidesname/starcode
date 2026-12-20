// src/components/sidebar.js — full-height #0b0b0b sidebar: brand + history
// capsule, search, add project / new thread, project groups with threads,
// Settled section and bottom utility icons.

import { state, on, setUI, canBack, canForward, projectById, ALL_SIDEBAR_NAV_IDS, isChatMode, isChatThread } from '../core/store.js'
import {
  goBack, goForward, newThread, openThread, openHub, deleteThread, settleThread, reopenThread,
  deleteProject, toggleCollapsed, openSettings, toggleUI, setAppMode,
} from '../core/actions.js'
import { icon, esc, el, armed, openPopover, closePopover } from '../core/util.js'
import { t, has, fmtRelTime, fmtNumber, collator, getResolvedLocale, bidi } from '../core/i18n.js'
import { openAddProject, openEditProject } from './modals/addProject.js'
import { openUsageModal, USAGE_ICON } from './modals/usageModal.js'
import { HUB_ITEMS, HUB_ICONS } from './hubView.js'
import { projectTileHtml, isImageProjectIcon } from '../lib/projectIcon.js'

export function mountSidebar(root) {
  function hubLabel(item) {
    if (item?.labelKey) return t(item.labelKey)
    if (has(`hub.${item.id}.title`)) return t(`hub.${item.id}.title`)
    return item.label
  }

  const backShortcut = () => `${t('settings.keys.alt')}+${t('settings.keys.left')}`
  const fwdShortcut = () => `${t('settings.keys.alt')}+${t('settings.keys.right')}`

  root.innerHTML = `
    <div class="sb-bg-layer" data-sb-bg aria-hidden="true"></div>
    <div class="sb-head">
      <div class="sb-head-left">
        <img class="sb-brand" src="/assets/starsides.svg" alt="Star Code" width="22" height="22" />
        <button type="button" class="sb-mode-btn" data-act="mode-menu" aria-haspopup="menu" aria-expanded="false" title="${esc(t('sidebar.mode.choose'))}">
          <span class="sb-mode-label" data-mode-label></span>
          ${icon('chevron-down', 'sb-mode-chev')}
        </button>
      </div>
      <div class="capsule sb-hist" role="group" aria-label="${esc(t('sidebar.history.aria'))}">
        <button type="button" data-act="back" title="${esc(t('sidebar.history.backTitle', { shortcut: backShortcut() }))}" aria-label="${esc(t('common.back'))}">${icon('chevron-left')}</button>
        <span class="sep"></span>
        <button type="button" data-act="forward" title="${esc(t('sidebar.history.forwardTitle', { shortcut: fwdShortcut() }))}" aria-label="${esc(t('common.forward'))}">${icon('chevron-right')}</button>
      </div>
    </div>
    <div class="sb-tools">
      <label class="sb-search">
        ${icon('search')}
        <input type="search" dir="auto" placeholder="${esc(t('common.search'))}" aria-label="${esc(t('sidebar.search.aria'))}" autocomplete="off" spellcheck="false" />
      </label>
      <button type="button" class="icon-btn sm" data-act="add-project" title="${esc(t('sidebar.addProject'))}" aria-label="${esc(t('sidebar.addProject'))}">${icon('folder-plus')}</button>
      <button type="button" class="icon-btn sm" data-act="new-thread" title="${esc(t('common.newThread'))}" aria-label="${esc(t('common.newThread'))}">${icon('edit')}</button>
    </div>
    <nav class="sb-nav" data-hub-nav aria-label="${esc(t('sidebar.nav.aria'))}">
      ${HUB_ITEMS.map((item) => {
        const lbl = hubLabel(item)
        return `
        <button type="button" class="sb-nav-item" data-act="open-hub" data-hub="${esc(item.id)}" title="${esc(lbl)}">
          <span class="sb-nav-ic">${HUB_ICONS[item.id]}</span>
          <span class="sb-nav-label truncate">${esc(lbl)}</span>
        </button>`
      }).join('')}
    </nav>
    <nav class="sb-scroll" data-list></nav>
    <div class="sb-foot">
      <div data-settled></div>
      <div class="sb-utility">
        <button type="button" class="icon-btn" data-act="settings" title="${esc(t('sidebar.utility.settings'))}" aria-label="${esc(t('sidebar.utility.settings'))}">${icon('settings')}</button>
        <button type="button" class="icon-btn" data-act="providers" title="${esc(t('sidebar.utility.providersTitle'))}" aria-label="${esc(t('sidebar.utility.providersAria'))}">${icon('cpu')}</button>
        <button type="button" class="icon-btn" data-act="usage" title="${esc(t('sidebar.utility.usageTitle'))}" aria-label="${esc(t('sidebar.utility.usageAria'))}">${USAGE_ICON}</button>
        <button type="button" class="icon-btn" data-act="diff" title="${esc(t('sidebar.utility.changesTitle'))}" aria-label="${esc(t('sidebar.utility.diffAria'))}">${icon('file-diff')}</button>
        <button type="button" class="icon-btn" data-act="telemetry" title="${esc(t('sidebar.utility.telemetryTitle'))}" aria-label="${esc(t('sidebar.utility.infoAria'))}">${icon('gauge')}</button>
        <span class="conn-note" data-conn></span>
      </div>
    </div>`

  const list = root.querySelector('[data-list]')
  const settledBox = root.querySelector('[data-settled]')
  const search = root.querySelector('input[type="search"]')
  const modeBtn = root.querySelector('[data-act="mode-menu"]')
  const modeLabelEl = root.querySelector('[data-mode-label]')
  const histGroup = root.querySelector('.sb-hist')
  const back = root.querySelector('[data-act="back"]')
  const fwd = root.querySelector('[data-act="forward"]')
  const addProjBtn = root.querySelector('[data-act="add-project"]')
  const newThreadBtn = root.querySelector('[data-act="new-thread"]')
  const hubNavEl = root.querySelector('[data-hub-nav]')
  const settingsBtn = root.querySelector('[data-act="settings"]')
  const providersBtn = root.querySelector('[data-act="providers"]')
  const usageBtn = root.querySelector('[data-act="usage"]')
  const diffBtn = root.querySelector('[data-act="diff"]')
  const telemetryBtn = root.querySelector('[data-act="telemetry"]')
  const conn = root.querySelector('[data-conn]')

  function renderModeButton() {
    const chat = isChatMode()
    const lbl = chat ? t('mode.chat') : t('mode.code')
    if (modeLabelEl) modeLabelEl.textContent = lbl
    if (modeBtn) {
      modeBtn.dataset.mode = chat ? 'chat' : 'code'
      modeBtn.title = t('sidebar.mode.choose')
      modeBtn.setAttribute('aria-label', `${t('sidebar.mode.choose')}: ${lbl}`)
    }
    if (addProjBtn) addProjBtn.classList.toggle('hidden', chat)
    if (diffBtn) diffBtn.classList.toggle('hidden', chat)
    if (telemetryBtn) telemetryBtn.classList.toggle('hidden', chat)
    if (newThreadBtn) {
      const tip = chat ? t('common.newChat') : t('common.newThread')
      newThreadBtn.title = tip
      newThreadBtn.setAttribute('aria-label', tip)
    }
    if (search) {
      search.placeholder = chat ? t('sidebar.search.chatPlaceholder') : t('common.search')
      search.setAttribute('aria-label', chat ? t('sidebar.search.chatAria') : t('sidebar.search.aria'))
    }
  }

  function openModePicker(anchor) {
    if (anchor.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    const current = state.appMode
    const modes = [
      { id: 'code', name: t('mode.code') },
      { id: 'chat', name: t('mode.chat') },
    ]
    const box = el(`
      <div class="mode-menu" role="menu" aria-label="${esc(t('sidebar.mode.choose'))}"></div>
    `)
    const buttons = []
    for (const m of modes) {
      const active = m.id === current
      const item = el(`
        <button type="button" class="mode-menu-item" data-pick-mode="${esc(m.id)}" role="menuitemradio" aria-checked="${active}">
          <span class="mode-menu-name${m.id === 'chat' ? ' is-chat-grad' : ''}">${esc(m.name)}</span>
          ${active ? icon('check', 'mode-menu-check') : ''}
        </button>
      `)
      item.addEventListener('click', () => {
        closePopover()
        setAppMode(m.id)
      })
      box.appendChild(item)
      buttons.push(item)
    }
    let idx = Math.max(0, modes.findIndex((m) => m.id === current))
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
        anchor.focus({ preventScroll: true })
      }
    })
    openPopover(anchor, box, { placement: 'bottom', align: 'start', className: 'popover-mode' })
    requestAnimationFrame(() => buttons[idx]?.focus({ preventScroll: true }))
  }

  function applyLocaleChrome() {
    renderModeButton()
    histGroup?.setAttribute('aria-label', t('sidebar.history.aria'))
    if (back) {
      back.title = t('sidebar.history.backTitle', { shortcut: backShortcut() })
      back.setAttribute('aria-label', t('common.back'))
    }
    if (fwd) {
      fwd.title = t('sidebar.history.forwardTitle', { shortcut: fwdShortcut() })
      fwd.setAttribute('aria-label', t('common.forward'))
    }
    if (search) {
      search.placeholder = t('common.search')
      search.setAttribute('aria-label', t('sidebar.search.aria'))
    }
    if (addProjBtn) {
      addProjBtn.title = t('sidebar.addProject')
      addProjBtn.setAttribute('aria-label', t('sidebar.addProject'))
    }
    if (newThreadBtn) {
      newThreadBtn.title = t('common.newThread')
      newThreadBtn.setAttribute('aria-label', t('common.newThread'))
    }
    hubNavEl?.setAttribute('aria-label', t('sidebar.nav.aria'))
    for (const item of HUB_ITEMS) {
      const btn = hubNavEl?.querySelector(`[data-hub="${CSS.escape(item.id)}"]`)
      if (!btn) continue
      const lbl = hubLabel(item)
      btn.title = lbl
      const lblSpan = btn.querySelector('.sb-nav-label')
      if (lblSpan) lblSpan.textContent = lbl
    }
    if (settingsBtn) {
      settingsBtn.title = t('sidebar.utility.settings')
      settingsBtn.setAttribute('aria-label', t('sidebar.utility.settings'))
    }
    if (providersBtn) {
      providersBtn.title = t('sidebar.utility.providersTitle')
      providersBtn.setAttribute('aria-label', t('sidebar.utility.providersAria'))
    }
    if (usageBtn) {
      usageBtn.title = t('sidebar.utility.usageTitle')
      usageBtn.setAttribute('aria-label', t('sidebar.utility.usageAria'))
    }
    if (diffBtn) {
      diffBtn.title = t('sidebar.utility.changesTitle')
      diffBtn.setAttribute('aria-label', t('sidebar.utility.diffAria'))
    }
    if (telemetryBtn) {
      telemetryBtn.title = t('sidebar.utility.telemetryTitle')
      telemetryBtn.setAttribute('aria-label', t('sidebar.utility.infoAria'))
    }
  }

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
      case 'mode-menu': openModePicker(btn); break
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

  function threadRow(th, settled = false) {
    const active = th.id === state.activeThreadId
    const showTimes = state.settings?.showTimestamps !== false
    let meta
    const hasQuestion = (state.pendingQuestions[th.id] || []).length > 0
    if (hasQuestion) meta = `<span class="pill-pending">${esc(t('sidebar.thread.question'))}</span>`
    else if (th.status === 'waiting-approval' || th.pendingApprovals > 0) meta = `<span class="pill-pending">${esc(t('sidebar.thread.approval'))}</span>`
    else if (th.status === 'running') meta = `<span class="thread-time shimmer-text">${esc(t('sidebar.thread.working'))}</span>`
    else if (th.status === 'error') meta = `<span class="thread-time err">${esc(t('common.error'))}</span>`
    else meta = showTimes ? `<span class="thread-time" data-time="${esc(th.updatedAt)}">${esc(fmtRelTime(th.updatedAt, { short: true }))}</span>` : ''
    const actions = settled
      ? `<button type="button" class="icon-btn xs" data-act="thread-reopen" title="${esc(t('sidebar.thread.reopen'))}" aria-label="${esc(t('sidebar.thread.reopenAria'))}">${icon('arrow-back-up')}</button>`
      : `<button type="button" class="icon-btn xs" data-act="thread-settle" title="${esc(t('sidebar.thread.settle'))}" aria-label="${esc(t('sidebar.thread.settleAria'))}">${icon('archive')}</button>`
    const displayTitle = th.title || t('common.untitledThread')
    return `<div class="thread-row${active ? ' active' : ''}" data-id="${esc(th.id)}" data-act="open-thread" role="link" tabindex="0" aria-current="${active ? 'page' : 'false'}" title="${esc(th.title || displayTitle)}">
      <span class="thread-title truncate" dir="auto">${esc(displayTitle)}</span>
      <span class="thread-meta">${meta}</span>
      <span class="thread-actions">
        ${actions}
        <button type="button" class="icon-btn xs" data-act="thread-delete" title="${esc(t('common.delete'))}" aria-label="${esc(t('sidebar.thread.deleteAria'))}">${icon('trash')}</button>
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
    const navEl = root.querySelector('[data-hub-nav]')
    if (isChatMode()) {
      if (navEl) navEl.classList.add('hidden')
      return
    }
    const activeHub = state.route.type === 'hub' ? state.route.hub : null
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
      const col = collator()
      groups.sort((a, b) => col.compare(a.name, b.name))
    } else if (order === 'created') {
      groups.sort((a, b) => Date.parse(b.project?.createdAt || 0) - Date.parse(a.project?.createdAt || 0))
    } else {
      // recent: sort by most recent thread updatedAt (fallback to project createdAt)
      const latest = (g) => {
        const ts = g.threads.length ? Math.max(...g.threads.map((th) => Date.parse(th.updatedAt) || 0)) : 0
        return ts || Date.parse(g.project?.createdAt || 0) || 0
      }
      groups.sort((a, b) => latest(b) - latest(a))
    }
  }

  function render() {
    const prevScroll = list.scrollTop
    renderModeButton()
    renderHubNav()
    const chat = isChatMode()
    const loc = getResolvedLocale()
    const q = state.ui.search.trim().toLocaleLowerCase(loc)
    const modeThreads = state.threads.filter((th) => (chat ? isChatThread(th) : !isChatThread(th)))
    const open = modeThreads.filter((th) => th.status !== 'settled')
    const settled = modeThreads.filter((th) => th.status === 'settled')
    const cur = currentProjectId()
    const match = (th) => !q || (th.title || '').toLocaleLowerCase(loc).includes(q)

    const workingOn = !q && state.settings?.workingSection !== false
    const workingThreads = workingOn
      ? open.filter((th) => th.status === 'running' || th.status === 'waiting-approval' || th.pendingApprovals > 0)
      : []

    let html = ''
    if (workingThreads.length) {
      const colW = !!state.ui.collapsed.__working
      html += `<section class="proj proj-working${colW ? ' collapsed' : ''}" data-pid="__working">
        <div class="proj-row no-project" data-act="toggle-project" role="button" tabindex="0" aria-expanded="${!colW}">
          <span class="proj-tile">${icon('bolt')}</span>
          <span class="proj-name truncate">${esc(t('sidebar.section.working'))}</span>
          <span class="sb-count">${esc(fmtNumber(workingThreads.length))}</span>
          ${icon('chevron-down', 'proj-chev')}
        </div>
        <div class="proj-threads">
          <div class="proj-threads-inner">
            ${workingThreads.map((th) => threadRow(th)).join('')}
          </div>
        </div>
      </section>`
    }

    if (chat) {
      const matchedChats = open.filter(match)
      if (matchedChats.length) {
        html += `<section class="chat-list-section">
          <div class="chat-list-head">
            <span class="chat-list-title">${esc(t('sidebar.section.chats'))}</span>
            <span class="sb-count">${esc(fmtNumber(matchedChats.length))}</span>
          </div>
          <div class="chat-list-items">
            ${matchedChats.map((th) => threadRow(th)).join('')}
          </div>
        </section>`
      } else {
        html += q
          ? `<div class="sb-empty">${esc(t('sidebar.empty.noMatches', { query: bidi(state.ui.search) }))}</div>`
          : `<div class="sb-empty">${esc(t('sidebar.empty.noChats'))}</div>`
      }
    } else {
      const groups = state.projects.map((p) => ({
        id: p.id,
        project: p,
        name: p.name,
        badge: p.badge || p.name.slice(0, 2),
        threads: open.filter((th) => th.projectId === p.id),
        nameMatch: !q || p.name.toLocaleLowerCase(loc).includes(q) || (p.path || '').toLocaleLowerCase(loc).includes(q),
      }))
      sortProjectGroups(groups)
      const orphan = open.filter((th) => !th.projectId || !projectById(th.projectId))
      if (orphan.length || !state.projects.length) {
        const noProjectName = t('common.noProject')
        const noProjMatch = !q || noProjectName.toLocaleLowerCase(loc).includes(q) || 'no project'.includes(q)
        groups.push({ id: '', project: null, name: noProjectName, badge: null, threads: orphan, nameMatch: noProjMatch })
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
            <span class="proj-name truncate" dir="auto">${esc(g.name)}</span>
            <span class="proj-actions">
              <button type="button" class="icon-btn xs" data-act="project-new-thread" title="${esc(t('sidebar.project.newThreadIn', { name: bidi(g.name) }))}" aria-label="${esc(t('sidebar.project.newThreadAria'))}">${icon('plus')}</button>
              ${g.id ? `<button type="button" class="icon-btn xs" data-act="project-edit" title="${esc(t('sidebar.project.editTitle'))}" aria-label="${esc(t('sidebar.project.editAria'))}">${icon('edit')}</button>` : ''}
              ${g.id ? `<button type="button" class="icon-btn xs" data-act="project-delete" title="${esc(t('sidebar.project.remove'))}" aria-label="${esc(t('sidebar.project.remove'))}">${icon('trash')}</button>` : ''}
            </span>
            ${icon('chevron-down', 'proj-chev')}
          </div>
          <div class="proj-threads">
            <div class="proj-threads-inner">
              ${threads.length ? threads.map((th) => threadRow(th)).join('') : `<div class="sb-empty">${esc(q ? t('sidebar.empty.noMatchingThreads') : t('sidebar.empty.noThreads'))}</div>`}
            </div>
          </div>
        </section>`
      }
      if (!shown) {
        html = q
          ? `<div class="sb-empty">${esc(t('sidebar.empty.noMatches', { query: bidi(state.ui.search) }))}</div>`
          : `<div class="sb-empty">${esc(t('sidebar.empty.getStarted'))}</div>`
      }
    }
    list.innerHTML = html
    list.scrollTop = prevScroll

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
          <span class="grow">${esc(t('sidebar.section.settled'))}</span>
          <span class="sb-count">${esc(fmtNumber(settled.length))}</span>
          <span class="sb-chev-orb">${icon('chevron-down')}</span>
        </button>
        ${openS ? `<div class="settled-list">${settledShown.length ? settledShown.map((th) => threadRow(th, true)).join('') : `<div class="sb-empty">${esc(t('sidebar.empty.nothingSettled'))}</div>`}</div>` : ''}`
    }
  }

  function renderHistory() {
    back.disabled = !canBack()
    fwd.disabled = !canForward()
  }

  function renderConn() {
    const s = state.connection
    conn.className = 'conn-note' + (s === 'offline' ? ' offline' : '')
    conn.innerHTML = s === 'offline'
      ? `${icon('alert-triangle', 'ti-xs')}${esc(t('sidebar.conn.offline'))}`
      : s === 'connecting' ? esc(t('sidebar.conn.connecting')) : ''
  }

  function tickTimes() {
    for (const node of root.querySelectorAll('[data-time]')) node.textContent = fmtRelTime(node.dataset.time, { short: true })
  }

  on('projects', render)
  on('threads', render)
  on('questions', render)
  on('route', render)
  on('appMode', render)
  on('settings', render)
  on('locale', () => {
    applyLocaleChrome()
    render()
    renderConn()
  })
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

