import { useEffect, useState } from 'react'
import { ArrowRightLeft } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Field, Select, Spinner } from '../../components/ui'
import { t } from '../../i18n'
import { CPU_CLASSES, CPU_LABEL, type CpuClass } from './cpu'

type NodeInfo = { id: string; name: string; memory_mb: number; maintenance?: boolean; overbook?: { capacity_mb: number }; memory_used_mb?: number; cpu?: { class: CpuClass } }
type Job = { state: 'running' | 'ok' | 'failed'; step: string; error: string | null; from: string; to: string } | null

/** Server auf einen anderen Node umziehen (mit Fortschritt). */
export function TransferForm({ serverId, currentNode, memoryMb, onDone }: { serverId: string; currentNode: string; memoryMb: number; onDone: () => void }) {
  const [nodes, setNodes] = useState<NodeInfo[] | null>(null)
  const [allNodes, setAllNodes] = useState<NodeInfo[]>([])
  const [target, setTarget] = useState('')
  const [mode, setMode] = useState<'class' | 'node'>('node')
  const [cls, setCls] = useState<CpuClass | ''>('')
  const [classes, setClasses] = useState(false)
  const [job, setJob] = useState<Job>(null)
  const [error, setError] = useState('')

  useEffect(() => {
    api.get<NodeInfo[]>('/api/admin/nodes?live=0').then((n) => { setAllNodes(n.filter((x) => !x.maintenance || x.name === currentNode)); setNodes(n.filter((x) => x.name !== currentNode && !x.maintenance)) }).catch((e) => setError(e.message))
    api.get<Job>(`/api/admin/servers/${serverId}/transfer`).then((j) => j?.state === 'running' && setJob(j)).catch(() => {})
    api.get<{ settings: { enabled: boolean } }>('/api/admin/settings/cpu').then((c) => { setClasses(c.settings.enabled); if (c.settings.enabled) setMode('class') }).catch(() => {})
  }, [serverId, currentNode])

  useEffect(() => {
    if (job?.state !== 'running') return
    const timer = setInterval(() => api.get<Job>(`/api/admin/servers/${serverId}/transfer`).then((j) => { setJob(j); if (j?.state === 'ok') onDone() }).catch(() => {}), 1500)
    return () => clearInterval(timer)
  }, [job?.state, serverId, onDone])

  async function start() {
    setError('')
    try {
      const r = await api.post<{ from: string; to: string; moved?: boolean }>(`/api/admin/servers/${serverId}/transfer`, mode === 'class' ? { cpu_class: cls } : { node_id: target })
      // Node gehört schon zur Klasse: nur umgebucht, kein Umzug.
      if (r.moved === false) { setJob({ state: 'ok', step: 'CPU-Klasse umgestellt – der Node gehört schon zu dieser Klasse', error: null, from: r.from, to: r.to }); onDone(); return }
      setJob({ state: 'running', step: 'Vorbereiten', error: null, from: r.from, to: r.to })
    } catch (e) {
      setError((e as Error).message)
    }
  }

  if (job) {
    return (
      <div className="space-y-3">
        <Alert kind={job.state === 'failed' ? 'error' : job.state === 'ok' ? 'ok' : 'info'}>
          {job.from} → {job.to}: {t(job.step)}{job.error ? ` (${job.error})` : ''}
        </Alert>
        {job.state === 'running' && <div className="flex items-center gap-2 text-sm text-muted"><Spinner /> {t('Läuft – das Fenster kann offen bleiben oder geschlossen werden.')}</div>}
      </div>
    )
  }
  if (!nodes) return error ? <Alert>{error}</Alert> : <Spinner />
  return (
    <div className="space-y-4">
      {error && <Alert>{error}</Alert>}
      <Alert kind="info">{t('Der Server wird kurz gestoppt, mit allen Dateien und lokalen Backups auf den neuen Node gebracht und dort wieder gestartet (falls er lief).')} <b>{t('Die Adresse (IP/Port) ändert sich')}</b> {t('– der Kunde bekommt sie automatisch per Benachrichtigung. Klappt etwas nicht, bleibt alles auf dem alten Node.')}</Alert>
      {classes && (
        <div className="grid grid-cols-2 gap-2">
          {([['class', t('In CPU-Klasse'), t('Panel wählt den besten Node, Klasse wird umgestellt')], ['node', t('Bestimmter Node'), t('Ziel selbst auswählen')]] as const).map(([m, title, d]) => (
            <button key={m} type="button" onClick={() => setMode(m)} className={`rounded-lg border px-3 py-2.5 text-left text-sm ${mode === m ? 'border-accent bg-accent/10' : 'border-line hover:border-accent/40'}`}>
              <span className="block font-medium">{title}</span>
              <span className="block text-xs text-muted">{d}</span>
            </button>
          ))}
        </div>
      )}
      {mode === 'class' ? (
        <Field label={t('Ziel-Klasse')} hint={t('Upgrade oder Downgrade – der Server läuft danach auf einem Node dieser Klasse.')}>
          <Select value={cls} onChange={(e) => setCls(e.target.value as CpuClass)}>
            <option value="">{t('bitte wählen')}</option>
            {CPU_CLASSES.map((c) => {
              // Der aktuelle Node zählt mit: gehört er zur Klasse, wird nur umgebucht.
              const n = allNodes.filter((x) => x.cpu?.class === c).length
              return <option key={c} value={c} disabled={n === 0}>{CPU_LABEL[c]}{` – ${n === 1 ? t('1 Node') : t('{n} Nodes', { n })}`}</option>
            })}
          </Select>
        </Field>
      ) : (
      <Field label={t('Neuer Node')}>
        <Select value={target} onChange={(e) => setTarget(e.target.value)}>
          <option value="">{t('bitte wählen')}</option>
          {nodes.map((n) => {
            const free = (n.overbook?.capacity_mb ?? n.memory_mb) - (n.memory_used_mb ?? 0)
            return <option key={n.id} value={n.id} disabled={free < memoryMb && n.memory_used_mb !== undefined}>{n.name}{n.cpu?.class && classes ? ` (${CPU_LABEL[n.cpu.class]})` : ''}{n.memory_used_mb !== undefined ? ` – ${t('{n} MB frei', { n: free })}` : ''}</option>
          })}
        </Select>
      </Field>
      )}
      <div className="flex justify-end"><Button icon={<ArrowRightLeft className="size-4" />} disabled={mode === 'class' ? !cls : !target} onClick={start}>{t('Umziehen')}</Button></div>
    </div>
  )
}
