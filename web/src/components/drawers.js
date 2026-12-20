// src/components/drawers.js — Diff drawer (files, unified diff, checkpoints
// with rollback), Terminal drawer (streams terminal_output), and the Ctrl+K
// command palette.

import { state, on, setUI, activeSummary, contextCwd, projectById, isChatMode, isChatThread } from '../core/store.js'
import {
  newThread, openThread, openHub, openSettings, toggleUI, openExplorer, fileManagerName, settleThread, stop,
  rewindThread, handoffThread, setAppMode,
} from '../core/actions.js'
import { api } from '../core/api.js'
import { icon, esc, el, openPopover, closePopover } from '../core/util.js'
import { t, tp, has, fmtDateTime, fmtRelTime, fmtNumber, collator, getResolvedLocale, bidi } from '../core/i18n.js'
import { providerLogoHtml } from '../lib/modelLogos.js'
import { openModal } from './modals/modal.js'
import { openAddProject } from './modals/addProject.js'
import { HUB_ITEMS, HUB_ICONS } from './hubView.js'
export { mountTerminalDrawer } from './terminal.js'

function hubLabel(item) {
  if (item?.labelKey) return t(item.labelKey)
  if (has(`hub.${item.id}.title`)) return t(`hub.${item.id}.title`)
  return item.label
}

