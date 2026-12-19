// src/components/settingsModal.js — 2-pane Starsides settings dialog:
// Providers & Models (status, enable switch, add/edit custom provider,
// Test & Fetch Models, save/delete), General & Permissions, Shortcuts, About.

import { state, on, setUI, setConfirmDeleteThread, providerById, EFFORTS, PERMISSION_MODES, PERMISSION_LABEL } from '../store.js'
import { saveSettings } from '../actions.js'
import { api } from '../api.js'
import { icon, esc, el, openDropdown, armed, toast } from '../util.js'
import { openModal } from './modal.js'
import {
  openAuthFlowModal, renderAccountCardHtml, billingMeta,
  emailBlurHtml, maskEmailsHtml, redactEmailsPlain, cleanAccountText, handleEmailBlurClick,
} from './authFlowModal.js'
import { modelLogoHtml, providerLogoHtml } from '../modelLogos.js'
import { CATALOG_CATEGORIES, OFFICIAL_PROVIDERS } from '../providerCatalog.js'
import {
  BACKGROUND_PRESETS, BACKGROUND_PLACEMENTS, SIDEBAR_GLASS_MODES, SIDEBAR_GLASS_TONES,
  customBgUrl, applyAppearance, getSidebarGlass, setSidebarGlass,
} from '../backgrounds.js'

export const PROVIDER_KINDS = [
  { value: 'openai-compatible', label: 'OpenAI-Compatible', sub: 'OpenAI, OpenRouter, Groq, DeepSeek, xAI, Ollama, LM Studio, vLLM, custom URL', http: true, url: 'https://api.openai.com/v1' },
  { value: 'anthropic', label: 'Anthropic', sub: 'Messages API', http: true, url: 'https://api.anthropic.com' },
  { value: 'gemini', label: 'Gemini', sub: 'Google Generative Language API', http: true, url: 'https://generativelanguage.googleapis.com/v1beta' },
  { value: 'claude-cli', label: 'Claude CLI', sub: 'claude -p --output-format stream-json', cli: 'claude' },
  { value: 'codex-cli', label: 'Codex CLI', sub: 'codex exec --json', cli: 'codex' },
  { value: 'opencode-cli', label: 'OpenCode CLI', sub: 'opencode run --format json', cli: 'opencode' },
  { value: 'antigravity-cli', label: 'Antigravity CLI', sub: 'agy --output-format stream-json (Gemini 4 Neon, Carbon, Hydrogen)', cli: 'agy' },
  { value: 'acp-stdio', label: 'ACP Stdio', sub: 'Any Agent Client Protocol agent over stdio', cli: 'npx @zed-industries/claude-code-acp' },
]
const kindInfo = (k) => PROVIDER_KINDS.find((x) => x.value === k) || PROVIDER_KINDS[0]
const isHttp = (k) => !!kindInfo(k).http

const TABS = [
  { id: 'providers', label: 'Providers & Models', icon: 'cpu', badge: 'orange', group: 'Workspace' },
  { id: 'appearance', label: 'Appearance', icon: 'palette', badge: 'indigo', group: 'Workspace' },
  { id: 'general', label: 'General & Permissions', icon: 'adjustments', badge: 'slate', group: 'Workspace' },
  { id: 'shortcuts', label: 'Keyboard Shortcuts', icon: 'command', badge: 'green', group: 'App' },
  { id: 'about', label: 'About', icon: 'info-circle', badge: 'violet', group: 'App' },
]

export function providerStatus(p) {
  if (!p.enabled) return { label: 'Disabled', cls: '' }
  if (p.authState === 'pending') return { label: 'Signing in…', cls: 'info' }
  if (p.authState === 'expired') return { label: 'Expired', cls: 'danger' }
  if (p.authSupported && p.authState === 'signed-out') return { label: 'Sign in required', cls: 'warn' }
  if (p.available) return { label: 'Connected', cls: 'ok' }
  if (!isHttp(p.kind)) return { label: 'CLI not found', cls: 'warn' }
  if (!p.hasApiKey && !/localhost|127\.0\.0\.1|0\.0\.0\.0/.test(p.baseUrl || '')) return { label: 'Not connected', cls: 'warn' }
  return { label: 'Unavailable', cls: 'danger' }
}

function authMeta(kind) {
  if (kind === 'antigravity-cli') {
    return {
      btn: 'Sign in with Google',
      shortBtn: 'Sign in with Google',
      logo: '/assets/models/google.svg',
      invertOnLight: false,
      signedOutTitle: 'Google account not connected',
      signedOutSub: 'Sign in with your Google account to use your Google AI Pro, Ultra, or Workspace subscription.',
      pendingTitle: 'Waiting for Google sign-in…',
      pendingSub: 'Complete sign-in in your browser window — Star Code will connect automatically.',
      signedInTitle: 'Connected to Google',
    }
  }
  if (kind === 'claude-cli') {
    return {
      btn: 'Sign in with Anthropic',
      shortBtn: 'Sign in',
      logo: '/assets/models/claude.svg',
      invertOnLight: false,
      signedOutTitle: 'Anthropic account not connected',
      signedOutSub: 'Sign in with your Claude account to use your Pro or Max subscription.',
      pendingTitle: 'Waiting for Anthropic sign-in…',
      pendingSub: 'Complete sign-in in your browser window — Star Code will connect automatically.',
      signedInTitle: 'Connected to Anthropic',
    }
  }
  if (kind === 'codex-cli') {
    return {
      btn: 'Sign in with OpenAI',
      shortBtn: 'Sign in',
      logo: '/assets/models/openai.svg',
      invertOnLight: true,
      signedOutTitle: 'OpenAI account not connected',
      signedOutSub: 'Sign in with your ChatGPT account to use your OpenAI subscription.',
      pendingTitle: 'Waiting for OpenAI sign-in…',
      pendingSub: 'Complete sign-in in your browser window — Star Code will connect automatically.',
      signedInTitle: 'Connected to OpenAI',
    }
  }
  return null
}

