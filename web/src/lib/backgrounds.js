// src/backgrounds.js — curated T3-style atmospheric background presets, custom image
// backdrop application, and placement/opacity controls.

import { t } from '../core/i18n.js'

// Fine crisp starfield SVG data URI used to layer realistic cosmic sparkle over dark nebulae.
const STARS_SVG = `url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='220' height='140' viewBox='0 0 220 140'%3E%3Cg fill='%23ffffff'%3E%3Ccircle cx='18' cy='22' r='.9' opacity='.75'/%3E%3Ccircle cx='46' cy='58' r='.6' opacity='.45'/%3E%3Ccircle cx='74' cy='16' r='1.1' opacity='.85'/%3E%3Ccircle cx='104' cy='42' r='.7' opacity='.55'/%3E%3Ccircle cx='132' cy='18' r='.8' opacity='.7'/%3E%3Ccircle cx='168' cy='28' r='1.2' opacity='.9'/%3E%3Ccircle cx='196' cy='54' r='.7' opacity='.5'/%3E%3Ccircle cx='34' cy='94' r='.7' opacity='.4'/%3E%3Ccircle cx='88' cy='82' r='.9' opacity='.6'/%3E%3Ccircle cx='146' cy='72' r='.65' opacity='.5'/%3E%3Ccircle cx='182' cy='96' r='.95' opacity='.65'/%3E%3Ccircle cx='120' cy='108' r='.6' opacity='.35'/%3E%3Ccircle cx='62' cy='118' r='.7' opacity='.35'/%3E%3Ccircle cx='204' cy='16' r='.8' opacity='.75'/%3E%3C/g%3E%3C/svg%3E")`

const GRID_SVG = `url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'%3E%3Cpath d='M24 0H0v24' fill='none' stroke='%23ffffff' stroke-opacity='.08' stroke-width='1'/%3E%3C/svg%3E")`

const DOTS_SVG = `url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='18' height='18' viewBox='0 0 18 18'%3E%3Ccircle cx='1.5' cy='1.5' r='1' fill='%23ffffff' fill-opacity='.14'/%3E%3C/svg%3E")`

export const BACKGROUND_PLACEMENTS = [
  { id: 'sidebar-header', labelKey: 'backgrounds.placement.sidebarHeader', get label() { return t(this.labelKey) } },
  { id: 'sidebar-full', labelKey: 'backgrounds.placement.sidebarFull', get label() { return t(this.labelKey) } },
  { id: 'workspace', labelKey: 'backgrounds.placement.workspace', get label() { return t(this.labelKey) } },
]

