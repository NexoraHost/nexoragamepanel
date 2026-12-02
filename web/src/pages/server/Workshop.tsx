import { useCallback, useEffect, useState } from 'react'
import { ArrowDown, ArrowUp, ExternalLink, Package, RefreshCw, Search, Trash2 } from 'lucide-react'
import { api, formatBytes } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Input, Spinner, Textarea } from '../../components/ui'
import { locale, t } from '../../i18n'

type Item = { id: string; workshop_id: string; name: string; folder: string; updated: number | null }
type Job = { running: boolean; started: string; count: number; message: string; failed: string[] } | null
type Overview =
  | { enabled: false }
  | { enabled: true; app_id: number; mode: 'steamcmd' | 'server'; login: boolean; variable: string; search: boolean; items: Item[]; job: Job; max: number }
type Hit = { id: string; title: string; bytes: number; subscriptions: number; updated: number | null; icon: string | null; installed: boolean }

const link = (id: string) => `https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`
const fmtNum = (n: number) => (n >= 1e6 ? t('{n} Mio.', { n: (n / 1e6).toFixed(1) }) : n >= 1e3 ? t('{n} Tsd.', { n: Math.round(n / 1e3) }) : String(n))

/** Steam Workshop: Mods per Link, ID oder Sammlung hinzufügen, Ladereihenfolge, aktualisieren, entfernen. */
export default function Workshop({ serverId, offline }: { serverId: string; offline: boolean }) {
  const [o, setO] = useState<Overview | null>(null)
  const [input, setInput] = useState('')
  const [busy, setBusy] = useState<string | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const [q, setQ] = useState('')
  const [hits, setHits] = useState<Hit[] | null>(null)

  const load = useCallback(() => {
    api.get<Overview>(`/api/servers/${serverId}/workshop`).then(setO).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [serverId])
  useEffect(load, [load])

  // Während des Ladens regelmäßig nachsehen (Fortschritt steht in der Konsole).
  const running = o?.enabled && o.job?.running
  useEffect(() => {
    if (!running) return
    const iv = setInterval(load, 3000)
    return () => clearInterval(iv)
  }, [running, load])

  // Suche (nur mit Steam-Schlüssel des Hosters)
  const canSearch = o?.enabled && o.search
  useEffect(() => {
    if (!canSearch) return
    setHits(null)
    const tm = setTimeout(() => {
      api.get<{ hits: Hit[] }>(`/api/servers/${serverId}/workshop/search?q=${encodeURIComponent(q)}`).then((r) => setHits(r.hits)).catch((e) => { setHits([]); setMsg({ kind: 'error', text: e.message }) })
    }, 350)
    return () => clearTimeout(tm)
  }, [q, canSearch, serverId])

  if (!o) return <Spinner />
  if (!o.enabled) return null

  const steamcmd = o.mode === 'steamcmd'
  const needsStop = steamcmd && !offline

  async function add(value: string) {
    if (!value.trim()) return
    setBusy('add')
    setMsg(null)
    try {
      const r = await api.post<{ added: number; download: boolean; skipped: { other_game: string[]; not_found: number[] } }>(`/api/servers/${serverId}/workshop`, { input: value })
      const notes: string[] = []
      if (r.skipped.other_game.length) notes.push(t('übersprungen (anderes Spiel): {list}', { list: r.skipped.other_game.join(', ') }))
      if (r.skipped.not_found.length) notes.push(t('nicht gefunden: {list}', { list: r.skipped.not_found.join(', ') }))
      setMsg({
        kind: 'ok',
        text: (r.download ? t('{n} Inhalt(e) werden geladen – den Fortschritt siehst du in der Konsole.', { n: r.added }) : t('{n} Inhalt(e) hinzugefügt – das Spiel lädt sie beim nächsten Start.', { n: r.added })) + (notes.length ? ` (${notes.join('; ')})` : ''),
      })
      setInput('')
      load()
      setHits((h) => h?.map((x) => (value.includes(x.id) ? { ...x, installed: true } : x)) ?? h)
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  async function act(key: string, fn: () => Promise<unknown>, ok?: string) {
    setBusy(key)
    setMsg(null)
    try {
      await fn()
      if (ok) setMsg({ kind: 'ok', text: ok })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  const move = (i: number, dir: -1 | 1) => {
    const ids = o.items.map((x) => x.id)
    const j = i + dir
    if (j < 0 || j >= ids.length) return
    ;[ids[i], ids[j]] = [ids[j], ids[i]]
    act(`move-${i}`, () => api.post(`/api/servers/${serverId}/workshop/order`, { ids }))
  }

  return (
    <div className="space-y-6">
      <Card>
        <CardHeader
          title={<span className="flex items-center gap-2"><Package className="size-4 text-accent" /> {t('Steam Workshop')}</span>}
          subtitle={steamcmd
            ? t('Füge Mods per Link, ID oder ganze Sammlungen hinzu. Das Panel lädt sie per SteamCMD in deinen Server.')
            : t('Füge Mods per Link, ID oder ganze Sammlungen hinzu. Das Spiel lädt sie beim nächsten Start selbst.')}
          actions={steamcmd && o.items.length > 0 ? (
            <Button variant="secondary" icon={<RefreshCw className="size-4" />} loading={busy === 'update'} disabled={!!running || needsStop} onClick={() => act('update', () => api.post(`/api/servers/${serverId}/workshop/update`), t('Alle Mods werden neu geladen – den Fortschritt siehst du in der Konsole.'))}>
              {t('Alle aktualisieren')}
            </Button>
          ) : undefined}
        />
        <div className="space-y-3 p-5">
          {o.login && <Alert kind="info">{t('Für dieses Spiel lädt Steam Workshop-Inhalte nur mit einem Steam-Konto, das das Spiel besitzt. Trage es unter Startparameter ein (STEAM_USER / STEAM_PASS, ohne Steam Guard).')}</Alert>}
          {needsStop && <Alert kind="info">{t('Workshop-Mods werden bei gestopptem Server geladen – bitte zuerst stoppen.')}</Alert>}
          {running && <Alert kind="info">{t('Lädt {n} Inhalt(e) … den Fortschritt siehst du in der Konsole.', { n: o.job!.count })}</Alert>}
          {!running && o.job?.message && <Alert kind={o.job.failed.length ? 'error' : 'ok'}>{t('Letzter Ladevorgang: {msg}', { msg: o.job.message })}{o.job.failed.length > 0 && ` – ${o.job.failed.join(', ')}`}</Alert>}
          {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
          <Textarea
            rows={3}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            placeholder={t('Workshop-Links, IDs oder eine Sammlung – mehrere durch Leerzeichen oder Zeilen getrennt')}
          />
          <div className="flex justify-end">
            <Button loading={busy === 'add'} disabled={!input.trim() || !!running || needsStop} onClick={() => add(input)}>{t('Hinzufügen')}</Button>
          </div>
          {o.variable && <p className="text-xs text-muted">{t('Die Liste landet automatisch in der Variable {v} (Startparameter).', { v: o.variable })}</p>}
        </div>
      </Card>

      {canSearch && (
        <Card>
          <CardHeader title={t('Im Workshop suchen')} />
          <div className="p-5">
            <div className="relative mb-4">
              <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted" />
              <Input className="pl-9" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('Mod suchen …')} />
            </div>
            {!hits ? <Spinner /> : hits.length === 0 ? <p className="text-sm text-muted">{t('Nichts gefunden.')}</p> : (
              <ul className="divide-y divide-line">
                {hits.map((h) => (
                  <li key={h.id} className="flex items-center gap-3 py-2.5">
                    {h.icon ? <img src={h.icon} alt="" className="size-10 shrink-0 rounded object-cover" loading="lazy" /> : <div className="size-10 shrink-0 rounded bg-surface-2" />}
                    <div className="min-w-0 flex-1">
                      <a href={link(h.id)} target="_blank" rel="noreferrer noopener" className="block truncate font-medium hover:text-accent">{h.title}</a>
                      <p className="text-xs text-muted">{formatBytes(h.bytes)} · {t('{n} Abos', { n: fmtNum(h.subscriptions) })}</p>
                    </div>
                    <Button variant={h.installed ? 'ghost' : 'secondary'} disabled={h.installed || !!running || needsStop || busy === 'add'} onClick={() => add(h.id)}>
                      {h.installed ? t('Installiert') : t('Hinzufügen')}
                    </Button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </Card>
      )}

      <Card>
        <CardHeader title={t('Installiert')} subtitle={o.items.length > 1 ? t('Reihenfolge = Ladereihenfolge (Abhängigkeiten nach oben).') : undefined} />
        {o.items.length === 0 ? (
          <Empty icon={<Package className="size-5" />} title={t('Noch keine Workshop-Mods')} text={t('Füge oben einen Link aus dem Steam Workshop ein.')} />
        ) : (
          <ul className="divide-y divide-line">
            {o.items.map((it, i) => (
              <li key={it.id} className="flex flex-wrap items-center gap-3 px-5 py-3">
                <div className="min-w-0 flex-1">
                  <a href={link(it.workshop_id)} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-1 font-medium hover:text-accent">
                    {it.name || it.workshop_id} <ExternalLink className="size-3.5" />
                  </a>
                  <p className="text-xs text-muted">
                    {it.folder ? <span className="font-mono">{it.folder}</span> : t('lädt das Spiel selbst')}
                    {it.updated ? ` · ${t('Stand {d}', { d: new Date(it.updated * 1000).toLocaleDateString(locale()) })}` : ''}
                  </p>
                </div>
                <div className="flex gap-1">
                  <Button variant="ghost" aria-label={t('Nach oben')} disabled={i === 0 || !!busy || !!running} onClick={() => move(i, -1)}><ArrowUp className="size-4" /></Button>
                  <Button variant="ghost" aria-label={t('Nach unten')} disabled={i === o.items.length - 1 || !!busy || !!running} onClick={() => move(i, 1)}><ArrowDown className="size-4" /></Button>
                  <Button variant="ghost" aria-label={t('Entfernen')} loading={busy === `rm-${it.id}`} disabled={!!running} onClick={() => act(`rm-${it.id}`, () => api.del(`/api/servers/${serverId}/workshop/${it.id}`), t('„{name}“ entfernt.', { name: it.name }))}>
                    <Trash2 className="size-4" />
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        )}
      </Card>
    </div>
  )
}
