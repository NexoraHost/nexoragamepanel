import { useCallback, useEffect, useState } from 'react'
import { ArrowUpCircle, Download, ExternalLink, Package, Puzzle, Search, Sparkles, Trash2 } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Modal, Select, Spinner, cx } from '../../components/ui'
import { locale, t } from '../../i18n'
import GameMods from './GameMods'
import Workshop from './Workshop'

type Ctx = { loader: string; version: string; detected?: { loader: '' | 'files' | 'gem'; version: boolean; vanilla: boolean }; sources: string[]; loaders: { plugins: string[]; mods: string[] } }
const PROXIES = ['velocity', 'bungeecord', 'waterfall']
type Hit = { source: string; id: string; name: string; author: string; description: string; icon: string | null; downloads: number; url: string }
type Ver = { id: string; name: string; date: string; file: { url: string | null; filename: string; size: number } | null }
type Installed = { id: string; source: string; project: string; name: string; version: string; filename: string; folder: string; update: string | null }
type Job = { state: 'running' | 'ok' | 'failed'; name: string; done: number; total: number; errors: string[]; message: string } | null

const SOURCE: Record<string, string> = { modrinth: 'Modrinth', hangar: 'Hangar', curseforge: 'CurseForge' }
const LOADER: Record<string, string> = { paper: 'Paper', purpur: 'Purpur', folia: 'Folia', spigot: 'Spigot', bukkit: 'Bukkit', velocity: 'Velocity', bungeecord: 'BungeeCord', waterfall: 'Waterfall', fabric: 'Fabric', forge: 'Forge', neoforge: 'NeoForge', quilt: 'Quilt' }
const fmtNum = (n: number) => (n >= 1e6 ? t('{n} Mio.', { n: (n / 1e6).toFixed(1) }) : n >= 1e3 ? t('{n} Tsd.', { n: Math.round(n / 1e3) }) : String(n))

/** Spiele mit eigener Mod-Plattform im Gem (z. B. Valheim → Thunderstore) bekommen die passende Ansicht. */
export default function Addons(props: { serverId: string; offline: boolean; canSettings: boolean }) {
  const [game, setGame] = useState<boolean | null>(null)
  const [workshop, setWorkshop] = useState<boolean | null>(null)
  useEffect(() => {
    api.get<{ enabled: boolean }>(`/api/servers/${props.serverId}/mods`).then((r) => setGame(r.enabled)).catch(() => setGame(false))
    api.get<{ enabled: boolean }>(`/api/servers/${props.serverId}/workshop`).then((r) => setWorkshop(r.enabled)).catch(() => setWorkshop(false))
  }, [props.serverId])
  if (game === null || workshop === null) return <Spinner />
  // Steam Workshop (Gem-Feld „workshop“) – bei Spielen mit beidem zusätzlich die Mod-Plattform.
  if (workshop) return <div className="space-y-6"><Workshop serverId={props.serverId} offline={props.offline} />{game && <GameMods serverId={props.serverId} />}</div>
  return game ? <GameMods serverId={props.serverId} /> : <MinecraftAddons {...props} />
}

