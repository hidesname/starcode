// src/components/chat.js — hero (new thread) state and the open-canvas
// active thread: user bubbles, T3-style live working banner & collapsed
// activity log, unboxed AI prose, code blocks with copy, inline approvals.

import { state, on, activeSummary, contextProject, contextCwd, providerById, isWorkspaceTrusted, isChatMode, isChatThread } from '../core/store.js'
import { decide, send, forkThread, setWorkspaceTrusted } from '../core/actions.js'
import { api } from '../core/api.js'
import { renderMarkdown } from '../core/markdown.js'
import { icon, esc, el, frame, copyText } from '../core/util.js'
import {
  t, tp, fmtElapsed, fmtDuration, fmtCurrency, fmtCompact, fmtDateTime, fmtClock, fmtTps, fmtList, bidiLtr,
} from '../core/i18n.js'
import { modelLogoHtml } from '../lib/modelLogos.js'
import { openSubagentModal, renderSubagentEntriesHtml } from './modals/subagentModal.js'

const PLAN_APPROVAL_PROMPT = 'Approved — please execute the plan above step by step and verify your changes.' // i18n-ignore: model-facing

function shortPath(raw) {
  if (!raw) return ''
  let text = String(raw).trim()
  const cwd = contextCwd()
  if (cwd) {
    const normCwd = cwd.replace(/\\/g, '/').replace(/\/+$/, '')
    const normText = text.replace(/\\/g, '/')
    if (normText.toLowerCase() === normCwd.toLowerCase()) {
      const parts = normCwd.split('/')
      return parts[parts.length - 1] || normCwd
    }
    if (normText.toLowerCase().startsWith(normCwd.toLowerCase() + '/')) {
      return normText.slice(normCwd.length + 1)
    }
    return normText
  }
  return text.replace(/\\/g, '/')
}

function toolMeta(step) {
  let rawName = String(step.name || '').toLowerCase()
  // Unwrap lazy MCP invocations (`call_mcp_tool`) and MCP server prefixes (`mcp__star-ssh__`, `star-ssh.`, `star-ssh:`)
  if (rawName === 'call_mcp_tool' && step.input) {
    try {
      const parsed = JSON.parse(step.input)
      if (parsed?.ToolName) rawName = String(parsed.ToolName).toLowerCase()
    } catch { /* ignore */ }
  }
  const n = rawName.split('__').pop().split(/[:.]/).pop() || rawName
  const running = step.status === 'running'
  let ic = 'cpu'
  let verb = step.name || t('chat.tool.fallbackVerb')
  let rawSum = step.summary && step.summary !== step.name ? String(step.summary) : ''
  if (n === 'ssh_list_hosts') {
    ic = 'server'
    verb = t(running ? 'chat.tool.sshListHosts.running' : 'chat.tool.sshListHosts.done')
    rawSum = ''
  } else if (n === 'ssh_exec') {
    ic = 'server'
    verb = t(running ? 'chat.tool.sshExec.running' : 'chat.tool.sshExec.done')
    rawSum = rawSum.replace(/^SSH\s+/i, '')
  } else if (n === 'ssh_install') {
    ic = 'download'
    verb = t(running ? 'chat.tool.sshInstall.running' : 'chat.tool.sshInstall.done')
    rawSum = rawSum.replace(/^Install on\s+/i, '')
  } else if (n === 'ssh_read_file') {
    ic = 'file-text'
    verb = t(running ? 'chat.tool.sshRead.running' : 'chat.tool.sshRead.done')
    rawSum = rawSum.replace(/^SSH read\s+/i, '')
  } else if (n === 'ssh_write_file') {
    ic = 'edit'
    verb = t(running ? 'chat.tool.sshWrite.running' : 'chat.tool.sshWrite.done')
    rawSum = rawSum.replace(/^SSH write\s+/i, '')
  } else if (n === 'ssh_edit_file') {
    ic = 'edit'
    verb = t(running ? 'chat.tool.sshEdit.running' : 'chat.tool.sshEdit.done')
    rawSum = rawSum.replace(/^Edit\s+/i, '')
  } else if (n === 'apply_patch') {
    ic = 'edit'
    verb = t(running ? 'chat.tool.applyPatch.running' : 'chat.tool.applyPatch.done')
  } else if (n === 'load_skill') {
    ic = 'sparkles'
    verb = t(running ? 'chat.tool.loadSkill.running' : 'chat.tool.loadSkill.done')
  } else if (n === 'update_todo_list') {
    ic = 'circle-check'
    verb = t(running ? 'chat.tool.updateTodo.running' : 'chat.tool.updateTodo.done')
  } else if (n === 'ask_question') {
    ic = 'message-2'
    verb = t(running ? 'chat.tool.askQuestion.running' : 'chat.tool.askQuestion.done')
  } else if (n === 'mcp_search_tools' || n === 'mcp_call_tool' || rawName.startsWith('mcp__')) {
    ic = 'cpu'
    verb = t(running ? 'chat.tool.mcp.running' : 'chat.tool.mcp.done')
  } else if (/^read|read_file|view/.test(n)) { ic = 'file-text'; verb = t(running ? 'chat.tool.read.running' : 'chat.tool.read.done') }
  else if (/^write|write_file|edit|replace|patch/.test(n)) { ic = 'edit'; verb = t(running ? 'chat.tool.edit.running' : 'chat.tool.edit.done') }
  else if (/glob|grep|search|find|websearch/.test(n)) { ic = 'search'; verb = t(running ? 'chat.tool.search.running' : 'chat.tool.search.done') }
  else if (/list|ls|dir/.test(n)) { ic = 'folder'; verb = t(running ? 'chat.tool.list.running' : 'chat.tool.list.done') }
  else if (/bash|run_command|command|shell|exec|terminal/.test(n)) { ic = 'terminal-2'; verb = t(running ? 'chat.tool.run.running' : 'chat.tool.run.done') }
  const sum = rawSum ? shortPath(rawSum) : ''
  return { ic, verb, sum }
}

