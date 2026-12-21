import { useEffect, useMemo, useState, type FormEvent } from 'react'
import { ArrowRight, CheckCircle2, Search, Truck } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Field, Input, PageHeader, Select, Spinner, cx } from '../../components/ui'
import { t } from '../../i18n'

type Overview = {
  users: number
  nodes: { id: number; name: string; fqdn: string }[]
  servers: Srv[]
  files: boolean
  whmcs: number
}
type Srv = { id: number; name: string; owner: string | null; node_id: number; node: string | null; game?: string | null; memory_mb: number; disk_mb: number; suspended: boolean; imported: boolean; whmcs_service?: number | null; whmcs_linked?: boolean }
type Job = { state: 'running' | 'ok' | 'failed'; phase: string; done: number; total: number; log: string[]; errors: string[] } | null

export default function Migrate() {
  const [src, setSrc] = useState({ url: '', app_key: '', client_key: '' })
  const [ov, setOv] = useState<Overview | null>(null)
  const [nodes, setNodes] = useState<{ id: string; name: string }[]>([])
  const [map, setMap] = useState<Record<string, string>>({})
  const [picked, setPicked] = useState<number[]>([])
  // „all“: alle Server der zugeordneten Nodes · „pick“: nur die angehakten
  const [mode, setMode] = useState<'all' | 'pick'>('all')
  const [q, setQ] = useState('')
  const [nodeFilter, setNodeFilter] = useState('')
  const [gameFilter, setGameFilter] = useState('')
  const [opts, setOpts] = useState({ copy_files: true, send_mails: true, whmcs_ids: false })
  const [job, setJob] = useState<Job>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    api.get<{ id: string; name: string }[]>('/api/admin/nodes?live=0').then(setNodes).catch(() => {})
    api.get<Job>('/api/admin/migrate/status').then(setJob).catch(() => {})
  }, [])
  useEffect(() => {
    if (job?.state !== 'running') return
    const timer = setInterval(() => api.get<Job>('/api/admin/migrate/status').then(setJob).catch(() => {}), 1500)
    return () => clearInterval(timer)
  }, [job?.state])

  async function inspect(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      const o = await api.post<Overview>('/api/admin/migrate/inspect', src)
      setOv(o)
      setPicked([])
      setMode('all')
      setQ('')
      setNodeFilter('')
      setGameFilter('')
      setOpts((x) => ({ ...x, copy_files: o.files, whmcs_ids: o.whmcs > 0 }))
      setMap(Object.fromEntries(o.nodes.map((n) => [String(n.id), nodes[0]?.id ?? ''])))
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  // Server, die übernommen werden können: Node zugeordnet und noch nicht übernommen.
  const mapped = (s: Srv) => !!map[String(s.node_id)]
  const available = useMemo(() => (ov?.servers ?? []).filter((s) => !s.imported && mapped(s)), [ov, map]) // eslint-disable-line react-hooks/exhaustive-deps
  const pickedOk = picked.filter((id) => available.some((s) => s.id === id))
  const count = mode === 'all' ? available.length : pickedOk.length
  // Schon übernommene Server, die noch mit ihrem WHMCS-Dienst verknüpft werden können (nur „alle“).
  const relink = mode === 'all' && opts.whmcs_ids ? (ov?.servers ?? []).filter((s) => s.imported && s.whmcs_service && !s.whmcs_linked && mapped(s)).length : 0
  const games = useMemo(() => [...new Set((ov?.servers ?? []).map((s) => s.game).filter((g): g is string => !!g))].sort(), [ov])
  const visible = (ov?.servers ?? []).filter((s) => {
    const needle = q.trim().toLowerCase()
    return (!needle || [s.name, s.owner, s.node, s.game].some((v) => v?.toLowerCase().includes(needle)))
      && (!nodeFilter || String(s.node_id) === nodeFilter)
      && (!gameFilter || s.game === gameFilter)
  })
  const groups = (ov?.nodes ?? []).map((n) => ({ node: n, servers: visible.filter((s) => s.node_id === n.id) })).filter((g) => g.servers.length)
  const toggle = (ids: number[], on: boolean) => setPicked(on ? [...new Set([...picked, ...ids])] : picked.filter((x) => !ids.includes(x)))
  const selectable = (list: Srv[]) => list.filter((s) => !s.imported && mapped(s)).map((s) => s.id)

  async function start() {
    setError('')
    try {
      // „Alle“ schickt eine leere Liste – das Panel nimmt dann alle Server der zugeordneten Nodes.
      await api.post('/api/admin/migrate/start', { ...src, node_map: Object.fromEntries(Object.entries(map).filter(([, v]) => v)), servers: mode === 'all' ? [] : pickedOk, ...opts })
      setJob({ state: 'running', phase: 'Startet', done: 0, total: count, log: [], errors: [] })
    } catch (err) {
      setError((err as Error).message)
    }
  }

  return (
    <>
      <PageHeader title={t('Umzug von Pterodactyl')} subtitle={t('Benutzer, Eggs (als Gems), Server und ihre Dateien übernehmen – auch von Pelican. Pterodactyl bleibt unverändert; erneut ausführen überspringt bereits Übernommenes.')} />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}
      {job && (
        <Card className="mb-4">
          <CardHeader title={<span className="flex items-center gap-2">{job.state === 'running' ? <Spinner /> : <CheckCircle2 className={cx('size-4', job.state === 'ok' ? 'text-ok' : 'text-bad')} />} {t(job.phase)}</span>} subtitle={`${t('{done} von {total} Servern', { done: job.done, total: job.total })}${job.errors.length ? ` · ${job.errors.length === 1 ? t('1 Fehler') : t('{n} Fehler', { n: job.errors.length })}` : ''}`} />
          <pre className="max-h-72 overflow-y-auto whitespace-pre-wrap p-5 font-mono text-xs">{job.log.map((l) => t(l)).join('\n') || '…'}</pre>
        </Card>
      )}
      <div className="grid gap-4 xl:grid-cols-[1fr_2fr]">
        <Card>
          <CardHeader title={t('1. Verbindung')} subtitle={t('Schlüssel legst du in Pterodactyl an: Admin → Application API (lesen reicht) und als Root-Admin unter Konto → API-Zugangsdaten.')} />
          <form onSubmit={inspect} className="space-y-4 p-5">
            <Field label={t('Adresse des Pterodactyl-Panels')}><Input value={src.url} onChange={(e) => setSrc({ ...src, url: e.target.value })} placeholder="https://panel.example.com" required /></Field>
            <Field label={t('Application-API-Schlüssel')} hint={t('ptla_… – Benutzer, Nodes, Eggs, Server lesen')}><Input type="password" value={src.app_key} onChange={(e) => setSrc({ ...src, app_key: e.target.value })} required autoComplete="off" /></Field>
            <Field label={t('Client-API-Schlüssel (Root-Admin)')} hint={t('ptlc_… – nur nötig, um Dateien zu übernehmen')}><Input type="password" value={src.client_key} onChange={(e) => setSrc({ ...src, client_key: e.target.value })} autoComplete="off" /></Field>
            <div className="flex justify-end"><Button type="submit" loading={busy} icon={<ArrowRight className="size-4" />}>{t('Prüfen')}</Button></div>
          </form>
        </Card>
        {ov && (
          <Card>
            <CardHeader title={t('2. Auswahl')} subtitle={t('{servers} Server, {users} Benutzer, {nodes} Nodes gefunden', { servers: ov.servers.length, users: ov.users, nodes: ov.nodes.length })} />
            <div className="space-y-5 p-5">
              <div className="space-y-2">
                <p className="text-sm font-medium">{t('Nodes zuordnen')}</p>
                {ov.nodes.map((n) => (
                  <div key={n.id} className="grid items-center gap-2 sm:grid-cols-[1fr_auto_1fr]">
                    <span className="text-sm">{n.name} <span className="text-xs text-muted">{n.fqdn}</span></span>
                    <ArrowRight className="hidden size-4 text-muted sm:block" />
                    <Select value={map[String(n.id)] ?? ''} onChange={(e) => setMap({ ...map, [String(n.id)]: e.target.value })}>
                      <option value="">{t('nicht übernehmen')}</option>
                      {nodes.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
                    </Select>
                  </div>
                ))}
              </div>
              <div className="space-y-3">
                <p className="text-sm font-medium">{t('Welche Server?')}</p>
                <div className="grid gap-2 sm:grid-cols-2">
                  {([['all', t('Alle Server'), t('{n} Server auf den zugeordneten Nodes', { n: available.length })], ['pick', t('Bestimmte Server auswählen'), t('Einzeln, nach Node oder nach Spiel')]] as const).map(([k, label, hint]) => (
                    <button key={k} type="button" onClick={() => setMode(k)} className={cx('rounded-lg border px-3 py-2.5 text-left text-sm transition', mode === k ? 'border-accent bg-accent/10' : 'border-line hover:bg-surface-2')}>
                      <span className="font-medium">{label}</span>
                      <span className="block text-xs text-muted">{hint}</span>
                    </button>
                  ))}
                </div>
                {mode === 'pick' && (
                  <div className="space-y-2">
                    <div className="grid gap-2 sm:grid-cols-[1fr_auto_auto]">
                      <div className="relative">
                        <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
                        <Input className="pl-9" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('Suchen: Name, Besitzer, Node, Spiel')} />
                      </div>
                      <Select value={nodeFilter} onChange={(e) => setNodeFilter(e.target.value)}>
                        <option value="">{t('Alle Nodes')}</option>
                        {ov.nodes.map((n) => <option key={n.id} value={String(n.id)}>{n.name}</option>)}
                      </Select>
                      {games.length > 1 && (
                        <Select value={gameFilter} onChange={(e) => setGameFilter(e.target.value)}>
                          <option value="">{t('Alle Spiele')}</option>
                          {games.map((g) => <option key={g} value={g}>{g}</option>)}
                        </Select>
                      )}
                    </div>
                    <div className="flex items-center justify-between text-xs">
                      <span className="text-muted">{t('{n} ausgewählt', { n: pickedOk.length })}</span>
                      <span className="flex gap-3">
                        <button type="button" className="text-accent" onClick={() => toggle(selectable(visible), true)}>{t('Angezeigte auswählen')}</button>
                        <button type="button" className="text-accent" onClick={() => setPicked([])}>{t('Auswahl leeren')}</button>
                      </span>
                    </div>
                    <div className="max-h-96 overflow-y-auto rounded-lg border border-line">
                      {groups.length === 0 && <p className="px-3 py-4 text-center text-sm text-muted">{t('Keine Server gefunden.')}</p>}
                      {groups.map(({ node: n, servers }) => {
                        const ids = selectable(servers)
                        const all = ids.length > 0 && ids.every((id) => picked.includes(id))
                        return (
                          <div key={n.id}>
                            <label className="sticky top-0 z-10 flex cursor-pointer items-center gap-3 border-b border-line bg-surface-2 px-3 py-1.5 text-xs font-medium">
                              <input type="checkbox" className="accent-accent" disabled={!ids.length} checked={all} onChange={(e) => toggle(ids, e.target.checked)} />
                              <span className="flex-1">{n.name} <span className="font-normal text-muted">· {servers.length === 1 ? t('1 Server') : t('{n} Server', { n: servers.length })}</span></span>
                              {!map[String(n.id)] && <span className="font-normal text-warn">{t('Node nicht zugeordnet')}</span>}
                            </label>
                            <div className="divide-y divide-line">
                              {servers.map((s) => {
                                const can = !s.imported && mapped(s)
                                return (
                                  <label key={s.id} className={cx('flex items-center gap-3 px-3 py-2 text-sm', can ? 'cursor-pointer' : 'opacity-50')}>
                                    <input type="checkbox" className="accent-accent" disabled={!can} checked={can && picked.includes(s.id)} onChange={(e) => toggle([s.id], e.target.checked)} />
                                    <span className="min-w-0 flex-1 truncate">{s.name} <span className="text-xs text-muted">· {s.game ?? '?'} · {s.owner ?? '?'} · {s.memory_mb || '∞'} MB</span></span>
                                    {s.imported && <span className="text-xs text-ok">{t('übernommen')}</span>}
                                    {s.suspended && <span className="text-xs text-warn">{t('gesperrt')}</span>}
                                  </label>
                                )
                              })}
                            </div>
                          </div>
                        )
                      })}
                    </div>
                  </div>
                )}
                {mode === 'all' && ov.servers.some((s) => s.imported) && <p className="text-xs text-muted">{t('Bereits übernommene Server werden übersprungen.')}</p>}
              </div>
              <div className="space-y-2 text-sm">
                <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={opts.copy_files} disabled={!ov.files} onChange={(e) => setOpts({ ...opts, copy_files: e.target.checked })} /> {t('Dateien übernehmen')} {!ov.files && <span className="text-xs text-muted">{t('(Client-API-Schlüssel fehlt)')}</span>}</label>
                {ov.whmcs > 0 && <label className="flex items-start gap-2"><input type="checkbox" className="mt-1 accent-accent" checked={opts.whmcs_ids} onChange={(e) => setOpts({ ...opts, whmcs_ids: e.target.checked })} /> <span>{t('Mit WHMCS verknüpfen')} <span className="block text-xs text-muted">{t('{n} Server haben eine WHMCS-Dienstnummer aus dem Pterodactyl-Modul. Nach dem Umstellen deiner WHMCS-Produkte auf das NexoraGamePanel-Modul findet WHMCS diese Server wieder.', { n: ov.whmcs })}</span></span></label>}
                <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={opts.send_mails} onChange={(e) => setOpts({ ...opts, send_mails: e.target.checked })} /> {t('Neuen Kunden einen Link zum Passwort-Setzen schicken')} <span className="text-xs text-muted">{t('(braucht E-Mail-Versand)')}</span></label>
              </div>
              <Alert kind="info">{t('Die Server bekommen neue Adressen (Ports deiner Nodes) und bleiben gestoppt, bis du sie startest. Passwörter lassen sich aus Pterodactyl nicht übernehmen.')}</Alert>
              <div className="flex justify-end"><Button icon={<Truck className="size-4" />} disabled={(!count && !relink) || job?.state === 'running'} onClick={start}>{mode === 'all' && !count && relink ? t('{n} übernommene Server mit WHMCS verknüpfen', { n: relink }) : mode === 'all' ? t('Alle {n} Server übernehmen', { n: count }) : count === 1 ? t('1 Server übernehmen') : t('{n} Server übernehmen', { n: count })}</Button></div>
            </div>
          </Card>
        )}
      </div>
    </>
  )
}
