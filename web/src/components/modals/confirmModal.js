// src/components/confirmModal.js — matte Starsides confirmation dialogs with
// optional "Never ask again" persistence.

import { el, icon, esc } from '../../core/util.js'
import { openModal } from './modal.js'

/**
 * Show a confirmation modal before permanently deleting a thread.
 * @param {{ title?: string } | null} thread
 * @returns {Promise<{ confirmed: boolean, neverAsk: boolean }>}
 */
export function confirmDeleteThreadModal(thread) {
  const title = (thread?.title || 'Untitled thread').trim()
  return new Promise((resolve) => {
    let settled = false
    const finish = (confirmed, neverAsk = false) => {
      if (settled) return
      settled = true
      resolve({ confirmed, neverAsk })
    }

    const box = el(`
      <div class="modal modal-confirm">
        <div class="modal-head">
          <span class="modal-title">Delete thread?</span>
          <button type="button" class="close-orb" data-close aria-label="Close">${icon('x')}</button>
        </div>
        <p class="modal-sub">“${esc(title)}” and its messages will be permanently deleted.</p>
        <label class="confirm-check">
          <input type="checkbox" data-never />
          <span class="confirm-box" aria-hidden="true">${icon('check', 'ti-xs')}</span>
          <span>Never ask again</span>
        </label>
        <div class="modal-actions">
          <button type="button" class="btn btn-quiet" data-close autofocus>Cancel</button>
          <button type="button" class="btn btn-danger" data-confirm>${icon('trash')}Delete</button>
        </div>
      </div>
    `)

    const neverCb = box.querySelector('[data-never]')
    const confirmBtn = box.querySelector('[data-confirm]')
    const modal = openModal(box, {
      label: 'Delete thread',
      onClose: () => finish(false, false),
    })

    box.querySelectorAll('[data-close]').forEach((b) => {
      b.addEventListener('click', () => modal.close())
    })
    confirmBtn.addEventListener('click', () => {
      const neverAsk = !!neverCb.checked
      finish(true, neverAsk)
      modal.close()
    })
  })
}
