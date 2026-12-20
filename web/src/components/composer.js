// src/components/composer.js — sculpted #1a1a1a composer: auto-growing
// textarea, `+` quick actions, flush split Model | Effort capsule with a
// custom model picker, Stop orb while running and the #004dff Send orb.

import {
  state, on, emit, setUI, composerSelection, composerPermission, modelLabel, modelOf, providerById, effortLevels,
  isRunning, activeSummary, contextProject, PERMISSION_MODES, PERMISSION_LABEL, isChatMode, isChatThread,
} from '../core/store.js'
import { send, stop, setSelection, setPermission, openSettings, navigate, cancelQueuedMessage, answerQuestion } from '../core/actions.js'
import { api, socket } from '../core/api.js'
import { icon, esc, el, clamp, frame, openPopover, closePopover, hasPopover, repositionPopover, toast } from '../core/util.js'
import { hasModal } from './modals/modal.js'
import {
  t, tp, has, fmtPercent, fmtNumber, fmtCurrency, fmtCompact, fmtBytes, fmtTps, getResolvedLocale, bidi,
} from '../core/i18n.js'
import { modelLogoHtml, providerLogoHtml } from '../lib/modelLogos.js'
import {
  openAuthFlowModal, billingMeta, authMethodLabel,
  maskEmailsHtml, redactEmailsPlain, cleanAccountText, handleEmailBlurClick,
} from './modals/authFlowModal.js'

const SLASH_COMMANDS = [
  { cmd: '/handoff', descKey: 'composer.slash.handoff' },
  { cmd: '/subagent', descKey: 'composer.slash.subagent' },
  { cmd: '/plan', descKey: 'composer.slash.plan' },
  { cmd: '/review', descKey: 'composer.slash.review' },
  { cmd: '/explain', descKey: 'composer.slash.explain' },
  { cmd: '/test', descKey: 'composer.slash.test' },
  { cmd: '/fix', descKey: 'composer.slash.fix' },
  { cmd: '/refactor', descKey: 'composer.slash.refactor' },
  { cmd: '/commit', descKey: 'composer.slash.commit' },
  { cmd: '/init', descKey: 'composer.slash.init' },
]

const MAX_ATTACH_IMAGES = 4
const MAX_IMAGE_BYTES = 6 * 1024 * 1024

const PERMISSION_ICON = {
  supervised: 'shield-lock',
  'auto-accept-edits': 'edit',
  'full-access': 'lock-open',
}

const PERMISSION_SHORT_KEYS = {
  supervised: 'composer.permission.short.supervised',
  'auto-accept-edits': 'composer.permission.short.autoAcceptEdits',
  'full-access': 'composer.permission.short.fullAccess',
}

const PERMISSION_DESC_KEYS = {
  supervised: 'composer.permission.desc.supervised',
  'auto-accept-edits': 'composer.permission.desc.autoAcceptEdits',
  'full-access': 'composer.permission.desc.fullAccess',
}

const EFFORT_DESC_KEYS = {
  low: 'composer.effort.desc.low',
  medium: 'composer.effort.desc.medium',
  high: 'composer.effort.desc.high',
  extra: 'composer.effort.desc.extra',
  max: 'composer.effort.desc.max',
}

function effortDisplay(lvl) {
  const key = `composer.effort.level.${String(lvl || '').toLowerCase()}`
  return has(key) ? t(key) : String(lvl || '')
}

function effortDesc(lvl) {
  const key = EFFORT_DESC_KEYS[String(lvl || '').toLowerCase()]
  return key ? t(key) : ''
}

const drafts = new Map()
const routeKey = () => (state.route.type === 'thread' ? `t:${state.route.id}` : `n:${state.route.projectId || ''}`)

const SEND_GLYPH = `<svg class="send-glyph icon-flip" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 14L21 3"/><path d="M21 3l-6.5 18a.55 .55 0 0 1 -1 0l-3.5 -7l-7 -3.5a.55 .55 0 0 1 0 -1l18 -6.5"/></svg>`
const STOP_GLYPH = `<svg class="stop-glyph" viewBox="0 0 16 16" fill="none" aria-hidden="true"><rect x="3.25" y="3.25" width="9.5" height="9.5" rx="2.4" fill="currentColor"/></svg>`
const CTX_RING_R = 7.2
const CTX_CIRC = +(2 * Math.PI * CTX_RING_R).toFixed(3)

function inferContextWindow(modelId, label) {
  const s = `${modelId || ''} ${label || ''}`.toLowerCase()
  if (/gemini/.test(s)) return 1_000_000
  if (/claude|sonnet|opus|haiku|gpt-5|gpt-6|codex|\bo[134]\b/.test(s)) return 200_000
  return 128_000
}

function estimateMsgTokens(m) {
  let chars = (m.text ? m.text.length : 0) + (m.reasoning ? m.reasoning.length : 0)
  if (m.toolSteps && m.toolSteps.length) {
    for (const s of m.toolSteps) {
      chars += (s.summary ? s.summary.length : 0) + (s.input ? s.input.length : 0) + (s.output ? s.output.length : 0)
    }
  }
  return chars > 0 ? Math.ceil(chars / 4) : 0
}

function fmtPct(p) {
  if (!Number.isFinite(p) || p <= 0) return fmtPercent(0)
  if (p < 0.1) return t('composer.ctx.pctTiny', { value: fmtPercent(0.001, { maximumFractionDigits: 1 }) })
  if (p < 10) return fmtPercent(p / 100, { maximumFractionDigits: 1 })
  return fmtPercent(p / 100, { maximumFractionDigits: 0 })
}

