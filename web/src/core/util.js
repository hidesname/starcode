// src/util.js — small DOM, icon, time, popover and toast helpers shared by every component.

import {
  t, isRTL, fmtRelTime, fmtDateTime, fmtClock as i18nFmtClock, fmtTps as i18nFmtTps, fmtCompact,
} from './i18n.js'

// Icons in the provided sprite. Anything else comes from the supplementary
// official Tabler sprite at /assets/icons/extra.svg (built from @tabler/icons).
const BASE_ICONS = new Set([
  'settings', 'bell', 'shield-lock', 'sparkles', 'circle-check', 'cpu', 'palette', 'command',
  'search', 'chevron-left', 'chevron-right', 'x', 'arrow-left', 'arrow-up', 'copy',
  'layout-dashboard', 'hash', 'users', 'file-text', 'speakerphone', 'volume', 'user-plus',
  'alert-triangle', 'check', 'radar', 'message', 'clock', 'ban', 'kick', 'mute',
  'presentation', 'play', 'pause',
])

// Directional icons that mirror horizontally under `[dir="rtl"] .icon-flip`.
const FLIP_ICONS = new Set([
  'chevron-left', 'chevron-right', 'arrow-left', 'arrow-right',
  'arrow-back-up', 'layout-sidebar-right', 'list-details',
])

export function iconHref(name) {
  const file = BASE_ICONS.has(name) ? 'sprite' : 'extra'
  return `/assets/icons/${file}.svg#ti-${name}`
}

/** Tabler icon markup string. */
export function icon(name, cls = '') {
  const flip = FLIP_ICONS.has(name) && !(cls && /\bicon-flip\b/.test(cls)) ? ' icon-flip' : ''
  return `<svg class="ti${flip}${cls ? ' ' + cls : ''}" aria-hidden="true"><use href="${iconHref(name)}"/></svg>`
}

const ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }
export function esc(value) {
  return String(value ?? '').replace(/[&<>"']/g, (c) => ESC[c])
}

/** Create an element from an HTML string (first element). */
export function el(html) {
  const t = document.createElement('template')
  t.innerHTML = html.trim()
  return t.content.firstElementChild
}

export function $(sel, root = document) { return root.querySelector(sel) }
export function $$(sel, root = document) { return Array.from(root.querySelectorAll(sel)) }

export function uid(prefix = '') {
  const r = (globalThis.crypto && crypto.randomUUID)
    ? crypto.randomUUID()
    : Math.random().toString(36).slice(2) + Date.now().toString(36)
  return prefix + r
}

/** Relative time (compact narrow units, e.g. now, 9m, 12h, 1d, 3w, 5m, 2y). */
export function relTime(iso) {
  return fmtRelTime(iso, { short: true })
}

export function fmtTime(iso) {
  return fmtDateTime(iso)
}

/** Compact 24h response clock time, e.g. "12:03". */
export function fmtClock(iso) {
  return i18nFmtClock(iso)
}

export function fmtTps(tps) {
  return i18nFmtTps(tps)
}

export function fmtNum(n) {
  return fmtCompact(n)
}

export function basename(p) {
  const parts = String(p || '').replace(/[\\/]+$/, '').split(/[\\/]/)
  return parts[parts.length - 1] || ''
}

export function clamp(v, lo, hi) { return Math.min(hi, Math.max(lo, v)) }

export function debounce(fn, ms) {
  let t
  return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms) }
}

/** rAF-coalesced callback per key. */
const frames = new Map()
export function frame(key, fn) {
  if (frames.has(key)) { frames.set(key, fn); return }
  frames.set(key, fn)
  requestAnimationFrame(() => {
    const f = frames.get(key)
    frames.delete(key)
    f && f()
  })
}

export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    const ta = document.createElement('textarea')
    ta.value = text
    ta.style.position = 'fixed'
    ta.style.opacity = '0'
    document.body.appendChild(ta)
    ta.select()
    let ok = false
    try { ok = document.execCommand('copy') } catch { ok = false }
    ta.remove()
    return ok
  }
}

/** Two-click armed destructive confirmation. Returns true when the action should run. */
export function armed(btn, label) {
  if (btn.dataset.armed === '1') {
    delete btn.dataset.armed
    return true
  }
  btn.dataset.armed = '1'
  const prevTitle = btn.getAttribute('title')
  const prevHtml = label ? btn.innerHTML : null
  if (label) btn.innerHTML = label
  btn.setAttribute('title', t('util.armed.confirmTitle'))
  setTimeout(() => {
    if (btn.dataset.armed === '1') {
      delete btn.dataset.armed
      if (prevHtml != null) btn.innerHTML = prevHtml
      if (prevTitle != null) btn.setAttribute('title', prevTitle)
      else btn.removeAttribute('title')
    }
  }, 2600)
  return false
}

