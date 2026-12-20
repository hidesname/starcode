// src/components/modals/subagentModal.js — Interactive live Subagent Chat Inspector.
// Lets the user inspect inside any delegated subagent's own conversation (task prompt,
// thinking steps, live tool calls with expandable inputs/outputs, streaming replies,
// and final report) — updating in real time while the subagent is running.

import { state, on, providerById } from '../../core/store.js'
import { api } from '../../core/api.js'
import { renderMarkdown } from '../../core/markdown.js'
import { icon, esc, el, fmtNum, fmtClock } from '../../core/util.js'
import { modelLogoHtml } from '../../lib/modelLogos.js'
import { openModal } from './modal.js'

let activeClose = null

function toolGlyph(name) {
  const n = String(name || '').toLowerCase()
  if (n.includes('search_web') || n.includes('web')) return 'world'
  if (n.includes('read') || n.includes('view')) return 'file-text'
  if (n.includes('edit') || n.includes('write') || n.includes('patch')) return 'file-diff'
  if (n.includes('command') || n.includes('shell') || n.includes('exec') || n.includes('bash')) return 'terminal-2'
  if (n.includes('grep') || n.includes('glob') || n.includes('find') || n.includes('list')) return 'search'
  return 'cpu'
}

function fmtDur(ms) {
  if (!Number.isFinite(ms) || ms <= 0) return ''
  if (ms < 1000) return `${(ms / 1000).toFixed(1)}s`
  const secs = ms / 1000
  if (secs < 60) return `${secs.toFixed(1)}s`
  const m = Math.floor(secs / 60)
  const s = Math.floor(secs % 60)
  return s ? `${m}m ${s}s` : `${m}m`
}

function roleMonogram(role, agentType) {
  const words = String(role || '').trim().split(/[\s\-_/]+/).filter(Boolean)
  if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase()
  if (words.length === 1 && words[0].length >= 2) return words[0].slice(0, 2).toUpperCase()
  return agentType === 'worker' ? 'WK' : 'RS'
}

export function renderSubagentEntriesHtml(entries, fallback = {}) {
  const list = Array.isArray(entries) && entries.length ? entries : []
  if (!list.length) {
    const bits = []
    if (fallback.prompt) {
      bits.push(`<div class="sub-chat-prompt"><div class="sub-chat-k">Task</div><div class="sub-chat-prompt-text">${esc(fallback.prompt)}</div></div>`)
    }
    if (Array.isArray(fallback.childSteps) && fallback.childSteps.length) {
      bits.push(`<div class="sub-chat-tools-fallback">${fallback.childSteps.map((line) => `<div class="sub-child-row"><span class="work-dot"></span><span>${esc(line)}</span></div>`).join('')}</div>`)
    }
    if (fallback.output) {
      bits.push(`<div class="sub-chat-msg"><div class="sub-chat-k">Report</div><div class="prose">${renderMarkdown(fallback.output)}</div></div>`)
    } else if (fallback.running) {
      bits.push(`<div class="sub-chat-empty"><span class="work-spin"></span><span>Subagent is working in its own context…</span></div>`)
    } else {
      bits.push(`<div class="sub-chat-empty">No detailed transcript captured for this subagent.</div>`)
    }
    return bits.join('')
  }

  return list.map((e, idx) => {
    const ts = e.timestamp ? `<span class="sub-chat-ts num">${esc(fmtClock(e.timestamp))}</span>` : ''
    if (e.kind === 'prompt') {
      return `<div class="sub-chat-prompt">
        <div class="sub-chat-row-head"><span class="sub-chat-k">${esc(e.title || 'Task')}</span>${ts}</div>
        <div class="sub-chat-prompt-text">${esc(e.text)}</div>
      </div>`
    }
    if (e.kind === 'thinking') {
      const preview = String(e.text || '').replace(/\s+/g, ' ').trim()
      const short = preview.length > 120 ? preview.slice(0, 119) + '…' : preview
      return `<details class="sub-chat-think" data-sub-idx="${idx}">
        <summary>
          ${icon('brain', 'ti-xs')}
          <span class="sub-think-lbl">Thinking</span>
          <span class="sub-think-preview truncate">${esc(short)}</span>
          ${ts}
        </summary>
        <div class="sub-chat-think-body">${esc(e.text)}</div>
      </details>`
    }
    if (e.kind === 'tool') {
      const st = e.status || 'completed'
      const isRun = st === 'running'
      const isFail = st === 'failed'
      const glyph = toolGlyph(e.title)
      const right = isRun
        ? `<span class="work-spin" aria-label="Running"></span>`
        : isFail
          ? `<span class="badge danger">Failed</span>`
          : `<span class="sub-done-ic">${icon('check', 'ti-xs')}</span>`
      const hasBody = !!(e.input || e.output)
      return `<details class="sub-chat-tool${isRun ? ' is-running' : ''}${isFail ? ' is-failed' : ''}" data-sub-idx="${idx}">
        <summary>
          ${icon(glyph, 'ti-xs')}
          <span class="sub-tool-name">${esc(e.title)}</span>
          <span class="sub-tool-arg truncate">${esc(e.text)}</span>
          <span class="grow"></span>
          ${ts}
          ${right}
        </summary>
        ${hasBody ? `<div class="sub-chat-tool-body">
          ${e.input ? `<div class="sub-chat-k">Input</div><pre class="sub-chat-pre">${esc(e.input)}</pre>` : ''}
          ${e.output ? `<div class="sub-chat-k">Output</div><pre class="sub-chat-pre">${esc(e.output)}</pre>` : ''}
        </div>` : `<div class="sub-chat-tool-body muted">No input/output captured yet.</div>`}
      </details>`
    }
    if (e.kind === 'error') {
      return `<div class="sub-chat-err">${icon('alert-triangle', 'ti-xs')}<span>${esc(e.text)}</span></div>`
    }
    const isReport = String(e.title || '').toLowerCase().includes('report')
    return `<div class="sub-chat-msg${isReport ? ' is-report' : ''}">
      <div class="sub-chat-row-head">
        <span class="sub-chat-k">${esc(e.title || 'Assistant')}</span>
        ${e.status === 'running' ? `<span class="badge info">Streaming…</span>` : ''}
        ${ts}
      </div>
      <div class="prose">${renderMarkdown(e.text || '')}</div>
    </div>`
  }).join('')
}

