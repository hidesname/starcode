// src/components/authFlowModal.js — Starsides-native Provider Authentication &
// Account Connection dialog supporting OAuth 2.0 PKCE, Official Device Flows,
// Manual Authorization Code entry, Official CLI subscription sign-in, and
// verified API keys, plus shared Billing Badge & Connected Account Card helpers.

import { state, on, providerById } from '../../core/store.js'
import { api } from '../../core/api.js'
import { icon, esc, el, copyText, toast, relTime } from '../../core/util.js'
import { openModal } from './modal.js'
import { providerLogoHtml } from '../../lib/modelLogos.js'
import { OFFICIAL_PROVIDERS } from '../../lib/providerCatalog.js'

const EMAIL_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g
const toggledEmails = new Set()
let lastBlurDefault = null

function blurByDefault() {
  return state.settings ? state.settings.blurEmails !== false : true
}

export function isEmailRevealed(email) {
  const key = String(email || '').trim().toLowerCase()
  const toggled = toggledEmails.has(key)
  return blurByDefault() ? toggled : !toggled
}

export function toggleEmailReveal(email) {
  const key = String(email || '').trim().toLowerCase()
  if (!key) return false
  if (toggledEmails.has(key)) toggledEmails.delete(key)
  else toggledEmails.add(key)
  return isEmailRevealed(key)
}

export function syncEmailBlurGlobal() {
  const next = blurByDefault()
  if (lastBlurDefault !== null && lastBlurDefault !== next) {
    toggledEmails.clear()
  }
  lastBlurDefault = next
  document.querySelectorAll('[data-email-toggle]').forEach((node) => {
    const email = node.dataset.emailToggle
    const revealed = isEmailRevealed(email)
    node.classList.toggle('is-revealed', revealed)
    node.setAttribute('aria-pressed', String(revealed))
    node.setAttribute('title', revealed ? 'Click to blur email' : 'Click to reveal email')
  })
}

export function emailBlurHtml(email) {
  const clean = String(email || '').trim()
  if (!clean) return ''
  const revealed = isEmailRevealed(clean)
  return `<button type="button" class="email-blur${revealed ? ' is-revealed' : ''}" data-email-toggle="${esc(clean)}" aria-pressed="${revealed}" title="${revealed ? 'Click to blur email' : 'Click to reveal email'}"><span class="email-blur-text">${esc(clean)}</span></button>`
}

export function maskEmailsHtml(text) {
  const raw = String(text || '')
  if (!raw) return ''
  EMAIL_RE.lastIndex = 0
  let out = ''
  let last = 0
  let m
  while ((m = EMAIL_RE.exec(raw)) !== null) {
    if (m.index > last) out += esc(raw.slice(last, m.index))
    out += emailBlurHtml(m[0])
    last = m.index + m[0].length
  }
  if (last < raw.length) out += esc(raw.slice(last))
  return out
}

export function redactEmailsPlain(text) {
  return String(text || '').replace(EMAIL_RE, '•••@•••')
}

export function handleEmailBlurClick(e) {
  const btn = e.target.closest('[data-email-toggle]')
  if (!btn) return false
  e.preventDefault()
  e.stopPropagation()
  const email = btn.dataset.emailToggle
  if (!email) return true
  const revealed = toggleEmailReveal(email)
  const norm = email.trim().toLowerCase()
  document.querySelectorAll('[data-email-toggle]').forEach((el) => {
    if ((el.dataset.emailToggle || '').trim().toLowerCase() === norm) {
      el.classList.toggle('is-revealed', revealed)
      el.setAttribute('aria-pressed', String(revealed))
      el.setAttribute('title', revealed ? 'Click to blur email' : 'Click to reveal email')
    }
  })
  return true
}

export function cleanAccountText(raw) {
  return String(raw || '')
    .replace(/\s*\((?:Google\s+)?OAuth\)\.?/gi, '')
    .replace(/\.+\s*$/, '')
    .trim()
}

export function billingMeta(source) {
  switch (source) {
    case 'subscription':
      return { label: 'Subscription', short: 'Plan', cls: 'sub', desc: 'Uses your existing subscription plan (no pay-as-you-go API charges)' }
    case 'free-or-included':
      return { label: 'Account / Included', short: 'Included', cls: 'inc', desc: 'Uses your account balance or included tier' }
    case 'local':
      return { label: 'Local', short: 'Local', cls: 'loc', desc: 'Runs locally with zero cloud billing' }
    case 'api-key':
      return { label: 'API Billing', short: 'API Key', cls: 'api', desc: 'Pay-as-you-go or API key billing' }
    default:
      return { label: 'External', short: 'External', cls: 'unk', desc: 'Billing managed by provider' }
  }
}

export function authMethodLabel(kind, methodId = '') {
  if (methodId === 'cli-console') return 'Anthropic Console OAuth'
  switch (kind) {
    case 'oauth-pkce': return 'OAuth 2.0 (PKCE)'
    case 'manual-code': return 'OAuth Manual Code'
    case 'device-code': return 'OAuth Device Flow'
    case 'cli-oauth': return 'Browser Sign-In'
    case 'cli-device-code': return 'Device Authorization'
    case 'cli-manual-code': return 'Manual Auth Code'
    case 'api-key': return 'API Key'
    case 'none': return 'No Login Required'
    default: return 'Connected'
  }
}