const PROGRESS_STEP_NAME = '__progress__'
const THOUGHT_STEP_NAME = '__thought__'

function isProgressStep(step) {
  return !!step && step.name === PROGRESS_STEP_NAME
}

function isThoughtStep(step) {
  return !!step && step.name === THOUGHT_STEP_NAME
}

function isSubagentStep(step) {
  if (!step) return false
  if (step.subagent && step.subagent.role) return true
  const n = (step.name || '').toLowerCase()
  return n === 'spawn_subagent' || n === 'invoke_subagent' || n === 'delegate_task'
}

function roleMonogram(role, agentType) {
  const words = String(role || '').trim().split(/\s+/).filter(Boolean)
  if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase()
  if (words.length === 1 && words[0].length >= 2) return words[0].slice(0, 2).toUpperCase()
  const fallback = String(agentType || t('chat.subagent.monogramFallback')).trim()
  return fallback.slice(0, 2).toUpperCase() || t('chat.subagent.monogramFallback')
}

function fmtStepDur(step) {
  if (step.status === 'running' && step.startedAt) {
    const ts = Date.parse(step.startedAt)
    if (Number.isFinite(ts)) return fmtElapsed(Math.max(0, Date.now() - ts))
  }
  if (step.durationMs != null && Number.isFinite(step.durationMs) && step.durationMs > 0) {
    return fmtDuration(step.durationMs) || ''
  }
  return ''
}

function progressHasExtraDetail(step) {
  if (!step || !step.output) return false
  const full = String(step.output).trim()
  const sum = String(step.summary || '').trim()
  return !!full && full !== sum
}

const WORK_CHEV = `<svg class="work-chev icon-flip" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 3.5L10.5 8L6 12.5"/></svg>`

