import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { Link } from 'react-router'
import { Activity, AlertTriangle, ArrowDown, ArrowUp, Boxes, CheckCircle2, ChevronDown, Database, Gem, HardDrive, Info, Plus, UserPlus, Users, XCircle } from 'lucide-react'
import { api, formatBytes, formatRate, formatUptime } from '../../api'
import { Alert, Button, Card, CardHeader, PageHeader, Spinner, Table, cx } from '../../components/ui'
import { locale, t } from '../../i18n'

type Counts = { nodes: number; servers: number; users: number; templates: number }
type Warning = { level: 'critical' | 'warn' | 'info'; text: string; link: string }
type NodeHealth = {
  id: string; name: string; online: boolean; maintenance: boolean; version?: string; outdated?: boolean
  servers: number; running?: number; cpus?: number
  memory?: { used_mb: number; total_mb: number; cache_mb?: number | null }; cpu_percent?: number | null; load_percent?: number
  disk?: { used_mb: number | null; total_mb: number | null }; net?: { rx_bps: number | null; tx_bps: number | null }; uptime_secs?: number | null
}
type Health = {
  panel: { version: string; mail: boolean; db_backup: { enabled: boolean; last_at: string | null; error: string | null }; disk: { total_mb: number; used_mb: number } | null; memory?: { total_mb: number; used_mb: number } | null; cpu_percent?: number | null; cpus?: number }
  nodes: NodeHealth[]
  warnings: Warning[]
}
type Point = { at: string; mem: number | null; cache?: number | null; cpu: number | null; disk: number | null; rx: number | null; tx: number | null }

const MB = 1048576
const W = 600
const H = 150

type Series = { key: keyof Point; color: string; label: string }

/** Runde Obergrenze für die Skala: Prozent in Stufen, Raten in 1-2-5-Schritten. */
function niceMax(v: number, percent: boolean) {
  if (percent) return [5, 10, 25, 50, 100].find((m) => v <= m * 0.9) ?? 100
  let m = 1024
  while (m < v * 1.15) m = m * (String(m).startsWith('2') ? 2.5 : 2)
  return m
}

