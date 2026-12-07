import { useCallback, useEffect, useState } from 'react'
import { Link } from 'react-router'
import { Pencil, Plus, SplitSquareHorizontal, Trash2 } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Meter, Modal, Select, Spinner, Table } from '../../components/ui'
import { GameIcon } from '../../components/GameIcon'
import { t } from '../../i18n'

type Res = { memory_mb: number; cpu_percent: number; disk_mb: number; backup_limit: number; database_limit: number }
type GemVar = { env: string; name: string; description: string; default: string }
type Gem = { id: string; name: string; category: string; icon: string | null; min_memory_mb: number; variables: GemVar[] }
type Child = { id: string; name: string; limits: Res; min_memory_mb: number; template: string | null; template_icon: string | null; address: string | null }
type Overview =
  | { role: 'child'; parent: { id: string; name: string } | null }
  | {
      role: 'parent'
      limit: number
      count: number
      suspended: boolean
      own: Res
      own_min_memory_mb: number
      total: Res
      unlimited: { cpu: boolean; disk: boolean }
      minimums: { cpu_percent: number; disk_mb: number }
      children: Child[]
      gems: Gem[]
    }

const gb = (mb: number) => `${+(mb / 1024).toFixed(2)} GB`

/** Eingabe der Ressourcen eines Unterservers (RAM/Speicher in GB, CPU in %). */
function ResFields({ value, onChange, o, max }: { value: Res; onChange: (r: Res) => void; o: Extract<Overview, { role: 'parent' }>; max: Res }) {
  const set = (k: keyof Res, v: number) => onChange({ ...value, [k]: Number.isFinite(v) ? v : 0 })
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <Field label={t('RAM (GB)')} hint={t('höchstens {n}', { n: gb(max.memory_mb) })}>
        <Input type="number" min={0.125} step={0.25} value={+(value.memory_mb / 1024).toFixed(3)} onChange={(e) => set('memory_mb', Math.round(parseFloat(e.target.value) * 1024))} />
      </Field>
      {!o.unlimited.cpu && (
        <Field label={t('CPU (%)')} hint={t('100 % = ein Kern, höchstens {n} %', { n: max.cpu_percent })}>
          <Input type="number" min={o.minimums.cpu_percent} step={10} value={value.cpu_percent} onChange={(e) => set('cpu_percent', parseInt(e.target.value))} />
        </Field>
      )}
      {!o.unlimited.disk && (
        <Field label={t('Speicher (GB)')} hint={t('höchstens {n}', { n: gb(max.disk_mb) })}>
          <Input type="number" min={1} step={1} value={+(value.disk_mb / 1024).toFixed(2)} onChange={(e) => set('disk_mb', Math.round(parseFloat(e.target.value) * 1024))} />
        </Field>
      )}
      <Field label={t('Backups')} hint={t('höchstens {n}', { n: max.backup_limit })}>
        <Input type="number" min={0} value={value.backup_limit} onChange={(e) => set('backup_limit', parseInt(e.target.value))} />
      </Field>
      <Field label={t('Datenbanken')} hint={t('höchstens {n}', { n: max.database_limit })}>
        <Input type="number" min={0} value={value.database_limit} onChange={(e) => set('database_limit', parseInt(e.target.value))} />
      </Field>
    </div>
  )
}