export const BACKGROUND_PRESETS = [
  {
    id: 'none',
    nameKey: 'backgrounds.preset.none',
    get name() { return t(this.nameKey) },
    css: 'none',
    preview: '#0b0b0b',
  },
  {
    id: 't3-nebula',
    nameKey: 'backgrounds.preset.t3Nebula',
    get name() { return t(this.nameKey) },
    css: `${STARS_SVG}, radial-gradient(125% 110% at 88% 8%, rgba(125, 185, 255, .82) 0%, rgba(44, 112, 232, .58) 32%, rgba(16, 48, 128, .32) 62%, transparent 100%), radial-gradient(90% 90% at 14% 0%, rgba(28, 84, 198, .55) 0%, rgba(10, 24, 62, .25) 55%, transparent 100%), linear-gradient(160deg, #0b1e49 0%, #09132b 58%, #0b0b0b 100%)`,
    size: '220px 140px, 100% 100%, 100% 100%, 100% 100%',
  },
  {
    id: 'starfield',
    nameKey: 'backgrounds.preset.starfield',
    get name() { return t(this.nameKey) },
    css: `${STARS_SVG}, radial-gradient(110% 100% at 50% 0%, rgba(92, 118, 255, .36) 0%, rgba(34, 42, 98, .22) 50%, transparent 100%), linear-gradient(180deg, #0a0d1c 0%, #090910 65%, #0b0b0b 100%)`,
    size: '200px 128px, 100% 100%, 100% 100%',
  },
  {
    id: 'cobalt-flare',
    nameKey: 'backgrounds.preset.cobaltFlare',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(120% 100% at 78% -10%, rgba(0, 77, 255, .86) 0%, rgba(82, 155, 255, .34) 42%, transparent 78%), radial-gradient(80% 80% at 15% 10%, rgba(18, 56, 168, .5) 0%, transparent 70%), linear-gradient(180deg, #07122e 0%, #0b0b0b 100%)`,
  },
  {
    id: 'aurora',
    nameKey: 'backgrounds.preset.aurora',
    get name() { return t(this.nameKey) },
    css: `${STARS_SVG}, radial-gradient(105% 110% at 80% 0%, rgba(52, 211, 153, .62) 0%, rgba(16, 185, 129, .26) 44%, transparent 78%), radial-gradient(95% 95% at 15% 15%, rgba(56, 189, 248, .55) 0%, rgba(14, 116, 144, .22) 55%, transparent 85%), linear-gradient(160deg, #071e24 0%, #091318 60%, #0b0b0b 100%)`,
    size: '220px 140px, 100% 100%, 100% 100%, 100% 100%',
  },
  {
    id: 'eclipse',
    nameKey: 'backgrounds.preset.eclipse',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(90% 100% at 74% 12%, rgba(251, 191, 36, .66) 0%, rgba(234, 88, 12, .36) 38%, rgba(124, 45, 18, .18) 65%, transparent 90%), radial-gradient(65% 80% at 24% 0%, rgba(245, 158, 11, .28) 0%, transparent 75%), linear-gradient(180deg, #1b0f07 0%, #0b0b0b 100%)`,
  },
  {
    id: 'crimson-dusk',
    nameKey: 'backgrounds.preset.crimsonDusk',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(110% 100% at 82% 5%, rgba(244, 63, 94, .64) 0%, rgba(159, 18, 57, .34) 44%, transparent 82%), radial-gradient(85% 90% at 18% 0%, rgba(136, 19, 55, .42) 0%, transparent 72%), linear-gradient(180deg, #1c080e 0%, #0b0b0b 100%)`,
  },
  {
    id: 'ultraviolet',
    nameKey: 'backgrounds.preset.ultraviolet',
    get name() { return t(this.nameKey) },
    css: `${STARS_SVG}, radial-gradient(115% 110% at 85% 5%, rgba(192, 132, 252, .68) 0%, rgba(126, 34, 206, .38) 42%, transparent 82%), radial-gradient(85% 90% at 12% 10%, rgba(99, 102, 241, .46) 0%, transparent 72%), linear-gradient(160deg, #180b29 0%, #0b0b0b 100%)`,
    size: '220px 140px, 100% 100%, 100% 100%, 100% 100%',
  },
  {
    id: 'cyber-mint',
    nameKey: 'backgrounds.preset.cyberMint',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(110% 100% at 85% 0%, rgba(45, 212, 191, .68) 0%, rgba(13, 148, 136, .32) 45%, transparent 82%), radial-gradient(80% 80% at 10% 20%, rgba(34, 211, 238, .35) 0%, transparent 72%), linear-gradient(160deg, #061d1c 0%, #0b0b0b 100%)`,
  },
  {
    id: 'midnight-ocean',
    nameKey: 'backgrounds.preset.midnightOcean',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(125% 100% at 20% 0%, rgba(56, 189, 248, .55) 0%, rgba(3, 105, 161, .35) 45%, transparent 82%), radial-gradient(95% 95% at 88% 25%, rgba(30, 64, 175, .52) 0%, transparent 76%), linear-gradient(180deg, #071929 0%, #0b0b0b 100%)`,
  },
  {
    id: 'sakura-haze',
    nameKey: 'backgrounds.preset.sakuraHaze',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(110% 100% at 82% 8%, rgba(249, 168, 212, .56) 0%, rgba(190, 24, 93, .26) 46%, transparent 82%), radial-gradient(85% 95% at 18% 0%, rgba(167, 139, 250, .4) 0%, transparent 74%), linear-gradient(170deg, #1b0e18 0%, #0b0b0b 100%)`,
  },
  {
    id: 'sunset-peach',
    nameKey: 'backgrounds.preset.sunsetPeach',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(110% 100% at 84% 10%, rgba(251, 146, 60, .62) 0%, rgba(225, 29, 72, .32) 46%, transparent 82%), radial-gradient(85% 90% at 12% 0%, rgba(147, 51, 234, .38) 0%, transparent 74%), linear-gradient(160deg, #1d0e14 0%, #0b0b0b 100%)`,
  },
  {
    id: 'carbon-silk',
    nameKey: 'backgrounds.preset.carbonSilk',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(120% 110% at 82% -10%, rgba(255, 255, 255, .28) 0%, rgba(163, 163, 163, .12) 42%, transparent 78%), linear-gradient(135deg, rgba(255, 255, 255, .08) 0%, transparent 55%), linear-gradient(180deg, #191919 0%, #0b0b0b 100%)`,
  },
  {
    id: 'obsidian-grid',
    nameKey: 'backgrounds.preset.obsidianGrid',
    get name() { return t(this.nameKey) },
    css: `${GRID_SVG}, radial-gradient(115% 100% at 75% 0%, rgba(96, 165, 250, .36) 0%, rgba(30, 58, 138, .18) 50%, transparent 82%), linear-gradient(180deg, #0d1320 0%, #0b0b0b 100%)`,
    size: '24px 24px, 100% 100%, 100% 100%',
  },
  {
    id: 'emerald-pulse',
    nameKey: 'backgrounds.preset.emeraldPulse',
    get name() { return t(this.nameKey) },
    css: `${DOTS_SVG}, radial-gradient(115% 105% at 78% 0%, rgba(34, 197, 94, .56) 0%, rgba(21, 128, 61, .28) 46%, transparent 82%), linear-gradient(180deg, #071a0e 0%, #0b0b0b 100%)`,
    size: '18px 18px, 100% 100%, 100% 100%',
  },
  {
    id: 'prism-glass',
    nameKey: 'backgrounds.preset.prismGlass',
    get name() { return t(this.nameKey) },
    css: `radial-gradient(85% 95% at 15% 10%, rgba(56, 189, 248, .48) 0%, transparent 72%), radial-gradient(85% 95% at 52% 0%, rgba(168, 85, 247, .46) 0%, transparent 74%), radial-gradient(85% 95% at 88% 12%, rgba(244, 114, 182, .48) 0%, transparent 72%), linear-gradient(180deg, #12101c 0%, #0b0b0b 100%)`,
  },
]

export const SIDEBAR_GLASS_MODES = [
  { id: 'acrylic', labelKey: 'backgrounds.glass.acrylic', get label() { return t(this.labelKey) } },
  { id: 'mica', labelKey: 'backgrounds.glass.mica', get label() { return t(this.labelKey) } },
  { id: 'solid', labelKey: 'backgrounds.glass.solid', get label() { return t(this.labelKey) } },
]

export const SIDEBAR_GLASS_TONES = [
  { id: 'black', labelKey: 'backgrounds.tone.black', get label() { return t(this.labelKey) }, rgb: '2 2 3' },
  { id: 'charcoal', labelKey: 'backgrounds.tone.charcoal', get label() { return t(this.labelKey) }, rgb: '10 10 12' },
  { id: 'graphite', labelKey: 'backgrounds.tone.graphite', get label() { return t(this.labelKey) }, rgb: '20 20 24' },
]

const GLASS_KEY = 'sc.sidebarGlass'

export function getSidebarGlass() {
  try {
    const raw = JSON.parse(localStorage.getItem(GLASS_KEY) || 'null')
    if (raw && typeof raw === 'object') {
      const mode = SIDEBAR_GLASS_MODES.some((m) => m.id === raw.mode) ? raw.mode : 'acrylic'
      const tone = SIDEBAR_GLASS_TONES.some((t) => t.id === raw.tone) ? raw.tone : 'black'
      const tint = Number.isFinite(raw.tint) ? Math.max(25, Math.min(94, Math.round(raw.tint))) : 80
      return { mode, tone, tint }
    }
  } catch { /* ignore */ }
  return { mode: 'acrylic', tone: 'black', tint: 80 }
}

export function setSidebarGlass(patch) {
  const next = { ...getSidebarGlass(), ...patch }
  next.tint = Math.max(25, Math.min(94, Math.round(Number(next.tint) || 80)))
  if (!SIDEBAR_GLASS_MODES.some((m) => m.id === next.mode)) next.mode = 'acrylic'
  if (!SIDEBAR_GLASS_TONES.some((t) => t.id === next.tone)) next.tone = 'black'
  try { localStorage.setItem(GLASS_KEY, JSON.stringify(next)) } catch { /* ignore */ }
  applySidebarGlass(next)
  return next
}

export function applySidebarGlass(cfg = getSidebarGlass()) {
  const doc = document.documentElement
  const enabled = cfg.mode !== 'solid'
  const toneDef = SIDEBAR_GLASS_TONES.find((t) => t.id === cfg.tone) || SIDEBAR_GLASS_TONES[0]
  doc.classList.toggle('sb-glass', enabled)
  doc.dataset.sbGlass = cfg.mode
  doc.style.setProperty('--sb-glass-rgb', toneDef.rgb)
  doc.style.setProperty('--sb-glass-alpha', `${cfg.tint}%`)
  if (window.__starDesktop && typeof window.__starDesktop.setBackdrop === 'function') {
    window.__starDesktop.setBackdrop(cfg.mode)
  }
}

export function presetById(id) {
  return BACKGROUND_PRESETS.find((p) => p.id === id) || BACKGROUND_PRESETS[0]
}

export function customBgUrl(settings) {
  if (!settings || !settings.customBackgroundVersion) return null
  return `/api/appearance/background?v=${settings.customBackgroundVersion}`
}

/** Apply active background preset / custom image, placement, and intensity to the DOM. */
export function applyAppearance(settings) {
  applySidebarGlass()
  const doc = document.documentElement
  const sbLayer = document.querySelector('[data-sb-bg]')
  const appLayer = document.querySelector('[data-app-bg]')
  if (!sbLayer && !appLayer) return

  const presetId = settings?.backgroundPreset || 'none'
  const placement = settings?.backgroundPlacement || 'sidebar-header'
  const rawOpacity = Number.isFinite(settings?.backgroundOpacity) ? settings.backgroundOpacity : 85
  const opacity = Math.max(0.15, Math.min(1, rawOpacity / 100))

  const customUrl = presetId === 'custom' ? customBgUrl(settings) : null
  const preset = presetId === 'custom' ? null : presetById(presetId)
  const active = !!customUrl || (preset && preset.id !== 'none')

  doc.classList.toggle('has-bg', !!active)
  doc.dataset.bgPlacement = active ? placement : 'none'

  const paint = (el, on, alpha) => {
    if (!el) return
    if (!on) {
      el.style.backgroundImage = ''
      el.style.backgroundSize = ''
      el.style.backgroundPosition = ''
      el.style.opacity = '0'
      el.classList.remove('active')
      return
    }
    if (customUrl) {
      el.style.backgroundImage = `url("${customUrl}")`
      el.style.backgroundSize = 'cover'
      el.style.backgroundPosition = 'center'
    } else {
      el.style.backgroundImage = preset.css
      el.style.backgroundSize = preset.size || '100% 100%'
      el.style.backgroundPosition = 'center'
    }
    el.style.opacity = String(alpha)
    el.classList.add('active')
  }

  if (!active) {
    paint(sbLayer, false, 0)
    paint(appLayer, false, 0)
    return
  }

  if (placement === 'workspace') {
    paint(sbLayer, true, Math.min(1, opacity * 0.85))
    paint(appLayer, true, Math.min(1, opacity * 0.42))
  } else {
    paint(sbLayer, true, opacity)
    paint(appLayer, false, 0)
  }
}
