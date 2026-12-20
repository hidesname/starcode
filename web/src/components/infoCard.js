// src/components/infoCard.js — floating top-right #141414 card: hostname,
// Open in File Explorer, project scripts (add + run), model quota bars and
// live CPU / Memory / Disk telemetry.

import { state, on, setUI, contextProject, contextCwd, isWorkspaceTrusted } from '../core/store.js'
import { openExplorer, fileManagerName, addScript, runTerminal, setWorkspaceTrusted } from '../core/actions.js'
import { icon, esc, toast } from '../core/util.js'

export function mountInfoCard(root) {
  let addingScript = false

  root.addEventListener('click', async (e) => {
    const b = e.target.closest('[data-act]')
    if (!b) return
    const act = b.dataset.act
    if (act === 'explorer') openExplorer(contextCwd())
    else if (act === 'toggle-trust') {
      const cwd = contextCwd()
      if (cwd) await setWorkspaceTrusted(cwd, !isWorkspaceTrusted(cwd))
    } else if (act === 'add-script') {
      if (!contextProject()) { toast('Open a project thread to add scripts'); return }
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
      toast(`Added script “${name}”`, 'ok')
    } catch (err) {
      toast(`Could not add script: ${err.message}`, 'error')
      form.querySelector('[type="submit"]').disabled = false
    }
  })

  function quotaRows() {
    const withQuota = state.providers.filter((p) => p.enabled && p.quotaPercent != null)
    if (!withQuota.length) return `<p class="ic-empty">No quota data reported by your providers.</p>`
    return withQuota.map((p) => meterRow(p.name, p.quotaPercent / 100, `${p.quotaPercent}%`)).join('')
  }

  function meterRow(label, frac, value, host = false) {
    const v = Math.max(0, Math.min(1, frac || 0))
    return `<div class="meter-row${host ? ' host' : ''}">
      <span class="lbl" title="${esc(label)}">${esc(label)}</span>
      <span class="meter"><i style="--v:${v.toFixed(4)}"></i></span>
      <span class="val">${esc(value)}</span>
    </div>`
  }

  function hostRows() {
    const h = state.host
    if (!h) return `<p class="ic-empty">Waiting for host telemetry…</p>`
    const gb = (n) => (n >= 100 ? Math.round(n) : n.toFixed(n >= 10 ? 1 : 2)).toString()
    return [
      meterRow('CPU', h.cpuPercent / 100, `${Math.round(h.cpuPercent)}%`, true),
      meterRow('Memory', h.memoryTotalGb ? h.memoryUsedGb / h.memoryTotalGb : 0, `${gb(h.memoryUsedGb)} / ${gb(h.memoryTotalGb)} GB`, true),
      meterRow('Disk', h.diskTotalGb ? h.diskUsedGb / h.diskTotalGb : 0, `${gb(h.diskUsedGb)} / ${gb(h.diskTotalGb)} GB`, true),
    ].join('')
  }

  function scriptsBlock() {
    const p = contextProject()
    let html = ''
    if (p && p.scripts.length) {
      html += p.scripts.map((s) => `
        <div class="script-row">
          <span class="grow"><span class="truncate" style="display:block">${esc(s.name)}</span><span class="cmd">${esc(s.command)}</span></span>
          <button type="button" class="icon-btn xs" data-act="run-script" data-id="${esc(s.id)}" title="Run ${esc(s.name)}" aria-label="Run script">${icon('player-play')}</button>
        </div>`).join('')
    }
    if (addingScript && p) {
      html += `<form class="ic-form" data-script-form autocomplete="off">
        <input class="input" name="name" placeholder="Name (e.g. Dev server)" spellcheck="false" />
        <input class="input mono" name="command" placeholder="npm run dev" spellcheck="false" />
        <div class="row">
          <button type="button" class="btn sm btn-ghost" data-act="cancel-script">Cancel</button>
          <button type="submit" class="btn sm btn-light">Add script</button>
        </div>
      </form>`
    }
    return html
  }

  function render() {
    if (!state.ui.infoCard) { root.classList.add('hidden'); root.innerHTML = ''; return }
    // Preserve in-progress form input across live telemetry re-renders.
    const form = root.querySelector('[data-script-form]')
    const saved = form ? { name: form.elements.name.value, command: form.elements.command.value, focus: document.activeElement?.name } : null

    root.classList.remove('hidden')
    const p = contextProject()
    const cwd = contextCwd()
    const trusted = cwd ? isWorkspaceTrusted(cwd) : false
    const showHost = state.settings ? state.settings.showHostTelemetry !== false : true
    root.innerHTML = `<div class="ic">
      <div class="ic-row host" title="${esc(state.host?.os || '')}">${icon('device-desktop')}<span class="grow truncate">${esc(state.host?.hostname || 'Local host')}</span></div>
      <button type="button" class="ic-row" data-act="explorer" title="${esc(cwd || 'Open the workspace folder')}">${icon('folder-open')}<span class="grow truncate">Open in ${esc(fileManagerName())}</span></button>
      ${cwd ? `<button type="button" class="ic-row" data-act="toggle-trust" title="${trusted ? 'Project rules & skills are trusted for this folder (click to revoke)' : 'Click to trust project rules (AGENTS.md / CLAUDE.md / skills)'}">${icon(trusted ? 'circle-check' : 'shield-lock')}<span class="grow truncate">${trusted ? 'Workspace trusted' : 'Trust workspace rules'}</span><span class="badge ${trusted ? 'ok' : ''}">${trusted ? 'On' : 'Off'}</span></button>` : ''}
      <button type="button" class="ic-row quiet" data-act="add-script" ${p ? '' : 'title="Open a project thread to add scripts"'}>${icon('plus')}<span class="grow truncate">Add project script</span></button>
      ${scriptsBlock()}
      <div class="ic-sep"></div>
      <div class="ic-section">${quotaRows()}</div>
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

  on('ui', (patch) => { if ('infoCard' in patch) render() })
  on('host', renderHost)
  on('providers', render)
  on('settings', render)
  on('projects', render)
  on('trust', render)
  on('route', () => { addingScript = false; render() })
  on('active', render)

  // Close when clicking outside on small screens.
  document.addEventListener('pointerdown', (e) => {
    if (!state.ui.infoCard || innerWidth > 680) return
    if (root.contains(e.target) || e.target.closest('[data-act="infoCard"], [data-host], [data-act="telemetry"]')) return
    setUI({ infoCard: false })
  })

  render()
}
