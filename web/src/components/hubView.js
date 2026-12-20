// src/components/hubView.js — workspace hub pages for the 5 sidebar sections:
// Pull requests, Scheduled, Ideas, Skills, and Connectors.

import { api } from '../core/api.js'
import { state, on, projectById, setUI, emit } from '../core/store.js'
import { openThread, draftInNewThread, openExplorer } from '../core/actions.js'
import { icon, esc, relTime, toast, openDropdown, armed } from '../core/util.js'
import { projectTileHtml, isImageProjectIcon } from '../lib/projectIcon.js'
import { getTerminalController } from './terminal.js'

export const HUB_ICONS = {
  prs: `<svg class="ti hub-svg" viewBox="0 0 24 24" fill="currentColor" stroke="none" aria-hidden="true"><circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><rect x="4.9" y="8" width="2.2" height="8"/><circle cx="18" cy="18" r="3"/><path d="M14.4 4.9h1.2a3.5 3.5 0 0 1 3.5 3.5v7.6h-2.2v-7.6a1.3 1.3 0 0 0 -1.3 -1.3h-1.2z"/><path d="M14.3 3.25a.8.8 0 0 1 1.2 .69v4.12a.8.8 0 0 1 -1.2 .69l-2.85 -2.06a.8.8 0 0 1 0 -1.38z"/></svg>`,
  scheduled: `<svg class="ti hub-svg" viewBox="0 0 24 24" fill="currentColor" stroke="none" aria-hidden="true"><path d="M17 3.34a10 10 0 1 1 -14.995 8.984l-.005 -.324l.005 -.324a10 10 0 0 1 14.995 -8.336zm-5 2.66a1 1 0 0 0 -.993 .883l-.007 .117v5l.009 .131a1 1 0 0 0 .197 .477l.087 .1l3 3l.094 .082a1 1 0 0 0 1.226 0l.094 -.083l.083 -.094a1 1 0 0 0 0 -1.226l-.083 -.094l-2.707 -2.708v-4.585l-.007 -.117a1 1 0 0 0 -.993 -.883z"/></svg>`,
  ideas: `<svg class="ti hub-svg" viewBox="0 0 24 24" fill="currentColor" stroke="none" aria-hidden="true"><path d="M12 2a7 7 0 0 1 4.2 12.6c-.52 .39 -.9 1.05 -.97 1.78a1.5 1.5 0 0 1 -1.49 1.37h-3.48a1.5 1.5 0 0 1 -1.49 -1.37c-.07 -.73 -.45 -1.39 -.97 -1.78a7 7 0 0 1 4.2 -12.6z"/><path d="M14.25 19a.75 .75 0 0 1 .75 .75a3 3 0 0 1 -6 0a.75 .75 0 0 1 .75 -.75h4.5z"/></svg>`,
  skills: `<svg class="ti hub-svg" viewBox="0 0 24 24" fill="currentColor" stroke="none" aria-hidden="true"><rect x="3" y="4.5" width="7.5" height="7.5" rx="2"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="2"/><rect x="12" y="13.5" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="2.5" width="7.5" height="7.5" rx="2"/></svg>`,
  connectors: `<svg class="ti hub-svg" viewBox="0 0 24 24" fill="currentColor" stroke="none" aria-hidden="true"><path d="M9 2.5a1.1 1.1 0 0 1 1.1 1.1v3.4h-2.2v-3.4a1.1 1.1 0 0 1 1.1 -1.1z"/><path d="M15 2.5a1.1 1.1 0 0 1 1.1 1.1v3.4h-2.2v-3.4a1.1 1.1 0 0 1 1.1 -1.1z"/><path d="M7 7h10a1.5 1.5 0 0 1 1.5 1.5v3a6.5 6.5 0 0 1 -5.4 6.41v2.49a1.1 1.1 0 0 1 -2.2 0v-2.49a6.5 6.5 0 0 1 -5.4 -6.41v-3a1.5 1.5 0 0 1 1.5 -1.5z"/></svg>`,
  ssh: `<svg class="ti hub-svg" viewBox="0 0 24 24" fill="currentColor" stroke="none" aria-hidden="true"><path fill-rule="evenodd" d="M5.5 3h13a2.5 2.5 0 0 1 2.5 2.5v2.5a2.5 2.5 0 0 1 -2.5 2.5h-13a2.5 2.5 0 0 1 -2.5 -2.5v-2.5a2.5 2.5 0 0 1 2.5 -2.5zm1.5 2.6a1.15 1.15 0 1 0 0 2.3a1.15 1.15 0 1 0 0 -2.3zm4.8 .35h4.9a0.8 0.8 0 0 1 0 1.6h-4.9a0.8 0.8 0 0 1 0 -1.6z"/><path fill-rule="evenodd" d="M5.5 13.5h13a2.5 2.5 0 0 1 2.5 2.5v2.5a2.5 2.5 0 0 1 -2.5 2.5h-13a2.5 2.5 0 0 1 -2.5 -2.5v-2.5a2.5 2.5 0 0 1 2.5 -2.5zm1.5 2.6a1.15 1.15 0 1 0 0 2.3a1.15 1.15 0 1 0 0 -2.3zm4.8 .35h4.9a0.8 0.8 0 0 1 0 1.6h-4.9a0.8 0.8 0 0 1 0 -1.6z"/></svg>`,
}

export const HUB_ITEMS = [
  { id: 'prs', label: 'Pull requests', subtitle: 'Inspect active branches, open GitHub pull requests, and trigger AI code reviews.' },
  { id: 'scheduled', label: 'Scheduled', subtitle: 'Automate recurring agent runs across your projects on an interval.' },
  { id: 'ideas', label: 'Ideas', subtitle: 'Capture quick backlog notes and launch them straight into a coding thread.' },
  { id: 'skills', label: 'Skills', subtitle: 'Browse discovered SKILL.md playbooks or create reusable custom skills.' },
  { id: 'connectors', label: 'Connectors', subtitle: 'Configure MCP servers and inspect tools connected from Claude, Codex, and Antigravity.' },
  { id: 'ssh', label: 'SSH', subtitle: 'Connect to remote servers, open interactive SSH terminals, install packages, and let AI agents manage hosts directly.' },
]

const SSH_INSTALL_PRESETS = [
  { label: 'Fastfetch', pkgs: ['fastfetch'] },
  { label: 'Neofetch', pkgs: ['neofetch'] },
  { label: 'btop & htop', pkgs: ['btop', 'htop'] },
  { label: 'tmux', pkgs: ['tmux'] },
  { label: 'Git & Curl', pkgs: ['git', 'curl', 'wget'] },
  { label: 'Docker', pkgs: ['docker', 'docker-compose-plugin'] },
  { label: 'Nginx', pkgs: ['nginx'] },
  { label: 'Caddy', pkgs: ['caddy'] },
  { label: 'Node.js', pkgs: ['nodejs', 'npm'] },
  { label: 'Python 3', pkgs: ['python3', 'python3-pip', 'python3-venv'] },
  { label: 'Bun', pkgs: ['bun'] },
  { label: 'uv', pkgs: ['uv'] },
  { label: 'Tailscale', pkgs: ['tailscale'] },
  { label: 'UFW Firewall', pkgs: ['ufw'] },
  { label: 'Fail2Ban', pkgs: ['fail2ban'] },
  { label: 'Certbot SSL', pkgs: ['certbot'] },
  { label: 'Redis', pkgs: ['redis-server'] },
  { label: 'PostgreSQL', pkgs: ['postgresql'] },
  { label: 'jq & ripgrep', pkgs: ['jq', 'ripgrep', 'fd', 'bat'] },
  { label: 'ncdu & tree', pkgs: ['ncdu', 'tree', 'lsof', 'unzip'] },
  { label: 'Build Tools', pkgs: ['build-essential'] },
  { label: 'Lazygit', pkgs: ['lazygit'] },
  { label: 'Speedtest', pkgs: ['speedtest-cli'] },
]

export const HUB_META = Object.fromEntries(HUB_ITEMS.map((item) => [item.id, item]))

const SCHEDULE_PRESETS = [
  { minutes: 15, label: 'Every 15m' },
  { minutes: 60, label: 'Hourly' },
  { minutes: 360, label: 'Every 6h' },
  { minutes: 1440, label: 'Daily' },
  { minutes: 10080, label: 'Weekly' },
]

const SCHEDULE_TEMPLATES = [
  {
    name: 'Daily repo health check',
    intervalMinutes: 1440,
    scheduleLabel: 'Daily',
    prompt: 'Check git status, run the project test suite, and summarize any failing checks or uncommitted changes.',
  },
  {
    name: 'Dependency & security audit',
    intervalMinutes: 10080,
    scheduleLabel: 'Weekly',
    prompt: 'Inspect project dependencies for outdated or vulnerable packages and propose safe upgrades.',
  },
  {
    name: 'Summarize recent commits',
    intervalMinutes: 1440,
    scheduleLabel: 'Daily',
    prompt: 'Review git log from the last 24 hours and write a concise changelog of key updates and follow-ups.',
  },
]

const IDEA_TAGS = ['Feature', 'Bug', 'Refactor', 'Research', 'Polish']