export function mountSettings() {
  let modal = null
  let shell = null
  let body = null
  let topTitle = null
  let nav = { stack: [], index: -1 }
  let navFilter = ''
  // Provider editor state: null | { id?, kind, name, baseUrl, apiKey, command, args, models: ModelDescriptor[], modelsText, fetched: ModelDescriptor[]|null, selected: Set, test: {ok, detail}|null, busy }
  let editor = null
  const authBusy = new Set()
  const prevAuthState = new Map()
  const expandedAccounts = new Set()

  function open(tab) {
    if (modal) { go(tab); return }
    shell = el(`<div class="settings">
      <aside class="set-nav">
        <label class="set-search">${icon('search')}<input type="search" placeholder="Search settings" aria-label="Search settings" /></label>
        <div data-nav></div>
      </aside>
      <section class="set-pane">
        <div class="set-top">
          <div class="capsule" role="group" aria-label="Settings history">
            <button type="button" data-hist="-1" aria-label="Back">${icon('chevron-left')}</button>
            <span class="sep"></span>
            <button type="button" data-hist="1" aria-label="Forward">${icon('chevron-right')}</button>
          </div>
          <div class="set-top-title"></div>
          <button type="button" class="close-orb" data-close aria-label="Close settings">${icon('x')}</button>
        </div>
        <div class="set-body"></div>
      </section>
    </div>`)
    body = shell.querySelector('.set-body')
    topTitle = shell.querySelector('.set-top-title')
    nav = { stack: [], index: -1 }
    shell.querySelector('[data-close]').addEventListener('click', () => setUI({ settings: false }))
    shell.querySelectorAll('[data-hist]').forEach((b) => b.addEventListener('click', () => step(Number(b.dataset.hist))))
    const search = shell.querySelector('.set-search input')
    search.addEventListener('input', () => { navFilter = search.value.trim().toLowerCase(); renderNav() })
    shell.querySelector('[data-nav]').addEventListener('click', (e) => {
      const b = e.target.closest('[data-tab]')
      if (b) go(b.dataset.tab)
    })
    body.addEventListener('click', onBodyClick)
    body.addEventListener('input', onBodyInput)
    body.addEventListener('change', onBodyChange)
    body.addEventListener('dragover', onBodyDragOver)
    body.addEventListener('dragleave', onBodyDragLeave)
    body.addEventListener('drop', onBodyDrop)
    body.addEventListener('submit', (e) => e.preventDefault())
    modal = openModal(shell, {
      label: 'Settings',
      onClose: () => {
        modal = null
        editor = null
        if (state.ui.settings) setUI({ settings: false })
      },
    })
    go(tab, false)
  }

  function close() {
    if (modal) modal.close()
  }

  function go(tab, animateBack = false) {
    const t = TABS.some((x) => x.id === tab) ? tab : 'providers'
    if (nav.stack[nav.index] !== t) {
      nav.stack = nav.stack.slice(0, nav.index + 1)
      nav.stack.push(t)
      nav.index = nav.stack.length - 1
    }
    state.ui.settingsTab = t
    renderAll(animateBack)
  }

  function step(dir) {
    const next = nav.index + dir
    if (next < 0 || next >= nav.stack.length) return
    nav.index = next
    state.ui.settingsTab = nav.stack[next]
    renderAll(dir < 0)
  }

  function renderAll(back = false) {
    renderNav()
    renderBody(back)
  }

  function renderNav() {
    if (!shell) return
    const box = shell.querySelector('[data-nav]')
    let html = ''
    let group = null
    for (const t of TABS) {
      if (navFilter && !t.label.toLowerCase().includes(navFilter) && !t.id.includes(navFilter)) continue
      if (t.group !== group) { group = t.group; html += `<div class="set-group-label">${esc(group)}</div>` }
      html += `<button type="button" class="set-nav-item${state.ui.settingsTab === t.id ? ' active' : ''}" data-tab="${t.id}">
        <span class="set-badge ${t.badge}">${icon(t.icon)}</span><span class="truncate">${esc(t.label)}</span></button>`
    }
    box.innerHTML = html || `<div class="set-group-label">No matches</div>`
    const [b, f] = shell.querySelectorAll('[data-hist]')
    b.disabled = nav.index <= 0
    f.disabled = nav.index >= nav.stack.length - 1
  }

  function renderBody(back = false) {
    if (!shell) return
    const tab = state.ui.settingsTab
    topTitle.textContent = TABS.find((t) => t.id === tab)?.label || 'Settings'
    const scroll = body.scrollTop
    const keep = body.dataset.tab === tab
    body.dataset.tab = tab
    if (tab === 'providers') body.innerHTML = providersHtml()
    else if (tab === 'appearance') body.innerHTML = appearanceHtml()
    else if (tab === 'general') body.innerHTML = generalHtml()
    else if (tab === 'shortcuts') body.innerHTML = shortcutsHtml()
    else body.innerHTML = aboutHtml()
    if (keep) body.scrollTop = scroll
    else {
      body.scrollTop = 0
      body.classList.remove('back')
      body.style.animation = 'none'
      void body.offsetWidth
      body.style.animation = ''
      body.classList.toggle('back', back)
    }
  }

  // ═════════ Providers & Models ═════════
  function providerTileIcon(kind) {
    if (kind === 'acp-stdio') return 'puzzle'
    if (!isHttp(kind)) return 'terminal-2'
    return kind === 'openai-compatible' ? 'cloud' : 'sparkles'
  }

  function providerSubHtml(p) {
    const accounts = Array.isArray(p.accounts) ? p.accounts : []
    const active = accounts.find((a) => a.active) || accounts[0] || null
    const modelStr = `${p.models.length} model${p.models.length === 1 ? '' : 's'}`

    if (p.enabled && active) {
      const parts = []
      const plan = (active.planLabel || '').trim()
      const email = (active.email || '').trim()
      if (plan) parts.push(esc(plan))
      if (email) {
        parts.push(emailBlurHtml(email))
      } else if (active.username) {
        parts.push(esc(`@${active.username}`))
      } else {
        const cleanName = cleanAccountText(active.displayName)
        if (cleanName && cleanName.toLowerCase() !== plan.toLowerCase() && cleanName.toLowerCase() !== p.name.toLowerCase()) {
          parts.push(maskEmailsHtml(cleanName))
        }
      }
      parts.push(esc(modelStr))
      if (p.quotaPercent != null) parts.push(esc(`${p.quotaPercent}% left`))
      return parts.join('<span class="prov-sep" aria-hidden="true">·</span>')
    }

    const parts = [esc(kindInfo(p.kind).label), esc(modelStr)]
    const detail = cleanAccountText(p.statusDetail)
    if (detail && detail.toLowerCase() !== 'disabled') {
      parts.push(maskEmailsHtml(detail))
    }
    return parts.join('<span class="prov-sep" aria-hidden="true">·</span>')
  }

  function providersHtml() {
    const list = state.providers
    let html = `<h2 class="set-h"><span class="grow">Providers</span>
      ${editor && !editor.id ? '' : `<span class="set-h-actions"><button type="button" class="btn sm btn-light" data-p="catalog">${icon('plus')}Add provider</button><button type="button" class="btn sm btn-quiet" data-p="new">${icon('plus')}Add custom provider</button></span>`}</h2>
      <p class="set-desc">Connect your existing AI subscriptions (Google AI Pro/Ultra, Claude Pro/Max, ChatGPT Plus/Pro, OpenRouter OAuth) or API keys. Credentials stay in your OS credential vault; click any blurred email to reveal or hide it.</p>`

    if (editor && !editor.id) html += `<div class="set-card">${editorHtml()}</div>`

    if (!list.length) {
      html += `<div class="set-card"><div class="set-row"><span class="grow set-row-sub" style="white-space:normal">No providers yet. Add one to start chatting.</span></div></div>`
    }
    for (const p of list) {
      const st = providerStatus(p)
      const bill = billingMeta(p.billingSource)
      const editing = editor && editor.id === p.id
      const busy = authBusy.has(p.id)
      const accounts = Array.isArray(p.accounts) ? p.accounts : []
      const hasAccounts = accounts.length > 0
      const activeAcct = accounts.find((a) => a.active) || accounts[0] || null
      const hasMethods = Array.isArray(p.authMethods) && p.authMethods.length > 0
      const acctExpanded = !editing && p.enabled && hasAccounts && expandedAccounts.has(p.id)
      const isExpired = p.enabled && (p.authState === 'expired' || activeAcct?.status === 'expired')

      let quickAuth = ''
      if (!editing && p.enabled && hasMethods) {
        if (p.authState === 'pending') {
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="connect" ${busy ? 'disabled' : ''}>${icon('world')}Continue sign-in</button><button type="button" class="btn sm btn-ghost" data-p="login-cancel" ${busy ? 'disabled' : ''}>Cancel</button>`
        } else if (isExpired) {
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="reconnect" ${busy ? 'disabled' : ''}>${icon('refresh')}Reconnect</button>`
        } else if (!hasAccounts && (p.authState === 'signed-out' || !p.available)) {
          const primaryLabel = p.kind === 'antigravity-cli'
            ? 'Continue with Google'
            : p.kind === 'claude-cli'
              ? 'Continue with Claude'
              : p.kind === 'codex-cli'
                ? 'Continue with ChatGPT'
                : 'Connect'
          quickAuth = `<button type="button" class="btn sm btn-light" data-p="connect" ${busy ? 'disabled' : ''}>${esc(primaryLabel)}</button>`
        } else if (hasAccounts) {
          quickAuth = `<button type="button" class="btn sm btn-ghost prov-acct-toggle${acctExpanded ? ' is-open' : ''}" data-p="acct-toggle" aria-expanded="${acctExpanded}" title="Manage account & session"><span>Account</span>${icon('chevron-down', 'ti-xs')}</button>`
        }
      }

      const expiredBanner = !editing && !acctExpanded && isExpired && activeAcct?.statusDetail
        ? `<div class="prov-inline-alert danger">${icon('alert-triangle', 'ti-xs')}<span>${maskEmailsHtml(activeAcct.statusDetail)}</span></div>`
        : ''
      const accountCard = acctExpanded
        ? renderAccountCardHtml(p, { busyId: busy ? p.id : null })
        : ''

      html += `<div class="set-card prov-card${acctExpanded || editing ? ' is-expanded' : ''}" data-pid="${esc(p.id)}">
        <div class="set-row">
          <span class="prov-tile">${providerLogoHtml(p, providerTileIcon(p.kind), 'brand-logo-lg')}</span>
          <div class="grow min-w-0">
            <div class="set-row-title">
              <span class="truncate">${esc(p.name)}</span>
              <span class="badge ${st.cls}" data-prov-badge>${esc(st.label)}</span>
              ${p.enabled ? `<span class="billing-pill sm ${bill.cls}" title="${esc(bill.desc)}">${esc(bill.label)}</span>` : ''}
            </div>
            <div class="set-row-sub prov-sub-line" data-prov-sub title="${esc(redactEmailsPlain(cleanAccountText(p.statusDetail || '')))}">${providerSubHtml(p)}</div>
          </div>
          <div class="set-row-ctl">
            ${quickAuth}
            <button type="button" class="btn sm btn-ghost" data-p="edit">${editing ? 'Close' : 'Edit'}</button>
            <button type="button" class="switch" role="switch" aria-checked="${p.enabled}" aria-label="Enable ${esc(p.name)}" data-p="toggle"></button>
          </div>
        </div>
        ${expiredBanner}
        ${accountCard}
        ${editing ? editorHtml() : ''}
      </div>`
    }
    return html
  }

  function authPanelHtml(p, kind) {
    const am = authMeta(kind)
    if (!am) return ''
    if (!p) {
      return `<div class="prov-auth" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title">${esc(am.signedOutTitle)}</div>
          <div class="prov-auth-sub">Save this provider first to sign in with your account.</div>
        </div>
      </div>`
    }
    if (!p.authSupported) {
      return `<div class="prov-auth" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title">CLI executable not detected</div>
          <div class="prov-auth-sub">Install or point Command to the CLI binary, then save to enable account sign-in.</div>
        </div>
      </div>`
    }
    const busy = authBusy.has(p.id)
    if (p.authState === 'signed-in') {
      return `<div class="prov-auth ok" data-prov-auth>
        <span class="prov-auth-icon ok">${icon('circle-check')}</span>
        <div class="grow">
          <div class="prov-auth-title">${esc(am.signedInTitle)}</div>
          <div class="prov-auth-sub">${maskEmailsHtml(cleanAccountText(p.authAccount || 'Active CLI subscription session'))}</div>
        </div>
        <div class="prov-auth-actions">
          <button type="button" class="btn sm" data-p="login" ${busy ? 'disabled' : ''}>Switch account</button>
          <button type="button" class="btn sm btn-ghost" data-p="logout" ${busy ? 'disabled' : ''}>Sign out</button>
        </div>
      </div>`
    }
    if (p.authState === 'pending') {
      return `<div class="prov-auth pending" data-prov-auth>
        <img class="brand-logo" src="${am.logo}" alt="" />
        <div class="grow">
          <div class="prov-auth-title shimmer-text">${esc(am.pendingTitle)}</div>
          <div class="prov-auth-sub">${esc(am.pendingSub)}</div>
        </div>
        <div class="prov-auth-actions">
          ${p.authUrl ? `<a class="btn sm btn-light" href="${esc(p.authUrl)}" target="_blank" rel="noopener noreferrer">${icon('world')}Open sign-in page</a>` : ''}
          <button type="button" class="btn sm" data-p="auth-check" ${busy ? 'disabled' : ''} title="Re-check login status">${icon('refresh')}Check</button>
          <button type="button" class="btn sm btn-ghost" data-p="login-cancel" ${busy ? 'disabled' : ''}>Cancel</button>
        </div>
      </div>`
    }
    return `<div class="prov-auth warn" data-prov-auth>
      <img class="brand-logo" src="${am.logo}" alt="" />
      <div class="grow">
        <div class="prov-auth-title">${esc(am.signedOutTitle)}</div>
        <div class="prov-auth-sub">${esc(am.signedOutSub)}</div>
      </div>
      <div class="prov-auth-actions">
        <button type="button" class="btn sm btn-light" data-p="login" ${busy ? 'disabled' : ''}><img class="brand-logo brand-logo-xs${am.invertOnLight ? ' logo-on-light' : ''}" src="${am.logo}" alt="" />${busy ? 'Opening…' : esc(am.btn)}</button>
        <button type="button" class="icon-btn sm" data-p="auth-check" ${busy ? 'disabled' : ''} title="Refresh sign-in status" aria-label="Refresh sign-in status">${icon('refresh')}</button>
      </div>
    </div>`
  }

  function editorFrom(p) {
    if (!p) {
      const k = PROVIDER_KINDS[0]
      return { id: null, kind: k.value, name: '', baseUrl: k.url, apiKey: '', command: '', args: '', models: [], modelsText: '', fetched: null, selected: new Set(), test: null, busy: false, enabled: true }
    }
    return {
      id: p.id, kind: p.kind, name: p.name, baseUrl: p.baseUrl || '', apiKey: '', command: p.command || '', args: (p.args || []).join(' '),
      models: p.models.slice(), modelsText: p.models.map((m) => m.id).join(', '), fetched: null, selected: new Set(), test: null, busy: false,
      hasApiKey: p.hasApiKey, enabled: p.enabled,
    }
  }

  function editorHtml() {
    const e = editor
    const k = kindInfo(e.kind)
    const http = isHttp(e.kind)
    const liveProv = e.id ? providerById(e.id) : null
    const acctBlock = liveProv && liveProv.accounts?.length
      ? renderAccountCardHtml(liveProv, { busyId: authBusy.has(liveProv.id) ? liveProv.id : null })
      : liveProv && liveProv.authMethods?.length
        ? `<div class="prov-auth warn" data-prov-auth>
            ${providerLogoHtml(liveProv, providerTileIcon(liveProv.kind), 'brand-logo')}
            <div class="grow">
              <div class="prov-auth-title">Connect ${esc(liveProv.name)}</div>
              <div class="prov-auth-sub">${esc(liveProv.authLimitation || 'Choose an official sign-in method (subscription, OAuth, device flow, or API key).')}</div>
            </div>
            <div class="prov-auth-actions">
              <button type="button" class="btn sm btn-light" data-p="connect">Connect…</button>
            </div>
          </div>`
        : (!http ? authPanelHtml(liveProv, e.kind) : '')
    return `<form class="prov-form" data-editor autocomplete="off">
      ${acctBlock}
      <div class="form-grid">
        <div class="field">
          <span class="field-label">Kind</span>
          <button type="button" class="dropdown-btn" data-p="kind"><span class="label">${esc(k.label)}</span>${icon('chevron-down')}</button>
        </div>
        <div class="field">
          <label for="pf-name">Name</label>
          <input id="pf-name" class="input" data-f="name" value="${esc(e.name)}" placeholder="${esc(k.label)}" spellcheck="false" />
        </div>
        ${http ? `
        <div class="field span-2">
          <label for="pf-url">Base URL</label>
          <input id="pf-url" class="input mono" data-f="baseUrl" value="${esc(e.baseUrl)}" placeholder="${esc(k.url)}" spellcheck="false" />
          <span class="field-hint">${esc(k.sub)}</span>
        </div>
        <div class="field span-2">
          <label for="pf-key">API key</label>
          <input id="pf-key" class="input mono" type="password" data-f="apiKey" value="${esc(e.apiKey)}" placeholder="${e.hasApiKey ? 'Stored — leave blank to keep the current key' : 'sk-…'}" spellcheck="false" autocomplete="new-password" />
        </div>` : `
        <div class="field">
          <label for="pf-cmd">Command</label>
          <input id="pf-cmd" class="input mono" data-f="command" value="${esc(e.command)}" placeholder="${esc(k.cli || '')}" spellcheck="false" />
        </div>
        <div class="field">
          <label for="pf-args">Arguments</label>
          <input id="pf-args" class="input mono" data-f="args" value="${esc(e.args)}" placeholder="--flag value" spellcheck="false" />
        </div>
        <div class="field span-2"><span class="field-hint">${esc(k.sub)}. Leave the command blank to use the default on your PATH.</span></div>`}
        <div class="field span-2">
          <label for="pf-models">Models</label>
          <input id="pf-models" class="input mono" data-f="modelsText" value="${esc(e.modelsText)}" placeholder="model-a, model-b" spellcheck="false" />
          <span class="field-hint">Comma-separated model ids, or use Test &amp; Fetch Models to discover them.</span>
        </div>
        ${e.fetched ? `<div class="field span-2">
          <span class="field-label">Discovered models · ${e.selected.size} of ${e.fetched.length} selected</span>
          <div class="model-pills">${e.fetched.map((m) => `<button type="button" class="model-pill" data-model="${esc(m.id)}" aria-pressed="${e.selected.has(m.id)}">${modelLogoHtml(m.id, m.label, e, 'brand-logo-xs')}<span>${esc(m.label && m.label !== m.id ? m.label : m.id)}</span></button>`).join('')}</div>
        </div>` : ''}
      </div>
      ${e.test ? `<div class="test-result ${e.test.ok ? 'ok' : 'bad'}">${icon(e.test.ok ? 'circle-check' : 'alert-triangle')}<span>${esc(e.test.detail || (e.test.ok ? 'Connection works' : 'Test failed'))}</span></div>` : ''}
      <div class="prov-form-actions">
        <button type="button" class="btn sm" data-p="test" ${e.busy ? 'disabled' : ''}>${icon('refresh')}${e.busy === 'test' ? 'Testing…' : 'Test &amp; Fetch Models'}</button>
        <span class="grow"></span>
        ${e.id ? `<button type="button" class="btn sm btn-danger" data-p="delete">${icon('trash')}Delete</button>` : ''}
        <button type="button" class="btn sm btn-ghost" data-p="cancel">Cancel</button>
        <button type="button" class="btn sm btn-light" data-p="save" ${e.busy ? 'disabled' : ''}>${icon('device-floppy')}${e.busy === 'save' ? 'Saving…' : 'Save'}</button>
      </div>
    </form>`
  }

  function parseModels(e) {
    const ids = e.modelsText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean)
    const known = new Map([...(e.models || []), ...(e.fetched || [])].map((m) => [m.id, m]))
    const seen = new Set()
    const out = []
    for (const id of ids) {
      if (seen.has(id)) continue
      seen.add(id)
      out.push(known.get(id) || { id, label: id, contextWindow: null, inputCostPerM: null, outputCostPerM: null, effortLevels: [], defaultEffort: null })
    }
    return out
  }

  function upsertBody(e) {
    const http = isHttp(e.kind)
    const k = kindInfo(e.kind)
    return {
      id: e.id || null,
      name: e.name.trim() || k.label,
      kind: e.kind,
      enabled: e.enabled !== false,
      baseUrl: http ? (e.baseUrl.trim() || k.url) : null,
      apiKey: http && e.apiKey.trim() ? e.apiKey.trim() : null,
      command: !http && e.command.trim() ? e.command.trim() : null,
      args: !http && e.args.trim() ? e.args.trim().split(/\s+/) : [],
      models: parseModels(e),
    }
  }

  async function saveEditor({ keepOpen = false } = {}) {
    const e = editor
    e.busy = 'save'
    renderBody()
    try {
      const view = await api.upsertProvider(upsertBody(e))
      if (view) {
        const i = state.providers.findIndex((p) => p.id === view.id)
        if (i >= 0) state.providers[i] = view
        else state.providers.push(view)
        e.id = view.id
        e.hasApiKey = view.hasApiKey
        e.apiKey = ''
        e.models = view.models
      }
      e.busy = false
      if (!keepOpen) { editor = null; toast(`Saved ${view?.name || 'provider'}`, 'ok') }
      renderBody()
      return view
    } catch (err) {
      e.busy = false
      e.test = { ok: false, detail: err.message }
      renderBody()
      return null
    }
  }

  async function testEditor() {
    const e = editor
    const view = await saveEditor({ keepOpen: true })
    if (!view) return
    e.busy = 'test'
    renderBody()
    try {
      const res = await api.testProvider(view.id)
      e.test = { ok: !!res?.ok, detail: res?.detail || '' }
      if (res?.models && res.models.length) {
        e.fetched = res.models
        const current = new Set(parseModels(e).map((m) => m.id))
        e.selected = new Set(current.size ? res.models.filter((m) => current.has(m.id)).map((m) => m.id) : res.models.map((m) => m.id))
        if (!e.selected.size) e.selected = new Set(res.models.map((m) => m.id))
        e.modelsText = [...e.selected].join(', ')
      }
    } catch (err) {
      e.test = { ok: false, detail: err.message }
    }
    e.busy = false
    renderBody()
  }

  async function toggleProvider(p, btn) {
    const next = !p.enabled
    btn.setAttribute('aria-checked', String(next))
    try {
      const view = await api.upsertProvider({
        id: p.id, name: p.name, kind: p.kind, enabled: next, baseUrl: p.baseUrl ?? null, apiKey: null,
        command: p.command ?? null, args: p.args || [], models: p.models,
      })
      if (view) {
        const i = state.providers.findIndex((x) => x.id === view.id)
        if (i >= 0) state.providers[i] = view
      }
      renderBody()
    } catch (err) {
      btn.setAttribute('aria-checked', String(p.enabled))
      toast(`Could not update ${p.name}: ${err.message}`, 'error')
    }
  }

  // ═════════ Appearance & Backgrounds ═════════
  let uploadingBg = false

  function appearanceHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    const activePreset = s.backgroundPreset || 'none'
    const placement = s.backgroundPlacement || 'sidebar-header'
    const opacity = Number.isFinite(s.backgroundOpacity) ? s.backgroundOpacity : 85
    const customUrl = customBgUrl(s)

    const swatchCard = (id, name, bgStyle, bgSize = '') => {
      const sel = activePreset === id
      const styleAttr = id === 'none'
        ? 'background:#0b0b0b'
        : `background-image:${bgStyle};${bgSize ? `background-size:${bgSize};` : 'background-size:cover;'}background-position:center;`
      return `<button type="button" class="bg-swatch${sel ? ' active' : ''}" data-bg-preset="${esc(id)}" aria-pressed="${sel}">
        <span class="bg-thumb" style="${esc(styleAttr)}">
          <img class="bg-thumb-mark" src="/assets/starsides.svg" alt="" />
          ${sel ? `<span class="bg-check">${icon('check', 'ti-xs')}</span>` : ''}
        </span>
        <span class="bg-name truncate">${esc(name)}</span>
      </button>`
    }

    const customTile = customUrl
      ? swatchCard('custom', 'Custom image', `url('${customUrl}')`, 'cover')
      : ''
    const glass = getSidebarGlass()

    return `
      <h2 class="set-h">Sidebar translucency</h2>
      <p class="set-desc">Let your desktop wallpaper softly shine through the sidebar with native Windows frosted glass while keeping the workspace crisp.</p>

      <div class="set-card">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Glass effect</div><div class="set-row-sub">Acrylic blurs behind the window; Mica tints with your wallpaper</div></div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Sidebar glass effect">
              ${SIDEBAR_GLASS_MODES.map((m) => `<button type="button" data-glass-mode="${m.id}" aria-pressed="${glass.mode === m.id}">${esc(m.label)}</button>`).join('')}
            </div>
          </div>
        </div>
        ${glass.mode !== 'solid' ? `
          <div class="set-row">
            <div class="grow"><div class="set-row-title">Glass tint</div><div class="set-row-sub">Smoked black, dark charcoal, or graphite</div></div>
            <div class="set-row-ctl">
              <div class="seg" role="group" aria-label="Sidebar glass tint">
                ${SIDEBAR_GLASS_TONES.map((t) => `<button type="button" data-glass-tone="${t.id}" aria-pressed="${glass.tone === t.id}">${esc(t.label)}</button>`).join('')}
              </div>
            </div>
          </div>
          <div class="set-row">
            <div class="grow"><div class="set-row-title">Tint opacity</div><div class="set-row-sub">Lower lets more background through; higher makes it darker</div></div>
            <div class="set-row-ctl bg-slider-ctl">
              <input type="range" class="bg-slider" data-glass-tint min="25" max="94" step="1" value="${glass.tint}" aria-label="Sidebar tint opacity" />
              <span class="bg-slider-val num" data-glass-tint-val>${glass.tint}%</span>
            </div>
          </div>` : ''}
      </div>

      <h2 class="set-h">Background</h2>
      <p class="set-desc">Add a subtle atmospheric backdrop to the sidebar header (like T3), the full sidebar, or across the whole app—or upload your own image.</p>

      <div class="set-card">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Placement</div><div class="set-row-sub">Where the background appears</div></div>
          <div class="set-row-ctl">
            <div class="seg" role="group" aria-label="Background placement">
              ${BACKGROUND_PLACEMENTS.map((p) => `<button type="button" data-bg-place="${p.id}" aria-pressed="${placement === p.id}">${esc(p.label)}</button>`).join('')}
            </div>
          </div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Intensity</div><div class="set-row-sub">Keep text crisp over brighter wallpapers</div></div>
          <div class="set-row-ctl bg-slider-ctl">
            <input type="range" class="bg-slider" data-bg-opacity min="15" max="100" step="1" value="${opacity}" aria-label="Background intensity" />
            <span class="bg-slider-val num" data-bg-opacity-val>${opacity}%</span>
          </div>
        </div>
      </div>

      <h2 class="set-h">Upload your own</h2>
      <div class="set-card">
        <div class="bg-upload" data-bg-drop>
          <input type="file" class="sr-only" id="bg-file-input" data-bg-file accept="image/png,image/jpeg,image/webp,image/gif,image/avif" />
          ${customUrl ? `<span class="bg-upload-thumb" style="background-image:url('${esc(customUrl)}')"></span>` : `<span class="bg-upload-icon">${icon('palette')}</span>`}
          <div class="grow">
            <div class="set-row-title">${uploadingBg ? 'Uploading background…' : customUrl ? 'Custom image saved' : 'Drop an image here or browse'}</div>
            <div class="set-row-sub">PNG, JPEG, WebP, GIF, or AVIF up to 16 MB</div>
          </div>
          <div class="set-row-ctl">
            ${customUrl ? `<button type="button" class="btn sm btn-danger" data-bg-remove ${uploadingBg ? 'disabled' : ''}>${icon('trash')}Remove</button>` : ''}
            <label for="bg-file-input" class="btn sm btn-light${uploadingBg ? ' disabled' : ''}">${icon('plus')}${customUrl ? 'Replace' : 'Choose image'}</label>
          </div>
        </div>
      </div>

      <h2 class="set-h">Presets</h2>
      <div class="bg-grid">
        ${customTile}
        ${BACKGROUND_PRESETS.map((p) => swatchCard(p.id, p.name, p.css, p.size || '100% 100%')).join('')}
      </div>`
  }

  async function handleBackgroundUpload(file) {
    if (!file || uploadingBg) return
    if (file.size > 16 * 1024 * 1024) {
      toast('Image must be 16 MB or smaller', 'error')
      return
    }
    uploadingBg = true
    renderBody()
    try {
      const saved = await api.uploadBackground(file)
      if (saved) {
        state.settings = saved
        applyAppearance(saved)
      }
      toast('Custom background applied', 'ok')
    } catch (err) {
      toast(`Upload failed: ${err.message}`, 'error')
    } finally {
      uploadingBg = false
      renderBody()
    }
  }

  // ═════════ General & Permissions ═════════
  function generalHtml() {
    const s = state.settings
    if (!s) return `<p class="set-desc" style="margin-top:12px">Settings are unavailable while offline.</p>`
    const prov = providerById(s.defaultProviderId)
    const model = prov?.models.find((m) => m.id === s.defaultModelId)
    const levels = model?.effortLevels?.length ? model.effortLevels : EFFORTS
    return `
      <h2 class="set-h">Defaults</h2>
      <p class="set-desc">Used for every new thread. You can still switch model and effort per thread from the composer.</p>
      <div class="set-card">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Default provider</div><div class="set-row-sub">Where new threads run</div></div>
          <div class="set-row-ctl"><button type="button" class="dropdown-btn" data-g="provider"><span class="label">${esc(prov?.name || s.defaultProviderId || 'Choose provider')}</span>${icon('chevron-down')}</button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Default model</div><div class="set-row-sub">${esc(s.defaultModelId || '')}</div></div>
          <div class="set-row-ctl"><button type="button" class="dropdown-btn" data-g="model"><span class="label">${esc(model?.label || s.defaultModelId || 'Choose model')}</span>${icon('chevron-down')}</button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Default effort</div><div class="set-row-sub">Reasoning budget for supporting models</div></div>
          <div class="set-row-ctl"><div class="seg" role="group" aria-label="Default effort">${levels.map((l) => `<button type="button" data-g="effort" data-v="${esc(l)}" aria-pressed="${s.defaultEffort === l}">${esc(l)}</button>`).join('')}</div></div>
        </div>
      </div>

      <h2 class="set-h">Permissions</h2>
      <p class="set-desc">Supervised asks before every command and edit. Auto-accept applies file edits but still asks for commands. Full access runs everything without asking.</p>
      <div class="set-card">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Default permission mode</div></div>
          <div class="set-row-ctl"><div class="seg" role="group" aria-label="Default permission mode">${PERMISSION_MODES.map((m) => `<button type="button" data-g="perm" data-v="${m}" aria-pressed="${s.defaultPermissionMode === m}">${esc(PERMISSION_LABEL[m])}</button>`).join('')}</div></div>
        </div>
      </div>

      <h2 class="set-h">Interface</h2>
      <div class="set-card">
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Reduced motion</div><div class="set-row-sub">Turn off transitions and shimmer</div></div>
          <div class="set-row-ctl"><button type="button" class="switch" role="switch" aria-checked="${!!s.reducedMotion}" data-g="reducedMotion" aria-label="Reduced motion"></button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Show host telemetry</div><div class="set-row-sub">CPU, memory and disk in the info card</div></div>
          <div class="set-row-ctl"><button type="button" class="switch" role="switch" aria-checked="${s.showHostTelemetry !== false}" data-g="showHostTelemetry" aria-label="Show host telemetry"></button></div>
        </div>
        <div class="set-row">
          <div class="grow"><div class="set-row-title">Confirm before deleting threads</div><div class="set-row-sub">Ask for confirmation before removing a thread</div></div>
          <div class="set-row-ctl"><button type="button" class="switch" role="switch" aria-checked="${state.ui.confirmDeleteThread !== false}" data-g="confirmDeleteThread" aria-label="Confirm before deleting threads"></button></div>
        </div>
      </div>`
  }

  function shortcutsHtml() {
    const rows = [
      ['Command palette', ['Ctrl', 'K']],
      ['Toggle terminal', ['Ctrl', '`']],
      ['Send message', ['Enter']],
      ['New line', ['Shift', 'Enter']],
      ['Back', ['Alt', 'Left']],
      ['Forward', ['Alt', 'Right']],
      ['Close popover / dialog', ['Esc']],
    ]
    return `<h2 class="set-h">Keyboard</h2><div class="set-card">${rows.map(([label, keys]) => `
      <div class="set-row" style="min-height:46px"><div class="kbd-row grow"><span>${esc(label)}</span>
      <span class="kbd-keys">${keys.map((k) => `<span class="kbd-hint">${esc(k)}</span>`).join('')}</span></div></div>`).join('')}</div>`
  }

  function aboutHtml() {
    const h = state.host
    const ready = state.providers.filter((p) => p.enabled && p.available).length
    return `<div class="about-hero">
        <img src="/assets/starsides.svg" alt="" />
        <span class="name">Star Code</span>
        <span class="tag">A local-first coding agent workspace. Bring any model API or agent CLI, keep every thread, diff and checkpoint on your machine.</span>
      </div>
      <div class="set-card">
        <div class="set-row"><div class="grow"><div class="set-row-title">Host</div></div><span class="secondary" style="font-size:13px">${esc(h?.hostname || 'Unknown')}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Operating system</div></div><span class="secondary" style="font-size:13px">${esc(h?.os || 'Unknown')}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Daemon connection</div></div><span class="badge ${state.connection === 'online' ? 'ok' : 'warn'}">${state.connection === 'online' ? 'Connected' : state.connection === 'connecting' ? 'Connecting' : 'Offline'}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Providers ready</div></div><span class="secondary num" style="font-size:13px">${ready} of ${state.providers.length}</span></div>
        <div class="set-row"><div class="grow"><div class="set-row-title">Projects · Threads</div></div><span class="secondary num" style="font-size:13px">${state.projects.length} · ${state.threads.length}</span></div>
      </div>`
  }

  // ═════════ Events ═════════
  function onBodyInput(e) {
    if (e.target.matches('[data-glass-tint]')) {
      const v = Number(e.target.value)
      const valEl = body.querySelector('[data-glass-tint-val]')
      if (valEl) valEl.textContent = `${v}%`
      setSidebarGlass({ tint: v })
      return
    }
    if (e.target.matches('[data-bg-opacity]') && state.settings) {
      const v = Number(e.target.value)
      state.settings.backgroundOpacity = v
      const valEl = body.querySelector('[data-bg-opacity-val]')
      if (valEl) valEl.textContent = `${v}%`
      applyAppearance(state.settings)
      return
    }
    const f = e.target.dataset.f
    if (f && editor) {
      editor[f] = e.target.value
      if (f === 'modelsText' && editor.fetched) {
        const ids = new Set(editor.modelsText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean))
        editor.selected = new Set(editor.fetched.filter((m) => ids.has(m.id)).map((m) => m.id))
        body.querySelectorAll('[data-model]').forEach((b) => b.setAttribute('aria-pressed', String(editor.selected.has(b.dataset.model))))
      }
    }
  }

  function onBodyChange(e) {
    if (e.target.matches('[data-bg-opacity]')) {
      saveSettings({ backgroundOpacity: Number(e.target.value) })
      return
    }
    if (e.target.matches('[data-bg-file]')) {
      const file = e.target.files?.[0]
      e.target.value = ''
      if (file) handleBackgroundUpload(file)
    }
  }

  function onBodyDragOver(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (!zone) return
    e.preventDefault()
    zone.classList.add('dragover')
  }

  function onBodyDragLeave(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (zone && !zone.contains(e.relatedTarget)) zone.classList.remove('dragover')
  }

  function onBodyDrop(e) {
    const zone = e.target.closest('[data-bg-drop]')
    if (!zone) return
    e.preventDefault()
    zone.classList.remove('dragover')
    const file = e.dataTransfer?.files?.[0]
    if (file) handleBackgroundUpload(file)
  }

  function onBodyClick(e) {
    if (handleEmailBlurClick(e)) return
    const glassMode = e.target.closest('[data-glass-mode]')
    if (glassMode) {
      setSidebarGlass({ mode: glassMode.dataset.glassMode })
      renderBody()
      return
    }
    const glassTone = e.target.closest('[data-glass-tone]')
    if (glassTone) {
      setSidebarGlass({ tone: glassTone.dataset.glassTone })
      renderBody()
      return
    }
    const bgPreset = e.target.closest('[data-bg-preset]')
    if (bgPreset && state.settings) {
      saveSettings({ backgroundPreset: bgPreset.dataset.bgPreset })
      return
    }
    const bgPlace = e.target.closest('[data-bg-place]')
    if (bgPlace && state.settings) {
      saveSettings({ backgroundPlacement: bgPlace.dataset.bgPlace })
      return
    }
    const bgRemove = e.target.closest('[data-bg-remove]')
    if (bgRemove) {
      api.deleteBackground().then((saved) => {
        if (saved) { state.settings = saved; applyAppearance(saved) }
        renderBody()
        toast('Custom background removed', 'ok')
      }).catch((err) => toast(`Could not remove background: ${err.message}`, 'error'))
      return
    }
    const acctBtn = e.target.closest('[data-acct]')
    if (acctBtn) {
      const act = acctBtn.dataset.acct
      const aid = acctBtn.dataset.aid
      const pid = acctBtn.closest('[data-pid]')?.dataset.pid
      const p = pid ? providerById(pid) : null
      if (p) handleAccountAction(p, act, aid, acctBtn)
      return
    }

    const pBtn = e.target.closest('[data-p]')
    const gBtn = e.target.closest('[data-g]')
    const modelPill = e.target.closest('[data-model]')

    if (modelPill && editor) {
      const id = modelPill.dataset.model
      if (editor.selected.has(id)) editor.selected.delete(id)
      else editor.selected.add(id)
      const typed = editor.modelsText.split(/[,\n]/).map((s) => s.trim()).filter((s) => s && !(editor.fetched || []).some((m) => m.id === s))
      editor.modelsText = [...typed, ...editor.fetched.filter((m) => editor.selected.has(m.id)).map((m) => m.id)].join(', ')
      renderBody()
      return
    }

    if (pBtn) {
      const act = pBtn.dataset.p
      const pid = pBtn.closest('[data-pid]')?.dataset.pid
      const p = pid ? providerById(pid) : null
      if (act === 'catalog') { openProviderCatalog() }
      else if (act === 'new') { editor = editorFrom(null); renderBody(); body.querySelector('#pf-name')?.focus() }
      else if (act === 'acct-toggle' && p) {
        if (expandedAccounts.has(p.id)) expandedAccounts.delete(p.id)
        else expandedAccounts.add(p.id)
        renderBody()
      }
      else if (act === 'edit' && p) { editor = editor && editor.id === p.id ? null : editorFrom(p); renderBody() }
      else if (act === 'toggle' && p) toggleProvider(p, pBtn)
      else if (act === 'cancel') { editor = null; renderBody() }
      else if (act === 'save') saveEditor()
      else if (act === 'test') testEditor()
      else if (act === 'connect' && p) { openAuthFlowModal(p, { mode: 'connect' }) }
      else if (act === 'reconnect' && p) { openAuthFlowModal(p, { mode: 'reconnect' }) }
      else if (act === 'login' && p) { openAuthFlowModal(p, { mode: 'connect' }) }
      else if (act === 'login-cancel' && p) cancelLogin(p)
      else if (act === 'logout' && p) logoutProv(p)
      else if (act === 'auth-check' && p) refreshAuth(p)
      else if (act === 'delete' && editor?.id) {
        if (!armed(pBtn, `${icon('trash')}Confirm delete`)) return
        const id = editor.id
        api.deleteProvider(id).then(() => {
          state.providers = state.providers.filter((x) => x.id !== id)
          editor = null
          renderBody()
          toast('Provider deleted', 'ok')
        }).catch((err) => toast(`Delete failed: ${err.message}`, 'error'))
      } else if (act === 'kind' && editor) {
        openDropdown(pBtn, PROVIDER_KINDS.map((k) => ({ value: k.value, label: k.label, sub: k.sub })), editor.kind, (v) => {
          const prevKind = kindInfo(editor.kind)
          const next = kindInfo(v)
          editor.kind = v
          if (!editor.baseUrl || editor.baseUrl === prevKind.url) editor.baseUrl = next.url || ''
          if (!editor.name || editor.name === prevKind.label) editor.name = ''
          editor.test = null
          renderBody()
        })
      }
      return
    }

    if (gBtn && state.settings) {
      const g = gBtn.dataset.g
      const s = state.settings
      if (g === 'provider') {
        const items = state.providers.map((p) => ({ value: p.id, label: p.name, sub: `${kindInfo(p.kind).label} · ${providerStatus(p).label}`, disabled: !p.enabled }))
        openDropdown(gBtn, items, s.defaultProviderId, (v) => {
          const p = providerById(v)
          const model = p?.models.find((m) => m.id === s.defaultModelId) || p?.models[0]
          saveSettings({ defaultProviderId: v, defaultModelId: model ? model.id : s.defaultModelId })
        }, { empty: 'No providers configured' })
      } else if (g === 'model') {
        const p = providerById(s.defaultProviderId)
        const items = (p?.models || []).map((m) => ({ value: m.id, label: m.label || m.id, sub: m.id }))
        openDropdown(gBtn, items, s.defaultModelId, (v) => saveSettings({ defaultModelId: v }), { empty: 'This provider has no models' })
      } else if (g === 'effort') saveSettings({ defaultEffort: gBtn.dataset.v })
      else if (g === 'perm') saveSettings({ defaultPermissionMode: gBtn.dataset.v })
      else if (g === 'reducedMotion' || g === 'showHostTelemetry') {
        const cur = g === 'showHostTelemetry' ? s.showHostTelemetry !== false : !!s.reducedMotion
        gBtn.setAttribute('aria-checked', String(!cur))
        saveSettings({ [g]: !cur })
      } else if (g === 'confirmDeleteThread') {
        const next = state.ui.confirmDeleteThread === false
        gBtn.setAttribute('aria-checked', String(next))
        setConfirmDeleteThread(next)
      }
    }
  }

  function findExistingCatalogProvider(item) {
    const normUrl = (u) => String(u || '').trim().replace(/\/+$/, '').toLowerCase()
    const itemUrl = normUrl(item.baseUrl)
    return state.providers.find((p) => {
      if (!isHttp(item.kind)) return p.kind === item.kind
      if (itemUrl && normUrl(p.baseUrl) === itemUrl) return true
      return p.name.toLowerCase() === item.name.toLowerCase() && p.kind === item.kind
    }) || null
  }

  function editorFromCatalog(item, existing = null, typedApiKey = '', typedBaseUrl = '') {
    const http = isHttp(item.kind)
    const models = (existing?.models?.length ? existing.models : item.models || []).slice()
    return {
      id: existing?.id || null,
      kind: item.kind,
      name: existing?.name || item.name,
      baseUrl: http ? (typedBaseUrl || existing?.baseUrl || item.baseUrl || '') : '',
      apiKey: typedApiKey || '',
      command: !http ? (existing?.command || item.command || '') : '',
      args: !http ? (existing?.args || []).join(' ') : '',
      models,
      modelsText: models.map((m) => m.id).join(', '),
      fetched: null,
      selected: new Set(),
      test: null,
      busy: false,
      hasApiKey: !!existing?.hasApiKey,
      enabled: true,
    }
  }

  function openProviderCatalog() {
    let query = ''
    let category = 'all'
    let picked = null // item from OFFICIAL_PROVIDERS when in Quick Connect step
    let draftKey = ''
    let draftUrl = ''
    let draftName = ''
    let busy = false
    let status = null // { ok: boolean, detail: string } | null
    let catModal = null

    const box = el(`<div class="modal modal-catalog"></div>`)

    function matches(item, tokens) {
      if (category !== 'all' && item.category !== category) return false
      if (!tokens.length) return true
      const hay = [
        item.name, item.subtitle, item.aliases, item.slug, item.baseUrl, item.kind,
        ...(item.models || []).flatMap((m) => [m.id, m.label]),
      ].filter(Boolean).join(' ').toLowerCase()
      return tokens.every((t) => hay.includes(t))
    }

    function selectProvider(item) {
      const existing = findExistingCatalogProvider(item)
      picked = item
      draftKey = ''
      draftUrl = existing?.baseUrl || item.baseUrl || ''
      draftName = existing?.name || item.name
      busy = false
      status = null
      renderCatalog()
      requestAnimationFrame(() => {
        const inp = box.querySelector('[data-cat-key], [data-cat-url], [data-cat-connect]')
        inp?.focus({ preventScroll: true })
      })
    }

    async function addAndOpenAuthFlow(item) {
      if (!item || busy) return
      const existing = findExistingCatalogProvider(item)
      const http = isHttp(item.kind)
      busy = true
      status = null
      renderCatalog()
      try {
        const saved = existing || await api.upsertProvider({
          id: null,
          name: draftName.trim() || item.name,
          kind: item.kind,
          enabled: true,
          baseUrl: http ? (draftUrl.trim() || item.baseUrl) : null,
          apiKey: null,
          command: !http ? (item.command || null) : null,
          args: !http ? (item.args || []) : [],
          models: item.models || [],
        })
        if (saved) {
          const i = state.providers.findIndex((p) => p.id === saved.id)
          if (i >= 0) state.providers[i] = saved
          else state.providers.push(saved)
        }
        busy = false
        catModal?.close()
        renderBody()
        if (saved) {
          openAuthFlowModal(saved, { mode: 'connect' })
        }
      } catch (err) {
        busy = false
        status = { ok: false, detail: err.message || 'Could not add provider' }
        renderCatalog()
      }
    }

    async function connectPicked({ testAfter = true } = {}) {
      if (!picked || busy) return
      const item = picked
      const existing = findExistingCatalogProvider(item)
      const http = isHttp(item.kind)
      const needsKey = http && !item.local
      if (needsKey && !draftKey.trim() && !existing?.hasApiKey) {
        status = { ok: false, detail: `Enter your ${item.name} API key to connect, or choose Sign in with Account.` }
        renderCatalog()
        box.querySelector('[data-cat-key]')?.focus()
        return
      }
      busy = true
      status = null
      renderCatalog()
      try {
        const saved = await api.upsertProvider({
          id: existing?.id || null,
          name: draftName.trim() || item.name,
          kind: item.kind,
          enabled: true,
          baseUrl: http ? (draftUrl.trim() || item.baseUrl) : null,
          apiKey: http && draftKey.trim() ? draftKey.trim() : null,
          command: !http ? (existing?.command || item.command || null) : null,
          args: !http ? (existing?.args || item.args || []) : [],
          models: existing?.models?.length ? existing.models : (item.models || []),
        })
        if (saved) {
          const i = state.providers.findIndex((p) => p.id === saved.id)
          if (i >= 0) state.providers[i] = saved
          else state.providers.push(saved)
        }
        if (testAfter && http && saved) {
          const res = await api.testProvider(saved.id)
          if (!res?.ok) {
            busy = false
            status = { ok: false, detail: res?.detail || 'Connection test failed — check your API key or base URL.' }
            renderCatalog()
            return
          }
          if (res.models && res.models.length && (!saved.models.length || item.local)) {
            const updated = await api.upsertProvider({
              id: saved.id,
              name: saved.name,
              kind: saved.kind,
              enabled: true,
              baseUrl: saved.baseUrl,
              apiKey: null,
              command: null,
              args: [],
              models: res.models,
            })
            if (updated) {
              const i = state.providers.findIndex((p) => p.id === updated.id)
              if (i >= 0) state.providers[i] = updated
            }
          }
          const count = res.models?.length || saved.models.length
          toast(`Connected ${saved.name}${count ? ` · ${count} model${count === 1 ? '' : 's'} ready` : ''}`, 'ok')
        } else if (saved) {
          toast(`Added ${saved.name}`, 'ok')
        }
        busy = false
        catModal?.close()
        renderBody()
        if (!http && saved && saved.authMethods?.length) {
          openAuthFlowModal(saved, { mode: 'connect' })
        }
      } catch (err) {
        busy = false
        status = { ok: false, detail: err.message || 'Could not connect provider' }
        renderCatalog()
      }
    }

    function renderGrid(gridEl) {
      const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
      const list = OFFICIAL_PROVIDERS.filter((item) => matches(item, tokens))
      if (!list.length) {
        gridEl.innerHTML = `<div class="cat-empty">
          <span>No official providers match "${esc(query.trim())}"</span>
          <div class="cat-empty-actions">
            <button type="button" class="btn sm btn-ghost" data-cat-reset>Clear search</button>
            <button type="button" class="btn sm btn-light" data-cat-custom>${icon('plus')}Add custom provider</button>
          </div>
        </div>`
        return
      }
      gridEl.innerHTML = list.map((item) => {
        const existing = findExistingCatalogProvider(item)
        return `<button type="button" class="cat-card${existing ? ' is-added' : ''}" data-cat-pick="${esc(item.slug)}">
          <span class="cat-logo"><img class="brand-logo brand-logo-lg" src="/assets/models/${esc(item.logo)}.svg" alt="" loading="lazy" decoding="async" /></span>
          <span class="cat-info">
            <span class="cat-name-row">
              <span class="cat-name truncate">${esc(item.name)}</span>
              ${existing ? `<span class="badge ok">Added</span>` : `<span class="cat-tag">${esc(item.badge)}</span>`}
            </span>
            <span class="cat-sub truncate">${esc(item.subtitle)}</span>
          </span>
          ${icon('chevron-right', 'cat-chev')}
        </button>`
      }).join('')
    }

    function renderCatalog() {
      if (!picked) {
        const counts = { all: OFFICIAL_PROVIDERS.length }
        for (const item of OFFICIAL_PROVIDERS) counts[item.category] = (counts[item.category] || 0) + 1

        box.innerHTML = `
          <div class="modal-head cat-head">
            <div>
              <h2 class="modal-title">Add a provider</h2>
              <p class="cat-head-sub">Connect an official AI lab, fast router, coding CLI, or local runtime.</p>
            </div>
            <button type="button" class="close-orb" data-cat-close aria-label="Close">${icon('x')}</button>
          </div>
          <div class="cat-toolbar">
            <label class="cat-search">
              ${icon('search')}
              <input type="search" data-cat-search placeholder="Search ChatGPT, Claude, Gemini, Grok, DeepSeek, Ollama…" value="${esc(query)}" autocomplete="off" spellcheck="false" autofocus />
              <button type="button" class="picker-clear${query ? '' : ' hidden'}" data-cat-clear aria-label="Clear search">${icon('x')}</button>
            </label>
            <div class="cat-tabs" role="tablist" aria-label="Provider categories">
              ${CATALOG_CATEGORIES.map((c) => `
                <button type="button" class="hub-pill${category === c.id ? ' active' : ''}" role="tab" aria-selected="${category === c.id}" data-cat-tab="${esc(c.id)}">${esc(c.label)} <span class="cat-tab-n">${counts[c.id] || 0}</span></button>
              `).join('')}
            </div>
          </div>
          <div class="cat-grid" data-cat-grid></div>
          <div class="cat-foot">
            <span class="cat-foot-hint">Using a private proxy or self-hosted endpoint?</span>
            <button type="button" class="btn sm btn-ghost" data-cat-custom>${icon('plus')}Add custom provider</button>
          </div>`
        renderGrid(box.querySelector('[data-cat-grid]'))
        return
      }

      const item = picked
      const existing = findExistingCatalogProvider(item)
      const http = isHttp(item.kind)
      const needsKey = http && !item.local
      const previewModels = (item.models || []).slice(0, 6)

      box.innerHTML = `
        <div class="modal-head cat-head">
          <div class="cat-connect-head">
            <button type="button" class="icon-btn sm" data-cat-back title="Back to all providers" aria-label="Back">${icon('arrow-left')}</button>
            <span class="cat-logo"><img class="brand-logo brand-logo-lg" src="/assets/models/${esc(item.logo)}.svg" alt="" /></span>
            <div class="min-w-0">
              <h2 class="modal-title">${esc(item.name)}</h2>
              <p class="cat-head-sub">${esc(item.subtitle)}</p>
            </div>
          </div>
          <button type="button" class="close-orb" data-cat-close aria-label="Close">${icon('x')}</button>
        </div>
        <form class="cat-connect-body" data-cat-form autocomplete="off">
          ${existing ? `<div class="cat-note">${icon('info-circle', 'ti-xs')}<span>Already configured as <strong>${esc(existing.name)}</strong> — connecting updates it in place.</span></div>` : ''}
          ${item.supportsAccountAuth || item.slug === 'github-models' ? `
            <div class="cat-oauth-banner">
              <div class="grow">
                <div class="cat-cli-title">Sign in with your existing ${esc(item.name)} account</div>
                <p class="cat-cli-sub">Choose between subscription / OAuth sign-in or API key authentication with full live verification.</p>
              </div>
              <button type="button" class="btn sm btn-light" data-cat-oauth ${busy ? 'disabled' : ''}>Choose auth method</button>
            </div>
          ` : ''}
          ${needsKey ? `
            <div class="field">
              <div class="cat-label-row">
                <label for="cat-key">API key</label>
                ${item.keyUrl ? `<a class="cat-key-link" href="${esc(item.keyUrl)}" target="_blank" rel="noopener noreferrer">Get API key ${icon('world', 'ti-xs')}</a>` : ''}
              </div>
              <input id="cat-key" class="input mono" type="password" data-cat-key value="${esc(draftKey)}" placeholder="${existing?.hasApiKey ? 'Stored — leave blank to keep current key' : esc(item.keyPlaceholder || 'sk-…')}" autocomplete="new-password" spellcheck="false" />
            </div>
          ` : ''}
          ${http ? `
            <div class="cat-two-col">
              <div class="field">
                <label for="cat-name">Display name</label>
                <input id="cat-name" class="input" data-cat-name value="${esc(draftName)}" placeholder="${esc(item.name)}" spellcheck="false" />
              </div>
              <div class="field">
                <label for="cat-url">Endpoint URL</label>
                <input id="cat-url" class="input mono" data-cat-url value="${esc(draftUrl)}" placeholder="${esc(item.baseUrl || '')}" spellcheck="false" />
              </div>
            </div>
          ` : `
            <div class="cat-cli-box">
              <div class="cat-cli-title">Uses your local <code class="mono">${esc(item.command || item.kind)}</code> CLI</div>
              <p class="cat-cli-sub">After adding, Star Code connects to your installed CLI${authMeta(item.kind) ? ' and lets you sign in with your account subscription in one click' : ''}.</p>
            </div>
          `}
          ${previewModels.length ? `
            <div class="field">
              <span class="field-label">Included flagship models</span>
              <div class="cat-model-chips">
                ${previewModels.map((m) => `<span class="cat-model-chip">${modelLogoHtml(m.id, m.label, item, 'brand-logo-xs')}<span>${esc(m.label || m.id)}</span></span>`).join('')}
              </div>
            </div>
          ` : ''}
          ${status ? `<div class="test-result ${status.ok ? 'ok' : 'bad'}">${icon(status.ok ? 'circle-check' : 'alert-triangle')}<span>${esc(status.detail)}</span></div>` : ''}
          <div class="cat-connect-actions">
            <button type="button" class="btn sm btn-ghost" data-cat-customize ${busy ? 'disabled' : ''}>Customize fields</button>
            <span class="grow"></span>
            <button type="button" class="btn sm btn-ghost" data-cat-back ${busy ? 'disabled' : ''}>Back</button>
            <button type="submit" class="btn sm btn-light" data-cat-connect ${busy ? 'disabled' : ''}>
              ${busy ? 'Connecting…' : (http ? (item.local ? 'Connect & fetch models' : 'Connect & verify') : 'Add provider')}
            </button>
          </div>
        </form>`
    }

    box.addEventListener('input', (e) => {
      if (e.target.matches('[data-cat-search]')) {
        query = e.target.value
        box.querySelector('[data-cat-clear]')?.classList.toggle('hidden', !query)
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
      } else if (e.target.matches('[data-cat-key]')) {
        draftKey = e.target.value
      } else if (e.target.matches('[data-cat-url]')) {
        draftUrl = e.target.value
      } else if (e.target.matches('[data-cat-name]')) {
        draftName = e.target.value
      }
    })

    box.addEventListener('submit', (e) => {
      if (e.target.matches('[data-cat-form]')) {
        e.preventDefault()
        connectPicked({ testAfter: true })
      }
    })

    box.addEventListener('click', (e) => {
      if (e.target.closest('[data-cat-close]')) { catModal?.close(); return }
      if (e.target.closest('[data-cat-clear]') || e.target.closest('[data-cat-reset]')) {
        query = ''
        const inp = box.querySelector('[data-cat-search]')
        if (inp) { inp.value = ''; inp.focus() }
        box.querySelector('[data-cat-clear]')?.classList.add('hidden')
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
        return
      }
      const tabBtn = e.target.closest('[data-cat-tab]')
      if (tabBtn) {
        category = tabBtn.dataset.catTab || 'all'
        box.querySelectorAll('[data-cat-tab]').forEach((b) => {
          const on = b.dataset.catTab === category
          b.classList.toggle('active', on)
          b.setAttribute('aria-selected', String(on))
        })
        const grid = box.querySelector('[data-cat-grid]')
        if (grid) renderGrid(grid)
        return
      }
      const pickBtn = e.target.closest('[data-cat-pick]')
      if (pickBtn) {
        const item = OFFICIAL_PROVIDERS.find((x) => x.slug === pickBtn.dataset.catPick)
        if (item) selectProvider(item)
        return
      }
      if (e.target.closest('[data-cat-back]')) {
        picked = null
        status = null
        renderCatalog()
        requestAnimationFrame(() => box.querySelector('[data-cat-search]')?.focus({ preventScroll: true }))
        return
      }
      if (e.target.closest('[data-cat-oauth]') && picked) {
        addAndOpenAuthFlow(picked)
        return
      }
      if (e.target.closest('[data-cat-customize]') && picked) {
        const item = picked
        const existing = findExistingCatalogProvider(item)
        catModal?.close()
        editor = editorFromCatalog(item, existing, draftKey, draftUrl)
        if (draftName.trim()) editor.name = draftName.trim()
        renderBody()
        body.querySelector(isHttp(item.kind) ? '#pf-key' : '#pf-name')?.focus()
        return
      }
      if (e.target.closest('[data-cat-custom]')) {
        catModal?.close()
        editor = editorFrom(null)
        renderBody()
        body.querySelector('#pf-name')?.focus()
      }
    })

    renderCatalog()
    catModal = openModal(box, { label: 'Add a provider' })
  }

  async function startLogin(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      const res = await api.loginProvider(p.id)
      if (res?.state === 'signed-in') {
        toast(`Signed in to ${p.name}`, 'ok')
      } else if (res?.ok && res?.state === 'pending') {
        toast(res.detail || `Browser opened — sign in to ${p.name}`, 'info')
      } else if (res && !res.ok) {
        toast(res.detail || `Could not sign in to ${p.name}`, 'error')
      }
    } catch (err) {
      toast(`Sign-in failed: ${err.message}`, 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  async function handleAccountAction(p, act, aid, btn) {
    if (act === 'switch') {
      openAuthFlowModal(p, { mode: 'switch' })
      return
    }
    if (act === 'reconnect') {
      const active = (p.accounts || []).find((a) => a.id === aid) || (p.accounts || [])[0]
      openAuthFlowModal(p, { mode: 'reconnect', initialMethodId: active?.methodId || null })
      return
    }
    if (act === 'disconnect') {
      if (!armed(btn, 'Confirm disconnect')) return
      authBusy.add(p.id)
      renderBody()
      try {
        await api.disconnectProviderAccount(p.id, aid)
        toast(`Disconnected ${p.name} account`, 'ok')
      } catch (err) {
        toast(`Disconnect failed: ${err.message}`, 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
      return
    }
    if (act === 'activate') {
      authBusy.add(p.id)
      renderBody()
      try {
        await api.activateProviderAccount(p.id, aid)
        toast(`Switched active ${p.name} account`, 'ok')
      } catch (err) {
        toast(`Could not switch account: ${err.message}`, 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
      return
    }
    if (act === 'test') {
      authBusy.add(p.id)
      renderBody()
      try {
        const res = await api.testProviderAccount(p.id, aid)
        const msg = res?.detail ? redactEmailsPlain(res.detail) : (res?.ok ? `${p.name} connection verified` : 'Connection check failed')
        toast(msg, res?.ok ? 'ok' : 'error')
      } catch (err) {
        toast(`Connection test failed: ${err.message}`, 'error')
      } finally {
        authBusy.delete(p.id)
        renderBody()
      }
    }
  }

  async function cancelLogin(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      await api.cancelProviderAuth(p.id)
      toast('Sign-in cancelled', 'info')
    } catch (err) {
      toast(`Could not cancel sign-in: ${err.message}`, 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  async function logoutProv(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      const res = await api.logoutProvider(p.id)
      toast(res?.ok ? `Signed out of ${p.name}` : (res?.detail || 'Sign-out failed'), res?.ok ? 'ok' : 'error')
    } catch (err) {
      toast(`Sign-out failed: ${err.message}`, 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  async function refreshAuth(p) {
    if (authBusy.has(p.id)) return
    authBusy.add(p.id)
    updateAuthInPlace(p.id)
    try {
      const res = await api.refreshProviderAuth(p.id)
      if (res?.state === 'signed-in') {
        toast(`Connected to ${p.name}`, 'ok')
      } else {
        toast(`${p.name}: not signed in yet`, 'info')
      }
    } catch (err) {
      toast(`Could not check status: ${err.message}`, 'error')
    } finally {
      authBusy.delete(p.id)
      updateAuthInPlace(p.id)
    }
  }

  function updateAuthInPlace(pid) {
    if (!modal || state.ui.settingsTab !== 'providers') return
    if (!editor) { renderBody(); return }
    const p = providerById(pid)
    const card = body.querySelector(`[data-pid="${CSS.escape(pid)}"]`)
    if (!card || !p) return
    const st = providerStatus(p)
    const badge = card.querySelector('[data-prov-badge]')
    if (badge) { badge.className = `badge ${st.cls}`; badge.textContent = st.label }
    const sub = card.querySelector('[data-prov-sub]')
    if (sub) {
      sub.title = redactEmailsPlain(cleanAccountText(p.statusDetail || ''))
      sub.innerHTML = providerSubHtml(p)
    }
    const slot = card.querySelector('[data-prov-auth]')
    if (slot) {
      const next = el(authPanelHtml(p, editor.kind))
      if (next) slot.replaceWith(next)
    }
  }

  function onProvidersUpdate() {
    for (const p of state.providers) {
      const prev = prevAuthState.get(p.id)
      if (prev === 'pending' && p.authState === 'signed-in') {
        toast(`Signed in to ${p.name}`, 'ok')
      }
      prevAuthState.set(p.id, p.authState)
    }
    if (!modal) return
    const tab = state.ui.settingsTab
    if (tab === 'providers' && editor) {
      if (editor.id) updateAuthInPlace(editor.id)
      return
    }
    renderBody()
  }

  // Re-render live data without clobbering an open editor's typed values.
  function refresh() {
    if (!modal) return
    const tab = state.ui.settingsTab
    if (tab === 'providers' && editor) return // editor holds its own state; avoid losing focus
    renderBody()
  }

  on('ui', (patch) => {
    if ('settings' in patch || 'settingsTab' in patch) {
      if (state.ui.settings) open(state.ui.settingsTab)
      else close()
    }
  })
  on('providers', onProvidersUpdate)
  on('settings', refresh)
  on('connection', refresh)
}
