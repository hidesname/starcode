// src/components/addProject.js — custom matte modal to add or edit a project
// folder, pick a folder via the OS dialog, open it in File Pilot / File Explorer,
// and assign a preset icon or uploaded custom image.

import { addProject, updateProject, newThread } from '../../core/actions.js'
import { api } from '../../core/api.js'
import { el, icon, esc, basename, toast } from '../../core/util.js'
import { openModal } from './modal.js'
import {
  PROJECT_ICON_PRESETS,
  PROJECT_ICON_COLORS,
  parseProjectIcon,
  formatTablerIcon,
  isImageProjectIcon,
  projectTileHtml,
} from '../../lib/projectIcon.js'

function computeBadge(nameStr, pathStr) {
  const raw = (nameStr || '').trim() || basename(pathStr) || 'PR'
  const words = raw.split(/[^a-zA-Z0-9]+/).filter(Boolean)
  if (!words.length) return 'PR'
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase()
  return (words[0][0] + words[1][0]).toUpperCase()
}

function openProjectDialog(existing = null) {
  const isEdit = !!existing
  const parsedInit = parseProjectIcon(existing?.icon)
  let currentIcon = existing?.icon || ''
  let selectedColor = parsedInit.kind === 'tabler' ? parsedInit.color : ''
  let busyUpload = false
  let busyBrowse = false

  const box = el(`
    <form class="modal modal-project" autocomplete="off">
      <div class="modal-head">
        <span class="modal-title">${isEdit ? 'Edit project' : 'Add project'}</span>
        <button type="button" class="close-orb" data-close aria-label="Close">${icon('x')}</button>
      </div>
      <p class="modal-sub">${isEdit
        ? 'Update the project name, folder path, or custom icon.'
        : 'Point Star Code at a local folder. Threads in this project run with it as their working directory.'}</p>

      <div class="field">
        <label for="ap-path">Folder path</label>
        <div class="path-row">
          <input id="ap-path" class="input mono" name="path" value="${esc(existing?.path || '')}" placeholder="C:\\Users\\you\\code\\my-app" autofocus spellcheck="false" />
          <button type="button" class="btn sm path-btn" data-browse title="Browse and select a folder">${icon('folder')}Browse</button>
        </div>
        <span class="field-hint">Click Browse to select a local folder, or paste its path directly.</span>
      </div>

      <div class="field">
        <label for="ap-name">Name</label>
        <div class="ap-identity">
          <button type="button" class="ap-preview" data-preview title="Drop or click to upload a custom image"></button>
          <input id="ap-name" class="input grow" name="name" value="${esc(existing?.name || '')}" placeholder="Defaults to the folder name" spellcheck="false" />
        </div>
      </div>

      <div class="field">
        <div class="ap-icon-head">
          <span class="field-label">Icon</span>
          <div class="ap-icon-tools">
            <input type="file" class="sr-only" id="ap-icon-file" data-icon-file accept="image/png,image/jpeg,image/webp,image/svg+xml,image/x-icon,image/gif,image/avif" />
            <button type="button" class="btn sm btn-ghost hidden" data-icon-reset>Reset</button>
            <label for="ap-icon-file" class="btn sm ap-upload-btn" data-upload-lbl>${icon('plus')}Upload image</label>
          </div>
        </div>
        <div class="ap-icon-grid" data-icon-grid></div>
        <div class="ap-colors hidden" data-colors role="group" aria-label="Icon tint"></div>
      </div>

      <p class="field-hint" data-err></p>
      <div class="modal-actions">
        <button type="button" class="btn btn-quiet" data-close>Cancel</button>
        <button type="submit" class="btn btn-light">${icon(isEdit ? 'device-floppy' : 'folder-plus')}${isEdit ? 'Save changes' : 'Add project'}</button>
      </div>
    </form>`)

  const pathInput = box.querySelector('[name="path"]')
  const nameInput = box.querySelector('[name="name"]')
  const browseBtn = box.querySelector('[data-browse]')
  const previewBtn = box.querySelector('[data-preview]')
  const fileInput = box.querySelector('[data-icon-file]')
  const uploadLbl = box.querySelector('[data-upload-lbl]')
  const resetBtn = box.querySelector('[data-icon-reset]')
  const iconGrid = box.querySelector('[data-icon-grid]')
  const colorsRow = box.querySelector('[data-colors]')
  const err = box.querySelector('[data-err]')
  const submit = box.querySelector('[type="submit"]')

  let touchedName = isEdit

  function renderIconUi() {
    const parsed = parseProjectIcon(currentIcon)
    const badge = computeBadge(nameInput.value, pathInput.value)
    previewBtn.classList.toggle('has-img', isImageProjectIcon(currentIcon))
    previewBtn.innerHTML = projectTileHtml({ icon: currentIcon, badge, name: nameInput.value }, badge)
    resetBtn.classList.toggle('hidden', !currentIcon)

    // Preset grid: Initials + 17 Tabler icons
    let gridHtml = `<button type="button" class="ap-icon-opt" data-pick-icon="" aria-pressed="${parsed.kind === 'initials'}" title="Initials (${esc(badge)})"><span class="ap-init">${esc(badge)}</span></button>`
    for (const ic of PROJECT_ICON_PRESETS) {
      const sel = parsed.kind === 'tabler' && parsed.name === ic
      const st = sel && selectedColor ? ` style="color:${esc(selectedColor)}"` : ''
      gridHtml += `<button type="button" class="ap-icon-opt" data-pick-icon="${esc(ic)}" aria-pressed="${sel}" title="${esc(ic)}"><span${st}>${icon(ic)}</span></button>`
    }
    iconGrid.innerHTML = gridHtml

    // Color swatches visible when a Tabler preset icon is active
    const showColors = parsed.kind === 'tabler'
    colorsRow.classList.toggle('hidden', !showColors)
    if (showColors) {
      colorsRow.innerHTML = PROJECT_ICON_COLORS.map((c) => `
        <button type="button" class="ap-color" data-pick-color="${esc(c.value)}" aria-pressed="${selectedColor === c.value}" title="${esc(c.label)}" aria-label="${esc(c.label)}">
          <i style="background:${esc(c.swatch)}"></i>
        </button>`).join('')
    }
    uploadLbl.classList.toggle('disabled', busyUpload)
    uploadLbl.innerHTML = `${icon('plus')}${busyUpload ? 'Uploading…' : parsed.kind === 'image' ? 'Replace image' : 'Upload image'}`
  }

  async function uploadIconFile(file) {
    if (!file || busyUpload) return
    if (file.size > 4 * 1024 * 1024) {
      toast('Icon image must be 4 MB or smaller', 'error')
      return
    }
    busyUpload = true
    renderIconUi()
    try {
      const res = await api.uploadProjectIcon(file)
      if (res?.icon) {
        currentIcon = res.icon
        toast('Custom icon uploaded', 'ok', 1800)
      }
    } catch (ex) {
      toast(`Icon upload failed: ${ex.message}`, 'error')
    } finally {
      busyUpload = false
      renderIconUi()
    }
  }

  nameInput.addEventListener('input', () => {
    touchedName = true
    renderIconUi()
  })
  pathInput.addEventListener('input', () => {
    if (!touchedName) nameInput.placeholder = basename(pathInput.value) || 'Defaults to the folder name'
    renderIconUi()
  })

  browseBtn.addEventListener('click', async () => {
    if (busyBrowse) return
    busyBrowse = true
    browseBtn.disabled = true
    try {
      const initial = pathInput.value.trim() || null
      let chosen = null
      if (window.__starDesktop && typeof window.__starDesktop.pickFolder === 'function') {
        chosen = await window.__starDesktop.pickFolder(initial || '')
      } else {
        const res = await api.pickFolder(initial)
        chosen = res?.path || null
      }
      if (chosen) {
        pathInput.value = chosen
        const folderName = basename(chosen)
        if (!touchedName && folderName) {
          nameInput.value = folderName
          nameInput.placeholder = folderName
        }
        err.textContent = ''
        renderIconUi()
      }
    } catch (ex) {
      toast(`Could not open folder picker: ${ex.message}`, 'error')
    } finally {
      busyBrowse = false
      browseBtn.disabled = false
    }
  })

  previewBtn.addEventListener('click', () => fileInput.click())
  previewBtn.addEventListener('dragover', (e) => { e.preventDefault(); previewBtn.classList.add('dragover') })
  previewBtn.addEventListener('dragleave', () => previewBtn.classList.remove('dragover'))
  previewBtn.addEventListener('drop', (e) => {
    e.preventDefault()
    previewBtn.classList.remove('dragover')
    const file = e.dataTransfer?.files?.[0]
    if (file) uploadIconFile(file)
  })

  fileInput.addEventListener('change', () => {
    const file = fileInput.files?.[0]
    fileInput.value = ''
    if (file) uploadIconFile(file)
  })

  resetBtn.addEventListener('click', () => {
    currentIcon = ''
    selectedColor = ''
    renderIconUi()
  })

  iconGrid.addEventListener('click', (e) => {
    const b = e.target.closest('[data-pick-icon]')
    if (!b) return
    const pick = b.dataset.pickIcon
    currentIcon = pick ? formatTablerIcon(pick, selectedColor) : ''
    renderIconUi()
  })

  colorsRow.addEventListener('click', (e) => {
    const b = e.target.closest('[data-pick-color]')
    if (!b) return
    selectedColor = b.dataset.pickColor
    const parsed = parseProjectIcon(currentIcon)
    if (parsed.kind === 'tabler') {
      currentIcon = formatTablerIcon(parsed.name, selectedColor)
      renderIconUi()
    }
  })

  renderIconUi()
  const modal = openModal(box, { label: isEdit ? 'Edit project' : 'Add project' })
  box.querySelectorAll('[data-close]').forEach((b) => b.addEventListener('click', () => modal.close()))

  box.addEventListener('submit', async (e) => {
    e.preventDefault()
    const cleanPath = pathInput.value.trim()
    if (!cleanPath) {
      err.textContent = 'Enter or browse for a folder path.'
      pathInput.focus()
      return
    }
    submit.disabled = true
    err.textContent = ''
    try {
      if (isEdit) {
        const cleanName = nameInput.value.trim() || basename(cleanPath)
        const updated = await updateProject(existing.id, {
          name: cleanName,
          path: cleanPath,
          icon: currentIcon || '',
        })
        modal.close()
        toast(`Updated ${updated?.name || cleanName}`, 'ok')
      } else {
        const project = await addProject(nameInput.value, cleanPath, currentIcon || null)
        modal.close()
        toast(`Added ${project?.name || basename(cleanPath)}`, 'ok')
        if (project) newThread(project.id)
      }
    } catch (ex) {
      err.innerHTML = `<span style="color:var(--tint-danger-fg)">${esc(ex.message)}</span>`
      submit.disabled = false
    }
  })
}

export function openAddProject() {
  openProjectDialog(null)
}

export function openEditProject(project) {
  if (!project) return
  openProjectDialog(project)
}