/** Ein Diagramm mit eigener Skala, Gitterlinien, Fläche und Werten beim Darüberfahren. */
function Chart({ title, points, series, percent, range, note }: { title: string; points: Point[]; series: Series[]; percent: boolean; range: '24h' | '7d'; note?: string }) {
  const [hover, setHover] = useState<number | null>(null)
  const now = Date.now()
  const span = range === '7d' ? 7 * 86400e3 : 86400e3
  const times = points.map((p) => Date.parse(p.at))
  // Zeitachse ab dem ersten Messwert (sonst klebt bei neuen Nodes alles am rechten Rand).
  const from = Math.max(now - span, Math.min(...times, now) - 5 * 60e3)
  const to = now
  const gap = range === '7d' ? 2 * 3600e3 : 20 * 60e3
  const values = points.flatMap((p) => series.map((s) => p[s.key] as number | null)).filter((v): v is number => v != null)
  const max = niceMax(Math.max(0, ...values), percent)
  const x = (at: number) => ((at - from) / (to - from)) * W
  const y = (v: number) => H - (Math.min(v, max) / max) * (H - 6) - 1
  const fmtVal = (v: number | null | undefined) => (v == null ? '–' : percent ? `${v.toFixed(1)} %` : formatRate(v))
  const short = to - from <= 36 * 3600e3
  const fmtTime = (t: number) => new Date(t).toLocaleString(locale(), short ? { hour: '2-digit', minute: '2-digit' } : { weekday: 'short', hour: '2-digit', minute: '2-digit' })
  const last = [...points].reverse().find((p) => series.some((s) => p[s.key] != null))
  const hp = hover != null ? points[hover] : null

  function onMove(e: React.MouseEvent<HTMLDivElement>) {
    const r = e.currentTarget.getBoundingClientRect()
    const at = from + ((e.clientX - r.left) / r.width) * (to - from)
    let best = -1
    let dist = Infinity
    times.forEach((t, i) => { const d = Math.abs(t - at); if (d < dist) { dist = d; best = i } })
    setHover(best >= 0 && dist < gap ? best : null)
  }

  return (
    <div className="rounded-lg border border-line p-4">
      <div className="mb-3 flex flex-wrap items-baseline justify-between gap-2">
        <p className="text-sm font-medium">{title}</p>
        <div className="flex flex-wrap gap-3 text-xs">
          {series.map((s) => (
            <span key={String(s.key)} className="flex items-center gap-1.5 tabular-nums">
              <span className="inline-block size-2 rounded-full" style={{ background: s.color }} />
              {series.length > 1 && <span className="text-muted">{s.label}</span>}
              <span className="font-medium">{fmtVal((hp ?? last)?.[s.key] as number | null)}</span>
            </span>
          ))}
        </div>
      </div>
      <div className="flex gap-2">
        <div className="flex h-36 w-12 shrink-0 flex-col justify-between text-right text-[10px] tabular-nums text-muted">
          <span>{percent ? `${max} %` : formatRate(max)}</span>
          <span>{percent ? `${max / 2} %` : formatRate(max / 2)}</span>
          <span>0</span>
        </div>
        <div className="relative h-36 min-w-0 flex-1 cursor-crosshair" onMouseMove={onMove} onMouseLeave={() => setHover(null)}>
          <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="absolute inset-0 size-full" aria-hidden>
            {[0, 0.5, 1].map((f) => <line key={f} x1={0} x2={W} y1={y(max * f)} y2={y(max * f)} stroke="currentColor" className="text-line" strokeDasharray={f === 0 ? undefined : '3 4'} vectorEffect="non-scaling-stroke" />)}
            {series.map((s) => {
              const segs: [number, number][][] = []
              let lastAt = 0
              points.forEach((p, i) => {
                const v = p[s.key] as number | null
                if (v == null) { lastAt = 0; return }
                if (!segs.length || !lastAt || times[i] - lastAt > gap) segs.push([])
                segs[segs.length - 1].push([x(times[i]), y(v)])
                lastAt = times[i]
              })
              return segs.map((seg, j) => {
                const line = seg.map(([a, b]) => `${a.toFixed(1)},${b.toFixed(1)}`).join(' L')
                return (
                  <g key={`${String(s.key)}${j}`}>
                    {seg.length > 1 && <path d={`M${seg[0][0].toFixed(1)},${H} L${line} L${seg[seg.length - 1][0].toFixed(1)},${H} Z`} fill={s.color} opacity={0.12} />}
                    {seg.length > 1
                      ? <path d={`M${line}`} fill="none" stroke={s.color} strokeWidth={2} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
                      : <circle cx={seg[0][0]} cy={seg[0][1]} r={2} fill={s.color} />}
                  </g>
                )
              })
            })}
          </svg>
          {hp && (
            <>
              <div className="pointer-events-none absolute inset-y-0 w-px bg-fg/30" style={{ left: `${(x(times[hover!]) / W) * 100}%` }} />
              <div className="pointer-events-none absolute top-1 rounded-md border border-line bg-surface px-2 py-1 text-[11px] shadow-lg"
                style={x(times[hover!]) / W > 0.6 ? { right: `${100 - (x(times[hover!]) / W) * 100 + 1}%` } : { left: `${(x(times[hover!]) / W) * 100 + 1}%` }}>
                <p className="text-muted">{new Date(times[hover!]).toLocaleString(locale(), { weekday: 'short', hour: '2-digit', minute: '2-digit' })}</p>
                {series.map((s) => <p key={String(s.key)} className="tabular-nums"><span style={{ color: s.color }}>●</span> {series.length > 1 ? `${s.label}: ` : ''}{fmtVal(hp[s.key] as number | null)}</p>)}
              </div>
            </>
          )}
        </div>
      </div>
      <div className="mt-1 flex justify-between pl-14 text-[10px] text-muted">
        <span>{fmtTime(from)}</span><span>{fmtTime((from + to) / 2)}</span><span>{t('jetzt')}</span>
      </div>
      {note && <p className="mt-2 text-[11px] leading-snug text-muted">{note}</p>}
    </div>
  )
}

