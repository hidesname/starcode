// src/components/hubView.js — workspace hub pages for the 5 sidebar sections:
// Pull requests, Scheduled, Ideas, Skills, and Connectors.

import { api } from '../core/api.js'
import { state, on, projectById, setUI, emit } from '../core/store.js'
import { openThread, draftInNewThread, openExplorer } from '../core/actions.js'
import { icon, esc, toast, openDropdown, armed } from '../core/util.js'
import {
  t, tp, bidi, fmtRelTime, fmtNumber, fmtDuration, getResolvedLocale,
} from '../core/i18n.js'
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
  { id: 'prs', labelKey: 'hub.prs.title', subtitleKey: 'hub.prs.subtitle', get label() { return t(this.labelKey) }, get subtitle() { return t(this.subtitleKey) } },
  { id: 'scheduled', labelKey: 'hub.scheduled.title', subtitleKey: 'hub.scheduled.subtitle', get label() { return t(this.labelKey) }, get subtitle() { return t(this.subtitleKey) } },
  { id: 'ideas', labelKey: 'hub.ideas.title', subtitleKey: 'hub.ideas.subtitle', get label() { return t(this.labelKey) }, get subtitle() { return t(this.subtitleKey) } },
  { id: 'skills', labelKey: 'hub.skills.title', subtitleKey: 'hub.skills.subtitle', get label() { return t(this.labelKey) }, get subtitle() { return t(this.subtitleKey) } },
  { id: 'connectors', labelKey: 'hub.connectors.title', subtitleKey: 'hub.connectors.subtitle', get label() { return t(this.labelKey) }, get subtitle() { return t(this.subtitleKey) } },
  { id: 'ssh', labelKey: 'hub.ssh.title', subtitleKey: 'hub.ssh.subtitle', get label() { return t(this.labelKey) }, get subtitle() { return t(this.subtitleKey) } },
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
  { labelKey: 'hub.ssh.preset.ufwFirewall', get label() { return t(this.labelKey) }, pkgs: ['ufw'] },
  { label: 'Fail2Ban', pkgs: ['fail2ban'] },
  { label: 'Certbot SSL', pkgs: ['certbot'] },
  { label: 'Redis', pkgs: ['redis-server'] },
  { label: 'PostgreSQL', pkgs: ['postgresql'] },
  { label: 'jq & ripgrep', pkgs: ['jq', 'ripgrep', 'fd', 'bat'] },
  { label: 'ncdu & tree', pkgs: ['ncdu', 'tree', 'lsof', 'unzip'] },
  { labelKey: 'hub.ssh.preset.buildTools', get label() { return t(this.labelKey) }, pkgs: ['build-essential'] },
  { label: 'Lazygit', pkgs: ['lazygit'] },
  { label: 'Speedtest', pkgs: ['speedtest-cli'] },
]

export const HUB_META = Object.fromEntries(HUB_ITEMS.map((item) => [item.id, item]))

const SCHEDULE_PRESETS = [
  { minutes: 15, labelKey: 'hub.scheduled.cadence.every15m', canonicalLabel: 'Every 15m', get label() { return t(this.labelKey) } },
  { minutes: 60, labelKey: 'hub.scheduled.cadence.hourly', canonicalLabel: 'Hourly', get label() { return t(this.labelKey) } },
  { minutes: 360, labelKey: 'hub.scheduled.cadence.every6h', canonicalLabel: 'Every 6h', get label() { return t(this.labelKey) } },
  { minutes: 1440, labelKey: 'hub.scheduled.cadence.daily', canonicalLabel: 'Daily', get label() { return t(this.labelKey) } },
  { minutes: 10080, labelKey: 'hub.scheduled.cadence.weekly', canonicalLabel: 'Weekly', get label() { return t(this.labelKey) } },
]

function cadenceDisplay(minutes, fallbackLabel = '') {
  const m = Number(minutes)
  const preset = SCHEDULE_PRESETS.find((p) => p.minutes === m)
  if (preset) return t(preset.labelKey)
  if (Number.isFinite(m) && m > 0) return tp('hub.scheduled.cadence.everyMinutes', m)
  return fallbackLabel || ''
}

const SCHEDULE_TEMPLATES = [
  {
    nameKey: 'hub.scheduled.template.healthCheck.name',
    promptKey: 'hub.scheduled.template.healthCheck.prompt',
    intervalMinutes: 1440,
    canonicalScheduleLabel: 'Daily',
  },
  {
    nameKey: 'hub.scheduled.template.depAudit.name',
    promptKey: 'hub.scheduled.template.depAudit.prompt',
    intervalMinutes: 10080,
    canonicalScheduleLabel: 'Weekly',
  },
  {
    nameKey: 'hub.scheduled.template.commitSummary.name',
    promptKey: 'hub.scheduled.template.commitSummary.prompt',
    intervalMinutes: 1440,
    canonicalScheduleLabel: 'Daily',
  },
]

const IDEA_TAGS = ['Feature', 'Bug', 'Refactor', 'Research', 'Polish']

const IDEA_TAG_KEYS = {
  Feature: 'hub.ideas.tag.feature',
  Bug: 'hub.ideas.tag.bug',
  Refactor: 'hub.ideas.tag.refactor',
  Research: 'hub.ideas.tag.research',
  Polish: 'hub.ideas.tag.polish',
}

function ideaTagLabel(tag) {
  const key = IDEA_TAG_KEYS[tag]
  return key ? t(key) : String(tag || '')
}

