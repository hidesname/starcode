// src/core/i18n.js — zero-dependency localization, pluralization, bidi isolation,
// and Intl formatting runtime. Only statically imports canonical English (`en.js`);
// non-English catalogs load dynamically on demand and cache in memory.

import en from '../locales/en.js'

/** @typedef {{code:string,nativeName:string,englishName:string,dir:'ltr'|'rtl',bcp47:string}} LocaleInfo */

export const SUPPORTED_LOCALES = Object.freeze([
  Object.freeze({ code: 'en',    nativeName: 'English',  englishName: 'English',              dir: 'ltr', bcp47: 'en' }),
  Object.freeze({ code: 'es',    nativeName: 'Español',  englishName: 'Spanish',              dir: 'ltr', bcp47: 'es-419' }),
  Object.freeze({ code: 'de',    nativeName: 'Deutsch',  englishName: 'German',               dir: 'ltr', bcp47: 'de' }),
  Object.freeze({ code: 'fr',    nativeName: 'Français', englishName: 'French',               dir: 'ltr', bcp47: 'fr' }),
  Object.freeze({ code: 'ja',    nativeName: '日本語',    englishName: 'Japanese',             dir: 'ltr', bcp47: 'ja' }),
  Object.freeze({ code: 'zh-CN', nativeName: '简体中文',  englishName: 'Chinese (Simplified)', dir: 'ltr', bcp47: 'zh-CN' }),
  Object.freeze({ code: 'ar',    nativeName: 'العربية',   englishName: 'Arabic',               dir: 'rtl', bcp47: 'ar-u-nu-latn' }),
])

export const LOCALE_CODES = Object.freeze(SUPPORTED_LOCALES.map((l) => l.code))
export const BOOT_HINT_KEY = 'sc.locale'

const LOCALE_BY_CODE = new Map(SUPPORTED_LOCALES.map((l) => [l.code, l]))
const catalogCache = new Map([['en', en]])
const intlCache = new Map()
const listeners = new Set()
const missingKeys = new Set()
const warnedKeys = new Set()

let preferredLocale = 'en'
let resolvedLocale = 'en'
let activeCatalog = en
let initialized = false
let switchSeq = 0
let switchInFlight = 0

function getDebugMode() {
  try {
    if (typeof localStorage !== 'undefined') {
      return localStorage.getItem('sc.i18nDebug')
    }
  } catch { /* ignore */ }
  return null
}

function warnOnce(id, msg) {
  if (warnedKeys.has(id)) return
  warnedKeys.add(id)
  if (getDebugMode() === '1') {
    console.warn(`[i18n] ${msg}`)
  }
}

function normalizePref(pref) {
  if (!pref || typeof pref !== 'string') return 'en'
  const clean = pref.trim()
  if (!clean) return 'en'
  if (clean.toLowerCase() === 'auto') return 'auto'
  const match = LOCALE_CODES.find((c) => c.toLowerCase() === clean.toLowerCase())
  return match || 'en'
}

/**
 * Resolve `'auto'` against `navigator.languages` (or an explicit tag list).
 * Skips Traditional Chinese (`zh-TW`, `zh-HK`, `zh-MO`, `zh-Hant*`) rather than
 * serving Simplified Chinese to Traditional readers.
 * @param {readonly string[]} [languages]
 * @returns {string}
 */
export function resolveAuto(languages) {
  let list = languages
  if (!Array.isArray(list)) {
    if (typeof navigator !== 'undefined') {
      if (Array.isArray(navigator.languages) && navigator.languages.length) {
        list = navigator.languages
      } else if (typeof navigator.language === 'string' && navigator.language) {
        list = [navigator.language]
      } else {
        list = []
      }
    } else {
      list = []
    }
  }

  for (const raw of list) {
    if (!raw || typeof raw !== 'string') continue
    const tag = raw.trim().replace(/_/g, '-').toLowerCase()
    if (!tag) continue
    const parts = tag.split('-')
    const primary = parts[0]

    if (primary === 'zh') {
      const subtags = parts.slice(1)
      if (subtags.some((s) => s === 'hant' || s === 'tw' || s === 'hk' || s === 'mo' || s === 'cht')) {
        continue
      }
      if (tag === 'zh' || subtags.some((s) => s === 'hans' || s === 'cn' || s === 'sg' || s === 'chs')) {
        return 'zh-CN'
      }
      continue
    }

    if (primary === 'es') return 'es'
    if (primary === 'de') return 'de'
    if (primary === 'fr') return 'fr'
    if (primary === 'ja') return 'ja'
    if (primary === 'ar') return 'ar'
    if (primary === 'en') return 'en'
  }

  return 'en'
}

