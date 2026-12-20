// src/components/modal.js — matte modal layer with a close stack (Esc closes top).

const reducedMotion = () =>
  document.documentElement.classList.contains('reduced') ||
  (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)

const stack = []

/**
 * @param {HTMLElement} content  the dialog surface (.modal / .settings / .palette)
 * @param {{top?: boolean, onClose?: Function, label?: string}} opts
 */
export function openModal(content, opts = {}) {
  const layer = document.getElementById('layer-modals') || document.body
  const backdrop = document.createElement('div')
  backdrop.className = 'modal-backdrop' + (opts.top ? ' top' : '')
  content.setAttribute('role', 'dialog')
  content.setAttribute('aria-modal', 'true')
  content.tabIndex = -1
  const focusable = () => [...content.querySelectorAll('button, input, textarea, a[href], [tabindex], [contenteditable="true"]')]
    .filter((x) => x.tabIndex >= 0 && !x.matches(':disabled') && !x.closest('[inert]') && x.getClientRects().length)
  if (opts.label) content.setAttribute('aria-label', opts.label)
  backdrop.appendChild(content)
  layer.appendChild(backdrop)
  const prevFocus = document.activeElement

  const entry = {
    el: backdrop,
    setLabel(label) {
      if (label) content.setAttribute('aria-label', label)
    },
    close() {
      const i = stack.indexOf(entry)
      if (i < 0) return
      const wasTop = i === stack.length - 1
      stack.splice(i, 1)
      backdrop.inert = true
      opts.onClose && opts.onClose()
      if (wasTop && prevFocus?.isConnected) prevFocus.focus({ preventScroll: true })
      if (reducedMotion()) {
        backdrop.remove()
      } else {
        backdrop.classList.add('closing')
        setTimeout(() => backdrop.remove(), 120)
      }
    },
  }

  backdrop.addEventListener('pointerdown', (e) => {
    if (e.target === backdrop) entry.close()
  })
  backdrop.addEventListener('keydown', (e) => {
    if (e.key !== 'Tab') return
    const f = focusable()
    if (!f.length) { e.preventDefault(); content.focus(); return }
    const first = f[0]
    const last = f[f.length - 1]
    if (!f.includes(document.activeElement)) { e.preventDefault(); (e.shiftKey ? last : first).focus() }
    else if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus() }
    else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus() }
  })

  stack.push(entry)
  requestAnimationFrame(() => {
    if (stack.at(-1) !== entry) return
    const targets = focusable()
    const auto = targets.find((x) => x.hasAttribute('autofocus')) || targets[0] || content
    auto.focus({ preventScroll: true })
  })
  return entry
}

export function closeTopModal() {
  const top = stack[stack.length - 1]
  if (!top) return false
  top.close()
  return true
}

export function hasModal() { return stack.length > 0 }
