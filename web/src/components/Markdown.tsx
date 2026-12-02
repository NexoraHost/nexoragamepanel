import { Fragment, type ReactNode } from 'react'

/**
 * Kleine, sichere Markdown-Anzeige für die Anleitungen (Überschriften, Absätze, Listen, Code,
 * Tabellen, Zitate, Links). Es wird nie HTML ausgewertet – alles wird als React-Element erzeugt.
 */

export type Heading = { level: number; text: string; id: string }

export function slug(text: string) {
  return text
    .toLowerCase()
    .replace(/[`*_]/g, '')
    .replace(/ä/g, 'ae').replace(/ö/g, 'oe').replace(/ü/g, 'ue').replace(/ß/g, 'ss')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
}

export function headings(md: string): Heading[] {
  const out: Heading[] = []
  let fence = false
  for (const line of md.split('\n')) {
    if (line.startsWith('```')) fence = !fence
    const m = !fence && /^(#{1,4})\s+(.*)$/.exec(line)
    if (m) out.push({ level: m[1].length, text: m[2].replace(/[`*]/g, ''), id: slug(m[2]) })
  }
  return out
}

function safeHref(href: string) {
  return /^(https?:\/\/|\/|#|mailto:|\.?\.?\/|[\w.-]+\.(md|json)$)/i.test(href) ? href : '#'
}

/** Fett, Kursiv, Code und Links innerhalb einer Zeile. */
function inline(text: string, link?: (href: string) => string): ReactNode[] {
  const out: ReactNode[] = []
  const re = /(`[^`]+`)|(\*\*[^*]+\*\*)|(\[[^\]]+\]\([^)\s]+\))|(\*[^*\s][^*]*\*)/g
  let last = 0
  let m: RegExpExecArray | null
  let k = 0
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index))
    const tok = m[0]
    if (tok.startsWith('`')) out.push(<code key={k++} className="rounded bg-surface-2 px-1.5 py-0.5 font-mono text-[0.85em]">{tok.slice(1, -1)}</code>)
    else if (tok.startsWith('**')) out.push(<strong key={k++} className="font-semibold text-fg">{inline(tok.slice(2, -2), link)}</strong>)
    else if (tok.startsWith('[')) {
      const lm = /^\[([^\]]+)\]\(([^)\s]+)\)$/.exec(tok)!
      const href = safeHref(link ? link(lm[2]) : lm[2])
      const external = /^https?:/.test(href)
      out.push(<a key={k++} href={href} className="text-accent hover:underline" {...(external ? { target: '_blank', rel: 'noreferrer' } : {})}>{inline(lm[1], link)}</a>)
    } else out.push(<em key={k++}>{inline(tok.slice(1, -1), link)}</em>)
    last = m.index + tok.length
  }
  if (last < text.length) out.push(text.slice(last))
  return out
}

type Block =
  | { t: 'h'; level: number; text: string }
  | { t: 'p'; text: string }
  | { t: 'code'; lang: string; text: string }
  | { t: 'list'; ordered: boolean; items: { text: string; depth: number }[] }
  | { t: 'quote'; text: string }
  | { t: 'table'; head: string[]; rows: string[][] }
  | { t: 'hr' }

