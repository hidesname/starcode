// src/components/modals/ownerModal.js — Private, hidden Owner Analytics Portal.
// Completely invisible to normal users; unlocked only via Ctrl+Shift+O or 5-clicking
// the Star Code version badge in Settings -> About. Stores the Owner Admin Key
// exclusively in the local OS Credential Vault via /api/owner/config.

import { api } from '../../core/api.js'
import { icon, esc, el, toast, armed } from '../../core/util.js'
import { openModal } from './modal.js'

let activeModal = null

function fmtNum(n) {
  return Number(n || 0).toLocaleString()
}

function fmtBytes(b) {
  if (!b) return '—'
  if (b >= 1024 * 1024) return `${(b / (1024 * 1024)).toFixed(1)} MB`
  if (b >= 1024) return `${(b / 1024).toFixed(0)} KB`
  return `${b} B`
}

function relTime(iso) {
  if (!iso) return '—'
  const diff = Math.max(0, Date.now() - Date.parse(iso))
  const m = Math.floor(diff / 60000)
  if (m < 1) return 'just now'
  if (m < 60) return `${m}m ago`
  const h = Math.floor(m / 60)
  if (h < 24) return `${h}h ago`
  return `${Math.floor(h / 24)}d ago`
}

function buildTrendSvg(daily) {
  if (!Array.isArray(daily) || !daily.length) {
    return `<div class="owner-empty">Connect your self-hosted telemetry server to view 30-day active &amp; new install trends.</div>`
  }
  const w = 860
  const h = 188
  const padL = 34
  const padR = 12
  const padT = 14
  const padB = 26
  const plotW = w - padL - padR
  const plotH = h - padT - padB
  const maxVal = Math.max(1, ...daily.map((d) => Math.max(d.active || 0, d.newInstalls || 0)))
  const step = daily.length > 1 ? plotW / (daily.length - 1) : plotW
  const xOf = (i) => padL + i * step
  const yOf = (v) => padT + plotH - ((v || 0) / maxVal) * plotH

  const pts = daily.map((d, i) => `${xOf(i).toFixed(1)},${yOf(d.active).toFixed(1)}`).join(' ')
  const area = `${padL},${padT + plotH} ${pts} ${xOf(daily.length - 1).toFixed(1)},${padT + plotH}`
  const barW = Math.max(4, Math.min(12, step * 0.4))
  const bars = daily
    .map((d, i) => {
      const bh = ((d.newInstalls || 0) / maxVal) * plotH
      return `<rect x="${(xOf(i) - barW / 2).toFixed(1)}" y="${(padT + plotH - bh).toFixed(1)}" width="${barW.toFixed(1)}" height="${bh.toFixed(1)}" rx="2" fill="rgba(52,211,153,0.45)"><title>${esc(d.date)}: ${fmtNum(d.newInstalls)} new</title></rect>`
    })
    .join('')

  const grid = [0, 0.5, 1]
    .map((f) => {
      const y = padT + plotH * (1 - f)
      const v = Math.round(maxVal * f)
      return `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${w - padR}" y2="${y.toFixed(1)}" stroke="rgba(255,255,255,0.06)" stroke-dasharray="3 4" />
              <text x="${padL - 7}" y="${(y + 4).toFixed(1)}" fill="#777" font-size="10.5" text-anchor="end">${v}</text>`
    })
    .join('')

  const xLabels = daily
    .map((d, i) =>
      i % 5 === 0 || i === daily.length - 1
        ? `<text x="${xOf(i).toFixed(1)}" y="${h - 6}" fill="#777" font-size="10.5" text-anchor="middle">${esc(String(d.date).slice(5))}</text>`
        : '',
    )
    .join('')

  const dots = daily
    .map(
      (d, i) =>
        `<circle cx="${xOf(i).toFixed(1)}" cy="${yOf(d.active).toFixed(1)}" r="3.5" fill="#529bff"><title>${esc(d.date)} — Active: ${fmtNum(d.active)}, New: ${fmtNum(d.newInstalls)}</title></circle>`,
    )
    .join('')

  return `<svg class="owner-chart-svg" viewBox="0 0 ${w} ${h}" role="img" aria-label="30-day active and new installs chart">
    <defs>
      <linearGradient id="ownerAreaGrad" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" stop-color="#529bff" stop-opacity="0.28"/>
        <stop offset="100%" stop-color="#529bff" stop-opacity="0.01"/>
      </linearGradient>
    </defs>
    ${grid}
    ${bars}
    <polygon points="${area}" fill="url(#ownerAreaGrad)" />
    <polyline points="${pts}" fill="none" stroke="#529bff" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" />
    ${dots}
    ${xLabels}
  </svg>`
}

