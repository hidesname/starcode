// src/components/authFlowModal.js — Starsides-native Provider Authentication &
// Account Connection dialog supporting OAuth 2.0 PKCE, Official Device Flows,
// Manual Authorization Code entry, Official CLI subscription sign-in, and
// verified API keys, plus shared Billing Badge & Connected Account Card helpers.

import { state, on, emit, providerById } from '../../core/store.js'
import { api } from '../../core/api.js'
import { icon, esc, el, copyText, toast } from '../../core/util.js'
import {
  t, tp, bidi, fmtReset, fmtDuration, fmtRelTime, fmtNumber, fmtPercent,
} from '../../core/i18n.js'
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
    node.setAttribute('title', revealed ? t('auth.email.blur') : t('auth.email.reveal'))
  })
}

export function emailBlurHtml(email) {
  const clean = String(email || '').trim()
  if (!clean) return ''
  const revealed = isEmailRevealed(clean)
  return `<button type="button" class="email-blur${revealed ? ' is-revealed' : ''}" dir="ltr" data-email-toggle="${esc(clean)}" aria-pressed="${revealed}" title="${esc(revealed ? t('auth.email.blur') : t('auth.email.reveal'))}"><span class="email-blur-text" dir="ltr">${esc(clean)}</span></button>`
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
      el.setAttribute('title', revealed ? t('auth.email.blur') : t('auth.email.reveal'))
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
      return { label: t('auth.billing.subscription.label'), short: t('auth.billing.subscription.short'), cls: 'sub', desc: t('auth.billing.subscription.desc') }
    case 'free-or-included':
      return { label: t('auth.billing.included.label'), short: t('auth.billing.included.short'), cls: 'inc', desc: t('auth.billing.included.desc') }
    case 'local':
      return { label: t('auth.billing.local.label'), short: t('auth.billing.local.short'), cls: 'loc', desc: t('auth.billing.local.desc') }
    case 'api-key':
      return { label: t('auth.billing.apiKey.label'), short: t('auth.billing.apiKey.short'), cls: 'api', desc: t('auth.billing.apiKey.desc') }
    default:
      return { label: t('auth.billing.external.label'), short: t('auth.billing.external.short'), cls: 'unk', desc: t('auth.billing.external.desc') }
  }
}

export function authMethodLabel(kind, methodId = '') {
  if (methodId === 'cli-console') return t('auth.method.cliConsole')
  switch (kind) {
    case 'oauth-pkce': return t('auth.method.oauthPkce')
    case 'manual-code': return t('auth.method.manualCode')
    case 'device-code': return t('auth.method.deviceCode')
    case 'cli-oauth': return t('auth.method.cliOauth')
    case 'cli-device-code': return t('auth.method.cliDeviceCode')
    case 'cli-manual-code': return t('auth.method.cliManualCode')
    case 'api-key': return t('auth.method.apiKey')
    case 'none': return t('auth.method.none')
    default: return t('auth.status.connected')
  }
}

function formatExpiry(iso) {
  if (!iso) return { expired: false, text: '' }
  const ms = Date.parse(iso) - Date.now()
  if (!Number.isFinite(ms)) return { expired: false, text: '' }
  if (ms <= 0) return { expired: true, text: t('auth.status.expired') }
  return {
    expired: false,
    text: t('auth.session.expiresIn', { time: fmtDuration(Math.max(1000, ms)) }),
  }
}

