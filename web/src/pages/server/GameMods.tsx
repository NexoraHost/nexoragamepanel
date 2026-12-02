import { useCallback, useEffect, useState } from 'react'
import { ArrowUpCircle, ChevronLeft, ChevronRight, Download, ExternalLink, Package, Puzzle, Search, ShieldCheck, Trash2 } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Input, Spinner } from '../../components/ui'
import { t } from '../../i18n'

type Overview = {
  enabled: boolean
  community: string
  loader: string | null
  browse: string
  installed: { id: string; package: string; name: string; version: string; loader: boolean; update: string | null }[]
}
type Hit = { package: string; name: string; author: string; description: string; icon: string | null; downloads: number; categories: string[]; client_only: boolean; loader: boolean; url: string }
type Result = { loader: string | null; installed: string[]; errors: string[] }

const fmtNum = (n: number) => (n >= 1e6 ? t('{n} Mio.', { n: (n / 1e6).toFixed(1) }) : n >= 1e3 ? t('{n} Tsd.', { n: Math.round(n / 1e3) }) : String(n))

/** Mods über Thunderstore – für jedes Spiel, dessen Gem eine Mod-Plattform angibt. */
export default function GameMods({ serverId }: { serverId: string }) {
  const [ov, setOv] = useState<Overview | null>(null)
  const [q, setQ] = useState('')
  const [page, setPage] = useState(1)
  const [hits, setHits] = useState<{ hits: Hit[]; total: number } | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string; details?: string[] } | null>(null)

  const load = useCallback(() => {
    api.get<Overview>(`/api/servers/${serverId}/mods`).then(setOv).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [serverId])
  useEffect(load, [load])

  useEffect(() => setPage(1), [q])
  useEffect(() => {
    setHits(null)
    const timer = setTimeout(() => {
      api.get<{ hits: Hit[]; total: number }>(`/api/servers/${serverId}/mods/search?${new URLSearchParams({ q, page: String(page) })}`)
        .then(setHits)
        .catch((e) => { setHits({ hits: [], total: 0 }); setMsg({ kind: 'error', text: e.message }) })
    }, 350)
    return () => clearTimeout(timer)
  }, [serverId, q, page])

  function report(r: Result, what: string) {
    const parts = [what]
    if (r.loader) parts.push(t('Mod-Loader {name} eingerichtet.', { name: r.loader }))
    if (r.installed.length > 1) parts.push(t('Dazu {n} benötigte Pakete.', { n: r.installed.length - 1 }))
    parts.push(t('Wirkt nach einem Neustart des Servers.'))
    setMsg({ kind: r.errors.length ? 'info' : 'ok', text: parts.join(' '), details: r.errors })
  }

  async function install(h: Hit) {
    setBusy(h.package)
    setMsg({ kind: 'info', text: t('{name} wird installiert …', { name: h.name }) })
    try {
      const r = await api.post<Result>(`/api/servers/${serverId}/mods/install`, { package: h.package })
      report(r, t('{name} installiert.', { name: h.name }))
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  async function update(i: Overview['installed'][number]) {
    setBusy(i.id)
    setMsg(null)
    try {
      const r = await api.post<Result>(`/api/servers/${serverId}/mods/${i.id}/update`)
      report(r, t('{name} aktualisiert.', { name: i.name }))
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  async function remove(i: Overview['installed'][number]) {
    if (!confirm(t('{name} entfernen?', { name: i.name }))) return
    setBusy(i.id)
    setMsg(null)
    try {
      await api.del(`/api/servers/${serverId}/mods/${i.id}`)
      setMsg({ kind: 'ok', text: t('{name} entfernt – wirkt nach einem Neustart.', { name: i.name }) })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  if (!ov) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  const installedSet = new Set(ov.installed.map((i) => i.package))
  const mods = ov.installed.filter((i) => !i.loader)
  const loader = ov.installed.find((i) => i.loader)
  const pages = hits ? Math.max(1, Math.ceil(hits.total / 20)) : 1

  return (
    <div className="space-y-4">
      {msg && (
        <Alert kind={msg.kind}>
          {msg.text}
          {msg.details && msg.details.length > 0 && <span className="mt-1 block text-xs">{msg.details.slice(0, 6).join(' · ')}</span>}
        </Alert>
      )}
      <Card>
        <CardHeader
          title={<span className="flex items-center gap-2"><Puzzle className="size-4 text-accent" /> {t('Installierte Mods')}</span>}
          subtitle={
            loader
              ? t('Mod-Loader: {name} {version}', { name: loader.name, version: loader.version })
              : ov.loader ? t('Der Mod-Loader wird beim ersten Mod automatisch eingerichtet.') : t('Mods von Thunderstore')
          }
          actions={loader?.update && <Button variant="secondary" loading={busy === loader.id} icon={<ArrowUpCircle className="size-4" />} onClick={() => update(loader)}>{t('Loader-Update: {version}', { version: loader.update })}</Button>}
        />
        {mods.length === 0 ? <p className="p-5 text-sm text-muted">{t('Noch keine Mods installiert.')}</p> : (
          <div className="divide-y divide-line">
            {mods.map((i) => (
              <div key={i.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                <div className="min-w-0">
                  <p className="font-medium">{i.name}</p>
                  <p className="truncate font-mono text-xs text-muted">{i.package} · {i.version}</p>
                </div>
                <div className="flex gap-1">
                  {i.update && <Button variant="secondary" loading={busy === i.id} icon={<ArrowUpCircle className="size-4" />} onClick={() => update(i)}>{t('Update: {version}', { version: i.update })}</Button>}
                  <Button variant="ghost" title={t('Entfernen')} disabled={busy === i.id} icon={<Trash2 className="size-4" />} onClick={() => remove(i)} />
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card>
        <CardHeader
          title={<span className="flex items-center gap-2"><Search className="size-4 text-accent" /> {t('Mods finden')}</span>}
          subtitle={<>{t('Quelle: Thunderstore')} · <a href={ov.browse} target="_blank" rel="noreferrer noopener" className="text-accent hover:underline">{t('auf Thunderstore ansehen')}</a></>}
        />
        <div className="space-y-4 p-5">
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('Mod suchen, z. B. Valheim Plus, Jotunn …')} aria-label={t('Mod suchen')} />
          <p className="flex items-start gap-2 text-xs text-muted"><ShieldCheck className="mt-0.5 size-3.5 shrink-0" />{t('Benötigte Pakete werden automatisch mitinstalliert. Mods, die nur für Spieler gedacht sind (Client-side), wirken auf dem Server meist nicht.')}</p>
          {!hits ? <Spinner /> : hits.hits.length === 0 ? (
            <Empty icon={<Package className="size-6" />} title={t('Nichts gefunden')} />
          ) : (
            <>
              <div className="grid gap-3 md:grid-cols-2">
                {hits.hits.map((h) => (
                  <div key={h.package} className="flex gap-3 rounded-lg border border-line p-3">
                    {h.icon ? <img src={h.icon} alt="" className="size-12 shrink-0 rounded-md bg-surface-2 object-cover" loading="lazy" referrerPolicy="no-referrer" /> : <div className="grid size-12 shrink-0 place-items-center rounded-md bg-surface-2"><Package className="size-5 text-muted" /></div>}
                    <div className="min-w-0 flex-1">
                      <p className="truncate font-medium">{h.name}</p>
                      <p className="truncate text-xs text-muted">{h.author} · {t('{n} Downloads', { n: fmtNum(h.downloads) })}</p>
                      <p className="line-clamp-2 text-xs text-muted">{h.description}</p>
                      <div className="mt-1 flex flex-wrap gap-1">
                        {h.client_only && <span className="rounded-sm bg-warn/10 px-1.5 py-0.5 text-[11px] text-warn">{t('nur für Spieler')}</span>}
                        {h.categories.includes('Server-side') && <span className="rounded-sm bg-ok/10 px-1.5 py-0.5 text-[11px] text-ok">{t('Server')}</span>}
                        {h.categories.includes('Modpacks') && <span className="rounded-sm bg-accent/10 px-1.5 py-0.5 text-[11px] text-accent">{t('Modpack')}</span>}
                      </div>
                      <div className="mt-2 flex flex-wrap gap-1">
                        {h.loader ? <span className="text-xs text-muted">{t('Mod-Loader – wird automatisch eingerichtet')}</span> : installedSet.has(h.package) ? (
                          <span className="text-xs text-ok">{t('installiert')}</span>
                        ) : (
                          <Button className="!px-2.5 !py-1 text-xs" icon={<Download className="size-3.5" />} loading={busy === h.package} disabled={!!busy} onClick={() => install(h)}>{t('Installieren')}</Button>
                        )}
                        <a href={h.url} target="_blank" rel="noreferrer noopener"><Button variant="ghost" className="!px-2 !py-1 text-xs" icon={<ExternalLink className="size-3.5" />} aria-label={t('Auf Thunderstore öffnen')} /></a>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
              {pages > 1 && (
                <div className="flex items-center justify-center gap-3 text-sm">
                  <Button variant="ghost" icon={<ChevronLeft className="size-4" />} disabled={page <= 1} onClick={() => setPage(page - 1)} aria-label={t('Zurück')} />
                  <span className="font-mono text-xs text-muted">{page} / {Math.min(pages, 50)}</span>
                  <Button variant="ghost" icon={<ChevronRight className="size-4" />} disabled={page >= Math.min(pages, 50)} onClick={() => setPage(page + 1)} aria-label={t('Weiter')} />
                </div>
              )}
            </>
          )}
        </div>
      </Card>
    </div>
  )
}
