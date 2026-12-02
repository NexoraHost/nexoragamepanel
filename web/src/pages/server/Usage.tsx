import { useEffect, useState } from 'react'
import { ArrowUpRight, Cpu, HardDrive, MemoryStick, TrendingUp } from 'lucide-react'
import { api } from '../../api'
import { Alert, Card, CardHeader, Spinner, cx } from '../../components/ui'
import { locale, t } from '../../i18n'
import Graphs from './Graphs'

type Point = { at: string; mem: number; mem_max: number; cpu: number; disk: number }
type Usage = {
  range: '24h' | '7d'
  limits: { memory_mb: number; cpu_percent: number; disk_mb: number }
  points: Point[]
  upgrade: { recommended: boolean; url: string | null }
}

const W = 600
const H = 160

/** Zeitreihe als SVG mit Achsen und Wert beim Darüberfahren; Lücken (Server aus) werden nicht verbunden.
 *  Liegen erst wenige Messwerte vor, zeigt die Zeitachse nur diesen Abschnitt statt eines leeren Tages. */
function Chart({ points, value, limit, color, unit, range }: { points: Point[]; value: (p: Point) => number; limit: number; color: string; unit: (v: number) => string; range: '24h' | '7d' }) {
  const [hover, setHover] = useState<number | null>(null)
  const now = Date.now()
  const full = range === '7d' ? 7 * 86400e3 : 86400e3
  const gap = range === '7d' ? 2 * 3600e3 : 15 * 60e3
  const first = points.length ? Date.parse(points[0].at) : now
  const start = Math.max(now - full, Math.min(first - 5 * 60e3, now - 30 * 60e3))
  const span = now - start
  const top = Math.max(...points.map(value), 0)
  // Grenze nur einbeziehen, wenn der Verbrauch in ihre Nähe kommt – sonst wäre der Verlauf eine flache Linie am Boden.
  const showLimit = limit > 0 && top >= limit * 0.6
  const peak = Math.max(showLimit ? Math.max(limit * 1.05, top * 1.1) : top * 1.25, 1)
  const x = (at: number) => ((at - start) / span) * W
  const y = (v: number) => H - 4 - (v / peak) * (H - 12)
  const segs: string[][] = []
  let last = 0
  for (const p of points) {
    const at = Date.parse(p.at)
    if (!segs.length || at - last > gap) segs.push([])
    segs[segs.length - 1].push(`${x(at).toFixed(1)},${y(value(p)).toFixed(1)}`)
    last = at
  }
  const short = span <= 2 * 86400e3
  const fmt = (d: Date) => short ? d.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }) : d.toLocaleDateString(locale(), { weekday: 'short', day: 'numeric' })
  const ticks = [0, 0.25, 0.5, 0.75, 1].map((f) => start + f * span)
  const hp = hover != null ? points[hover] : null
  function move(e: React.MouseEvent<HTMLDivElement>) {
    const r = e.currentTarget.getBoundingClientRect()
    const at = start + ((e.clientX - r.left) / r.width) * span
    let best = -1
    let dist = Infinity
    points.forEach((p, i) => {
      const d = Math.abs(Date.parse(p.at) - at)
      if (d < dist) { dist = d; best = i }
    })
    setHover(best >= 0 && dist < gap ? best : null)
  }
  return (
    <div>
      <div className="relative">
        <div className="pointer-events-none absolute inset-y-0 left-0 flex w-11 flex-col justify-between py-1 text-[10px] tabular-nums text-muted">
          <span>{unit(peak)}</span>
          <span>{unit(peak / 2)}</span>
          <span>0</span>
        </div>
        <div className="relative ml-12" onMouseMove={move} onMouseLeave={() => setHover(null)}>
          <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="block h-40 w-full" aria-hidden>
            {[0.25, 0.5, 0.75].map((f) => <line key={f} x1={0} x2={W} y1={y(peak * f)} y2={y(peak * f)} stroke="currentColor" className="text-line" vectorEffect="non-scaling-stroke" />)}
            {showLimit && <line x1={0} x2={W} y1={y(limit)} y2={y(limit)} stroke="currentColor" strokeDasharray="4 4" className="text-bad/60" vectorEffect="non-scaling-stroke" />}
            {segs.map((pts, i) => pts.length === 1
              ? <circle key={i} cx={pts[0].split(',')[0]} cy={pts[0].split(',')[1]} r={2.5} fill={color} />
              : <g key={i}>
                  <path d={`M${pts[0].split(',')[0]},${H} L${pts.join(' L')} L${pts[pts.length - 1].split(',')[0]},${H} Z`} fill={color} fillOpacity={0.15} />
                  <path d={`M${pts.join(' L')}`} fill="none" stroke={color} strokeWidth={2} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
                </g>)}
            {hp && <line x1={x(Date.parse(hp.at))} x2={x(Date.parse(hp.at))} y1={0} y2={H} stroke="currentColor" className="text-muted" vectorEffect="non-scaling-stroke" />}
          </svg>
          {hp && (
            <div className="pointer-events-none absolute top-0 whitespace-nowrap rounded-md border border-line bg-surface px-2 py-1 text-xs shadow" style={{ left: `${(x(Date.parse(hp.at)) / W) * 100}%`, transform: x(Date.parse(hp.at)) > W / 2 ? 'translateX(calc(-100% - 6px))' : 'translateX(6px)' }}>
              <span className="font-medium tabular-nums">{unit(value(hp))}</span>
              <span className="ml-2 text-muted">{new Date(hp.at).toLocaleString(locale(), { weekday: range === '7d' ? 'short' : undefined, hour: '2-digit', minute: '2-digit' })}</span>
            </div>
          )}
        </div>
      </div>
      <div className="ml-12 mt-1 flex justify-between text-[11px] text-muted">
        {ticks.map((tk) => <span key={tk}>{fmt(new Date(tk))}</span>)}
      </div>
      {limit > 0 && <p className="ml-12 mt-1 text-[11px] text-muted">{showLimit && <span className="text-bad/80">– – – </span>}{t('Grenze')}: {unit(limit)}</p>}
    </div>
  )
}

