// src/markdown.js — compact, safe Markdown → HTML renderer for AI prose.
// Escapes all HTML first; supports fences, headings, lists (nested), quotes,
// tables, rules, inline code, bold/italic/strike and http(s) links.

import { esc, icon } from './util.js'
import { t } from './i18n.js'

const FENCE = /^\s{0,3}(`{3,}|~{3,})\s*([^\s`]*)?.*$/
const HEADING = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/
const HR = /^\s{0,3}([-*_])(\s*\1){2,}\s*$/
const QUOTE = /^\s{0,3}>\s?/
const LIST = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/
const TABLE_SEP = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/

export function codeBlockHtml(code, lang = '') {
  return `<div class="code-block" dir="ltr"><div class="code-head"><span>${esc(lang || t('markdown.codeLabel'))}</span>` +
    `<button type="button" class="code-copy" data-copy-code>${icon('copy')}<span>${esc(t('common.copy'))}</span></button></div>` +
    `<pre dir="ltr"><code>${esc(code)}</code></pre></div>`
}

function safeUrl(url) {
  const u = url.replace(/&amp;/g, '&').trim()
  if (/^(https?:|mailto:)/i.test(u)) return esc(u)
  if (/^#/.test(u)) return esc(u)
  return null
}

export function inline(text) {
  // Split on code spans first so their content is never formatted.
  const parts = String(text).split(/(`+)([\s\S]*?[^`])\1(?!`)/g)
  let out = ''
  for (let i = 0; i < parts.length; i++) {
    if (i % 3 === 0) out += formatSpan(parts[i])
    else if (i % 3 === 2) out += `<code dir="ltr">${esc(parts[i].replace(/^ (.+) $/, '$1'))}</code>`
  }
  return out
}

function formatSpan(s) {
  let h = esc(s)
  // Links [text](url)
  h = h.replace(/\[([^\]\n]+)\]\(([^)\s]+)(?:\s+&quot;[^&]*&quot;)?\)/g, (m, label, url) => {
    const safe = safeUrl(url)
    return safe ? `<a href="${safe}" target="_blank" rel="noopener noreferrer">${label}</a>` : label
  })
  // Bare URLs
  h = h.replace(/(^|[\s(])(https?:\/\/[^\s<)]+)/g, (m, pre, url) => {
    const trimmed = url.replace(/[.,;:!?]+$/, '')
    const tail = url.slice(trimmed.length)
    return `${pre}<a href="${trimmed}" target="_blank" rel="noopener noreferrer">${trimmed}</a>${tail}`
  })
  h = h.replace(/\*\*([^*\n]+?)\*\*/g, '<strong>$1</strong>')
  h = h.replace(/__([^_\n]+?)__/g, '<strong>$1</strong>')
  h = h.replace(/(^|[^*\w])\*([^*\s][^*\n]*?)\*(?!\*)/g, '$1<em>$2</em>')
  h = h.replace(/(^|[^_\w])_([^_\s][^_\n]*?)_(?![_\w])/g, '$1<em>$2</em>')
  h = h.replace(/~~([^~\n]+?)~~/g, '<del>$1</del>')
  return h
}

function isBlockStart(line) {
  return FENCE.test(line) || HEADING.test(line) || HR.test(line) || QUOTE.test(line) || LIST.test(line)
}

function splitRow(line) {
  let s = line.trim()
  if (s.startsWith('|')) s = s.slice(1)
  if (s.endsWith('|')) s = s.slice(0, -1)
  return s.split(/(?<!\\)\|/).map((c) => c.trim())
}

function renderList(lines) {
  // lines: raw lines of one list block. Items start at the minimal indent.
  const first = lines[0].match(LIST)
  const baseIndent = first[1].length
  const ordered = /\d/.test(first[2])
  const items = []
  for (const line of lines) {
    const m = line.match(LIST)
    if (m && m[1].length <= baseIndent + 1) {
      items.push({ head: m[3], body: [] })
    } else if (items.length) {
      items[items.length - 1].body.push(line.slice(Math.min(line.search(/\S|$/), baseIndent + 2)))
    }
  }
  const start = ordered ? parseInt(first[2], 10) : 1
  const tag = ordered ? 'ol' : 'ul'
  const startAttr = ordered && start !== 1 ? ` start="${start}"` : ''
  let html = `<${tag}${startAttr}>`
  for (const it of items) {
    let head = it.head
    let check = ''
    const task = head.match(/^\[([ xX])\]\s+(.*)$/)
    if (task) {
      check = task[1].trim() ? `${icon('circle-check', 'ti-sm')} ` : ''
      head = task[2]
    }
    const body = it.body.join('\n').trim() ? renderMarkdown(it.body.join('\n')) : ''
    html += `<li dir="auto">${check}${inline(head)}${body}</li>`
  }
  return html + `</${tag}>`
}

export function renderMarkdown(src) {
  const lines = String(src || '').replace(/\r\n?/g, '\n').split('\n')
  const out = []
  let i = 0
  while (i < lines.length) {
    const line = lines[i]

    const fence = line.match(FENCE)
    if (fence) {
      const marker = fence[1]
      const lang = fence[2] || ''
      const buf = []
      i++
      while (i < lines.length && !lines[i].trim().startsWith(marker)) { buf.push(lines[i]); i++ }
      i++ // skip closing fence (or EOF while streaming)
      out.push(codeBlockHtml(buf.join('\n'), lang))
      continue
    }

    if (/^\s*$/.test(line)) { i++; continue }

    const hd = line.match(HEADING)
    if (hd) {
      const level = Math.min(4, hd[1].length)
      out.push(`<h${level} dir="auto">${inline(hd[2])}</h${level}>`)
      i++
      continue
    }

    if (HR.test(line)) { out.push('<hr>'); i++; continue }

    if (QUOTE.test(line)) {
      const buf = []
      while (i < lines.length && (QUOTE.test(lines[i]) || (lines[i].trim() && !isBlockStart(lines[i]) && buf.length))) {
        buf.push(lines[i].replace(QUOTE, ''))
        i++
      }
      out.push(`<blockquote dir="auto">${renderMarkdown(buf.join('\n'))}</blockquote>`)
      continue
    }

    if (LIST.test(line)) {
      const buf = [line]
      i++
      while (i < lines.length) {
        const l = lines[i]
        if (LIST.test(l) || /^\s{2,}\S/.test(l)) { buf.push(l); i++; continue }
        if (/^\s*$/.test(l) && i + 1 < lines.length && (LIST.test(lines[i + 1]) || /^\s{2,}\S/.test(lines[i + 1]))) {
          buf.push(''); i++; continue
        }
        break
      }
      out.push(renderList(buf))
      continue
    }

    if (line.includes('|') && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1])) {
      const header = splitRow(line)
      i += 2
      const rows = []
      while (i < lines.length && lines[i].includes('|') && lines[i].trim()) { rows.push(splitRow(lines[i])); i++ }
      out.push('<table><thead><tr>' + header.map((c) => `<th>${inline(c)}</th>`).join('') + '</tr></thead><tbody>' +
        rows.map((r) => '<tr>' + header.map((_, k) => `<td>${inline(r[k] ?? '')}</td>`).join('') + '</tr>').join('') +
        '</tbody></table>')
      continue
    }

    // Paragraph
    const buf = [line]
    i++
    while (i < lines.length && lines[i].trim() && !isBlockStart(lines[i]) &&
      !(lines[i].includes('|') && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1]))) {
      buf.push(lines[i])
      i++
    }
    out.push(`<p dir="auto">${buf.map((l) => inline(l.trim())).join('<br>')}</p>`)
  }
  return out.join('')
}