// ═════════════ Diff drawer ═════════════
export function mountDiffDrawer(root) {
  let diff = null
  let loading = false
  let error = null
  let loadedFor = null
  let seq = 0

  async function load() {
    const id = state.activeThreadId
    if (!id) { diff = null; loadedFor = null; render(); return }
    const my = ++seq
    loading = true
    error = null
    render()
    try {
      const d = await api.diff(id)
      if (my !== seq) return
      diff = d
      loadedFor = id
    } catch (err) {
      if (my !== seq) return
      error = err.message
      diff = null
    }
    loading = false
    render()
  }

  function diffLines(text) {
    if (!text) return ''
    return text.split('\n').map((line) => {
      let cls = 'dl'
      if (line.startsWith('diff --git')) cls += ' dl-file'
      else if (/^(index |--- |\+\+\+ |new file|deleted file|similarity|rename |old mode|new mode)/.test(line)) cls += ' dl-meta'
      else if (line.startsWith('@@')) cls += ' dl-hunk'
      else if (line.startsWith('+')) cls += ' dl-add'
      else if (line.startsWith('-')) cls += ' dl-del'
      return `<span class="${cls}">${esc(line) || ' '}</span>`
    }).join('')
  }

  function render() {
    if (!state.ui.diffDrawer) { root.classList.add('hidden'); root.innerHTML = ''; return }
    const prevBodyScroll = root.querySelector('.drawer-body')?.scrollTop || 0
    root.classList.remove('hidden')
    const s = activeSummary()
    const checkpoints = state.detail && s && state.detail.summary.id === s.id ? state.detail.checkpoints.slice().reverse() : []
    const files = diff?.files || []
    const adds = files.reduce((n, f) => n + f.additions, 0)
    const dels = files.reduce((n, f) => n + f.deletions, 0)

    let bodyHtml = ''
    if (!s) {
      bodyHtml = `<div class="drawer-empty">${esc(t('drawers.diff.emptyNoThread'))}</div>`
    } else if (loading && !diff) {
      bodyHtml = `<div class="drawer-empty"><span class="shimmer-text">${esc(t('drawers.diff.loading'))}</span></div>`
    } else if (error) {
      bodyHtml = `<div class="drawer-empty">${esc(error)}</div>`
    } else if (diff && !diff.isGitRepo) {
      bodyHtml = `<div class="drawer-empty">${esc(t('drawers.diff.notGitRepo'))}</div>`
    } else {
      bodyHtml += `<div class="drawer-label"><span class="grow">${esc(tp('drawers.diff.filesChanged', files.length))}</span><span class="diff-add" dir="ltr">+${esc(fmtNumber(adds))}</span><span class="diff-del" dir="ltr">-${esc(fmtNumber(dels))}</span></div>`
      bodyHtml += files.length
        ? `<div class="diff-files">${files.map((f) => `
            <button type="button" class="diff-file" data-file="${esc(f.path)}" title="${esc(f.path)}">
              <span class="st">${esc((f.status || 'm').slice(0, 1))}</span>
              <span class="path"><bdi dir="ltr">${esc(f.path)}</bdi></span>
              <span class="diff-add" dir="ltr">+${esc(fmtNumber(f.additions))}</span><span class="diff-del" dir="ltr">-${esc(fmtNumber(f.deletions))}</span>
            </button>`).join('')}</div>`
        : `<div class="drawer-empty" style="padding:14px 8px">${esc(t('drawers.diff.clean'))}</div>`
      if (diff && diff.unifiedDiff) bodyHtml += `<div class="diff-well" data-well dir="ltr">${diffLines(diff.unifiedDiff)}</div>`
    }

    if (s) {
      bodyHtml += `<div class="drawer-label"><span class="grow">${esc(t('drawers.checkpoints.title'))}</span><span>${esc(fmtNumber(checkpoints.length))}</span></div>`
      bodyHtml += checkpoints.length
        ? `<div>${checkpoints.map((c) => `
            <div class="checkpoint" data-cp="${esc(c.id)}">
              ${icon('history')}
              <span class="grow"><span class="truncate" style="display:block" dir="auto">${esc(c.label)}</span><span class="sub">${c.gitRef ? `<bdi dir="ltr">${esc(c.gitRef.slice(0, 10))}</bdi> · ` : ''}${esc(fmtDateTime(c.createdAt))}</span></span>
              <button type="button" class="btn sm btn-quiet" data-rewind-menu="${esc(c.id)}" aria-haspopup="menu" aria-expanded="false">${icon('arrow-back-up')}<span>${esc(t('drawers.checkpoints.rewind'))}</span>${icon('chevron-down', 'ti-xs')}</button>
            </div>`).join('')}</div>`
        : `<div class="drawer-empty" style="padding:14px 8px">${esc(t('drawers.checkpoints.empty'))}</div>`
    }

    root.innerHTML = `
      <div class="drawer-head">
        <div class="drawer-title">${esc(t('drawers.diff.title'))}${diff?.branch ? `<span class="sub" dir="ltr">${icon('git-branch', 'ti-xs')}${esc(diff.branch)}</span>` : ''}</div>
        <button type="button" class="icon-btn" data-act="refresh" title="${esc(t('common.refresh'))}" aria-label="${esc(t('drawers.diff.refreshAria'))}" ${s ? '' : 'disabled'}>${icon('refresh')}</button>
        <button type="button" class="icon-btn" data-act="close" title="${esc(t('common.close'))}" aria-label="${esc(t('drawers.diff.closeAria'))}">${icon('x')}</button>
      </div>
      <div class="drawer-body">${bodyHtml}</div>`
    const nextBody = root.querySelector('.drawer-body')
    if (nextBody && prevBodyScroll) nextBody.scrollTop = prevBodyScroll
  }

  root.addEventListener('click', async (e) => {
    const act = e.target.closest('[data-act]')?.dataset.act
    if (act === 'close') { setUI({ diffDrawer: false }); return }
    if (act === 'refresh') { load(); return }
    const file = e.target.closest('[data-file]')
    if (file) {
      const well = root.querySelector('[data-well]')
      if (!well) return
      const target = [...well.querySelectorAll('.dl-file')].find((n) => n.textContent.includes(` b/${file.dataset.file}`) || n.textContent.endsWith(file.dataset.file))
      if (target) target.scrollIntoView({ block: 'start', behavior: 'smooth' })
      return
    }
    const rw = e.target.closest('[data-rewind-menu]')
    if (rw && state.activeThreadId) {
      const cpId = rw.dataset.rewindMenu
      const tid = state.activeThreadId
      const box = el(`<div class="rewind-menu">
        <div class="menu-label">${icon('arrow-back-up', 'ti-sm')}<span class="grow">${esc(t('drawers.rewind.title'))}</span></div>
        <button type="button" class="menu-item" data-rw="both">${icon('history')}<span class="grow">${esc(t('drawers.rewind.both'))}<span class="sub">${esc(t('drawers.rewind.bothSub'))}</span></span></button>
        <button type="button" class="menu-item" data-rw="code-only">${icon('file-diff')}<span class="grow">${esc(t('drawers.rewind.codeOnly'))}<span class="sub">${esc(t('drawers.rewind.codeOnlySub'))}</span></span></button>
        <button type="button" class="menu-item" data-rw="conversation-only">${icon('message')}<span class="grow">${esc(t('drawers.rewind.conversationOnly'))}<span class="sub">${esc(t('drawers.rewind.conversationOnlySub'))}</span></span></button>
      </div>`)
      box.addEventListener('click', async (ev) => {
        const mode = ev.target.closest('[data-rw]')?.dataset.rw
        if (!mode) return
        closePopover()
        rw.disabled = true
        await rewindThread(tid, cpId, mode)
        rw.disabled = false
        load()
      })
      openPopover(rw, box, { placement: 'bottom', align: 'end' })
    }
  })

  on('ui', (patch) => {
    if (!('diffDrawer' in patch)) return
    if (state.ui.diffDrawer) load()
    else render()
  })
  on('active', () => { if (state.ui.diffDrawer && loadedFor !== state.activeThreadId) load(); else render() })
  on('checkpoints', () => { if (state.ui.diffDrawer) load() })
  on('run:finished', (ev) => { if (state.ui.diffDrawer && ev.thread_id === state.activeThreadId) load() })
  on('locale', render)

  render()
}