export function accountStatusMeta(acct) {
  if (!acct) return { label: t('auth.status.notConnected'), cls: 'warn' }
  if (acct.status === 'expired') return { label: t('auth.status.expired'), cls: 'danger' }
  if (acct.status === 'pending') return { label: t('auth.status.signingIn'), cls: 'info' }
  if (acct.status === 'signed-out') return { label: t('auth.status.disconnected'), cls: 'warn' }
  if (acct.expiresAt) {
    const ms = Date.parse(acct.expiresAt) - Date.now()
    if (Number.isFinite(ms) && ms <= 0) return { label: t('auth.status.expired'), cls: 'danger' }
    if (Number.isFinite(ms) && ms < 3600 * 1000 * 24) return { label: t('auth.status.expiringSoon'), cls: 'warn' }
  }
  return { label: t('auth.status.connected'), cls: 'ok' }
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
  const resetTs = active.quotaResetAt ? Date.parse(active.quotaResetAt) : NaN
  const hasReset = Number.isFinite(resetTs)
  const expTs = active.expiresAt ? Date.parse(active.expiresAt) : NaN
  const hasExp = Number.isFinite(expTs)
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
  else if (active.username) identParts.push(`<span class="acct-handle" dir="ltr">@${esc(active.username)}</span>`)
  if (!identParts.length) identParts.push(`<span class="acct-plan-label">${esc(cleanName || p.name)}</span>`)

  const facts = [
    { k: t('auth.card.auth'), v: esc(methodText) },
    { k: t('auth.card.billing'), v: esc(cleanPlan || bill.label) },
    { k: t('auth.card.models'), v: modelsCount ? esc(tp('auth.card.modelsReady', modelsCount)) : esc(t('auth.card.verifiedOnTest')) },
  ]
  if (active.quotaSummary) {
    facts.push({ k: t('auth.card.usage'), v: esc(active.quotaSummary) })
  } else if (p.quotaPercent != null) {
    facts.push({ k: t('auth.card.quota'), v: esc(t('auth.card.quotaLeft', { percent: fmtPercent(Number(p.quotaPercent) / 100) })) })
  }
  if (hasReset) {
    facts.push({ k: t('auth.card.resets'), v: esc(fmtReset(active.quotaResetAt)) })
  } else if (hasExp) {
    const expRemainingMs = expTs - Date.now()
    facts.push({
      k: t('auth.card.session'),
      v: expRemainingMs <= 0
        ? esc(t('auth.status.expired'))
        : esc(t('auth.card.sessionValid', { remaining: fmtDuration(Math.max(1000, expRemainingMs)) })),
    })
  } else if (active.verifiedAt) {
    facts.push({ k: t('auth.card.verified'), v: esc(fmtRelTime(active.verifiedAt, { short: true }) || t('time.justNow')) })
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
          <div class="acct-switch-head">${esc(t('auth.card.savedAccounts', { count: fmtNumber(accounts.length) }))}</div>
          ${extraAccounts.map((other) => {
            const label = cleanAccountText(other.displayName) || other.email || (other.username ? `@${other.username}` : t('auth.card.savedAccountFallback'))
            const ob = billingMeta(other.billingSource)
            return `<div class="acct-switch-row" data-other-aid="${esc(other.id)}">
              <span class="acct-switch-label grow min-w-0">${maskEmailsHtml(label)} <span class="muted">· ${esc(authMethodLabel(other.authKind, other.methodId))}</span></span>
              <span class="billing-pill sm ${ob.cls}">${esc(ob.short)}</span>
              <button type="button" class="btn xs btn-ghost" data-acct="activate" data-aid="${esc(other.id)}" ${busy ? 'disabled' : ''}>${esc(t('auth.card.use'))}</button>
              <button type="button" class="icon-btn xs" data-acct="disconnect" data-aid="${esc(other.id)}" title="${esc(t('auth.card.removeSaved'))}" aria-label="${esc(t('auth.card.removeSaved'))}" ${busy ? 'disabled' : ''}>${icon('x')}</button>
            </div>`
          }).join('')}
        </div>
      ` : ''}

      <div class="acct-actions">
        <button type="button" class="btn xs" data-acct="test" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>${icon('refresh')}${esc(t('auth.card.test'))}</button>
        <button type="button" class="btn xs btn-ghost" data-acct="add-another" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>${icon('plus', 'ti-xs')}${esc(t('settings.providers.catalog.addNewAccount'))}</button>
        <button type="button" class="btn xs btn-ghost" data-acct="reconnect" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>${esc(t('auth.card.reconnect'))}</button>
        <span class="grow"></span>
        <button type="button" class="btn xs btn-ghost acct-disconnect-btn" data-acct="disconnect" data-aid="${esc(active.id)}" ${busy ? 'disabled' : ''}>${esc(t('auth.card.disconnect'))}</button>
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
    const { expired, text } = formatExpiry(session.expiresAt)
    expEl.textContent = text
    expEl.classList.toggle('is-expired', expired)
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
      localError = m.unavailableReason || t('auth.error.methodUnavailable')
      render()
      return
    }

    // Companion CLI subscription bridge (e.g. Google Gemini -> Google Antigravity CLI,
    // Anthropic API -> Claude Code CLI, OpenAI API -> Codex CLI).
    if (m.redirectProviderId) {
      let target = providerById(m.redirectProviderId)
      if (!target) {
        const entry = OFFICIAL_PROVIDERS.find((x) => x.slug === m.redirectProviderId)
        if (entry) {
          busy = true
          render()
          try {
            target = await api.upsertProvider({
              id: entry.slug,
              name: entry.name,
              kind: entry.kind,
              enabled: true,
              baseUrl: entry.baseUrl || null,
              apiKey: null,
              command: entry.command || null,
              args: entry.args || [],
              models: entry.models || [],
            })
            state.providers = await api.providers()
            emit('providers')
            target = providerById(target.id) || target
          } catch (err) {
            localError = err.message || String(err)
            busy = false
            render()
            return
          }
          busy = false
        }
      }
      if (!target) {
        toast(t('auth.toast.companionMissing', { id: bidi(m.redirectProviderId) }), 'warn')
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
          toast(
            res.models?.length
              ? tp('auth.toast.verifiedModels', res.models.length, { name: bidi(p.name) })
              : t('auth.toast.verified', { name: bidi(p.name) }),
            'ok',
          )
          opts.onConnected?.(currentProvider())
          modal?.close()
        } else {
          localError = res?.detail || t('auth.error.localUnreachable')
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
        toast(t('auth.toast.connected', { name: bidi(p.name) }), 'ok')
        opts.onConnected?.(currentProvider())
      }
      render()
      if (res?.stage === 'awaiting-code') {
        requestAnimationFrame(() => box.querySelector('[data-auth-code]')?.focus({ preventScroll: true }))
      }
    } catch (err) {
      busy = false
      localError = err.message || t('auth.error.startFailed')
      localHint = t('auth.hint.startFailed')
      render()
    }
  }

  async function submitApiKey() {
    if (busy) return
    const key = draftApiKey.trim()
    if (!key) {
      localError = t('auth.error.apiKeyRequired')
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
        toast(t('auth.toast.verifiedConnected', { name: bidi(currentProvider().name) }), 'ok')
        opts.onConnected?.(currentProvider())
        render()
      } else {
        localError = res?.error || t('auth.error.keyInvalid')
        localHint = res?.recoveryHint || t('auth.hint.keyInvalid')
        render()
      }
    } catch (err) {
      busy = false
      localError = err.message || t('auth.error.apiKeyVerifyFailed')
      render()
    }
  }

  async function submitManualCode() {
    if (busy || !session?.sessionId) return
    const code = draftCode.trim()
    if (!code) {
      localError = t('auth.error.codeRequired')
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
        toast(t('auth.toast.connected', { name: bidi(currentProvider().name) }), 'ok')
        opts.onConnected?.(currentProvider())
      }
      render()
    } catch (err) {
      busy = false
      localError = err.message || t('auth.error.codeInvalid')
      localHint = t('auth.hint.codeInvalid')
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
        toast(t('auth.toast.clipboardEmpty'), 'info')
        return
      }
      setter(text.trim())
      const inp = box.querySelector(selector)
      if (inp) {
        inp.value = text.trim()
        inp.focus()
      }
    } catch {
      toast(t('auth.toast.clipboardBlocked'), 'info')
      box.querySelector(selector)?.focus()
    }
  }

  function renderChoose(p) {
    const methods = methodsFor(p)
    const heading = mode === 'switch'
      ? t('auth.choose.titleSwitch', { name: p.name })
      : mode === 'reconnect'
        ? t('auth.choose.titleReconnect', { name: p.name })
        : t('auth.choose.titleConnect', { name: p.name })
    const sub = mode === 'switch'
      ? t('auth.choose.subSwitch')
      : t('auth.choose.subConnect')

    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">${esc(heading)}</h2>
            <p class="auth-sub">${esc(sub)}</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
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
                ${m.recommended && m.available ? `<span class="badge ok">${esc(t('auth.choose.recommended'))}</span>` : ''}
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
        <span class="auth-vault-note">${icon('lock', 'ti-xs')}${esc(t('auth.choose.vaultNote'))}</span>
        <button type="button" class="btn sm btn-ghost" data-auth-close>${esc(t('common.cancel'))}</button>
      </div>`
  }

  function renderApiKeyForm(p) {
    const cat = catalogEntryFor(p)
    const bill = billingMeta(selectedMethod?.billingSource || p.billingSource)
    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          <button type="button" class="icon-btn sm" data-auth-back title="${esc(t('auth.apiKey.backToMethods'))}" aria-label="${esc(t('common.back'))}">${icon('arrow-left')}</button>
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">${esc(selectedMethod?.label || t('auth.choose.titleConnect', { name: p.name }))}</h2>
            <p class="auth-sub"><span class="billing-pill sm ${bill.cls}">${esc(bill.label)}</span> · ${esc(t('auth.apiKey.verifiedLive'))}</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
      </div>
      <form class="auth-body" data-auth-apikey-form autocomplete="off">
        <div class="field">
          <div class="cat-label-row">
            <label for="auth-apikey-inp">${esc(t('auth.apiKey.label'))}</label>
            ${cat?.keyUrl ? `<a class="cat-key-link" href="${esc(cat.keyUrl)}" target="_blank" rel="noopener noreferrer">${esc(t('auth.apiKey.openKeyPage'))} ${icon('world', 'ti-xs')}</a>` : ''}
          </div>
          <div class="auth-input-row">
            <input id="auth-apikey-inp" class="input mono grow" dir="ltr" type="password" data-auth-apikey value="${esc(draftApiKey)}" placeholder="${esc(cat?.keyPlaceholder || 'sk-…')}" autocomplete="new-password" spellcheck="false" />
            <button type="button" class="btn sm btn-ghost" data-paste-apikey title="${esc(t('auth.apiKey.pasteTitle'))}">${icon('copy')}${esc(t('auth.apiKey.paste'))}</button>
          </div>
        </div>

        <div class="field">
          <label for="auth-label-inp">${esc(t('auth.apiKey.accountLabel'))} <span class="muted">${esc(t('common.optional'))}</span></label>
          <input id="auth-label-inp" class="input" dir="auto" data-auth-label value="${esc(draftAccountLabel)}" placeholder="${esc(t('auth.apiKey.accountLabelPlaceholder'))}" spellcheck="false" />
        </div>

        ${localError ? `<div class="auth-alert bad" role="alert">
          ${icon('alert-triangle', 'ti-sm')}
          <div class="grow">
            <div>${esc(localError)}</div>
            ${localHint ? `<div class="auth-alert-hint">${esc(localHint)}</div>` : ''}
          </div>
        </div>` : ''}

        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-back ${busy ? 'disabled' : ''}>${esc(t('common.back'))}</button>
          <span class="grow"></span>
          <button type="submit" class="btn sm btn-light" ${busy ? 'disabled' : ''}>
            ${esc(busy ? t('auth.apiKey.verifying') : t('auth.apiKey.verifyConnect'))}
          </button>
        </div>
      </form>`
  }

  function renderDeviceSetup(p) {
    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          <button type="button" class="icon-btn sm" data-auth-back title="${esc(t('common.back'))}" aria-label="${esc(t('common.back'))}">${icon('arrow-left')}</button>
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">${esc(t('auth.device.title'))}</h2>
            <p class="auth-sub">${esc(t('auth.device.sub'))}</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
      </div>
      <form class="auth-body" data-auth-device-form autocomplete="off">
        <p class="auth-instructions">${t('auth.device.instructions')}</p>
        <div class="field">
          <label for="auth-cid-inp">${esc(t('auth.device.clientIdLabel'))}</label>
          <input id="auth-cid-inp" class="input mono" dir="ltr" data-auth-clientid value="${esc(draftClientId)}" placeholder="Ov23li…" spellcheck="false" />
        </div>
        ${localError ? `<div class="auth-alert bad" role="alert">${icon('alert-triangle', 'ti-sm')}<span>${esc(localError)}</span></div>` : ''}
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-back ${busy ? 'disabled' : ''}>${esc(t('common.back'))}</button>
          <span class="grow"></span>
          <button type="submit" class="btn sm btn-light" ${busy ? 'disabled' : ''}>${esc(busy ? t('auth.device.requesting') : t('auth.device.getCode'))}</button>
        </div>
      </form>`
  }

  function renderSession(p) {
    const s = session
    const stage = s?.stage || (busy ? 'starting' : 'error')
    const url = s?.verificationUri || s?.authUrl || ''
    const showCountdown = s?.expiresAt && isActiveStage(stage)
    const expInfo = showCountdown ? formatExpiry(s.expiresAt) : { expired: false, text: '' }
    const errMsg = localError || s?.error || ''
    const hintMsg = localHint || s?.recoveryHint || ''

    let content = ''

    if (stage === 'starting' || stage === 'exchanging' || stage === 'verifying') {
      content = `
        <div class="auth-stage-center">
          <div class="auth-spinner" aria-hidden="true"></div>
          <div class="auth-stage-title">${esc(s?.title || (busy ? t('auth.session.connecting') : t('auth.session.verifyingAccount')))}</div>
          <p class="auth-stage-sub">${esc(s?.instructions || t('auth.session.checkingCredentials'))}</p>
        </div>`
    } else if (stage === 'completed') {
      const acct = s?.account
      const bill = billingMeta(acct?.billingSource || p.billingSource)
      const who = acct?.displayName || acct?.email || (acct?.username ? `@${acct.username}` : p.name)
      const count = (p.models || []).length
      content = `
        <div class="auth-stage-center is-done">
          <div class="auth-done-orb">${icon('circle-check')}</div>
          <div class="auth-stage-title">${esc(s?.title || t('auth.toast.connected', { name: p.name }))}</div>
          <p class="auth-stage-sub">${esc(s?.instructions || t('auth.session.readyToUse'))}</p>
          <div class="auth-verified-pill">
            <span>${maskEmailsHtml(cleanAccountText(who))}</span>
            ${acct?.planLabel && !String(who).toLowerCase().includes(acct.planLabel.toLowerCase()) ? `<span class="dot-sep"></span><span>${esc(acct.planLabel)}</span>` : ''}
            <span class="billing-pill sm ${bill.cls}">${esc(bill.label)}</span>
          </div>
          ${count ? `<div class="auth-stage-meta">${esc(tp('auth.session.modelsReady', count))}</div>` : ''}
        </div>
        <div class="auth-actions-row">
          <span class="grow"></span>
          <button type="button" class="btn sm btn-light" data-auth-close>${esc(t('common.done'))}</button>
        </div>`
    } else if (stage === 'awaiting-device') {
      content = `
        <p class="auth-instructions">${esc(s.instructions)}</p>
        <div class="auth-device-box">
          <div class="auth-device-k">${esc(t('auth.session.oneTimeCode'))}</div>
          <div class="auth-device-code-row">
            <code class="auth-device-code" dir="ltr">${esc(s.userCode || t('auth.session.waitingForCode'))}</code>
            ${s.userCode ? `<button type="button" class="btn sm btn-light" data-copy-code>${icon('copy')}${esc(t('auth.session.copyCode'))}</button>` : ''}
          </div>
          ${url ? `<div class="auth-device-url truncate" dir="ltr" title="${esc(url)}">${esc(url)}</div>` : ''}
        </div>
        <div class="auth-link-actions">
          ${url ? `<a class="btn sm btn-light" href="${esc(url)}" target="_blank" rel="noopener noreferrer">${icon('world')}${esc(t('auth.session.openVerificationPage'))}</a>` : ''}
          ${url ? `<button type="button" class="btn sm btn-ghost" data-copy-url>${icon('copy')}${esc(t('auth.session.copyAuthLink'))}</button>` : ''}
        </div>
        <div class="auth-live-row">
          <span class="auth-pulse-dot" aria-hidden="true"></span>
          <span class="grow">${esc(t('auth.session.waitingBrowserApproval'))}</span>
          ${showCountdown ? `<span class="auth-countdown num${expInfo.expired ? ' is-expired' : ''}" data-auth-countdown>${esc(expInfo.text)}</span>` : ''}
        </div>
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-restart ${busy ? 'disabled' : ''}>${icon('refresh')}${esc(t('auth.session.restart'))}</button>
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-auth-cancel>${esc(t('common.cancel'))}</button>
        </div>`
    } else if (stage === 'awaiting-code' || (stage === 'awaiting-browser' && manualFallbackOpen)) {
      content = `
        <p class="auth-instructions">${esc(s.instructions)}</p>
        <div class="auth-link-actions">
          ${url ? `<a class="btn sm btn-light" href="${esc(url)}" target="_blank" rel="noopener noreferrer">${icon('world')}${esc(t('auth.session.openAuthPage'))}</a>` : `<button type="button" class="btn sm btn-light" disabled>${esc(t('auth.session.preparingLink'))}</button>`}
          ${url ? `<button type="button" class="btn sm btn-ghost" data-copy-url>${icon('copy')}${esc(t('auth.session.copyAuthLink'))}</button>` : ''}
        </div>
        <form class="auth-code-form" data-auth-code-form autocomplete="off">
          <div class="field">
            <div class="cat-label-row">
              <label for="auth-code-inp">${esc(t('auth.session.codeLabel'))}</label>
              ${showCountdown ? `<span class="auth-countdown num${expInfo.expired ? ' is-expired' : ''}" data-auth-countdown>${esc(expInfo.text)}</span>` : ''}
            </div>
            <div class="auth-input-row">
              <input id="auth-code-inp" class="input mono grow" dir="ltr" data-auth-code value="${esc(draftCode)}" placeholder="${esc(t('auth.session.codePlaceholder'))}" autocomplete="off" spellcheck="false" />
              <button type="button" class="btn sm btn-ghost" data-paste-code title="${esc(t('auth.apiKey.pasteTitle'))}">${icon('copy')}${esc(t('auth.apiKey.paste'))}</button>
            </div>
          </div>
          ${errMsg ? `<div class="auth-alert bad" role="alert">
            ${icon('alert-triangle', 'ti-sm')}
            <div class="grow"><div>${esc(errMsg)}</div>${hintMsg ? `<div class="auth-alert-hint">${esc(hintMsg)}</div>` : ''}</div>
          </div>` : ''}
          <div class="auth-actions-row">
            <button type="button" class="btn sm btn-ghost" data-auth-restart ${busy ? 'disabled' : ''}>${icon('refresh')}${esc(t('auth.session.restart'))}</button>
            <button type="button" class="btn sm btn-ghost" data-auth-cancel ${busy ? 'disabled' : ''}>${esc(t('common.cancel'))}</button>
            <span class="grow"></span>
            <button type="submit" class="btn sm btn-light" ${busy ? 'disabled' : ''}>${esc(busy ? t('auth.session.verifyingShort') : t('auth.session.complete'))}</button>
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
          ${url ? `<a class="btn sm btn-light" href="${esc(url)}" target="_blank" rel="noopener noreferrer">${icon('world')}${esc(t('auth.session.openAuthPage'))}</a>` : ''}
          ${url ? `<button type="button" class="btn sm btn-ghost" data-copy-url>${icon('copy')}${esc(t('auth.session.copyAuthLink'))}</button>` : ''}
          <button type="button" class="btn sm btn-ghost" data-auth-recheck ${busy ? 'disabled' : ''}>${icon('refresh')}${esc(t('auth.session.checkStatus'))}</button>
        </div>
        <div class="auth-live-row">
          <span class="auth-pulse-dot" aria-hidden="true"></span>
          <span class="grow">${esc(t('auth.session.listening'))}</span>
          ${showCountdown ? `<span class="auth-countdown num${expInfo.expired ? ' is-expired' : ''}" data-auth-countdown>${esc(expInfo.text)}</span>` : ''}
        </div>
        ${s.acceptsManualCode ? `
          <div class="auth-fallback-bar">
            <button type="button" class="btn xs btn-ghost" data-open-manual-fallback>${esc(t('auth.session.manualFallback'))}</button>
          </div>
        ` : ''}
        ${errMsg ? `<div class="auth-alert bad" role="alert">${icon('alert-triangle', 'ti-sm')}<span>${esc(errMsg)}</span></div>` : ''}
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-restart>${esc(t('auth.session.restart'))}</button>
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-auth-cancel>${esc(t('common.cancel'))}</button>
        </div>`
    } else {
      // Expired | Denied | Cancelled | Error
      const label = stage === 'expired'
        ? t('auth.session.expired')
        : stage === 'denied'
          ? t('auth.session.declined')
          : stage === 'cancelled'
            ? t('auth.session.cancelled')
            : t('auth.session.failed')
      content = `
        <div class="auth-alert bad" role="alert">
          ${icon('alert-triangle', 'ti-sm')}
          <div class="grow">
            <div class="auth-alert-title">${esc(label)}</div>
            <div>${esc(errMsg || t('auth.session.signInFailed'))}</div>
            ${hintMsg ? `<div class="auth-alert-hint">${esc(hintMsg)}</div>` : ''}
          </div>
        </div>
        <div class="auth-actions-row">
          <button type="button" class="btn sm btn-ghost" data-auth-back>${esc(t('auth.session.chooseAnother'))}</button>
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-auth-close>${esc(t('common.close'))}</button>
          <button type="button" class="btn sm btn-light" data-auth-restart>${icon('refresh')}${esc(t('common.retry'))}</button>
        </div>`
    }

    return `
      <div class="modal-head auth-head">
        <div class="auth-head-ident">
          ${stage !== 'completed' ? `<button type="button" class="icon-btn sm" data-auth-back title="${esc(t('auth.session.chooseAnother'))}" aria-label="${esc(t('common.back'))}">${icon('arrow-left')}</button>` : ''}
          <span class="prov-tile">${providerLogoHtml(p, 'cpu', 'brand-logo-lg')}</span>
          <div class="min-w-0">
            <h2 class="modal-title">${esc(p.name)}</h2>
            <p class="auth-sub">${esc(authMethodLabel(s?.kind || selectedMethod?.kind, s?.methodId || selectedMethod?.id))}</p>
          </div>
        </div>
        <button type="button" class="close-orb" data-auth-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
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
      if (!cid) { localError = t('auth.device.clientIdRequired'); render(); return }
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
      if (u && await copyText(u)) toast(t('auth.toast.linkCopied'), 'ok')
      return
    }
    if (e.target.closest('[data-copy-code]')) {
      if (session?.userCode && await copyText(session.userCode)) toast(t('auth.toast.codeCopied'), 'ok')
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
          toast(t('auth.toast.connected', { name: bidi(currentProvider().name) }), 'ok')
          opts.onConnected?.(currentProvider())
          modal?.close()
        } else {
          toast(t('auth.toast.stillWaiting'), 'info')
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
      toast(t('auth.toast.connected', { name: bidi(currentProvider().name) }), 'ok')
      opts.onConnected?.(currentProvider())
    }
    render()
  })

  const offProvs = on('providers', () => {
    if (step === 'session' && session?.stage === 'completed') render()
  })

  const offLocale = on('locale', () => {
    modal?.setLabel(t('auth.choose.titleConnect', { name: currentProvider().name }))
    render()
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
    label: t('auth.choose.titleConnect', { name: provider.name }),
    onClose: () => {
      stopTimer()
      offFlow()
      offProvs()
      offLocale()
    },
  })

  return modal
}
