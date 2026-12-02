import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate } from 'react-router'
import { Clock, CornerDownLeft, HardDrive, Search as SearchIcon, Server, User, X } from 'lucide-react'
import { api } from '../api'
import { cx } from './ui'
import { GameIcon } from './GameIcon'
import { t } from '../i18n'

type ServerHit = {
  id: string
  name: string
  suspended: boolean
  address: string | null
  game: string | null
  state: string | null
  external_id?: string | null
  owner?: { id: string; username: string; email: string }
  node?: string
  icon?: string | null
}
type UserHit = { id: string; username: string; email: string; external_id: string | null; is_admin: boolean; disabled: boolean; servers: number }
type NodeHit = { id: string; name: string; public_ip: string; maintenance: boolean }
type Result = { servers: ServerHit[]; users: UserHit[]; nodes: NodeHit[]; fuzzy: boolean }

/** Ein Eintrag in der Trefferliste (auch für „Zuletzt geöffnet“). */
type Item = { key: string; kind: 'server' | 'user' | 'node'; title: string; sub: string; href: string; state?: string | null; badge?: string; icon?: string | null }

const RECENT_KEY = 'nexo:search-recent'
const STATE_DOT: Record<string, string> = { running: 'bg-ok', starting: 'bg-warn', stopping: 'bg-warn', installing: 'bg-accent', offline: 'bg-muted/50' }
const STATE_LABEL: Record<string, string> = { running: t('Online'), starting: t('Startet'), stopping: t('Stoppt'), installing: t('Installiert'), offline: t('Offline') }

function loadRecent(): Item[] {
  try {
    return JSON.parse(localStorage.getItem(RECENT_KEY) || '[]').slice(0, 6)
  } catch {
    return []
  }
}
function remember(item: Item) {
  try {
    const list = [item, ...loadRecent().filter((r) => r.key !== item.key)].slice(0, 6)
    localStorage.setItem(RECENT_KEY, JSON.stringify(list))
  } catch {
    /* privater Modus o. Ä. */
  }
}

/** Fundstellen im Text hervorheben (alle Suchwörter, ohne Groß/Klein). */
function Highlight({ text, words }: { text: string; words: string[] }) {
  if (!words.length || !text) return <>{text}</>
  const re = new RegExp(`(${words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')})`, 'gi')
  return (
    <>
      {text.split(re).map((part, i) =>
        i % 2 ? <mark key={i} className="rounded-sm bg-accent/25 px-0.5 text-fg">{part}</mark> : <span key={i}>{part}</span>,
      )}
    </>
  )
}

function toItems(r: Result, admin: boolean): Item[] {
  const servers: Item[] = r.servers.map((s) => ({
    key: `s:${s.id}`,
    kind: 'server',
    title: s.name,
    sub: [s.address, s.game, admin && s.owner?.username, admin && s.node].filter(Boolean).join(' · '),
    href: `/server/${s.id}`,
    state: s.suspended ? 'suspended' : s.state,
    badge: s.external_id ?? undefined,
    icon: s.icon,
  }))
  const users: Item[] = r.users.map((u) => ({
    key: `u:${u.id}`,
    kind: 'user',
    title: u.username,
    sub: [u.email, u.servers === 1 ? t('1 Server') : t('{n} Server', { n: u.servers }), u.is_admin && t('Admin'), u.disabled && t('gesperrt')].filter(Boolean).join(' · '),
    href: `/admin/servers?owner=${u.id}&name=${encodeURIComponent(u.username)}`,
    badge: u.external_id ?? undefined,
  }))
  const nodes: Item[] = r.nodes.map((n) => ({ key: `n:${n.id}`, kind: 'node', title: n.name, sub: [n.public_ip, n.maintenance && t('Wartung')].filter(Boolean).join(' · '), href: `/admin/nodes#node-${n.id}` }))
  return [...servers, ...users, ...nodes]
}

const ICON = { server: Server, user: User, node: HardDrive }
const GROUP = { server: t('Server'), user: t('Kunden'), node: t('Nodes') }

/**
 * Schnellsuche (Strg+K bzw. ⌘K oder „/“): Server nach Name, Adresse/Port, Kunde, E-Mail, Spiel,
 * Bestellnummer, Node; Kunden und Nodes für Admins. Tastatur: ↑ ↓ Enter, Esc schließt.
 */
