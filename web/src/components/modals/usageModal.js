// src/components/usageModal.js — matte Starsides Usage & Quotas dialog showing
// live subscription plan quotas (e.g. Antigravity 5h / weekly remaining) and
// local per-model token, cost, speed, and response analytics.

import { api } from '../../core/api.js'
import { icon, esc, el, fmtNum, fmtTps, relTime } from '../../core/util.js'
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
  { id: '24h', label: '24h' },
  { id: '7d', label: '7d' },
  { id: '30d', label: '30d' },
  { id: 'all', label: 'All' },
]

function fmtCost(v) {
  if (!Number.isFinite(v) || v <= 0) return '$0.00'
  if (v < 0.01) return `$${v.toFixed(4)}`
  return `$${v.toFixed(2)}`
}

function fmtReset(iso) {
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

function cleanWindowLabel(win) {
  const s = String(win || '').trim()
  if (/five\s*hour/i.test(s)) return '5-hour limit'
  if (/weekly/i.test(s)) return 'Weekly limit'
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
  let error = ''

  const box = el(`
    <div class="modal modal-usage">
      <div class="modal-head">
        <span class="modal-title">Usage &amp; Quotas</span>
        <button type="button" class="icon-btn sm" data-refresh title="Refresh usage" aria-label="Refresh usage">${icon('refresh')}</button>
        <button type="button" class="close-orb" data-close aria-label="Close">${icon('x')}</button>
      </div>
      <div class="usage-scroll" data-body></div>
    </div>
  `)

  const body = box.querySelector('[data-body]')
  const refreshBtn = box.querySelector('[data-refresh]')

  function renderQuotas(quotas) {
    if (!quotas || !quotas.length) return ''
    let html = `<div class="usage-sec-head"><span class="usage-sec-title">Plan Quotas</span><span class="usage-sec-sub">Live remaining allowance</span></div>`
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
            ? `<div class="usage-note">No active quota limits reported.</div>`
            : [...grouped.entries()].map(([groupName, rows]) => `
              <div class="quota-group">
                <div class="quota-group-name" style="display:flex;align-items:center;gap:6px">${usageGroupLogosHtml(groupName, { kind: q.kind, name: q.providerName, id: q.providerId })}<span>${esc(groupName)}</span></div>
                ${rows.map((r) => {
                  const pct = Math.max(0, Math.min(100, Number(r.remainingPercent) || 0))
                  const reset = fmtReset(r.resetAt)
                  return `<div class="quota-row">
                    <div class="quota-row-top">
                      <span class="quota-win">${esc(cleanWindowLabel(r.window))}</span>
                      ${reset ? `<span class="quota-reset">${esc(reset)}</span>` : ''}
                      <span class="quota-pct num">${pct}% left</span>
                    </div>
                    <div class="quota-track"><i class="${quotaTone(pct)}" style="width:${pct}%"></i></div>
                  </div>`
                }).join('')}
              </div>`).join('')}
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
        <span class="usage-sec-title">Model Usage</span>
        <div class="seg" role="group" aria-label="Time range">
          ${RANGES.map((r) => `<button type="button" data-range="${r.id}" aria-pressed="${range === r.id}">${esc(r.label)}</button>`).join('')}
        </div>
      </div>

      <div class="usage-stats">
        <div class="usage-stat">
          <span class="usage-stat-k">Total tokens</span>
          <span class="usage-stat-v num">${esc(fmtNum(totalTokens) || '0')}</span>
          <span class="usage-stat-s num">${esc(fmtNum(u.totalInputTokens || 0))} in · ${esc(fmtNum(u.totalOutputTokens || 0))} out</span>
        </div>
        <div class="usage-stat">
          <span class="usage-stat-k">Est. cost</span>
          <span class="usage-stat-v num">${esc(fmtCost(u.totalCostUsd || 0))}</span>
          <span class="usage-stat-s num">${u.totalTurns || 0} response${u.totalTurns === 1 ? '' : 's'}</span>
        </div>
        <div class="usage-stat">
          <span class="usage-stat-k">Avg speed</span>
          <span class="usage-stat-v num">${esc(speedStr)}</span>
          <span class="usage-stat-s">output rate</span>
        </div>
        <div class="usage-stat">
          <span class="usage-stat-k">Models</span>
          <span class="usage-stat-v num">${(u.models || []).length}</span>
          <span class="usage-stat-s">used in period</span>
        </div>
      </div>

      <div class="usage-card">
        ${!(u.models || []).length
          ? `<div class="usage-empty">No model usage recorded in this period yet. Send a message to start tracking token usage, cost, and speed per model.</div>`
          : (u.models || []).map((m) => {
            const toks = (m.inputTokens || 0) + (m.outputTokens || 0)
            const share = Math.max(4, Math.round((toks / maxModelTokens) * 100))
            const tps = m.avgTokensPerSec ? fmtTps(m.avgTokensPerSec) : ''
            const last = m.lastUsedAt ? relTime(m.lastUsedAt) : ''
            const parts = []
            if (toks > 0) parts.push(`${fmtNum(m.inputTokens)} in · ${fmtNum(m.outputTokens)} out`)
            if (tps) parts.push(tps)
            if (m.costUsd > 0) parts.push(fmtCost(m.costUsd))
            return `<div class="usage-model-row">
              <div class="usage-model-top">
                ${modelLogoHtml(m.modelLabel, m.modelLabel, null)}
                <span class="usage-model-name truncate">${esc(m.modelLabel)}</span>
                <span class="usage-model-turns num">${m.turns} turn${m.turns === 1 ? '' : 's'}${last ? ` · ${esc(last)}` : ''}</span>
              </div>
              <div class="usage-model-meta num">${parts.length ? esc(parts.join('  ·  ')) : 'No token telemetry reported'}</div>
              <div class="usage-share"><i style="width:${share}%"></i></div>
            </div>`
          }).join('')}
      </div>
    `
  }

  function render() {
    refreshBtn.disabled = loading
    if (error) {
      body.innerHTML = `<div class="usage-empty" role="alert">${esc(error)}</div>`
      return
    }
    if (loading && !data) {
      body.innerHTML = `<div class="usage-empty"><span class="shimmer-text">Loading model usage and live quotas…</span></div>`
      return
    }
    body.innerHTML = renderQuotas(data?.quotas) + renderModels(data || {})
  }

  async function load() {
    const request = ++generation
    loading = true
    error = ''
    render()
    try {
      const result = await api.usage(range)
      if (request === generation) data = result
    } catch (err) {
      if (request === generation) error = `Could not load usage: ${err.message}`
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

  const modal = openModal(box, {
    label: 'Usage and Quotas',
    onClose: () => { generation++; activeUsageModal = null },
  })
  box.querySelector('[data-close]').addEventListener('click', () => modal.close())
  activeUsageModal = { refresh: load, close: () => modal.close() }
  load()
}