function NodeHistory({ id }: { id: string }) {
  const [range, setRange] = useState<'24h' | '7d'>('24h')
  const [pts, setPts] = useState<Point[] | null>(null)
  useEffect(() => {
    setPts(null)
    api.get<{ points: Point[] }>(`/api/admin/health/nodes/${id}?range=${range}`).then((r) => setPts(r.points)).catch(() => setPts([]))
  }, [id, range])
  return (
    <div className="space-y-3 pt-1">
      <div className="flex items-center justify-between gap-2">
        <p className="text-xs text-muted">{pts && pts.length > 0 && t('Messwerte alle 5 Minuten · zum Ablesen mit der Maus über ein Diagramm fahren')}</p>
        <div className="flex rounded-lg border border-line p-0.5 text-xs">
          {(['24h', '7d'] as const).map((r) => (
            <button key={r} type="button" onClick={() => setRange(r)} className={cx('rounded-md px-2.5 py-1', range === r ? 'bg-surface-2 font-medium' : 'text-muted hover:text-fg')}>{r === '24h' ? t('24 Stunden') : t('7 Tage')}</button>
          ))}
        </div>
      </div>
      {!pts ? <Spinner /> : pts.length === 0 ? <p className="text-sm text-muted">{t('Noch keine Messwerte – sie erscheinen nach einigen Minuten.')}</p> : (
        <div className="grid gap-3 lg:grid-cols-2">
          <Chart title={t('Arbeitsspeicher')} points={pts} range={range} percent
            series={pts.some((p) => p.cache != null) ? [{ key: 'mem', color: '#6d8bff', label: t('Belegt') }, { key: 'cache', color: '#94a3b8', label: t('Zwischenspeicher') }] : [{ key: 'mem', color: '#6d8bff', label: 'RAM' }]}
            note={pts.some((p) => p.cache != null) ? t('Zwischenspeicher = Dateien, die Linux im freien RAM vorhält – wird bei Bedarf sofort freigegeben. Belegt + Zwischenspeicher entspricht der RAM-Anzeige von Proxmox.') : undefined} />
          <Chart title="CPU" points={pts} range={range} percent series={[{ key: 'cpu', color: '#34d399', label: 'CPU' }]} />
          <Chart title={t('Platte')} points={pts} range={range} percent series={[{ key: 'disk', color: '#f59e0b', label: t('Platte') }]} />
          <Chart title={t('Netzwerk')} points={pts} range={range} percent={false} series={[{ key: 'rx', color: '#38bdf8', label: t('Empfangen') }, { key: 'tx', color: '#f472b6', label: t('Gesendet') }]} />
        </div>
      )}
    </div>
  )
}

/** Kleiner Balken für die Node-Tabelle. */
function Bar({ value, max, label, extra, extraLabel, title }: { value: number; max: number; label: string; extra?: number; extraLabel?: string; title?: string }) {
  const pct = max > 0 ? Math.min(100, (value / max) * 100) : 0
  const extraPct = max > 0 && extra ? Math.min(100 - pct, (extra / max) * 100) : 0
  const color = pct >= 90 ? 'bg-bad' : pct >= 75 ? 'bg-warn' : 'bg-accent'
  return (
    <div className="min-w-28" title={title}>
      <div className="mb-1 flex justify-between gap-2 text-xs tabular-nums"><span>{Math.round(pct)} %</span><span className="text-muted">{label}</span></div>
      <div className="flex h-1.5 overflow-hidden rounded-full bg-surface-2">
        <div className={cx('h-full', color)} style={{ width: `${pct}%` }} />
        {extraPct > 0 && <div className="h-full bg-muted/40" style={{ width: `${extraPct}%` }} />}
      </div>
      {extraLabel && <p className="mt-1 text-[11px] tabular-nums text-muted">{extraLabel}</p>}
    </div>
  )
}