const CONNECTOR_PRESETS = [
  { name: 'GitHub', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-github'], descKey: 'hub.connectors.preset.github.desc', get description() { return t(this.descKey) } },
  { name: 'Context7', transport: 'stdio', command: 'npx', args: ['-y', '@upstash/context7-mcp'], descKey: 'hub.connectors.preset.context7.desc', get description() { return t(this.descKey) } },
  { name: 'Playwright', transport: 'stdio', command: 'npx', args: ['-y', '@playwright/mcp@latest'], descKey: 'hub.connectors.preset.playwright.desc', get description() { return t(this.descKey) } },
  { name: 'Filesystem', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-filesystem', '.'], descKey: 'hub.connectors.preset.filesystem.desc', get description() { return t(this.descKey) } },
  { name: 'Postgres', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-postgres'], descKey: 'hub.connectors.preset.postgres.desc', get description() { return t(this.descKey) } },
  { name: 'Linear', transport: 'http', url: 'https://mcp.linear.app/sse', descKey: 'hub.connectors.preset.linear.desc', get description() { return t(this.descKey) } },
  { name: 'Notion', transport: 'http', url: 'https://mcp.notion.com/mcp', descKey: 'hub.connectors.preset.notion.desc', get description() { return t(this.descKey) } },
]

function foldSearch(str) {
  return String(str || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLocaleLowerCase(getResolvedLocale())
}

function projectLabel(id, emptyLabel = t('hub.project.none')) {
  if (!id) return emptyLabel
  return projectById(id)?.name || emptyLabel
}

function projectDropdownItems(emptyLabel = t('hub.project.none'), suffix = '') {
  return [
    { value: '', label: emptyLabel },
    ...state.projects.map((p) => ({
      value: p.id,
      label: suffix ? t('hub.project.withSuffix', { name: p.name, suffix }) : p.name,
      sub: p.path || undefined,
    })),
  ]
}

function prStateLabel(pr) {
  if (pr.isDraft) return t('hub.prs.state.draft')
  const raw = String(pr.state || '').toUpperCase()
  if (raw === 'OPEN') return t('hub.prs.state.open')
  if (raw === 'CLOSED') return t('hub.prs.state.closed')
  if (raw === 'MERGED') return t('hub.prs.state.merged')
  return pr.state || ''
}

function prReviewLabel(decision) {
  const raw = String(decision || '').toUpperCase()
  if (raw === 'APPROVED') return t('hub.prs.review.approved')
  if (raw === 'CHANGES_REQUESTED') return t('hub.prs.review.changesRequested')
  if (raw === 'REVIEW_REQUIRED') return t('hub.prs.review.reviewRequired')
  return String(decision || '').replace(/_/g, ' ').toLowerCase()
}

function skillScopeLabel(scope) {
  if (scope === 'custom') return t('hub.skills.scope.custom')
  if (scope === 'project') return t('hub.skills.scope.project')
  if (scope === 'global') return t('hub.skills.scope.global')
  return String(scope || '')
}

function fmtDue(iso) {
  if (!iso) return t('hub.scheduled.paused')
  const ts = Date.parse(iso)
  if (Number.isNaN(ts)) return iso
  if (ts <= Date.now()) return t('hub.scheduled.dueSoon')
  return fmtRelTime(ts)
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
      toast(t('hub.toast.loadFailed', { section: HUB_META[hub]?.label || hub, error: bidi(err.message) }), 'error')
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
        <button type="button" class="hub-pill${filter === 'all' ? ' active' : ''}" data-act="pr-filter" data-val="all">${esc(t('hub.prs.filterAll', { count: fmtNumber(bucket.items.length) }))}</button>
        ${bucket.items.map((r) => `
          <button type="button" class="hub-pill${filter === r.projectId ? ' active' : ''}" data-act="pr-filter" data-val="${esc(r.projectId)}">${esc(r.projectName)}</button>
        `).join('')}
      </div>` : ''

    let body = ''
    if (bucket.loading && !bucket.loaded) {
      body = `<div class="hub-empty"><span class="shimmer-text">${esc(t('hub.prs.loading'))}</span></div>`
    } else if (!repos.length) {
      body = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.prs}</div>
          <div class="hub-empty-title">${esc(t('hub.prs.empty.title'))}</div>
          <p class="hub-empty-sub">${esc(t('hub.prs.empty.body'))}</p>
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
                      <span class="hub-pr-num" dir="ltr">${esc(t('hub.prs.number', { number: pr.number }))}</span>
                      <span class="hub-pr-title" dir="auto">${esc(pr.title)}</span>
                      <span class="badge ${pr.isDraft ? '' : 'ok'}">${esc(prStateLabel(pr))}</span>
                      ${pr.reviewDecision ? `<span class="badge">${esc(prReviewLabel(pr.reviewDecision))}</span>` : ''}
                    </div>
                    <div class="hub-meta-line">
                      ${pr.branch ? `<span class="hub-mono-tag" dir="ltr">${icon('git-branch', 'ti-xs')} ${esc(pr.branch)}</span>` : ''}
                      ${pr.author ? `<span>${esc(t('hub.prs.byAuthor', { author: bidi(pr.author) }))}</span>` : ''}
                      ${pr.updatedAt ? `<span>${esc(t('hub.prs.updated', { time: fmtRelTime(pr.updatedAt, { short: true }) }))}</span>` : ''}
                    </div>
                  </div>
                  <div class="hub-row-actions">
                    <button type="button" class="btn sm btn-ghost" data-act="pr-review-item" data-pid="${esc(repo.projectId)}" data-num="${pr.number}" data-title="${esc(pr.title)}" data-branch="${esc(pr.branch || '')}">${esc(t('hub.prs.reviewWithAi'))}</button>
                    ${pr.url ? `<a class="btn sm btn-ghost" href="${esc(pr.url)}" target="_blank" rel="noopener noreferrer">${esc(t('ctx.link.open'))}</a>` : ''}
                  </div>
                </div>
              `).join('')}
            </div>`
          : `<div class="hub-quiet-note">
              ${repo.note
                ? esc(repo.note)
                : esc(repo.isGitRepo ? t('hub.prs.noOpenPrs') : t('hub.prs.notGitRepo'))}
            </div>`

        return `
          <article class="hub-card">
            <div class="hub-card-head">
              <div class="hub-card-id">
                <span class="proj-tile${hasImg ? ' has-img' : ''}">${tile}</span>
                <div class="min-w-0">
                  <div class="hub-card-title" dir="auto">${esc(repo.projectName)}</div>
                  <div class="hub-meta-line">
                    <span class="hub-mono-tag" dir="ltr">${icon('git-branch', 'ti-xs')} ${esc(repo.branch)}</span>
                    <span class="badge ${repo.changedFiles > 0 ? 'warn' : 'ok'}">${esc(repo.changedFiles > 0 ? tp('hub.prs.changedFiles', repo.changedFiles) : t('hub.prs.cleanTree'))}</span>
                    ${repo.remoteUrl ? `<span class="truncate muted" dir="ltr">${esc(repo.remoteUrl.replace(/^https?:\/\//, ''))}</span>` : ''}
                  </div>
                </div>
              </div>
              <div class="hub-row-actions">
                ${repo.isGitRepo ? `<button type="button" class="btn sm btn-light" data-act="pr-review-branch" data-pid="${esc(repo.projectId)}" data-branch="${esc(repo.branch)}">${esc(t('hub.prs.reviewBranch'))}</button>` : ''}
                ${compareUrl ? `<a class="btn sm btn-ghost" href="${esc(compareUrl)}" target="_blank" rel="noopener noreferrer">${esc(t('hub.prs.createPr'))}</a>` : ''}
                ${pullsUrl ? `<a class="btn sm btn-ghost" href="${esc(pullsUrl)}" target="_blank" rel="noopener noreferrer">GitHub</a>` : ''}
                <button type="button" class="btn sm btn-ghost" data-act="pr-open-diff">${esc(t('hub.prs.changes'))}</button>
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
            ${icon('refresh')}<span>${esc(bucket.loading ? t('hub.refreshing') : t('common.refresh'))}</span>
          </button>
        `)}
        ${filterHtml}
        <div class="hub-stack">${body}</div>
      </div>`
  }

  // ───────────────────── 2. Scheduled ─────────────────────
  function renderScheduled() {
    const bucket = local.scheduled
    const editing = bucket.editingId ? bucket.items.find((x) => x.id === bucket.editingId) : null
    const selInterval = editing ? editing.intervalMinutes : bucket.draftInterval

    const formHtml = bucket.formOpen ? `
      <form class="hub-card hub-form" data-form="scheduled">
        <div class="hub-form-title">${esc(editing ? t('hub.scheduled.form.editTitle') : t('hub.scheduled.form.newTitle'))}</div>
        <div class="hub-form-grid">
          <div class="field">
            <label for="sched-name">${esc(t('hub.scheduled.form.name'))}</label>
            <input id="sched-name" name="name" class="input" dir="auto" required placeholder="${esc(t('hub.scheduled.form.namePlaceholder'))}" value="${esc(editing?.name || '')}" />
          </div>
          <div class="field">
            <span class="field-label">${esc(t('hub.project.label'))}</span>
            <input type="hidden" name="projectId" value="${esc(editing?.projectId || '')}" />
            <button type="button" class="dropdown-btn" data-act="pick-sched-project" aria-haspopup="menu" aria-expanded="false">
              ${icon('folder', 'ti-sm')}
              <span class="label">${esc(projectLabel(editing?.projectId || '', t('hub.project.defaultNone')))}</span>
              ${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="field">
          <label>${esc(t('hub.scheduled.form.cadence'))}</label>
          <div class="hub-chip-row">
            ${SCHEDULE_PRESETS.map((p) => `
              <button type="button" class="hub-pill${selInterval === p.minutes ? ' active' : ''}" data-act="sched-interval" data-val="${p.minutes}">${esc(p.label)}</button>
            `).join('')}
          </div>
        </div>
        <div class="field">
          <label for="sched-prompt">${esc(t('hub.scheduled.form.prompt'))}</label>
          <textarea id="sched-prompt" name="prompt" class="input hub-textarea" dir="auto" rows="3" required placeholder="${esc(t('hub.scheduled.form.promptPlaceholder'))}">${esc(editing?.prompt || '')}</textarea>
        </div>
        <div class="hub-form-foot">
          <button type="button" class="btn sm btn-ghost" data-act="sched-cancel">${esc(t('common.cancel'))}</button>
          <button type="submit" class="btn sm btn-light">${esc(editing ? t('hub.saveChanges') : t('hub.scheduled.form.create'))}</button>
        </div>
      </form>` : ''

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">${esc(t('hub.scheduled.loading'))}</span></div>`
    } else if (!bucket.items.length) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.scheduled}</div>
          <div class="hub-empty-title">${esc(t('hub.scheduled.empty.title'))}</div>
          <p class="hub-empty-sub">${esc(t('hub.scheduled.empty.body'))}</p>
          <div class="hub-template-grid">
            ${SCHEDULE_TEMPLATES.map((tpl, idx) => `
              <button type="button" class="hub-template-card" data-act="sched-template" data-idx="${idx}">
                <div class="hub-template-head">
                  <span>${esc(t(tpl.nameKey))}</span>
                  <span class="badge">${esc(cadenceDisplay(tpl.intervalMinutes, tpl.canonicalScheduleLabel))}</span>
                </div>
                <p class="hub-template-desc">${esc(t(tpl.promptKey))}</p>
              </button>
            `).join('')}
          </div>
        </div>`
    } else {
      listHtml = bucket.items.map((task) => {
        const proj = task.projectId ? projectById(task.projectId) : null
        const isRunningNow = bucket.runningId === task.id
        const toggleLbl = task.enabled ? t('hub.scheduled.pause') : t('hub.scheduled.enable')
        return `
          <article class="hub-card">
            <div class="hub-card-head">
              <div class="hub-card-id">
                <button type="button" class="switch" role="switch" aria-checked="${task.enabled ? 'true' : 'false'}" data-act="sched-toggle" data-id="${esc(task.id)}" title="${esc(toggleLbl)}" aria-label="${esc(toggleLbl)}"></button>
                <div class="min-w-0">
                  <div class="hub-card-title-row">
                    <span class="hub-card-title" dir="auto">${esc(task.name)}</span>
                    <span class="badge ${task.enabled ? 'info' : ''}">${esc(cadenceDisplay(task.intervalMinutes, task.scheduleLabel))}</span>
                    ${proj ? `<span class="badge">${esc(proj.name)}</span>` : ''}
                  </div>
                  <p class="hub-card-desc" dir="auto">${esc(task.prompt)}</p>
                  <div class="hub-meta-line">
                    <span>${esc(t('hub.scheduled.lastRun', { time: task.lastRunAt ? fmtRelTime(task.lastRunAt, { short: true }) : t('hub.scheduled.never') }))}</span>
                    <span>·</span>
                    <span>${esc(t('hub.scheduled.next', { time: task.enabled ? fmtDue(task.nextRunAt) : t('hub.scheduled.paused') }))}</span>
                    ${task.lastThreadId ? `<span>·</span><button type="button" class="hub-inline-link" data-act="open-thread-ref" data-tid="${esc(task.lastThreadId)}">${esc(t('hub.scheduled.openLastThread'))}</button>` : ''}
                  </div>
                </div>
              </div>
              <div class="hub-row-actions">
                <button type="button" class="btn sm btn-light" data-act="sched-run" data-id="${esc(task.id)}" ${isRunningNow ? 'disabled' : ''}>
                  ${esc(isRunningNow ? t('hub.scheduled.starting') : t('hub.scheduled.runNow'))}
                </button>
                <button type="button" class="icon-btn sm" data-act="sched-edit" data-id="${esc(task.id)}" title="${esc(t('common.edit'))}" aria-label="${esc(t('common.edit'))}">${icon('edit')}</button>
                <button type="button" class="icon-btn sm" data-act="sched-delete" data-id="${esc(task.id)}" title="${esc(t('common.delete'))}" aria-label="${esc(t('common.delete'))}">${icon('trash')}</button>
              </div>
            </div>
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('scheduled', `
          <button type="button" class="btn sm btn-light" data-act="sched-new">
            ${icon('plus')}<span>${esc(t('hub.scheduled.new'))}</span>
          </button>
        `)}
        ${formHtml}
        <div class="hub-stack">${listHtml}</div>
      </div>`
  }

  // ───────────────────── 3. Ideas ─────────────────────
  function renderIdeas() {
    const bucket = local.ideas
    const q = foldSearch(bucket.search.trim())
    const filtered = bucket.items.filter((it) => {
      if (bucket.statusFilter !== 'all' && it.status !== bucket.statusFilter) return false
      if (q && !foldSearch(`${it.title} ${it.notes} ${it.tag} ${ideaTagLabel(it.tag)}`).includes(q)) return false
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
          <input name="title" class="hub-capture-input" dir="auto" placeholder="${esc(t('hub.ideas.capturePlaceholder'))}" autocomplete="off" required />
          <div class="hub-capture-controls">
            <input type="hidden" name="tag" value="${esc(bucket.draftTag)}" />
            <button type="button" class="hub-capture-pick" data-act="pick-idea-tag" aria-haspopup="menu" aria-expanded="false" title="${esc(t('hub.ideas.category'))}">
              <span class="label">${esc(ideaTagLabel(bucket.draftTag))}</span>
              ${icon('chevron-down')}
            </button>
            <input type="hidden" name="projectId" value="${esc(bucket.draftProjectId)}" />
            <button type="button" class="hub-capture-pick" data-act="pick-idea-project" aria-haspopup="menu" aria-expanded="false" title="${esc(t('hub.project.label'))}">
              ${icon('folder', 'ti-xs')}
              <span class="label truncate">${esc(projectLabel(bucket.draftProjectId, t('hub.project.none')))}</span>
              ${icon('chevron-down')}
            </button>
            <button type="submit" class="btn sm btn-light hub-capture-add">${icon('plus')}<span>${esc(t('common.save'))}</span></button>
          </div>
        </div>
      </form>`

    const filterHtml = `
      <div class="hub-toolbar">
        <div class="hub-filter-bar">
          ${[
            ['all', t('hub.filter.allCount', { count: fmtNumber(counts.all) })],
            ['open', t('hub.ideas.filter.open', { count: fmtNumber(counts.open) })],
            ['in-progress', t('hub.ideas.filter.inProgress', { count: fmtNumber(counts['in-progress']) })],
            ['done', t('hub.ideas.filter.done', { count: fmtNumber(counts.done) })],
          ].map(([val, lbl]) => `
            <button type="button" class="hub-pill${bucket.statusFilter === val ? ' active' : ''}" data-act="idea-filter" data-val="${val}">${esc(lbl)}</button>
          `).join('')}
        </div>
        <label class="hub-search">
          ${icon('search')}
          <input type="search" data-idea-search placeholder="${esc(t('hub.ideas.filterPlaceholder'))}" value="${esc(bucket.search)}" autocomplete="off" spellcheck="false" />
        </label>
      </div>`

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">${esc(t('hub.ideas.loading'))}</span></div>`
    } else if (!filtered.length) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.ideas}</div>
          <div class="hub-empty-title">${esc(bucket.items.length ? t('hub.ideas.empty.noMatchTitle') : t('hub.ideas.empty.title'))}</div>
          <p class="hub-empty-sub">${esc(bucket.items.length ? t('hub.empty.tryAnotherFilter') : t('hub.ideas.empty.body'))}</p>
        </div>`
    } else {
      listHtml = filtered.map((idea) => {
        const proj = idea.projectId ? projectById(idea.projectId) : null
        const expanded = bucket.expandedId === idea.id
        const isDone = idea.status === 'done'
        const doneLbl = isDone ? t('hub.ideas.markOpen') : t('hub.ideas.markDone')
        return `
          <article class="hub-card${isDone ? ' is-done' : ''}">
            <div class="hub-card-head">
              <div class="hub-card-id">
                <button type="button" class="hub-check${isDone ? ' checked' : ''}" data-act="idea-toggle-done" data-id="${esc(idea.id)}" title="${esc(doneLbl)}" aria-label="${esc(doneLbl)}">
                  ${isDone ? icon('check', 'ti-xs') : ''}
                </button>
                <div class="min-w-0">
                  <div class="hub-card-title-row">
                    <button type="button" class="hub-card-title-btn" dir="auto" data-act="idea-expand" data-id="${esc(idea.id)}">${esc(idea.title)}</button>
                    <span class="badge">${esc(ideaTagLabel(idea.tag))}</span>
                    ${idea.status === 'in-progress' ? `<span class="badge info">${esc(t('hub.ideas.status.inProgress'))}</span>` : ''}
                    ${proj ? `<span class="badge">${esc(proj.name)}</span>` : ''}
                  </div>
                  ${!expanded && idea.notes ? `<p class="hub-card-desc" dir="auto">${esc(idea.notes)}</p>` : ''}
                  <div class="hub-meta-line">
                    <span>${esc(t('hub.updatedAgo', { time: fmtRelTime(idea.updatedAt, { short: true }) }))}</span>
                  </div>
                </div>
              </div>
              <div class="hub-row-actions">
                ${idea.threadId
                  ? `<button type="button" class="btn sm btn-ghost" data-act="open-thread-ref" data-tid="${esc(idea.threadId)}">${esc(t('hub.ideas.openThread'))}</button>`
                  : `<button type="button" class="btn sm btn-light" data-act="idea-start-thread" data-id="${esc(idea.id)}">${esc(t('hub.ideas.startThread'))}</button>`}
                <button type="button" class="icon-btn sm" data-act="idea-expand" data-id="${esc(idea.id)}" title="${esc(t('hub.ideas.notes'))}" aria-label="${esc(t('hub.ideas.notes'))}">${icon('edit')}</button>
                <button type="button" class="icon-btn sm" data-act="idea-delete" data-id="${esc(idea.id)}" title="${esc(t('common.delete'))}" aria-label="${esc(t('common.delete'))}">${icon('trash')}</button>
              </div>
            </div>
            ${expanded ? `
              <form class="hub-inline-editor" data-form="idea-notes" data-id="${esc(idea.id)}">
                <textarea name="notes" class="input hub-textarea" dir="auto" rows="3" placeholder="${esc(t('hub.ideas.notesPlaceholder'))}">${esc(idea.notes || '')}</textarea>
                <div class="hub-form-foot">
                  <button type="button" class="btn sm btn-ghost" data-act="idea-expand" data-id="${esc(idea.id)}">${esc(t('common.close'))}</button>
                  <button type="submit" class="btn sm btn-light">${esc(t('hub.ideas.saveNotes'))}</button>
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
    const q = foldSearch(bucket.search.trim())
    const filtered = bucket.items.filter((sk) => {
      if (bucket.scopeFilter !== 'all' && sk.scope !== bucket.scopeFilter) return false
      if (q && !foldSearch(`${sk.name} ${sk.description} ${sk.source} ${skillScopeLabel(sk.scope)}`).includes(q)) return false
      return true
    })

    const formHtml = bucket.formOpen ? `
      <form class="hub-card hub-form" data-form="skill-create">
        <div class="hub-form-title">${esc(t('hub.skills.form.title'))}</div>
        <div class="hub-form-grid">
          <div class="field">
            <label for="skill-name">${esc(t('hub.skills.form.name'))}</label>
            <input id="skill-name" name="name" class="input" dir="auto" required placeholder="${esc(t('hub.skills.form.namePlaceholder'))}" />
          </div>
          <div class="field">
            <span class="field-label">${esc(t('hub.skills.form.location'))}</span>
            <input type="hidden" name="projectId" value="" />
            <button type="button" class="dropdown-btn" data-act="pick-skill-project" aria-haspopup="menu" aria-expanded="false">
              ${icon('folder', 'ti-sm')}
              <span class="label">${esc(t('hub.skills.form.locationGlobal'))}</span>
              ${icon('chevron-down')}
            </button>
          </div>
        </div>
        <div class="field">
          <label for="skill-desc">${esc(t('hub.skills.form.description'))}</label>
          <input id="skill-desc" name="description" class="input" dir="auto" placeholder="${esc(t('hub.skills.form.descriptionPlaceholder'))}" />
        </div>
        <div class="field">
          <label for="skill-content">${esc(t('hub.skills.form.instructions'))}</label>
          <textarea id="skill-content" name="content" class="input hub-textarea" dir="auto" rows="5" required placeholder="${esc(t('hub.skills.form.instructionsPlaceholder'))}"></textarea>
        </div>
        <div class="hub-form-foot">
          <button type="button" class="btn sm btn-ghost" data-act="skill-cancel">${esc(t('common.cancel'))}</button>
          <button type="submit" class="btn sm btn-light">${esc(t('hub.skills.form.save'))}</button>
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
            ['all', t('hub.filter.allCount', { count: fmtNumber(counts.all) })],
            ['custom', t('hub.skills.filter.custom', { count: fmtNumber(counts.custom) })],
            ['project', t('hub.skills.filter.project', { count: fmtNumber(counts.project) })],
            ['global', t('hub.skills.filter.global', { count: fmtNumber(counts.global) })],
          ].map(([val, lbl]) => `
            <button type="button" class="hub-pill${bucket.scopeFilter === val ? ' active' : ''}" data-act="skill-filter" data-val="${val}">${esc(lbl)}</button>
          `).join('')}
        </div>
        <label class="hub-search">
          ${icon('search')}
          <input type="search" data-skill-search placeholder="${esc(t('hub.skills.searchPlaceholder'))}" value="${esc(bucket.search)}" autocomplete="off" spellcheck="false" />
        </label>
      </div>`

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">${esc(t('hub.skills.loading'))}</span></div>`
    } else if (!filtered.length) {
      const pathsHtml = '<code dir="ltr">.agents/skills</code>, <code dir="ltr">~/.claude/skills</code>, <code dir="ltr">~/.codex/skills</code>, <code dir="ltr">~/.gemini/skills</code>'
      const emptySub = bucket.items.length
        ? esc(t('hub.empty.tryAnotherFilter'))
        : esc(t('hub.skills.empty.body', { paths: '__SKILL_PATHS__' })).replace('__SKILL_PATHS__', pathsHtml)
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.skills}</div>
          <div class="hub-empty-title">${esc(bucket.items.length ? t('hub.skills.empty.noMatchTitle') : t('hub.skills.empty.title'))}</div>
          <p class="hub-empty-sub">${emptySub}</p>
        </div>`
    } else {
      listHtml = `<div class="hub-skills-grid">${filtered.map((sk) => {
        const expanded = bucket.expandedId === sk.id
        const scopeLabel = sk.scope === 'custom' ? t('hub.skills.scope.custom') : sk.source
        const scopeTitle = t('hub.skills.scopeTitle', { scope: skillScopeLabel(sk.scope), source: sk.source })
        const detailsLbl = expanded ? t('hub.skills.hideDetails') : t('hub.skills.viewSkillMd')
        return `
          <article class="hub-skill-card${expanded ? ' is-expanded' : ''}">
            <div class="hub-skill-top">
              <button type="button" class="hub-skill-name truncate" dir="auto" data-act="skill-expand" data-id="${esc(sk.id)}" title="${esc(sk.name)}">${esc(sk.name)}</button>
              <span class="badge ${sk.scope === 'custom' ? 'info' : ''}" title="${esc(scopeTitle)}">${esc(scopeLabel)}</span>
            </div>
            <p class="hub-skill-desc" dir="auto" title="${esc(sk.description)}">${esc(sk.description)}</p>
            <div class="hub-skill-foot">
              <button type="button" class="btn xs btn-ghost hub-skill-use" data-act="skill-use" data-id="${esc(sk.id)}">${esc(t('hub.skills.use'))}</button>
              <div class="hub-skill-icons">
                <button type="button" class="icon-btn xs" data-act="skill-expand" data-id="${esc(sk.id)}" title="${esc(detailsLbl)}" aria-label="${esc(detailsLbl)}">${icon('eye')}</button>
                <button type="button" class="icon-btn xs" data-act="skill-open-folder" data-path="${esc(sk.path)}" title="${esc(t('hub.skills.openFolder'))}" aria-label="${esc(t('hub.skills.openFolder'))}">${icon('folder-open')}</button>
                ${sk.editable ? `<button type="button" class="icon-btn xs" data-act="skill-delete" data-id="${esc(sk.id)}" title="${esc(t('hub.skills.delete'))}" aria-label="${esc(t('hub.skills.delete'))}">${icon('trash')}</button>` : ''}
              </div>
            </div>
            ${expanded ? `
              <div class="hub-skill-preview">
                <div class="hub-meta-line"><code dir="ltr">${esc(sk.path)}</code></div>
                <pre class="hub-skill-body" dir="auto">${esc(sk.content || t('hub.skills.emptyInstructions'))}</pre>
              </div>` : ''}
          </article>`
      }).join('')}</div>`
    }

    return `
      <div class="hub-inner is-wide">
        ${renderHeader('skills', `
          <button type="button" class="btn sm btn-ghost" data-act="hub-refresh" ${bucket.loading ? 'disabled' : ''}>${icon('refresh')}<span>${esc(t('hub.skills.rescan'))}</span></button>
          <button type="button" class="btn sm btn-light" data-act="skill-new">${icon('plus')}<span>${esc(t('hub.skills.new'))}</span></button>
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
        <div class="hub-form-title">${esc(editing ? t('hub.connectors.form.editTitle') : t('hub.connectors.form.addTitle'))}</div>
        <div class="hub-form-grid">
          <div class="field">
            <label for="conn-name">${esc(t('hub.connectors.form.name'))}</label>
            <input id="conn-name" name="name" class="input" dir="auto" required placeholder="${esc(t('hub.connectors.form.namePlaceholder'))}" value="${esc(pre?.name || '')}" />
          </div>
          <div class="field">
            <label>${esc(t('hub.connectors.form.transport'))}</label>
            <div class="hub-chip-row">
              <button type="button" class="hub-pill${transport === 'stdio' ? ' active' : ''}" data-act="conn-transport" data-val="stdio">${esc(t('hub.connectors.transport.stdio'))}</button>
              <button type="button" class="hub-pill${transport === 'http' ? ' active' : ''}" data-act="conn-transport" data-val="http">${esc(t('hub.connectors.transport.http'))}</button>
            </div>
          </div>
        </div>
        ${transport === 'http' ? `
          <div class="field">
            <label for="conn-url">${esc(t('hub.connectors.form.url'))}</label>
            <input id="conn-url" name="url" class="input" dir="ltr" required placeholder="https://mcp.example.com/sse" value="${esc(pre?.url || '')}" />
          </div>` : `
          <div class="hub-form-grid">
            <div class="field">
              <label for="conn-cmd">${esc(t('hub.connectors.form.command'))}</label>
              <input id="conn-cmd" name="command" class="input" dir="ltr" required placeholder="npx" value="${esc(pre?.command || '')}" />
            </div>
            <div class="field">
              <label for="conn-args">${esc(t('hub.connectors.form.args'))}</label>
              <input id="conn-args" name="args" class="input" dir="ltr" placeholder="-y @modelcontextprotocol/server-github" value="${esc((pre?.args || []).join(' '))}" />
            </div>
          </div>`}
        <div class="field">
          <label for="conn-desc">${esc(t('hub.connectors.form.description'))}</label>
          <input id="conn-desc" name="description" class="input" dir="auto" placeholder="${esc(t('hub.connectors.form.descriptionPlaceholder'))}" value="${esc(pre?.description || '')}" />
        </div>
        <div class="hub-form-foot">
          <button type="button" class="btn sm btn-ghost" data-act="conn-cancel">${esc(t('common.cancel'))}</button>
          <button type="submit" class="btn sm btn-light">${esc(editing ? t('hub.connectors.form.save') : t('hub.connectors.add'))}</button>
        </div>
      </form>` : ''

    const existingNames = new Set(bucket.items.map((c) => c.name.toLowerCase()))
    const presetsHtml = `
      <div class="hub-presets-section">
        <div class="hub-section-label">${esc(t('hub.connectors.presets'))}</div>
        <div class="hub-chip-row">
          ${CONNECTOR_PRESETS.map((p, idx) => {
            const added = existingNames.has(p.name.toLowerCase())
            return `<button type="button" class="hub-preset-chip${added ? ' added' : ''}" data-act="conn-preset" data-idx="${idx}">
              <span>${esc(p.name)}</span>
              <span class="muted">${esc(added ? t('hub.connectors.presetAdded') : t('hub.connectors.presetAdd'))}</span>
            </button>`
          }).join('')}
        </div>
      </div>`

    let listHtml = ''
    if (bucket.loading && !bucket.loaded) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">${esc(t('hub.connectors.loading'))}</span></div>`
    } else if (!bucket.items.length) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${HUB_ICONS.connectors}</div>
          <div class="hub-empty-title">${esc(t('hub.connectors.empty.title'))}</div>
          <p class="hub-empty-sub">${esc(t('hub.connectors.empty.body'))}</p>
        </div>`
    } else {
      listHtml = bucket.items.map((conn) => {
        const endpoint = conn.transport === 'http'
          ? (conn.url || '')
          : [conn.command, ...(conn.args || [])].filter(Boolean).join(' ')
        const sourceLabel = conn.source === 'star-code' ? 'Star Code' : conn.source.charAt(0).toUpperCase() + conn.source.slice(1)
        const statusCls = conn.status === 'connected' ? 'ok' : conn.status === 'error' ? 'danger' : conn.status === 'connecting' ? 'info' : ''
        const statusTxt = conn.status === 'connected'
          ? tp('hub.connectors.status.connectedTools', conn.toolCount || 0)
          : conn.status === 'error'
            ? t('common.error')
            : conn.status === 'connecting'
              ? t('hub.connectors.status.connecting')
              : conn.enabled ? t('hub.connectors.status.ready') : t('hub.connectors.status.disabled')
        const toolsPreview = Array.isArray(conn.toolNames) && conn.toolNames.length
          ? `<div class="hub-chip-row" style="margin-top:6px">${conn.toolNames.slice(0, 8).map((n) => `<span class="hub-mono-tag" dir="ltr">${esc(n)}</span>`).join('')}${conn.toolNames.length > 8 ? `<span class="muted">${esc(tp('hub.connectors.moreTools', conn.toolNames.length - 8))}</span>` : ''}</div>`
          : ''
        const toggleLbl = conn.enabled ? t('hub.connectors.disable') : t('hub.connectors.enable')
        return `
          <article class="hub-card">
            <div class="hub-card-head">
              <div class="hub-card-id">
                ${conn.editable
                  ? `<button type="button" class="switch" role="switch" aria-checked="${conn.enabled ? 'true' : 'false'}" data-act="conn-toggle" data-id="${esc(conn.id)}" title="${esc(toggleLbl)}" aria-label="${esc(toggleLbl)}"></button>`
                  : `<span class="hub-status-dot ${conn.status === 'connected' ? 'ok' : conn.enabled ? 'ok' : ''}" title="${esc(statusTxt)}"></span>`}
                <div class="min-w-0">
                  <div class="hub-card-title-row">
                    <span class="hub-card-title" dir="auto">${esc(conn.name)}</span>
                    <span class="badge" dir="ltr">${esc(conn.transport.toUpperCase())}</span>
                    <span class="badge ${conn.source === 'star-code' ? 'info' : ''}">${esc(sourceLabel)}</span>
                    <span class="badge ${statusCls}" title="${esc(conn.statusDetail || statusTxt)}">${esc(statusTxt)}</span>
                  </div>
                  ${conn.description ? `<p class="hub-card-desc" dir="auto">${esc(conn.description)}</p>` : ''}
                  ${conn.status === 'error' && conn.statusDetail ? `<div class="hub-meta-line" style="color:var(--tint-danger-fg)">${esc(conn.statusDetail)}</div>` : ''}
                  ${endpoint ? `<div class="hub-meta-line"><code class="hub-endpoint" dir="ltr">${esc(endpoint)}</code></div>` : ''}
                  ${toolsPreview}
                </div>
              </div>
              <div class="hub-row-actions">
                ${conn.editable ? `
                  <button type="button" class="icon-btn sm" data-act="conn-edit" data-id="${esc(conn.id)}" title="${esc(t('common.edit'))}" aria-label="${esc(t('common.edit'))}">${icon('edit')}</button>
                  <button type="button" class="icon-btn sm" data-act="conn-delete" data-id="${esc(conn.id)}" title="${esc(t('common.delete'))}" aria-label="${esc(t('common.delete'))}">${icon('trash')}</button>
                ` : `<span class="hub-readonly-tag">${esc(t('hub.connectors.autoDetected'))}</span>`}
              </div>
            </div>
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('connectors', `
          <button type="button" class="btn sm btn-ghost" data-act="hub-refresh" ${bucket.loading ? 'disabled' : ''}>${icon('refresh')}<span>${esc(t('common.refresh'))}</span></button>
          <button type="button" class="btn sm btn-light" data-act="conn-new">${icon('plus')}<span>${esc(t('hub.connectors.add'))}</span></button>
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

    const discoverEmptyHtml = esc(t('hub.ssh.discover.empty', { path: '__SSH_CFG__' })).replace('__SSH_CFG__', '<code dir="ltr">~/.ssh/config</code>')
    const discoverHtml = bucket.discoverOpen ? `
      <div class="hub-card hub-presets-card">
        <div class="hub-card-head">
          <div class="hub-presets-label">${esc(t('hub.ssh.discover.title', { path: '~/.ssh/config' }))}</div>
          <button type="button" class="icon-btn xs" data-act="ssh-close-discover" title="${esc(t('common.close'))}" aria-label="${esc(t('common.close'))}">${icon('x')}</button>
        </div>
        ${!bucket.discovered.length
          ? `<div class="hub-meta-line">${discoverEmptyHtml}</div>`
          : `<div class="hub-presets-row">
              ${bucket.discovered.map((c, idx) => {
                const exists = items.some((h) => h.host.toLowerCase() === c.host.toLowerCase() && h.username.toLowerCase() === c.username.toLowerCase())
                return `<button type="button" class="hub-preset-chip${exists ? ' added' : ''}" data-act="ssh-import-item" data-idx="${idx}">
                  ${icon(exists ? 'check' : 'plus', 'ti-xs')}
                  <span>${esc(c.alias)}</span>
                  <span class="muted mono" dir="ltr">${esc(c.username)}@${esc(c.host)}</span>
                </button>`
              }).join('')}
            </div>`}
      </div>` : ''

    const formHtml = bucket.formOpen ? `
      <form class="hub-card hub-form" data-form="ssh">
        <div class="hub-form-title">${esc(editing ? t('hub.ssh.form.editTitle', { name: bidi(editing.name) }) : t('hub.ssh.form.addTitle'))}</div>
        <div class="hub-form-grid">
          <label class="field">
            <span class="field-label">${esc(t('hub.ssh.form.name'))}</span>
            <input class="input" id="ssh-name" name="name" dir="auto" required placeholder="${esc(t('hub.ssh.form.namePlaceholder'))}" value="${esc(pre?.name || pre?.alias || '')}" />
          </label>
          <label class="field">
            <span class="field-label">${esc(t('hub.ssh.form.host'))}</span>
            <input class="input mono" dir="ltr" name="host" required placeholder="${esc(t('hub.ssh.form.hostPlaceholder'))}" value="${esc(pre?.host || '')}" />
          </label>
          <label class="field">
            <span class="field-label">${esc(t('hub.ssh.form.username'))}</span>
            <input class="input mono" dir="ltr" name="username" required placeholder="root" value="${esc(pre?.username || 'root')}" />
          </label>
          <label class="field">
            <span class="field-label">${esc(t('hub.ssh.form.port'))}</span>
            <input class="input mono" dir="ltr" type="number" name="port" min="1" max="65535" value="${esc(pre?.port || 22)}" />
          </label>
        </div>

        <div class="field">
          <span class="field-label">${esc(t('hub.ssh.form.auth'))}</span>
          <div class="hub-pill-row">
            <button type="button" class="hub-pill${auth === 'key' ? ' active' : ''}" data-act="ssh-auth" data-val="key">${esc(t('hub.ssh.auth.key'))}</button>
            <button type="button" class="hub-pill${auth === 'password' ? ' active' : ''}" data-act="ssh-auth" data-val="password">${esc(t('hub.ssh.auth.password'))}</button>
          </div>
        </div>

        ${auth === 'password' ? `
          <div class="hub-form-grid">
            <label class="field">
              <span class="field-label">${esc(editing?.hasPassword ? t('hub.ssh.form.passwordSaved') : t('hub.ssh.auth.password'))}</span>
              <input class="input" dir="ltr" type="password" name="password" ${editing?.hasPassword ? '' : 'required'} autocomplete="new-password" placeholder="${editing?.hasPassword ? '••••••••' : esc(t('hub.ssh.form.passwordPlaceholder'))}" />
            </label>
            <label class="field">
              <span class="field-label">${esc(t('hub.ssh.form.defaultPath'))}</span>
              <input class="input mono" dir="ltr" name="defaultPath" placeholder="${esc(t('hub.ssh.form.defaultPathPlaceholder'))}" value="${esc(pre?.defaultPath || '')}" />
            </label>
          </div>
        ` : `
          <div class="hub-form-grid">
            <label class="field">
              <span class="field-label">${esc(t('hub.ssh.form.keyPath'))}</span>
              <input class="input mono" dir="ltr" name="privateKeyPath" placeholder="~/.ssh/id_ed25519" value="${esc(pre?.privateKeyPath || '')}" />
            </label>
            <label class="field">
              <span class="field-label">${esc(editing?.hasPassphrase ? t('hub.ssh.form.passphraseSaved') : t('hub.ssh.form.passphraseOptional'))}</span>
              <input class="input" dir="ltr" type="password" name="passphrase" autocomplete="new-password" placeholder="${editing?.hasPassphrase ? '••••••••' : esc(t('hub.ssh.form.passphrasePlaceholder'))}" />
            </label>
          </div>
          <label class="field">
            <span class="field-label">${esc(t('hub.ssh.form.defaultPath'))}</span>
            <input class="input mono" dir="ltr" name="defaultPath" placeholder="${esc(t('hub.ssh.form.defaultPathPlaceholder'))}" value="${esc(pre?.defaultPath || '')}" />
          </label>
        `}

        <label class="field">
          <span class="field-label">${esc(t('hub.ssh.form.notes'))}</span>
          <input class="input" dir="auto" name="notes" placeholder="${esc(t('hub.ssh.form.notesPlaceholder'))}" value="${esc(pre?.notes || '')}" />
        </label>

        <div class="hub-form-actions">
          <button type="button" class="btn sm btn-ghost" data-act="ssh-cancel">${esc(t('common.cancel'))}</button>
          <button type="submit" class="btn sm btn-light">${esc(editing ? t('hub.saveChanges') : t('hub.ssh.form.save'))}</button>
        </div>
      </form>` : ''

    let listHtml = ''
    if (bucket.loading && !items.length) {
      listHtml = `<div class="hub-empty"><span class="shimmer-text">${esc(t('hub.ssh.loading'))}</span></div>`
    } else if (!items.length && !bucket.formOpen) {
      listHtml = `
        <div class="hub-empty-card">
          <div class="hub-empty-icon">${icon('server')}</div>
          <div class="hub-empty-title">${esc(t('hub.ssh.empty.title'))}</div>
          <div class="hub-empty-sub">${esc(t('hub.ssh.empty.body'))}</div>
          <div class="hub-empty-actions">
            <button type="button" class="btn sm btn-ghost" data-act="ssh-discover">${icon('download')}<span>${esc(t('hub.ssh.import'))}</span></button>
            <button type="button" class="btn sm btn-light" data-act="ssh-new">${icon('plus')}<span>${esc(t('hub.ssh.addServer'))}</span></button>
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
        const installStatus = installRes
          ? (installRes.exitCode === 0 ? t('hub.ssh.installOk') : t('hub.ssh.exitedWithCode', { code: installRes.exitCode }))
          : ''
        return `
          <article class="hub-card ssh-card">
            <div class="hub-card-head">
              <div class="min-w-0">
                <div class="hub-card-title-row">
                  <span class="hub-status-dot ${testRes ? (testRes.ok ? 'ok' : 'err') : (h.lastConnectedAt ? 'ok' : '')}"></span>
                  <span class="hub-card-title" dir="auto">${esc(h.name)}</span>
                  <span class="badge">${esc(h.authKind === 'password' ? t('hub.ssh.auth.password') : t('hub.ssh.auth.key'))}</span>
                  ${h.lastPkgManager ? `<span class="badge info">${esc(h.lastPkgManager)}</span>` : ''}
                  ${h.lastOs ? `<span class="badge">${esc(h.lastOs)}</span>` : ''}
                </div>
                <div class="hub-meta-line">
                  <code class="hub-endpoint" dir="ltr">${esc(h.username)}@${esc(h.host)}:${esc(h.port)}</code>
                  ${h.defaultPath ? `<span>· <code class="mono" dir="ltr">${esc(h.defaultPath)}</code></span>` : ''}
                  ${h.lastConnectedAt ? `<span>${esc(t('hub.ssh.connectedAgo', { time: fmtRelTime(h.lastConnectedAt, { short: true }) }))}</span>` : ''}
                  ${fpShort ? `<span title="${esc(h.hostFingerprint)}">${esc(t('hub.ssh.keyVerified'))}</span>` : ''}
                </div>
                ${h.notes ? `<p class="hub-card-desc" dir="auto">${esc(h.notes)}</p>` : ''}
              </div>
              <div class="hub-row-actions">
                <button type="button" class="btn sm btn-light" data-act="ssh-terminal" data-id="${esc(h.id)}" title="${esc(t('hub.ssh.terminalTitle'))}">${icon('terminal-2')}<span>${esc(t('hub.ssh.terminal'))}</span></button>
                <button type="button" class="btn sm btn-quiet" data-act="ssh-install-toggle" data-id="${esc(h.id)}" title="${esc(t('hub.ssh.installTitle'))}">${icon('download')}<span>${esc(t('hub.ssh.install'))}</span></button>
                <button type="button" class="btn sm btn-quiet" data-act="ssh-ask-ai" data-id="${esc(h.id)}" title="${esc(t('hub.ssh.askAiTitle'))}">${icon('sparkles')}<span>${esc(t('hub.ssh.askAi'))}</span></button>
                <button type="button" class="btn sm btn-ghost" data-act="ssh-test" data-id="${esc(h.id)}" ${testing ? 'disabled' : ''}>${icon('refresh')}<span>${esc(testing ? t('hub.ssh.testing') : t('hub.ssh.test'))}</span></button>
                ${h.hostFingerprint ? `<button type="button" class="icon-btn sm" data-act="ssh-reset-key" data-id="${esc(h.id)}" title="${esc(t('hub.ssh.resetKeyTitle'))}" aria-label="${esc(t('hub.ssh.resetKeyTitle'))}">${icon('key')}</button>` : ''}
                <button type="button" class="icon-btn sm" data-act="ssh-edit" data-id="${esc(h.id)}" title="${esc(t('hub.ssh.edit'))}" aria-label="${esc(t('hub.ssh.edit'))}">${icon('edit')}</button>
                <button type="button" class="icon-btn sm" data-act="ssh-delete" data-id="${esc(h.id)}" title="${esc(t('hub.ssh.delete'))}" aria-label="${esc(t('hub.ssh.delete'))}">${icon('trash')}</button>
              </div>
            </div>

            ${testRes ? `
              <div class="ssh-status-banner ${testRes.ok ? 'ok' : 'err'}">
                ${icon(testRes.ok ? 'circle-check' : 'alert-triangle', 'ti-xs')}
                <div class="min-w-0">
                  <div>${esc(testRes.detail)}</div>
                  ${testRes.ok && (testRes.uptime || testRes.disk) ? `<div class="ssh-probe-meta">${[testRes.uptime, testRes.disk ? t('hub.ssh.disk', { value: testRes.disk }) : ''].filter(Boolean).map(esc).join('  ·  ')}</div>` : ''}
                </div>
              </div>` : ''}

            ${installOpen ? `
              <div class="ssh-install-panel">
                <div class="ssh-presets">
                  <span class="ssh-presets-lbl">${esc(t('hub.ssh.quickInstall'))}</span>
                  ${SSH_INSTALL_PRESETS.map((p, idx) => `
                    <button type="button" class="hub-preset-chip" data-act="ssh-install-preset" data-id="${esc(h.id)}" data-idx="${idx}" ${installing ? 'disabled' : ''}>
                      ${icon('plus', 'ti-xs')}<span>${esc(p.label)}</span>
                    </button>
                  `).join('')}
                </div>
                <form class="ssh-install-form" data-form="ssh-install" data-id="${esc(h.id)}">
                  <input class="input mono" dir="ltr" name="packages" placeholder="${esc(t('hub.ssh.packagesPlaceholder'))}" ${installing ? 'disabled' : ''} required />
                  <button type="submit" class="btn sm btn-light" ${installing ? 'disabled' : ''}>${icon('download')}<span>${esc(installing ? t('hub.ssh.installing') : t('hub.ssh.install'))}</span></button>
                </form>
                ${installRes ? `
                  <div class="ssh-output ${installRes.exitCode === 0 ? 'ok' : 'err'}">
                    <div class="ssh-output-head">
                      <span>${esc(t('hub.ssh.installResult', { status: installStatus, duration: fmtDuration(installRes.durationMs) }))}</span>
                      <button type="button" class="icon-btn xs" data-act="ssh-clear-output" data-id="${esc(h.id)}" title="${esc(t('hub.dismiss'))}" aria-label="${esc(t('hub.dismiss'))}">${icon('x')}</button>
                    </div>
                    <pre dir="ltr">${esc((installRes.stdout || '') + (installRes.stderr ? (installRes.stdout ? '\n' : '') + installRes.stderr : '') || t('hub.ssh.noOutput'))}</pre>
                  </div>` : ''}
              </div>` : ''}
          </article>`
      }).join('')
    }

    return `
      <div class="hub-inner">
        ${renderHeader('ssh', `
          <button type="button" class="btn sm btn-ghost" data-act="ssh-discover">${icon('download')}<span>${esc(t('hub.ssh.import'))}</span></button>
          <button type="button" class="btn sm btn-ghost" data-act="hub-refresh" ${bucket.loading ? 'disabled' : ''}>${icon('refresh')}<span>${esc(t('common.refresh'))}</span></button>
          <button type="button" class="btn sm btn-light" data-act="ssh-new">${icon('plus')}<span>${esc(t('hub.ssh.addServer'))}</span></button>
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
        const scheduleLabel = preset ? preset.canonicalLabel : `Every ${intervalMinutes}m`
        if (local.scheduled.editingId) {
          const updated = await api.updateScheduledTask(local.scheduled.editingId, {
            name, prompt, projectId, intervalMinutes, scheduleLabel,
          })
          local.scheduled.items = local.scheduled.items.map((x) => x.id === updated.id ? updated : x)
          toast(t('hub.toast.scheduleUpdated'))
        } else {
          const created = await api.createScheduledTask({ name, prompt, projectId, intervalMinutes, scheduleLabel, enabled: true })
          local.scheduled.items = [created, ...local.scheduled.items]
          toast(t('hub.toast.scheduleCreated'))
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
        toast(t('hub.toast.notesSaved'))
        render()
      } else if (kind === 'skill-create') {
        const name = String(fd.get('name') || '').trim()
        const description = String(fd.get('description') || '').trim()
        const content = String(fd.get('content') || '').trim()
        const projectId = String(fd.get('projectId') || '').trim() || null
        const created = await api.createSkill({ name, description, content, projectId })
        local.skills.items = [created, ...local.skills.items.filter((x) => x.id !== created.id)]
        local.skills.formOpen = false
        toast(t('hub.toast.skillSaved', { name: bidi(created.name) }))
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
        toast(t('hub.toast.connectorSaved', { name: bidi(saved.name) }))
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
        toast(t('hub.toast.sshSaved', { name: bidi(saved.name) }), 'ok')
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
          if (res.exitCode === 0) toast(t('hub.toast.installed', { packages: bidi(pkgs.join(', ')) }), 'ok')
          else toast(t('hub.toast.installExited', { code: res.exitCode }), 'error')
        } finally {
          local.ssh.installingId = null
          render()
        }
      }
    } catch (err) {
      toast(err.message || t('hub.toast.actionFailed'), 'error')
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
            IDEA_TAGS.map((tag) => ({ value: tag, label: ideaTagLabel(tag) })),
            current,
            (val, it) => {
              local.ideas.draftTag = val
              if (hidden) hidden.value = val
              const lbl = btn.querySelector('.label')
              if (lbl) lbl.textContent = it.label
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
            projectDropdownItems(t('hub.project.none')),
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
            projectDropdownItems(t('hub.project.defaultNone')),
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
            projectDropdownItems(t('hub.skills.form.locationGlobal'), '(.agents/skills)'),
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
          // i18n-ignore: model-facing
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
          // i18n-ignore: model-facing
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
          const task = local.scheduled.items.find((x) => x.id === id)
          if (!task) break
          local.scheduled.formOpen = true
          local.scheduled.editingId = task.id
          local.scheduled.draftInterval = task.intervalMinutes
          render()
          root.querySelector('#sched-name')?.focus()
          break
        }
        case 'sched-toggle': {
          const task = local.scheduled.items.find((x) => x.id === id)
          if (!task) break
          const updated = await api.updateScheduledTask(id, { enabled: !task.enabled })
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
            toast(t('hub.toast.runStarted'))
            openThread(res.threadId)
          } else {
            render()
          }
          break
        }
        case 'sched-delete':
          await api.deleteScheduledTask(id)
          local.scheduled.items = local.scheduled.items.filter((x) => x.id !== id)
          toast(t('hub.toast.scheduleDeleted'))
          render()
          break
        case 'sched-template': {
          const tpl = SCHEDULE_TEMPLATES[Number(btn.dataset.idx)]
          if (!tpl) break
          const tplName = t(tpl.nameKey)
          const created = await api.createScheduledTask({
            name: tplName,
            prompt: t(tpl.promptKey),
            projectId: state.projects[0]?.id || null,
            intervalMinutes: tpl.intervalMinutes,
            scheduleLabel: tpl.canonicalScheduleLabel,
            enabled: true,
          })
          local.scheduled.items = [created, ...local.scheduled.items]
          toast(t('hub.toast.templateAdded', { name: bidi(tplName) }))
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
          // i18n-ignore: model-facing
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
          toast(t('hub.toast.skillRemoved'))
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
          toast(t('hub.toast.connectorDeleted'))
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
          toast(t('hub.toast.sshRemoved'))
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
          toast(t('hub.toast.hostKeyCleared', { name: bidi(updated.name) }), 'ok')
          render()
          break
        }
        case 'ssh-terminal': {
          const h = (local.ssh.items.length ? local.ssh.items : state.sshHosts).find((x) => x.id === id)
          if (!h) break
          const ctrl = getTerminalController()
          if (ctrl?.openSshTab) ctrl.openSshTab(h)
          else toast(t('hub.toast.terminalNotReady'), 'error')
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
            if (res.exitCode === 0) toast(t('hub.toast.installed', { packages: bidi(preset.label) }), 'ok')
            else toast(t('hub.toast.presetInstallExited', { name: bidi(preset.label), code: res.exitCode }), 'error')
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
          // i18n-ignore: model-facing
          draftInNewThread(null, `Connect to my SSH server "${h.name}" (${h.username}@${h.host}:${h.port}) using the SSH tools and `)
          break
        }

        default:
          break
      }
    } catch (err) {
      local.scheduled.runningId = null
      toast(err.message || t('hub.toast.actionFailed'), 'error')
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

  on('locale', () => {
    if (!currentHub()) return
    const prevScroll = root.scrollTop
    const activeEl = document.activeElement
    const wasIdeaSearch = activeEl?.matches?.('[data-idea-search]')
    const wasSkillSearch = activeEl?.matches?.('[data-skill-search]')
    const selStart = (wasIdeaSearch || wasSkillSearch) ? activeEl.selectionStart : null
    render()
    root.scrollTop = prevScroll
    if (wasIdeaSearch) {
      const inp = root.querySelector('[data-idea-search]')
      if (inp) { inp.focus(); try { inp.setSelectionRange(selStart, selStart) } catch {} }
    } else if (wasSkillSearch) {
      const inp = root.querySelector('[data-skill-search]')
      if (inp) { inp.focus(); try { inp.setSelectionRange(selStart, selStart) } catch {} }
    }
  })

  if (currentHub()) {
    render()
    loadHub(currentHub())
  }
}