export function fmtCountdown(iso) {
  if (!iso) return ''
  const ms = Date.parse(iso) - Date.now()
  if (!Number.isFinite(ms)) return ''
  if (ms <= 0) return 'Expired'
  const secs = Math.floor(ms / 1000)
  const m = Math.floor(secs / 60)
  const s = secs % 60
  if (m >= 1440) {
    const d = Math.floor(m / 1440)
    const h = Math.floor((m % 1440) / 60)
    return h > 0 ? `${d}d ${h}h` : `${d}d`
  }
  if (m >= 60) {
    const h = Math.floor(m / 60)
    return `${h}h ${m % 60}m`
  }
  return `${m}:${String(s).padStart(2, '0')}`
}

export function fmtQuotaReset(iso) {
  if (!iso) return ''
  const target = Date.parse(iso)
  if (!Number.isFinite(target)) return ''
  const diffSec = Math.max(0, Math.round((target - Date.now()) / 1000))
  if (diffSec < 60) return 'Resets soon'
  const mins = Math.floor(diffSec / 60)
  const hrs = Math.floor(mins / 60)
  const days = Math.floor(hrs / 24)
  if (days >= 1) return `Resets in ${days}d ${hrs % 24}h`
  if (hrs >= 1) return `Resets in ${hrs}h ${mins % 60}m`
  return `Resets in ${mins}m`
}

export function accountStatusMeta(acct) {
  if (!acct) return { label: 'Not connected', cls: 'warn' }
  if (acct.status === 'expired') return { label: 'Expired', cls: 'danger' }
  if (acct.status === 'pending') return { label: 'Signing in…', cls: 'info' }
  if (acct.status === 'signed-out') return { label: 'Disconnected', cls: 'warn' }
  if (acct.expiresAt) {
    const ms = Date.parse(acct.expiresAt) - Date.now()
    if (Number.isFinite(ms) && ms <= 0) return { label: 'Expired', cls: 'danger' }
    if (Number.isFinite(ms) && ms < 3600 * 1000 * 24) return { label: 'Expiring soon', cls: 'warn' }
  }
  return { label: 'Connected', cls: 'ok' }
}

function catalogEntryFor(p) {
  const url = (p.baseUrl || '').toLowerCase().replace(/\/+$/, '')
  return OFFICIAL_PROVIDERS.find((item) => {
    if (item.kind !== p.kind) return false
    if (item.baseUrl && url && item.baseUrl.toLowerCase().replace(/\/+$/, '') === url) return true
    return item.slug === p.id || item.name.toLowerCase() === (p.name || '').toLowerCase()
  }) || null
}

function avatarHtml(p, acct) {
  if (acct?.avatarUrl) {
    return `<img class="acct-avatar-img" src="${esc(acct.avatarUrl)}" alt="" referrerpolicy="no-referrer" />`
  }
  const seed = acct?.displayName || acct?.email || acct?.username || ''
  const initials = seed
    ? seed.replace(/^@/, '').split(/[\s.@_-]+/).filter(Boolean).slice(0, 2).map((w) => w[0].toUpperCase()).join('')
    : ''
  if (initials) {
    return `<span class="acct-avatar-init" aria-hidden="true">${esc(initials)}</span>`
  }
  return `<span class="acct-avatar-logo">${providerLogoHtml(p, 'cpu', 'brand-logo')}</span>`
}

/**
 * Render a clean, zero-duplication Connected Account drawer/panel for a provider.
 * Blurs emails by default (click to reveal / click again to blur) and omits unavailable
 * quota/session fields rather than showing placeholder noise.
 */
