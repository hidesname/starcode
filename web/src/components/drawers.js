// src/components/drawers.js — Diff drawer (files, unified diff, checkpoints
// with rollback), Terminal drawer (streams terminal_output), and the Ctrl+K
// command palette.

import { state, on, setUI, activeSummary, contextCwd, projectById } from '../core/store.js'
import {
  newThread, openThread, openHub, openSettings, toggleUI, openExplorer, fileManagerName, settleThread, stop,
  rewindThread, handoffThread,
} from '../core/actions.js'
import { api } from '../core/api.js'
import { icon, esc, el, openPopover, closePopover, toast, fmtTime, relTime } from '../core/util.js'
import { providerLogoHtml } from '../lib/modelLogos.js'
import { openModal } from './modals/modal.js'
import { openAddProject } from './modals/addProject.js'
import { HUB_ITEMS, HUB_ICONS } from './hubView.js'
export { mountTerminalDrawer } from './terminal.js'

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
    root.classList.remove('hidden')
    const s = activeSummary()
    const checkpoints = state.detail && s && state.detail.summary.id === s.id ? state.detail.checkpoints.slice().reverse() : []
    const files = diff?.files || []
    const adds = files.reduce((n, f) => n + f.additions, 0)
    const dels = files.reduce((n, f) => n + f.deletions, 0)

    let bodyHtml = ''
    if (!s) {
      bodyHtml = `<div class="drawer-empty">Open a thread to see its workspace changes and checkpoints.</div>`
    } else if (loading && !diff) {
      bodyHtml = `<div class="drawer-empty"><span class="shimmer-text">Reading workspace</span></div>`
    } else if (error) {
      bodyHtml = `<div class="drawer-empty">${esc(error)}</div>`
    } else if (diff && !diff.isGitRepo) {
      bodyHtml = `<div class="drawer-empty">This workspace is not a git repository, so there is no diff to show.</div>`
    } else {
      bodyHtml += `<div class="drawer-label"><span class="grow">${files.length} file${files.length === 1 ? '' : 's'} changed</span><span class="diff-add">+${adds}</span><span class="diff-del">-${dels}</span></div>`
      bodyHtml += files.length
        ? `<div class="diff-files">${files.map((f) => `
            <button type="button" class="diff-file" data-file="${esc(f.path)}" title="${esc(f.path)}">
              <span class="st">${esc((f.status || 'm').slice(0, 1))}</span>
              <span class="path"><bdi>${esc(f.path)}</bdi></span>
              <span class="diff-add">+${f.additions}</span><span class="diff-del">-${f.deletions}</span>
            </button>`).join('')}</div>`
        : `<div class="drawer-empty" style="padding:14px 8px">Working tree is clean.</div>`
      if (diff && diff.unifiedDiff) bodyHtml += `<div class="diff-well" data-well>${diffLines(diff.unifiedDiff)}</div>`
    }

    if (s) {
      bodyHtml += `<div class="drawer-label"><span class="grow">Checkpoints</span><span>${checkpoints.length}</span></div>`
      bodyHtml += checkpoints.length
        ? `<div>${checkpoints.map((c) => `
            <div class="checkpoint" data-cp="${esc(c.id)}">
              ${icon('history')}
              <span class="grow"><span class="truncate" style="display:block">${esc(c.label)}</span><span class="sub">${esc(c.gitRef ? c.gitRef.slice(0, 10) : '')}${c.gitRef ? ' · ' : ''}${esc(fmtTime(c.createdAt))}</span></span>
              <button type="button" class="btn sm btn-quiet" data-rewind-menu="${esc(c.id)}" aria-haspopup="menu" aria-expanded="false">${icon('arrow-back-up')}<span>Rewind</span>${icon('chevron-down', 'ti-xs')}</button>
            </div>`).join('')}</div>`
        : `<div class="drawer-empty" style="padding:14px 8px">Checkpoints appear after each completed run.</div>`
    }

    root.innerHTML = `
      <div class="drawer-head">
        <div class="drawer-title">Changes${diff?.branch ? `<span class="sub">${icon('git-branch', 'ti-xs')}${esc(diff.branch)}</span>` : ''}</div>
        <button type="button" class="icon-btn" data-act="refresh" title="Refresh" aria-label="Refresh diff" ${s ? '' : 'disabled'}>${icon('refresh')}</button>
        <button type="button" class="icon-btn" data-act="close" title="Close" aria-label="Close changes">${icon('x')}</button>
      </div>
      <div class="drawer-body">${bodyHtml}</div>`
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
        <div class="menu-label">${icon('arrow-back-up', 'ti-sm')}<span class="grow">Rewind options</span></div>
        <button type="button" class="menu-item" data-rw="both">${icon('history')}<span class="grow">Code &amp; conversation<span class="sub">Restore files + trim later messages</span></span></button>
        <button type="button" class="menu-item" data-rw="code-only">${icon('file-diff')}<span class="grow">Code only<span class="sub">Restore files, keep chat messages</span></span></button>
        <button type="button" class="menu-item" data-rw="conversation-only">${icon('message')}<span class="grow">Conversation only<span class="sub">Trim later messages, keep files</span></span></button>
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

  render()
}