function parse(md: string): Block[] {
  const lines = md.replace(/\r\n/g, '\n').split('\n')
  const blocks: Block[] = []
  let i = 0
  const cells = (l: string) => l.trim().replace(/^\||\|$/g, '').split('|').map((c) => c.trim())
  while (i < lines.length) {
    const line = lines[i]
    if (!line.trim()) { i++; continue }
    if (line.startsWith('```')) {
      const lang = line.slice(3).trim()
      const body: string[] = []
      i++
      while (i < lines.length && !lines[i].startsWith('```')) body.push(lines[i++])
      i++
      blocks.push({ t: 'code', lang, text: body.join('\n') })
      continue
    }
    const h = /^(#{1,4})\s+(.*)$/.exec(line)
    if (h) { blocks.push({ t: 'h', level: h[1].length, text: h[2] }); i++; continue }
    if (/^-{3,}\s*$/.test(line)) { blocks.push({ t: 'hr' }); i++; continue }
    if (line.trim().startsWith('|') && i + 1 < lines.length && /^\s*\|?\s*:?-{3,}/.test(lines[i + 1])) {
      const head = cells(line)
      const rows: string[][] = []
      i += 2
      while (i < lines.length && lines[i].trim().startsWith('|')) rows.push(cells(lines[i++]))
      blocks.push({ t: 'table', head, rows })
      continue
    }
    if (line.startsWith('>')) {
      const body: string[] = []
      while (i < lines.length && lines[i].startsWith('>')) body.push(lines[i++].replace(/^>\s?/, ''))
      blocks.push({ t: 'quote', text: body.join(' ') })
      continue
    }
    const li = /^(\s*)([-*]|\d+\.)\s+(.*)$/.exec(line)
    if (li) {
      const ordered = /\d/.test(li[2])
      const items: { text: string; depth: number }[] = []
      while (i < lines.length) {
        const m = /^(\s*)([-*]|\d+\.)\s+(.*)$/.exec(lines[i])
        if (m) { items.push({ text: m[3], depth: Math.min(2, Math.floor(m[1].length / 2)) }); i++; continue }
        // Fortsetzungszeile eines Listenpunkts (eingerückt)
        if (lines[i].trim() && /^\s{2,}/.test(lines[i]) && items.length) { items[items.length - 1].text += ` ${lines[i].trim()}`; i++; continue }
        break
      }
      blocks.push({ t: 'list', ordered, items })
      continue
    }
    // Absatz – mindestens die aktuelle Zeile, damit es immer weitergeht (z. B. eine Zeile mit „|“ ohne Tabelle).
    const body: string[] = [lines[i++].trim()]
    while (i < lines.length && lines[i].trim() && !/^(#{1,4}\s|```|>|\s*([-*]|\d+\.)\s|-{3,}\s*$|\s*\|)/.test(lines[i])) body.push(lines[i++].trim())
    blocks.push({ t: 'p', text: body.join(' ') })
  }
  return blocks
}

export function Markdown({ source, link }: { source: string; link?: (href: string) => string }) {
  return (
    <div className="space-y-4 leading-relaxed text-fg/90">
      {parse(source).map((b, i) => {
        switch (b.t) {
          case 'h': {
            const id = slug(b.text)
            const cls = ['', 'text-3xl font-bold tracking-tight text-fg', 'mt-10 border-b border-line pb-2 text-2xl font-semibold text-fg', 'mt-6 text-lg font-semibold text-fg', 'mt-4 font-semibold text-fg'][b.level]
            const Tag = (['h1', 'h1', 'h2', 'h3', 'h4'] as const)[b.level]
            return <Tag key={i} id={id} className={`scroll-mt-24 ${cls}`}>{inline(b.text, link)}</Tag>
          }
          case 'p':
            return <p key={i}>{inline(b.text, link)}</p>
          case 'hr':
            return <hr key={i} className="border-line" />
          case 'quote':
            return <blockquote key={i} className="rounded-r-lg border-l-4 border-accent bg-accent/5 px-4 py-3 text-sm">{inline(b.text, link)}</blockquote>
          case 'code':
            return (
              <pre key={i} className="overflow-x-auto rounded-lg border border-line bg-bg p-4 text-[13px] leading-snug">
                <code className="font-mono">{b.text}</code>
              </pre>
            )
          case 'table':
            return (
              <div key={i} className="overflow-x-auto rounded-lg border border-line">
                <table className="w-full text-left text-sm">
                  <thead><tr className="border-b border-line bg-surface-2/50">{b.head.map((h, j) => <th key={j} className="px-3 py-2 font-medium">{inline(h, link)}</th>)}</tr></thead>
                  <tbody>{b.rows.map((r, j) => <tr key={j} className="border-b border-line last:border-0">{r.map((c, k) => <td key={k} className="px-3 py-2 align-top">{inline(c, link)}</td>)}</tr>)}</tbody>
                </table>
              </div>
            )
          case 'list': {
            const L = b.ordered ? 'ol' : 'ul'
            return (
              <L key={i} className={`${b.ordered ? 'list-decimal' : 'list-disc'} space-y-1.5 pl-6 marker:text-muted`}>
                {b.items.map((it, j) => <li key={j} style={{ marginLeft: `${it.depth * 1.25}rem` }}><Fragment>{inline(it.text, link)}</Fragment></li>)}
              </L>
            )
          }
        }
      })}
    </div>
  )
}