// ───────────── Toasts ─────────────
export function toast(message, kind = 'info', ms = 3600) {
  const host = document.getElementById('toasts')
  if (!host) return
  const ic = kind === 'error' ? 'alert-triangle' : kind === 'ok' ? 'circle-check' : 'info-circle'
  const node = el(`<div class="toast ${kind}" role="status">${icon(ic)}<span>${esc(message)}</span></div>`)
  host.appendChild(node)
  while (host.children.length > 4) host.firstElementChild.remove()
  setTimeout(() => {
    node.classList.add('leaving')
    setTimeout(() => node.remove(), 220)
  }, ms)
}

// ───────────── Popovers (single at a time) ─────────────
let activePopover = null

export function closePopover() {
  if (!activePopover) return false
  const p = activePopover
  activePopover = null
  p.cleanup()
  return true
}

export function hasPopover() { return !!activePopover }

/**
 * Open a matte #171717 popover anchored to an element.
 * @param {HTMLElement} anchor
 * @param {HTMLElement} content
 * @param {{placement?: 'top'|'bottom', align?: 'start'|'end'|'center', className?: string, onClose?: Function}} opts
 */
export function openPopover(anchor, content, opts = {}) {
  closePopover()
  const layer = document.getElementById('layer-popovers') || document.body
  const pop = document.createElement('div')
  pop.className = 'popover' + (opts.className ? ' ' + opts.className : '')
  pop.setAttribute('role', 'menu')
  pop.appendChild(content)
  layer.appendChild(pop)
  anchor.setAttribute('aria-expanded', 'true')

  const place = () => {
    const r = anchor.getBoundingClientRect()
    const pw = pop.offsetWidth
    const ph = pop.offsetHeight
    const gap = 8
    let placement = opts.placement || 'bottom'
    if (placement === 'top' && r.top - ph - gap < 8) placement = 'bottom'
    else if (placement === 'bottom' && r.bottom + ph + gap > innerHeight - 8 && r.top - ph - gap > 8) placement = 'top'
    let top = placement === 'top' ? r.top - ph - gap : r.bottom + gap
    let left
    const align = opts.align || 'start'
    const rtl = isRTL()
    if (align === 'center') left = r.left + r.width / 2 - pw / 2
    else if ((align === 'end' && !rtl) || (align === 'start' && rtl)) left = r.right - pw
    else left = r.left
    left = clamp(left, 8, innerWidth - pw - 8)
    top = clamp(top, 8, innerHeight - ph - 8)
    pop.style.left = `${Math.round(left)}px`
    pop.style.top = `${Math.round(top)}px`
    pop.classList.toggle('from-top', placement === 'bottom')
  }
  place()

  const onDown = (e) => {
    if (pop.contains(e.target) || anchor.contains(e.target)) return
    closePopover()
  }
  const onResize = () => closePopover()
  const attachTimer = setTimeout(() => document.addEventListener('pointerdown', onDown, true), 0)
  addEventListener('resize', onResize)

  activePopover = {
    el: pop,
    reposition: place,
    cleanup() {
      clearTimeout(attachTimer)
      document.removeEventListener('pointerdown', onDown, true)
      removeEventListener('resize', onResize)
      anchor.setAttribute('aria-expanded', 'false')
      opts.onClose && opts.onClose()
      const reduced = document.documentElement.classList.contains('reduced') ||
        (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)
      if (reduced) {
        pop.remove()
      } else {
        pop.classList.add('closing')
        setTimeout(() => pop.remove(), 115)
      }
    },
  }
  return activePopover
}

export function repositionPopover() {
  if (activePopover) activePopover.reposition()
}

/**
 * Custom matte dropdown (replaces native <select>).
 * items: [{value, label, sub?, group?, disabled?}]
 */
export function openDropdown(anchor, items, current, onPick, opts = {}) {
  const box = document.createElement('div')
  box.style.minWidth = `${Math.max(200, anchor.offsetWidth)}px`
  let lastGroup = null
  for (const it of items) {
    if (it.group && it.group !== lastGroup) {
      lastGroup = it.group
      box.appendChild(el(`<div class="menu-label">${esc(it.group)}</div>`))
    }
    const b = el(`<button type="button" class="menu-item" ${it.disabled ? 'aria-disabled="true"' : ''}>
      <span class="grow"><span class="truncate" style="display:block">${esc(it.label)}</span>${it.sub ? `<span class="sub truncate">${esc(it.sub)}</span>` : ''}</span>
      ${it.value === current ? icon('check', 'check') : ''}
    </button>`)
    b.addEventListener('click', () => {
      if (it.disabled) return
      closePopover()
      onPick(it.value, it)
    })
    box.appendChild(b)
  }
  if (!items.length) box.appendChild(el(`<div class="menu-label">${esc(opts.empty || t('util.dropdown.empty'))}</div>`))
  return openPopover(anchor, box, { placement: opts.placement || 'bottom', align: opts.align || 'start' })
}