// ═════════════ Command palette (Ctrl+K) ═════════════
export function mountPalette() {
  let modal = null

  function actions() {
    const s = activeSummary()
    const list = [
      { group: 'Actions', icon: 'edit', label: 'New thread', hint: '', run: () => newThread(state.route.type === 'new' ? state.route.projectId : s?.projectId || null) },
      { group: 'Actions', icon: 'folder-plus', label: 'Add project', run: () => openAddProject() },
      { group: 'Actions', icon: 'file-diff', label: state.ui.diffDrawer ? 'Hide changes' : 'Show changes', run: () => toggleUI('diffDrawer') },
      { group: 'Actions', icon: 'terminal-2', label: state.ui.terminalDrawer ? 'Hide terminal' : 'Show terminal', run: () => toggleUI('terminalDrawer') },
      { group: 'Actions', icon: 'layout-sidebar-right', label: state.ui.infoCard ? 'Hide workspace info' : 'Show workspace info', run: () => toggleUI('infoCard') },
      { group: 'Actions', icon: 'folder-open', label: `Open in ${fileManagerName()}`, run: () => openExplorer(contextCwd()) },
      { group: 'Actions', icon: 'settings', label: 'Settings', run: () => openSettings('general') },
      { group: 'Actions', icon: 'palette', label: 'Settings: Appearance & backgrounds', run: () => openSettings('appearance') },
      { group: 'Actions', icon: 'message', label: 'Settings: Chat & composer', run: () => openSettings('chat') },
      { group: 'Actions', icon: 'file-diff', label: 'Settings: Diffs & Git', run: () => openSettings('diffs') },
      { group: 'Actions', icon: 'terminal-2', label: 'Settings: Terminal', run: () => openSettings('terminal') },
      { group: 'Actions', icon: 'cpu', label: 'Settings: Providers & models', run: () => openSettings('providers') },
      { group: 'Actions', icon: 'shield-lock', label: 'Settings: Defaults & safety', run: () => openSettings('agents') },
      { group: 'Actions', icon: 'server', label: 'Settings: SSH & remote', run: () => openSettings('connections') },
      { group: 'Actions', icon: 'adjustments', label: 'Settings: Maintenance & backup', run: () => openSettings('maintenance') },
      ...HUB_ITEMS.map((item) => ({
        group: 'Workspace',
        iconHtml: HUB_ICONS[item.id],
        label: item.label,
        hint: 'Open section',
        run: () => openHub(item.id),
      })),
    ]
    if (s && (s.status === 'running' || s.status === 'waiting-approval')) {
      list.unshift({ group: 'Actions', icon: 'player-stop', label: 'Stop current run', run: () => stop() })
    }
    if (s && s.status !== 'settled') list.push({ group: 'Actions', icon: 'archive', label: 'Settle this thread', run: () => settleThread(s.id) })
    if (s) list.push({ group: 'Actions', icon: 'git-branch', label: 'Handoff to fresh thread', hint: '/handoff', run: () => handoffThread(s.id) })
    for (const t of state.threads) {
      const p = t.projectId ? projectById(t.projectId) : null
      list.push({ group: 'Threads', icon: t.status === 'settled' ? 'archive' : 'message', label: t.title || 'Untitled thread', hint: `${p ? p.name + ' · ' : ''}${relTime(t.updatedAt)}`, run: () => openThread(t.id) })
    }
    const orderedProjects = state.projects.slice()
    const pOrder = state.settings?.projectOrder || 'recent'
    if (pOrder === 'name') {
      orderedProjects.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }))
    } else if (pOrder === 'created') {
      orderedProjects.sort((a, b) => Date.parse(b.createdAt || 0) - Date.parse(a.createdAt || 0))
    } else {
      const latestFor = (p) => {
        const ts = state.threads
          .filter((t) => t.projectId === p.id)
          .reduce((m, t) => Math.max(m, Date.parse(t.updatedAt) || 0), 0)
        return ts || Date.parse(p.createdAt || 0) || 0
      }
      orderedProjects.sort((a, b) => latestFor(b) - latestFor(a))
    }
    for (const p of orderedProjects) {
      list.push({ group: 'Projects', icon: 'folder', label: p.name, hint: 'New thread', run: () => newThread(p.id) })
    }
    for (const p of state.providers) {
      list.push({ group: 'Providers', iconHtml: providerLogoHtml(p, 'cpu'), label: p.name, hint: p.enabled ? (p.available ? 'Ready' : 'Unavailable') : 'Disabled', run: () => openSettings('providers') })
    }
    return list
  }

  function score(item, q) {
    if (!q) return 1
    const label = item.label.toLowerCase()
    if (label.startsWith(q)) return 3
    if (label.includes(q)) return 2
    // subsequence match
    let i = 0
    for (const ch of label) if (ch === q[i]) i++
    if (i === q.length) return 1
    return (item.hint || '').toLowerCase().includes(q) ? 0.5 : 0
  }

  function open() {
    if (modal) { modal.el.querySelector('input').select(); return }
    const box = el(`<div class="palette">
      <label class="palette-input">${icon('search')}<input placeholder="Search threads, projects, providers, actions" aria-label="Command palette" autofocus spellcheck="false" /><kbd>Esc</kbd></label>
      <div class="palette-list" role="listbox"></div>
    </div>`)
    const input = box.querySelector('input')
    const listEl = box.querySelector('.palette-list')
    const all = actions()
    let shown = []
    let sel = 0

    function render() {
      const q = input.value.trim().toLowerCase()
      shown = all.map((it) => ({ it, s: score(it, q) })).filter((x) => x.s > 0)
      if (q) shown.sort((a, b) => b.s - a.s)
      shown = shown.map((x) => x.it).slice(0, 60)
      sel = Math.min(sel, Math.max(0, shown.length - 1))
      let html = ''
      let group = null
      shown.forEach((it, i) => {
        if (!q && it.group !== group) { group = it.group; html += `<div class="palette-group">${esc(group)}</div>` }
        html += `<button type="button" class="palette-item${i === sel ? ' sel' : ''}" data-i="${i}" role="option" aria-selected="${i === sel}">
          ${it.iconHtml || icon(it.icon)}<span class="grow">${esc(it.label)}</span>${it.hint ? `<span class="hint">${esc(it.hint)}</span>` : ''}</button>`
      })
      listEl.innerHTML = html || `<div class="palette-empty">No results</div>`
      listEl.querySelector('.sel')?.scrollIntoView({ block: 'nearest' })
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

    modal = openModal(box, { top: true, label: 'Command palette', onClose: () => { modal = null; if (state.ui.palette) setUI({ palette: false }) } })
    render()
  }

  function close() { if (modal) modal.close() }

  on('ui', (patch) => {
    if (!('palette' in patch)) return
    if (state.ui.palette) open()
    else close()
  })
}