const CONNECTOR_PRESETS = [
  { name: 'GitHub', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-github'], description: 'Issues, pull requests, branches, and repository search.' },
  { name: 'Context7', transport: 'stdio', command: 'npx', args: ['-y', '@upstash/context7-mcp'], description: 'Up-to-date framework and library documentation.' },
  { name: 'Playwright', transport: 'stdio', command: 'npx', args: ['-y', '@playwright/mcp@latest'], description: 'Headless browser automation and visual verification.' },
  { name: 'Filesystem', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-filesystem', '.'], description: 'Scoped file tree and document operations.' },
  { name: 'Postgres', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-postgres'], description: 'Read-only SQL schema inspection and queries.' },
  { name: 'Linear', transport: 'http', url: 'https://mcp.linear.app/sse', description: 'Issues, cycles, and roadmap sync via Linear MCP.' },
  { name: 'Notion', transport: 'http', url: 'https://mcp.notion.com/mcp', description: 'Search specs, docs, and project wikis in Notion.' },
]

function projectLabel(id, emptyLabel = 'No project') {
  if (!id) return emptyLabel
  return projectById(id)?.name || emptyLabel
}

function projectDropdownItems(emptyLabel = 'No project', suffix = '') {
  return [
    { value: '', label: emptyLabel },
    ...state.projects.map((p) => ({
      value: p.id,
      label: suffix ? `${p.name} ${suffix}` : p.name,
      sub: p.path || undefined,
    })),
  ]
}

function fmtDue(iso) {
  if (!iso) return 'Paused'
  const ts = Date.parse(iso)
  if (Number.isNaN(ts)) return iso
  const diff = ts - Date.now()
  if (diff <= 0) return 'Due soon'
  const mins = Math.round(diff / 60000)
  if (mins < 60) return `in ${mins}m`
  const hrs = Math.round(mins / 60)
  if (hrs < 48) return `in ${hrs}h`
  return `in ${Math.round(hrs / 24)}d`
}

function parentDirOf(filePath) {
  if (!filePath) return null
  const norm = filePath.replace(/\\/g, '/')
  const idx = norm.lastIndexOf('/')
  return idx > 0 ? filePath.slice(0, idx) : filePath
}

export function mountHubView(root) {
  const local = {
    prs: { loading: false, loaded: false, items: [], projectFilter: 'all' },
    scheduled: { loading: false, loaded: false, items: [], formOpen: false, editingId: null, draftInterval: 1440, runningId: null },
    ideas: { loading: false, loaded: false, items: [], statusFilter: 'all', search: '', expandedId: null, draftTag: 'Feature', draftProjectId: '' },
    skills: { loading: false, loaded: false, items: [], scopeFilter: 'all', search: '', formOpen: false, expandedId: null },
    connectors: { loading: false, loaded: false, items: [], formOpen: false, editingId: null, draftTransport: 'stdio', prefill: null },
    ssh: {
      loading: false,
      loaded: false,
      items: [],
      formOpen: false,
      editingId: null,
      draftAuth: 'key',
      prefill: null,
      discoverOpen: false,
      discovered: [],
      testingId: null,
      testResults: {},
      installId: null,
      installingId: null,
      installResults: {},
    },
  }

  function currentHub() {
    return state.route.type === 'hub' ? state.route.hub : null
  }

  async function loadHub(hub, { force = false } = {}) {
    if (!hub || !local[hub]) return
    const bucket = local[hub]
    if (bucket.loading) return
    if (bucket.loaded && !force) return
    bucket.loading = true
    if (currentHub() === hub) render()
    try {
      if (hub === 'prs') bucket.items = await api.workspacePrs()
      else if (hub === 'scheduled') bucket.items = await api.scheduledTasks()
      else if (hub === 'ideas') bucket.items = await api.ideas()
      else if (hub === 'skills') bucket.items = await api.skills()
      else if (hub === 'connectors') bucket.items = force ? await api.refreshConnectors() : await api.connectors()
      else if (hub === 'ssh') {
        bucket.items = await api.sshHosts()
        state.sshHosts = bucket.items
      }
      bucket.loaded = true
    } catch (err) {
      toast(`Could not load ${HUB_META[hub]?.label || hub}: ${err.message}`, 'error')
    } finally {
      bucket.loading = false
      if (currentHub() === hub) render()
    }
  }

  function renderHeader(hub, rightHtml = '') {
    const meta = HUB_META[hub]
    return `
      <header class="hub-header">
        <div class="hub-title-wrap">
          <span class="hub-title-icon">${HUB_ICONS[hub]}</span>
          <div>
            <h1 class="hub-title">${esc(meta.label)}</h1>
            <p class="hub-subtitle">${esc(meta.subtitle)}</p>
          </div>
        </div>
        <div class="hub-header-actions">${rightHtml}</div>
      </header>`
  }

  // ───────────────────── 1. Pull requests ─────────────────────
  function renderPrs() {
    const bucket = local.prs
    const filter = bucket.projectFilter
    const repos = filter === 'all'
      ? bucket.items
      : bucket.items.filter((r) => r.projectId === filter)

    const filterHtml = bucket.items.length > 1 ? `
      <div class="hub-filter-bar">
        <button type="button" class="hub-pill${filter === 'all' ? ' active' : ''}" data-act="pr-filter" data-val="all">All projects (${bucket.items.length})</button>
        ${bucket.items.map((r) => `
          <button type="button" class="hub-pill${filter === r.projectId ? ' active' : ''}" data-act="pr-filter" data-val="${esc(r.projectId)}">${esc(r.projectName)}</button>
        `).join('')}
      </div>` : ''

    let body = ''
    if (bucket.loading && !bucket.loaded) {
      body = `<div class="hub-empty"><span class="shimmer-text">Scanning Git repositories and pull requests…</span></div>`
    } else if (!repos.length) {
      body = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.prs}</div>
          <div class="hub-empty-title">No projects connected yet</div>
          <p class="hub-empty-sub">Add a local Git repository from the sidebar to inspect branches, review diffs with AI, and track pull requests.</p>
        </div>`
    } else {
      body = repos.map((repo) => {
        const proj = projectById(repo.projectId)
        const hasImg = proj && isImageProjectIcon(proj.icon)
        const tile = proj ? projectTileHtml(proj) : icon('folder')
        const compareUrl = repo.remoteUrl && repo.branch && repo.branch !== 'HEAD' && repo.branch !== 'local'
          ? `${repo.remoteUrl}/compare/${encodeURIComponent(repo.branch)}?expand=1`
          : null
        const pullsUrl = repo.remoteUrl ? `${repo.remoteUrl}/pulls` : null

        const prListHtml = repo.pullRequests.length
          ? `<div class="hub-pr-list">
              ${repo.pullRequests.map((pr) => `
                <div class="hub-pr-row">
                  <div class="hub-pr-main">
                    <div class="hub-pr-title-row">
                      <span class="hub-pr-num">#${pr.number}</span>
                      <span class="hub-pr-title">${esc(pr.title)}</span>
                      <span class="badge ${pr.isDraft ? '' : 'ok'}">${pr.isDraft ? 'Draft' : esc(pr.state)}</span>
                      ${pr.reviewDecision ? `<span class="badge">${esc(pr.reviewDecision.replace(/_/g, ' ').toLowerCase())}</span>` : ''}
                    </div>
                    <div class="hub-meta-line">
                      ${pr.branch ? `<span class="hub-mono-tag">${icon('git-branch', 'ti-xs')} ${esc(pr.branch)}</span>` : ''}
                      ${pr.author ? `<span>by ${esc(pr.author)}</span>` : ''}
                      ${pr.updatedAt ? `<span>updated ${relTime(pr.updatedAt)}</span>` : ''}
                    </div>
                  </div>
                  <div class="hub-row-actions">
                    <button type="button" class="btn sm btn-ghost" data-act="pr-review-item" data-pid="${esc(repo.projectId)}" data-num="${pr.number}" data-title="${esc(pr.title)}" data-branch="${esc(pr.branch || '')}">Review with AI</button>
                    ${pr.url ? `<a class="btn sm btn-ghost" href="${esc(pr.url)}" target="_blank" rel="noopener noreferrer">Open</a>` : ''}
                  </div>
                </div>
              `).join('')}
            </div>`
          : `<div class="hub-quiet-note">
              ${repo.note
                ? esc(repo.note)
                : (repo.isGitRepo ? 'No open pull requests found for this repository.' : 'Initialize Git in this folder to track branches and pull requests.')}
            </div>`

        return `
          <article class="hub-card">
            <div class="hub-card-head">
              <div class="hub-card-id">
                <span class="proj-tile${hasImg ? ' has-img' : ''}">${tile}</span>
                <div class="min-w-0">
                  <div class="hub-card-title">${esc(repo.projectName)}</div>
                  <div class="hub-meta-line">
                    <span class="hub-mono-tag">${icon('git-branch', 'ti-xs')} ${esc(repo.branch)}</span>
                    <span class="badge ${repo.changedFiles > 0 ? 'warn' : 'ok'}">${repo.changedFiles > 0 ? `${repo.changedFiles} changed` : 'Clean tree'}</span>
                    ${repo.remoteUrl ? `<span class="truncate muted">${esc(repo.remoteUrl.replace(/^https?:\/\//, ''))}</span>` : ''}
                  </div>
                </div>
              </div>
              <div class="hub-row-actions">
                ${repo.isGitRepo ? `<button type="button" class="btn sm btn-light" data-act="pr-review-branch" data-pid="${esc(repo.projectId)}" data-branch="${esc(repo.branch)}">Review branch</button>` : ''}
                ${compareUrl ? `<a class="btn sm btn-ghost" href="${esc(compareUrl)}" target="_blank" rel="noopener noreferrer">Create PR</a>` : ''}
                ${pullsUrl ? `<a class="btn sm btn-ghost" href="${esc(pullsUrl)}" target="_blank" rel="noopener noreferrer">GitHub</a>` : ''}
                <button type="button" class="btn sm btn-ghost" data-act="pr-open-diff">Changes</button>
              </div>
            </div>
            ${prListHtml}
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('prs', `
          <button type="button" class="btn sm btn-ghost" data-act="hub-refresh" ${bucket.loading ? 'disabled' : ''}>
            ${icon('refresh')}<span>${bucket.loading ? 'Refreshing…' : 'Refresh'}</span>
          </button>
        `)}
        ${filterHtml}
        <div class="hub-stack">${body}</div>
      </div>`
  }

  // ───────────────────── 2. Scheduled ─────────────────────
  function renderScheduled() {
    const bucket = local.scheduled
    const editing = bucket.editingId ? bucket.items.find((t) => t.id === bucket.editingId) : null
    const selInterval = editing ? editing.intervalMinutes : bucket.draftInterval

    const formHtml = bucket.formOpen ? `
      <form class="hub-card hub-form" data-form="scheduled">
        <div class="hub-form-title">${editing ? 'Edit scheduled task' : 'New scheduled task'}</div>
        <div class="hub-form-grid">
          <div class="field">
            <label for="sched-name">Task name</label>
            <input id="sched-name" name="name" class="input" required placeholder="e.g. Daily test & lint sweep" value="${esc(editing?.name || '')}" />
          </div>
          <div class="field">
            <span class="field-label">Project</span>
            <input type="hidden" name="projectId" value="${esc(editing?.projectId || '')}" />
            <button type="button" class="dropdown-btn" data-act="pick-sched-project" aria-haspopup="menu" aria-expanded="false">
              ${icon('folder', 'ti-sm')}
              <span class="label">${esc(projectLabel(editing?.projectId || '', 'Default / No project'))}</span>
              ${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="field">
          <label>Cadence</label>
          <div class="hub-chip-row">
            ${SCHEDULE_PRESETS.map((p) => `
              <button type="button" class="hub-pill${selInterval === p.minutes ? ' active' : ''}" data-act="sched-interval" data-val="${p.minutes}">${esc(p.label)}</button>
            `).join('')}
          </div>
        </div>
        <div class="field">
          <label for="sched-prompt">Prompt</label>
          <textarea id="sched-prompt" name="prompt" class="input hub-textarea" rows="3" required placeholder="Describe what the agent should check or run each time…">${esc(editing?.prompt || '')}</textarea>
        </div>
        <div class="hub-form-foot">
          <button type="button" class="btn sm btn-ghost" data-act="sched-cancel">Cancel</button>
          <button type="submit" class="btn sm btn-light">${editing ? 'Save changes' : 'Create schedule'}</button>
        </div>
      </form>` : ''

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">Loading scheduled tasks…</span></div>`
    } else if (!bucket.items.length) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.scheduled}</div>
          <div class="hub-empty-title">No scheduled automations yet</div>
          <p class="hub-empty-sub">Create a recurring prompt or start from one of these quick templates:</p>
          <div class="hub-template-grid">
            ${SCHEDULE_TEMPLATES.map((tpl, idx) => `
              <button type="button" class="hub-template-card" data-act="sched-template" data-idx="${idx}">
                <div class="hub-template-head">
                  <span>${esc(tpl.name)}</span>
                  <span class="badge">${esc(tpl.scheduleLabel)}</span>
                </div>
                <p class="hub-template-desc">${esc(tpl.prompt)}</p>
              </button>
            `).join('')}
          </div>
        </div>`
    } else {
      listHtml = bucket.items.map((task) => {
        const proj = task.projectId ? projectById(task.projectId) : null
        const isRunningNow = bucket.runningId === task.id
        return `
          <article class="hub-card">
            <div class="hub-card-head">
              <div class="hub-card-id">
                <button type="button" class="switch" role="switch" aria-checked="${task.enabled ? 'true' : 'false'}" data-act="sched-toggle" data-id="${esc(task.id)}" title="${task.enabled ? 'Pause schedule' : 'Enable schedule'}"></button>
                <div class="min-w-0">
                  <div class="hub-card-title-row">
                    <span class="hub-card-title">${esc(task.name)}</span>
                    <span class="badge ${task.enabled ? 'info' : ''}">${esc(task.scheduleLabel)}</span>
                    ${proj ? `<span class="badge">${esc(proj.name)}</span>` : ''}
                  </div>
                  <p class="hub-card-desc">${esc(task.prompt)}</p>
                  <div class="hub-meta-line">
                    <span>Last run: ${task.lastRunAt ? relTime(task.lastRunAt) : 'Never'}</span>
                    <span>·</span>
                    <span>Next: ${task.enabled ? fmtDue(task.nextRunAt) : 'Paused'}</span>
                    ${task.lastThreadId ? `<span>·</span><button type="button" class="hub-inline-link" data-act="open-thread-ref" data-tid="${esc(task.lastThreadId)}">Open last thread</button>` : ''}
                  </div>
                </div>
              </div>
              <div class="hub-row-actions">
                <button type="button" class="btn sm btn-light" data-act="sched-run" data-id="${esc(task.id)}" ${isRunningNow ? 'disabled' : ''}>
                  ${isRunningNow ? 'Starting…' : 'Run now'}
                </button>
                <button type="button" class="icon-btn sm" data-act="sched-edit" data-id="${esc(task.id)}" title="Edit">${icon('edit')}</button>
                <button type="button" class="icon-btn sm" data-act="sched-delete" data-id="${esc(task.id)}" title="Delete">${icon('trash')}</button>
              </div>
            </div>
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('scheduled', `
          <button type="button" class="btn sm btn-light" data-act="sched-new">
            ${icon('plus')}<span>New schedule</span>
          </button>
        `)}
        ${formHtml}
        <div class="hub-stack">${listHtml}</div>
      </div>`
  }

  // ───────────────────── 3. Ideas ─────────────────────
  function renderIdeas() {
    const bucket = local.ideas
    const q = bucket.search.trim().toLowerCase()
    const filtered = bucket.items.filter((it) => {
      if (bucket.statusFilter !== 'all' && it.status !== bucket.statusFilter) return false
      if (q && !`${it.title} ${it.notes} ${it.tag}`.toLowerCase().includes(q)) return false
      return true
    })

    const counts = {
      all: bucket.items.length,
      open: bucket.items.filter((x) => x.status === 'open').length,
      'in-progress': bucket.items.filter((x) => x.status === 'in-progress').length,
      done: bucket.items.filter((x) => x.status === 'done').length,
    }

    const captureHtml = `
      <form class="hub-capture" data-form="idea-capture">
        <div class="hub-capture-row">
          <input name="title" class="hub-capture-input" placeholder="Capture a feature idea, bug, or refactor… (press Enter)" autocomplete="off" required />
          <div class="hub-capture-controls">
            <input type="hidden" name="tag" value="${esc(bucket.draftTag)}" />
            <button type="button" class="hub-capture-pick" data-act="pick-idea-tag" aria-haspopup="menu" aria-expanded="false" title="Category">
              <span class="label">${esc(bucket.draftTag)}</span>
              ${icon('chevron-down')}
            </button>
            <input type="hidden" name="projectId" value="${esc(bucket.draftProjectId)}" />
            <button type="button" class="hub-capture-pick" data-act="pick-idea-project" aria-haspopup="menu" aria-expanded="false" title="Project">
              ${icon('folder', 'ti-xs')}
              <span class="label truncate">${esc(projectLabel(bucket.draftProjectId, 'No project'))}</span>
              ${icon('chevron-down')}
            </button>
            <button type="submit" class="btn sm btn-light hub-capture-add">${icon('plus')}<span>Add</span></button>
          </div>
        </div>
      </form>`

    const filterHtml = `
      <div class="hub-toolbar">
        <div class="hub-filter-bar">
          ${[
            ['all', `All (${counts.all})`],
            ['open', `Open (${counts.open})`],
            ['in-progress', `In progress (${counts['in-progress']})`],
            ['done', `Done (${counts.done})`],
          ].map(([val, lbl]) => `
            <button type="button" class="hub-pill${bucket.statusFilter === val ? ' active' : ''}" data-act="idea-filter" data-val="${val}">${lbl}</button>
          `).join('')}
        </div>
        <label class="hub-search">
          ${icon('search')}
          <input type="search" data-idea-search placeholder="Filter ideas…" value="${esc(bucket.search)}" autocomplete="off" spellcheck="false" />
        </label>
      </div>`

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">Loading ideas…</span></div>`
    } else if (!filtered.length) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.ideas}</div>
          <div class="hub-empty-title">${bucket.items.length ? 'No matching ideas' : 'Capture your next idea'}</div>
          <p class="hub-empty-sub">${bucket.items.length ? 'Try another filter or search term.' : 'Type an idea above and press Enter. Launch any idea directly into a thread whenever you are ready.'}</p>
        </div>`
    } else {
      listHtml = filtered.map((idea) => {
        const proj = idea.projectId ? projectById(idea.projectId) : null
        const expanded = bucket.expandedId === idea.id
        const isDone = idea.status === 'done'
        return `
          <article class="hub-card${isDone ? ' is-done' : ''}">
            <div class="hub-card-head">
              <div class="hub-card-id">
                <button type="button" class="hub-check${isDone ? ' checked' : ''}" data-act="idea-toggle-done" data-id="${esc(idea.id)}" title="${isDone ? 'Mark open' : 'Mark done'}" aria-label="${isDone ? 'Mark open' : 'Mark done'}">
                  ${isDone ? icon('check', 'ti-xs') : ''}
                </button>
                <div class="min-w-0">
                  <div class="hub-card-title-row">
                    <button type="button" class="hub-card-title-btn" data-act="idea-expand" data-id="${esc(idea.id)}">${esc(idea.title)}</button>
                    <span class="badge">${esc(idea.tag)}</span>
                    ${idea.status === 'in-progress' ? `<span class="badge info">In progress</span>` : ''}
                    ${proj ? `<span class="badge">${esc(proj.name)}</span>` : ''}
                  </div>
                  ${!expanded && idea.notes ? `<p class="hub-card-desc">${esc(idea.notes)}</p>` : ''}
                  <div class="hub-meta-line">
                    <span>Updated ${relTime(idea.updatedAt)}</span>
                  </div>
                </div>
              </div>
              <div class="hub-row-actions">
                ${idea.threadId
                  ? `<button type="button" class="btn sm btn-ghost" data-act="open-thread-ref" data-tid="${esc(idea.threadId)}">Open thread</button>`
                  : `<button type="button" class="btn sm btn-light" data-act="idea-start-thread" data-id="${esc(idea.id)}">Start thread</button>`}
                <button type="button" class="icon-btn sm" data-act="idea-expand" data-id="${esc(idea.id)}" title="Notes">${icon('edit')}</button>
                <button type="button" class="icon-btn sm" data-act="idea-delete" data-id="${esc(idea.id)}" title="Delete">${icon('trash')}</button>
              </div>
            </div>
            ${expanded ? `
              <form class="hub-inline-editor" data-form="idea-notes" data-id="${esc(idea.id)}">
                <textarea name="notes" class="input hub-textarea" rows="3" placeholder="Add implementation notes, acceptance criteria, or links…">${esc(idea.notes || '')}</textarea>
                <div class="hub-form-foot">
                  <button type="button" class="btn sm btn-ghost" data-act="idea-expand" data-id="${esc(idea.id)}">Close</button>
                  <button type="submit" class="btn sm btn-light">Save notes</button>
                </div>
              </form>` : ''}
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('ideas')}
        ${captureHtml}
        ${filterHtml}
        <div class="hub-stack">${listHtml}</div>
      </div>`
  }

  // ───────────────────── 4. Skills ─────────────────────
  function renderSkills() {
    const bucket = local.skills
    const q = bucket.search.trim().toLowerCase()
    const filtered = bucket.items.filter((sk) => {
      if (bucket.scopeFilter !== 'all' && sk.scope !== bucket.scopeFilter) return false
      if (q && !`${sk.name} ${sk.description} ${sk.source}`.toLowerCase().includes(q)) return false
      return true
    })

    const formHtml = bucket.formOpen ? `
      <form class="hub-card hub-form" data-form="skill-create">
        <div class="hub-form-title">Create a reusable SKILL.md</div>
        <div class="hub-form-grid">
          <div class="field">
            <label for="skill-name">Skill name</label>
            <input id="skill-name" name="name" class="input" required placeholder="e.g. PR Security Audit" />
          </div>
          <div class="field">
            <span class="field-label">Save location</span>
            <input type="hidden" name="projectId" value="" />
            <button type="button" class="dropdown-btn" data-act="pick-skill-project" aria-haspopup="menu" aria-expanded="false">
              ${icon('folder', 'ti-sm')}
              <span class="label">Star Code custom skills (all projects)</span>
              ${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="field">
          <label for="skill-desc">Short description</label>
          <input id="skill-desc" name="description" class="input" placeholder="When should agents use this skill?" />
        </div>
        <div class="field">
          <label for="skill-content">Instructions (Markdown)</label>
          <textarea id="skill-content" name="content" class="input hub-textarea" rows="5" required placeholder="# Steps&#10;1. Inspect changed files…&#10;2. Run tests before finalizing…"></textarea>
        </div>
        <div class="hub-form-foot">
          <button type="button" class="btn sm btn-ghost" data-act="skill-cancel">Cancel</button>
          <button type="submit" class="btn sm btn-light">Save skill</button>
        </div>
      </form>` : ''

    const counts = {
      all: bucket.items.length,
      custom: bucket.items.filter((x) => x.scope === 'custom').length,
      project: bucket.items.filter((x) => x.scope === 'project').length,
      global: bucket.items.filter((x) => x.scope === 'global').length,
    }

    const toolbarHtml = `
      <div class="hub-toolbar">
        <div class="hub-filter-bar">
          ${[
            ['all', `All (${counts.all})`],
            ['custom', `Custom (${counts.custom})`],
            ['project', `Project (${counts.project})`],
            ['global', `Global (${counts.global})`],
          ].map(([val, lbl]) => `
            <button type="button" class="hub-pill${bucket.scopeFilter === val ? ' active' : ''}" data-act="skill-filter" data-val="${val}">${lbl}</button>
          `).join('')}
        </div>
        <label class="hub-search">
          ${icon('search')}
          <input type="search" data-skill-search placeholder="Search skills…" value="${esc(bucket.search)}" autocomplete="off" spellcheck="false" />
        </label>
      </div>`

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">Scanning workspace and global SKILL.md files…</span></div>`
    } else if (!filtered.length) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.skills}</div>
          <div class="hub-empty-title">${bucket.items.length ? 'No matching skills' : 'No skills found yet'}</div>
          <p class="hub-empty-sub">Star Code scans <code>.agents/skills</code>, <code>~/.claude/skills</code>, <code>~/.codex/skills</code>, and <code>~/.gemini/skills</code>, or you can create your own skill right here.</p>
        </div>`
    } else {
      listHtml = `<div class="hub-skills-grid">${filtered.map((sk) => {
        const expanded = bucket.expandedId === sk.id
        const scopeLabel = sk.scope === 'custom' ? 'Custom' : sk.source
        return `
          <article class="hub-skill-card${expanded ? ' is-expanded' : ''}">
            <div class="hub-skill-top">
              <button type="button" class="hub-skill-name truncate" data-act="skill-expand" data-id="${esc(sk.id)}" title="${esc(sk.name)}">${esc(sk.name)}</button>
              <span class="badge ${sk.scope === 'custom' ? 'info' : ''}" title="${esc(sk.scope)} · ${esc(sk.source)}">${esc(scopeLabel)}</span>
            </div>
            <p class="hub-skill-desc" title="${esc(sk.description)}">${esc(sk.description)}</p>
            <div class="hub-skill-foot">
              <button type="button" class="btn xs btn-ghost hub-skill-use" data-act="skill-use" data-id="${esc(sk.id)}">Use</button>
              <div class="hub-skill-icons">
                <button type="button" class="icon-btn xs" data-act="skill-expand" data-id="${esc(sk.id)}" title="${expanded ? 'Hide details' : 'View SKILL.md'}">${icon('eye')}</button>
                <button type="button" class="icon-btn xs" data-act="skill-open-folder" data-path="${esc(sk.path)}" title="Open skill folder">${icon('folder-open')}</button>
                ${sk.editable ? `<button type="button" class="icon-btn xs" data-act="skill-delete" data-id="${esc(sk.id)}" title="Delete skill">${icon('trash')}</button>` : ''}
              </div>
            </div>
            ${expanded ? `
              <div class="hub-skill-preview">
                <div class="hub-meta-line"><code>${esc(sk.path)}</code></div>
                <pre class="hub-skill-body">${esc(sk.content || '(Empty skill instructions)')}</pre>
              </div>` : ''}
          </article>`
      }).join('')}</div>`
    }

    return `
      <div class="hub-inner is-wide">
        ${renderHeader('skills', `
          <button type="button" class="btn sm btn-ghost" data-act="hub-refresh" ${bucket.loading ? 'disabled' : ''}>${icon('refresh')}<span>Rescan</span></button>
          <button type="button" class="btn sm btn-light" data-act="skill-new">${icon('plus')}<span>New skill</span></button>
        `)}
        ${formHtml}
        ${toolbarHtml}
        ${listHtml}
      </div>`
  }

  // ───────────────────── 5. Connectors ─────────────────────
  function renderConnectors() {
    const bucket = local.connectors
    const editing = bucket.editingId ? bucket.items.find((c) => c.id === bucket.editingId) : null
    const pre = editing || bucket.prefill
    const transport = bucket.draftTransport || pre?.transport || 'stdio'

    const formHtml = bucket.formOpen ? `
      <form class="hub-card hub-form" data-form="connector">
        <div class="hub-form-title">${editing ? 'Edit MCP connector' : 'Add MCP connector'}</div>
        <div class="hub-form-grid">
          <div class="field">
            <label for="conn-name">Name</label>
            <input id="conn-name" name="name" class="input" required placeholder="e.g. GitHub, Linear, Postgres" value="${esc(pre?.name || '')}" />
          </div>
          <div class="field">
            <label>Transport</label>
            <div class="hub-chip-row">
              <button type="button" class="hub-pill${transport === 'stdio' ? ' active' : ''}" data-act="conn-transport" data-val="stdio">Stdio (CLI)</button>
              <button type="button" class="hub-pill${transport === 'http' ? ' active' : ''}" data-act="conn-transport" data-val="http">HTTP / SSE</button>
            </div>
          </div>
        </div>
        ${transport === 'http' ? `
          <div class="field">
            <label for="conn-url">Server URL</label>
            <input id="conn-url" name="url" class="input" required placeholder="https://mcp.example.com/sse" value="${esc(pre?.url || '')}" />
          </div>` : `
          <div class="hub-form-grid">
            <div class="field">
              <label for="conn-cmd">Command</label>
              <input id="conn-cmd" name="command" class="input" required placeholder="npx" value="${esc(pre?.command || '')}" />
            </div>
            <div class="field">
              <label for="conn-args">Arguments (space-separated)</label>
              <input id="conn-args" name="args" class="input" placeholder="-y @modelcontextprotocol/server-github" value="${esc((pre?.args || []).join(' '))}" />
            </div>
          </div>`}
        <div class="field">
          <label for="conn-desc">Description</label>
          <input id="conn-desc" name="description" class="input" placeholder="What tools or data does this connector expose?" value="${esc(pre?.description || '')}" />
        </div>
        <div class="hub-form-foot">
          <button type="button" class="btn sm btn-ghost" data-act="conn-cancel">Cancel</button>
          <button type="submit" class="btn sm btn-light">${editing ? 'Save connector' : 'Add connector'}</button>
        </div>
      </form>` : ''

    const existingNames = new Set(bucket.items.map((c) => c.name.toLowerCase()))
    const presetsHtml = `
      <div class="hub-presets-section">
        <div class="hub-section-label">Popular MCP presets</div>
        <div class="hub-chip-row">
          ${CONNECTOR_PRESETS.map((p, idx) => {
            const added = existingNames.has(p.name.toLowerCase())
            return `<button type="button" class="hub-preset-chip${added ? ' added' : ''}" data-act="conn-preset" data-idx="${idx}">
              <span>${esc(p.name)}</span>
              <span class="muted">${added ? 'Added' : '+ Add'}</span>
            </button>`
          }).join('')}
        </div>
      </div>`

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">Loading MCP connectors…</span></div>`
    } else if (!bucket.items.length) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.connectors}</div>
          <div class="hub-empty-title">No connectors configured yet</div>
          <p class="hub-empty-sub">Pick a preset above or add any custom Stdio or HTTP MCP server. Star Code also automatically surfaces MCP servers configured in Claude, Codex, and Antigravity.</p>
        </div>`
    } else {
      listHtml = bucket.items.map((conn) => {
        const endpoint = conn.transport === 'http'
          ? (conn.url || '')
          : [conn.command, ...(conn.args || [])].filter(Boolean).join(' ')
        const sourceLabel = conn.source === 'star-code' ? 'Star Code' : conn.source.charAt(0).toUpperCase() + conn.source.slice(1)
        const statusCls = conn.status === 'connected' ? 'ok' : conn.status === 'error' ? 'danger' : conn.status === 'connecting' ? 'info' : ''
        const statusTxt = conn.status === 'connected'
          ? `Connected · ${conn.toolCount || 0} tool${conn.toolCount === 1 ? '' : 's'}`
          : conn.status === 'error'
            ? 'Error'
            : conn.status === 'connecting'
              ? 'Connecting…'
              : conn.enabled ? 'Ready' : 'Disabled'
        const toolsPreview = Array.isArray(conn.toolNames) && conn.toolNames.length
          ? `<div class="hub-chip-row" style="margin-top:6px">${conn.toolNames.slice(0, 8).map((n) => `<span class="hub-mono-tag">${esc(n)}</span>`).join('')}${conn.toolNames.length > 8 ? `<span class="muted">+${conn.toolNames.length - 8} more</span>` : ''}</div>`
          : ''
        return `
          <article class="hub-card">
            <div class="hub-card-head">
              <div class="hub-card-id">
                ${conn.editable
                  ? `<button type="button" class="switch" role="switch" aria-checked="${conn.enabled ? 'true' : 'false'}" data-act="conn-toggle" data-id="${esc(conn.id)}" title="${conn.enabled ? 'Disable connector' : 'Enable connector'}"></button>`
                  : `<span class="hub-status-dot ${conn.status === 'connected' ? 'ok' : conn.enabled ? 'ok' : ''}" title="${esc(statusTxt)}"></span>`}
                <div class="min-w-0">
                  <div class="hub-card-title-row">
                    <span class="hub-card-title">${esc(conn.name)}</span>
                    <span class="badge">${esc(conn.transport.toUpperCase())}</span>
                    <span class="badge ${conn.source === 'star-code' ? 'info' : ''}">${esc(sourceLabel)}</span>
                    <span class="badge ${statusCls}" title="${esc(conn.statusDetail || statusTxt)}">${esc(statusTxt)}</span>
                  </div>
                  ${conn.description ? `<p class="hub-card-desc">${esc(conn.description)}</p>` : ''}
                  ${conn.status === 'error' && conn.statusDetail ? `<div class="hub-meta-line" style="color:var(--tint-danger-fg)">${esc(conn.statusDetail)}</div>` : ''}
                  ${endpoint ? `<div class="hub-meta-line"><code class="hub-endpoint">${esc(endpoint)}</code></div>` : ''}
                  ${toolsPreview}
                </div>
              </div>
              <div class="hub-row-actions">
                ${conn.editable ? `
                  <button type="button" class="icon-btn sm" data-act="conn-edit" data-id="${esc(conn.id)}" title="Edit">${icon('edit')}</button>
                  <button type="button" class="icon-btn sm" data-act="conn-delete" data-id="${esc(conn.id)}" title="Delete">${icon('trash')}</button>
                ` : `<span class="hub-readonly-tag">Auto-detected</span>`}
              </div>
            </div>
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('connectors', `
          <button type="button" class="btn sm btn-ghost" data-act="hub-refresh" ${bucket.loading ? 'disabled' : ''}>${icon('refresh')}<span>Refresh</span></button>
          <button type="button" class="btn sm btn-light" data-act="conn-new">${icon('plus')}<span>Add connector</span></button>
        `)}
        ${presetsHtml}
        ${formHtml}
        <div class="hub-stack">${listHtml}</div>
      </div>`
  }

  // ───────────────────── 6. SSH Servers ─────────────────────
  function renderSsh() {
    const bucket = local.ssh
    const items = bucket.items.length ? bucket.items : (state.sshHosts || [])
    const editing = bucket.editingId ? items.find((h) => h.id === bucket.editingId) : null
    const pre = editing || bucket.prefill
    const auth = bucket.draftAuth || pre?.authKind || 'key'

    const discoverHtml = bucket.discoverOpen ? `
      <div class="hub-card hub-presets-card">
        <div class="hub-card-head">
          <div class="hub-presets-label">Found in ~/.ssh/config</div>
          <button type="button" class="icon-btn xs" data-act="ssh-close-discover" title="Close">${icon('x')}</button>
        </div>
        ${!bucket.discovered.length
          ? `<div class="hub-meta-line">No non-wildcard Host entries found in <code>~/.ssh/config</code>.</div>`
          : `<div class="hub-presets-row">
              ${bucket.discovered.map((c, idx) => {
                const exists = items.some((h) => h.host.toLowerCase() === c.host.toLowerCase() && h.username.toLowerCase() === c.username.toLowerCase())
                return `<button type="button" class="hub-preset-chip${exists ? ' added' : ''}" data-act="ssh-import-item" data-idx="${idx}">
                  ${icon(exists ? 'check' : 'plus', 'ti-xs')}
                  <span>${esc(c.alias)}</span>
                  <span class="muted mono">${esc(c.username)}@${esc(c.host)}</span>
                </button>`
              }).join('')}
            </div>`}
      </div>` : ''

    const formHtml = bucket.formOpen ? `
      <form class="hub-card hub-form" data-form="ssh">
        <div class="hub-form-title">${editing ? `Edit "${esc(editing.name)}"` : 'Add SSH server'}</div>
        <div class="hub-form-grid">
          <label class="field">
            <span class="field-label">Server name</span>
            <input class="input" id="ssh-name" name="name" required placeholder="e.g. Production VPS" value="${esc(pre?.name || pre?.alias || '')}" />
          </label>
          <label class="field">
            <span class="field-label">Host or IP address</span>
            <input class="input mono" name="host" required placeholder="e.g. 203.0.113.10 or vps.example.com" value="${esc(pre?.host || '')}" />
          </label>
          <label class="field">
            <span class="field-label">Username</span>
            <input class="input mono" name="username" required placeholder="root" value="${esc(pre?.username || 'root')}" />
          </label>
          <label class="field">
            <span class="field-label">Port</span>
            <input class="input mono" type="number" name="port" min="1" max="65535" value="${esc(pre?.port || 22)}" />
          </label>
        </div>

        <div class="field">
          <span class="field-label">Authentication</span>
          <div class="hub-pill-row">
            <button type="button" class="hub-pill${auth === 'key' ? ' active' : ''}" data-act="ssh-auth" data-val="key">SSH Key</button>
            <button type="button" class="hub-pill${auth === 'password' ? ' active' : ''}" data-act="ssh-auth" data-val="password">Password</button>
          </div>
        </div>

        ${auth === 'password' ? `
          <div class="hub-form-grid">
            <label class="field">
              <span class="field-label">Password${editing?.hasPassword ? ' (saved — leave blank to keep)' : ''}</span>
              <input class="input" type="password" name="password" ${editing?.hasPassword ? '' : 'required'} autocomplete="new-password" placeholder="${editing?.hasPassword ? '••••••••' : 'Server SSH password'}" />
            </label>
            <label class="field">
              <span class="field-label">Default remote directory (optional)</span>
              <input class="input mono" name="defaultPath" placeholder="/root or /var/www" value="${esc(pre?.defaultPath || '')}" />
            </label>
          </div>
        ` : `
          <div class="hub-form-grid">
            <label class="field">
              <span class="field-label">Private key path (optional — blank auto-checks ~/.ssh)</span>
              <input class="input mono" name="privateKeyPath" placeholder="~/.ssh/id_ed25519" value="${esc(pre?.privateKeyPath || '')}" />
            </label>
            <label class="field">
              <span class="field-label">Key passphrase${editing?.hasPassphrase ? ' (saved — leave blank to keep)' : ' (optional)'}</span>
              <input class="input" type="password" name="passphrase" autocomplete="new-password" placeholder="${editing?.hasPassphrase ? '••••••••' : 'Leave empty if unencrypted'}" />
            </label>
          </div>
          <label class="field">
            <span class="field-label">Default remote directory (optional)</span>
            <input class="input mono" name="defaultPath" placeholder="/root or /var/www" value="${esc(pre?.defaultPath || '')}" />
          </label>
        `}

        <label class="field">
          <span class="field-label">Notes (optional)</span>
          <input class="input" name="notes" placeholder="e.g. Debian 12 Hetzner box hosting Docker apps" value="${esc(pre?.notes || '')}" />
        </label>

        <div class="hub-form-actions">
          <button type="button" class="btn sm btn-ghost" data-act="ssh-cancel">Cancel</button>
          <button type="submit" class="btn sm btn-light">${editing ? 'Save changes' : 'Save server'}</button>
        </div>
      </form>` : ''

    let listHtml = ''
    if (bucket.loading && !items.length) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">Loading SSH servers…</span></div>`
    } else if (!items.length && !bucket.formOpen) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${icon('server')}</div>
          <div class="hub-empty-title">Connect your first SSH server</div>
          <div class="hub-empty-sub">Save VPS or remote machine credentials once. Open live xterm SSH terminals, install packages in one click, or ask the AI agent to run commands and configure services directly.</div>
          <div class="hub-empty-actions">
            <button type="button" class="btn sm btn-ghost" data-act="ssh-discover">${icon('download')}<span>Import ~/.ssh/config</span></button>
            <button type="button" class="btn sm btn-light" data-act="ssh-new">${icon('plus')}<span>Add server</span></button>
          </div>
        </div>`
    } else {
      listHtml = items.map((h) => {
        const testing = bucket.testingId === h.id
        const testRes = bucket.testResults[h.id] || null
        const installOpen = bucket.installId === h.id
        const installing = bucket.installingId === h.id
        const installRes = bucket.installResults[h.id] || null
        const fpShort = h.hostFingerprint ? `${h.hostFingerprint.slice(0, 22)}…` : ''
        return `
          <article class="hub-card ssh-card">
            <div class="hub-card-head">
              <div class="min-w-0">
                <div class="hub-card-title-row">
                  <span class="hub-status-dot ${testRes ? (testRes.ok ? 'ok' : 'err') : (h.lastConnectedAt ? 'ok' : '')}"></span>
                  <span class="hub-card-title">${esc(h.name)}</span>
                  <span class="badge">${h.authKind === 'password' ? 'Password' : 'SSH Key'}</span>
                  ${h.lastPkgManager ? `<span class="badge info">${esc(h.lastPkgManager)}</span>` : ''}
                  ${h.lastOs ? `<span class="badge">${esc(h.lastOs)}</span>` : ''}
                </div>
                <div class="hub-meta-line">
                  <code class="hub-endpoint">${esc(h.username)}@${esc(h.host)}:${esc(h.port)}</code>
                  ${h.defaultPath ? `<span>· <code class="mono">${esc(h.defaultPath)}</code></span>` : ''}
                  ${h.lastConnectedAt ? `<span>· Connected ${esc(relTime(h.lastConnectedAt))}</span>` : ''}
                  ${fpShort ? `<span title="${esc(h.hostFingerprint)}">· Key verified</span>` : ''}
                </div>
                ${h.notes ? `<p class="hub-card-desc">${esc(h.notes)}</p>` : ''}
              </div>
              <div class="hub-row-actions">
                <button type="button" class="btn sm btn-light" data-act="ssh-terminal" data-id="${esc(h.id)}" title="Open interactive SSH terminal">${icon('terminal-2')}<span>Terminal</span></button>
                <button type="button" class="btn sm btn-quiet" data-act="ssh-install-toggle" data-id="${esc(h.id)}" title="Install packages on server">${icon('download')}<span>Install</span></button>
                <button type="button" class="btn sm btn-quiet" data-act="ssh-ask-ai" data-id="${esc(h.id)}" title="Start an AI thread connected to this server">${icon('sparkles')}<span>Ask AI</span></button>
                <button type="button" class="btn sm btn-ghost" data-act="ssh-test" data-id="${esc(h.id)}" ${testing ? 'disabled' : ''}>${icon('refresh')}<span>${testing ? 'Testing…' : 'Test'}</span></button>
                ${h.hostFingerprint ? `<button type="button" class="icon-btn sm" data-act="ssh-reset-key" data-id="${esc(h.id)}" title="Reset saved host key fingerprint (use if server was rebuilt)">${icon('key')}</button>` : ''}
                <button type="button" class="icon-btn sm" data-act="ssh-edit" data-id="${esc(h.id)}" title="Edit server">${icon('edit')}</button>
                <button type="button" class="icon-btn sm" data-act="ssh-delete" data-id="${esc(h.id)}" title="Delete server">${icon('trash')}</button>
              </div>
            </div>

            ${testRes ? `
              <div class="ssh-status-banner ${testRes.ok ? 'ok' : 'err'}">
                ${icon(testRes.ok ? 'circle-check' : 'alert-triangle', 'ti-xs')}
                <div class="min-w-0">
                  <div>${esc(testRes.detail)}</div>
                  ${testRes.ok && (testRes.uptime || testRes.disk) ? `<div class="ssh-probe-meta">${[testRes.uptime, testRes.disk ? `Disk /: ${testRes.disk}` : ''].filter(Boolean).map(esc).join('  ·  ')}</div>` : ''}
                </div>
              </div>` : ''}

            ${installOpen ? `
              <div class="ssh-install-panel">
                <div class="ssh-presets">
                  <span class="ssh-presets-lbl">Quick install</span>
                  ${SSH_INSTALL_PRESETS.map((p, idx) => `
                    <button type="button" class="hub-preset-chip" data-act="ssh-install-preset" data-id="${esc(h.id)}" data-idx="${idx}" ${installing ? 'disabled' : ''}>
                      ${icon('plus', 'ti-xs')}<span>${esc(p.label)}</span>
                    </button>
                  `).join('')}
                </div>
                <form class="ssh-install-form" data-form="ssh-install" data-id="${esc(h.id)}">
                  <input class="input mono" name="packages" placeholder="Package names separated by spaces (e.g. nginx certbot redis-server)" ${installing ? 'disabled' : ''} required />
                  <button type="submit" class="btn sm btn-light" ${installing ? 'disabled' : ''}>${icon('download')}<span>${installing ? 'Installing…' : 'Install'}</span></button>
                </form>
                ${installRes ? `
                  <div class="ssh-output ${installRes.exitCode === 0 ? 'ok' : 'err'}">
                    <div class="ssh-output-head">
                      <span>${installRes.exitCode === 0 ? 'Installed cleanly' : `Exited with code ${installRes.exitCode}`} · ${esc(Math.round(installRes.durationMs / 100) / 10)}s</span>
                      <button type="button" class="icon-btn xs" data-act="ssh-clear-output" data-id="${esc(h.id)}" title="Dismiss">${icon('x')}</button>
                    </div>
                    <pre>${esc((installRes.stdout || '') + (installRes.stderr ? (installRes.stdout ? '\n' : '') + installRes.stderr : '') || '(no output)')}</pre>
                  </div>` : ''}
              </div>` : ''}
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('ssh', `
          <button type="button" class="btn sm btn-ghost" data-act="ssh-discover">${icon('download')}<span>Import ~/.ssh/config</span></button>
          <button type="button" class="btn sm btn-ghost" data-act="hub-refresh" ${bucket.loading ? 'disabled' : ''}>${icon('refresh')}<span>Refresh</span></button>
          <button type="button" class="btn sm btn-light" data-act="ssh-new">${icon('plus')}<span>Add server</span></button>
        `)}
        ${discoverHtml}
        ${formHtml}
        <div class="hub-stack">${listHtml}</div>
      </div>`
  }

  function render() {
    const hub = currentHub()
    if (!hub) return
    if (hub === 'prs') root.innerHTML = renderPrs()
    else if (hub === 'scheduled') root.innerHTML = renderScheduled()
    else if (hub === 'ideas') root.innerHTML = renderIdeas()
    else if (hub === 'skills') root.innerHTML = renderSkills()
    else if (hub === 'connectors') root.innerHTML = renderConnectors()
    else if (hub === 'ssh') root.innerHTML = renderSsh()
  }

  // ───────────────────── Events ─────────────────────
  root.addEventListener('input', (e) => {
    if (e.target.matches('[data-idea-search]')) {
      const pos = e.target.selectionStart
      local.ideas.search = e.target.value
      render()
      const inp = root.querySelector('[data-idea-search]')
      if (inp) { inp.focus(); try { inp.setSelectionRange(pos, pos) } catch {} }
    } else if (e.target.matches('[data-skill-search]')) {
      const pos = e.target.selectionStart
      local.skills.search = e.target.value
      render()
      const inp = root.querySelector('[data-skill-search]')
      if (inp) { inp.focus(); try { inp.setSelectionRange(pos, pos) } catch {} }
    }
  })

  root.addEventListener('submit', async (e) => {
    const form = e.target.closest('[data-form]')
    if (!form) return
    e.preventDefault()
    const kind = form.dataset.form
    const fd = new FormData(form)

    try {
      if (kind === 'scheduled') {
        const name = String(fd.get('name') || '').trim()
        const prompt = String(fd.get('prompt') || '').trim()
        const projectId = String(fd.get('projectId') || '').trim() || null
        const intervalMinutes = local.scheduled.draftInterval || 1440
        const preset = SCHEDULE_PRESETS.find((p) => p.minutes === intervalMinutes)
        const scheduleLabel = preset ? preset.label : `Every ${intervalMinutes}m`
        if (local.scheduled.editingId) {
          const updated = await api.updateScheduledTask(local.scheduled.editingId, {
            name, prompt, projectId, intervalMinutes, scheduleLabel,
          })
          local.scheduled.items = local.scheduled.items.map((x) => x.id === updated.id ? updated : x)
          toast('Schedule updated')
        } else {
          const created = await api.createScheduledTask({ name, prompt, projectId, intervalMinutes, scheduleLabel, enabled: true })
          local.scheduled.items = [created, ...local.scheduled.items]
          toast('Scheduled task created')
        }
        local.scheduled.formOpen = false
        local.scheduled.editingId = null
        render()
      } else if (kind === 'idea-capture') {
        const title = String(fd.get('title') || '').trim()
        if (!title) return
        const tag = String(fd.get('tag') || 'Feature')
        const projectId = String(fd.get('projectId') || '').trim() || null
        local.ideas.draftTag = tag
        local.ideas.draftProjectId = projectId || ''
        const created = await api.createIdea({ title, tag, projectId, notes: '' })
        local.ideas.items = [created, ...local.ideas.items]
        render()
        root.querySelector('.hub-capture-input')?.focus()
      } else if (kind === 'idea-notes') {
        const id = form.dataset.id
        const notes = String(fd.get('notes') || '')
        const updated = await api.updateIdea(id, { notes })
        local.ideas.items = local.ideas.items.map((x) => x.id === updated.id ? updated : x)
        local.ideas.expandedId = null
        toast('Notes saved')
        render()
      } else if (kind === 'skill-create') {
        const name = String(fd.get('name') || '').trim()
        const description = String(fd.get('description') || '').trim()
        const content = String(fd.get('content') || '').trim()
        const projectId = String(fd.get('projectId') || '').trim() || null
        const created = await api.createSkill({ name, description, content, projectId })
        local.skills.items = [created, ...local.skills.items.filter((x) => x.id !== created.id)]
        local.skills.formOpen = false
        toast(`Saved skill "${created.name}"`)
        render()
      } else if (kind === 'connector') {
        const name = String(fd.get('name') || '').trim()
        const transport = local.connectors.draftTransport || 'stdio'
        const description = String(fd.get('description') || '').trim()
        const payload = {
          id: local.connectors.editingId || null,
          name,
          transport,
          description,
          enabled: true,
        }
        if (transport === 'http') {
          payload.url = String(fd.get('url') || '').trim()
          payload.command = null
          payload.args = []
        } else {
          payload.command = String(fd.get('command') || '').trim()
          payload.args = String(fd.get('args') || '').trim().split(/\s+/).filter(Boolean)
          payload.url = null
        }
        const saved = await api.upsertConnector(payload)
        local.connectors.items = [saved, ...local.connectors.items.filter((x) => x.id !== saved.id)]
        local.connectors.formOpen = false
        local.connectors.editingId = null
        local.connectors.prefill = null
        toast(`Saved connector "${saved.name}"`)
        render()
      } else if (kind === 'ssh') {
        const name = String(fd.get('name') || '').trim()
        const host = String(fd.get('host') || '').trim()
        const username = String(fd.get('username') || '').trim()
        const port = Number(fd.get('port') || 22) || 22
        const authKind = local.ssh.draftAuth || 'key'
        const saved = await api.upsertSshHost({
          id: local.ssh.editingId || null,
          name,
          host,
          port,
          username,
          authKind,
          privateKeyPath: authKind === 'key' ? (String(fd.get('privateKeyPath') || '').trim() || null) : null,
          passphrase: authKind === 'key' ? (String(fd.get('passphrase') || '') || null) : null,
          password: authKind === 'password' ? (String(fd.get('password') || '') || null) : null,
          defaultPath: String(fd.get('defaultPath') || '').trim() || null,
          notes: String(fd.get('notes') || '').trim(),
        })
        local.ssh.items = [saved, ...local.ssh.items.filter((x) => x.id !== saved.id)]
        state.sshHosts = local.ssh.items
        local.ssh.formOpen = false
        local.ssh.editingId = null
        local.ssh.prefill = null
        toast(`Saved SSH server "${saved.name}"`, 'ok')
        render()
      } else if (kind === 'ssh-install') {
        const hostId = form.dataset.id
        const raw = String(fd.get('packages') || '').trim()
        const pkgs = raw.split(/[\s,]+/).map((s) => s.trim()).filter(Boolean)
        if (!hostId || !pkgs.length) return
        local.ssh.installingId = hostId
        render()
        try {
          const res = await api.installSshPackages(hostId, pkgs, true)
          local.ssh.installResults[hostId] = res
          if (res.exitCode === 0) toast(`Installed ${pkgs.join(', ')}`, 'ok')
          else toast(`Install exited with code ${res.exitCode}`, 'error')
        } finally {
          local.ssh.installingId = null
          render()
        }
      }
    } catch (err) {
      toast(err.message || 'Action failed', 'error')
    }
  })

  root.addEventListener('click', async (e) => {
    const btn = e.target.closest('[data-act]')
    if (!btn || !root.contains(btn)) return
    const act = btn.dataset.act
    const id = btn.dataset.id

    try {
      switch (act) {
        case 'hub-refresh':
          loadHub(currentHub(), { force: true })
          break

        case 'open-thread-ref':
          if (btn.dataset.tid) openThread(btn.dataset.tid)
          break

        // Custom matte dropdown pickers (replaces native <select>)
        case 'pick-idea-tag': {
          const form = btn.closest('form')
          const hidden = form?.querySelector('input[name="tag"]')
          const current = hidden?.value || local.ideas.draftTag
          openDropdown(
            btn,
            IDEA_TAGS.map((t) => ({ value: t, label: t })),
            current,
            (val) => {
              local.ideas.draftTag = val
              if (hidden) hidden.value = val
              const lbl = btn.querySelector('.label')
              if (lbl) lbl.textContent = val
            },
            { align: 'end' }
          )
          break
        }
        case 'pick-idea-project': {
          const form = btn.closest('form')
          const hidden = form?.querySelector('input[name="projectId"]')
          const current = hidden?.value || ''
          openDropdown(
            btn,
            projectDropdownItems('No project'),
            current,
            (val, it) => {
              local.ideas.draftProjectId = val
              if (hidden) hidden.value = val
              const lbl = btn.querySelector('.label')
              if (lbl) lbl.textContent = it.label
            },
            { align: 'end' }
          )
          break
        }
        case 'pick-sched-project': {
          const form = btn.closest('form')
          const hidden = form?.querySelector('input[name="projectId"]')
          const current = hidden?.value || ''
          openDropdown(
            btn,
            projectDropdownItems('Default / No project'),
            current,
            (val, it) => {
              if (hidden) hidden.value = val
              const lbl = btn.querySelector('.label')
              if (lbl) lbl.textContent = it.label
            }
          )
          break
        }
        case 'pick-skill-project': {
          const form = btn.closest('form')
          const hidden = form?.querySelector('input[name="projectId"]')
          const current = hidden?.value || ''
          openDropdown(
            btn,
            projectDropdownItems('Star Code custom skills (all projects)', '(.agents/skills)'),
            current,
            (val, it) => {
              if (hidden) hidden.value = val
              const lbl = btn.querySelector('.label')
              if (lbl) lbl.textContent = it.label
            }
          )
          break
        }

        // Pull requests
        case 'pr-filter':
          local.prs.projectFilter = btn.dataset.val || 'all'
          render()
          break
        case 'pr-open-diff':
          setUI({ diffDrawer: true })
          break
        case 'pr-review-branch': {
          const branch = btn.dataset.branch || 'current branch'
          draftInNewThread(
            btn.dataset.pid || null,
            `Review my changes on branch "${branch}". Check for bugs, edge cases, missing tests, and code quality issues.`
          )
          break
        }
        case 'pr-review-item': {
          const num = btn.dataset.num
          const title = btn.dataset.title || ''
          const branch = btn.dataset.branch || ''
          draftInNewThread(
            btn.dataset.pid || null,
            `Review pull request #${num} ("${title}"${branch ? `, branch ${branch}` : ''}). Summarize the diff, highlight risks or regressions, and suggest concrete improvements.`
          )
          break
        }

        // Scheduled
        case 'sched-new':
          local.scheduled.formOpen = true
          local.scheduled.editingId = null
          local.scheduled.draftInterval = 1440
          render()
          root.querySelector('#sched-name')?.focus()
          break
        case 'sched-cancel':
          local.scheduled.formOpen = false
          local.scheduled.editingId = null
          render()
          break
        case 'sched-interval':
          local.scheduled.draftInterval = Number(btn.dataset.val) || 1440
          render()
          break
        case 'sched-edit': {
          const t = local.scheduled.items.find((x) => x.id === id)
          if (!t) break
          local.scheduled.formOpen = true
          local.scheduled.editingId = t.id
          local.scheduled.draftInterval = t.intervalMinutes
          render()
          root.querySelector('#sched-name')?.focus()
          break
        }
        case 'sched-toggle': {
          const t = local.scheduled.items.find((x) => x.id === id)
          if (!t) break
          const updated = await api.updateScheduledTask(id, { enabled: !t.enabled })
          local.scheduled.items = local.scheduled.items.map((x) => x.id === updated.id ? updated : x)
          render()
          break
        }
        case 'sched-run': {
          local.scheduled.runningId = id
          render()
          const res = await api.runScheduledTask(id)
          local.scheduled.runningId = null
          if (res.task) {
            local.scheduled.items = local.scheduled.items.map((x) => x.id === res.task.id ? res.task : x)
          }
          if (res.threadId) {
            toast('Scheduled run started')
            openThread(res.threadId)
          } else {
            render()
          }
          break
        }
        case 'sched-delete':
          await api.deleteScheduledTask(id)
          local.scheduled.items = local.scheduled.items.filter((x) => x.id !== id)
          toast('Scheduled task deleted')
          render()
          break
        case 'sched-template': {
          const tpl = SCHEDULE_TEMPLATES[Number(btn.dataset.idx)]
          if (!tpl) break
          const created = await api.createScheduledTask({
            name: tpl.name,
            prompt: tpl.prompt,
            projectId: state.projects[0]?.id || null,
            intervalMinutes: tpl.intervalMinutes,
            scheduleLabel: tpl.scheduleLabel,
            enabled: true,
          })
          local.scheduled.items = [created, ...local.scheduled.items]
          toast(`Added "${tpl.name}"`)
          render()
          break
        }

        // Ideas
        case 'idea-filter':
          local.ideas.statusFilter = btn.dataset.val || 'all'
          render()
          break
        case 'idea-expand':
          local.ideas.expandedId = local.ideas.expandedId === id ? null : id
          render()
          break
        case 'idea-toggle-done': {
          const it = local.ideas.items.find((x) => x.id === id)
          if (!it) break
          const next = it.status === 'done' ? 'open' : 'done'
          const updated = await api.updateIdea(id, { status: next })
          local.ideas.items = local.ideas.items.map((x) => x.id === updated.id ? updated : x)
          render()
          break
        }
        case 'idea-start-thread': {
          const it = local.ideas.items.find((x) => x.id === id)
          if (!it) break
          const detail = await api.createThread({
            projectId: it.projectId || state.projects[0]?.id || null,
            title: it.title.slice(0, 64),
          })
          const tid = detail.summary.id
          const updated = await api.updateIdea(id, { status: 'in-progress', threadId: tid })
          local.ideas.items = local.ideas.items.map((x) => x.id === updated.id ? updated : x)
          openThread(tid)
          const promptText = it.notes ? `${it.title}\n\n${it.notes}` : it.title
          setTimeout(() => {
            emit('composer:insert', promptText)
            emit('composer:focus')
          }, 80)
          break
        }
        case 'idea-delete':
          await api.deleteIdea(id)
          local.ideas.items = local.ideas.items.filter((x) => x.id !== id)
          render()
          break

        // Skills
        case 'skill-filter':
          local.skills.scopeFilter = btn.dataset.val || 'all'
          render()
          break
        case 'skill-new':
          local.skills.formOpen = true
          render()
          root.querySelector('#skill-name')?.focus()
          break
        case 'skill-cancel':
          local.skills.formOpen = false
          render()
          break
        case 'skill-expand':
          local.skills.expandedId = local.skills.expandedId === id ? null : id
          render()
          break
        case 'skill-use': {
          const sk = local.skills.items.find((x) => x.id === id)
          if (!sk) break
          draftInNewThread(
            state.projects[0]?.id || null,
            `Use the "${sk.name}" skill (${sk.path}) to `
          )
          break
        }
        case 'skill-open-folder': {
          const dir = parentDirOf(btn.dataset.path)
          if (dir) openExplorer(dir)
          break
        }
        case 'skill-delete':
          await api.deleteSkill(id)
          local.skills.items = local.skills.items.filter((x) => x.id !== id)
          toast('Skill removed')
          render()
          break

        // Connectors
        case 'conn-new':
          local.connectors.formOpen = true
          local.connectors.editingId = null
          local.connectors.prefill = null
          local.connectors.draftTransport = 'stdio'
          render()
          root.querySelector('#conn-name')?.focus()
          break
        case 'conn-cancel':
          local.connectors.formOpen = false
          local.connectors.editingId = null
          local.connectors.prefill = null
          render()
          break
        case 'conn-transport':
          local.connectors.draftTransport = btn.dataset.val || 'stdio'
          render()
          break
        case 'conn-preset': {
          const preset = CONNECTOR_PRESETS[Number(btn.dataset.idx)]
          if (!preset) break
          local.connectors.formOpen = true
          local.connectors.editingId = null
          local.connectors.prefill = preset
          local.connectors.draftTransport = preset.transport
          render()
          root.querySelector('#conn-name')?.focus()
          break
        }
        case 'conn-edit': {
          const c = local.connectors.items.find((x) => x.id === id)
          if (!c || !c.editable) break
          local.connectors.formOpen = true
          local.connectors.editingId = c.id
          local.connectors.prefill = null
          local.connectors.draftTransport = c.transport
          render()
          root.querySelector('#conn-name')?.focus()
          break
        }
        case 'conn-toggle': {
          const c = local.connectors.items.find((x) => x.id === id)
          if (!c || !c.editable) break
          const saved = await api.upsertConnector({
            id: c.id,
            name: c.name,
            transport: c.transport,
            command: c.command,
            args: c.args || [],
            url: c.url,
            description: c.description || '',
            enabled: !c.enabled,
          })
          local.connectors.items = local.connectors.items.map((x) => x.id === saved.id ? saved : x)
          render()
          break
        }
        case 'conn-delete':
          await api.deleteConnector(id)
          local.connectors.items = local.connectors.items.filter((x) => x.id !== id)
          toast('Connector deleted')
          render()
          break

        // SSH Servers
        case 'ssh-new':
          local.ssh.formOpen = true
          local.ssh.editingId = null
          local.ssh.prefill = null
          local.ssh.draftAuth = 'key'
          render()
          root.querySelector('#ssh-name')?.focus()
          break
        case 'ssh-cancel':
          local.ssh.formOpen = false
          local.ssh.editingId = null
          local.ssh.prefill = null
          render()
          break
        case 'ssh-auth':
          local.ssh.draftAuth = btn.dataset.val || 'key'
          render()
          break
        case 'ssh-discover': {
          const found = await api.discoverSshHosts()
          local.ssh.discovered = found || []
          local.ssh.discoverOpen = true
          render()
          break
        }
        case 'ssh-close-discover':
          local.ssh.discoverOpen = false
          render()
          break
        case 'ssh-import-item': {
          const c = local.ssh.discovered[Number(btn.dataset.idx)]
          if (!c) break
          local.ssh.formOpen = true
          local.ssh.editingId = null
          local.ssh.prefill = c
          local.ssh.draftAuth = 'key'
          local.ssh.discoverOpen = false
          render()
          root.querySelector('#ssh-name')?.focus()
          break
        }
        case 'ssh-edit': {
          const h = (local.ssh.items.length ? local.ssh.items : state.sshHosts).find((x) => x.id === id)
          if (!h) break
          local.ssh.formOpen = true
          local.ssh.editingId = h.id
          local.ssh.prefill = null
          local.ssh.draftAuth = h.authKind || 'key'
          render()
          root.querySelector('#ssh-name')?.focus()
          break
        }
        case 'ssh-delete': {
          if (!armed(btn)) break
          await api.deleteSshHost(id)
          local.ssh.items = local.ssh.items.filter((x) => x.id !== id)
          state.sshHosts = local.ssh.items
          delete local.ssh.testResults[id]
          delete local.ssh.installResults[id]
          toast('SSH server removed')
          render()
          break
        }
        case 'ssh-test': {
          local.ssh.testingId = id
          render()
          try {
            const res = await api.testSshHost(id)
            local.ssh.testResults[id] = res
            toast(res.detail, res.ok ? 'ok' : 'error')
          } finally {
            local.ssh.testingId = null
            render()
          }
          break
        }
        case 'ssh-reset-key': {
          const updated = await api.resetSshHostKey(id)
          local.ssh.items = local.ssh.items.map((x) => x.id === updated.id ? updated : x)
          delete local.ssh.testResults[id]
          toast(`Cleared saved host key for "${updated.name}"`, 'ok')
          render()
          break
        }
        case 'ssh-terminal': {
          const h = (local.ssh.items.length ? local.ssh.items : state.sshHosts).find((x) => x.id === id)
          if (!h) break
          const ctrl = getTerminalController()
          if (ctrl?.openSshTab) ctrl.openSshTab(h)
          else toast('Terminal is not ready yet', 'error')
          break
        }
        case 'ssh-install-toggle':
          local.ssh.installId = local.ssh.installId === id ? null : id
          render()
          if (local.ssh.installId) root.querySelector('.ssh-install-form input')?.focus()
          break
        case 'ssh-install-preset': {
          const preset = SSH_INSTALL_PRESETS[Number(btn.dataset.idx)]
          if (!preset || !id) break
          local.ssh.installingId = id
          render()
          try {
            const res = await api.installSshPackages(id, preset.pkgs, true)
            local.ssh.installResults[id] = res
            if (res.exitCode === 0) toast(`Installed ${preset.label}`, 'ok')
            else toast(`${preset.label} install exited with code ${res.exitCode}`, 'error')
          } finally {
            local.ssh.installingId = null
            render()
          }
          break
        }
        case 'ssh-clear-output':
          delete local.ssh.installResults[id]
          render()
          break
        case 'ssh-ask-ai': {
          const h = (local.ssh.items.length ? local.ssh.items : state.sshHosts).find((x) => x.id === id)
          if (!h) break
          draftInNewThread(null, `Connect to my SSH server "${h.name}" (${h.username}@${h.host}:${h.port}) using the SSH tools and `)
          break
        }

        default:
          break
      }
    } catch (err) {
      local.scheduled.runningId = null
      toast(err.message || 'Action failed', 'error')
      render()
    }
  })

  on('route', (route) => {
    if (route?.type === 'hub') {
      render()
      loadHub(route.hub, { force: route.hub === 'prs' })
    }
  })

  on('projects', () => {
    const hub = currentHub()
    if (hub === 'prs' || hub === 'skills') loadHub(hub, { force: true })
    else if (hub) render()
  })

  on('sshHosts', () => {
    local.ssh.items = state.sshHosts || []
    local.ssh.loaded = true
    if (currentHub() === 'ssh') render()
  })

  if (currentHub()) {
    render()
    loadHub(currentHub())
  }
}