function clearIntlCaches() {
  intlCache.clear()
}

function syncHtmlAttributes(info) {
  if (typeof document === 'undefined' || !document.documentElement) return
  document.documentElement.lang = info.code
  document.documentElement.dir = info.dir
}

function writeBootHint(pref, info) {
  try {
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(
        BOOT_HINT_KEY,
        JSON.stringify({ pref, code: info.code, lang: info.code, dir: info.dir }),
      )
    }
  } catch { /* ignore storage quota / private mode errors */ }
}

async function loadCatalog(code) {
  if (code === 'en') return { code: 'en', catalog: en }
  if (catalogCache.has(code)) return { code, catalog: catalogCache.get(code) }
  if (!LOCALE_BY_CODE.has(code)) return { code: 'en', catalog: en }

  try {
    const mod = await import(`../locales/${code}.js`)
    if (mod && mod.default && typeof mod.default === 'object') {
      catalogCache.set(code, mod.default)
      return { code, catalog: mod.default }
    }
    throw new Error(`Invalid default export in ../locales/${code}.js`)
  } catch (err) {
    console.error(`[i18n] Failed to load catalog "${code}", falling back to "en":`, err)
    return { code: 'en', catalog: en }
  }
}

function notifyLocaleListeners(code, info) {
  for (const fn of [...listeners]) {
    try {
      fn(code, info)
    } catch (err) {
      console.error('[i18n] onLocaleChange listener failed:', err)
    }
  }
}

/**
 * Initialize i18n prior to first component mount. Idempotent and never throws.
 * @param {string} [preferred='auto']
 * @returns {Promise<string>}
 */
export async function initI18n(preferred = 'auto') {
  try {
    const nextPref = normalizePref(preferred)
    const targetCode = nextPref === 'auto' ? resolveAuto() : nextPref
    const wasInitialized = initialized
    const prevPref = preferredLocale
    const prevCode = resolvedLocale

    const seq = ++switchSeq
    switchInFlight++
    let effectiveCode = 'en'
    let catalog = en
    try {
      const loaded = await loadCatalog(targetCode)
      effectiveCode = loaded.code
      catalog = loaded.catalog
    } finally {
      switchInFlight--
    }

    if (seq !== switchSeq) return resolvedLocale

    preferredLocale = nextPref
    resolvedLocale = effectiveCode
    activeCatalog = catalog
    initialized = true
    clearIntlCaches()

    const info = getLocaleInfo(effectiveCode)
    syncHtmlAttributes(info)
    if (typeof document !== 'undefined') {
      if (document.documentElement) document.documentElement.classList.add('i18n-ready')
      applyStaticI18n(document)
    }
    writeBootHint(nextPref, info)

    if (wasInitialized && (prevPref !== nextPref || prevCode !== effectiveCode)) {
      notifyLocaleListeners(effectiveCode, info)
    }
    return effectiveCode
  } catch (err) {
    console.error('[i18n] initI18n failed, falling back to "en":', err)
    preferredLocale = 'en'
    resolvedLocale = 'en'
    activeCatalog = en
    initialized = true
    clearIntlCaches()
    const info = getLocaleInfo('en')
    syncHtmlAttributes(info)
    if (typeof document !== 'undefined' && document.documentElement) {
      document.documentElement.classList.add('i18n-ready')
    }
    return 'en'
  }
}

/**
 * Switch active UI locale in place without reloading. Never throws.
 * @param {string} pref
 * @returns {Promise<string>}
 */