export function mountComposer({ heroSlot, dockSlot }) {
  const root = el(`
    <div class="composer-wrap">
      <div class="composer-todos hidden" data-todos></div>
      <div class="composer-queue hidden" data-queue></div>
      <div class="composer-question hidden" data-question-dock role="region" aria-label="${esc(t('composer.question.label'))}"></div>
      <div class="mention-pop hidden" data-mention-pop role="listbox" aria-label="${esc(t('composer.mention.ariaLabel'))}"></div>
      <form class="composer" autocomplete="off">
        <input type="file" accept="image/*" multiple class="hidden" data-image-input />
        <label class="sr-only" for="composer-input">${esc(t('composer.input.label'))}</label>
        <textarea id="composer-input" rows="1" dir="auto" placeholder="${esc(t('composer.input.placeholder'))}" spellcheck="true"></textarea>
        <div class="composer-chips"></div>
        <div class="composer-bar">
          <div class="composer-left">
            <button type="button" class="plus-orb" aria-haspopup="menu" aria-expanded="false" aria-label="${esc(t('composer.quickActions.label'))}" title="${esc(t('composer.quickActions.label'))}">${icon('plus')}</button>
            <button type="button" class="perm-btn" data-perm aria-haspopup="menu" aria-expanded="false" title="${esc(t('composer.permission.choose'))}"></button>
            <button type="button" class="plan-toggle" data-plan-toggle aria-pressed="false" title="${esc(t('composer.plan.title'))}">${icon('layout-dashboard')}<span>${esc(t('composer.plan.label'))}</span></button>
          </div>
          <span class="grow"></span>
          <div class="model-capsule" role="group" aria-label="${esc(t('composer.capsule.ariaLabel'))}">
            <button type="button" class="ctx-btn" data-ctx data-level="empty" aria-label="${esc(t('composer.ctx.title'))}" aria-expanded="false">
              <svg class="ctx-ring" viewBox="0 0 20 20" aria-hidden="true">
                <circle class="ctx-ring-track" cx="10" cy="10" r="${CTX_RING_R}" />
                <circle class="ctx-ring-fill" cx="10" cy="10" r="${CTX_RING_R}" stroke-dasharray="${CTX_CIRC}" stroke-dashoffset="${CTX_CIRC}" />
              </svg>
            </button>
            <button type="button" class="mc-model" aria-haspopup="menu" aria-expanded="false" title="${esc(t('composer.model.choose'))}"><span class="mc-logo">${icon('sparkles')}</span><span class="label"></span></button>
            <button type="button" class="mc-effort" aria-haspopup="menu" aria-expanded="false" title="${esc(t('composer.effort.choose'))}"></button>
          </div>
          <button type="button" class="stop-orb hidden" aria-label="${esc(t('composer.stop.label'))}" title="${esc(t('composer.stop.title'))}">${STOP_GLYPH}</button>
          <button type="submit" class="send-orb" aria-label="${esc(t('composer.send.label'))}" title="${esc(t('composer.send.titleEnter'))}">${SEND_GLYPH}</button>
        </div>
      </form>
      <div class="composer-meta">
        <button type="button" class="meta-btn" data-host title="${esc(t('composer.host.title'))}">${icon('device-desktop')}<span class="truncate" data-hostname></span></button>
      </div>
    </div>`)

  const form = root.querySelector('form')
  const inputLabel = root.querySelector('label[for="composer-input"]')
  const ta = root.querySelector('textarea')
  const chips = root.querySelector('.composer-chips')
  const plus = root.querySelector('.plus-orb')
  const capsuleEl = root.querySelector('.model-capsule')
  const ctxBtn = root.querySelector('[data-ctx]')
  const ctxFill = ctxBtn.querySelector('.ctx-ring-fill')
  const mcModel = root.querySelector('.mc-model')
  const mcEffort = root.querySelector('.mc-effort')
  const stopBtn = root.querySelector('.stop-orb')
  const sendBtn = root.querySelector('.send-orb')
  const metaRow = root.querySelector('.composer-meta')
  const hostBtn = root.querySelector('[data-host]')
  const hostName = root.querySelector('[data-hostname]')
  const permBtn = root.querySelector('[data-perm]')
  const planBtn = root.querySelector('[data-plan-toggle]')
  const todosBar = root.querySelector('[data-todos]')
  const queueBar = root.querySelector('[data-queue]')
  const questionDock = root.querySelector('[data-question-dock]')
  const mentionPop = root.querySelector('[data-mention-pop]')
  const imageInput = root.querySelector('[data-image-input]')

  function inChatMode() {
    return isChatMode() || (state.route.type === 'thread' && isChatThread(activeSummary()))
  }

  function applyLocaleChrome() {
    mentionPop.setAttribute('aria-label', t('composer.mention.ariaLabel'))
    if (inputLabel) inputLabel.textContent = t('composer.input.label')
    ta.placeholder = inChatMode() ? t('composer.input.chatPlaceholder') : t('composer.input.placeholder')
    plus.title = t('composer.quickActions.label')
    plus.setAttribute('aria-label', t('composer.quickActions.label'))
    planBtn.title = t('composer.plan.title')
    const planSpan = planBtn.querySelector('span')
    if (planSpan) planSpan.textContent = t('composer.plan.label')
    capsuleEl?.setAttribute('aria-label', t('composer.capsule.ariaLabel'))
    mcEffort.title = t('composer.effort.choose')
    stopBtn.title = t('composer.stop.title')
    stopBtn.setAttribute('aria-label', t('composer.stop.label'))
    sendBtn.setAttribute('aria-label', t('composer.send.label'))
    hostBtn.title = t('composer.host.title')
  }

  let currentKey = routeKey()
  let pendingImages = [] // { id, mimeType, dataBase64, name }
  let todosExpanded = true
  let cachedSkills = null
  let mentionState = { open: false, kind: null, start: 0, query: '', items: [], idx: 0, seq: 0, timer: null }

  // ── Plan Mode toggle ──
  function renderPlanToggle() {
    const active = state.draft.turnMode === 'plan'
    planBtn.setAttribute('aria-pressed', active ? 'true' : 'false')
    planBtn.classList.toggle('is-active', active)
  }
  planBtn.addEventListener('click', () => {
    state.draft.turnMode = state.draft.turnMode === 'plan' ? 'normal' : 'plan'
    renderPlanToggle()
    emit('draft')
    ta.focus({ preventScroll: true })
  })

  // ── Live Todo checklist & Queued follow-ups ──
  function renderTodos() {
    const todos = !inChatMode() && state.route.type === 'thread' && state.detail ? (state.detail.todos || []) : []
    if (!todos.length) {
      todosBar.classList.add('hidden')
      todosBar.innerHTML = ''
      return
    }
    const done = todos.filter((item) => item.status === 'completed').length
    const activeItem = todos.find((item) => item.status === 'in-progress')
    todosBar.classList.remove('hidden')
    todosBar.innerHTML = `
      <button type="button" class="todos-head" data-toggle-todos aria-expanded="${todosExpanded}">
        ${icon('circle-check', 'ti-sm')}
        <span class="todos-title">${esc(t('composer.todos.title'))}</span>
        <span class="todos-count num" dir="ltr">${esc(t('composer.todos.count', { done: fmtNumber(done), total: fmtNumber(todos.length) }))}</span>
        ${!todosExpanded && activeItem ? `<span class="todos-active-preview truncate" dir="auto">${esc(activeItem.content)}</span>` : ''}
        <span class="grow"></span>
        ${icon(todosExpanded ? 'chevron-down' : 'chevron-right', 'ti-xs')}
      </button>
      ${todosExpanded ? `<div class="todos-list">${todos.map((item) => `
        <div class="todo-row is-${esc(item.status)}">
          <span class="todo-dot">${item.status === 'completed' ? icon('check', 'ti-xs') : ''}</span>
          <span class="todo-text" dir="auto">${esc(item.content)}</span>
        </div>`).join('')}</div>` : ''}
    `
  }
  todosBar.addEventListener('click', (e) => {
    if (e.target.closest('[data-toggle-todos]')) {
      todosExpanded = !todosExpanded
      renderTodos()
    }
  })

  function renderQueue() {
    const queued = state.route.type === 'thread' && state.detail ? (state.detail.queuedMessages || []) : []
    if (!queued.length) {
      queueBar.classList.add('hidden')
      queueBar.innerHTML = ''
      return
    }
    const removeLbl = t('composer.queue.remove')
    queueBar.classList.remove('hidden')
    queueBar.innerHTML = queued.map((q) => `
      <div class="queue-pill">
        <span class="queue-badge">${esc(q.turnMode === 'plan' ? t('composer.queue.badgePlan') : t('composer.queue.badge'))}</span>
        <span class="queue-text truncate" dir="auto">${esc(q.text || tp('composer.queue.images', q.attachmentsCount))}</span>
        <button type="button" class="icon-btn xs" data-cancel-q="${esc(q.id)}" title="${esc(removeLbl)}" aria-label="${esc(removeLbl)}">${icon('x')}</button>
      </div>
    `).join('')
  }
  queueBar.addEventListener('click', (e) => {
    const btn = e.target.closest('[data-cancel-q]')
    if (btn && state.activeThreadId) cancelQueuedMessage(state.activeThreadId, btn.dataset.cancelQ)
  })

  // ── Interactive Question Card docked directly above the composer ──
  let qDraft = null // { promptId, step, submitting, items: [{ selected: Set<string>, otherOn: boolean, customText: string }] }

  function parseQuestionOption(raw) {
    const str = String(raw || '').trim()
    const lead = str.match(/^\(recommended\)\s*/i)
    if (lead) return { label: str.slice(lead[0].length).trim() || str, recommended: true }
    const trail = str.match(/\s*\(recommended\)$/i)
    if (trail) return { label: str.slice(0, str.length - trail[0].length).trim() || str, recommended: true }
    return { label: str, recommended: false }
  }

  function activeQuestionPrompt() {
    if (state.route.type !== 'thread' || !state.activeThreadId) return null
    const list = state.pendingQuestions[state.activeThreadId]
    return Array.isArray(list) && list.length ? list[0] : null
  }

  function ensureQuestionDraft(prompt) {
    if (!prompt) { qDraft = null; return null }
    if (!qDraft || qDraft.promptId !== prompt.id) {
      qDraft = {
        promptId: prompt.id,
        step: 0,
        submitting: false,
        items: (prompt.questions || []).map(() => ({
          selected: new Set(),
          otherOn: false,
          customText: '',
        })),
      }
    }
    return qDraft
  }

  function itemHasAnswer(entry) {
    return !!entry && (entry.selected.size > 0 || (entry.otherOn && entry.customText.trim().length > 0))
  }

  async function submitQuestionDraft(prompt, dismissed = false) {
    if (!prompt || !qDraft || qDraft.submitting) return
    qDraft.submitting = true
    renderQuestionDock()
    const answers = dismissed
      ? []
      : (prompt.questions || []).map((q, idx) => {
          const entry = qDraft.items[idx]
          return {
            question: q.question,
            selected: entry ? [...entry.selected] : [],
            customText: entry && entry.otherOn && entry.customText.trim() ? entry.customText.trim() : null,
          }
        })
    const ok = await answerQuestion(prompt.id, {
      threadId: prompt.threadId || state.activeThreadId,
      answers,
      dismissed,
    })
    if (!ok && qDraft && qDraft.promptId === prompt.id) {
      qDraft.submitting = false
      renderQuestionDock()
    }
  }

  function renderQuestionDock({ focusOther = false } = {}) {
    const prompt = activeQuestionPrompt()
    if (!prompt || !Array.isArray(prompt.questions) || !prompt.questions.length) {
      qDraft = null
      questionDock.classList.add('hidden')
      questionDock.innerHTML = ''
      return
    }
    const draft = ensureQuestionDraft(prompt)
    const total = prompt.questions.length
    draft.step = clamp(draft.step, 0, total - 1)
    const q = prompt.questions[draft.step]
    const entry = draft.items[draft.step]
    const opts = (q.options || []).map(parseQuestionOption)
    const multi = !!q.isMultiSelect
    const isLast = draft.step === total - 1
    const otherNum = opts.length + 1
    const canAdvance = itemHasAnswer(entry)
    const canSubmit = draft.items.some(itemHasAnswer)
    const needFooter = total > 1 || multi || entry.otherOn

    const stepBadge = total > 1
      ? t('composer.question.stepOf', { current: fmtNumber(draft.step + 1), total: fmtNumber(total) })
      : t('composer.question.label')

    const stepperHtml = total > 1
      ? `<div class="q-steps" role="tablist">${prompt.questions.map((_, i) => {
          const active = i === draft.step
          const answered = itemHasAnswer(draft.items[i])
          return `<button type="button" class="q-step-dot${active ? ' active' : ''}${answered ? ' answered' : ''}" data-q-step="${i}" role="tab" aria-selected="${active}" ${draft.submitting ? 'disabled' : ''}>${fmtNumber(i + 1)}</button>`
        }).join('')}</div>`
      : ''

    const optsHtml = opts.map((opt, idx) => {
      const checked = entry.selected.has(opt.label)
      return `
        <button type="button" class="q-opt${checked ? ' is-selected' : ''}" data-q-opt="${idx}" role="${multi ? 'menuitemcheckbox' : 'menuitemradio'}" aria-checked="${checked}" ${draft.submitting ? 'disabled' : ''}>
          <span class="q-num${multi ? ' is-multi' : ''}">${checked ? icon('check', 'ti-xs') : esc(fmtNumber(idx + 1))}</span>
          <span class="q-opt-label" dir="auto">${esc(opt.label)}</span>
          ${opt.recommended ? `<span class="q-rec-badge">${esc(t('composer.question.recommended'))}</span>` : ''}
        </button>`
    }).join('')

    const otherHtml = `
      <div class="q-other-wrap${entry.otherOn ? ' is-open' : ''}">
        <button type="button" class="q-opt q-opt-other${entry.otherOn ? ' is-selected' : ''}" data-q-other role="${multi ? 'menuitemcheckbox' : 'menuitemradio'}" aria-checked="${entry.otherOn}" ${draft.submitting ? 'disabled' : ''}>
          <span class="q-num${multi ? ' is-multi' : ''}">${entry.otherOn ? icon('check', 'ti-xs') : esc(fmtNumber(otherNum))}</span>
          <span class="q-opt-label">${esc(t('composer.question.other'))}</span>
        </button>
        ${entry.otherOn ? `
          <div class="q-other-input-row">
            <input type="text" class="q-other-input" data-q-other-input dir="auto" value="${esc(entry.customText)}" placeholder="${esc(t('composer.question.otherPlaceholder'))}" autocomplete="off" ${draft.submitting ? 'disabled' : ''} />
          </div>` : ''}
      </div>`

    const footerHtml = needFooter
      ? `<div class="q-foot">
          ${draft.step > 0 ? `<button type="button" class="btn sm btn-ghost" data-q-prev ${draft.submitting ? 'disabled' : ''}>${esc(t('composer.question.back'))}</button>` : `<span class="q-kbd-hint">${esc(t('composer.question.kbdHint', { max: fmtNumber(otherNum) }))}</span>`}
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-q-dismiss ${draft.submitting ? 'disabled' : ''}>${esc(t('composer.question.dismiss'))}</button>
          ${isLast
            ? `<button type="button" class="btn sm q-submit-btn" data-q-submit ${(!canSubmit || draft.submitting) ? 'disabled' : ''}>${esc(draft.submitting ? t('composer.question.submitting') : t('composer.question.submit'))}</button>`
            : `<button type="button" class="btn sm q-submit-btn" data-q-next ${(!canAdvance || draft.submitting) ? 'disabled' : ''}>${esc(t('composer.question.next'))}</button>`}
        </div>`
      : `<div class="q-foot q-foot-compact">
          <span class="q-kbd-hint">${esc(t('composer.question.kbdHint', { max: fmtNumber(otherNum) }))}</span>
          <span class="grow"></span>
          <button type="button" class="btn sm btn-ghost" data-q-dismiss ${draft.submitting ? 'disabled' : ''}>${esc(t('composer.question.dismiss'))}</button>
        </div>`

    questionDock.classList.remove('hidden')
    questionDock.innerHTML = `
      <div class="q-card">
        <div class="q-head">
          <span class="q-head-ic">${icon('message-2', 'ti-xs')}</span>
          <span class="q-head-title">${esc(stepBadge)}</span>
          ${multi ? `<span class="q-multi-hint">${esc(t('composer.question.multiHint'))}</span>` : ''}
          <span class="grow"></span>
          ${stepperHtml}
          <button type="button" class="icon-btn xs q-close-btn" data-q-dismiss title="${esc(t('composer.question.dismissTitle'))}" aria-label="${esc(t('composer.question.dismissTitle'))}" ${draft.submitting ? 'disabled' : ''}>${icon('x')}</button>
        </div>
        <div class="q-prompt" dir="auto">${esc(q.question)}</div>
        <div class="q-opts" role="menu">
          ${optsHtml}
          ${otherHtml}
        </div>
        ${footerHtml}
      </div>`

    if (focusOther) {
      requestAnimationFrame(() => {
        const inp = questionDock.querySelector('[data-q-other-input]')
        if (inp) {
          inp.focus({ preventScroll: true })
          inp.setSelectionRange(inp.value.length, inp.value.length)
        }
      })
    }
  }

  function handleQuestionOptionPick(optIdx) {
    const prompt = activeQuestionPrompt()
    const draft = ensureQuestionDraft(prompt)
    if (!prompt || !draft || draft.submitting) return
    const q = prompt.questions[draft.step]
    const entry = draft.items[draft.step]
    const opts = (q.options || []).map(parseQuestionOption)
    const opt = opts[optIdx]
    if (!opt) return

    if (q.isMultiSelect) {
      if (entry.selected.has(opt.label)) entry.selected.delete(opt.label)
      else entry.selected.add(opt.label)
      renderQuestionDock()
      return
    }

    entry.selected = new Set([opt.label])
    entry.otherOn = false
    if (prompt.questions.length === 1) {
      submitQuestionDraft(prompt, false)
    } else if (draft.step < prompt.questions.length - 1) {
      draft.step += 1
      renderQuestionDock()
    } else {
      renderQuestionDock()
    }
  }

  questionDock.addEventListener('click', (e) => {
    const prompt = activeQuestionPrompt()
    const draft = ensureQuestionDraft(prompt)
    if (!prompt || !draft || draft.submitting) return
    const q = prompt.questions[draft.step]
    const entry = draft.items[draft.step]

    const optBtn = e.target.closest('[data-q-opt]')
    if (optBtn) {
      handleQuestionOptionPick(Number(optBtn.dataset.qOpt))
      return
    }
    if (e.target.closest('[data-q-other]')) {
      if (q.isMultiSelect) {
        entry.otherOn = !entry.otherOn
      } else {
        entry.selected.clear()
        entry.otherOn = true
      }
      renderQuestionDock({ focusOther: entry.otherOn })
      return
    }
    const stepBtn = e.target.closest('[data-q-step]')
    if (stepBtn) {
      draft.step = Number(stepBtn.dataset.qStep)
      renderQuestionDock()
      return
    }
    if (e.target.closest('[data-q-prev]')) {
      draft.step = Math.max(0, draft.step - 1)
      renderQuestionDock()
      return
    }
    if (e.target.closest('[data-q-next]')) {
      draft.step = Math.min(prompt.questions.length - 1, draft.step + 1)
      renderQuestionDock()
      return
    }
    if (e.target.closest('[data-q-submit]')) {
      submitQuestionDraft(prompt, false)
      return
    }
    if (e.target.closest('[data-q-dismiss]')) {
      submitQuestionDraft(prompt, true)
    }
  })

  questionDock.addEventListener('input', (e) => {
    if (!e.target.matches('[data-q-other-input]')) return
    const prompt = activeQuestionPrompt()
    const draft = ensureQuestionDraft(prompt)
    if (!prompt || !draft) return
    const entry = draft.items[draft.step]
    entry.customText = e.target.value
    const isLast = draft.step === prompt.questions.length - 1
    const actionBtn = questionDock.querySelector(isLast ? '[data-q-submit]' : '[data-q-next]')
    if (actionBtn) {
      actionBtn.disabled = draft.submitting || (isLast ? !draft.items.some(itemHasAnswer) : !itemHasAnswer(entry))
    }
  })

  questionDock.addEventListener('keydown', (e) => {
    if (!e.target.matches('[data-q-other-input]')) return
    const prompt = activeQuestionPrompt()
    const draft = ensureQuestionDraft(prompt)
    if (!prompt || !draft || draft.submitting) return
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault()
      const entry = draft.items[draft.step]
      if (!itemHasAnswer(entry)) return
      if (draft.step < prompt.questions.length - 1) {
        draft.step += 1
        renderQuestionDock()
      } else {
        submitQuestionDraft(prompt, false)
      }
    } else if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      e.target.blur()
    }
  })

  document.addEventListener('keydown', (e) => {
    const prompt = activeQuestionPrompt()
    if (!prompt || !qDraft || qDraft.submitting) return
    if (hasModal() || hasPopover()) return
    const activeEl = document.activeElement
    const typing = activeEl && (activeEl.tagName === 'TEXTAREA' || activeEl.tagName === 'INPUT' || activeEl.isContentEditable)
    if (typing) return
    if (e.ctrlKey || e.metaKey || e.altKey) return

    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      submitQuestionDraft(prompt, true)
      return
    }
    if (/^[1-9]$/.test(e.key)) {
      const n = Number(e.key)
      const q = prompt.questions[qDraft.step]
      const opts = (q.options || []).map(parseQuestionOption)
      if (n >= 1 && n <= opts.length) {
        e.preventDefault()
        handleQuestionOptionPick(n - 1)
      } else if (n === opts.length + 1) {
        e.preventDefault()
        const entry = qDraft.items[qDraft.step]
        if (!q.isMultiSelect) entry.selected.clear()
        entry.otherOn = true
        renderQuestionDock({ focusOther: true })
      }
    }
  })

  // ── Multimodal image attachments (paste / drop / file picker) ──
  function addImageFiles(fileList) {
    const files = Array.from(fileList || []).filter((f) => f && f.type && f.type.startsWith('image/'))
    if (!files.length) return
    for (const file of files) {
      if (pendingImages.length >= MAX_ATTACH_IMAGES) {
        toast(tp('composer.toast.maxImages', MAX_ATTACH_IMAGES), 'info')
        break
      }
      if (file.size > MAX_IMAGE_BYTES) {
        toast(t('composer.toast.imageTooLarge', {
          name: bidi(file.name || t('composer.image.fallbackName')),
          limit: fmtBytes(MAX_IMAGE_BYTES),
        }), 'error')
        continue
      }
      const reader = new FileReader()
      reader.onload = () => {
        const result = String(reader.result || '')
        const comma = result.indexOf(',')
        if (comma < 0) return
        const base64 = result.slice(comma + 1)
        pendingImages.push({
          id: Math.random().toString(36).slice(2, 10),
          mimeType: file.type || 'image/png',
          dataBase64: base64,
          name: file.name || 'screenshot.png',
        })
        renderChips()
        renderSendState()
      }
      reader.readAsDataURL(file)
    }
  }

  ta.addEventListener('paste', (e) => {
    const items = e.clipboardData?.items
    if (!items) return
    const imgs = []
    for (const it of items) {
      if (it.kind === 'file' && it.type.startsWith('image/')) {
        const f = it.getAsFile()
        if (f) imgs.push(f)
      }
    }
    if (imgs.length) {
      e.preventDefault()
      addImageFiles(imgs)
    }
  })

  form.addEventListener('dragover', (e) => {
    if (e.dataTransfer?.types?.includes('Files')) {
      e.preventDefault()
      form.classList.add('is-dragover')
    }
  })
  form.addEventListener('dragleave', () => form.classList.remove('is-dragover'))
  form.addEventListener('drop', (e) => {
    form.classList.remove('is-dragover')
    if (e.dataTransfer?.files?.length) {
      const imgs = Array.from(e.dataTransfer.files).filter((f) => f.type.startsWith('image/'))
      if (imgs.length) {
        e.preventDefault()
        addImageFiles(imgs)
      }
    }
  })
  imageInput.addEventListener('change', () => {
    addImageFiles(imageInput.files)
    imageInput.value = ''
  })

  // ── Inline fuzzy @file and $skill autocomplete ──
  function closeMention() {
    clearTimeout(mentionState.timer)
    mentionState.open = false
    mentionState.items = []
    mentionPop.classList.add('hidden')
    mentionPop.innerHTML = ''
  }

  function renderMentionPop() {
    if (!mentionState.open || !mentionState.items.length) {
      mentionPop.classList.add('hidden')
      return
    }
    mentionPop.classList.remove('hidden')
    const isFile = mentionState.kind === '@'
    const head = isFile ? t('composer.mention.files') : t('composer.mention.skills')
    mentionPop.innerHTML = `<div class="mention-head">${esc(head)}</div>` +
      mentionState.items.map((it, i) => `
        <button type="button" class="mention-item${i === mentionState.idx ? ' active' : ''}" data-mi="${i}" role="option" aria-selected="${i === mentionState.idx}">
          ${icon(isFile ? 'file-text' : 'sparkles', 'ti-sm')}
          <span class="mention-primary truncate" dir="${isFile ? 'ltr' : 'auto'}">${esc(it.label)}</span>
          ${it.sub ? `<span class="mention-sub truncate" dir="${isFile ? 'ltr' : 'auto'}">${esc(it.sub)}</span>` : ''}
        </button>`).join('')
    mentionPop.querySelector('.mention-item.active')?.scrollIntoView({ block: 'nearest' })
  }

  function applyMention(idx) {
    const it = mentionState.items[idx]
    if (!it) return
    const end = ta.selectionStart ?? ta.value.length
    const token = mentionState.kind === '@'
      ? `@${/\s/.test(it.insert) ? `"${it.insert}"` : it.insert} `
      : `$${it.insert} `
    ta.value = ta.value.slice(0, mentionState.start) + token + ta.value.slice(end)
    const pos = mentionState.start + token.length
    drafts.set(currentKey, ta.value)
    closeMention()
    grow()
    ta.focus()
    ta.setSelectionRange(pos, pos)
  }

  mentionPop.addEventListener('pointerdown', (e) => {
    const b = e.target.closest('[data-mi]')
    if (!b) return
    e.preventDefault()
    applyMention(Number(b.dataset.mi))
  })

  function updateMentionTrigger() {
    if (inChatMode()) { closeMention(); return }
    const pos = ta.selectionStart ?? 0
    if (pos !== (ta.selectionEnd ?? 0)) { closeMention(); return }
    const before = ta.value.slice(0, pos)
    const m = before.match(/(?:^|\s)([@$])([^\s@$"']*)$/)
    if (!m) { closeMention(); return }
    const kind = m[1]
    const query = m[2] || ''
    const start = pos - query.length - 1
    mentionState.kind = kind
    mentionState.start = start
    mentionState.query = query
    mentionState.idx = 0
    const seq = ++mentionState.seq
    clearTimeout(mentionState.timer)

    if (kind === '$') {
      mentionState.timer = setTimeout(async () => {
        if (!cachedSkills) {
          try { cachedSkills = await api.skills() } catch { cachedSkills = [] }
        }
        if (seq !== mentionState.seq) return
        const loc = getResolvedLocale()
        const ql = query.toLocaleLowerCase(loc)
        const hits = (cachedSkills || [])
          .filter((sk) => !ql || `${sk.name} ${sk.description}`.toLocaleLowerCase(loc).includes(ql))
          .slice(0, 12)
          .map((sk) => ({ label: sk.name, sub: sk.description, insert: sk.name }))
        if (!hits.length) { closeMention(); return }
        mentionState.items = hits
        mentionState.open = true
        renderMentionPop()
      }, 30)
    } else {
      const tid = state.route.type === 'thread' ? state.activeThreadId : null
      const proj = contextProject()
      if (!tid && !proj) { closeMention(); return }
      mentionState.timer = setTimeout(async () => {
        try {
          const hits = tid
            ? await api.threadFiles(tid, query, 14)
            : await api.projectFiles(proj.id, query, 14)
          if (seq !== mentionState.seq) return
          if (!hits || !hits.length) { closeMention(); return }
          mentionState.items = hits.map((f) => {
            const p = f.path || ''
            const slash = p.lastIndexOf('/')
            return {
              label: slash >= 0 ? p.slice(slash + 1) : p,
              sub: slash >= 0 ? p.slice(0, slash) : '',
              insert: p,
            }
          })
          mentionState.open = true
          renderMentionPop()
        } catch {
          if (seq === mentionState.seq) closeMention()
        }
      }, 65)
    }
  }

  // ── Textarea ──
  function grow() {
    ta.style.height = 'auto'
    ta.style.height = `${Math.min(ta.scrollHeight, 240)}px`
    renderSendState()
  }
  ta.addEventListener('input', () => {
    drafts.set(currentKey, ta.value)
    grow()
    updateMentionTrigger()
    frame('ctx-ring', renderContext)
  })
  ta.addEventListener('blur', () => {
    setTimeout(() => { if (document.activeElement !== ta) closeMention() }, 120)
  })
  ta.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return
    if (mentionState.open && mentionState.items.length) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        mentionState.idx = (mentionState.idx + 1) % mentionState.items.length
        renderMentionPop()
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        mentionState.idx = (mentionState.idx - 1 + mentionState.items.length) % mentionState.items.length
        renderMentionPop()
        return
      }
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey)) {
        e.preventDefault()
        applyMention(mentionState.idx)
        return
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        closeMention()
        return
      }
    }
    if (e.key !== 'Enter') return
    const modEnter = state.settings?.sendKey === 'mod-enter'
    if (modEnter) {
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault()
        submit()
      }
    } else if (!e.shiftKey) {
      e.preventDefault()
      submit()
    }
  })

  form.addEventListener('submit', (e) => { e.preventDefault(); submit() })

  async function submit() {
    closeMention()
    const text = ta.value
    const hasImages = pendingImages.length > 0
    if ((!text.trim() && !hasImages) || state.sending) return
    const runningNow = state.route.type === 'thread' && isRunning()
    const attachments = pendingImages.map((img) => ({
      kind: 'image',
      mimeType: img.mimeType,
      dataBase64: img.dataBase64,
      name: img.name,
    }))
    const turnMode = state.draft.turnMode || 'normal'
    const keyAtSend = currentKey
    const prevImages = pendingImages.slice()
    ta.value = ''
    pendingImages = []
    drafts.delete(keyAtSend)
    renderChips()
    grow()
    let restoreKey = keyAtSend
    const ok = await send(text, (id) => { restoreKey = `t:${id}` }, {
      attachments,
      turnMode,
      queueIfRunning: runningNow,
    })
    if (!ok) {
      const newer = drafts.get(restoreKey)
      const restored = newer ? `${text}\n${newer}` : text
      drafts.set(restoreKey, restored)
      if (currentKey === restoreKey) {
        ta.value = restored
        pendingImages = prevImages
        renderChips()
        grow()
      }
    }
  }

  stopBtn.addEventListener('click', () => stop())

  // ── Model & Effort controls ──
  mcModel.addEventListener('click', () => {
    hideContextPop(true)
    if (mcModel.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    openModelPicker(mcModel)
  })
  mcEffort.addEventListener('click', () => {
    hideContextPop(true)
    if (mcEffort.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    const sel = composerSelection()
    if (!sel) { openSettings('providers'); return }
    openEffortPicker(mcEffort, sel)
  })

  function openEffortPicker(anchor, sel) {
    const levels = effortLevels(sel)
    const current = sel.effort || 'High'
    const effortTitle = t('composer.effort.title')
    const box = el(`
      <div class="effort-picker">
        <div class="effort-picker-head">${esc(effortTitle)}</div>
        <div class="effort-picker-list" role="listbox" aria-label="${esc(effortTitle)}"></div>
      </div>
    `)
    const listEl = box.querySelector('.effort-picker-list')
    const buttons = []

    for (const lvl of levels) {
      const active = lvl === current
      const desc = effortDesc(lvl)
      const item = el(`
        <button type="button" class="effort-item" role="menuitemradio" aria-checked="${active}">
          <span class="grow">
            <span class="effort-item-name">${esc(effortDisplay(lvl))}</span>
            ${desc ? `<span class="effort-item-sub">${esc(desc)}</span>` : ''}
          </span>
          ${active ? icon('check', 'picker-check') : ''}
        </button>
      `)
      item.addEventListener('click', () => {
        closePopover()
        setSelection({ ...sel, effort: lvl })
      })
      listEl.appendChild(item)
      buttons.push(item)
    }

    let idx = Math.max(0, levels.indexOf(current))
    const onKey = (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        idx = (idx + 1) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        idx = (idx - 1 + buttons.length) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        closePopover()
        ta.focus({ preventScroll: true })
      }
    }
    box.addEventListener('keydown', onKey)
    openPopover(anchor, box, { placement: 'top', align: 'end', className: 'popover-effort' })
    requestAnimationFrame(() => buttons[idx]?.focus({ preventScroll: true }))
  }

  function openModelPicker(anchor) {
    if (!state.providers.length) {
      openSettings('providers')
      return
    }
    const sel = composerSelection()
    const providers = state.providers.filter((p) => p.enabled)
    const box = el(`
      <div class="picker">
        <div class="picker-head">
          <label class="picker-search">
            ${icon('search')}
            <input type="search" dir="auto" placeholder="${esc(t('composer.model.searchPlaceholder'))}" aria-label="${esc(t('composer.model.searchLabel'))}" autocomplete="off" spellcheck="false" />
            <button type="button" class="picker-clear hidden" aria-label="${esc(t('composer.model.clearSearch'))}">${icon('x')}</button>
          </label>
          ${providers.length > 1 ? `<div class="picker-tabs" role="group" aria-label="${esc(t('composer.model.filterByProvider'))}"></div>` : ''}
        </div>
        <div class="picker-list" role="listbox" aria-label="${esc(t('composer.model.listLabel'))}"></div>
        <div class="picker-foot">
          <button type="button" class="menu-item" data-manage>
            ${icon('adjustments')}
            <span class="grow">${esc(t('composer.model.manageProviders'))}</span>
            ${icon('chevron-right', 'picker-foot-chev')}
          </button>
        </div>
      </div>
    `)

    const searchInput = box.querySelector('.picker-search input')
    const clearBtn = box.querySelector('.picker-clear')
    const tabsEl = box.querySelector('.picker-tabs')
    const listEl = box.querySelector('.picker-list')
    const manageBtn = box.querySelector('[data-manage]')

    let query = ''
    let activeProvider = 'all'
    let focusIndex = -1
    let rowButtons = []

    function pickModel(p, m) {
      if (!p.available) {
        closePopover()
        if (Array.isArray(p.authMethods) && p.authMethods.length) {
          openAuthFlowModal(p, { mode: p.authState === 'expired' ? 'reconnect' : 'connect' })
        } else {
          openSettings('providers')
        }
        return
      }
      closePopover()
      const levels = m.effortLevels && m.effortLevels.length ? m.effortLevels : null
      let effort = sel?.effort || m.defaultEffort || state.settings?.defaultEffort || 'High'
      if (levels && !levels.includes(effort)) effort = m.defaultEffort || levels[levels.length - 1]
      setSelection({ providerId: p.id, modelId: m.id, effort })
    }

    function renderTabs() {
      if (!tabsEl) return
      tabsEl.innerHTML = ''
      const makeTab = (id, html) => {
        const b = el(`<button type="button" class="picker-tab" aria-pressed="${activeProvider === id}">${html}</button>`)
        b.addEventListener('click', () => {
          activeProvider = id
          renderTabs()
          renderList()
          repositionPopover()
          searchInput.focus({ preventScroll: true })
        })
        tabsEl.appendChild(b)
      }
      makeTab('all', `<span>${esc(t('composer.model.tabAll'))}</span>`)
      for (const p of providers) {
        makeTab(p.id, `${providerLogoHtml(p, 'cpu', 'brand-logo-xs')}<span class="truncate">${esc(p.name)}</span>`)
      }
    }

    function setFocus(idx, scroll = true) {
      rowButtons.forEach((b) => b.classList.remove('kbd'))
      if (!rowButtons.length || idx < 0) { focusIndex = -1; return }
      focusIndex = ((idx % rowButtons.length) + rowButtons.length) % rowButtons.length
      const target = rowButtons[focusIndex]
      target.classList.add('kbd')
      if (scroll) target.scrollIntoView({ block: 'nearest' })
    }

    function matchesQuery(p, m, tokens, loc) {
      if (!tokens.length) return true
      const hay = `${m.label || ''} ${m.id || ''} ${p.name || ''}`.toLocaleLowerCase(loc)
      return tokens.every((tok) => hay.includes(tok))
    }

    function renderList() {
      listEl.innerHTML = ''
      rowButtons = []
      focusIndex = -1
      const loc = getResolvedLocale()
      const tokens = query.trim().toLocaleLowerCase(loc).split(/\s+/).filter(Boolean)
      const visibleProviders = activeProvider === 'all'
        ? providers
        : providers.filter((p) => p.id === activeProvider)

      if (!visibleProviders.length) {
        listEl.appendChild(el(`<div class="picker-empty"><span>${esc(t('composer.model.noProviders'))}</span></div>`))
        return
      }

      let totalMatches = 0
      let renderedGroups = 0

      for (const p of visibleProviders) {
        const matched = p.models.filter((m) => matchesQuery(p, m, tokens, loc))
        if (tokens.length && !matched.length) continue
        const canAuth = Array.isArray(p.authMethods) && p.authMethods.length > 0
        const needsSignIn = !p.available && canAuth
        const status = p.available ? '' : (p.statusDetail || t('composer.provider.status.unavailable'))
        const bill = billingMeta(p.billingSource)
        const showHeader = activeProvider === 'all' || !!status

        if (showHeader) {
          const activeAcct = (p.accounts || []).find((a) => a.active) || (p.accounts || [])[0]
          const acctTip = redactEmailsPlain(cleanAccountText(activeAcct?.planLabel || activeAcct?.displayName || p.authAccount || ''))
          const groupTitle = acctTip
            ? t('composer.model.groupTitleAcct', { provider: p.name, account: acctTip, billing: bill.label })
            : t('composer.model.groupTitle', { provider: p.name, billing: bill.label })
          const header = el(`
            <div class="picker-group${renderedGroups > 0 ? ' spaced' : ''}" title="${esc(groupTitle)}">
              ${providerLogoHtml(p, 'cpu', 'brand-logo-xs')}
              <span class="grow truncate">${esc(p.name)}</span>
              <span class="billing-pill xs ${bill.cls}">${esc(bill.short)}</span>
              ${status
                ? (needsSignIn
                  ? `<button type="button" class="badge ${p.authState === 'pending' ? 'info' : p.authState === 'expired' ? 'danger' : 'warn'} badge-btn" data-open-auth>${esc(shortStatus(p))}</button>`
                  : `<span class="badge warn">${esc(shortStatus(p))}</span>`)
                : `<span class="picker-group-count">${esc(fmtNumber(matched.length))}</span>`}
            </div>
          `)
          const authBtn = header.querySelector('[data-open-auth]')
          if (authBtn) {
            authBtn.addEventListener('click', (e) => {
              e.stopPropagation()
              closePopover()
              openAuthFlowModal(p, { mode: p.authState === 'expired' ? 'reconnect' : 'connect' })
            })
          }
          listEl.appendChild(header)
        }
        renderedGroups++

        if (!matched.length) {
          listEl.appendChild(el(`<div class="picker-item" aria-disabled="true"><span class="grow"><span class="picker-item-name muted">${esc(t('composer.model.noModels'))}</span></span></div>`))
          continue
        }

        for (const m of matched) {
          totalMatches++
          const selected = !!(sel && sel.providerId === p.id && sel.modelId === m.id)
          const label = m.label || m.id
          // Only show raw model id as a quiet second line if the search specifically matched the id (not the label).
          const showSub = tokens.length > 0 && label !== m.id && !tokens.every((tok) => label.toLocaleLowerCase(loc).includes(tok))
          const ctxLabel = m.contextWindow ? fmtCompact(m.contextWindow) : ''
          const item = el(`
            <button type="button" class="picker-item" role="menuitemradio" aria-checked="${selected}" ${p.available ? '' : 'aria-disabled="true"'} title="${esc(m.id)}">
              <span class="picker-icon">${modelLogoHtml(m.id, label, p)}</span>
              <span class="grow">
                <span class="picker-item-name truncate" dir="ltr">${esc(label)}</span>
                ${showSub ? `<span class="picker-item-sub truncate" dir="ltr">${esc(m.id)}</span>` : ''}
              </span>
              ${ctxLabel ? `<span class="picker-ctx">${esc(ctxLabel)}</span>` : ''}
              ${selected ? icon('check', 'picker-check') : ''}
            </button>
          `)
          item.addEventListener('click', () => pickModel(p, m))
          item.addEventListener('pointerenter', () => {
            const idx = rowButtons.indexOf(item)
            if (idx >= 0) setFocus(idx, false)
          })
          listEl.appendChild(item)
          if (p.available) rowButtons.push(item)
        }
      }

      if (!totalMatches && tokens.length) {
        const empty = el(`
          <div class="picker-empty">
            <span>${esc(t('composer.model.noMatch', { query: bidi(query.trim()) }))}</span>
            <button type="button" class="btn sm btn-ghost" data-reset-q>${esc(t('composer.model.clearSearch'))}</button>
          </div>
        `)
        empty.querySelector('[data-reset-q]').addEventListener('click', () => {
          query = ''
          searchInput.value = ''
          clearBtn.classList.add('hidden')
          renderList()
          repositionPopover()
          searchInput.focus({ preventScroll: true })
        })
        listEl.appendChild(empty)
      } else if (tokens.length && rowButtons.length) {
        setFocus(0, false)
      }
    }

    searchInput.addEventListener('input', () => {
      query = searchInput.value
      clearBtn.classList.toggle('hidden', !query)
      renderList()
      repositionPopover()
    })

    clearBtn.addEventListener('click', () => {
      query = ''
      searchInput.value = ''
      clearBtn.classList.add('hidden')
      renderList()
      repositionPopover()
      searchInput.focus({ preventScroll: true })
    })

    searchInput.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setFocus(focusIndex < 0 ? 0 : focusIndex + 1)
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        setFocus(focusIndex < 0 ? rowButtons.length - 1 : focusIndex - 1)
      } else if (e.key === 'Enter') {
        e.preventDefault()
        const btn = focusIndex >= 0 ? rowButtons[focusIndex] : rowButtons[0]
        if (btn) btn.click()
      } else if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        if (query) {
          query = ''
          searchInput.value = ''
          clearBtn.classList.add('hidden')
          renderList()
          repositionPopover()
        } else {
          closePopover()
          ta.focus({ preventScroll: true })
        }
      }
    })

    manageBtn.addEventListener('click', () => {
      closePopover()
      openSettings('providers')
    })

    renderTabs()
    renderList()
    openPopover(anchor, box, { placement: 'top', align: 'end', className: 'popover-picker' })
    requestAnimationFrame(() => {
      const selectedEl = listEl.querySelector('[aria-checked="true"]')
      if (selectedEl) selectedEl.scrollIntoView({ block: 'nearest' })
      searchInput.focus({ preventScroll: true })
    })
  }

  // ── Quick actions (+) ──
  plus.addEventListener('click', () => {
    hideContextPop(true)
    if (plus.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    openQuickActions()
  })

  function openQuickActions() {
    const box = document.createElement('div')
    box.style.minWidth = '248px'
    const chat = inChatMode()
    const inThread = state.route.type === 'thread'
    const wtOn = !inThread && state.draft.createWorktree
    box.innerHTML = chat
      ? `<button type="button" class="menu-item" data-q="image">${icon('palette')}<span class="grow">${esc(t('composer.quick.image'))}<span class="sub">${esc(t('composer.quick.imageSub'))}</span></span></button>`
      : `
      <button type="button" class="menu-item" data-q="image">${icon('palette')}<span class="grow">${esc(t('composer.quick.image'))}<span class="sub">${esc(t('composer.quick.imageSub'))}</span></span></button>
      <button type="button" class="menu-item" data-q="attach">${icon('paperclip')}<span class="grow">${esc(t('composer.quick.attachPath'))}<span class="sub">${esc(t('composer.quick.attachPathSub'))}</span></span></button>
      <button type="button" class="menu-item" data-q="worktree">${icon('git-branch')}<span class="grow">${esc(inThread ? t('composer.quick.worktreeThread') : t('composer.quick.createWorktree'))}<span class="sub">${esc(inThread ? t('composer.quick.worktreeThreadSub') : t('composer.quick.createWorktreeSub'))}</span></span>${wtOn ? icon('check', 'check') : ''}</button>
      <button type="button" class="menu-item" data-q="slash">${icon('slash')}<span class="grow">${esc(t('composer.quick.slash'))}<span class="sub" dir="ltr">/handoff, /plan, /review, /test…</span></span>${icon('chevron-right')}</button>`
    box.addEventListener('click', (e) => {
      const q = e.target.closest('[data-q]')?.dataset.q
      if (q === 'image') { closePopover(); imageInput.click() }
      else if (q === 'attach') showAttach(box)
      else if (q === 'slash') showSlash(box)
      else if (q === 'worktree') {
        closePopover()
        if (inThread) createWorktreeThread()
        else {
          state.draft.createWorktree = !state.draft.createWorktree
          renderChips()
        }
      }
    })
    openPopover(plus, box, { placement: 'top', align: 'start' })
  }

  function showAttach(box) {
    box.innerHTML = `
      <div class="menu-label">${icon('paperclip', 'ti-sm')}<span class="grow">${esc(t('composer.quick.attachPath'))}</span></div>
      <form class="menu-form">
        <input class="input mono" dir="ltr" placeholder="src/main.rs" autofocus spellcheck="false" />
        <div class="row">
          <button type="button" class="btn sm btn-ghost" data-cancel>${esc(t('common.cancel'))}</button>
          <button type="submit" class="btn sm btn-light">${esc(t('composer.attach'))}</button>
        </div>
      </form>`
    const input = box.querySelector('input')
    box.querySelector('[data-cancel]').addEventListener('click', () => closePopover())
    box.querySelector('form').addEventListener('submit', (e) => {
      e.preventDefault()
      const v = input.value.trim()
      if (!v) return
      closePopover()
      insertAtCursor(`@${/\s/.test(v) ? `"${v}"` : v} `)
    })
    repositionPopover()
    input.focus()
  }

  function showSlash(box) {
    box.innerHTML = `<div class="menu-label">${icon('slash', 'ti-sm')}<span class="grow">${esc(t('composer.slash.title'))}</span></div>` +
      SLASH_COMMANDS.map((c) => `<button type="button" class="menu-item" data-cmd="${esc(c.cmd)}"><span class="grow"><span class="mono" dir="ltr">${esc(c.cmd)}</span><span class="sub" style="font-family:var(--font)">${esc(t(c.descKey))}</span></span></button>`).join('')
    box.addEventListener('click', (e) => {
      const b = e.target.closest('[data-cmd]')
      if (!b) return
      closePopover()
      const cmd = b.dataset.cmd + ' '
      ta.value = ta.value.startsWith('/') ? ta.value.replace(/^\/\S*\s?/, cmd) : cmd + ta.value
      drafts.set(currentKey, ta.value)
      grow()
      ta.focus()
      ta.setSelectionRange(cmd.length, cmd.length)
    })
    repositionPopover()
  }

  async function createWorktreeThread() {
    const s = activeSummary()
    try {
      const detail = await api.createThread({
        projectId: s?.projectId || null,
        modelSelection: composerSelection(),
        permissionMode: composerPermission(),
        createWorktree: true,
      })
      socket.subscribeThread(detail.summary.id)
      navigate({ type: 'thread', id: detail.summary.id })
      toast(
        detail.summary.branch
          ? t('composer.toast.worktreeReady', { branch: bidi(detail.summary.branch) })
          : t('composer.toast.worktreeCreated'),
        'ok',
      )
    } catch (err) {
      toast(t('composer.toast.worktreeFailed', { error: bidi(err.message) }), 'error')
    }
  }

  function insertAtCursor(text) {
    const start = ta.selectionStart ?? ta.value.length
    const end = ta.selectionEnd ?? ta.value.length
    const before = ta.value.slice(0, start)
    const pad = before && !/\s$/.test(before) ? ' ' : ''
    ta.value = before + pad + text + ta.value.slice(end)
    const pos = (before + pad + text).length
    drafts.set(currentKey, ta.value)
    grow()
    ta.focus()
    ta.setSelectionRange(pos, pos)
  }

  function renderChips() {
    const inThread = state.route.type === 'thread'
    const parts = []
    if (!inChatMode() && !inThread && state.draft.createWorktree) {
      parts.push(`<span class="chip">${icon('git-branch')}${esc(t('composer.chip.worktree'))}<button type="button" aria-label="${esc(t('composer.chip.removeWorktree'))}" data-x-wt>${icon('x', 'ti-xs')}</button></span>`)
    }
    const rmImgLbl = t('composer.chip.removeImage')
    for (const img of pendingImages) {
      const src = `data:${img.mimeType};base64,${img.dataBase64}`
      parts.push(`<span class="chip chip-img" title="${esc(img.name)}"><img src="${src}" alt="${esc(img.name)}" /><span class="truncate" dir="auto">${esc(img.name)}</span><button type="button" aria-label="${esc(rmImgLbl)}" data-x-img="${esc(img.id)}">${icon('x', 'ti-xs')}</button></span>`)
    }
    chips.innerHTML = parts.join('')
    const xWt = chips.querySelector('[data-x-wt]')
    if (xWt) xWt.addEventListener('click', () => { state.draft.createWorktree = false; renderChips() })
    chips.querySelectorAll('[data-x-img]').forEach((b) => {
      b.addEventListener('click', () => {
        pendingImages = pendingImages.filter((x) => x.id !== b.dataset.xImg)
        renderChips()
        renderSendState()
      })
    })
  }

  // ── Meta row: host + permission picker ──
  hostBtn.addEventListener('click', () => setUI({ infoCard: !state.ui.infoCard }))
  permBtn.addEventListener('click', () => {
    hideContextPop(true)
    if (permBtn.getAttribute('aria-expanded') === 'true') { closePopover(); return }
    openPermissionPicker(permBtn)
  })

  // ── Context window indicator & hover popout ──
  let ctxPop = null
  let ctxPinned = false
  let ctxOpenTimer = null
  let ctxCloseTimer = null

  function computeContextMetrics() {
    const sel = composerSelection()
    const prov = sel ? providerById(sel.providerId) : null
    const model = sel ? modelOf(sel) : null
    const label = modelLabel(sel)
    const limitInferred = !(model && model.contextWindow > 0)
    const limit = limitInferred ? inferContextWindow(sel?.modelId, label) : model.contextWindow

    const msgs = (state.route.type === 'thread' && state.detail && state.detail.summary.id === state.route.id)
      ? (state.detail.messages || [])
      : []

    let totalIn = 0
    let totalOut = 0
    let totalCost = 0
    let toolSteps = 0
    let turns = 0
    let lastMeasuredIdx = -1
    let lastSpeed = 0

    for (let i = 0; i < msgs.length; i++) {
      const m = msgs[i]
      if (m.role === 'assistant') turns++
      if (m.inputTokens > 0) totalIn += m.inputTokens
      if (m.outputTokens > 0) totalOut += m.outputTokens
      if (m.costUsd > 0) totalCost += m.costUsd
      if (m.toolSteps && m.toolSteps.length) {
        for (const s of m.toolSteps) if (s.name !== '__progress__') toolSteps++
      }
      if (m.inputTokens > 0) lastMeasuredIdx = i
      if (m.tokensPerSec > 0) lastSpeed = m.tokensPerSec
    }

    let convTokens = 0
    let usageEstimated = false
    let lastIn = 0
    let lastOut = 0
    if (lastMeasuredIdx >= 0) {
      const lastM = msgs[lastMeasuredIdx]
      lastIn = lastM.inputTokens || 0
      lastOut = lastM.outputTokens || 0
      convTokens = lastIn + lastOut
      for (let i = lastMeasuredIdx + 1; i < msgs.length; i++) {
        convTokens += estimateMsgTokens(msgs[i])
      }
    } else if (msgs.length > 0) {
      for (const m of msgs) convTokens += estimateMsgTokens(m)
      usageEstimated = convTokens > 0
    }

    const draftText = ta.value.trim()
    const draftTokens = draftText ? Math.ceil(draftText.length / 4) : 0
    const usedTokens = convTokens + draftTokens
    const remaining = Math.max(0, limit - usedTokens)
    const pct = limit > 0 ? (usedTokens / limit) * 100 : 0
    const convPct = limit > 0 ? Math.min(100, (convTokens / limit) * 100) : 0
    const draftPct = limit > 0 ? Math.min(Math.max(0, 100 - convPct), (draftTokens / limit) * 100) : 0
    const level = usedTokens === 0 ? 'empty' : pct >= 85 ? 'high' : pct >= 65 ? 'warn' : 'ok'

    return {
      sel, prov, model, label, limit, limitInferred,
      msgsCount: msgs.length, turns, toolSteps,
      convTokens, draftTokens, usedTokens, remaining,
      pct, convPct, draftPct, level, usageEstimated,
      lastIn, lastOut, totalIn, totalOut, totalCost, lastSpeed,
    }
  }

  function renderContextPopContent(pop, m) {
    pop.dataset.level = m.level
    const isEst = m.usageEstimated || m.limitInferred
    const sessionParts = []
    if (m.totalIn + m.totalOut > 0) sessionParts.push(t('composer.ctx.tokens', { count: fmtCompact(m.totalIn + m.totalOut) }))
    if (m.turns > 0) sessionParts.push(tp('composer.ctx.turns', m.turns))
    const costStr = m.totalCost > 0 ? fmtCurrency(m.totalCost) : ''
    if (costStr) sessionParts.push(costStr)
    const speedStr = fmtTps(m.lastSpeed)
    const estSuffix = `<span class="muted"> ${esc(t('composer.ctx.estShort'))}</span>`

    const rows = []
    rows.push(`
      <div class="ctx-row">
        <span class="ctx-k">${esc(t('composer.ctx.model'))}</span>
        <span class="ctx-v ctx-model-v" dir="ltr">${modelLogoHtml(m.sel?.modelId, m.label, m.prov)}<span class="truncate">${esc(m.label)}</span></span>
      </div>`)
    rows.push(`
      <div class="ctx-row">
        <span class="ctx-k">${esc(t('composer.ctx.window'))}</span>
        <span class="ctx-v num">${esc(t('composer.ctx.tokensExact', { count: fmtNumber(Math.max(0, Math.round(m.limit || 0))) }))}${m.limitInferred ? estSuffix : ''}</span>
      </div>`)
    if (m.msgsCount > 0) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">${esc(t('composer.ctx.conversation'))}</span>
          <span class="ctx-v num">${esc(t('composer.ctx.tokensExact', { count: fmtNumber(Math.max(0, Math.round(m.convTokens || 0))) }))}${m.usageEstimated ? estSuffix : ''}</span>
        </div>`)
    }
    if (m.draftTokens > 0) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">${esc(t('composer.ctx.draft'))}</span>
          <span class="ctx-v num ctx-v-draft" dir="ltr">${esc(t('composer.ctx.tokensAdded', { count: fmtNumber(Math.max(0, Math.round(m.draftTokens || 0))) }))}</span>
        </div>`)
    }
    if (m.lastIn > 0) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">${esc(t('composer.ctx.lastTurn'))}</span>
          <span class="ctx-v num">${esc(t('composer.ctx.inOut', { in: fmtCompact(m.lastIn), out: fmtCompact(m.lastOut) }))}</span>
        </div>`)
    }
    if (sessionParts.length) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">${esc(t('composer.ctx.threadTotal'))}</span>
          <span class="ctx-v num">${esc(sessionParts.join(' · '))}</span>
        </div>`)
    }
    if (speedStr) {
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">${esc(t('composer.ctx.lastSpeed'))}</span>
          <span class="ctx-v num">${esc(speedStr)}</span>
        </div>`)
    }
    const activeSel = composerSelection()
    const activeProv = activeSel ? providerById(activeSel.providerId) : null
    if (activeProv) {
      const bill = billingMeta(activeProv.billingSource)
      const acct = (activeProv.accounts || []).find((a) => a.active) || (activeProv.accounts || [])[0]
      const acctName = acct?.email || acct?.displayName || activeProv.authAccount || ''
      const methodTxt = acct ? authMethodLabel(acct.authKind, acct.methodId) : ''
      rows.push(`
        <div class="ctx-row">
          <span class="ctx-k">${esc(t('composer.ctx.billing'))}</span>
          <span class="ctx-v"><span class="billing-pill xs ${bill.cls}">${esc(bill.label)}</span></span>
        </div>`)
      if (acctName || methodTxt) {
        const cleanAcct = cleanAccountText(acctName)
        rows.push(`
          <div class="ctx-row">
            <span class="ctx-k">${esc(t('composer.ctx.account'))}</span>
            <span class="ctx-v truncate" title="${esc(redactEmailsPlain([cleanAcct, methodTxt].filter(Boolean).join(' · ')))}">${maskEmailsHtml(cleanAcct || methodTxt)}</span>
          </div>`)
      }
    }
    const msgsSummary = m.msgsCount === 0
      ? t('composer.ctx.emptyThread')
      : (m.toolSteps
        ? t('composer.ctx.msgsAndTools', { msgs: tp('composer.ctx.msgs', m.msgsCount), tools: tp('composer.ctx.tools', m.toolSteps) })
        : tp('composer.ctx.msgs', m.msgsCount))
    rows.push(`
      <div class="ctx-row">
        <span class="ctx-k">${esc(t('composer.ctx.messages'))}</span>
        <span class="ctx-v num">${esc(msgsSummary)}</span>
      </div>`)

    const usedOfLimitHtml = esc(t('composer.ctx.usedOfLimit', { used: '\u0001', limit: '\u0002' }))
      .replace('\u0001', `<strong class="num">${esc(fmtCompact(m.usedTokens))}</strong>`)
      .replace('\u0002', `<span class="muted num">${esc(fmtCompact(m.limit))}</span>`)

    pop.innerHTML = `
      <div class="ctx-head">
        <span class="ctx-title">${esc(t('composer.ctx.title'))}${isEst ? `<span class="ctx-est">${esc(t('composer.ctx.est'))}</span>` : ''}</span>
        <span class="ctx-pct num">${esc(fmtPct(m.pct))}</span>
      </div>
      <div class="ctx-meter">
        <div class="ctx-meter-nums">
          <span>${usedOfLimitHtml}</span>
          <span class="ctx-rem num">${esc(t('composer.ctx.left', { count: fmtCompact(m.remaining) }))}</span>
        </div>
        <div class="ctx-bar" role="progressbar" aria-valuenow="${Math.min(100, Math.round(m.pct))}" aria-valuetext="${esc(fmtPct(m.pct))}" aria-valuemin="0" aria-valuemax="100">
          <i class="ctx-bar-conv" style="width:${m.convPct.toFixed(2)}%"></i>
          ${m.draftPct > 0 ? `<i class="ctx-bar-draft" style="width:${m.draftPct.toFixed(2)}%"></i>` : ''}
        </div>
      </div>
      <div class="ctx-rows">${rows.join('')}</div>
      ${m.pct >= 80 ? `<div class="ctx-hint">${icon('alert-triangle', 'ti-xs')}<span>${esc(t('composer.ctx.nearLimit'))}</span></div>` : ''}
    `
  }

  function placeContextPop() {
    if (!ctxPop) return
    const r = ctxBtn.getBoundingClientRect()
    const pw = ctxPop.offsetWidth
    const ph = ctxPop.offsetHeight
    const gap = 10
    const top = r.top - ph - gap >= 8 ? r.top - ph - gap : r.bottom + gap
    const left = clamp(r.left + r.width / 2 - pw / 2, 8, innerWidth - pw - 8)
    ctxPop.style.left = `${Math.round(left)}px`
    ctxPop.style.top = `${Math.round(clamp(top, 8, innerHeight - ph - 8))}px`
    ctxPop.classList.toggle('from-top', top > r.top)
  }

  function onCtxOutsideDown(e) {
    if (!ctxPop) return
    if (ctxPop.contains(e.target) || ctxBtn.contains(e.target)) return
    hideContextPop(true)
  }
  function onCtxKey(e) {
    if (e.key === 'Escape' && ctxPop) {
      e.preventDefault()
      hideContextPop(true)
    }
  }
  function onCtxResize() { hideContextPop(true) }

  function showContextPop(pin = false) {
    clearTimeout(ctxOpenTimer)
    clearTimeout(ctxCloseTimer)
    if (!pin && hasPopover()) return
    if (pin) closePopover()
    if (ctxPop) {
      if (pin) ctxPinned = true
      renderContextPopContent(ctxPop, computeContextMetrics())
      placeContextPop()
      return
    }
    ctxPinned = pin
    const layer = document.getElementById('layer-popovers') || document.body
    const pop = document.createElement('div')
    pop.className = 'popover ctx-pop'
    pop.setAttribute('role', 'tooltip')
    renderContextPopContent(pop, computeContextMetrics())
    layer.appendChild(pop)
    ctxPop = pop
    ctxBtn.setAttribute('aria-expanded', 'true')
    placeContextPop()

    pop.addEventListener('click', (e) => { handleEmailBlurClick(e) })
    pop.addEventListener('pointerenter', () => clearTimeout(ctxCloseTimer))
    pop.addEventListener('pointerleave', () => { if (!ctxPinned) scheduleHideContextPop() })
    document.addEventListener('pointerdown', onCtxOutsideDown, true)
    document.addEventListener('keydown', onCtxKey, true)
    addEventListener('resize', onCtxResize)
  }

  function scheduleHideContextPop() {
    clearTimeout(ctxOpenTimer)
    clearTimeout(ctxCloseTimer)
    ctxCloseTimer = setTimeout(() => {
      if (!ctxPinned) hideContextPop()
    }, 150)
  }

  function hideContextPop(immediate = false) {
    clearTimeout(ctxOpenTimer)
    clearTimeout(ctxCloseTimer)
    ctxPinned = false
    if (!ctxPop) return
    const pop = ctxPop
    ctxPop = null
    ctxBtn.setAttribute('aria-expanded', 'false')
    document.removeEventListener('pointerdown', onCtxOutsideDown, true)
    document.removeEventListener('keydown', onCtxKey, true)
    removeEventListener('resize', onCtxResize)
    const reduced = immediate || document.documentElement.classList.contains('reduced') ||
      (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)
    if (reduced) {
      pop.remove()
    } else {
      pop.classList.add('closing')
      setTimeout(() => pop.remove(), 115)
    }
  }

  ctxBtn.addEventListener('pointerenter', () => {
    clearTimeout(ctxCloseTimer)
    if (ctxPop || hasPopover()) return
    ctxOpenTimer = setTimeout(() => showContextPop(false), 70)
  })
  ctxBtn.addEventListener('pointerleave', () => {
    clearTimeout(ctxOpenTimer)
    if (!ctxPinned) scheduleHideContextPop()
  })
  ctxBtn.addEventListener('focus', () => {
    if (!ctxPop && !hasPopover()) showContextPop(false)
  })
  ctxBtn.addEventListener('blur', () => {
    if (!ctxPinned) scheduleHideContextPop()
  })
  ctxBtn.addEventListener('click', (e) => {
    e.stopPropagation()
    if (ctxPop && ctxPinned) hideContextPop()
    else showContextPop(true)
  })

  function renderContext() {
    const m = computeContextMetrics()
    ctxBtn.dataset.level = m.level
    const visualPct = m.usedTokens === 0 ? 0 : Math.min(100, Math.max(3.5, m.pct))
    const offset = +(CTX_CIRC * (1 - visualPct / 100)).toFixed(3)
    ctxFill.setAttribute('stroke-dashoffset', String(offset))
    ctxBtn.setAttribute('aria-label', t('composer.ctx.ariaLabel', {
      pct: fmtPct(m.pct),
      used: fmtCompact(m.usedTokens),
      limit: fmtCompact(m.limit),
    }))
    if (ctxPop) {
      renderContextPopContent(ctxPop, m)
      placeContextPop()
    }
  }

  function openPermissionPicker(anchor) {
    const current = composerPermission()
    const permTitle = t('composer.permission.title')
    const box = el(`
      <div class="effort-picker">
        <div class="effort-picker-head">${esc(permTitle)}</div>
        <div class="effort-picker-list" role="menu" aria-label="${esc(permTitle)}"></div>
      </div>
    `)
    const listEl = box.querySelector('.effort-picker-list')
    const buttons = []

    for (const mode of PERMISSION_MODES) {
      const active = mode === current
      const desc = PERMISSION_DESC_KEYS[mode] ? t(PERMISSION_DESC_KEYS[mode]) : ''
      const item = el(`
        <button type="button" class="effort-item perm-item" data-mode="${esc(mode)}" role="menuitemradio" aria-checked="${active}">
          <span class="perm-item-ic">${icon(PERMISSION_ICON[mode] || 'shield-lock')}</span>
          <span class="grow">
            <span class="effort-item-name">${esc(PERMISSION_LABEL[mode] || mode)}</span>
            ${desc ? `<span class="effort-item-sub">${esc(desc)}</span>` : ''}
          </span>
          ${active ? icon('check', 'picker-check') : ''}
        </button>
      `)
      item.addEventListener('click', () => {
        closePopover()
        setPermission(mode)
      })
      listEl.appendChild(item)
      buttons.push(item)
    }

    let idx = Math.max(0, PERMISSION_MODES.indexOf(current))
    box.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        idx = (idx + 1) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        idx = (idx - 1 + buttons.length) % buttons.length
        buttons[idx].focus()
      } else if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        closePopover()
        ta.focus({ preventScroll: true })
      }
    })
    openPopover(anchor, box, { placement: 'top', align: 'start', className: 'popover-effort popover-perm' })
    requestAnimationFrame(() => buttons[idx]?.focus({ preventScroll: true }))
  }

  function shortStatus(p) {
    if (p.authState === 'pending') return t('composer.provider.status.signingIn')
    if (p.authState === 'expired') return t('composer.provider.status.expired')
    if (p.authSupported && p.authState === 'signed-out') return t('composer.provider.status.connect')
    if (!p.available && /cli|acp/.test(p.kind)) return t('composer.provider.status.cliNotFound')
    if (!p.hasApiKey && /openai|anthropic|gemini/.test(p.kind)) return t('composer.provider.status.connect')
    return t('composer.provider.status.unavailable')
  }

  // ── Render ──
  function renderSendState() {
    const running = state.route.type === 'thread' && isRunning()
    const hasContent = !!ta.value.trim() || pendingImages.length > 0
    stopBtn.classList.toggle('hidden', !running)
    // Allow queuing a follow-up while streaming whenever user types text or attaches an image!
    sendBtn.classList.toggle('hidden', running && !hasContent)
    sendBtn.disabled = !hasContent || state.sending
    sendBtn.title = running
      ? t('composer.send.titleQueue')
      : (state.settings?.sendKey === 'mod-enter' ? t('composer.send.titleModEnter') : t('composer.send.titleEnter'))
  }

  function renderControls() {
    const chat = inChatMode()
    ta.placeholder = chat ? t('composer.input.chatPlaceholder') : t('composer.input.placeholder')
    permBtn.classList.toggle('hidden', chat)
    planBtn.classList.toggle('hidden', chat)
    if (metaRow) metaRow.classList.toggle('hidden', chat)
    const showCtx = state.settings?.showContextRing !== false
    ctxBtn.classList.toggle('hidden', !showCtx)
    if (!showCtx) hideContextPop(true)
    const sel = composerSelection()
    const prov = sel ? providerById(sel.providerId) : null
    const model = sel ? modelOf(sel) : null
    mcModel.querySelector('.mc-logo').innerHTML = sel
      ? modelLogoHtml(sel.modelId, model?.label || sel.modelId, prov)
      : icon('sparkles')
    mcModel.querySelector('.label').textContent = modelLabel(sel)
    if (prov) {
      const bill = billingMeta(prov.billingSource)
      const acct = prov.authAccount ? redactEmailsPlain(cleanAccountText(prov.authAccount)) : ''
      mcModel.title = acct
        ? t('composer.model.buttonTitleAcct', { model: modelLabel(sel), provider: prov.name, billing: bill.label, account: acct })
        : t('composer.model.buttonTitle', { model: modelLabel(sel), provider: prov.name, billing: bill.label })
    } else {
      mcModel.title = t('composer.model.choose')
    }
    mcEffort.classList.toggle('hidden', !sel)
    mcEffort.textContent = sel ? effortDisplay(sel.effort || 'High') : ''
    const perm = composerPermission()
    const fullLabel = PERMISSION_LABEL[perm] || perm
    const shortLabel = PERMISSION_SHORT_KEYS[perm] ? t(PERMISSION_SHORT_KEYS[perm]) : fullLabel
    const permDesc = PERMISSION_DESC_KEYS[perm] ? t(PERMISSION_DESC_KEYS[perm]) : ''
    permBtn.dataset.mode = perm
    permBtn.title = permDesc
      ? t('composer.permission.buttonTitleDesc', { label: fullLabel, desc: permDesc })
      : t('composer.permission.buttonTitle', { label: fullLabel })
    permBtn.setAttribute('aria-label', t('composer.permission.buttonAria', { label: fullLabel }))
    permBtn.innerHTML = `${icon(PERMISSION_ICON[perm] || 'shield-lock')}<span class="perm-label">${esc(shortLabel)}</span>`
    renderPlanToggle()
    renderTodos()
    renderQueue()
    renderQuestionDock()
    renderContext()
    renderSendState()
  }

  function renderHost() {
    hostName.textContent = state.host?.hostname || (state.connection === 'online' ? t('composer.host.local') : t('composer.host.offline'))
  }

  function place() {
    const target = state.route.type === 'thread' ? dockSlot : heroSlot
    if (root.parentElement !== target) {
      const hadFocus = document.activeElement === ta
      target.appendChild(root)
      if (hadFocus) ta.focus({ preventScroll: true })
    }
  }

  function onRoute() {
    hideContextPop(true)
    const key = routeKey()
    if (key !== currentKey) {
      if (ta.value) drafts.set(currentKey, ta.value)
      currentKey = key
      ta.value = drafts.get(key) || ''
      grow()
    }
    place()
    renderChips()
    renderControls()
  }

  on('route', onRoute)
  on('appMode', () => { closeMention(); renderChips(); renderControls() })
  on('active', renderControls)
  on('active:summary', renderControls)
  on('providers', renderControls)
  on('settings', () => {
    if (state.route.type === 'new' && !ta.value.trim()) {
      state.draft.createWorktree = !!state.settings?.defaultWorktree
      renderChips()
    }
    renderControls()
  })
  on('draft', renderControls)
  on('todos', renderTodos)
  on('queue', renderQueue)
  on('questions', () => renderQuestionDock())
  on('message:add', () => frame('ctx-ring', renderContext))
  on('message:update', () => frame('ctx-ring', renderContext))
  on('run:finished', () => frame('ctx-ring', renderContext))
  on('sending', renderSendState)
  on('threads', renderSendState)
  on('host', renderHost)
  on('connection', renderHost)
  on('locale', () => {
    applyLocaleChrome()
    renderChips()
    renderControls()
    renderHost()
    if (mentionState.open) renderMentionPop()
  })
  on('composer:focus', () => requestAnimationFrame(() => ta.focus({ preventScroll: true })))
  on('composer:insert', (text) => insertAtCursor(text))

  onRoute()
  renderHost()
  grow()

  return {
    focus: () => ta.focus(),
    element: root,
  }
}

/** Ask the composer to focus (used by shortcuts). */
export function focusComposer() { emit('composer:focus') }
