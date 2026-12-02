import { useEffect, useRef, useState, type FormEvent } from 'react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import { ChevronRight, Copy, Download, Search, Share2, X } from 'lucide-react'
import type { ServerSocket } from './useServerSocket'
import { api } from '../../api'
import { Alert, Button } from '../../components/ui'
import { t } from '../../i18n'

/** ANSI-Farbcodes entfernen (für Suche, Download). */
// eslint-disable-next-line no-control-regex
const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]/g
const plain = (l: string) => l.replace(ANSI, '')

function loadHistory(id: string): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(`nexo:cmds:${id}`) ?? '[]')
    return Array.isArray(v) ? v.filter((x) => typeof x === 'string').slice(0, 50) : []
  } catch {
    return []
  }
}

/** Daemon-Meldungen farbig hervorheben, Rest unverändert (ANSI-Farben der Spiele bleiben erhalten). */
function render(line: string) {
  if (line.startsWith('[NexoraGamePanel]') || line.startsWith('[NexoForge]')) return `\x1b[38;2;192;132;252m${line}\x1b[0m`
  return line
}

export default function Console({ socket, disabled, serverId, serverName }: { socket: ServerSocket; disabled: boolean; serverId: string; serverName: string }) {
  const el = useRef<HTMLDivElement>(null)
  const [cmd, setCmd] = useState('')
  const history = useRef<string[]>(loadHistory(serverId))
  const histPos = useRef(-1)
  const [query, setQuery] = useState('')
  const [searchOpen, setSearchOpen] = useState(false)
  const [, setTick] = useState(0)
  const [share, setShare] = useState<{ url?: string; error?: string; busy?: boolean } | null>(null)
  // Nur die stabilen Teile der Verbindung als Abhängigkeit – sonst würde das Terminal bei jedem
  // Status-/Statistik-Update (alle 2 s) verworfen und komplett neu gefüllt.
  const { lines, onLine, onReset } = socket

  useEffect(() => {
    const term = new Terminal({
      convertEol: true,
      disableStdin: true,
      cursorStyle: 'underline',
      cursorInactiveStyle: 'none',
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
      fontSize: 13,
      lineHeight: 1.35,
      scrollback: 5000,
      theme: (() => {
        // Farben aus dem Design übernehmen, damit die Konsole zum Panel passt.
        const css = getComputedStyle(document.documentElement)
        const v = (k: string, d: string) => css.getPropertyValue(k).trim() || d
        const bg = v('--color-bg', '#0b0a12')
        return { background: bg, foreground: v('--color-fg', '#e6e1db'), selectionBackground: v('--color-accent', '#a855f7') + '55', cursor: bg }
      })(),
    })
    const fit = new FitAddon()
    term.loadAddon(fit)
    term.open(el.current!)
    fit.fit()
    const writeAll = () => {
      term.reset()
      term.write(lines.current.map(render).join('\r\n') + (lines.current.length ? '\r\n' : ''))
    }
    writeAll()
    const offLine = onLine((l) => term.writeln(render(l)))
    // Suchtreffer bei neuen Zeilen aktualisieren (gedrosselt).
    let pending = false
    const offTick = onLine(() => {
      if (pending) return
      pending = true
      setTimeout(() => { pending = false; setTick((x) => x + 1) }, 500)
    })
    const offReset = onReset(writeAll)
    const ro = new ResizeObserver(() => fit.fit())
    ro.observe(el.current!)
    return () => {
      offLine()
      offTick()
      offReset()
      ro.disconnect()
      term.dispose()
    }
  }, [lines, onLine, onReset])

  function submit(e: FormEvent) {
    e.preventDefault()
    const c = cmd.trim()
    if (!c) return
    if (socket.send(c)) {
      history.current = [c, ...history.current.filter((h) => h !== c)].slice(0, 50)
      try {
        localStorage.setItem(`nexo:cmds:${serverId}`, JSON.stringify(history.current))
      } catch { /* privater Modus */ }
      histPos.current = -1
      setCmd('')
    }
  }

  function onKey(e: React.KeyboardEvent<HTMLInputElement>) {
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      e.preventDefault()
      const next = Math.max(-1, Math.min(history.current.length - 1, histPos.current + (e.key === 'ArrowUp' ? 1 : -1)))
      histPos.current = next
      setCmd(next === -1 ? '' : history.current[next])
    }
  }

  function download() {
    const text = lines.current.map(plain).join('\n') + '\n'
    const a = document.createElement('a')
    a.href = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }))
    a.download = `${serverName.replace(/[^\w.-]+/g, '_') || 'server'}-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')}.log`
    a.click()
    setTimeout(() => URL.revokeObjectURL(a.href), 1000)
  }

  async function shareLog() {
    if (!confirm(t('Die letzten 2000 Zeilen hochladen und einen Link erzeugen? IP- und E-Mail-Adressen werden entfernt, der Link gilt 7 Tage.'))) return
    setShare({ busy: true })
    try {
      const r = await api.post<{ url: string }>(`/api/servers/${serverId}/logshare`)
      setShare({ url: r.url })
    } catch (e) {
      setShare({ error: (e as Error).message })
    }
  }

  const q = query.trim().toLowerCase()
  const hits = q ? lines.current.map(plain).filter((l) => l.toLowerCase().includes(q)) : []

  return (
    <div className="overflow-hidden rounded-xl border border-line bg-bg">
      <div className="flex flex-wrap items-center justify-end gap-1 border-b border-line bg-surface px-2 py-1.5">
        {searchOpen && (
          <div className="mr-auto flex min-w-0 flex-1 items-center gap-2 px-1">
            <Search className="size-4 shrink-0 text-muted" />
            <input autoFocus value={query} onChange={(e) => setQuery(e.target.value)} onKeyDown={(e) => e.key === 'Escape' && (setQuery(''), setSearchOpen(false))}
              placeholder={t('Ausgabe durchsuchen …')} aria-label={t('Ausgabe durchsuchen …')} className="w-full min-w-0 bg-transparent py-1 text-sm focus:outline-none" />
            {q && <span className="shrink-0 text-xs text-muted">{hits.length === 1 ? t('1 Treffer') : t('{n} Treffer', { n: hits.length })}</span>}
          </div>
        )}
        <Button variant="ghost" className="px-2.5 py-1.5" title={t('Suchen')} aria-label={t('Suchen')} icon={searchOpen ? <X className="size-4" /> : <Search className="size-4" />} onClick={() => { setSearchOpen(!searchOpen); setQuery('') }} />
        <Button variant="ghost" className="px-2.5 py-1.5" title={t('Log herunterladen')} aria-label={t('Log herunterladen')} icon={<Download className="size-4" />} onClick={download} />
        <Button variant="ghost" className="px-2.5 py-1.5" title={t('Log teilen')} icon={<Share2 className="size-4" />} loading={share?.busy} onClick={shareLog}>
          <span className="hidden sm:inline">{t('Log teilen')}</span>
        </Button>
      </div>
      {share && !share.busy && (
        <div className="border-b border-line bg-surface p-3">
          {share.error ? <Alert>{share.error}</Alert> : (
            <div className="flex flex-wrap items-center gap-2 text-sm">
              <span className="text-muted">{t('Link (7 Tage gültig):')}</span>
              <a href={share.url} target="_blank" rel="noreferrer" className="min-w-0 truncate font-mono text-xs text-accent">{share.url}</a>
              <Button variant="secondary" className="px-2.5 py-1" icon={<Copy className="size-3.5" />} onClick={() => navigator.clipboard?.writeText(share.url ?? '')}>{t('Kopieren')}</Button>
              <button type="button" className="ml-auto text-muted hover:text-fg" aria-label={t('Schließen')} onClick={() => setShare(null)}><X className="size-4" /></button>
            </div>
          )}
        </div>
      )}
      {q && (
        <div className="max-h-56 overflow-y-auto border-b border-line bg-surface/60 px-3 py-2 font-mono text-xs">
          {hits.length === 0 ? <p className="text-muted">{t('Keine Treffer')}</p> : hits.slice(-500).map((l, i) => {
            const at = l.toLowerCase().indexOf(q)
            return <div key={i} className="whitespace-pre-wrap break-all">{l.slice(0, at)}<mark className="rounded bg-accent/30 text-fg">{l.slice(at, at + q.length)}</mark>{l.slice(at + q.length)}</div>
          })}
        </div>
      )}
      <div ref={el} className="h-[55vh] min-h-80 px-3 pt-3" />
      <form onSubmit={submit} className="flex items-center gap-2 border-t border-line bg-surface px-3">
        <ChevronRight className="size-4 shrink-0 text-accent" />
        <input
          value={cmd}
          onChange={(e) => setCmd(e.target.value)}
          onKeyDown={onKey}
          disabled={disabled}
          placeholder={disabled ? t('Server ist nicht gestartet') : t('Befehl eingeben … (↑/↓ für Verlauf)')}
          className="w-full bg-transparent py-3 font-mono text-sm placeholder:text-muted/60 focus:outline-none disabled:cursor-not-allowed"
          aria-label={t('Konsolenbefehl')}
        />
      </form>
    </div>
  )
}