// ═════════════ Command palette (Ctrl+K) ═════════════
export function mountPalette() {
  let modal = null
  let refreshOpenPalette = null

  function actions() {
    const s = activeSummary()
    const gActions = t('drawers.palette.group.actions')
    const gWorkspace = t('drawers.palette.group.workspace')
    const gThreads = t('drawers.palette.group.threads')
    const gProjects = t('drawers.palette.group.projects')
    const gProviders = t('drawers.palette.group.providers')
    const chat = isChatMode()
    const list = [
      {
        group: gActions,
        icon: chat ? 'code' : 'message-2',
        label: chat ? t('drawers.palette.switchToCode') : t('drawers.palette.switchToChat'),
        hint: chat ? t('mode.code') : t('mode.chat'),
        run: () => setAppMode(chat ? 'code' : 'chat'),
      },
      {
        group: gActions,
        icon: 'edit',
        label: chat ? t('common.newChat') : t('common.newThread'),
        hint: '',
        run: () => newThread(chat ? null : (state.route.type === 'new' ? state.route.projectId : s?.projectId || null)),
      },
    ]
    if (!chat) {
      list.push(
        { group: gActions, icon: 'folder-plus', label: t('sidebar.addProject'), run: () => openAddProject() },
        { group: gActions, icon: 'file-diff', label: state.ui.diffDrawer ? t('drawers.palette.hideChanges') : t('drawers.palette.showChanges'), run: () => toggleUI('diffDrawer') },
        { group: gActions, icon: 'terminal-2', label: state.ui.terminalDrawer ? t('drawers.palette.hideTerminal') : t('drawers.palette.showTerminal'), run: () => toggleUI('terminalDrawer') },
        { group: gActions, icon: 'layout-sidebar-right', label: state.ui.infoCard ? t('drawers.palette.hideInfo') : t('drawers.palette.showInfo'), run: () => toggleUI('infoCard') },
        { group: gActions, icon: 'folder-open', label: t('common.openInFileManager', { app: fileManagerName() }), run: () => openExplorer(contextCwd()) },
      )
    }
    list.push(
      { group: gActions, icon: 'settings', label: t('drawers.palette.settings'), run: () => openSettings('general') },
      { group: gActions, icon: 'palette', label: t('drawers.palette.settingsAppearance'), run: () => openSettings('appearance') },
      { group: gActions, icon: 'message', label: t('drawers.palette.settingsChat'), run: () => openSettings('chat') },
      { group: gActions, icon: 'cpu', label: t('drawers.palette.settingsProviders'), run: () => openSettings('providers') },
      { group: gActions, icon: 'adjustments', label: t('drawers.palette.settingsMaintenance'), run: () => openSettings('maintenance') },
    )
    if (!chat) {
      list.push(
        { group: gActions, icon: 'file-diff', label: t('drawers.palette.settingsDiffs'), run: () => openSettings('diffs') },
        { group: gActions, icon: 'terminal-2', label: t('drawers.palette.settingsTerminal'), run: () => openSettings('terminal') },
        { group: gActions, icon: 'shield-lock', label: t('drawers.palette.settingsAgents'), run: () => openSettings('agents') },
        { group: gActions, icon: 'server', label: t('drawers.palette.settingsConnections'), run: () => openSettings('connections') },
        ...HUB_ITEMS.map((item) => ({
          group: gWorkspace,
          iconHtml: HUB_ICONS[item.id],
          label: hubLabel(item),
          hint: t('drawers.palette.openSection'),
          run: () => openHub(item.id),
        })),
      )
    }
    if (s && (s.status === 'running' || s.status === 'waiting-approval')) {
      list.unshift({ group: gActions, icon: 'player-stop', label: t('drawers.palette.stopRun'), run: () => stop() })
    }
    if (s && s.status !== 'settled') list.push({ group: gActions, icon: 'archive', label: t('drawers.palette.settleThis'), run: () => settleThread(s.id) })
    if (s && !chat) list.push({ group: gActions, icon: 'git-branch', label: t('drawers.palette.handoff'), hint: '/handoff', run: () => handoffThread(s.id) })
    for (const th of state.threads) {
      const thChat = isChatThread(th)
      const p = !thChat && th.projectId ? projectById(th.projectId) : null
      const rel = fmtRelTime(th.updatedAt, { short: true })
      list.push({
        group: gThreads,
        icon: th.status === 'settled' ? 'archive' : (thChat ? 'message-2' : 'message'),
        label: th.title || (thChat ? t('common.untitledChat') : t('common.untitledThread')),
        hint: thChat ? `${t('mode.chat')} · ${rel}` : (p ? t('drawers.palette.threadHint', { project: bidi(p.name), time: rel }) : rel),
        run: () => openThread(th.id),
      })
    }
    if (!chat) {
      const orderedProjects = state.projects.slice()
      const pOrder = state.settings?.projectOrder || 'recent'
      if (pOrder === 'name') {
        const col = collator()
        orderedProjects.sort((a, b) => col.compare(a.name, b.name))
      } else if (pOrder === 'created') {
        orderedProjects.sort((a, b) => Date.parse(b.createdAt || 0) - Date.parse(a.createdAt || 0))
      } else {
        const latestFor = (p) => {
          const ts = state.threads
            .filter((th) => th.projectId === p.id)
            .reduce((m, th) => Math.max(m, Date.parse(th.updatedAt) || 0), 0)
          return ts || Date.parse(p.createdAt || 0) || 0
        }
        orderedProjects.sort((a, b) => latestFor(b) - latestFor(a))
      }
      for (const p of orderedProjects) {
        list.push({ group: gProjects, icon: 'folder', label: p.name, hint: t('common.newThread'), run: () => newThread(p.id) })
      }
    }
    for (const p of state.providers) {
      list.push({
        group: gProviders,
        iconHtml: providerLogoHtml(p, 'cpu'),
        label: p.name,
        hint: p.enabled
          ? (p.available ? t('drawers.palette.providerReady') : t('drawers.palette.providerUnavailable'))
          : t('drawers.palette.providerDisabled'),
        run: () => openSettings('providers'),
      })
    }
    return list
  }

  function score(item, q, loc) {
    if (!q) return 1
    const label = item.label.toLocaleLowerCase(loc)
    if (label.startsWith(q)) return 3
    if (label.includes(q)) return 2
    // subsequence match
    let i = 0
    for (const ch of label) if (ch === q[i]) i++
    if (i === q.length) return 1
    return (item.hint || '').toLocaleLowerCase(loc).includes(q) ? 0.5 : 0
  }

  function open() {
    if (modal) { modal.el.querySelector('input').select(); return }
    const box = el(`<div class="palette">
      <label class="palette-input">${icon('search')}<input dir="auto" placeholder="${esc(t('drawers.palette.placeholder'))}" aria-label="${esc(t('drawers.palette.aria'))}" autofocus spellcheck="false" /><kbd dir="ltr">${esc(t('settings.keys.esc'))}</kbd></label>
      <div class="palette-list" role="listbox"></div>
    </div>`)
    const input = box.querySelector('input')
    const kbdEl = box.querySelector('kbd')
    const listEl = box.querySelector('.palette-list')
    let all = actions()
    let shown = []
    let sel = 0

    function render() {
      const loc = getResolvedLocale()
      const q = input.value.trim().toLocaleLowerCase(loc)
      shown = all.map((it) => ({ it, s: score(it, q, loc) })).filter((x) => x.s > 0)
      if (q) shown.sort((a, b) => b.s - a.s)
      shown = shown.map((x) => x.it).slice(0, 60)
      sel = Math.min(sel, Math.max(0, shown.length - 1))
      let html = ''
      let group = null
      shown.forEach((it, i) => {
        if (!q && it.group !== group) { group = it.group; html += `<div class="palette-group">${esc(group)}</div>` }
        html += `<button type="button" class="palette-item${i === sel ? ' sel' : ''}" data-i="${i}" role="option" aria-selected="${i === sel}">
          ${it.iconHtml || icon(it.icon)}<span class="grow" dir="auto">${esc(it.label)}</span>${it.hint ? `<span class="hint">${esc(it.hint)}</span>` : ''}</button>`
      })
      listEl.innerHTML = html || `<div class="palette-empty">${esc(t('drawers.palette.noResults'))}</div>`
      listEl.querySelector('.sel')?.scrollIntoView({ block: 'nearest' })
    }

    refreshOpenPalette = () => {
      all = actions()
      input.placeholder = t('drawers.palette.placeholder')
      input.setAttribute('aria-label', t('drawers.palette.aria'))
      if (kbdEl) kbdEl.textContent = t('settings.keys.esc')
      modal?.el?.setAttribute('aria-label', t('drawers.palette.aria'))
      render()
    }

    function choose(i) {
      const it = shown[i]
      if (!it) return
      close()
      it.run()
    }

    input.addEventListener('input', () => { sel = 0; render() })
    input.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') { e.preventDefault(); sel = Math.min(shown.length - 1, sel + 1); render() }
      else if (e.key === 'ArrowUp') { e.preventDefault(); sel = Math.max(0, sel - 1); render() }
      else if (e.key === 'Enter') { e.preventDefault(); choose(sel) }
    })
    listEl.addEventListener('click', (e) => {
      const b = e.target.closest('[data-i]')
      if (b) choose(Number(b.dataset.i))
    })
    listEl.addEventListener('pointermove', (e) => {
      const b = e.target.closest('[data-i]')
      if (b && Number(b.dataset.i) !== sel) {
        listEl.querySelector('.sel')?.classList.remove('sel')
        sel = Number(b.dataset.i)
        b.classList.add('sel')
      }
    })

    modal = openModal(box, {
      top: true,
      label: t('drawers.palette.aria'),
      onClose: () => {
        modal = null
        refreshOpenPalette = null
        if (state.ui.palette) setUI({ palette: false })
      },
    })
    render()
  }

  function close() { if (modal) modal.close() }

  on('ui', (patch) => {
    if (!('palette' in patch)) return
    if (state.ui.palette) open()
    else close()
  })
  on('locale', () => { if (refreshOpenPalette) refreshOpenPalette() })
}