export default function Split({ serverId, onChanged }: { serverId: string; onChanged: () => void }) {
  const [o, setO] = useState<Overview | null>(null)
  const [error, setError] = useState('')
  const [modal, setModal] = useState<{ kind: 'create' } | { kind: 'resize'; child: Child } | { kind: 'delete'; child: Child } | null>(null)
  const [form, setForm] = useState<Res>({ memory_mb: 2048, cpu_percent: 100, disk_mb: 10240, backup_limit: 0, database_limit: 0 })
  const [name, setName] = useState('')
  const [gem, setGem] = useState('')
  const [env, setEnv] = useState<Record<string, string>>({})
  const [confirm, setConfirm] = useState('')
  const [busy, setBusy] = useState(false)
  const [modalError, setModalError] = useState('')

  const load = useCallback(() => {
    api.get<Overview>(`/api/servers/${serverId}/split`).then(setO).catch((e) => setError(String(e.message ?? e)))
  }, [serverId])
  useEffect(load, [load])

  if (error) return <Alert>{error}</Alert>
  if (!o) return <Spinner />
  if (o.role === 'child') {
    return (
      <Alert kind="info">
        {t('Dieser Server ist ein Teil von')}{' '}
        {o.parent ? <Link className="font-medium underline" to={`/server/${o.parent.id}/split`}>{o.parent.name}</Link> : t('einem anderen Server')}.{' '}
        {t('RAM, CPU und Speicher verteilst du dort.')}
      </Alert>
    )
  }

  const free = o.own
  // Was dem Hauptserver mindestens bleiben muss → so viel kann ein Unterserver höchstens bekommen.
  const maxFor = (child?: Child): Res => ({
    memory_mb: free.memory_mb - o.own_min_memory_mb + (child?.limits.memory_mb ?? 0),
    cpu_percent: free.cpu_percent - o.minimums.cpu_percent + (child?.limits.cpu_percent ?? 0),
    disk_mb: free.disk_mb - o.minimums.disk_mb + (child?.limits.disk_mb ?? 0),
    backup_limit: free.backup_limit + (child?.limits.backup_limit ?? 0),
    database_limit: free.database_limit + (child?.limits.database_limit ?? 0),
  })
  const selectedGem = o.gems.find((g) => g.id === gem)
  const full = o.count >= o.limit

  const openCreate = () => {
    const first = o.gems[0]
    setGem(first?.id ?? '')
    setEnv({})
    setName('')
    setForm({
      memory_mb: Math.max(first?.min_memory_mb ?? 1024, 1024),
      cpu_percent: o.unlimited.cpu ? 0 : Math.min(100, Math.max(o.minimums.cpu_percent, Math.floor(free.cpu_percent / 2))),
      disk_mb: o.unlimited.disk ? 0 : Math.max(o.minimums.disk_mb, Math.min(10240, Math.floor(free.disk_mb / 2 / 1024) * 1024)),
      backup_limit: 0,
      database_limit: 0,
    })
    setModalError('')
    setModal({ kind: 'create' })
  }

  const submit = async () => {
    if (!modal) return
    setBusy(true)
    setModalError('')
    try {
      if (modal.kind === 'create') {
        const vars = Object.fromEntries(Object.entries(env).filter(([, v]) => v !== ''))
        await api.post(`/api/servers/${serverId}/split`, { name, template_id: gem, ...form, env: vars })
      } else if (modal.kind === 'resize') {
        await api.patch(`/api/servers/${serverId}/split/${modal.child.id}`, form)
      } else {
        await api.del(`/api/servers/${serverId}/split/${modal.child.id}?confirm=${encodeURIComponent(confirm)}`)
      }
      setModal(null)
      load()
      onChanged()
    } catch (e) {
      setModalError(String((e as Error).message ?? e))
    } finally {
      setBusy(false)
    }
  }

  const meter = (label: string, own: number, total: number, fmt: (n: number) => string) => (
    <Meter label={label} value={total - own} max={total} detail={t('{used} an Unterserver · {own} beim Hauptserver', { used: fmt(total - own), own: fmt(own) })} />
  )

  return (
    <div className="space-y-6">
      <Card>
        <CardHeader
          title={t('Server aufteilen')}
          subtitle={t('Verteile dein Paket auf mehrere Server – z. B. Lobby und Survival. Zusammen bleiben es genau die gebuchten Ressourcen.')}
          actions={
            <Button icon={<Plus className="size-4" />} onClick={openCreate} disabled={full || o.suspended || o.gems.length === 0}>
              {t('Unterserver anlegen')}
            </Button>
          }
        />
        <div className="grid gap-4 p-5 md:grid-cols-3">
          {meter(t('RAM'), o.own.memory_mb, o.total.memory_mb, gb)}
          {o.unlimited.cpu ? <p className="text-sm text-muted">{t('CPU: unbegrenzt für alle Server')}</p> : meter(t('CPU'), o.own.cpu_percent, o.total.cpu_percent, (n) => `${n} %`)}
          {o.unlimited.disk ? <p className="text-sm text-muted">{t('Speicher: unbegrenzt für alle Server')}</p> : meter(t('Speicher'), o.own.disk_mb, o.total.disk_mb, gb)}
        </div>
        <p className="px-5 pb-4 text-sm text-muted">
          {t('{count} von {limit} Unterservern', { count: o.count, limit: o.limit })}
          {o.gems.length === 0 && ` · ${t('Zurzeit ist kein Spiel für Unterserver freigegeben.')}`}
        </p>
      </Card>

      {o.children.length === 0 ? (
        <Card>
          <Empty icon={<SplitSquareHorizontal className="size-5" />} title={t('Noch keine Unterserver')} text={t('Lege einen an – RAM, CPU und Speicher werden vom Hauptserver abgezogen und lassen sich jederzeit zurückschieben.')} />
        </Card>
      ) : (
        <Card>
          <Table head={[t('Server'), t('Spiel'), t('RAM'), t('CPU'), t('Speicher'), t('Backups / DBs'), t('Adresse'), '']}>
            {o.children.map((c) => (
              <tr key={c.id}>
                <td className="px-4 py-3 font-medium">
                  <Link className="hover:underline" to={`/server/${c.id}`}>{c.name}</Link>
                </td>
                <td className="px-4 py-3">
                  <span className="inline-flex items-center gap-2"><GameIcon icon={c.template_icon} size="sm" />{c.template ?? '–'}</span>
                </td>
                <td className="px-4 py-3 tabular-nums">{gb(c.limits.memory_mb)}</td>
                <td className="px-4 py-3 tabular-nums">{o.unlimited.cpu ? '∞' : `${c.limits.cpu_percent} %`}</td>
                <td className="px-4 py-3 tabular-nums">{o.unlimited.disk ? '∞' : gb(c.limits.disk_mb)}</td>
                <td className="px-4 py-3 tabular-nums">{c.limits.backup_limit} / {c.limits.database_limit}</td>
                <td className="px-4 py-3 font-mono text-xs">{c.address ?? '–'}</td>
                <td className="px-4 py-3 text-right">
                  <div className="inline-flex gap-1">
                    <Button variant="ghost" icon={<Pencil className="size-4" />} disabled={o.suspended} onClick={() => { setForm(c.limits); setModalError(''); setModal({ kind: 'resize', child: c }) }}>{t('Ressourcen')}</Button>
                    <Button variant="ghost" icon={<Trash2 className="size-4" />} disabled={o.suspended} onClick={() => { setConfirm(''); setModalError(''); setModal({ kind: 'delete', child: c }) }} />
                  </div>
                </td>
              </tr>
            ))}
          </Table>
        </Card>
      )}

      <Modal open={modal?.kind === 'create'} onClose={() => setModal(null)} title={t('Unterserver anlegen')} wide>
        <div className="space-y-4">
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label={t('Name')}>
              <Input value={name} maxLength={64} onChange={(e) => setName(e.target.value)} placeholder={t('z. B. Lobby')} />
            </Field>
            <Field label={t('Spiel')}>
              <Select value={gem} onChange={(e) => { setGem(e.target.value); setEnv({}) }}>
                {o.gems.map((g) => <option key={g.id} value={g.id}>{g.category ? `${t(g.category)} · ` : ''}{g.name}</option>)}
              </Select>
            </Field>
          </div>
          <ResFields value={form} onChange={setForm} o={o} max={maxFor()} />
          {selectedGem && selectedGem.min_memory_mb > 128 && <p className="text-xs text-muted">{t('Dieses Spiel braucht mindestens {n} RAM.', { n: gb(selectedGem.min_memory_mb) })}</p>}
          {selectedGem && selectedGem.variables.length > 0 && (
            <details className="rounded-md border border-line p-3">
              <summary className="cursor-pointer text-sm font-medium">{t('Startparameter (optional)')}</summary>
              <div className="mt-3 grid gap-3 sm:grid-cols-2">
                {selectedGem.variables.map((v) => (
                  <Field key={v.env} label={t(v.name)} hint={v.description && t(v.description)}>
                    <Input value={env[v.env] ?? ''} placeholder={v.default} onChange={(e) => setEnv({ ...env, [v.env]: e.target.value })} />
                  </Field>
                ))}
              </div>
            </details>
          )}
          {modalError && <Alert>{modalError}</Alert>}
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setModal(null)}>{t('Abbrechen')}</Button>
            <Button loading={busy} disabled={!name.trim() || !gem} onClick={submit}>{t('Anlegen und installieren')}</Button>
          </div>
        </div>
      </Modal>

      <Modal open={modal?.kind === 'resize'} onClose={() => setModal(null)} title={modal?.kind === 'resize' ? t('Ressourcen von „{name}“', { name: modal.child.name }) : ''}>
        {modal?.kind === 'resize' && (
          <div className="space-y-4">
            <ResFields value={form} onChange={setForm} o={o} max={maxFor(modal.child)} />
            <p className="text-xs text-muted">{t('Mehr für den Unterserver wird vom Hauptserver abgezogen, weniger geht an ihn zurück. Wirkt sofort, auch im laufenden Betrieb.')}</p>
            {modalError && <Alert>{modalError}</Alert>}
            <div className="flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setModal(null)}>{t('Abbrechen')}</Button>
              <Button loading={busy} onClick={submit}>{t('Speichern')}</Button>
            </div>
          </div>
        )}
      </Modal>

      <Modal open={modal?.kind === 'delete'} onClose={() => setModal(null)} title={t('Unterserver löschen')}>
        {modal?.kind === 'delete' && (
          <div className="space-y-4">
            <Alert>{t('„{name}“ wird mit allen Dateien, Backups und Datenbanken endgültig gelöscht. Seine Ressourcen gehen an den Hauptserver zurück.', { name: modal.child.name })}</Alert>
            <Field label={t('Zur Bestätigung den Namen eingeben')}>
              <Input value={confirm} onChange={(e) => setConfirm(e.target.value)} placeholder={modal.child.name} />
            </Field>
            {modalError && <Alert>{modalError}</Alert>}
            <div className="flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setModal(null)}>{t('Abbrechen')}</Button>
              <Button variant="danger" loading={busy} disabled={confirm.trim() !== modal.child.name} onClick={submit}>{t('Endgültig löschen')}</Button>
            </div>
          </div>
        )}
      </Modal>
    </div>
  )
}
