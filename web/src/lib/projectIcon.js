// src/projectIcon.js — preset Tabler icons, subtle accent tints, and custom
// uploaded image rendering for project tiles across sidebar, topbar, and modals.

import { icon, esc } from '../core/util.js'
import { t } from '../core/i18n.js'

export const PROJECT_ICON_PRESETS = [
  'folder',
  'code',
  'terminal-2',
  'sparkles',
  'flame',
  'bolt',
  'cpu',
  'database',
  'cloud',
  'world',
  'box',
  'apps',
  'puzzle',
  'palette',
  'server',
  'file-code',
  'robot',
]

const ICON_LABEL_KEYS = {
  folder: 'addProject.iconName.folder',
  code: 'addProject.iconName.code',
  'terminal-2': 'addProject.iconName.terminal2',
  sparkles: 'addProject.iconName.sparkles',
  flame: 'addProject.iconName.flame',
  bolt: 'addProject.iconName.bolt',
  cpu: 'addProject.iconName.cpu',
  database: 'addProject.iconName.database',
  cloud: 'addProject.iconName.cloud',
  world: 'addProject.iconName.world',
  box: 'addProject.iconName.box',
  apps: 'addProject.iconName.apps',
  puzzle: 'addProject.iconName.puzzle',
  palette: 'addProject.iconName.palette',
  server: 'addProject.iconName.server',
  'file-code': 'addProject.iconName.fileCode',
  robot: 'addProject.iconName.robot',
}

export function projectIconLabel(name) {
  const key = ICON_LABEL_KEYS[name]
  return key ? t(key) : String(name || '')
}

export const PROJECT_ICON_COLORS = [
  { value: '', labelKey: 'common.default', get label() { return t(this.labelKey) }, swatch: '#b8b8b8' },
  { value: '#529bff', labelKey: 'addProject.color.blue', get label() { return t(this.labelKey) }, swatch: '#529bff' },
  { value: '#34d399', labelKey: 'addProject.color.green', get label() { return t(this.labelKey) }, swatch: '#34d399' },
  { value: '#fbbf24', labelKey: 'addProject.color.amber', get label() { return t(this.labelKey) }, swatch: '#fbbf24' },
  { value: '#fb923c', labelKey: 'addProject.color.orange', get label() { return t(this.labelKey) }, swatch: '#fb923c' },
  { value: '#a78bfa', labelKey: 'addProject.color.violet', get label() { return t(this.labelKey) }, swatch: '#a78bfa' },
  { value: '#f472b6', labelKey: 'addProject.color.rose', get label() { return t(this.labelKey) }, swatch: '#f472b6' },
]

export function parseProjectIcon(raw) {
  const s = String(raw || '').trim()
  if (!s) return { kind: 'initials' }
  if (s.startsWith('ti:')) {
    const [namePart, colorPart] = s.slice(3).split('|')
    const name = (namePart || '').trim()
    const color = (colorPart || '').trim()
    if (name && /^[a-z0-9-]+$/i.test(name)) {
      return {
        kind: 'tabler',
        name,
        color: /^#[0-9a-f]{3,8}$/i.test(color) ? color : '',
      }
    }
  }
  if (s.startsWith('/api/projects/icons/') || s.startsWith('https://') || s.startsWith('http://') || s.startsWith('data:image/')) {
    return { kind: 'image', url: s }
  }
  return { kind: 'initials' }
}

export function formatTablerIcon(name, color = '') {
  if (!name) return ''
  return color ? `ti:${name}|${color}` : `ti:${name}`
}

export function isImageProjectIcon(raw) {
  return parseProjectIcon(raw).kind === 'image'
}

export function projectTileHtml(project, fallbackInitials = 'PR') {
  const parsed = parseProjectIcon(project?.icon)
  if (parsed.kind === 'image') {
    return `<img class="proj-img" src="${esc(parsed.url)}" alt="" />`
  }
  if (parsed.kind === 'tabler') {
    const style = parsed.color ? ` style="color:${esc(parsed.color)}"` : ''
    return `<span class="proj-ic"${style}>${icon(parsed.name)}</span>`
  }
  const badge = (project?.badge || project?.name || fallbackInitials || 'PR').slice(0, 2)
  return esc(badge)
}
