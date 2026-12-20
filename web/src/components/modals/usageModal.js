// src/components/usageModal.js — matte Starsides Usage & Quotas dialog showing
// live subscription plan quotas (e.g. Antigravity 5h / weekly remaining) and
// local per-model token, cost, speed, and response analytics.

import { api } from '../../core/api.js'
import { on } from '../../core/store.js'
import { icon, esc, el } from '../../core/util.js'
import {
  t, tp, bidi, fmtReset, fmtCurrency, fmtCompact, fmtNumber, fmtTps, fmtRelTime, fmtPercent,
} from '../../core/i18n.js'
import { openModal } from './modal.js'
import { modelLogoHtml, providerLogoHtml, resolveModelLogo, resolveProviderLogo } from '../../lib/modelLogos.js'
import { maskEmailsHtml, cleanAccountText, handleEmailBlurClick } from './authFlowModal.js'

const USAGE_GROUP_LOGOS = [
  [/\bgemini\b/i, 'gemini', 'Gemini'],
  [/\bclaude\b/i, 'claude', 'Claude'],
  [/\b(gpt|openai|chatgpt|o1|o3|o4)\b/i, 'openai', 'GPT / OpenAI'],
  [/\bcodex\b/i, 'codex', 'Codex'],
  [/\bdeepseek\b/i, 'deepseek', 'DeepSeek'],
  [/\bgrok\b/i, 'grok', 'Grok'],
  [/\bantigravity\b/i, 'antigravity', 'Antigravity'],
]

function usageGroupLogosHtml(groupName, providerLike) {
  const hits = []
  const seen = new Set()
  for (const [re, key, alt] of USAGE_GROUP_LOGOS) {
    if (re.test(String(groupName || '')) && !seen.has(key)) {
      seen.add(key)
      hits.push({ key, alt })
    }
  }
  if (!hits.length) {
    const fb = resolveModelLogo(groupName, groupName, providerLike) || resolveProviderLogo(providerLike)
    if (fb) hits.push(fb)
  }
  if (!hits.length) return ''
  return `<span class="ic-q-logos">${hits.slice(0, 2).map((h) => `<img class="brand-logo brand-logo-xs" src="/assets/models/${esc(h.key)}.svg" alt="" title="${esc(h.alt)}" decoding="async" />`).join('')}</span>`
}

export const USAGE_ICON = `<svg class="ti" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 19v-5"/><path d="M12 19V9"/><path d="M19 19V5"/></svg>`

const RANGES = [
  { id: '24h', labelKey: 'usage.range.day' },
  { id: '7d', labelKey: 'usage.range.week' },
  { id: '30d', labelKey: 'usage.range.month' },
  { id: 'all', labelKey: 'common.all' },
]

function cleanWindowLabel(win) {
  const s = String(win || '').trim()
  if (/five\s*hour|5[- ]?hour|session/i.test(s)) return t('usage.window.fiveHour')
  if (/week/i.test(s)) return t('usage.window.weekly')
  return s.replace(/\s+Remaining$/i, '')
}

function quotaTone(pct) {
  if (pct >= 50) return 'ok'
  if (pct >= 20) return 'warn'
  return 'bad'
}

let activeUsageModal = null