/** Plugins & Mods für Minecraft: suchen, mit einem Klick installieren, aktualisieren, entfernen – plus Modpacks. */
function MinecraftAddons({ serverId, offline, canSettings }: { serverId: string; offline: boolean; canSettings: boolean }) {
  const [ctx, setCtx] = useState<Ctx | null>(null)
  const [loader, setLoader] = useState('')
  const [version, setVersion] = useState('')
  const [source, setSource] = useState('modrinth')
  const [kind, setKind] = useState<'addon' | 'modpack'>('addon')
  const [q, setQ] = useState('')
  const [hits, setHits] = useState<Hit[] | null>(null)
  const [installed, setInstalled] = useState<Installed[] | null>(null)
  const [picked, setPicked] = useState<Hit | null>(null)
  const [versions, setVersions] = useState<Ver[] | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const [job, setJob] = useState<Job>(null)
  const [manual, setManual] = useState(false)

  useEffect(() => {
    api.get<Ctx>(`/api/servers/${serverId}/addons/context`).then((c) => { setCtx(c); setLoader(c.loader); setVersion(c.version) }).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [serverId])
  const loadInstalled = useCallback(() => {
    api.get<Installed[]>(`/api/servers/${serverId}/addons`).then(setInstalled).catch(() => setInstalled([]))
  }, [serverId])
  useEffect(loadInstalled, [loadInstalled])

  const isMod = ctx?.loaders.mods.includes(loader) ?? false
  const params = useCallback(() => new URLSearchParams({ loader, version }), [loader, version])

  // Suche (verzögert beim Tippen)
  useEffect(() => {
    if (!loader) return
    setHits(null)
    const t = setTimeout(() => {
      const p = params()
      p.set('source', source)
      p.set('q', q)
      p.set('kind', kind === 'modpack' ? 'modpack' : '')
      api.get<{ hits: Hit[] }>(`/api/servers/${serverId}/addons/search?${p}`).then((r) => setHits(r.hits)).catch((e) => { setHits([]); setMsg({ kind: 'error', text: e.message }) })
    }, 350)
    return () => clearTimeout(t)
  }, [serverId, source, q, kind, loader, version, params])

  // Modpack-Fortschritt
  useEffect(() => {
    if (job?.state !== 'running') return
    const t = setInterval(() => api.get<Job>(`/api/servers/${serverId}/addons/modpack`).then((j) => { setJob(j); if (j?.state !== 'running') loadInstalled() }).catch(() => {}), 1500)
    return () => clearInterval(t)
  }, [job?.state, serverId, loadInstalled])

  async function open(h: Hit) {
    setPicked(h)
    setVersions(null)
    const p = params()
    p.set('source', h.source)
    p.set('project', h.id)
    p.set('kind', kind === 'modpack' ? 'modpack' : '')
    api.get<Ver[]>(`/api/servers/${serverId}/addons/versions?${p}`).then(setVersions).catch((e) => { setVersions([]); setMsg({ kind: 'error', text: e.message }) })
  }

  async function install(h: Hit, versionId?: string) {
    setBusy(h.id + (versionId ?? ''))
    setMsg(null)
    try {
      if (kind === 'modpack') {
        await api.post(`/api/servers/${serverId}/addons/modpack`, { project: h.id, version_id: versionId, loader, version })
        setJob({ state: 'running', name: h.name, done: 0, total: 0, errors: [], message: t('Lade Modpack …') })
      } else {
        const r = await api.post<{ installed: string[] }>(`/api/servers/${serverId}/addons/install`, { source: h.source, project: h.id, version_id: versionId, loader, version })
        setMsg({ kind: 'ok', text: r.installed.length > 1 ? t('{name} installiert (+ {n} benötigte) – wirkt nach einem Neustart.', { name: h.name, n: r.installed.length - 1 }) : t('{name} installiert – wirkt nach einem Neustart.', { name: h.name }) })
        loadInstalled()
      }
      setPicked(null)
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  async function act(fn: () => Promise<unknown>, ok: string) {
    setMsg(null)
    try {
      await fn()
      setMsg({ kind: 'ok', text: ok })
      loadInstalled()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    }
  }

  if (!ctx) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  const updates = installed?.filter((i) => i.update) ?? []

  return (
    <div className="space-y-4">
      {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
      {job && (
        <Alert kind={job.state === 'failed' ? 'error' : job.state === 'ok' ? 'ok' : 'info'}>
          {t('Modpack „{name}“:', { name: job.name })} {t(job.message)} {job.state === 'running' && job.total > 0 && `(${job.done} / ${job.total})`}
          {job.errors.length > 0 && <span className="mt-1 block text-xs">{job.errors.slice(0, 5).join(' · ')}</span>}
        </Alert>
      )}
      <Card>
        <CardHeader
          title={<span className="flex items-center gap-2"><Puzzle className="size-4 text-accent" /> {t('Installiert|Erweiterungen')}</span>}
          subtitle={installed && installed.length ? `${t(installed.length === 1 ? '{n} Erweiterung' : '{n} Erweiterungen', { n: installed.length })}${updates.length ? ` · ${t(updates.length === 1 ? '{n} Update verfügbar' : '{n} Updates verfügbar', { n: updates.length })}` : ''}` : t('Über diese Seite installierte Plugins und Mods')}
          actions={updates.length > 1 && <Button variant="secondary" icon={<ArrowUpCircle className="size-4" />} onClick={() => act(async () => { for (const u of updates) await api.post(`/api/servers/${serverId}/addons/${u.id}/update`) }, t('Alle aktualisiert – wirkt nach einem Neustart.'))}>{t('Alle aktualisieren')}</Button>}
        />
        {!installed ? <Spinner /> : installed.length === 0 ? <p className="p-5 text-sm text-muted">{t('Noch nichts installiert.')}</p> : (
          <div className="divide-y divide-line">
            {installed.map((i) => (
              <div key={i.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                <div className="min-w-0">
                  <p className="font-medium">{i.name} <span className="text-xs font-normal text-muted">· {SOURCE[i.source]}</span></p>
                  <p className="truncate text-xs text-muted">{i.version} · {i.folder}/{i.filename}</p>
                </div>
                <div className="flex gap-1">
                  {i.update && <Button variant="secondary" icon={<ArrowUpCircle className="size-4" />} onClick={() => act(() => api.post(`/api/servers/${serverId}/addons/${i.id}/update`), t('{name} aktualisiert – wirkt nach einem Neustart.', { name: i.name }))}>{t('Update: {version}', { version: i.update })}</Button>}
                  <Button variant="ghost" title={t('Entfernen')} icon={<Trash2 className="size-4" />} onClick={() => confirm(t('{name} entfernen?', { name: i.name })) && act(() => api.del(`/api/servers/${serverId}/addons/${i.id}`), t('{name} entfernt.', { name: i.name }))} />
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card>
        <CardHeader title={<span className="flex items-center gap-2"><Search className="size-4 text-accent" /> {t('Finden & installieren')}</span>} subtitle={t('Es werden nur Versionen angezeigt, die zu Server-Art und Spielversion passen.')} />
        <div className="space-y-4 p-5">
          {(() => {
            // Erkannt (aus den Server-Dateien oder dem Gem): nur anzeigen, auf Wunsch ändern.
            const auto = !manual && !!ctx.loader && loader === ctx.loader && version === ctx.version && (!!ctx.version || PROXIES.includes(ctx.loader))
            if (auto) return (
              <div className="grid gap-3 md:grid-cols-[1fr_9rem]">
                <div className="flex flex-wrap items-center gap-2 self-end rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm">
                  <Sparkles className="size-4 text-accent" />
                  <span>{t('Erkannt:')} <b>{LOADER[loader] ?? loader}{version ? ` ${version}` : ''}</b></span>
                  <button type="button" className="ml-auto text-xs text-accent hover:underline" onClick={() => setManual(true)}>{t('Ändern')}</button>
                </div>
                <Field label={t('Quelle')}>
                  <Select value={source} onChange={(e) => setSource(e.target.value)}>
                    {ctx.sources.filter((s) => kind === 'addon' || s === 'modrinth').map((s) => <option key={s} value={s}>{SOURCE[s]}</option>)}
                  </Select>
                </Field>
                <div className="md:col-span-2"><Field label={t('Suchen')}><Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={isMod ? t('z. B. Sodium, Create, JEI') : t('z. B. LuckPerms, EssentialsX, WorldEdit')} /></Field></div>
              </div>
            )
            return (
          <div className="grid gap-3 md:grid-cols-[10rem_8rem_1fr_9rem]">
            <Field label={t('Server-Art')}>
              <Select value={loader} onChange={(e) => setLoader(e.target.value)}>
                <option value="">{t('bitte wählen')}</option>
                <optgroup label="Plugins">{ctx.loaders.plugins.map((l) => <option key={l} value={l}>{LOADER[l] ?? l}</option>)}</optgroup>
                <optgroup label="Mods">{ctx.loaders.mods.map((l) => <option key={l} value={l}>{LOADER[l] ?? l}</option>)}</optgroup>
              </Select>
            </Field>
            <Field label={t('Spielversion')}><Input value={version} onChange={(e) => setVersion(e.target.value.trim())} placeholder={t('z. B. 1.21.4')} /></Field>
            <Field label={t('Suchen')}><Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={isMod ? t('z. B. Sodium, Create, JEI') : t('z. B. LuckPerms, EssentialsX, WorldEdit')} /></Field>
            <Field label={t('Quelle')}>
              <Select value={source} onChange={(e) => setSource(e.target.value)}>
                {ctx.sources.filter((s) => kind === 'addon' || s === 'modrinth').map((s) => <option key={s} value={s}>{SOURCE[s]}</option>)}
              </Select>
            </Field>
          </div>
            )
          })()}
          {!ctx.loader && ctx.detected?.vanilla && <p className="text-xs text-muted">{t('Dieser Server ist ein normaler Minecraft-Server (Vanilla) – der kann keine Plugins oder Mods laden. Wechsle dazu das Spiel auf Paper (Plugins) oder Fabric/NeoForge (Mods).')}</p>}
          {!ctx.loader && !ctx.detected?.vanilla && <p className="text-xs text-muted">{t('Server-Art konnte nicht erkannt werden – am besten den Server einmal starten, dann wird sie automatisch erkannt.')}</p>}
          {isMod && (
            <div className="flex gap-2 text-sm">
              {(['addon', 'modpack'] as const).map((k) => (
                <button key={k} type="button" onClick={() => { setKind(k); if (k === 'modpack') setSource('modrinth') }} className={cx('rounded-full border px-3 py-1', kind === k ? 'border-accent bg-accent/10 text-accent' : 'border-line text-muted')}>
                  {k === 'addon' ? 'Mods' : 'Modpacks'}
                </button>
              ))}
            </div>
          )}
          {!loader ? (ctx.loader ? null : <p className="text-sm text-muted">{t('Bitte die Server-Art wählen.')}</p>) : !hits ? <Spinner /> : hits.length === 0 ? (
            <Empty icon={<Package className="size-6" />} title={t('Nichts gefunden')} text={version ? t('Vielleicht gibt es noch keine Version für {version}.', { version }) : undefined} />
          ) : (
            <div className="grid gap-3 md:grid-cols-2">
              {hits.map((h) => (
                <div key={h.source + h.id} className="flex gap-3 rounded-lg border border-line p-3">
                  {h.icon ? <img src={h.icon} alt="" className="size-12 shrink-0 rounded-lg bg-surface-2 object-cover" loading="lazy" referrerPolicy="no-referrer" /> : <div className="grid size-12 shrink-0 place-items-center rounded-lg bg-surface-2"><Package className="size-5 text-muted" /></div>}
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-medium">{h.name}</p>
                    <p className="truncate text-xs text-muted">{h.author} · {t('{n} Downloads', { n: fmtNum(h.downloads) })}</p>
                    <p className="line-clamp-2 text-xs text-muted">{h.description}</p>
                    <div className="mt-2 flex flex-wrap gap-1">
                      <Button className="!px-2.5 !py-1 text-xs" icon={<Download className="size-3.5" />} loading={busy === h.id} disabled={kind === 'modpack' && (!offline || !canSettings)} onClick={() => install(h)}>{kind === 'modpack' ? t('Modpack installieren') : t('Installieren')}</Button>
                      <Button variant="ghost" className="!px-2.5 !py-1 text-xs" onClick={() => open(h)}>{t('Versionen')}</Button>
                      {h.url && <a href={h.url} target="_blank" rel="noreferrer noopener"><Button variant="ghost" className="!px-2 !py-1 text-xs" icon={<ExternalLink className="size-3.5" />} /></a>}
                    </div>
                  </div>
                </div>
              ))}
            </div>
          )}
          {kind === 'modpack' && (!offline || !canSettings) && <p className="text-xs text-muted">{!canSettings ? t('Für Modpacks brauchst du das Recht „Einstellungen“.') : t('Zum Installieren eines Modpacks den Server bitte stoppen.')}</p>}
        </div>
      </Card>

      {picked && (
        <Modal open onClose={() => setPicked(null)} title={t('{name} – Versionen', { name: picked.name })}>
          {!versions ? <Spinner /> : versions.length === 0 ? <p className="text-sm text-muted">{t('Keine Version passt zu {loader} {version}.', { loader: LOADER[loader] ?? loader, version })}</p> : (
            <div className="max-h-96 divide-y divide-line overflow-y-auto rounded-lg border border-line">
              {versions.map((v) => (
                <div key={v.id} className="flex items-center justify-between gap-3 px-3 py-2 text-sm">
                  <span className="min-w-0">
                    <span className="block truncate">{v.name}</span>
                    <span className="block text-xs text-muted">{v.date ? new Date(v.date).toLocaleDateString(locale()) : ''}{v.file && !v.file.url ? ` · ${t('nur beim Anbieter')}` : ''}</span>
                  </span>
                  <Button className="!px-2.5 !py-1 text-xs" disabled={!v.file?.url} loading={busy === picked.id + v.id} onClick={() => install(picked, v.id)}>{t('Installieren')}</Button>
                </div>
              ))}
            </div>
          )}
        </Modal>
      )}
    </div>
  )
}