export async function setLocale(pref) {
  try {
    const nextPref = normalizePref(pref)
    const targetCode = nextPref === 'auto' ? resolveAuto() : nextPref

    if (initialized && switchInFlight === 0 && nextPref === preferredLocale && targetCode === resolvedLocale) {
      return resolvedLocale
    }

    const seq = ++switchSeq
    switchInFlight++
    let effectiveCode = 'en'
    let catalog = en
    try {
      const loaded = await loadCatalog(targetCode)
      effectiveCode = loaded.code
      catalog = loaded.catalog
    } finally {
      switchInFlight--
    }

    if (seq !== switchSeq) return resolvedLocale
    if (initialized && nextPref === preferredLocale && effectiveCode === resolvedLocale) {
      return resolvedLocale
    }

    preferredLocale = nextPref
    resolvedLocale = effectiveCode
    activeCatalog = catalog
    initialized = true
    clearIntlCaches()

    const info = getLocaleInfo(effectiveCode)
    syncHtmlAttributes(info)
    writeBootHint(nextPref, info)
    notifyLocaleListeners(effectiveCode, info)
    return effectiveCode
  } catch (err) {
    console.error('[i18n] setLocale failed, keeping current/en fallback:', err)
    return resolvedLocale || 'en'
  }
}

export function getLocale() {
  return preferredLocale
}

export function getResolvedLocale() {
  return resolvedLocale
}

/**
 * @param {string} [code]
 * @returns {LocaleInfo}
 */
export function getLocaleInfo(code = resolvedLocale) {
  const resolved = code === 'auto' ? resolveAuto() : code
  return LOCALE_BY_CODE.get(resolved) || SUPPORTED_LOCALES[0]
}

/** @returns {'ltr'|'rtl'} */
export function getDir() {
  return getLocaleInfo(resolvedLocale).dir
}

export function isRTL() {
  return getDir() === 'rtl'
}

/**
 * Subscribe to locale changes; returns an unsubscribe disposer.
 * @param {(code: string, info: LocaleInfo) => void} fn
 * @returns {() => void}
 */
export function onLocaleChange(fn) {
  if (typeof fn !== 'function') return () => {}
  listeners.add(fn)
  return () => { listeners.delete(fn) }
}

// ───────────── Pseudo-localization & interpolation ─────────────

const PSEUDO_MAP = {
  a: 'á', b: 'ƀ', c: 'ç', d: 'ď', e: 'é', f: 'ƒ', g: 'ĝ', h: 'ĥ', i: 'í', j: 'ĵ',
  k: 'ķ', l: 'ļ', m: 'ɱ', n: 'ñ', o: 'ö', p: 'þ', q: 'ɋ', r: 'ř', s: 'š', t: 'ť',
  u: 'ú', v: 'ṽ', w: 'ŵ', x: 'ẋ', y: 'ý', z: 'ž',
  A: 'Á', B: 'Ɓ', C: 'Ç', D: 'Ď', E: 'É', F: 'Ƒ', G: 'Ĝ', H: 'Ĥ', I: 'Í', J: 'Ĵ',
  K: 'Ķ', L: 'Ļ', M: 'Ϻ', N: 'Ñ', O: 'Ö', P: 'Þ', Q: 'Ɋ', R: 'Ř', S: 'Š', T: 'Ť',
  U: 'Ú', V: 'Ṽ', W: 'Ŵ', X: 'Ẋ', Y: 'Ý', Z: 'Ž',
}

function pseudoAccent(str) {
  return str.replace(/[a-zA-Z]/g, (ch) => PSEUDO_MAP[ch] || ch)
}

function formatTemplate(template, vars) {
  const debug = getDebugMode()
  const isPseudo = debug === 'pseudo'
  let raw = String(template)

  if (isPseudo) {
    // Accent literal segments while leaving {token} names untouched for substitution.
    raw = raw
      .split(/(\{[a-zA-Z0-9_]+\})/g)
      .map((seg) => (seg.startsWith('{') && seg.endsWith('}') ? seg : pseudoAccent(seg)))
      .join('')
  }

  const interpolated = vars == null
    ? raw
    : raw.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name) => {
        if (Object.hasOwn(vars, name) && vars[name] !== undefined) {
          return vars[name] === null ? '' : String(vars[name])
        }
        return match
      })

  if (!isPseudo) return interpolated

  const padLen = Math.max(2, Math.ceil(interpolated.length * 0.35))
  const pad = ' ' + '~'.repeat(Math.max(1, padLen - 1))
  return `⟦${interpolated}${pad}⟧`
}

function recordMiss(key) {
  missingKeys.add(key)
  warnOnce(`miss:${key}`, `Missing translation key: "${key}"`)
}