export function renderAccountCardHtml(p, { busyId = null } = {}) {
  const accounts = Array.isArray(p.accounts) ? p.accounts : []
  const active = accounts.find((a) => a.active) || accounts[0] || null
  if (!active) return ''

  const bill = billingMeta(active.billingSource || p.billingSource)
  const methodText = authMethodLabel(active.authKind, active.methodId)
  const busy = busyId === active.id || busyId === p.id
  const resetStr = fmtQuotaReset(active.quotaResetAt)
  const expStr = active.expiresAt ? fmtCountdown(active.expiresAt) : ''
  const modelsCount = (p.models || []).length

  const cleanEmail = (active.email || '').trim()
  const cleanPlan = (active.planLabel || '').trim()
  const cleanName = cleanAccountText(active.displayName)
  // Avoid repeating plan or email in the headline
  const hasSeparateName = cleanName
    && (!cleanEmail || !cleanName.toLowerCase().includes(cleanEmail.toLowerCase()))
    && (!cleanPlan || cleanName.toLowerCase() !== cleanPlan.toLowerCase())

  const identParts = []
  if (cleanPlan) identParts.push(`<span class="acct-plan-label">${esc(cleanPlan)}</span>`)
  else if (hasSeparateName) identParts.push(`<span class="acct-plan-label">${maskEmailsHtml(cleanName)}</span>`)
  if (cleanEmail) identParts.push(emailBlurHtml(cleanEmail))
  else if (active.username) identParts.push(`<span class="acct-handle">@${esc(active.username)}</span>`)
  if (!identParts.length) identParts.push(`<span class="acct-plan-label">${esc(cleanName || p.name)}</span>`)

  const facts = [
    { k: 'Auth', v: esc(methodText) },
    { k: 'Billing', v: esc(cleanPlan || bill.label) },
    { k: 'Models', v: modelsCount ? `${modelsCount} ready` : 'Verified on test' },
  ]
  if (active.quotaSummary) {
    facts.push({ k: 'Usage', v: esc(active.quotaSummary) })
  } else if (p.quotaPercent != null) {
    facts.push({ k: 'Quota', v: `${p.quotaPercent}% left` })
  }
  if (resetStr) {
    facts.push({ k: 'Resets', v: esc(resetStr.replace(/^Resets\s+/i, '')) })
  } else if (expStr) {
    facts.push({ k: 'Session', v: expStr === 'Expired' ? 'Expired' : `Valid · ${esc(expStr)}` })
  } else if (active.verifiedAt) {
    facts.push({ k: 'Verified', v: esc(relTime(active.verifiedAt) || 'Just now') })
  }

  const extraAccounts = accounts.filter((a) => a.id !== active.id)

  return `
    <div class="acct-drawer" data-acct-card data-aid="${esc(active.id)}">
      <div class="acct-drawer-head">
        <div class="acct-ident-line min-w-0">
          ${identParts.join('<span class="dot-sep" aria-hidden="true"></span>')}
        </div>
        <span class="acct-method-chip">${esc(methodText)}</span>
      </div>

      <div class="acct-facts">
        ${facts.map((f) => `<div class="acct-fact">
          <span class="acct-fact-k">${esc(f.k)}</span>
          <span class="acct-fact-v">${f.v}</span>
        </div>`).join('')}
      </div>

      ${active.statusDetail && active.status === 'expired' ? `
        <div class="acct-alert danger">${icon('alert-triangle', 'ti-xs')}<span>${maskEmailsHtml(active.statusDetail)}</span></div>
      ` : ''}

      ${extraAccounts.length ? `
        <div class="acct-switch-list">
          <div class="acct-switch-head">Saved accounts (${accounts.length})</div>
          ${extraAccounts.map((other) => {
            const label = cleanAccountText(other.displayName) || other.email || (other.username ? `@${other.username}` : 'Saved account')
            const ob = billingMeta(other.billingSource)
            return `<div class="acct-switch-row" data-other-aid="${esc(other.id)}">
              <span class="acct-switch-label grow min-w-0">${maskEmailsHtml(label)} <span class="muted">· ${esc(authMethodLabel(other.authKind, other.methodId))}</span></span>
              <span class="billing-pill sm ${ob.cls}">${esc(ob.short)}</span>
              <button type="button" class="btn xs btn-ghost" data-acct="activate" data-aid="${esc(other.id)}" ${busy ? 'disabled' : ''}>Use</button>
              <button type="button" class="icon-btn xs" data-acct="disconnect" data-aid="${esc(other.id)}" title="Remove saved account" aria-label="Remove saved account" ${busy ? 'disabled' : ''}>${icon('x')}</button>
            </div>`
          }).join('')}
        </div>
      ` : ''}

      <div class="acct-actions">
        <button type="button" class="btn xs" data-acct="test" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>${icon('refresh')}Test</button>
        <button type="button" class="btn xs btn-ghost" data-acct="add-another" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>${icon('plus', 'ti-xs')}Add account</button>
        <button type="button" class="btn xs btn-ghost" data-acct="reconnect" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>Reconnect</button>
        <span class="grow"></span>
        <button type="button" class="btn xs btn-ghost acct-disconnect-btn" data-acct="disconnect" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>Disconnect</button>
      </div>
    </div>`
}

/**
 * Open the unified, native Starsides Provider Authentication modal for `provider`.
 * Supports choosing auth methods, browser OAuth PKCE, Manual Authorization Code entry,
 * Official Device Flows, CLI subscription sign-in, and verified API keys.
 *
 * @param {object} provider
 * @param {{ initialMethodId?: string|null, mode?: 'connect'|'reconnect'|'switch', onConnected?: (p: object) => void }} [opts]
 */
