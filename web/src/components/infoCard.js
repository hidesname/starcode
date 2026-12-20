// src/components/infoCard.js — floating top-right #141414 card: hostname,
// Open in File Explorer, workspace trust, project scripts (add + run),
// live compact Plan Quotas with model & provider logos, and live CPU / Memory / Disk telemetry.

import { state, on, setUI, contextProject, contextCwd, isWorkspaceTrusted } from '../core/store.js'
import { openExplorer, fileManagerName, addScript, runTerminal, setWorkspaceTrusted } from '../core/actions.js'
import { api } from '../core/api.js'
import { icon, esc, toast } from '../core/util.js'
import { t, fmtReset, fmtDuration, fmtPercent, fmtNumber, bidi } from '../core/i18n.js'
import { providerLogoHtml, resolveModelLogo, resolveProviderLogo } from '../lib/modelLogos.js'
import { openUsageModal } from './modals/usageModal.js'

const GROUP_BRAND_MATCHERS = [
  [/\bgemini\b/i, 'gemini', 'Gemini'],
  [/\bclaude\b/i, 'claude', 'Claude'],
  [/\b(gpt|openai|chatgpt|o1|o3|o4)\b/i, 'openai', 'GPT / OpenAI'],
  [/\bcodex\b/i, 'codex', 'Codex'],
  [/\bdeepseek\b/i, 'deepseek', 'DeepSeek'],
  [/\bgrok\b/i, 'grok', 'Grok'],
  [/\bllama\b/i, 'meta', 'Meta Llama'],
  [/\bqwen\b/i, 'qwen', 'Qwen'],
  [/\bmistral\b/i, 'mistral', 'Mistral'],
  [/\bantigravity\b/i, 'antigravity', 'Antigravity'],
]

function groupLogosHtml(groupName, providerLike) {
  const hits = []
  const seen = new Set()
  const g = String(groupName || '')
  for (const [re, key, alt] of GROUP_BRAND_MATCHERS) {
    if (re.test(g) && !seen.has(key)) {
      seen.add(key)
      hits.push({ key, alt })
    }
  }
  if (!hits.length) {
    const fallback = resolveModelLogo(g, g, providerLike) || resolveProviderLogo(providerLike)
    if (fallback) hits.push(fallback)
  }
  if (!hits.length) return icon('sparkles', 'ti-xs')
  return `<span class="ic-q-logos">${hits
    .slice(0, 2)
    .map((h) => `<img class="brand-logo brand-logo-xs" src="/assets/models/${esc(h.key)}.svg" alt="" title="${esc(h.alt)}" decoding="async" />`)
    .join('')}</span>`
}

function shortGroupLabel(name) {
  return String(name || t('infoCard.quota.fallbackGroup'))
    .replace(/\s+models$/i, '')
    .replace(/\s+and\s+/i, ' & ')
    .trim()
}

function shortWindowLabel(win) {
  const s = String(win || '').trim()
  if (/five\s*hour|5\s*-?\s*hour/i.test(s)) return t('infoCard.quota.window5h')
  if (/weekly|7\s*-?\s*day/i.test(s)) return t('infoCard.quota.windowWeekly')
  if (/daily|24\s*-?\s*hour/i.test(s)) return t('infoCard.quota.windowDaily')
  return s.replace(/\s+Remaining$/i, '').replace(/\s+limit$/i, '')
}

function shortReset(iso) {
  if (!iso) return { short: '', full: '' }
  const target = Date.parse(iso)
  if (!Number.isFinite(target)) return { short: '', full: '' }
  const ms = target - Date.now()
  if (ms <= 0) return { short: '', full: fmtReset(iso) }
  if (ms < 60_000) return { short: t('infoCard.quota.resetSoonShort'), full: t('infoCard.quota.resetSoon') }
  return { short: fmtDuration(ms), full: fmtReset(iso) }
}

function quotaTone(pct) {
  if (pct >= 50) return 'ok'
  if (pct >= 20) return 'warn'
  return 'bad'
}