export function has(key) {
  if (!key || typeof key !== 'string') return false
  return Object.hasOwn(activeCatalog, key) || Object.hasOwn(en, key)
}

export function getMissingKeys() {
  return [...missingKeys].sort()
}

/**
 * Translate a flat key with optional `{name}` token interpolation.
 * Falls back activeCatalog -> en -> key itself; never throws.
 * @param {string} key
 * @param {Record<string, unknown>} [vars]
 * @returns {string}
 */
export function t(key, vars) {
  if (key == null) return ''
  const k = String(key)
  let entry
  if (Object.hasOwn(activeCatalog, k)) {
    entry = activeCatalog[k]
  } else if (Object.hasOwn(en, k)) {
    entry = en[k]
    if (resolvedLocale !== 'en') {
      warnOnce(`fallback:${resolvedLocale}:${k}`, `Missing "${k}" in "${resolvedLocale}", using "en"`)
    }
  } else {
    recordMiss(k)
    return k
  }

  if (entry && typeof entry === 'object') {
    warnOnce(`plural-as-t:${k}`, `Key "${k}" is a plural object; use tp() instead of t()`)
    const fallbackForm = entry.other ?? en[k]?.other
    if (typeof fallbackForm === 'string') return formatTemplate(fallbackForm, vars)
    return k
  }

  return formatTemplate(entry, vars)
}

/**
 * Pluralized lookup using CLDR cardinal categories (`Intl.PluralRules`).
 * Explicit `zero` wins whenever `count === 0` if defined on the catalog entry.
 * Auto-injects `{count}` via `fmtNumber(count)` unless `vars.count` is supplied.
 * @param {string} key
 * @param {number} count
 * @param {Record<string, unknown>} [vars]
 * @returns {string}
 */
export function tp(key, count, vars) {
  if (key == null) return ''
  const k = String(key)
  const rawNum = Number(count)
  const num = Number.isFinite(rawNum) ? rawNum : 0

  const hasActive = Object.hasOwn(activeCatalog, k)
  const hasEn = Object.hasOwn(en, k)
  if (!hasActive && !hasEn) {
    recordMiss(k)
    return k
  }
  if (!hasActive && resolvedLocale !== 'en') {
    warnOnce(`fallback:${resolvedLocale}:${k}`, `Missing "${k}" in "${resolvedLocale}", using "en"`)
  }

  const activeEntry = hasActive ? activeCatalog[k] : null
  const enEntry = hasEn ? en[k] : null
  const category = getPluralRules(activeBcp47()).select(num)

  const pickForm = (entry, cat) => {
    if (!entry) return undefined
    if (typeof entry === 'string') return entry
    if (typeof entry !== 'object') return undefined
    if (num === 0 && typeof entry.zero === 'string') return entry.zero
    if (typeof entry[cat] === 'string') return entry[cat]
    if (typeof entry.other === 'string') return entry.other
    return undefined
  }

  let template = pickForm(activeEntry, category)
  if (template === undefined && enEntry) {
    const enCat = resolvedLocale === 'en' ? category : getPluralRules('en').select(num)
    if (num === 0 && typeof enEntry === 'object' && typeof enEntry.zero === 'string') {
      template = enEntry.zero
    } else if (typeof enEntry === 'object' && typeof enEntry[category] === 'string') {
      template = enEntry[category]
    } else {
      template = pickForm(enEntry, enCat)
    }
  }
  if (template === undefined) return k

  const formattedCount = vars && vars.count !== undefined ? vars.count : fmtNumber(num)
  const mergedVars = vars ? { ...vars, count: formattedCount } : { count: formattedCount }
  return formatTemplate(template, mergedVars)
}

/**
 * Translate static DOM attributes (`data-i18n`, `data-i18n-title`,
 * `data-i18n-aria`, `data-i18n-placeholder`) inside `root`.
 * @param {ParentNode} [root=document]
 */