function NodeRow({ n }: { n: NodeHealth }) {
  const [open, setOpen] = useState(false)
  const disk = n.disk?.total_mb ? n.disk : null
  return (
    <>
      <tr className={cx('border-b border-line last:border-0', n.online && 'cursor-pointer hover:bg-surface-2/40')} onClick={() => n.online && setOpen(!open)}>
        <td className="px-5 py-3">
          <div className="flex items-center gap-2">
            <span className={cx('size-2 shrink-0 rounded-full', n.online ? 'bg-ok' : 'bg-bad')} title={n.online ? t('online') : t('offline')} />
            <span className="font-medium">{n.name}</span>
            {n.maintenance && <span className="rounded-full bg-surface-2 px-2 py-0.5 text-xs text-muted">{t('Wartung')}</span>}
            {n.outdated && <Link to="/admin/settings/updates" onClick={(e) => e.stopPropagation()} className="rounded-full bg-warn/10 px-2 py-0.5 text-xs text-warn hover:bg-warn/20">{t('Update verfügbar')}</Link>}
          </div>
          <p className="mt-0.5 pl-4 text-xs text-muted">{n.online ? `v${n.version} · ${t('läuft seit {t}', { t: formatUptime(n.uptime_secs ?? 0) })}` : t('nicht erreichbar')}</p>
        </td>
        <td className="px-5 py-3 text-sm tabular-nums">{n.online ? `${n.running ?? 0} / ${n.servers}` : n.servers}</td>
        <td className="px-5 py-3">{n.online && n.memory ? (
          <Bar value={n.memory.used_mb} max={n.memory.total_mb} label={formatBytes(n.memory.total_mb * MB)} extra={n.memory.cache_mb ?? undefined}
            extraLabel={n.memory.cache_mb != null ? t('{used} belegt · {cache} Cache', { used: formatBytes(n.memory.used_mb * MB), cache: formatBytes(n.memory.cache_mb * MB) }) : undefined}
            title={n.memory.cache_mb != null ? t('Belegt: {used} – von Programmen genutzt. Zwischenspeicher: {cache} – Dateien im freien RAM, wird bei Bedarf sofort frei. Zusammen: {sum} (so zeigt es Proxmox).', { used: formatBytes(n.memory.used_mb * MB), cache: formatBytes(n.memory.cache_mb * MB), sum: formatBytes((n.memory.used_mb + n.memory.cache_mb) * MB) }) : undefined} />
        ) : '–'}</td>
        <td className="px-5 py-3">{n.online && n.cpu_percent != null ? <Bar value={n.cpu_percent} max={100} label={n.cpus ? t('{n} Kerne', { n: n.cpus }) : 'CPU'} /> : '–'}</td>
        <td className="px-5 py-3">{n.online && disk ? <Bar value={disk.used_mb ?? 0} max={disk.total_mb ?? 1} label={formatBytes((disk.total_mb ?? 0) * MB)} /> : '–'}</td>
        <td className="px-5 py-3 text-xs tabular-nums">
          {n.online ? (
            <span className="flex flex-col gap-0.5">
              <span className="flex items-center gap-1"><ArrowDown className="size-3 text-[#38bdf8]" />{n.net?.rx_bps == null ? '…' : formatRate(n.net.rx_bps)}</span>
              <span className="flex items-center gap-1"><ArrowUp className="size-3 text-[#f472b6]" />{n.net?.tx_bps == null ? '…' : formatRate(n.net.tx_bps)}</span>
            </span>
          ) : '–'}
        </td>
        <td className="px-3 py-3 text-muted">{n.online && <ChevronDown className={cx('size-4 transition-transform', open && 'rotate-180')} />}</td>
      </tr>
      {open && (
        <tr className="border-b border-line">
          <td colSpan={7} className="px-5 pb-4"><NodeHistory id={n.id} /></td>
        </tr>
      )}
    </>
  )
}

const ICON = { critical: <XCircle className="size-4 shrink-0 text-bad" />, warn: <AlertTriangle className="size-4 shrink-0 text-warn" />, info: <Info className="size-4 shrink-0 text-muted" /> }

function Stat({ to, icon, label, value, sub }: { to: string; icon: ReactNode; label: string; value: number; sub?: string }) {
  return (
    <Link to={to} className="flex items-center gap-3 bg-surface px-5 py-4 transition-colors hover:bg-surface-2">
      <div className="rounded-lg bg-accent/10 p-2 text-accent">{icon}</div>
      <div className="min-w-0">
        <p className="text-xs text-muted">{label}</p>
        <p className="flex items-baseline gap-2"><span className="text-xl font-semibold tabular-nums">{value}</span>{sub && <span className="truncate text-xs text-muted">{sub}</span>}</p>
      </div>
    </Link>
  )
}

function Fact({ label, children, tone }: { label: string; children: ReactNode; tone?: 'ok' | 'warn' | 'bad' }) {
  return (
    <div className="min-w-0">
      <p className="text-xs text-muted">{label}</p>
      <p className={cx('truncate text-sm font-medium', tone === 'ok' && 'text-ok', tone === 'warn' && 'text-warn', tone === 'bad' && 'text-bad')}>{children}</p>
    </div>
  )
}

