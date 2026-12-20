// src/components/confirmModal.js — matte Starsides confirmation dialogs with
// optional "Never ask again" persistence.

import { el, icon, esc } from '../../core/util.js'
import { t, bidi } from '../../core/i18n.js'
import { openModal } from './modal.js'

/**
 * Show a confirmation modal before permanently deleting a thread.
 * @param {{ title?: string } | null} thread
 * @returns {Promise<{ confirmed: boolean, neverAsk: boolean }>}
 */
export function confirmDeleteThreadModal(thread) {
  const title = (thread?.title || t('confirm.deleteThread.untitled')).trim()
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
          <span class="modal-title">${esc(t('confirm.deleteThread.title'))}</span>
          <button type="button" class="close-orb" data-close aria-label="${esc(t('common.close'))}">${icon('x')}</button>
        </div>
        <p class="modal-sub">${esc(t('confirm.deleteThread.body', { title: bidi(title) }))}</p>
        <label class="confirm-check">
          <input type="checkbox" data-never />
          <span class="confirm-box" aria-hidden="true">${icon('check', 'ti-xs')}</span>
          <span>${esc(t('confirm.neverAskAgain'))}</span>
        </label>
        <div class="modal-actions">
          <button type="button" class="btn btn-quiet" data-close autofocus>${esc(t('common.cancel'))}</button>
          <button type="button" class="btn btn-danger" data-confirm>${icon('trash')}${esc(t('common.delete'))}</button>
        </div>
      </div>
    `)

    const neverCb = box.querySelector('[data-never]')
    const confirmBtn = box.querySelector('[data-confirm]')
    const modal = openModal(box, {
      label: t('confirm.deleteThread.label'),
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