export function openAuthFlowModal(provider, opts = {}) {
  let providerId = provider.id
  const mode = opts.mode || 'connect'

  let step = 'choose' // 'choose' | 'api-key' | 'device-setup' | 'session'
  let selectedMethod = null
  let session = provider.activeAuthSession || state.authFlows[providerId] || null
  let draftApiKey = ''
  let draftAccountLabel = ''
  let draftClientId = ''
  let draftCode = ''
  let manualFallbackOpen = false
  let busy = false
  let localError = ''
  let localHint = ''
  let countdownTimer = null
  let modal = null

  const box = el(`<div class="modal modal-auth"></div>`)

  function currentProvider() {
    return providerById(providerId) || provider
  }

  function methodsFor(p) {
    return Array.isArray(p.authMethods) ? p.authMethods : []
  }

  function isActiveStage(st) {
    return ['starting', 'awaiting-browser', 'awaiting-code', 'awaiting-device', 'exchanging', 'verifying'].includes(st)
  }

  function syncCountdown() {
    const expEl = box.querySelector('[data-auth-countdown]')
    if (!expEl || !session?.expiresAt) return
    const txt = fmtCountdown(session.expiresAt)
    expEl.textContent = txt === 'Expired' ? 'Expired' : `Expires in ${txt}`
    expEl.classList.toggle('is-expired', txt === 'Expired')
  }

  function startTimer() {
    if (countdownTimer) return
    countdownTimer = setInterval(syncCountdown, 1000)
  }

  function stopTimer() {
    if (countdownTimer) {
      clearInterval(countdownTimer)
      countdownTimer = null
    }
  }

  async function launchMethod(m) {
    const p = currentProvider()
    if (!m) return
    if (!m.available) {
      localError = m.unavailableReason || 'This authentication method is currently unavailable.'
      render()
      return
    }

    // Companion CLI subscription bridge (e.g. Google Gemini -> Google Antigravity CLI,
    // Anthropic API -> Claude Code CLI, OpenAI API -> Codex CLI).
    if (m.redirectProviderId) {
      let target = providerById(m.redirectProviderId)
      if (!target) {
        toast(`Companion provider '${m.redirectProviderId}' is not configured yet.`, 'warn')
        return
      }
      providerId = target.id
      selectedMethod = null
      session = null
      localError = ''
      localHint = ''
      const targetMethods = methodsFor(target)
      const primary = targetMethods.find((x) => x.recommended && x.available) || targetMethods.find((x) => x.available)
      if (primary) {
        await launchMethod(primary)
      } else {
        step = 'choose'
        render()
      }
      return
    }

    selectedMethod = m
    localError = ''
    localHint = ''

    if (m.kind === 'api-key') {
      step = 'api-key'
      draftApiKey = ''
      draftAccountLabel = ''
      render()
      requestAnimationFrame(() => box.querySelector('[data-auth-apikey]')?.focus({ preventScroll: true }))
      return
    }

    if (m.requiresClientId) {
      step = 'device-setup'
      draftClientId = ''
      draftAccountLabel = ''
      render()
      requestAnimationFrame(() => box.querySelector('[data-auth-clientid]')?.focus({ preventScroll: true }))
      return
    }

    if (m.kind === 'none') {
      busy = true
      render()
      try {
        const res = await api.testProvider(p.id)
        busy = false
        if (res?.ok) {
          toast(`${p.name} verified${res.models?.length ? ` · ${res.models.length} models` : ''}`, 'ok')
          opts.onConnected?.(currentProvider())
          modal?.close()
        } else {
          localError = res?.detail || 'Could not reach local endpoint.'
          render()
        }
      } catch (err) {
        busy = false
        localError = err.message
        render()
      }
      return
    }

    await startServerFlow(m.id, {})
  }

  async function startServerFlow(methodId, extraBody = {}) {
    const p = currentProvider()
    busy = true
    localError = ''
    localHint = ''
    manualFallbackOpen = methodId === 'manual-code' || methodId === 'cli-manual-code'
    draftCode = ''
    step = 'session'
    render()
    try {
      const res = await api.startProviderAuth(p.id, {
        methodId,
        switchAccount: mode === 'switch',
        ...extraBody,
      })
      session = res
      busy = false
      if (res?.stage === 'awaiting-code') manualFallbackOpen = true
      if (res?.stage === 'completed') {
        toast(`Connected to ${p.name}`, 'ok')
        opts.onConnected?.(currentProvider())
      }
      render()
      if (res?.stage === 'awaiting-code') {
        requestAnimationFrame(() => box.querySelector('[data-auth-code]')?.focus({ preventScroll: true }))
      }
    } catch (err) {
      busy = false
      localError = err.message || 'Could not start authentication'
      localHint = 'Check your internet connection and retry, or pick another authentication method.'
      render()
    }
  }

  async function submitApiKey() {
    if (busy) return
    const key = draftApiKey.trim()
    if (!key) {
      localError = 'Please enter your API key or access token.'
      render()
      box.querySelector('[data-auth-apikey]')?.focus()
      return
    }
    busy = true
    localError = ''
    localHint = ''
    render()
    try {
      const res = await api.startProviderAuth(providerId, {
        methodId: 'api-key',
        apiKey: key,
        accountLabel: draftAccountLabel.trim() || null,
        switchAccount: mode === 'switch',
      })
      busy = false
      if (res?.stage === 'completed') {
        session = res
        step = 'session'
        toast(`Verified and connected ${currentProvider().name}`, 'ok')
        opts.onConnected?.(currentProvider())
        render()
      } else {
        localError = res?.error || 'Could not verify this key.'
        localHint = res?.recoveryHint || 'Check the key and try again.'
        render()
      }
    } catch (err) {
      busy = false
      localError = err.message || 'Could not verify API key'
      render()
    }
  }

  async function submitManualCode() {
    if (busy || !session?.sessionId) return
    const code = draftCode.trim()
    if (!code) {
      localError = 'Paste the authorization code first.'
      render()
      box.querySelector('[data-auth-code]')?.focus()
      return
    }
    busy = true
    localError = ''
    localHint = ''
    render()
    try {
      const res = await api.completeProviderAuth(providerId, session.sessionId, code)
      session = res
      busy = false
      if (res?.stage === 'completed') {
        toast(`Connected to ${currentProvider().name}`, 'ok')
        opts.onConnected?.(currentProvider())
      }
      render()
    } catch (err) {
      busy = false
      localError = err.message || 'Authorization code could not be verified'
      localHint = 'Verify you copied the full code, or click Restart for a fresh authorization link.'
      render()
    }
  }

  async function cancelActiveSession({ closeAfter = false } = {}) {
    const sid = session?.sessionId || null
    if (sid && isActiveStage(session?.stage)) {
      try { await api.cancelProviderAuth(providerId, sid) } catch { /* ignore */ }
    }
    session = null
    if (closeAfter) {
      modal?.close()
    } else {
      step = 'choose'
      localError = ''
      localHint = ''
      render()
    }
  }

  async function pasteInto(selector, setter) {
    try {
      const text = await navigator.clipboard.readText()
      if (!text || !text.trim()) {
        toast('Clipboard is empty', 'info')
        return
      }
      setter(text.trim())
      const inp = box.querySelector(selector)
      if (inp) {
        inp.value = text.trim()
        inp.focus()
      }
    } catch {
      toast('Clipboard access blocked — press Ctrl+V to paste', 'info')
      box.querySelector(selector)?.focus()
    }
  }

  function renderChoose(p) {
    const methods = methodsFor(p)
    const heading = mode === 'switch'
      ? `Switch ${p.name} account`
      : mode === 'reconnect'
        ? `Reconnect ${p.name}`
        : `Connect ${p.name}`
    const sub = mode === 'switch'
      ? 'Sign in with a different account or add another profile.'
      : 'Choose how you want to authenticate. Star Code keeps subscription and API billing strictly separate.'

    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">${esc(heading)}</h2>
            <p class="auth-sub">${esc(sub)}</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="Close">${icon('x')}</button>
      </div>
      <div class="auth-body">
        <div class="auth-methods" role="list">
          ${methods.map((m) => {
            const bill = billingMeta(m.billingSource)
            const disabledCls = m.available ? '' : ' is-disabled'
            const recCls = m.recommended && m.available ? ' is-recommended' : ''
            return `<button type="button" class="auth-method-card${recCls}${disabledCls}" data-pick-method="${esc(m.id)}" ${busy ? 'disabled' : ''}>
              <div class="auth-method-top">
                <span class="auth-method-title">${esc(m.label)}</span>
                ${m.recommended && m.available ? `<span class="badge ok">Recommended</span>` : ''}
                <span class="billing-pill sm ${bill.cls}">${esc(bill.short)}</span>
              </div>
              <div class="auth-method-desc">${esc(m.description)}</div>
              ${!m.available && m.unavailableReason ? `<div class="auth-method-unavail">${icon('info-circle', 'ti-xs')}<span>${esc(m.unavailableReason)}</span></div>` : ''}
            </button>`
          }).join('')}
        </div>

        ${p.authLimitation ? `
          <div class="auth-policy-note">
            ${icon('info-circle', 'ti-sm')}
            <span>${esc(p.authLimitation)}</span>
          </div>
        ` : ''}

        ${localError ? `<div class="auth-alert bad" role="alert">${icon('alert-triangle', 'ti-sm')}<span>${esc(localError)}</span></div>` : ''}
      </div>
      <div class="auth-foot">
        <span class="auth-vault-note">${icon('lock', 'ti-xs')}Credentials are stored in your OS credential vault</span>
        <button type="button" class="btn sm btn-ghost" data-auth-close>Cancel</button>
      </div>`
  }

  function renderApiKeyForm(p) {
    const cat = catalogEntryFor(p)
    const bill = billingMeta(selectedMethod?.billingSource || p.billingSource)
    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          <button type="button" class="icon-btn sm" data-auth-back title="Back to methods" aria-label="Back">${icon('arrow-left')}</button>
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">${esc(selectedMethod?.label || `Connect ${p.name}`)}</h2>
            <p class="auth-sub"><span class="billing-pill sm ${bill.cls}">${esc(bill.label)}</span> · Verified live before saving</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="Close">${icon('x')}</button>
      </div>
      <form class="auth-body" data-auth-apikey-form autocomplete="off">
        <div class="field">
          <div class="cat-label-row">
            <label for="auth-apikey-inp">API key or access token</label>
            ${cat?.keyUrl ? `<a class="cat-key-link" href="${esc(cat.keyUrl)}" target="_blank" rel="noopener noreferrer">Open key page ${icon('world', 'ti-xs')}</a>` : ''}
          </div>
          <div class="auth-input-row">
            <input id="auth-apikey-inp" class="input mono grow" type="password" data-auth-apikey value="${esc(draftApiKey)}" placeholder="${esc(cat?.keyPlaceholder || 'sk-…')}" autocomplete="new-password" spellcheck="false" />
            <button type="button" class="btn sm btn-ghost" data-paste-apikey title="Paste from clipboard">${icon('copy')}Paste</button>
          </div>
        </div>

        <div class="field">
          <label for="auth-label-inp">Account label <span class="muted">(optional)</span></label>
          <input id="auth-label-inp" class="input" data-auth-label value="${esc(draftAccountLabel)}" placeholder="e.g. Personal, Work, Team" spellcheck="false" />
        </div>

        ${localError ? `<div class="auth-alert bad" role="alert">
          ${icon('alert-triangle', 'ti-sm')}
          <div class="grow">
            <div>${esc(localError)}</div>
            ${localHint ? `<div class="auth-alert-hint">${esc(localHint)}</div>` : ''}
          </div>
        </div>` : ''}

        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-back ${busy ? 'disabled' : ''}>Back</button>
          <span class="grow"></span>
          <button type="submit" class="btn sm btn-light" ${busy ? 'disabled' : ''}>
            ${busy ? 'Verifying connection…' : 'Verify & Connect'}
          </button>
        </div>
      </form>`
  }

  function renderDeviceSetup(p) {
    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          <button type="button" class="icon-btn sm" data-auth-back title="Back" aria-label="Back">${icon('arrow-left')}</button>
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">GitHub OAuth Device Flow</h2>
            <p class="auth-sub">Official RFC 8628 device authorization using your GitHub OAuth App.</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="Close">${icon('x')}</button>
      </div>
      <form class="auth-body" data-auth-device-form autocomplete="off">
        <p class="auth-instructions">Enter your GitHub OAuth App Client ID (with <strong>Device Flow</strong> enabled in GitHub Developer Settings). Star Code will request a one-time device code and verify your GitHub profile automatically.</p>
        <div class="field">
          <label for="auth-cid-inp">GitHub OAuth App Client ID</label>
          <input id="auth-cid-inp" class="input mono" data-auth-clientid value="${esc(draftClientId)}" placeholder="Ov23li…" spellcheck="false" />
        </div>
        ${localError ? `<div class="auth-alert bad" role="alert">${icon('alert-triangle', 'ti-sm')}<span>${esc(localError)}</span></div>` : ''}
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-back ${busy ? 'disabled' : ''}>Back</button>
          <span class="grow"></span>
          <button type="submit" class="btn sm btn-light" ${busy ? 'disabled' : ''}>${busy ? 'Requesting code…' : 'Get Device Code'}</button>
        </div>
      </form>`
  }

  function renderSession(p) {
    const s = session
    const stage = s?.stage || (busy ? 'starting' : 'error')
    const url = s?.verificationUri || s?.authUrl || ''
    const showCountdown = s?.expiresAt && isActiveStage(stage)
    const errMsg = localError || s?.error || ''
    const hintMsg = localHint || s?.recoveryHint || ''

    let content = ''

    if (stage === 'starting' || stage === 'exchanging' || stage === 'verifying') {
      content = `
        <div class="auth-stage-center">
          <div class="auth-spinner" aria-hidden="true"></div>
          <div class="auth-stage-title">${esc(s?.title || (busy ? 'Connecting…' : 'Verifying account…'))}</div>
          <p class="auth-stage-sub">${esc(s?.instructions || 'Checking credentials and available models with the provider.')}</p>
        </div>`
    } else if (stage === 'completed') {
      const acct = s?.account
      const bill = billingMeta(acct?.billingSource || p.billingSource)
      const who = acct?.displayName || acct?.email || (acct?.username ? `@${acct.username}` : p.name)
      const count = (p.models || []).length
      content = `
        <div class="auth-stage-center is-done">
          <div class="auth-done-orb">${icon('circle-check')}</div>
          <div class="auth-stage-title">${esc(s?.title || `Connected to ${p.name}`)}</div>
          <p class="auth-stage-sub">${esc(s?.instructions || 'Your account is verified and ready to use.')}</p>
          <div class="auth-verified-pill">
            <span>${maskEmailsHtml(cleanAccountText(who))}</span>
            ${acct?.planLabel && !String(who).toLowerCase().includes(acct.planLabel.toLowerCase()) ? `<span class="dot-sep"></span><span>${esc(acct.planLabel)}</span>` : ''}
            <span class="billing-pill sm ${bill.cls}">${esc(bill.label)}</span>
          </div>
          ${count ? `<div class="auth-stage-meta">${count} model${count === 1 ? '' : 's'} ready in the model selector</div>` : ''}
        </div>
        <div class="auth-actions-row">
          <span class="grow"></span>
          <button type="button" class="btn sm btn-light" data-auth-close>Done</button>
        </div>`
    } else if (stage === 'awaiting-device') {
      content = `
        <p class="auth-instructions">${esc(s.instructions)}</p>
        <div class="auth-device-box">
          <div class="auth-device-k">One-time verification code</div>
          <div class="auth-device-code-row">
            <code class="auth-device-code">${esc(s.userCode || 'Waiting for code…')}</code>
            ${s.userCode ? `<button type="button" class="btn sm btn-light" data-copy-code>${icon('copy')}Copy code</button>` : ''}
          </div>
          ${url ? `<div class="auth-device-url truncate" title="${esc(url)}">${esc(url)}</div>` : ''}
        </div>
        <div class="auth-link-actions">
          ${url ? `<a class="btn sm btn-light" href="${esc(url)}" target="_blank" rel="noopener noreferrer">${icon('world')}Open Verification Page</a>` : ''}
          ${url ? `<button type="button" class="btn sm btn-ghost" data-copy-url>${icon('copy')}Copy Authorization Link</button>` : ''}
        </div>
        <div class="auth-live-row">
          <span class="auth-pulse-dot" aria-hidden="true"></span>
          <span class="grow">Waiting for browser approval…</span>
          ${showCountdown ? `<span class="auth-countdown num" data-auth-countdown>${esc(fmtCountdown(s.expiresAt))}</span>` : ''}
        </div>
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-restart ${busy ? 'disabled' : ''}>${icon('refresh')}Restart</button>
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-auth-cancel>Cancel</button>
        </div>`
    } else if (stage === 'awaiting-code' || (stage === 'awaiting-browser' && manualFallbackOpen)) {
      content = `
        <p class="auth-instructions">${esc(s.instructions)}</p>
        <div class="auth-link-actions">
          ${url ? `<a class="btn sm btn-light" href="${esc(url)}" target="_blank" rel="noopener noreferrer">${icon('world')}Open Authentication Page</a>` : `<button type="button" class="btn sm btn-light" disabled>Preparing authorization link…</button>`}
          ${url ? `<button type="button" class="btn sm btn-ghost" data-copy-url>${icon('copy')}Copy Authorization Link</button>` : ''}
        </div>
        <form class="auth-code-form" data-auth-code-form autocomplete="off">
          <div class="field">
            <div class="cat-label-row">
              <label for="auth-code-inp">Authorization code</label>
              ${showCountdown ? `<span class="auth-countdown num" data-auth-countdown>Expires in ${esc(fmtCountdown(s.expiresAt))}</span>` : ''}
            </div>
            <div class="auth-input-row">
              <input id="auth-code-inp" class="input mono grow" data-auth-code value="${esc(draftCode)}" placeholder="Paste authorization code or callback URL…" autocomplete="off" spellcheck="false" />
              <button type="button" class="btn sm btn-ghost" data-paste-code title="Paste from clipboard">${icon('copy')}Paste</button>
            </div>
          </div>
          ${errMsg ? `<div class="auth-alert bad" role="alert">
            ${icon('alert-triangle', 'ti-sm')}
            <div class="grow"><div>${esc(errMsg)}</div>${hintMsg ? `<div class="auth-alert-hint">${esc(hintMsg)}</div>` : ''}</div>
          </div>` : ''}
          <div class="auth-actions-row">
            <button type="button" class="btn sm btn-ghost" data-auth-restart ${busy ? 'disabled' : ''}>${icon('refresh')}Restart</button>
            <button type="button" class="btn sm btn-ghost" data-auth-cancel ${busy ? 'disabled' : ''}>Cancel</button>
            <span class="grow"></span>
            <button type="submit" class="btn sm btn-light" ${busy ? 'disabled' : ''}>${busy ? 'Verifying…' : 'Complete Authentication'}</button>
          </div>
        </form>`
    } else if (stage === 'awaiting-browser') {
      content = `
        <div class="auth-stage-center">
          <div class="auth-spinner" aria-hidden="true"></div>
          <div class="auth-stage-title">${esc(s.title)}</div>
          <p class="auth-stage-sub">${esc(s.instructions)}</p>
        </div>
        <div class="auth-link-actions">
          ${url ? `<a class="btn sm btn-light" href="${esc(url)}" target="_blank" rel="noopener noreferrer">${icon('world')}Open Authentication Page</a>` : ''}
          ${url ? `<button type="button" class="btn sm btn-ghost" data-copy-url>${icon('copy')}Copy Authorization Link</button>` : ''}
          <button type="button" class="btn sm btn-ghost" data-auth-recheck ${busy ? 'disabled' : ''}>${icon('refresh')}Check status</button>
        </div>
        <div class="auth-live-row">
          <span class="auth-pulse-dot" aria-hidden="true"></span>
          <span class="grow">Listening for automatic authorization completion…</span>
          ${showCountdown ? `<span class="auth-countdown num" data-auth-countdown>Expires in ${esc(fmtCountdown(s.expiresAt))}</span>` : ''}
        </div>
        ${s.acceptsManualCode ? `
          <div class="auth-fallback-bar">
            <button type="button" class="btn xs btn-ghost" data-open-manual-fallback>Browser redirect didn't work? Enter authorization code manually</button>
          </div>
        ` : ''}
        ${errMsg ? `<div class="auth-alert bad" role="alert">${icon('alert-triangle', 'ti-sm')}<span>${esc(errMsg)}</span></div>` : ''}
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-restart>Restart</button>
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-auth-cancel>Cancel</button>
        </div>`
    } else {
      // Expired | Denied | Cancelled | Error
      const label = stage === 'expired'
        ? 'Authorization expired'
        : stage === 'denied'
          ? 'Authorization declined'
          : stage === 'cancelled'
            ? 'Authorization cancelled'
            : 'Authentication failed'
      content = `
        <div class="auth-alert bad" role="alert">
          ${icon('alert-triangle', 'ti-sm')}
          <div class="grow">
            <div class="auth-alert-title">${esc(label)}</div>
            <div>${esc(errMsg || 'Sign-in could not be completed.')}</div>
            ${hintMsg ? `<div class="auth-alert-hint">${esc(hintMsg)}</div>` : ''}
          </div>
        </div>
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-back>Choose another method</button>
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-auth-close>Close</button>
          <button type="button" class="btn sm btn-light" data-auth-restart>${icon('refresh')}Try again</button>
        </div>`
    }

    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          ${stage !== 'completed' ? `<button type="button" class="icon-btn sm" data-auth-back title="Choose another method" aria-label="Back">${icon('arrow-left')}</button>` : ''}
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">${esc(p.name)}</h2>
            <p class="auth-sub">${esc(authMethodLabel(s?.kind || selectedMethod?.kind, s?.methodId || selectedMethod?.id))}</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="Close">${icon('x')}</button>
      </div>
      <div class="auth-body">${content}</div>`
  }

  function render() {
    const p = currentProvider()
    if (step === 'api-key') box.innerHTML = renderApiKeyForm(p)
    else if (step === 'device-setup') box.innerHTML = renderDeviceSetup(p)
    else if (step === 'session') box.innerHTML = renderSession(p)
    else box.innerHTML = renderChoose(p)

    if (step === 'session' && session?.expiresAt && isActiveStage(session?.stage)) startTimer()
    else stopTimer()
    syncCountdown()
  }

  box.addEventListener('input', (e) => {
    if (e.target.matches('[data-auth-apikey]')) draftApiKey = e.target.value
    else if (e.target.matches('[data-auth-label]')) draftAccountLabel = e.target.value
    else if (e.target.matches('[data-auth-clientid]')) draftClientId = e.target.value
    else if (e.target.matches('[data-auth-code]')) draftCode = e.target.value
  })

  box.addEventListener('submit', (e) => {
    e.preventDefault()
    if (e.target.matches('[data-auth-apikey-form]')) submitApiKey()
    else if (e.target.matches('[data-auth-code-form]')) submitManualCode()
    else if (e.target.matches('[data-auth-device-form]')) {
      const cid = draftClientId.trim()
      if (!cid) { localError = 'Enter your GitHub OAuth App Client ID first.'; render(); return }
      startServerFlow('device-code', { clientId: cid })
    }
  })

  box.addEventListener('click', async (e) => {
    if (handleEmailBlurClick(e)) return
    if (e.target.closest('[data-auth-close]')) {
      modal?.close()
      return
    }
    if (e.target.closest('[data-auth-back]')) {
      await cancelActiveSession({ closeAfter: false })
      return
    }
    if (e.target.closest('[data-auth-cancel]')) {
      await cancelActiveSession({ closeAfter: false })
      return
    }
    if (e.target.closest('[data-auth-restart]')) {
      const mid = session?.methodId || selectedMethod?.id
      if (mid) await startServerFlow(mid, draftClientId ? { clientId: draftClientId } : {})
      else { step = 'choose'; render() }
      return
    }
    if (e.target.closest('[data-open-manual-fallback]')) {
      manualFallbackOpen = true
      render()
      requestAnimationFrame(() => box.querySelector('[data-auth-code]')?.focus({ preventScroll: true }))
      return
    }
    if (e.target.closest('[data-copy-url]')) {
      const u = session?.verificationUri || session?.authUrl
      if (u && await copyText(u)) toast('Authorization link copied', 'ok')
      return
    }
    if (e.target.closest('[data-copy-code]')) {
      if (session?.userCode && await copyText(session.userCode)) toast('Device code copied', 'ok')
      return
    }
    if (e.target.closest('[data-paste-code]')) {
      await pasteInto('[data-auth-code]', (v) => { draftCode = v })
      return
    }
    if (e.target.closest('[data-paste-apikey]')) {
      await pasteInto('[data-auth-apikey]', (v) => { draftApiKey = v })
      return
    }
    if (e.target.closest('[data-auth-recheck]')) {
      try {
        const res = await api.refreshProviderAuth(providerId)
        if (res?.state === 'signed-in') {
          toast(`Connected to ${currentProvider().name}`, 'ok')
          opts.onConnected?.(currentProvider())
          modal?.close()
        } else {
          toast('Still waiting for sign-in to complete in your browser', 'info')
        }
      } catch (err) {
        toast(err.message, 'error')
      }
      return
    }
    const pick = e.target.closest('[data-pick-method]')
    if (pick) {
      const p = currentProvider()
      const m = methodsFor(p).find((x) => x.id === pick.dataset.pickMethod)
      if (m) await launchMethod(m)
    }
  })

  const offFlow = on('authFlow', (ev) => {
    if (!ev || ev.providerId !== providerId) return
    session = ev
    step = 'session'
    localError = ''
    localHint = ''
    if (ev.stage === 'completed') {
      toast(`Connected to ${currentProvider().name}`, 'ok')
      opts.onConnected?.(currentProvider())
    }
    render()
  })

  const offProvs = on('providers', () => {
    if (step === 'session' && session?.stage === 'completed') render()
  })

  // If there's already an active session for this provider, resume viewing it immediately!
  if (session && isActiveStage(session.stage) && !opts.initialMethodId) {
    step = 'session'
    render()
  } else if (opts.initialMethodId) {
    const m = methodsFor(currentProvider()).find((x) => x.id === opts.initialMethodId)
    if (m) launchMethod(m)
    else render()
  } else {
    render()
  }

  modal = openModal(box, {
    label: `Connect ${provider.name}`,
    onClose: () => {
      stopTimer()
      offFlow()
      offProvs()
    },
  })

  return modal
}
