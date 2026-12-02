import { memo } from 'react'
import { ArrowDownUp, Cpu, MemoryStick } from 'lucide-react'
import { formatBytes, formatRate, type Stats } from '../../api'
import { Card } from '../../components/ui'
import { HISTORY_POINTS, type Sample } from './useServerSocket'
import { t } from '../../i18n'

type Series = { values: number[]; color: string }

const W = 300
const H = 90

/** Flächendiagramm als reines SVG – keine Chart-Bibliothek, kaum Rechenaufwand pro Messpunkt. */
const Area = memo(function Area({ series, max }: { series: Series[]; max: number }) {
  const top = Math.max(max, 1)
  const x = (i: number, n: number) => W - (n - 1 - i) * (W / (HISTORY_POINTS - 1))
  const y = (v: number) => H - 4 - (Math.min(v, top) / top) * (H - 10)
  return (
    <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="block h-24 w-full" aria-hidden>
      {series.map(({ values, color }, k) => {
        if (values.length < 2) return null
        const pts = values.map((v, i) => `${x(i, values.length).toFixed(1)},${y(v).toFixed(1)}`)
        const first = x(0, values.length).toFixed(1)
        return (
          <g key={k}>
            <path d={`M${first},${H} L${pts.join(' L')} L${W},${H} Z`} fill={color} fillOpacity={0.18} />
            <path d={`M${pts.join(' L')}`} fill="none" stroke={color} strokeWidth={1.75} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
          </g>
        )
      })}
    </svg>
  )
})

function GraphCard({ icon, label, value, children }: { icon: React.ReactNode; label: string; value: React.ReactNode; children: React.ReactNode }) {
  return (
    <Card className="overflow-hidden">
      <div className="flex items-start justify-between gap-3 px-4 pt-4">
        <div className="min-w-0">
          <p className="text-xs text-muted">{label}</p>
          <p className="truncate font-semibold tabular-nums">{value}</p>
        </div>
        <div className="rounded-lg bg-surface-2 p-2.5 text-accent">{icon}</div>
      </div>
      <div className="mt-2">{children}</div>
    </Card>
  )
}

const IN = 'var(--color-accent)'
const OUT = 'var(--color-ok)'

/** Live-Verlauf von CPU, RAM und Netzwerk (eingehend/ausgehend) des Gameservers. */
export default function Graphs({ history, stats, memoryLimit, cpuLimit }: { history: Sample[]; stats: Stats | null; memoryLimit: number; cpuLimit: number }) {
  const cpu = history.map((s) => s.cpu)
  const mem = history.map((s) => s.memory)
  const rx = history.map((s) => s.rx)
  const tx = history.map((s) => s.tx)
  const latest = history[history.length - 1]
  const netMax = Math.max(...rx, ...tx, 1024) * 1.15
  return (
    <div className="mt-4 grid gap-3 lg:grid-cols-3">
      <GraphCard icon={<Cpu className="size-4" />} label="CPU" value={`${(stats?.cpu_percent ?? 0).toFixed(1)} %`}>
        <Area series={[{ values: cpu, color: IN }]} max={cpuLimit || Math.max(...cpu, 100) * 1.15} />
      </GraphCard>
      <GraphCard icon={<MemoryStick className="size-4" />} label="RAM" value={formatBytes(stats?.memory_bytes ?? 0)}>
        <Area series={[{ values: mem, color: IN }]} max={memoryLimit} />
      </GraphCard>
      <GraphCard
        icon={<ArrowDownUp className="size-4" />}
        label={t('Eingehend / Ausgehend (seit Start)')}
        value={
          <>
            <span style={{ color: IN }}>{formatBytes(stats?.net_rx_bytes ?? 0)}</span> / <span style={{ color: OUT }}>{formatBytes(stats?.net_tx_bytes ?? 0)}</span>
            <span className="block text-xs font-normal text-muted">
              {t('Aktuell {rx} ↓ · {tx} ↑', { rx: formatRate(latest?.rx ?? 0), tx: formatRate(latest?.tx ?? 0) })}
            </span>
          </>
        }
      >
        <Area series={[{ values: rx, color: IN }, { values: tx, color: OUT }]} max={netMax} />
      </GraphCard>
    </div>
  )
}