export function openUsageModal() {
  if (activeUsageModal) {
    activeUsageModal.refresh()
    return
  }

  let range = 'all'
  let generation = 0
  let data = null
  let loading = true
  let errorDetail = ''

  const box = el(`
    <div class="modal modal-usage">
      <div class="modal-head">
        <span class="modal-title" data-usage-title>${esc(t('usage.title'))}</span>
        <button type="button" class="icon-btn sm" data-refresh title="${esc(t('usage.refresh'))}" aria-label="${esc(t('usage.refresh'))}">${icon('refresh')}</button>
        <button type="button" class="close-orb" data-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
      </div>
      <div class="usage-scroll" data-body></div>
    </div>
  `)

  const body = box.querySelector('[data-body]')
  const refreshBtn = box.querySelector('[data-refresh]')
  const titleEl = box.querySelector('[data-usage-title]')
  const closeBtn = box.querySelector('[data-close]')

  function syncChrome() {
    titleEl.textContent = t('usage.title')
    refreshBtn.title = t('usage.refresh')
    refreshBtn.setAttribute('aria-label', t('usage.refresh'))
    closeBtn.setAttribute('aria-label', t('common.close'))
    modal?.setLabel(t('usage.modalLabel'))
  }

  function renderQuotas(quotas) {
    if (!quotas || !quotas.length) return ''
    let html = `<div class="usage-sec-head"><span class="usage-sec-title">${esc(t('usage.quotas.title'))}</span><span class="usage-sec-sub">${esc(t('usage.quotas.sub'))}</span></div>`
    for (const q of quotas) {
      const grouped = new Map()
      for (const item of q.items || []) {
        if (!grouped.has(item.group)) grouped.set(item.group, [])
        grouped.get(item.group).push(item)
      }
      html += `<div class="usage-card">
        <div class="usage-prov-head">
          ${providerLogoHtml({ kind: q.kind, name: q.providerName, id: q.providerId }, 'cpu', 'brand-logo')}
          <span class="usage-prov-name truncate">${esc(q.providerName)}</span>
          ${q.account ? `<span class="usage-prov-acct">${maskEmailsHtml(cleanAccountText(q.account))}</span>` : ''}
        </div>
        ${q.error
          ? `<div class="usage-note err">${icon('alert-triangle', 'ti-sm')}<span>${maskEmailsHtml(q.error)}</span></div>`
          : grouped.size === 0
            ? `<div class="usage-note">${esc(t('usage.quotas.empty'))}</div>`
            : `<div class="usage-quota-list">${[...grouped.entries()].map(([groupName, rows]) => `
              <div class="quota-group">
                <div class="quota-group-name" style="display:flex;align-items:center;gap:6px">${usageGroupLogosHtml(groupName, { kind: q.kind, name: q.providerName, id: q.providerId })}<span>${esc(groupName)}</span></div>
                ${rows.map((r) => {
                  const pct = Math.max(0, Math.min(100, Number(r.remainingPercent) || 0))
                  const reset = fmtReset(r.resetAt)
                  return `<div class="quota-row">
                    <div class="quota-row-top">
                      <span class="quota-win">${esc(cleanWindowLabel(r.window))}</span>
                      ${reset ? `<span class="quota-reset">${esc(reset)}</span>` : ''}
                      <span class="quota-pct num">${esc(t('usage.quotas.left', { percent: fmtPercent(pct / 100) }))}</span>
                    </div>
                    <div class="quota-track"><i class="${quotaTone(pct)}" style="width:${pct}%"></i></div>
                  </div>`
                }).join('')}
              </div>`).join('')}</div>`}
      </div>`
    }
    return html
  }

  function renderModels(u) {
    const totalTokens = (u.totalInputTokens || 0) + (u.totalOutputTokens || 0)
    const maxModelTokens = Math.max(1, ...(u.models || []).map((m) => (m.inputTokens || 0) + (m.outputTokens || 0)))
    const speedStr = u.avgTokensPerSec ? fmtTps(u.avgTokensPerSec) : '—'

    return `
      <div class="usage-sec-head">
        <span class="usage-sec-title">${esc(t('usage.models.title'))}</span>
        <div class="seg" role="group" aria-label="${esc(t('usage.range.aria'))}">
          ${RANGES.map((r) => `<button type="button" data-range="${r.id}" aria-pressed="${range === r.id}">${esc(t(r.labelKey))}</button>`).join('')}
        </div>
      </div>

      <div class="usage-stats">
        <div class="usage-stat">
          <span class="usage-stat-k">${esc(t('usage.stats.totalTokens'))}</span>
          <span class="usage-stat-v num">${esc(fmtCompact(totalTokens) || fmtNumber(0))}</span>
          <span class="usage-stat-s num">${esc(t('usage.tokensInOut', { input: fmtCompact(u.totalInputTokens || 0), output: fmtCompact(u.totalOutputTokens || 0) }))}</span>
        </div>
        <div class="usage-stat">
          <span class="usage-stat-k">${esc(t('usage.stats.estCost'))}</span>
          <span class="usage-stat-v num">${esc(fmtCurrency(u.totalCostUsd || 0))}</span>
          <span class="usage-stat-s num">${esc(tp('usage.stats.responses', u.totalTurns || 0))}</span>
        </div>
        <div class="usage-stat">
          <span class="usage-stat-k">${esc(t('usage.stats.avgSpeed'))}</span>
          <span class="usage-stat-v num">${esc(speedStr)}</span>
          <span class="usage-stat-s">${esc(t('usage.stats.outputRate'))}</span>
        </div>
        <div class="usage-stat">
          <span class="usage-stat-k">${esc(t('usage.stats.models'))}</span>
          <span class="usage-stat-v num">${esc(fmtNumber((u.models || []).length))}</span>
          <span class="usage-stat-s">${esc(t('usage.stats.usedInPeriod'))}</span>
        </div>
      </div>

      <div class="usage-card">
        ${!(u.models || []).length
          ? `<div class="usage-empty">${esc(t('usage.models.empty'))}</div>`
          : `<div class="usage-models-list">${(u.models || []).map((m) => {
            const toks = (m.inputTokens || 0) + (m.outputTokens || 0)
            const share = Math.max(4, Math.round((toks / maxModelTokens) * 100))
            const tps = m.avgTokensPerSec ? fmtTps(m.avgTokensPerSec) : ''
            const last = m.lastUsedAt ? fmtRelTime(m.lastUsedAt, { short: true }) : ''
            const parts = []
            if (toks > 0) parts.push(t('usage.tokensInOut', { input: fmtCompact(m.inputTokens || 0), output: fmtCompact(m.outputTokens || 0) }))
            if (tps) parts.push(tps)
            if (m.costUsd > 0) parts.push(fmtCurrency(m.costUsd))
            return `<div class="usage-model-row">
              <div class="usage-model-top">
                ${modelLogoHtml(m.modelLabel, m.modelLabel, null)}
                <span class="usage-model-name truncate" dir="ltr">${esc(m.modelLabel)}</span>
                <span class="usage-model-turns num">${esc(tp('usage.models.turns', m.turns || 0))}${last ? ` · ${esc(last)}` : ''}</span>
              </div>
              <div class="usage-model-meta num">${parts.length ? esc(parts.join('  ·  ')) : esc(t('usage.models.noTelemetry'))}</div>
              <div class="usage-share"><i style="width:${share}%"></i></div>
            </div>`
          }).join('')}</div>`}
      </div>
    `
  }

  function render() {
    refreshBtn.disabled = loading
    if (errorDetail) {
      body.innerHTML = `<div class="usage-empty" role="alert">${esc(t('usage.loadFailed', { error: bidi(errorDetail) }))}</div>`
      return
    }
    if (loading && !data) {
      body.innerHTML = `<div class="usage-empty"><span class="shimmer-text">${esc(t('usage.loading'))}</span></div>`
      return
    }
    body.innerHTML = renderQuotas(data?.quotas) + renderModels(data || {})
  }

  async function load() {
    const request = ++generation
    loading = true
    errorDetail = ''
    render()
    try {
      const result = await api.usage(range)
      if (request === generation) data = result
    } catch (err) {
      if (request === generation) errorDetail = err.message
    } finally {
      if (request === generation) {
        loading = false
        render()
      }
    }
  }

  body.addEventListener('click', (e) => {
    if (handleEmailBlurClick(e)) return
    const r = e.target.closest('[data-range]')
    if (!r || r.dataset.range === range) return
    range = r.dataset.range
    data = null
    load()
  })

  refreshBtn.addEventListener('click', () => load())

  const offLocale = on('locale', () => {
    syncChrome()
    render()
  })

  const modal = openModal(box, {
    label: t('usage.modalLabel'),
    onClose: () => { generation++; offLocale(); activeUsageModal = null },
  })
  closeBtn.addEventListener('click', () => modal.close())
  activeUsageModal = { refresh: load, close: () => modal.close() }
  load()
}