export function applyStaticI18n(root = typeof document !== 'undefined' ? document : null) {
  if (!root || typeof root.querySelectorAll !== 'function') return

  const applyOne = (el, attr, setter) => {
    const key = el.getAttribute(attr)
    if (key) setter(el, t(key))
  }

  const visit = (attr, setter) => {
    if (typeof root.hasAttribute === 'function' && root.hasAttribute(attr)) {
      applyOne(root, attr, setter)
    }
    for (const node of root.querySelectorAll(`[${attr}]`)) {
      applyOne(node, attr, setter)
    }
  }

  visit('data-i18n', (node, val) => { node.textContent = val })
  visit('data-i18n-title', (node, val) => { node.setAttribute('title', val) })
  visit('data-i18n-aria', (node, val) => { node.setAttribute('aria-label', val) })
  visit('data-i18n-aria-label', (node, val) => { node.setAttribute('aria-label', val) })
  visit('data-i18n-placeholder', (node, val) => { node.setAttribute('placeholder', val) })
}

// ───────────── Bidi isolation helpers ─────────────

/** Plain-text First Strong Isolate (U+2068 … U+2069) for toasts, titles, aria-labels, Notifications. */
export function bidi(text) {
  if (text == null || text === '') return ''
  return `\u2068${String(text)}\u2069`
}

/** HTML `<bdi dir="auto">` wrapper. `escapedHtml` MUST already be HTML-escaped by the caller. */
export function bidiHtml(escapedHtml, cls = '') {
  const classAttr = cls ? ` class="${cls}"` : ''
  return `<bdi dir="auto"${classAttr}>${escapedHtml ?? ''}</bdi>`
}

/** HTML `<bdi dir="ltr" class="ltr">` wrapper for code, paths, URLs, model IDs, emails, versions. */
export function bidiLtr(escapedHtml) {
  return `<bdi dir="ltr" class="ltr">${escapedHtml ?? ''}</bdi>`
}

// ───────────── Cached Intl factories ─────────────

function activeBcp47() {
  return getLocaleInfo(resolvedLocale).bcp47
}

function stableOptsKey(opts) {
  if (!opts) return ''
  const keys = Object.keys(opts).sort()
  let out = ''
  for (const k of keys) {
    if (opts[k] !== undefined) out += `${k}:${String(opts[k])};`
  }
  return out
}

function getCachedIntl(kind, bcp47, opts, factory) {
  const key = `${kind}|${bcp47}|${stableOptsKey(opts)}`
  let inst = intlCache.get(key)
  if (!inst) {
    try {
      inst = factory(bcp47, opts)
    } catch {
      inst = factory('en', opts)
    }
    intlCache.set(key, inst)
  }
  return inst
}

function getNumberFormat(bcp47, opts) {
  return getCachedIntl('nf', bcp47, opts, (loc, o) => new Intl.NumberFormat(loc, o))
}

function getDateTimeFormat(bcp47, opts) {
  return getCachedIntl('dtf', bcp47, opts, (loc, o) => new Intl.DateTimeFormat(loc, o))
}

function getRelativeTimeFormat(bcp47, opts) {
  return getCachedIntl('rtf', bcp47, opts, (loc, o) => new Intl.RelativeTimeFormat(loc, o))
}

function getPluralRules(bcp47) {
  return getCachedIntl('pr', bcp47, null, (loc) => new Intl.PluralRules(loc))
}

function getListFormat(bcp47, opts) {
  return getCachedIntl('lf', bcp47, opts, (loc, o) => new Intl.ListFormat(loc, o))
}

function getCollator(bcp47, opts) {
  return getCachedIntl('col', bcp47, opts, (loc, o) => new Intl.Collator(loc, o))
}

function toFiniteNumber(n) {
  if (n == null || typeof n === 'boolean') return null
  if (typeof n === 'string' && n.trim() === '') return null
  const v = Number(n)
  return Number.isFinite(v) ? v : null
}

function toValidDate(iso) {
  if (iso == null || iso === '' || typeof iso === 'boolean') return null
  if (typeof iso === 'number' && !Number.isFinite(iso)) return null
  const d = iso instanceof Date ? iso : new Date(iso)
  return Number.isNaN(d.getTime()) ? null : d
}

// ───────────── Locale-aware formatters ─────────────

export function fmtNumber(n, opts) {
  const num = toFiniteNumber(n)
  if (num === null) return ''
  return getNumberFormat(activeBcp47(), opts).format(num)
}

export function fmtCompact(n) {
  const num = toFiniteNumber(n)
  if (num === null) return ''
  return getNumberFormat(activeBcp47(), {
    notation: 'compact',
    maximumFractionDigits: 1,
  }).format(num)
}

