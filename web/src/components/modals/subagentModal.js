// src/components/modals/subagentModal.js — Interactive live Subagent Chat Inspector.
// Lets the user inspect inside any delegated subagent's own conversation (task prompt,
// thinking steps, live tool calls with expandable inputs/outputs, streaming replies,
// and final report) — updating in real time while the subagent is running.

import { state, on, providerById } from '../../core/store.js'
import { api } from '../../core/api.js'
import { renderMarkdown } from '../../core/markdown.js'
import { icon, esc, el } from '../../core/util.js'
import { t, tp, fmtDuration, fmtClock, fmtCompact } from '../../core/i18n.js'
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

function roleMonogram(role, agentType) {
  const words = String(role || '').trim().split(/[\s\-_/]+/).filter(Boolean)
  if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase()
  if (words.length === 1 && words[0].length >= 2) return words[0].slice(0, 2).toUpperCase()
  return agentType === 'worker' ? t('subagent.monogram.worker') : t('subagent.monogram.research')
}

export function renderSubagentEntriesHtml(entries, fallback = {}) {
  const list = Array.isArray(entries) && entries.length ? entries : []
  if (!list.length) {
    const bits = []
    if (fallback.prompt) {
      bits.push(`<div class="sub-chat-prompt"><div class="sub-chat-k">${esc(t('subagent.entry.task'))}</div><div class="sub-chat-prompt-text" dir="auto">${esc(fallback.prompt)}</div></div>`)
    }
    if (Array.isArray(fallback.childSteps) && fallback.childSteps.length) {
      bits.push(`<div class="sub-chat-tools-fallback">${fallback.childSteps.map((line) => `<div class="sub-child-row"><span class="work-dot"></span><span dir="auto">${esc(line)}</span></div>`).join('')}</div>`)
    }
    if (fallback.output) {
      bits.push(`<div class="sub-chat-msg"><div class="sub-chat-k">${esc(t('subagent.entry.report'))}</div><div class="prose" dir="auto">${renderMarkdown(fallback.output)}</div></div>`)
    } else if (fallback.running) {
      bits.push(`<div class="sub-chat-empty"><span class="work-spin"></span><span>${esc(t('subagent.empty.working'))}</span></div>`)
    } else {
      bits.push(`<div class="sub-chat-empty">${esc(t('subagent.empty.noTranscript'))}</div>`)
    }
    return bits.join('')
  }

  return list.map((e, idx) => {
    const ts = e.timestamp ? `<span class="sub-chat-ts num">${esc(fmtClock(e.timestamp))}</span>` : ''
    if (e.kind === 'prompt') {
      const promptTitle = !e.title || e.title === 'Task' ? t('subagent.entry.task') : e.title
      return `<div class="sub-chat-prompt">
        <div class="sub-chat-row-head"><span class="sub-chat-k">${esc(promptTitle)}</span>${ts}</div>
        <div class="sub-chat-prompt-text" dir="auto">${esc(e.text)}</div>
      </div>`
    }
    if (e.kind === 'thinking') {
      const preview = String(e.text || '').replace(/\s+/g, ' ').trim()
      const short = preview.length > 120 ? preview.slice(0, 119) + '…' : preview
      return `<details class="sub-chat-think" data-sub-idx="${idx}">
        <summary>
          ${icon('brain', 'ti-xs')}
          <span class="sub-think-lbl">${esc(t('subagent.entry.thinking'))}</span>
          <span class="sub-think-preview truncate" dir="auto">${esc(short)}</span>
          ${ts}
        </summary>
        <div class="sub-chat-think-body" dir="auto">${esc(e.text)}</div>
      </details>`
    }
    if (e.kind === 'tool') {
      const st = e.status || 'completed'
      const isRun = st === 'running'
      const isFail = st === 'failed'
      const glyph = toolGlyph(e.title)
      const right = isRun
        ? `<span class="work-spin" aria-label="${esc(t('subagent.status.running'))}"></span>`
        : isFail
          ? `<span class="badge danger">${esc(t('subagent.status.failed'))}</span>`
          : `<span class="sub-done-ic">${icon('check', 'ti-xs')}</span>`
      const hasBody = !!(e.input || e.output)
      return `<details class="sub-chat-tool${isRun ? ' is-running' : ''}${isFail ? ' is-failed' : ''}" data-sub-idx="${idx}">
        <summary>
          ${icon(glyph, 'ti-xs')}
          <span class="sub-tool-name" dir="ltr">${esc(e.title)}</span>
          <span class="sub-tool-arg truncate" dir="ltr">${esc(e.text)}</span>
          <span class="grow"></span>
          ${ts}
          ${right}
        </summary>
        ${hasBody ? `<div class="sub-chat-tool-body">
          ${e.input ? `<div class="sub-chat-k">${esc(t('subagent.entry.input'))}</div><pre class="sub-chat-pre" dir="ltr">${esc(e.input)}</pre>` : ''}
          ${e.output ? `<div class="sub-chat-k">${esc(t('subagent.entry.output'))}</div><pre class="sub-chat-pre" dir="ltr">${esc(e.output)}</pre>` : ''}
        </div>` : `<div class="sub-chat-tool-body muted">${esc(t('subagent.empty.noIo'))}</div>`}
      </details>`
    }
    if (e.kind === 'error') {
      return `<div class="sub-chat-err">${icon('alert-triangle', 'ti-xs')}<span dir="auto">${esc(e.text)}</span></div>`
    }
    const rawTitle = String(e.title || '')
    const isReport = e.kind === 'report' || rawTitle.toLowerCase().includes('report')
    const displayTitle = !rawTitle
      ? t('subagent.entry.assistant')
      : rawTitle.toLowerCase() === 'report'
        ? t('subagent.entry.report')
        : rawTitle.toLowerCase() === 'assistant'
          ? t('subagent.entry.assistant')
          : rawTitle
    return `<div class="sub-chat-msg${isReport ? ' is-report' : ''}">
      <div class="sub-chat-row-head">
        <span class="sub-chat-k">${esc(displayTitle)}</span>
        ${e.status === 'running' ? `<span class="badge info">${esc(t('subagent.status.streaming'))}</span>` : ''}
        ${ts}
      </div>
      <div class="prose" dir="auto">${renderMarkdown(e.text || '')}</div>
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
  let unsubLocale = null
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
    const modelLbl = sub.modelLabel || modelFallback || t('subagent.fallbackName')
    const role = sub.role || currentStep?.summary || t('subagent.fallbackName')
    const mono = roleMonogram(role, sub.agentType)
    const modeLbl = sub.agentType === 'worker'
      ? t('subagent.mode.worker')
      : (!sub.agentType || sub.agentType === 'research' ? t('subagent.mode.research') : sub.agentType)
    const dur = durationMs > 0 ? fmtDuration(durationMs) : ''
    const tokText = (sub.inputTokens != null || sub.outputTokens != null)
      ? t('subagent.tokens', { input: fmtCompact(sub.inputTokens || 0), output: fmtCompact(sub.outputTokens || 0) })
      : ''

    const statusPill = running
      ? `<span class="badge info"><span class="work-spin" style="width:10px;height:10px"></span>${esc(t('subagent.status.running'))}</span>`
      : failed
        ? `<span class="badge danger">${esc(t('subagent.status.failed'))}</span>`
        : `<span class="badge ok">${esc(t('subagent.status.completed'))}</span>`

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
              <h2 class="modal-title truncate" dir="auto">${esc(role)}</h2>
              ${statusPill}
            </div>
            <div class="sub-modal-meta">
              <span class="sub-detail-pill">${esc(modeLbl)}</span>
              ${modelLbl ? `<span class="sub-detail-pill" dir="ltr">${esc(modelLbl)}</span>` : ''}
              ${sub.toolCount ? `<span class="sub-detail-pill num">${esc(tp('subagent.toolCalls', sub.toolCount))}</span>` : ''}
              ${dur ? `<span class="sub-detail-pill num">${esc(dur)}</span>` : ''}
              ${tokText ? `<span class="sub-detail-pill num">${esc(tokText)}</span>` : ''}
            </div>
          </div>
        </div>
        <div class="sub-modal-actions">
          ${sub.conversationId ? `<button type="button" class="btn sm btn-ghost" data-sub-refresh title="${esc(t('subagent.refreshTitle'))}">${icon('refresh', 'ti-xs')}${esc(t('common.refresh'))}</button>` : ''}
          <button type="button" class="close-orb" data-sub-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
        </div>
      </div>
      ${running && sub.currentAction ? `<div class="sub-modal-livebar"><span class="work-spin"></span><span class="truncate" dir="auto">${esc(sub.currentAction)}</span></div>` : ''}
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
  unsubLocale = on('locale', () => {
    modal?.setLabel(t('subagent.modalLabel'))
    render()
  })

  render()
  modal = openModal(box, {
    label: t('subagent.modalLabel'),
    onClose: () => {
      clearInterval(pollTimer)
      if (unsub) unsub()
      if (unsubLocale) unsubLocale()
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