function barsHtml(items, labelKey, fillCls = '') {
  if (!Array.isArray(items) || !items.length) {
    return `<div class="owner-empty">No telemetry data yet.</div>`
  }
  return `<div class="owner-bars">${items
    .slice(0, 7)
    .map(
      (it) => `<div class="owner-bar-row">
        <div class="owner-bar-top">
          <span class="mono">${esc(it[labelKey])}</span>
          <span class="num secondary">${fmtNum(it.count)} (${it.percent}%)</span>
        </div>
        <div class="owner-bar-track"><div class="owner-bar-fill ${fillCls}" style="width:${Math.max(3, it.percent)}%"></div></div>
      </div>`,
    )
    .join('')}</div>`
}

export function openOwnerPortal() {
  if (activeModal) return

  let config = null
  let stats = null
  let loading = true
  let saving = false
  let showConfig = false
  let urlDraft = ''
  let keyDraft = ''
  let errorMsg = ''

  const box = el(`<div class="modal owner-modal"></div>`)

  async function loadAll() {
    loading = true
    errorMsg = ''
    render()
    try {
      const [cfg, st] = await Promise.all([api.ownerConfig(), api.ownerStats()])
      config = cfg
      stats = st
      urlDraft = cfg.serverUrl || ''
      if (!cfg.unlocked) showConfig = true
    } catch (err) {
      errorMsg = err.message || 'Could not load owner analytics'
    } finally {
      loading = false
      render()
    }
  }

  async function saveConnection() {
    if (saving) return
    const url = urlDraft.trim()
    const key = keyDraft.trim()
    if (url && !/^https?:\/\//i.test(url)) {
      errorMsg = 'Server URL must start with https:// or http://'
      render()
      return
    }
    saving = true
    errorMsg = ''
    render()
    try {
      config = await api.saveOwnerConfig(url, key || null)
      keyDraft = ''
      showConfig = false
      stats = await api.ownerStats()
      if (stats?.telemetryError) {
        toast(stats.telemetryError, 'error', 4500)
      } else {
        toast(stats?.connected ? 'Connected to Owner Telemetry server' : 'Owner settings saved', 'ok')
      }
    } catch (err) {
      errorMsg = err.message || 'Failed to save owner settings'
    } finally {
      saving = false
      render()
    }
  }

  function render() {
    const gh = stats?.github || {}
    const telem = stats?.telemetry || null
    const kpis = telem?.kpis || {}
    const connected = !!stats?.connected
    const totalDownloads = gh.totalDownloads ?? kpis.totalDownloads ?? 0
    const stars = gh.stars ?? kpis.stars ?? 0
    const forks = gh.forks ?? kpis.forks ?? 0
    const issues = gh.openIssues ?? kpis.openIssues ?? 0
    const releases = Array.isArray(gh.releases) && gh.releases.length ? gh.releases : (telem?.github?.releases || [])

    box.innerHTML = `
      <div class="modal-head owner-head">
        <div class="owner-head-left">
          <span class="owner-mark">${icon('layout-dashboard')}</span>
          <div>
            <h2 class="modal-title">Owner Analytics</h2>
            <div class="owner-sub">
              <span class="badge ${connected ? 'ok' : ''}">${connected ? 'VPS connected' : 'GitHub only'}</span>
              <span class="mono secondary">${esc(config?.repo || stats?.repo || 'hidesname/starcode')}</span>
              ${telem?.generatedAt ? `<span class="secondary">· Updated ${esc(relTime(telem.generatedAt))}</span>` : ''}
            </div>
          </div>
        </div>
        <div class="owner-head-actions">
          ${config?.serverUrl ? `<a class="btn sm btn-ghost" href="${esc(config.serverUrl.replace(/\/+$/, '') + '/owner')}" target="_blank" rel="noopener noreferrer">${icon('world', 'ti-xs')}Web dashboard</a>` : ''}
          <button type="button" class="btn sm btn-ghost" data-ow="toggle-cfg">${icon('settings', 'ti-xs')}${showConfig ? 'Hide setup' : 'Configure'}</button>
          <button type="button" class="btn sm btn-ghost" data-ow="refresh" ${loading ? 'disabled' : ''}>${icon('refresh', 'ti-xs')}Refresh</button>
          <button type="button" class="close-orb" data-ow="close" aria-label="Close">${icon('x')}</button>
        </div>
      </div>

      <div class="owner-body">
        ${showConfig ? `
          <form class="owner-config-card" data-ow-form autocomplete="off">
            <div class="owner-cfg-title">Connect your private self-hosted VPS</div>
            <p class="owner-cfg-sub">Enter the URL of your <code>services/owner-telemetry</code> instance and your secret <code>OWNER_ADMIN_KEY</code>. The key is stored only in your local OS credential vault and never pushed to GitHub.</p>
            <div class="owner-cfg-grid">
              <div class="field">
                <label for="ow-url">Telemetry server URL</label>
                <input id="ow-url" class="input mono" data-ow-url value="${esc(urlDraft)}" placeholder="https://stats.yourdomain.com" spellcheck="false" />
              </div>
              <div class="field">
                <label for="ow-key">Owner Admin Key</label>
                <input id="ow-key" class="input mono" type="password" data-ow-key value="${esc(keyDraft)}" placeholder="${config?.hasAdminKey ? 'Stored in OS vault — leave blank to keep' : 'Paste OWNER_ADMIN_KEY…'}" autocomplete="new-password" spellcheck="false" />
              </div>
            </div>
            ${errorMsg ? `<div class="owner-err">${esc(errorMsg)}</div>` : ''}
            <div class="owner-cfg-actions">
              ${config?.unlocked ? `<button type="button" class="btn sm btn-danger" data-ow="clear" ${saving ? 'disabled' : ''}>${icon('trash', 'ti-xs')}Disconnect &amp; wipe key</button>` : ''}
              <span class="grow"></span>
              <button type="button" class="btn sm btn-ghost" data-ow="skip">View GitHub stats only</button>
              <button type="submit" class="btn sm btn-light" ${saving ? 'disabled' : ''}>${saving ? 'Connecting…' : 'Save & Connect'}</button>
            </div>
          </form>
        ` : ''}

        ${stats?.telemetryError && !showConfig ? `<div class="owner-warn">${icon('alert-triangle', 'ti-xs')}<span>${esc(stats.telemetryError)}</span></div>` : ''}

        ${loading && !stats ? `<div class="owner-loading">Loading live analytics…</div>` : `
          <div class="owner-kpi-grid">
            <div class="owner-kpi">
              <div class="owner-kpi-lbl">GitHub Downloads</div>
              <div class="owner-kpi-val num">${fmtNum(totalDownloads)}</div>
              <div class="owner-kpi-sub">${releases.length} release${releases.length === 1 ? '' : 's'}</div>
            </div>
            <div class="owner-kpi">
              <div class="owner-kpi-lbl">Unique Installs</div>
              <div class="owner-kpi-val num">${telem ? fmtNum(kpis.totalInstalls) : '—'}</div>
              <div class="owner-kpi-sub">${telem ? `+${fmtNum(kpis.newToday)} today · +${fmtNum(kpis.new7d)} 7d` : 'Connect VPS to track'}</div>
            </div>
            <div class="owner-kpi">
              <div class="owner-kpi-lbl">Active Now (6h)</div>
              <div class="owner-kpi-val num">${telem ? fmtNum(kpis.activeNow) : '—'}</div>
              <div class="owner-kpi-sub">${telem ? `${fmtNum(kpis.active15m)} in last 15m` : '6h heartbeat window'}</div>
            </div>
            <div class="owner-kpi">
              <div class="owner-kpi-lbl">DAU / WAU / MAU</div>
              <div class="owner-kpi-val num">${telem ? `${fmtNum(kpis.dau)} / ${fmtNum(kpis.wau)} / ${fmtNum(kpis.mau)}` : '—'}</div>
              <div class="owner-kpi-sub">1d / 7d / 30d active</div>
            </div>
            <div class="owner-kpi">
              <div class="owner-kpi-lbl">GitHub Repo</div>
              <div class="owner-kpi-val num">★ ${fmtNum(stars)}</div>
              <div class="owner-kpi-sub">${fmtNum(forks)} forks · ${fmtNum(issues)} issues</div>
            </div>
          </div>

          <div class="owner-panel">
            <div class="owner-panel-head">
              <div>
                <div class="owner-panel-title">30-Day Active &amp; New Installs</div>
                <div class="owner-panel-sub">Unique anonymous installs per UTC day</div>
              </div>
              <div class="owner-legend">
                <span><i style="background:#529bff"></i>Daily Active</span>
                <span><i style="background:#34d399"></i>New Installs</span>
              </div>
            </div>
            <div class="owner-chart">${buildTrendSvg(telem?.daily30d)}</div>
          </div>

          <div class="owner-split-3">
            <div class="owner-panel">
              <div class="owner-panel-title">Version Adoption</div>
              ${barsHtml(telem?.versions, 'version')}
            </div>
            <div class="owner-panel">
              <div class="owner-panel-title">OS &amp; Architecture</div>
              ${barsHtml(telem?.os, 'label', 'green')}
            </div>
            <div class="owner-panel">
              <div class="owner-panel-title">Update Channels</div>
              ${barsHtml(telem?.channels, 'channel', 'amber')}
            </div>
          </div>

          <div class="owner-panel">
            <div class="owner-panel-head">
              <div class="owner-panel-title">GitHub Releases &amp; Downloads</div>
              <span class="secondary num" style="font-size:12px">${fmtNum(totalDownloads)} total downloads</span>
            </div>
            ${releases.length ? `
              <div class="owner-table-wrap">
                <table class="owner-table">
                  <thead><tr><th>Release</th><th>Channel</th><th>Published</th><th>Downloads</th><th>Assets</th></tr></thead>
                  <tbody>
                    ${releases.map((r) => `
                      <tr>
                        <td><a class="mono owner-link" href="${esc(r.url || '#')}" target="_blank" rel="noopener noreferrer">${esc(r.tag)}</a></td>
                        <td><span class="badge ${r.prerelease ? 'warn' : 'ok'}">${r.prerelease ? 'Nightly' : 'Stable'}</span></td>
                        <td class="secondary">${r.publishedAt ? esc(String(r.publishedAt).slice(0, 10)) : '—'}</td>
                        <td class="num" style="font-weight:600">${fmtNum(r.downloads)}</td>
                        <td class="secondary">${(r.assets || []).map((a) => `${esc(a.name)} (${fmtNum(a.downloads)}, ${fmtBytes(a.size)})`).join(' · ') || '—'}</td>
                      </tr>`).join('')}
                  </tbody>
                </table>
              </div>` : `<div class="owner-empty">No GitHub Releases published yet. Push a <code>v*</code> tag or push to <code>main</code> to trigger automated builds.</div>`}
          </div>

          ${telem ? `
            <div class="owner-panel">
              <div class="owner-panel-head">
                <div class="owner-panel-title">Recent Anonymous Heartbeats</div>
                <span class="secondary" style="font-size:12px">Masked random UUIDs — zero PII</span>
              </div>
              ${(telem.recentInstalls || []).length ? `
                <div class="owner-table-wrap">
                  <table class="owner-table">
                    <thead><tr><th>Install ID</th><th>Version</th><th>Platform</th><th>Channel</th><th>Pings</th><th>Last Seen</th></tr></thead>
                    <tbody>
                      ${telem.recentInstalls.slice(0, 15).map((r) => `
                        <tr>
                          <td class="mono">${esc(r.installId)}</td>
                          <td class="mono">${esc(r.version)}</td>
                          <td class="secondary">${esc(r.os)} / ${esc(r.arch)}</td>
                          <td><span class="badge ${r.channel === 'nightly' ? 'warn' : 'ok'}">${esc(r.channel)}</span></td>
                          <td class="num">${fmtNum(r.pings)}</td>
                          <td class="secondary">${esc(relTime(r.lastSeen))}</td>
                        </tr>`).join('')}
                    </tbody>
                  </table>
                </div>` : `<div class="owner-empty">Waiting for the first anonymous heartbeat.</div>`}
            </div>
          ` : ''}
        `}
      </div>`
  }

  box.addEventListener('input', (e) => {
    if (e.target.matches('[data-ow-url]')) urlDraft = e.target.value
    else if (e.target.matches('[data-ow-key]')) keyDraft = e.target.value
  })

  box.addEventListener('submit', (e) => {
    if (e.target.matches('[data-ow-form]')) {
      e.preventDefault()
      saveConnection()
    }
  })

  box.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-ow]')
    if (!btn) return
    const act = btn.dataset.ow
    if (act === 'close') activeModal?.close()
    else if (act === 'refresh') loadAll()
    else if (act === 'toggle-cfg') { showConfig = !showConfig; render() }
    else if (act === 'skip') { showConfig = false; render() }
    else if (act === 'clear') {
      if (!armed(btn, 'Confirm wipe')) return
      api.clearOwnerConfig().then((cfg) => {
        config = cfg
        urlDraft = ''
        keyDraft = ''
        toast('Owner key removed from local vault', 'ok')
        loadAll()
      }).catch((err) => toast(`Could not clear: ${err.message}`, 'error'))
    }
  })

  render()
  activeModal = openModal(box, {
    label: 'Owner Analytics',
    onClose: () => { activeModal = null },
  })
  loadAll()
}