export function openSubagentModal({ messageId, stepId, initialStep, modelFallback = '' }) {
  if (activeClose) {
    activeClose()
    activeClose = null
  }

  let currentStep = initialStep
  let liveFetched = null
  let pollTimer = null
  let unsub = null
  let modal = null
  const openIndices = new Set()

  const box = el(`<div class="modal sub-modal"></div>`)

  function latestStepFromStore() {
    const msgs = state.detail?.messages || []
    const m = msgs.find((x) => x.id === messageId)
    const found = m?.toolSteps?.find((s) => s.id === stepId)
    return found || currentStep
  }

  function mergedView() {
    const s = latestStepFromStore()
    currentStep = s
    const sub = { ...(s?.subagent || {}) }
    let status = s?.status || 'completed'
    let output = s?.output || null
    let durationMs = s?.durationMs || null

    if (liveFetched) {
      if (liveFetched.entries?.length) sub.entries = liveFetched.entries
      if (liveFetched.toolCount != null) sub.toolCount = liveFetched.toolCount
      if (liveFetched.childSteps?.length) sub.childSteps = liveFetched.childSteps
      sub.currentAction = liveFetched.currentAction || null
      if (liveFetched.model && !sub.modelLabel) {
        sub.modelId = liveFetched.model
        sub.modelLabel = liveFetched.model
      }
      if (liveFetched.inputTokens != null) sub.inputTokens = liveFetched.inputTokens
      if (liveFetched.outputTokens != null) sub.outputTokens = liveFetched.outputTokens
      if (liveFetched.finalReport) output = liveFetched.finalReport
      if (liveFetched.isFailed) status = 'failed'
      else if (liveFetched.isDone) status = 'completed'
      else status = 'running'
      if (liveFetched.durationMs) durationMs = liveFetched.durationMs
    }
    return { step: s, sub, status, output, durationMs }
  }

  async function refreshTranscript() {
    const { sub } = mergedView()
    if (!sub.conversationId) return
    try {
      liveFetched = await api.subagentTranscript(sub.conversationId)
      render()
    } catch {
      // ignore transient 404 while agy initializes transcript file
    }
  }

  function render() {
    const scroller = box.querySelector('.sub-modal-body')
    const prevScroll = scroller ? scroller.scrollTop : null
    const wasAtBottom = !scroller || (scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop < 36)

    // Preserve user-expanded thinking/tool disclosures across live updates
    box.querySelectorAll('details[data-sub-idx]').forEach((d) => {
      const i = Number(d.dataset.subIdx)
      if (d.open) openIndices.add(i)
      else openIndices.delete(i)
    })

    const { sub, status, output, durationMs } = mergedView()
    const running = status === 'running'
    const failed = status === 'failed'
    const prov = sub.providerId ? providerById(sub.providerId) : null
    const modelId = sub.modelId || modelFallback || ''
    const modelLbl = sub.modelLabel || modelFallback || 'Subagent'
    const role = sub.role || currentStep?.summary || 'Subagent'
    const mono = roleMonogram(role, sub.agentType)
    const modeLbl = sub.agentType === 'worker' ? 'Worker' : (sub.agentType || 'Research')
    const dur = fmtDur(durationMs)
    const tokText = (sub.inputTokens != null || sub.outputTokens != null)
      ? `${fmtNum(sub.inputTokens || 0)} in · ${fmtNum(sub.outputTokens || 0)} out`
      : ''

    const statusPill = running
      ? `<span class="badge info"><span class="work-spin" style="width:10px;height:10px"></span>Running</span>`
      : failed
        ? `<span class="badge danger">Failed</span>`
        : `<span class="badge ok">Completed</span>`

    const entriesHtml = renderSubagentEntriesHtml(sub.entries, {
      prompt: sub.fullPrompt || sub.promptPreview,
      childSteps: sub.childSteps,
      output,
      running,
    })

    box.innerHTML = `
      <div class="modal-head sub-modal-head">
        <div class="sub-modal-head-left">
          <span class="sub-avatar sub-avatar-lg">
            ${modelLogoHtml(modelId, modelLbl, prov, 'brand-logo-md')}
            <span class="sub-monogram" aria-hidden="true">${esc(mono)}</span>
          </span>
          <div class="min-w-0">
            <div class="sub-modal-title-row">
              <h2 class="modal-title truncate">${esc(role)}</h2>
              ${statusPill}
            </div>
            <div class="sub-modal-meta">
              <span class="sub-detail-pill">${esc(modeLbl)}</span>
              ${modelLbl ? `<span class="sub-detail-pill">${esc(modelLbl)}</span>` : ''}
              ${sub.toolCount ? `<span class="sub-detail-pill num">${sub.toolCount} tool call${sub.toolCount === 1 ? '' : 's'}</span>` : ''}
              ${dur ? `<span class="sub-detail-pill num">${esc(dur)}</span>` : ''}
              ${tokText ? `<span class="sub-detail-pill num">${esc(tokText)}</span>` : ''}
            </div>
          </div>
        </div>
        <div class="sub-modal-actions">
          ${sub.conversationId ? `<button type="button" class="btn sm btn-ghost" data-sub-refresh title="Reload live transcript">${icon('refresh', 'ti-xs')}Refresh</button>` : ''}
          <button type="button" class="close-orb" data-sub-close aria-label="Close">${icon('x')}</button>
        </div>
      </div>
      ${running && sub.currentAction ? `<div class="sub-modal-livebar"><span class="work-spin"></span><span class="truncate">${esc(sub.currentAction)}</span></div>` : ''}
      <div class="sub-modal-body">${entriesHtml}</div>`

    box.querySelectorAll('details[data-sub-idx]').forEach((d) => {
      if (openIndices.has(Number(d.dataset.subIdx))) d.open = true
    })

    const nextScroller = box.querySelector('.sub-modal-body')
    if (nextScroller) {
      if (running && wasAtBottom) nextScroller.scrollTop = nextScroller.scrollHeight
      else if (prevScroll != null) nextScroller.scrollTop = prevScroll
    }
  }

  box.addEventListener('click', (e) => {
    if (e.target.closest('[data-sub-close]')) { modal?.close(); return }
    if (e.target.closest('[data-sub-refresh]')) { refreshTranscript(); return }
  })

  unsub = on('message:update', (ev) => {
    if (ev?.id === messageId) render()
  })

  render()
  modal = openModal(box, {
    label: 'Subagent Chat',
    onClose: () => {
      clearInterval(pollTimer)
      if (unsub) unsub()
      activeClose = null
    },
  })
  activeClose = () => modal?.close()

  // Immediately pull latest agy transcript if conversationId is available and keep polling while running.
  const { sub, status } = mergedView()
  if (sub.conversationId) {
    refreshTranscript()
    if (status === 'running') {
      pollTimer = setInterval(() => {
        const cur = mergedView()
        if (cur.status !== 'running') {
          clearInterval(pollTimer)
          return
        }
        refreshTranscript()
      }, 1200)
    }
  }
}