export function SearchPalette({ open, onClose, admin }: { open: boolean; onClose: () => void; admin: boolean }) {
  const nav = useNavigate()
  const [q, setQ] = useState('')
  const [result, setResult] = useState<Result | null>(null)
  const [loading, setLoading] = useState(false)
  const [active, setActive] = useState(0)
  const [recent, setRecent] = useState<Item[]>([])
  const input = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const seq = useRef(0)

  useEffect(() => {
    if (!open) return
    setQ('')
    setResult(null)
    setActive(0)
    setRecent(loadRecent())
    setTimeout(() => input.current?.focus(), 0)
  }, [open])

  // Tippen → nach 120 ms suchen; veraltete Antworten werden verworfen.
  useEffect(() => {
    const query = q.trim()
    if (!query) {
      setResult(null)
      setLoading(false)
      return
    }
    setLoading(true)
    const id = ++seq.current
    const timer = setTimeout(() => {
      api
        .get<Result>(`/api/search?q=${encodeURIComponent(query)}`)
        .then((r) => id === seq.current && (setResult(r), setActive(0)))
        .catch(() => id === seq.current && setResult({ servers: [], users: [], nodes: [], fuzzy: false }))
        .finally(() => id === seq.current && setLoading(false))
    }, 120)
    return () => clearTimeout(timer)
  }, [q])

  const items = useMemo(() => (q.trim() ? (result ? toItems(result, admin) : []) : recent), [q, result, recent, admin])
  const words = useMemo(() => q.trim().toLowerCase().split(/\s+/).filter((w) => w && w !== 'gesperrt' && w !== 'suspended'), [q])

  const go = useCallback(
    (item: Item) => {
      remember(item)
      onClose()
      nav(item.href)
    },
    [nav, onClose],
  )

  useEffect(() => {
    list.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [active])

  function onKey(e: React.KeyboardEvent) {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      setActive((a) => Math.min(a + 1, items.length - 1))
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      setActive((a) => Math.max(a - 1, 0))
    } else if (e.key === 'Enter' && items[active]) {
      e.preventDefault()
      go(items[active])
    } else if (e.key === 'Escape') {
      onClose()
    }
  }

  if (!open) return null
  let lastGroup = ''
  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/60 px-3 pt-[10vh] backdrop-blur-sm" onMouseDown={onClose}>
      <div role="dialog" aria-label={t('Suche')} className="w-full max-w-2xl overflow-hidden rounded-xl border border-line bg-surface shadow-2xl" onMouseDown={(e) => e.stopPropagation()}>
        <div className="flex items-center gap-3 border-b border-line px-4">
          <SearchIcon className={cx('size-5 shrink-0', loading ? 'animate-pulse text-accent' : 'text-muted')} />
          <input
            ref={input}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={onKey}
            placeholder={admin ? t('Server, Kunde, E-Mail, IP:Port, Spiel, Bestellnummer …') : t('Server suchen – Name, Adresse, Spiel …')}
            className="h-14 flex-1 bg-transparent text-base outline-none placeholder:text-muted/70"
            aria-label={t('Suchbegriff')}
            autoComplete="off"
            spellCheck={false}
          />
          {q && (
            <button onClick={() => (setQ(''), input.current?.focus())} className="rounded p-1 text-muted hover:text-fg" aria-label={t('Leeren')}>
              <X className="size-4" />
            </button>
          )}
          <kbd className="hidden rounded border border-line px-1.5 py-0.5 text-[10px] text-muted sm:block">Esc</kbd>
        </div>

        <div ref={list} className="max-h-[60vh] overflow-y-auto p-2">
          {!q.trim() && recent.length > 0 && <p className="flex items-center gap-1.5 px-3 pb-1 pt-2 text-xs font-medium text-muted"><Clock className="size-3.5" /> {t('Zuletzt geöffnet')}</p>}
          {!q.trim() && recent.length === 0 && (
            <div className="px-3 py-6 text-sm text-muted">
              <p>{t('Tipp: Mehrere Wörter grenzen ein – z. B.')} <span className="text-fg">{t('„minecraft 25565“')}</span>{admin && <> {t('oder')} <span className="text-fg">{t('„max gesperrt“')}</span></>}.</p>
              {admin && <p className="mt-1">{t('Gefunden wird auch über Kunden-E-Mail, Bestell-/Kundennummer, Node und Server-ID.')}</p>}
            </div>
          )}
          {q.trim() && result && items.length === 0 && !loading && <p className="px-3 py-6 text-sm text-muted">{t('Nichts gefunden für „{q}“.', { q: q.trim() })}</p>}
          {q.trim() && result?.fuzzy && <p className="px-3 pb-1 pt-2 text-xs text-warn">{t('Keine genauen Treffer – ähnliche Server:')}</p>}
          {items.map((item, i) => {
            const Icon = ICON[item.kind]
            const header = q.trim() && item.kind !== lastGroup ? GROUP[item.kind] : null
            lastGroup = item.kind
            return (
              <div key={item.key}>
                {header && <p className="px-3 pb-1 pt-3 text-xs font-medium uppercase tracking-wider text-muted/70">{header}</p>}
                <button
                  data-index={i}
                  onMouseMove={() => setActive(i)}
                  onClick={() => go(item)}
                  className={cx('flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left', i === active ? 'bg-accent/10' : 'hover:bg-surface-2')}
                >
                  <span className="relative grid size-8 shrink-0 place-items-center rounded-lg bg-surface-2 text-muted">
                    {item.kind === 'server' && item.icon ? <GameIcon icon={item.icon} size="sm" /> : <Icon className="size-4" />}
                    {item.kind === 'server' && item.state && (
                      <span className={cx('absolute -right-0.5 -bottom-0.5 size-2.5 rounded-full ring-2 ring-surface', item.state === 'suspended' ? 'bg-bad' : STATE_DOT[item.state] ?? 'bg-muted/50')} />
                    )}
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="flex items-center gap-2">
                      <span className="truncate font-medium"><Highlight text={item.title} words={words} /></span>
                      {item.state === 'suspended' && <span className="shrink-0 rounded-full bg-bad/10 px-1.5 text-[11px] text-bad">{t('gesperrt')}</span>}
                      {item.kind === 'server' && item.state && item.state !== 'suspended' && <span className="shrink-0 text-[11px] text-muted">{STATE_LABEL[item.state] ?? item.state}</span>}
                      {item.badge && <span className="shrink-0 rounded bg-surface-2 px-1.5 font-mono text-[11px] text-muted">{item.badge}</span>}
                    </span>
                    {item.sub && <span className="block truncate text-xs text-muted"><Highlight text={item.sub} words={words} /></span>}
                  </span>
                  {i === active && <CornerDownLeft className="size-4 shrink-0 text-muted" />}
                </button>
              </div>
            )
          })}
        </div>
        <div className="flex items-center gap-4 border-t border-line px-4 py-2 text-[11px] text-muted">
          <span><kbd className="rounded border border-line px-1">↑</kbd> <kbd className="rounded border border-line px-1">↓</kbd> {t('auswählen')}</span>
          <span><kbd className="rounded border border-line px-1">Enter</kbd> {t('öffnen')}</span>
          <span className="ml-auto hidden sm:inline">{t('Überall:')} <kbd className="rounded border border-line px-1">{t('Strg')}</kbd> + <kbd className="rounded border border-line px-1">K</kbd></span>
        </div>
      </div>
    </div>
  )
}

/** Tastenkürzel Strg+K / ⌘K und „/“ (außerhalb von Eingabefeldern) öffnen die Suche. */
export function useSearchShortcut(open: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLElement && (e.target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(e.target.tagName) || e.target.closest('.xterm'))
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        open()
      } else if (e.key === '/' && !typing && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault()
        open()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open])
}

/** Sucheingabe in der Seitenleiste (öffnet die Schnellsuche). */
export function SearchButton({ onClick, className }: { onClick: () => void; className?: string }) {
  const mac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)
  return (
    <button onClick={onClick} className={cx('flex items-center gap-2 rounded-lg border border-line bg-bg px-3 py-2 text-sm text-muted hover:border-accent/50 hover:text-fg', className ?? 'w-full')}>
      <SearchIcon className="size-4" />
      <span className="flex-1 text-left">{t('Suchen …')}</span>
      <kbd className="rounded border border-line px-1.5 text-[10px]">{mac ? '⌘' : t('Strg')} K</kbd>
    </button>
  )
}