export function mountChat({ main, scroller, column, heroSub }) {
  /** @type {Map<string, {root: HTMLElement, slots: Record<string, HTMLElement>, openStep: string|null, workOpen: boolean, startedAt: number}>} */
  const entries = new Map()
  let orphanBox = null
  let errorBox = null
  let trustBanner = null
  let trustSeq = 0
  let workTimer = null

  async function refreshTrustBanner() {
    const mySeq = ++trustSeq
    const cwd = contextCwd()
    if (!cwd || state.route.type !== 'thread' || isChatMode() || isChatThread(activeSummary()) || isWorkspaceTrusted(cwd)) {
      if (trustBanner) { trustBanner.remove(); trustBanner = null }
      return
    }
    try {
      const info = await api.workspaceTrust(cwd)
      if (mySeq !== trustSeq) return
      const hasRules = (info?.ruleFiles?.length || 0) > 0 || (info?.skillCount || 0) > 0
      if (!info || info.trusted || !hasRules) {
        if (trustBanner) { trustBanner.remove(); trustBanner = null }
        return
      }
      const names = fmtList((info.ruleFiles || []).slice(0, 3))
      const extra = (info.ruleFiles?.length || 0) > 3 ? ` ${tp('chat.trust.moreFiles', info.ruleFiles.length - 3)}` : ''
      const filesPart = names ? `${names}${extra}` : ''
      const skillsPart = info.skillCount ? tp('chat.trust.projectSkills', info.skillCount) : ''
      const details = filesPart && skillsPart
        ? t('chat.trust.detailsWithSkills', { files: filesPart, skills: skillsPart })
        : (filesPart || skillsPart)
      if (!trustBanner) {
        trustBanner = el(`<div class="trust-banner" role="region" aria-label="${esc(t('chat.trust.regionAria'))}"></div>`)
      } else {
        trustBanner.setAttribute('aria-label', t('chat.trust.regionAria'))
      }
      const titleHtml = esc(t('chat.trust.title', { details: '\u0000' }))
        .replace('\u0000', `<span class="muted">${esc(details)}</span>`)
      trustBanner.innerHTML = `
        ${icon('shield-lock', 'ti-sm')}
        <div class="grow min-w-0">
          <div class="trust-title">${titleHtml}</div>
          <div class="trust-sub">${esc(t('chat.trust.body'))}</div>
        </div>
        <button type="button" class="btn sm btn-light" data-trust-path="${esc(cwd)}">${esc(t('chat.trust.trustButton'))}</button>
      `
      if (column.firstChild !== trustBanner) column.prepend(trustBanner)
    } catch {
      if (mySeq === trustSeq && trustBanner) { trustBanner.remove(); trustBanner = null }
    }
  }

  // ───── helpers ─────
  const nearBottom = () => scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 140
  function stick(force = false) {
    if (force) { scroller.scrollTop = scroller.scrollHeight; return }
  }
  function withStick(fn, force = false) {
    const was = nearBottom()
    fn()
    if (force || was) scroller.scrollTop = scroller.scrollHeight
  }

  function messages() { return state.detail ? state.detail.messages : [] }

  function lastAssistantId() {
    const msgs = messages()
    for (let i = msgs.length - 1; i >= 0; i--) if (msgs[i].role === 'assistant') return msgs[i].id
    return null
  }

  function isStreaming(m) {
    const s = activeSummary()
    return !!s && (s.status === 'running' || s.status === 'waiting-approval') && m.id === lastAssistantId()
  }

  function findMsg(id) { return messages().find((m) => m.id === id) }

  function syncWorkTimer() {
    const lastId = lastAssistantId()
    const m = lastId ? findMsg(lastId) : null
    const streaming = m && isStreaming(m)
    if (streaming && !workTimer) {
      workTimer = setInterval(() => {
        const id = lastAssistantId()
        const entry = id ? entries.get(id) : null
        const msg = id ? findMsg(id) : null
        if (!entry || !msg || !isStreaming(msg)) {
          clearInterval(workTimer)
          workTimer = null
          return
        }
        const lbl = entry.slots.work.querySelector('[data-work-elapsed]')
        if (lbl) {
          lbl.textContent = Number.isFinite(entry.startedAt)
            ? t('chat.work.workingFor', { elapsed: fmtElapsed(Date.now() - entry.startedAt) })
            : t('chat.work.working')
        }
        entry.slots.work.querySelectorAll('[data-step-elapsed]').forEach((node) => {
          const ts = Date.parse(node.dataset.stepElapsed || '')
          if (Number.isFinite(ts)) {
            node.textContent = fmtElapsed(Math.max(0, Date.now() - ts))
          }
        })
      }, 1000)
    } else if (!streaming && workTimer) {
      clearInterval(workTimer)
      workTimer = null
    }
  }

  // ───── renderers ─────
  function userEl(m) {
    const imgs = (m.attachments || []).filter((a) => a && a.kind === 'image' && a.dataBase64)
    const imgsHtml = imgs.length
      ? `<div class="bubble-images">${imgs.map((img) => {
          const src = `data:${img.mimeType || 'image/png'};base64,${img.dataBase64}`
          return `<a class="bubble-img-thumb" href="${src}" target="_blank" rel="noopener"><img src="${src}" alt="${esc(img.name || t('chat.bubble.attachmentAlt'))}" /></a>`
        }).join('')}</div>`
      : ''
    const planTag = m.turnMode === 'plan' ? `<span class="bubble-mode-pill">${esc(t('chat.bubble.planPill'))}</span>` : ''
    const node = el(`<div class="turn turn-user" data-mid="${esc(m.id)}">
      <div class="bubble" dir="auto">${planTag}${imgsHtml}<div class="bubble-text"></div></div>
      <div class="turn-tools"><button type="button" class="icon-btn xs" data-copy-msg title="${esc(t('common.copy'))}" aria-label="${esc(t('chat.bubble.copyMessageAria'))}">${icon('copy')}</button></div>
    </div>`)
    const textSlot = node.querySelector('.bubble-text')
    if (m.text) textSlot.textContent = m.text
    else textSlot.remove()
    return node
  }

  function systemEl(m) {
    if (m.isCompaction) {
      const title = m.modelLabel || t('chat.compact.title')
      const node = el(`<div class="turn turn-compact" data-mid="${esc(m.id)}">
        <details class="compact-divider">
          <summary>${icon('history', 'ti-xs')}<span>${esc(title)}</span>${WORK_CHEV}</summary>
          <div class="compact-body prose" dir="auto">${renderMarkdown(m.text || '')}</div>
        </details>
      </div>`)
      return node
    }
    const node = el(`<div class="turn" data-mid="${esc(m.id)}"><div class="run-error" style="color:var(--text-muted)">${icon('info-circle')}<span dir="auto"></span></div></div>`)
    node.querySelector('span').textContent = m.text
    return node
  }

  function aiEl(m) {
    const root = el(`<div class="turn turn-ai" data-mid="${esc(m.id)}">
      <div data-slot="work"></div>
      <div class="prose" data-slot="text" dir="auto"></div>
      <div data-slot="approvals" class="approvals"></div>
      <div class="ai-meta" data-slot="meta"></div>
    </div>`)
    const slots = {}
    for (const s of root.querySelectorAll('[data-slot]')) slots[s.dataset.slot] = s
    const createdMs = Date.parse(m.createdAt)
    const entry = {
      root,
      slots,
      openStep: null,
      workOpen: !!state.settings?.expandWorkByDefault,
      liveOpen: true,
      startedAt: Number.isFinite(createdMs) ? createdMs : null,
    }
    entries.set(m.id, entry)
    paintWork(m, entry)
    paintText(m, entry)
    paintApprovals(m, entry)
    paintMeta(m, entry)
    return root
  }

  function renderSubagentRow(s, m, entry, streaming) {
    const fallbackRole = t('chat.subagent.fallbackRole')
    const sub = s.subagent || { role: s.summary || fallbackRole, agentType: 'research', toolCount: 0, childSteps: [], entries: [] }
    const prov = sub.providerId ? providerById(sub.providerId) : null
    const modelId = sub.modelId || m.modelLabel || ''
    const modelLbl = sub.modelLabel || m.modelLabel || fallbackRole
    const mono = roleMonogram(sub.role, sub.agentType)
    const running = s.status === 'running'
    const failed = s.status === 'failed'
    const isOpen = s.id === entry.openStep
    const dur = fmtStepDur(s)
    const stepCount = sub.toolCount > 0 ? `<span class="sub-steps-n">${esc(tp('chat.subagent.steps', sub.toolCount))}</span>` : ''
    const liveAction = running && sub.currentAction
      ? `<span class="sub-live-act truncate" dir="auto">${esc(sub.currentAction)}</span>`
      : ''

    const rightBits = []
    rightBits.push(`<button type="button" class="sub-chat-btn" data-open-sub-chat="${esc(s.id)}" title="${esc(t('chat.subagent.openChatTitle'))}">${icon('message', 'ti-xs')}<span>${esc(t('chat.subagent.chatButton'))}</span></button>`)
    if (dur) {
      const liveAttr = running && s.startedAt ? ` data-step-elapsed="${esc(s.startedAt)}"` : ''
      rightBits.push(`<span class="work-dur num"${liveAttr}>${esc(dur)}</span>`)
    }
    if (running) {
      rightBits.push(`<span class="work-spin" aria-label="${esc(t('chat.work.runningAria'))}"></span>`)
    } else if (failed) {
      rightBits.push(`<span class="badge danger">${esc(t('chat.work.failed'))}</span>`)
    } else {
      rightBits.push(`<span class="sub-done-ic" aria-hidden="true">${icon('check', 'ti-xs')}</span>`)
    }

    let detail = ''
    if (isOpen) {
      const modeLbl = sub.agentType === 'worker' ? t('chat.subagent.modeWorker') : t('chat.subagent.modeResearch')
      const tokText = (sub.inputTokens != null || sub.outputTokens != null)
        ? t('chat.tokens.inOut', { input: fmtCompact(sub.inputTokens || 0), output: fmtCompact(sub.outputTokens || 0) })
        : ''
      const inlineChat = renderSubagentEntriesHtml(sub.entries, {
        prompt: sub.fullPrompt || sub.promptPreview,
        childSteps: sub.childSteps,
        output: s.output,
        running,
      })
      detail = `<div class="sub-detail">
        <div class="sub-detail-head">
          <div class="sub-detail-meta">
            <span class="sub-detail-pill">${esc(modeLbl)}</span>
            ${modelLbl ? `<span class="sub-detail-pill" dir="ltr">${esc(modelLbl)}</span>` : ''}
            ${dur ? `<span class="sub-detail-pill num">${esc(dur)}</span>` : ''}
            ${tokText ? `<span class="sub-detail-pill num">${esc(tokText)}</span>` : ''}
          </div>
          <button type="button" class="btn sm btn-ghost sub-expand-btn" data-open-sub-chat="${esc(s.id)}">${icon('message', 'ti-xs')}<span>${esc(t('chat.subagent.fullChat'))}</span></button>
        </div>
        <div class="sub-inline-chat">${inlineChat}</div>
      </div>`
    }

    return `<div class="work-item is-subagent${running ? ' is-running' : ''}${failed ? ' is-failed' : ''}${isOpen ? ' open' : ''}" data-step="${esc(s.id)}" role="button" tabindex="0" title="${esc(t('chat.subagent.previewTitle'))}">
      <span class="sub-avatar">
        ${modelLogoHtml(modelId, modelLbl, prov, 'brand-logo-sm')}
        <span class="sub-monogram" aria-hidden="true">${esc(mono)}</span>
      </span>
      <span class="sub-role truncate" dir="auto">${esc(sub.role || fallbackRole)}</span>
      ${stepCount}
      ${liveAction}
      <span class="grow"></span>
      <span class="work-item-right">${rightBits.join('')}</span>
    </div>${detail}`
  }

  function renderTimelineRow(s, m, entry, streaming) {
    if (isSubagentStep(s)) {
      return renderSubagentRow(s, m, entry, streaming)
    }
    if (isThoughtStep(s)) {
      const text = (s.summary || '').trim()
      if (!text) return ''
      const running = s.status === 'running'
      const expandable = progressHasExtraDetail(s)
      const isOpen = expandable && s.id === entry.openStep
      const cls = `work-item is-thought${running ? ' is-running' : ''}${!expandable ? ' is-static' : ''}${isOpen ? ' open' : ''}`
      return `<div class="${cls}"${expandable ? ` data-step="${esc(s.id)}" role="button" tabindex="0" title="${esc(t('chat.work.showReasoning'))}"` : ''}>
        ${icon('brain', 'ti-sm')}
        <span class="work-line work-thought-text" dir="auto">${esc(text)}</span>
      </div>` + (isOpen ? `<div class="work-note-detail prose" dir="auto">${renderMarkdown(s.output || '')}</div>` : '')
    }
    if (isProgressStep(s)) {
      const text = (s.summary || '').trim()
      if (!text) return ''
      const expandable = progressHasExtraDetail(s)
      const isOpen = expandable && s.id === entry.openStep
      if (!expandable) {
        return `<div class="work-item is-progress is-static">
          <span class="work-dot" aria-hidden="true"></span>
          <span class="work-line work-note" dir="auto">${esc(text)}</span>
        </div>`
      }
      return `<div class="work-item is-progress${isOpen ? ' open' : ''}" data-step="${esc(s.id)}" role="button" tabindex="0" title="${esc(t('chat.work.showUpdate'))}">
        <span class="work-dot" aria-hidden="true"></span>
        <span class="work-line work-note" dir="auto">${esc(text)}</span>
      </div>` + (isOpen ? `<div class="work-note-detail prose" dir="auto">${renderMarkdown(s.output || '')}</div>` : '')
    }
    const meta = toolMeta(s)
    const isOpen = s.id === entry.openStep
    const running = s.status === 'running'
    const failed = s.status === 'failed'
    const dur = fmtStepDur(s)
    const liveAttr = running && s.startedAt ? ` data-step-elapsed="${esc(s.startedAt)}"` : ''
    const showDur = dur && (running || (s.durationMs || 0) >= 1500)
    const verbHtml = `<span class="work-verb">${esc(meta.verb)}</span>`
    const lineHtml = meta.sum
      ? esc(t('chat.tool.line', { verb: '\u0001', arg: '\u0002' }))
          .replace('\u0001', verbHtml)
          .replace('\u0002', `<span class="work-arg">${bidiLtr(esc(meta.sum))}</span>`)
      : verbHtml
    return `<div class="work-item${isOpen ? ' open' : ''}${running ? ' is-running' : ''}${failed ? ' is-failed' : ''}" data-step="${esc(s.id)}" role="button" tabindex="0" title="${esc(t('chat.work.inspectStep'))}">
      ${icon(meta.ic, 'ti-sm')}
      <span class="work-line truncate">${lineHtml}</span>
      <span class="grow"></span>
      <span class="work-item-right">
        ${showDur ? `<span class="work-dur num"${liveAttr}>${esc(dur)}</span>` : ''}
        ${running ? `<span class="work-spin" aria-label="${esc(t('chat.work.runningAria'))}"></span>` : ''}
        ${failed ? `<span class="badge danger">${esc(t('chat.work.failed'))}</span>` : ''}
      </span>
    </div>` + (isOpen ? `<div class="tool-detail" dir="ltr">${s.input ? `<span class="k">${esc(t('chat.tool.input'))}</span>${esc(s.input)}` : ''}${s.output ? `<span class="k">${esc(t('chat.tool.output'))}</span>${esc(s.output)}` : ''}${!s.input && !s.output ? `<span class="k">${esc(t('chat.tool.noDetails'))}</span>` : ''}</div>` : '')
  }

  /**
   * Upgraded T3-style live & collapsed activity timeline:
   * - While in progress: collapsible "Working for [elapsed]" rail showing crisp brain-icon
   *   thought milestones, live subagent rows (model logo + role monogram + live timer + spinner),
   *   progress updates, and tool calls — all inspectable in place.
   * - Once complete: collapses cleanly into a single "Worked for [elapsed] ›" row above the
   *   verbatim final answer, expanding on click to show the full timeline.
   */
  function paintWork(m, entry) {
    const slot = entry.slots.work
    const streaming = isStreaming(m)
    const steps = m.toolSteps || []

    if (streaming) {
      const prevLive = slot.querySelector('details.work-live')
      if (prevLive) entry.liveOpen = prevLive.open
      const prevBody = slot.querySelector('.work-live-body')
      const prevScrollTop = prevBody ? prevBody.scrollTop : null
      const wasAtBottom = !prevBody || (prevBody.scrollHeight - prevBody.clientHeight - prevBody.scrollTop < 28)

      const liveTitle = Number.isFinite(entry.startedAt)
        ? t('chat.work.workingFor', { elapsed: fmtElapsed(Date.now() - entry.startedAt) })
        : t('chat.work.working')

      const rows = steps.map((s) => renderTimelineRow(s, m, entry, true)).filter(Boolean).join('')

      slot.innerHTML = `<details class="work-summary work-live"${entry.liveOpen ? ' open' : ''}>
        <summary><span class="work-live-title" data-work-elapsed>${esc(liveTitle)}</span>${WORK_CHEV}</summary>
        ${rows ? `<div class="work-body work-live-body"><div class="work-list">${rows}</div></div>` : ''}
      </details>`
      const list = slot.querySelector('.work-live-body')
      if (list) {
        if (wasAtBottom && !entry.openStep) list.scrollTop = list.scrollHeight
        else if (prevScrollTop != null) list.scrollTop = prevScrollTop
      }
      return
    }

    if (!steps.length) {
      slot.innerHTML = ''
      return
    }

    const durText = m.durationMs != null && Number.isFinite(m.durationMs) && m.durationMs > 0
      ? fmtDuration(m.durationMs)
      : ''
    const label = durText ? t('chat.work.workedFor', { duration: durText }) : t('chat.work.worked')
    const body = `<div class="work-list">${steps.map((s) => renderTimelineRow(s, m, entry, false)).filter(Boolean).join('')}</div>`

    // Preserve user's expanded/collapsed toggle and scroll offset across re-renders.
    const prevDetails = slot.querySelector('details.work-summary:not(.work-live)')
    if (prevDetails) entry.workOpen = prevDetails.open
    const prevBody = slot.querySelector('.work-body')
    const prevScrollTop = prevBody ? prevBody.scrollTop : null

    slot.innerHTML = `<details class="work-summary"${entry.workOpen ? ' open' : ''}>
      <summary><span>${esc(label)}</span>${WORK_CHEV}</summary>
      <div class="work-body">${body}</div>
    </details>`
    const nextBody = slot.querySelector('.work-body')
    if (nextBody && prevScrollTop != null) nextBody.scrollTop = prevScrollTop
  }

  function paintText(m, entry) {
    const streaming = isStreaming(m)
    const html = renderMarkdown(m.text || '')
    const planBanner = m.turnMode === 'plan' && !streaming && m.text
      ? `<div class="plan-exec-bar">
          <span class="plan-pill">${icon('layout-dashboard', 'ti-xs')}<span>${esc(t('chat.plan.modePill'))}</span></span>
          <button type="button" class="btn sm btn-light" data-approve-plan="${esc(m.id)}">${icon('play', 'ti-xs')}<span>${esc(t('chat.plan.approveExecute'))}</span></button>
        </div>`
      : ''
    entry.slots.text.innerHTML = html + (streaming && m.text ? '<span class="caret" aria-hidden="true"></span>' : '') + planBanner
    if (streaming && m.text) {
      const caret = entry.slots.text.querySelector(':scope > .caret')
      const last = entry.slots.text.lastElementChild?.previousElementSibling
      if (caret && last && (last.tagName === 'P' || last.tagName === 'LI')) last.appendChild(caret)
    }
  }

  function paintMeta(m, entry) {
    if (isStreaming(m) || !m.text) { entry.slots.meta.innerHTML = ''; return }
    const copyBtn = `<button type="button" class="icon-btn xs" data-copy-msg title="${esc(t('chat.meta.copyResponse'))}" aria-label="${esc(t('chat.meta.copyResponse'))}">${icon('copy')}</button>`
    const forkBtn = `<button type="button" class="icon-btn xs" data-fork-msg="${esc(m.id)}" title="${esc(t('chat.meta.forkHere'))}" aria-label="${esc(t('chat.meta.forkHere'))}">${icon('git-branch')}</button>`
    if (state.settings?.showMessageMeta === false) {
      entry.slots.meta.innerHTML = copyBtn + forkBtn
      return
    }
    const bits = []
    if (m.modelLabel) bits.push(`<span class="ai-model-tag" dir="ltr">${modelLogoHtml(m.modelLabel, m.modelLabel, null, 'brand-logo-xs')}<span>${esc(m.modelLabel)}</span></span>`)
    if (m.inputTokens != null || m.outputTokens != null) {
      bits.push(`<span class="num" title="${esc(t('chat.meta.tokensTitle'))}">${esc(t('chat.tokens.inOut', { input: fmtCompact(m.inputTokens || 0), output: fmtCompact(m.outputTokens || 0) }))}</span>`)
    }
    if (m.tokensPerSec != null && m.tokensPerSec > 0) {
      const durTitle = m.durationMs
        ? t('chat.meta.responseSpeedWithDuration', { duration: fmtDuration(m.durationMs) })
        : t('chat.meta.responseSpeed')
      bits.push(`<span class="num" title="${esc(durTitle)}">${esc(fmtTps(m.tokensPerSec))}</span>`)
    }
    if (m.costUsd != null && m.costUsd > 0) bits.push(`<span class="num">${esc(fmtCurrency(m.costUsd))}</span>`)
    if (state.settings?.showTimestamps !== false) {
      bits.push(`<span class="num" title="${esc(fmtDateTime(m.createdAt))}">${esc(fmtClock(m.createdAt))}</span>`)
    }
    entry.slots.meta.innerHTML = copyBtn + forkBtn + bits.join('<span class="dot-sep"></span>')
  }

  function approvalHtml(a) {
    const stateCls = a.state === 'approved' ? 'approved' : a.state === 'declined' ? 'declined' : 'pending'
    const pill = a.state === 'approved'
      ? `<span class="badge ok">${icon('circle-check')}${esc(t('chat.approval.approved'))}</span>`
      : a.state === 'declined'
        ? `<span class="badge">${icon('ban')}${esc(t('chat.approval.declined'))}</span>`
        : `<span class="badge pending">${esc(t('chat.approval.pending'))}</span>`
    return `<div class="approval ${stateCls}" data-approval="${esc(a.id)}">
      <div class="approval-head">${pill}<span class="approval-title" dir="auto">${esc(a.title)}</span></div>
      ${a.command ? `<pre class="approval-cmd" dir="ltr">${esc(a.command)}</pre>` : ''}
      ${a.detail ? `<div class="approval-detail" dir="auto">${esc(a.detail)}</div>` : ''}
      ${a.state === 'pending' ? `<div class="approval-actions">
        <button type="button" class="btn btn-light" data-approve="${esc(a.id)}">${icon('check')}${esc(t('chat.approval.approveApply'))}</button>
        <button type="button" class="btn btn-quiet" data-decline="${esc(a.id)}">${esc(t('chat.approval.decline'))}</button>
      </div>` : ''}
    </div>`
  }

  function approvalsForRun(runId) {
    return state.detail ? state.detail.approvals.filter((a) => a.runId === runId && a.state === 'pending') : []
  }

  function paintApprovals(m, entry) {
    const list = m.runId ? approvalsForRun(m.runId) : []
    entry.slots.approvals.innerHTML = list.map(approvalHtml).join('')
    entry.slots.approvals.style.display = list.length ? 'flex' : 'none'
  }

  function paintOrphans() {
    if (!state.detail) return
    const runs = new Set(messages().filter((m) => m.role === 'assistant').map((m) => m.runId))
    const list = state.detail.approvals.filter((a) => !runs.has(a.runId) && a.state === 'pending')
    if (!orphanBox) {
      orphanBox = el('<div class="approvals" style="display:flex;flex-direction:column;gap:10px"></div>')
    }
    orphanBox.innerHTML = list.map(approvalHtml).join('')
    if (list.length && !orphanBox.isConnected) column.appendChild(orphanBox)
    if (!list.length && orphanBox.isConnected) orphanBox.remove()
  }

  function paintError() {
    let err = state.activeThreadId && state.runErrors[state.activeThreadId]
    if (!err && activeSummary()?.status === 'error') {
      err = t('chat.error.runEnded')
    }
    if (!err) { if (errorBox) errorBox.remove(); errorBox = null; return }
    if (!errorBox) errorBox = el(`<div class="run-error" role="alert">${icon('alert-triangle')}<span dir="auto"></span></div>`)
    errorBox.querySelector('span').textContent = err
    column.appendChild(errorBox)
  }

  function msgEl(m) {
    if (m.role === 'user') return userEl(m)
    if (m.role === 'system') return systemEl(m)
    return aiEl(m)
  }

  function markLast() {
    const lastId = lastAssistantId()
    for (const [id, e] of entries) e.root.classList.toggle('last', id === lastId)
  }

  // ───── full render ─────
  function renderAll() {
    const isThread = state.route.type === 'thread'
    const isHub = state.route.type === 'hub'
    main.classList.toggle('is-thread', isThread)
    main.classList.toggle('is-hero', !isThread && !isHub)
    main.classList.toggle('is-hub', isHub)
    renderHeroSub()
    entries.clear()
    orphanBox = null
    errorBox = null
    trustBanner = null
    column.innerHTML = ''
    if (!isThread) { syncWorkTimer(); return }
    if (!state.detail) {
      if (state.detailLoading) column.innerHTML = `<div class="chat-empty" data-loading><span class="shimmer-text">${esc(t('chat.empty.loadingThread'))}</span></div>`
      syncWorkTimer()
      return
    }
    const msgs = messages()
    if (!msgs.length) {
      column.innerHTML = `<div class="chat-empty" data-empty>${esc(t('chat.empty.noMessages'))}</div>`
    }
    const frag = document.createDocumentFragment()
    for (const m of msgs) frag.appendChild(msgEl(m))
    column.appendChild(frag)
    paintOrphans()
    paintError()
    markLast()
    syncWorkTimer()
    refreshTrustBanner()
    requestAnimationFrame(() => { scroller.scrollTop = scroller.scrollHeight })
  }

  function renderHeroSub() {
    const heroTitleEl = main.querySelector('.hero-title')
    const chat = isChatMode()
    if (heroTitleEl) {
      heroTitleEl.textContent = chat ? t('app.hero.chatTitle') : t('app.hero.title')
    }
    if (chat) {
      heroSub.innerHTML = `${icon('message-2', 'ti-sm')}<span>${esc(t('app.hero.chatSub'))}</span>`
      return
    }
    const p = contextProject()
    heroSub.innerHTML = p
      ? `${icon('folder', 'ti-sm')}<span dir="auto" title="${esc(p.path)}">${esc(p.name)}</span>`
      : esc(t('common.noProject'))
  }

  // ───── incremental updates ─────
  function onAdd(m) {
    if (state.route.type !== 'thread') return
    column.querySelector('[data-empty]')?.remove()
    withStick(() => {
      const node = msgEl(m)
      const anchor = orphanBox?.isConnected ? orphanBox : errorBox?.isConnected ? errorBox : null
      if (m.role === 'user' && errorBox) { errorBox.remove(); errorBox = null }
      if (anchor && anchor.isConnected) column.insertBefore(node, anchor)
      else column.appendChild(node)
      if (m.role === 'assistant') paintOrphans()
      markLast()
      syncWorkTimer()
    }, m.role === 'user')
  }

  function onUpdate({ id, part }) {
    const entry = entries.get(id)
    const m = findMsg(id)
    if (!entry || !m) return
    frame(`msg:${id}:${part}`, () => withStick(() => {
      if (part === 'text') { paintWork(m, entry); paintText(m, entry) }
      else if (part === 'tools') paintWork(m, entry)
      else if (part === 'reasoning') { /* private chain-of-thought is never displayed */ }
      else {
        paintWork(m, entry); paintText(m, entry); paintApprovals(m, entry); paintMeta(m, entry)
      }
      syncWorkTimer()
    }))
  }

  function onSummary() {
    const id = lastAssistantId()
    if (id) onUpdate({ id, part: 'all' })
    paintError()
    syncWorkTimer()
  }

  function onApproval(a) {
    const m = messages().find((x) => x.role === 'assistant' && x.runId === a.runId)
    withStick(() => {
      if (m && entries.get(m.id)) paintApprovals(m, entries.get(m.id))
      else paintOrphans()
    })
  }

  // ───── interactions ─────
  column.addEventListener('toggle', (e) => {
    if (e.target.matches('details.work-summary')) {
      const id = e.target.closest('[data-mid]')?.dataset.mid
      const entry = id ? entries.get(id) : null
      if (!entry) return
      if (e.target.classList.contains('work-live')) entry.liveOpen = e.target.open
      else entry.workOpen = e.target.open
    }
  }, true)

  column.addEventListener('click', async (e) => {
    const copyCode = e.target.closest('[data-copy-code]')
    if (copyCode) {
      const code = copyCode.closest('.code-block').querySelector('pre').innerText
      if (await copyText(code)) flashCopied(copyCode)
      return
    }
    const copyMsg = e.target.closest('[data-copy-msg]')
    if (copyMsg) {
      const id = copyMsg.closest('[data-mid]').dataset.mid
      const m = findMsg(id)
      if (m && await copyText(m.text)) {
        copyMsg.innerHTML = icon('check')
        setTimeout(() => { copyMsg.innerHTML = icon('copy') }, 1400)
      }
      return
    }
    const forkBtn = e.target.closest('[data-fork-msg]')
    if (forkBtn && state.activeThreadId) {
      forkBtn.disabled = true
      await forkThread(state.activeThreadId, forkBtn.dataset.forkMsg)
      forkBtn.disabled = false
      return
    }
    const approvePlan = e.target.closest('[data-approve-plan]')
    if (approvePlan && state.activeThreadId) {
      approvePlan.disabled = true
      state.draft.turnMode = 'normal'
      await send(PLAN_APPROVAL_PROMPT, null, { turnMode: 'normal' })
      return
    }
    const trustBtn = e.target.closest('[data-trust-path]')
    if (trustBtn) {
      trustBtn.disabled = true
      await setWorkspaceTrusted(trustBtn.dataset.trustPath, true)
      if (trustBanner) { trustBanner.remove(); trustBanner = null }
      return
    }
    const ap = e.target.closest('[data-approve], [data-decline]')
    if (ap) {
      const card = ap.closest('.approval')
      card.querySelectorAll('button').forEach((b) => { b.disabled = true })
      await decide(ap.dataset.approve || ap.dataset.decline, !!ap.dataset.approve)
      return
    }
    const openSubBtn = e.target.closest('[data-open-sub-chat]')
    if (openSubBtn) {
      e.stopPropagation()
      const mid = openSubBtn.closest('[data-mid]')?.dataset.mid
      const m = mid ? findMsg(mid) : null
      const stepObj = m?.toolSteps?.find((x) => x.id === openSubBtn.dataset.openSubChat)
      if (m && stepObj) {
        openSubagentModal({ messageId: m.id, stepId: stepObj.id, initialStep: stepObj, modelFallback: m.modelLabel || '' })
      }
      return
    }
    const step = e.target.closest('[data-step]')
    if (step) {
      const id = step.closest('[data-mid]').dataset.mid
      const entry = entries.get(id)
      const m = findMsg(id)
      if (!entry || !m) return
      entry.openStep = entry.openStep === step.dataset.step ? null : step.dataset.step
      entry.workOpen = true
      paintWork(m, entry)
    }
  })

  column.addEventListener('keydown', (e) => {
    if ((e.key === 'Enter' || e.key === ' ') && e.target.matches('[data-step]')) {
      e.preventDefault()
      e.target.click()
    }
  })

  function flashCopied(btn) {
    btn.innerHTML = `${icon('check')}<span>${esc(t('common.copied'))}</span>`
    setTimeout(() => { btn.innerHTML = `${icon('copy')}<span>${esc(t('common.copy'))}</span>` }, 1400)
  }

  function relocalizeInPlace() {
    const wasAtBottom = nearBottom()
    const prevTop = scroller.scrollTop
    renderHeroSub()
    if (state.route.type !== 'thread') return

    const loadingNode = column.querySelector('[data-loading] .shimmer-text')
    if (loadingNode) loadingNode.textContent = t('chat.empty.loadingThread')
    const emptyNode = column.querySelector('[data-empty]')
    if (emptyNode) emptyNode.textContent = t('chat.empty.noMessages')

    for (const [id, entry] of entries) {
      const m = findMsg(id)
      if (!m) continue
      paintWork(m, entry)
      paintApprovals(m, entry)
      paintMeta(m, entry)
      const planPill = entry.slots.text.querySelector('.plan-pill span')
      if (planPill) planPill.textContent = t('chat.plan.modePill')
      const approveBtn = entry.slots.text.querySelector('[data-approve-plan] span')
      if (approveBtn) approveBtn.textContent = t('chat.plan.approveExecute')
    }

    for (const node of column.querySelectorAll('.turn-user')) {
      const pill = node.querySelector('.bubble-mode-pill')
      if (pill) pill.textContent = t('chat.bubble.planPill')
      const copyBtn = node.querySelector('[data-copy-msg]')
      if (copyBtn) {
        copyBtn.title = t('common.copy')
        copyBtn.setAttribute('aria-label', t('chat.bubble.copyMessageAria'))
      }
    }

    for (const node of column.querySelectorAll('.turn-compact')) {
      const m = findMsg(node.dataset.mid)
      const span = node.querySelector('.compact-divider > summary span')
      if (span && m && !m.modelLabel) span.textContent = t('chat.compact.title')
    }

    for (const btn of column.querySelectorAll('[data-copy-code] span')) {
      btn.textContent = t('common.copy')
    }

    paintOrphans()
    paintError()
    refreshTrustBanner()
    if (wasAtBottom) scroller.scrollTop = scroller.scrollHeight
    else scroller.scrollTop = prevTop
  }

  on('route', () => { renderHeroSub(); if (state.route.type !== 'thread') renderAll() })
  on('appMode', renderHeroSub)
  on('active', renderAll)
  on('projects', renderHeroSub)
  on('trust', refreshTrustBanner)
  on('message:add', onAdd)
  on('message:update', onUpdate)
  on('active:summary', onSummary)
  on('approval', onApproval)
  on('run:error', (ev) => { if (ev.thread_id === state.activeThreadId) withStick(paintError, true) })
  on('locale', relocalizeInPlace)
  on('settings', () => {
    const expandDefault = !!state.settings?.expandWorkByDefault
    for (const [id, entry] of entries) {
      const m = findMsg(id)
      if (!m) continue
      if (!isStreaming(m)) {
        entry.workOpen = expandDefault
        const det = entry.slots.work.querySelector('details.work-summary:not(.work-live)')
        if (det) det.open = expandDefault
      }
      paintMeta(m, entry)
    }
  })

  renderAll()
  return { renderAll, stick }
}