export function mountInfoCard(root) {
  let addingScript = false
  let quotaLoading = false
  let countdownTimer = null

  async function refreshQuotas(force = false) {
    if (quotaLoading) return
    quotaLoading = true
    renderQuotasOnly()
    try {
      const list = await api.quotas(force)
      if (Array.isArray(list)) {
        state.quotas = list
      }
    } catch {
      // keep existing cached quotas silently if offline
    } finally {
      quotaLoading = false
      renderQuotasOnly()
    }
  }

  root.addEventListener('click', async (e) => {
    const b = e.target.closest('[data-act]')
    if (!b) return
    const act = b.dataset.act
    if (act === 'explorer') openExplorer(contextCwd())
    else if (act === 'refresh-quotas') { e.stopPropagation(); refreshQuotas(true) }
    else if (act === 'open-usage') { openUsageModal() }
    else if (act === 'toggle-trust') {
      const cwd = contextCwd()
      if (cwd) await setWorkspaceTrusted(cwd, !isWorkspaceTrusted(cwd))
    } else if (act === 'add-script') {
      if (!contextProject()) { toast(t('infoCard.scripts.needProject')); return }
      addingScript = !addingScript
      render()
      root.querySelector('[data-script-form] input')?.focus()
    } else if (act === 'cancel-script') { addingScript = false; render() }
    else if (act === 'run-script') {
      const p = contextProject()
      const sc = p && p.scripts.find((s) => s.id === b.dataset.id)
      if (sc) runTerminal(sc.command, contextCwd())
    }
  })

  root.addEventListener('submit', async (e) => {
    e.preventDefault()
    const form = e.target
    const p = contextProject()
    if (!p) return
    const name = form.elements.name.value.trim()
    const command = form.elements.command.value.trim()
    if (!name || !command) { (name ? form.elements.command : form.elements.name).focus(); return }
    form.querySelector('[type="submit"]').disabled = true
    try {
      await addScript(p.id, name, command)
      addingScript = false
      render()
      toast(t('infoCard.scripts.added', { name: bidi(name) }), 'ok')
    } catch (err) {
      toast(t('infoCard.scripts.addFailed', { error: bidi(err.message) }), 'error')
      form.querySelector('[type="submit"]').disabled = false
    }
  })

  function quotaRowsHtml() {
    const snapshots = (state.quotas || []).filter((q) => (q.items && q.items.length) || q.error)

    if (snapshots.length) {
      return snapshots.map((q) => {
        const providerLike = { id: q.providerId, name: q.providerName, kind: q.kind }
        const grouped = new Map()
        for (const item of q.items || []) {
          const gKey = item.group || q.providerName
          if (!grouped.has(gKey)) grouped.set(gKey, [])
          grouped.get(gKey).push(item)
        }
        return `<div class="ic-q-card">
          <div class="ic-q-prov">
            <button type="button" class="ic-q-prov-btn" data-act="open-usage" title="${esc(t('infoCard.quota.openUsageFull'))}">
              ${providerLogoHtml(providerLike, 'cpu', 'brand-logo-sm')}
              <span class="ic-q-prov-name truncate">${esc(q.providerName)}</span>
            </button>
            <button type="button" class="icon-btn xs ic-q-ref${quotaLoading ? ' spinning' : ''}" data-act="refresh-quotas" title="${esc(t('infoCard.quota.refresh'))}" aria-label="${esc(t('infoCard.quota.refresh'))}">${icon('refresh')}</button>
          </div>
          ${q.error
            ? `<div class="ic-empty">${esc(q.error)}</div>`
            : [...grouped.entries()].map(([groupName, rows]) => `
              <div class="ic-q-group">
                <div class="ic-q-group-head">
                  ${groupLogosHtml(groupName, providerLike)}
                  <span class="ic-q-group-name truncate" title="${esc(groupName)}">${esc(shortGroupLabel(groupName))}</span>
                </div>
                ${rows.map((r) => {
                  const pct = Math.max(0, Math.min(100, Number(r.remainingPercent) || 0))
                  const pctStr = fmtPercent(pct / 100)
                  const rst = shortReset(r.resetAt)
                  const win = shortWindowLabel(r.window)
                  const tip = rst.full
                    ? t('infoCard.quota.rowTooltipWithReset', { group: bidi(groupName), window: win, percent: pctStr, reset: rst.full })
                    : t('infoCard.quota.rowTooltip', { group: bidi(groupName), window: win, percent: pctStr })
                  return `<div class="ic-q-row" title="${esc(tip)}">
                    <div class="ic-q-row-top">
                      <span class="ic-q-win">${esc(win)}</span>
                      ${rst.short ? `<span class="ic-q-rst num">${esc(rst.short)}</span>` : ''}
                      <span class="ic-q-pct num">${esc(pctStr)}</span>
                    </div>
                    <div class="ic-q-track"><i class="${quotaTone(pct)}" style="width:${pct}%"></i></div>
                  </div>`
                }).join('')}
              </div>`).join('')}
        </div>`
      }).join('')
    }

    // Fallback before detailed snapshots finish loading on boot: show provider-level % WITH logo.
    const withQuota = state.providers.filter((p) => p.enabled && p.quotaPercent != null)
    if (withQuota.length) {
      return withQuota.map((p) => {
        const pct = Math.max(0, Math.min(100, Number(p.quotaPercent) || 0))
        const pctStr = fmtPercent(pct / 100)
        return `<div class="ic-q-card">
          <div class="ic-q-prov">
            <button type="button" class="ic-q-prov-btn" data-act="open-usage" title="${esc(t('infoCard.quota.openUsage'))}">
              ${providerLogoHtml(p, 'cpu', 'brand-logo-sm')}
              <span class="ic-q-prov-name truncate">${esc(p.name)}</span>
            </button>
            <button type="button" class="icon-btn xs ic-q-ref${quotaLoading ? ' spinning' : ''}" data-act="refresh-quotas" title="${esc(t('infoCard.quota.refresh'))}" aria-label="${esc(t('infoCard.quota.refresh'))}">${icon('refresh')}</button>
          </div>
          <div class="ic-q-row">
            <div class="ic-q-row-top"><span class="ic-q-win">${esc(t('infoCard.quota.remaining'))}</span><span class="ic-q-pct num">${esc(pctStr)}</span></div>
            <div class="ic-q-track"><i class="${quotaTone(pct)}" style="width:${pct}%"></i></div>
          </div>
        </div>`
      }).join('')
    }

    return `<div class="ic-q-empty-row">
      <span class="ic-empty">${esc(quotaLoading ? t('infoCard.quota.checking') : t('infoCard.quota.empty'))}</span>
      <button type="button" class="icon-btn xs ic-q-ref${quotaLoading ? ' spinning' : ''}" data-act="refresh-quotas" title="${esc(t('infoCard.quota.check'))}" aria-label="${esc(t('infoCard.quota.check'))}">${icon('refresh')}</button>
    </div>`
  }

  function meterRow(label, frac, value, host = false) {
    const v = Math.max(0, Math.min(1, frac || 0))
    return `<div class="meter-row${host ? ' host' : ''}">
      <span class="lbl" title="${esc(label)}">${esc(label)}</span>
      <span class="meter"><i style="--v:${v.toFixed(4)}"></i></span>
      <span class="val"${host ? ' dir="ltr"' : ''}>${esc(value)}</span>
    </div>`
  }

  function hostRows() {
    const h = state.host
    if (!h) return `<p class="ic-empty">${esc(t('infoCard.host.waiting'))}</p>`
    const gb = (n) => fmtNumber(n, { maximumFractionDigits: n >= 100 ? 0 : n >= 10 ? 1 : 2 })
    return [
      meterRow(t('infoCard.host.cpu'), h.cpuPercent / 100, fmtPercent(Math.round(h.cpuPercent) / 100), true),
      meterRow(t('infoCard.host.memory'), h.memoryTotalGb ? h.memoryUsedGb / h.memoryTotalGb : 0, t('infoCard.host.usedOfTotal', { used: gb(h.memoryUsedGb), total: gb(h.memoryTotalGb) }), true),
      meterRow(t('infoCard.host.disk'), h.diskTotalGb ? h.diskUsedGb / h.diskTotalGb : 0, t('infoCard.host.usedOfTotal', { used: gb(h.diskUsedGb), total: gb(h.diskTotalGb) }), true),
    ].join('')
  }

  function scriptsBlock() {
    const p = contextProject()
    let html = ''
    if (p && p.scripts.length) {
      html += p.scripts.map((s) => `
        <div class="script-row">
          <span class="grow"><span class="truncate" style="display:block" dir="auto">${esc(s.name)}</span><span class="cmd" dir="ltr">${esc(s.command)}</span></span>
          <button type="button" class="icon-btn xs" data-act="run-script" data-id="${esc(s.id)}" title="${esc(t('infoCard.scripts.runTitle', { name: bidi(s.name) }))}" aria-label="${esc(t('infoCard.scripts.runAria'))}">${icon('player-play')}</button>
        </div>`).join('')
    }
    if (addingScript && p) {
      html += `<form class="ic-form" data-script-form autocomplete="off">
        <input class="input" name="name" dir="auto" placeholder="${esc(t('infoCard.scripts.namePlaceholder'))}" spellcheck="false" />
        <input class="input mono" name="command" dir="ltr" placeholder="npm run dev" spellcheck="false" />
        <div class="row">
          <button type="button" class="btn sm btn-ghost" data-act="cancel-script">${esc(t('common.cancel'))}</button>
          <button type="submit" class="btn sm btn-light">${esc(t('infoCard.scripts.addButton'))}</button>
        </div>
      </form>`
    }
    return html
  }

  function syncCountdownTimer() {
    clearInterval(countdownTimer)
    countdownTimer = null
    if (state.ui.infoCard) {
      countdownTimer = setInterval(() => {
        if (state.ui.infoCard) renderQuotasOnly()
      }, 30_000)
    }
  }

  function renderQuotasOnly() {
    const box = root.querySelector('[data-quotas]')
    if (!state.ui.infoCard || !box) return
    box.innerHTML = quotaRowsHtml()
  }

  function render() {
    if (!state.ui.infoCard) {
      root.classList.add('hidden')
      root.innerHTML = ''
      syncCountdownTimer()
      return
    }
    // Preserve in-progress form input across live telemetry re-renders.
    const form = root.querySelector('[data-script-form]')
    const saved = form ? { name: form.elements.name.value, command: form.elements.command.value, focus: document.activeElement?.name } : null

    root.classList.remove('hidden')
    const p = contextProject()
    const cwd = contextCwd()
    const trusted = cwd ? isWorkspaceTrusted(cwd) : false
    const showHost = state.settings ? state.settings.showHostTelemetry !== false : true
    root.innerHTML = `<div class="ic">
      <div class="ic-row host" title="${esc(state.host?.os || '')}">${icon('device-desktop')}<span class="grow truncate" dir="auto">${esc(state.host?.hostname || t('infoCard.host.localHost'))}</span></div>
      <button type="button" class="ic-row" data-act="explorer" title="${esc(cwd || t('infoCard.explorerTitle'))}">${icon('folder-open')}<span class="grow truncate">${esc(t('common.openInFileManager', { app: fileManagerName() }))}</span></button>
      ${cwd ? `<button type="button" class="ic-row" data-act="toggle-trust" title="${esc(trusted ? t('infoCard.trust.trustedTitle') : t('infoCard.trust.untrustedTitle'))}">${icon(trusted ? 'circle-check' : 'shield-lock')}<span class="grow truncate">${esc(trusted ? t('infoCard.trust.trusted') : t('infoCard.trust.trustRules'))}</span><span class="badge ${trusted ? 'ok' : ''}">${esc(trusted ? t('common.on') : t('common.off'))}</span></button>` : ''}
      <button type="button" class="ic-row quiet" data-act="add-script" ${p ? '' : `title="${esc(t('infoCard.scripts.needProject'))}"`}>${icon('plus')}<span class="grow truncate">${esc(t('infoCard.scripts.addRow'))}</span></button>
      ${scriptsBlock()}
      <div class="ic-sep"></div>
      <div class="ic-section ic-quotas" data-quotas>${quotaRowsHtml()}</div>
      ${showHost ? `<div class="ic-sep"></div><div class="ic-section" data-host>${hostRows()}</div>` : ''}
    </div>`

    if (saved) {
      const f = root.querySelector('[data-script-form]')
      if (f) {
        f.elements.name.value = saved.name
        f.elements.command.value = saved.command
        if (saved.focus && f.elements[saved.focus]) f.elements[saved.focus].focus()
      }
    }
    syncCountdownTimer()
  }

  function renderHost() {
    const box = root.querySelector('[data-host]')
    if (!state.ui.infoCard || !box) return
    // Update meter values in place so bars animate smoothly.
    const tmp = document.createElement('div')
    tmp.innerHTML = hostRows()
    const fresh = tmp.querySelectorAll('.meter-row')
    const rows = box.querySelectorAll('.meter-row')
    if (rows.length !== fresh.length) { box.innerHTML = tmp.innerHTML; return }
    rows.forEach((row, i) => {
      row.querySelector('i').style.cssText = fresh[i].querySelector('i').style.cssText
      row.querySelector('.val').textContent = fresh[i].querySelector('.val').textContent
    })
    const hostLabel = root.querySelector('.ic-row.host .grow')
    if (hostLabel && state.host) hostLabel.textContent = state.host.hostname
  }

  on('ui', (patch) => {
    if ('infoCard' in patch) {
      render()
      if (state.ui.infoCard) refreshQuotas(false)
    }
  })
  on('host', renderHost)
  on('quotas', renderQuotasOnly)
  on('providers', renderQuotasOnly)
  on('settings', render)
  on('projects', render)
  on('trust', render)
  on('route', () => { addingScript = false; render() })
  on('active', render)
  on('locale', render)

  // Close when clicking outside on small screens.
  document.addEventListener('pointerdown', (e) => {
    if (!state.ui.infoCard || innerWidth > 680) return
    if (root.contains(e.target) || e.target.closest('[data-act="infoCard"], [data-host], [data-act="telemetry"]')) return
    setUI({ infoCard: false })
  })

  render()
}