export default function Overview() {
  const [c, setC] = useState<Counts | null>(null)
  const [h, setH] = useState<Health | null>(null)
  const [err, setErr] = useState('')
  const [showInfo, setShowInfo] = useState(false)
  const load = useCallback(() => {
    api.get<Counts>('/api/admin/overview').then(setC).catch(() => {})
    api.get<Health>('/api/admin/health').then(setH).catch((e) => setErr(e.message))
  }, [])
  useEffect(() => {
    load()
    // Nur bei sichtbarem Tab (fragt sonst alle 30 s jede Node); beim Zurückkehren sofort.
    const timer = setInterval(() => { if (!document.hidden) load() }, 30000)
    const onShow = () => { if (!document.hidden) load() }
    document.addEventListener('visibilitychange', onShow)
    return () => { clearInterval(timer); document.removeEventListener('visibilitychange', onShow) }
  }, [load])
  if (!c) return <Spinner />
  const critical = h?.warnings.filter((w) => w.level === 'critical') ?? []
  const warns = h?.warnings.filter((w) => w.level === 'warn') ?? []
  const infos = h?.warnings.filter((w) => w.level === 'info') ?? []
  const problems = [...critical, ...warns]
  const online = h?.nodes.filter((n) => n.online).length ?? 0
  const running = h?.nodes.reduce((sum, n) => sum + (n.running ?? 0), 0) ?? 0
  const db = h?.panel.db_backup
  const status = !h ? null : critical.length
    ? { tone: 'bad', text: critical.length === 1 ? t('1 kritisches Problem') : t('{n} kritische Probleme', { n: critical.length }), icon: <XCircle className="size-4" /> }
    : warns.length
      ? { tone: 'warn', text: warns.length === 1 ? t('1 Punkt braucht Aufmerksamkeit') : t('{n} Punkte brauchen Aufmerksamkeit', { n: warns.length }), icon: <AlertTriangle className="size-4" /> }
      : { tone: 'ok', text: t('Alles in Ordnung'), icon: <CheckCircle2 className="size-4" /> }
  return (
    <>
      <PageHeader
        title={t('Übersicht')}
        subtitle={status && (
          <span className={cx('inline-flex items-center gap-1.5 font-medium', status.tone === 'ok' && 'text-ok', status.tone === 'warn' && 'text-warn', status.tone === 'bad' && 'text-bad')}>
            {status.icon}{status.text}<span className="font-normal text-muted">· {t('aktualisiert sich alle 30 Sekunden')}</span>
          </span>
        )}
        actions={
          <>
            <Link to="/admin/users"><Button variant="secondary" icon={<UserPlus className="size-4" />}>{t('Benutzer anlegen')}</Button></Link>
            <Link to="/admin/servers"><Button icon={<Plus className="size-4" />}>{t('Server anlegen')}</Button></Link>
          </>
        }
      />

      <Card className="grid gap-px overflow-hidden bg-line sm:grid-cols-2 xl:grid-cols-4">
        <Stat to="/admin/servers" icon={<Boxes className="size-5" />} label={t('Server')} value={c.servers} sub={h ? t('{n} laufen', { n: running }) : undefined} />
        <Stat to="/admin/nodes" icon={<HardDrive className="size-5" />} label={t('Nodes')} value={c.nodes} sub={h ? t('{n} online', { n: online }) : undefined} />
        <Stat to="/admin/users" icon={<Users className="size-5" />} label={t('Benutzer')} value={c.users} />
        <Stat to="/admin/templates" icon={<Gem className="size-5" />} label={t('Gems')} value={c.templates} />
      </Card>

      {c.nodes === 0 && (
        <Card className="mt-6 p-5 text-sm">
          <p className="font-medium">{t('Erste Schritte')}</p>
          <ol className="mt-2 list-decimal space-y-1 pl-5 text-muted">
            <li>{t('Unter')} <Link className="text-accent" to="/admin/nodes">{t('Nodes')}</Link> {t('einen Node verbinden und Ports hinzufügen.')}</li>
            <li>{t('Unter')} <Link className="text-accent" to="/admin/templates">{t('Gems')}</Link> {t('Spiele importieren (Pterodactyl-Eggs funktionieren direkt).')}</li>
            <li>{t('Unter')} <Link className="text-accent" to="/admin/servers">{t('Alle Server')}</Link> {t('den ersten Server anlegen.')}</li>
          </ol>
        </Card>
      )}
      {err && <div className="mt-6"><Alert>{err}</Alert></div>}

      {h && (
        <>
          {(problems.length > 0 || infos.length > 0) && (
            <Card className="mt-6">
              {problems.length > 0 && (
                <ul className="divide-y divide-line">
                  {problems.map((w, i) => (
                    <li key={i}>
                      <Link to={w.link} className="flex items-center gap-3 px-5 py-3 text-sm hover:bg-surface-2/50">
                        {ICON[w.level]}<span className="flex-1">{t(w.text)}</span><span className="shrink-0 text-xs text-accent">{t('Ansehen')} →</span>
                      </Link>
                    </li>
                  ))}
                </ul>
              )}
              {infos.length > 0 && (
                <div className={cx(problems.length > 0 && 'border-t border-line')}>
                  <button type="button" onClick={() => setShowInfo(!showInfo)} className="flex w-full items-center gap-2 px-5 py-2.5 text-xs text-muted hover:text-fg">
                    <Info className="size-3.5" />{infos.length === 1 ? t('1 Hinweis') : t('{n} Hinweise', { n: infos.length })}
                    <ChevronDown className={cx('ml-auto size-3.5 transition-transform', showInfo && 'rotate-180')} />
                  </button>
                  {showInfo && (
                    <ul className="divide-y divide-line border-t border-line">
                      {infos.map((w, i) => (
                        <li key={i}><Link to={w.link} className="flex items-center gap-3 px-5 py-2.5 text-sm text-muted hover:bg-surface-2/50">{ICON.info}{t(w.text)}</Link></li>
                      ))}
                    </ul>
                  )}
                </div>
              )}
            </Card>
          )}

          <Card className="mt-6">
            <CardHeader title={<span className="flex items-center gap-2"><Activity className="size-4 text-accent" />{t('Nodes')}</span>} subtitle={t('Echte Auslastung – zum Verlauf eine Zeile anklicken')} actions={<Link to="/admin/nodes" className="text-sm text-accent hover:underline">{t('Verwalten')}</Link>} />
            {h.nodes.length === 0 ? <p className="p-5 text-sm text-muted">{t('Noch kein Node verbunden.')}</p> : (
              <Table head={[t('Node'), t('Server'), t('RAM'), 'CPU', t('Platte'), t('Netz'), '']}>
                {h.nodes.map((n) => <NodeRow key={n.id} n={n} />)}
              </Table>
            )}
          </Card>

          <Card className="mt-6">
            <CardHeader title={t('Panel-Server')} subtitle={t('Der Server, auf dem dieses Panel läuft')} />
            <div className="grid gap-4 border-b border-line p-5 sm:grid-cols-3">
              {h.panel.memory ? <Bar value={h.panel.memory.used_mb} max={h.panel.memory.total_mb} label={`RAM ${formatBytes(h.panel.memory.total_mb * MB)}`} /> : <span />}
              {h.panel.cpu_percent != null ? <Bar value={h.panel.cpu_percent} max={100} label={h.panel.cpus ? t('CPU · {n} Kerne', { n: h.panel.cpus }) : 'CPU'} /> : <span />}
              {h.panel.disk ? <Bar value={h.panel.disk.used_mb} max={h.panel.disk.total_mb} label={`${t('Platte')} ${formatBytes(h.panel.disk.total_mb * MB)}`} /> : <span />}
            </div>
            <div className="grid gap-4 p-5 sm:grid-cols-3">
              <Fact label={t('Version')}>v{h.panel.version}</Fact>
              <Fact label={t('Datenbank-Sicherung')} tone={db?.error ? 'bad' : !db?.enabled ? 'warn' : undefined}>
                <Database className="mr-1 inline size-3.5" />{!db?.enabled ? t('aus') : db.error ? t('fehlgeschlagen') : db.last_at ? new Date(db.last_at).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' }) : t('noch keine')}
              </Fact>
              <Fact label={t('E-Mail-Versand')} tone={h.panel.mail ? undefined : 'warn'}>{h.panel.mail ? t('eingerichtet') : t('nicht eingerichtet')}</Fact>
            </div>
          </Card>
        </>
      )}
    </>
  )
}