const mb = (v: number) => v >= 1024 ? `${(v / 1024).toFixed(1)} GB` : `${Math.round(v)} MB`

type Live = Parameters<typeof Graphs>[0] & { online: boolean }

export default function UsageTab({ serverId, live }: { serverId: string; live?: Live }) {
  // Läuft der Server, zuerst die Live-Werte (alle paar Sekunden) – der Verlauf misst nur alle 5 Minuten.
  const [view, setView] = useState<'live' | '24h' | '7d'>(live?.online ? 'live' : '24h')
  const range: '24h' | '7d' = view === '7d' ? '7d' : '24h'
  const [data, setData] = useState<Usage | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    setData(null)
    api.get<Usage>(`/api/servers/${serverId}/usage?range=${range}`).then(setData).catch((e) => setError(e.message))
  }, [serverId, range])

  if (error) return <Alert>{error}</Alert>
  const pts = data?.points ?? []
  const avg = (f: (p: Point) => number) => pts.length ? pts.reduce((a, p) => a + f(p), 0) / pts.length : 0
  const cards = data && [
    { icon: <MemoryStick className="size-4" />, label: t('Arbeitsspeicher'), color: '#6d8bff', value: (p: Point) => p.mem, limit: data.limits.memory_mb, unit: mb, now: `Ø ${mb(avg((p) => p.mem))} · max ${mb(Math.max(0, ...pts.map((p) => p.mem_max)))}` },
    { icon: <Cpu className="size-4" />, label: 'CPU', color: '#34d399', value: (p: Point) => p.cpu, limit: data.limits.cpu_percent, unit: (v: number) => `${Math.round(v)} %`, now: `Ø ${avg((p) => p.cpu).toFixed(1)} %` },
    { icon: <HardDrive className="size-4" />, label: t('Speicherplatz'), color: '#f59e0b', value: (p: Point) => p.disk, limit: data.limits.disk_mb, unit: mb, now: pts.length ? mb(pts[pts.length - 1].disk) : '–' },
  ]

  return (
    <div className="space-y-4">
      {data?.upgrade.recommended && (
        <Card className="border-warn/40">
          <div className="flex flex-wrap items-center gap-4 p-5">
            <TrendingUp className="size-6 shrink-0 text-warn" />
            <div className="min-w-0 flex-1">
              <p className="font-medium">{t('Dein Server stößt an seine Grenzen')}</p>
              <p className="text-sm text-muted">{t('Der Arbeitsspeicher war in den letzten 24 Stunden fast durchgehend voll. Mehr RAM sorgt für weniger Ruckler und Abstürze.')}</p>
            </div>
            {data.upgrade.url && (
              <a href={data.upgrade.url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-2 rounded-lg bg-accent px-3.5 py-2 text-sm font-medium text-on-accent hover:bg-accent-strong">
                {t('Paket erweitern')} <ArrowUpRight className="size-4" />
              </a>
            )}
          </div>
        </Card>
      )}
      <Card>
        <CardHeader
          title={t('Verlauf')}
          subtitle={view === 'live' ? t('Aktuelle Werte, laufend aktualisiert.') : t('Gemessen alle 5 Minuten, solange der Server läuft. Mit der Maus über den Verlauf fahren zeigt die Werte.')}
          actions={
            <div className="flex rounded-lg border border-line p-0.5 text-sm">
              {(live ? (['live', '24h', '7d'] as const) : (['24h', '7d'] as const)).map((r) => (
                <button key={r} type="button" onClick={() => setView(r)} className={cx('rounded-md px-3 py-1', view === r ? 'bg-surface-2 font-medium' : 'text-muted hover:text-fg')}>
                  {r === 'live' ? t('Live') : r === '24h' ? t('24 Stunden') : t('7 Tage')}
                </button>
              ))}
            </div>
          }
        />
        {view === 'live' && live ? (
          live.online ? <div className="px-5 pb-5"><Graphs history={live.history} stats={live.stats} memoryLimit={live.memoryLimit} cpuLimit={live.cpuLimit} /></div>
            : <p className="p-5 text-sm text-muted">{t('Der Server ist aus – Live-Werte gibt es, sobald er läuft.')}</p>
        ) : !data ? <div className="p-5"><Spinner /></div> : pts.length === 0 ? (
          <p className="p-5 text-sm text-muted">{t('Noch keine Messwerte – sie erscheinen, sobald der Server eine Weile läuft.')}</p>
        ) : (
          <div className="grid gap-6 p-5 lg:grid-cols-3">
            {cards!.map((c) => (
              <div key={c.label}>
                <div className="mb-2 flex items-center justify-between gap-2 text-sm">
                  <span className="flex items-center gap-2 font-medium"><span style={{ color: c.color }}>{c.icon}</span>{c.label}</span>
                  <span className="text-xs tabular-nums text-muted">{c.now}</span>
                </div>
                <Chart points={pts} value={c.value} limit={c.limit} color={c.color} unit={c.unit} range={range} />
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  )
}
