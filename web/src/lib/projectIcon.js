// src/projectIcon.js — preset Tabler icons, subtle accent tints, and custom
// uploaded image rendering for project tiles across sidebar, topbar, and modals.

import { icon, esc } from '../core/util.js'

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

export const PROJECT_ICON_COLORS = [
  { value: '', label: 'Default', swatch: '#b8b8b8' },
  { value: '#529bff', label: 'Blue', swatch: '#529bff' },
  { value: '#34d399', label: 'Green', swatch: '#34d399' },
  { value: '#fbbf24', label: 'Amber', swatch: '#fbbf24' },
  { value: '#fb923c', label: 'Orange', swatch: '#fb923c' },
  { value: '#a78bfa', label: 'Violet', swatch: '#a78bfa' },
  { value: '#f472b6', label: 'Rose', swatch: '#f472b6' },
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