/**
 * Format a 0–1 ratio as a localized percentage (e.g. `0.42` -> `42%` / `42 %`).
 */
export function fmtPercent(n, opts) {
  const num = toFiniteNumber(n)
  if (num === null) return ''
  const merged = opts
    ? { maximumFractionDigits: 0, ...opts, style: 'percent' }
    : { style: 'percent', maximumFractionDigits: 0 }
  return getNumberFormat(activeBcp47(), merged).format(num)
}

/**
 * Format USD amount (never currency-converted; 4 decimals when 0 < |usd| < 0.01, else 2).
 */
export function fmtCurrency(usd) {
  const num = toFiniteNumber(usd)
  if (num === null) return ''
  const abs = Math.abs(num)
  const f = abs > 0 && abs < 0.01 ? 4 : 2
  return getNumberFormat(activeBcp47(), {
    style: 'currency',
    currency: 'USD',
    minimumFractionDigits: f,
    maximumFractionDigits: f,
  }).format(num)
}

export function fmtDateTime(iso) {
  const d = toValidDate(iso)
  if (!d) return ''
  return getDateTimeFormat(activeBcp47(), {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).format(d)
}

export function fmtDate(iso, opts) {
  const d = toValidDate(iso)
  if (!d) return ''
  return getDateTimeFormat(
    activeBcp47(),
    opts || { year: 'numeric', month: 'short', day: 'numeric' },
  ).format(d)
}

export function fmtClock(iso) {
  const d = toValidDate(iso)
  if (!d) return ''
  return getDateTimeFormat(activeBcp47(), {
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).format(d)
}

/**
 * Relative timestamp (past and future). `< 60s` -> `t('time.now')`.
 * Default uses `Intl.RelativeTimeFormat` (`9 min. ago` / `in 5 min.`);
 * `{ short: true }` emits narrow unit-only strings (`9m` / `9 Min.` / `9 د`).
 * @param {string|number|Date} iso
 * @param {{short?: boolean, style?: 'long'|'short'|'narrow', numeric?: 'always'|'auto'}} [opts]
 */
export function fmtRelTime(iso, opts) {
  const d = toValidDate(iso)
  if (!d) return ''
  const diffSec = (d.getTime() - Date.now()) / 1000
  const absSec = Math.abs(diffSec)
  if (absSec < 60) return t('time.now')

  let val
  let unit
  const m = absSec / 60
  if (m < 60) {
    val = Math.floor(m)
    unit = 'minute'
  } else {
    const h = m / 60
    if (h < 24) {
      val = Math.floor(h)
      unit = 'hour'
    } else {
      const days = h / 24
      if (days < 7) {
        val = Math.floor(days)
        unit = 'day'
      } else if (days < 30) {
        val = Math.floor(days / 7)
        unit = 'week'
      } else if (days < 365) {
        val = Math.floor(days / 30)
        unit = 'month'
      } else {
        val = Math.floor(days / 365)
        unit = 'year'
      }
    }
  }

  const bcp47 = activeBcp47()
  if (opts?.short) {
    return getNumberFormat(bcp47, {
      style: 'unit',
      unit,
      unitDisplay: 'narrow',
    }).format(val)
  }

  const signed = diffSec < 0 ? -val : val
  return getRelativeTimeFormat(bcp47, {
    numeric: opts?.numeric || 'auto',
    style: opts?.style || 'narrow',
  }).format(signed, unit)
}

export function fmtReset(iso) {
  const d = toValidDate(iso)
  if (!d) return ''
  const ms = d.getTime() - Date.now()
  if (ms <= 0) return t('time.resetsNow')
  if (ms < 86_400_000) {
    const dur = fmtDuration(Math.max(1000, ms))
    return t('time.resetsIn', { duration: dur })
  }
  return t('time.resetsOn', { date: fmtDateTime(d) })
}

function fmtUnitNarrow(bcp47, value, unit, fracDigits = 0) {
  return getNumberFormat(bcp47, {
    style: 'unit',
    unit,
    unitDisplay: 'narrow',
    minimumFractionDigits: fracDigits,
    maximumFractionDigits: fracDigits,
  }).format(value)
}

function joinUnitsNarrow(bcp47, parts) {
  if (parts.length <= 1) return parts[0] || ''
  try {
    return getListFormat(bcp47, { type: 'unit', style: 'narrow' }).format(parts)
  } catch {
    return parts.join(' ')
  }
}

export function fmtElapsed(ms) {
  const num = toFiniteNumber(ms)
  if (num === null || num < 0) return ''
  const bcp47 = activeBcp47()
  if (num === 0) return fmtUnitNarrow(bcp47, 0, 'second', 0)
  if (num < 1000) {
    const subSec = Math.max(0.1, Math.round((num / 1000) * 10) / 10)
    return fmtUnitNarrow(bcp47, subSec, 'second', 1)
  }

  const totalSecs = Math.floor(num / 1000)
  const d = Math.floor(totalSecs / 86400)
  const h = Math.floor((totalSecs % 86400) / 3600)
  const m = Math.floor((totalSecs % 3600) / 60)
  const s = totalSecs % 60

  const parts = []
  if (d > 0) parts.push(fmtUnitNarrow(bcp47, d, 'day'))
  if (h > 0) parts.push(fmtUnitNarrow(bcp47, h, 'hour'))
  if (m > 0) parts.push(fmtUnitNarrow(bcp47, m, 'minute'))
  if (s > 0 || parts.length === 0) parts.push(fmtUnitNarrow(bcp47, s, 'second'))
  return joinUnitsNarrow(bcp47, parts)
}

export function fmtDuration(ms) {
  const num = toFiniteNumber(ms)
  if (num === null || num < 0) return ''
  const bcp47 = activeBcp47()
  if (num === 0) return fmtUnitNarrow(bcp47, 0, 'second', 0)
  if (num < 1000) {
    const subSec = Math.max(0.1, Math.round((num / 1000) * 10) / 10)
    return fmtUnitNarrow(bcp47, subSec, 'second', 1)
  }

  const totalSecs = Math.floor(num / 1000)
  const d = Math.floor(totalSecs / 86400)
  const h = Math.floor((totalSecs % 86400) / 3600)
  const m = Math.floor((totalSecs % 3600) / 60)
  const s = totalSecs % 60

  if (d > 0) {
    const parts = [fmtUnitNarrow(bcp47, d, 'day')]
    if (h > 0) parts.push(fmtUnitNarrow(bcp47, h, 'hour'))
    return joinUnitsNarrow(bcp47, parts)
  }
  if (h > 0) {
    const parts = [fmtUnitNarrow(bcp47, h, 'hour')]
    if (m > 0) parts.push(fmtUnitNarrow(bcp47, m, 'minute'))
    return joinUnitsNarrow(bcp47, parts)
  }
  if (m > 0) {
    const parts = [fmtUnitNarrow(bcp47, m, 'minute')]
    if (s > 0) parts.push(fmtUnitNarrow(bcp47, s, 'second'))
    return joinUnitsNarrow(bcp47, parts)
  }
  return fmtUnitNarrow(bcp47, s, 'second')
}

export function fmtBytes(bytes) {
  const num = toFiniteNumber(bytes)
  if (num === null || num < 0) return ''
  const bcp47 = activeBcp47()
  let val = num
  let unit = 'byte'
  let maxFrac = 0
  if (num >= 1024 ** 3) {
    val = num / 1024 ** 3
    unit = 'gigabyte'
    maxFrac = 1
  } else if (num >= 1024 ** 2) {
    val = num / 1024 ** 2
    unit = 'megabyte'
    maxFrac = 1
  } else if (num >= 1024) {
    val = num / 1024
    unit = 'kilobyte'
    maxFrac = 1
  }
  return getNumberFormat(bcp47, {
    style: 'unit',
    unit,
    unitDisplay: 'short',
    maximumFractionDigits: maxFrac,
  }).format(val)
}

export function fmtTps(tps) {
  const num = toFiniteNumber(tps)
  if (num === null || num <= 0) return ''
  return t('units.tokensPerSecond', {
    n: fmtNumber(num, { maximumFractionDigits: num >= 100 ? 0 : 1 }),
  })
}

export function fmtList(items, type = 'conjunction') {
  if (!Array.isArray(items)) return ''
  const clean = items.filter((x) => x != null && x !== '').map(String)
  if (!clean.length) return ''
  return getListFormat(activeBcp47(), { type, style: 'long' }).format(clean)
}

export function collator() {
  return getCollator(activeBcp47(), { sensitivity: 'base', numeric: true })
}
