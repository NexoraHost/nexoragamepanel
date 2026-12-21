import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react'
import { Link, useSearchParams } from 'react-router'
import { ArrowRightLeft, Boxes, Lock, Plus, Search, SlidersHorizontal, Trash2, Unlock, X } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, Empty, Field, Input, Modal, PageHeader, Select, Spinner, Table, cx } from '../../components/ui'
import { CPU_BADGE, CPU_CLASSES, CPU_LABEL, type CpuClass, type CpuSettings } from './cpu'
import { GameIcon } from '../../components/GameIcon'
import { t } from '../../i18n'
import { TransferForm } from './transfer'

function DeleteForm({ row, onDone }: { row: { id: string; name: string }; onDone: (msg: string) => void }) {
  const [days, setDays] = useState<number | null>(null)
  const [purge, setPurge] = useState(false)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    api.get<{ days: number }>('/api/admin/trash/settings').then((r) => setDays(r.days)).catch(() => setDays(0))
  }, [])
  const final = purge || days === 0
  async function submit() {
    setBusy(true)
    setError('')
    try {
      await api.del(`/api/admin/servers/${row.id}${purge ? '?purge=true' : ''}`)
      onDone(final ? t('„{name}“ endgültig gelöscht.', { name: row.name }) : t('„{name}“ liegt jetzt im Papierkorb ({n} Tage wiederherstellbar).', { name: row.name, n: days ?? 0 }))
    } catch (e) {
      setError((e as Error).message)
      setBusy(false)
    }
  }
  if (days === null) return <Spinner />
  return (
    <div className="space-y-4">
      {error && <Alert>{error}</Alert>}
      {days > 0 ? (
        <p className="text-sm">{t('Der Server wird beendet und verschwindet für den Kunden. Im Papierkorb bleibt er {n} Tage samt Dateien, Backups und Datenbanken wiederherstellbar.', { n: days })}</p>
      ) : (
        <Alert>{t('Der Papierkorb ist ausgeschaltet: ALLE Dateien, Backups und Datenbanken werden sofort gelöscht.')}</Alert>
      )}
      {days > 0 && (
        <label className="flex cursor-pointer items-start gap-2 text-sm">
          <input type="checkbox" className="mt-0.5 accent-accent" checked={purge} onChange={(e) => setPurge(e.target.checked)} />
          <span>{t('Sofort endgültig löschen (nicht in den Papierkorb)')}</span>
        </label>
      )}
      <div className="flex justify-end">
        <Button variant="danger" icon={<Trash2 className="size-4" />} loading={busy} onClick={submit}>{final ? t('Endgültig löschen') : t('In den Papierkorb')}</Button>
      </div>
    </div>
  )
}

type Row = { id: string; name: string; owner: string; node: string; image: string; memory_mb: number; cpu_percent: number; disk_mb: number; backup_limit?: number; database_limit?: number; backup_size_mb?: number; suspended: boolean; address: string | null; cpu_class: CpuClass | null; external_id?: string | null; template_icon?: string | null; parent_id?: string | null; split_limit?: number; additional_ports?: number; package?: { memory_mb: number; cpu_percent: number; disk_mb: number; backup_limit: number; database_limit: number; children: number } }
type Tpl = { id: string; name: string; category: string; images: { label: string; image: string }[]; variables: { name: string; env: string; default: string; description: string }[] }
type Opt = { id: string; name?: string; username?: string; online?: boolean; cpu?: { class: CpuClass } }

/** Ressourcen ändern – wirkt bei laufenden Servern sofort, ohne Neustart. */
function EditForm({ row, onDone }: { row: Row; onDone: () => void }) {
  // Aufgeteilter Server: Werte sind das Gesamtpaket (Hauptserver + Unterserver), wie gebucht.
  const pkg = row.package
  const child = !!row.parent_id
  const [f, setF] = useState({
    name: row.name,
    memory_mb: pkg?.memory_mb ?? row.memory_mb,
    cpu_percent: pkg?.cpu_percent ?? row.cpu_percent,
    disk_mb: pkg?.disk_mb ?? row.disk_mb,
    backup_limit: pkg?.backup_limit ?? row.backup_limit ?? 3,
    database_limit: pkg?.database_limit ?? row.database_limit ?? 1,
    backup_size_mb: row.backup_size_mb ?? 0,
    split_limit: row.split_limit ?? 0,
    additional_ports: row.additional_ports ?? 0,
    external_id: row.external_id ?? '',
  })
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const num = (k: keyof typeof f) => (e: React.ChangeEvent<HTMLInputElement>) => setF({ ...f, [k]: Number(e.target.value) })
  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      await api.patch(`/api/admin/servers/${row.id}`, child ? { name: f.name, backup_size_mb: f.backup_size_mb, external_id: f.external_id } : f)
      onDone()
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <form onSubmit={submit} className="space-y-4">
      {error && <Alert>{error}</Alert>}
      <Field label={t('Name')}><Input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} required maxLength={64} /></Field>
      <Field label={t('Externe ID (Shop)')} hint={t('Damit findet dein Shop den Server, z. B. whmcs-service-123 für den WHMCS-Dienst 123. Leer = keine.')}>
        <Input value={f.external_id} onChange={(e) => setF({ ...f, external_id: e.target.value })} maxLength={128} placeholder="whmcs-service-123" />
      </Field>
      {child && <Alert kind="info">{t('Das ist ein Unterserver. Seine Ressourcen kommen aus dem Paket des Hauptservers – dort (oder vom Kunden unter „Aufteilen“) ändern.')}</Alert>}
      {pkg && <Alert kind="info">{t('Aufgeteilter Server mit {n} Unterservern: Die Werte sind das Gesamtpaket. Der Hauptserver bekommt, was die Unterserver nicht nutzen.', { n: pkg.children })}</Alert>}
      {!child && <>
      <div className="grid gap-4 sm:grid-cols-3">
        <Field label={t('RAM (MB)')}><Input type="number" min={128} value={f.memory_mb} onChange={num('memory_mb')} required /></Field>
        <Field label={t('CPU (%)')} hint={t('100 = 1 Kern, 0 = unbegrenzt (nur wenn erlaubt)')}><Input type="number" min={0} value={f.cpu_percent} onChange={num('cpu_percent')} required /></Field>
        <Field label={t('Speicher (MB)')} hint={t('0 = unbegrenzt')}><Input type="number" min={0} value={f.disk_mb} onChange={num('disk_mb')} required /></Field>
      </div>
      <div className={cx('grid gap-4', (row.backup_size_mb ?? 0) > 0 ? 'sm:grid-cols-3' : 'sm:grid-cols-2')}>
        <Field label={t('Backups')} hint={t('Anzahl im Paket')}><Input type="number" min={0} max={1000} value={f.backup_limit} onChange={num('backup_limit')} required /></Field>
        <Field label={t('Datenbanken')} hint={t('Anzahl im Paket')}><Input type="number" min={0} max={1000} value={f.database_limit} onChange={num('database_limit')} required /></Field>
        {/* Backups werden über die Anzahl begrenzt. Eine alte Speichergrenze bleibt nur sichtbar, damit man sie auf 0 setzen kann. */}
        {(row.backup_size_mb ?? 0) > 0 && <Field label={t('Backup-Speicher (MB)')} hint={t('Ältere Einstellung – 0 = nur die Anzahl zählt')}><Input type="number" min={0} value={f.backup_size_mb} onChange={num('backup_size_mb')} required /></Field>}
      </div>
      <Field label={t('Unterserver erlaubt')} hint={t('Der Kunde darf sein Paket selbst auf so viele weitere Server aufteilen (0 = aus)')}>
        <Input type="number" min={0} max={50} value={f.split_limit} onChange={num('split_limit')} required />
      </Field>
      <Field label={t('Zusätzliche Ports (gebucht)')} hint={t('Ohne die Ports, die das Spiel selbst braucht – die vergibt das Panel automatisch.')}>
        <Input type="number" min={0} max={20} value={f.additional_ports} onChange={num('additional_ports')} required />
      </Field>
      </>}
      <Alert kind="info">{t('Änderungen gelten sofort – auch bei laufenden Servern, ohne Neustart. Wird der RAM unter den aktuellen Verbrauch gesenkt, kann das Spiel abstürzen.')}</Alert>
      <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Speichern')}</Button></div>
    </form>
  )
}

function CreateForm({ onDone }: { onDone: () => void }) {
  const [tpls, setTpls] = useState<Tpl[]>([])
  const [users, setUsers] = useState<Opt[]>([])
  const [nodes, setNodes] = useState<Opt[]>([])
  const [f, setF] = useState({ name: '', owner_id: '', template_id: '', node_id: '', image: '', memory_mb: 2048, cpu_percent: 200, disk_mb: 10240, additional_ports: 0, cpu_class: '', backup_limit: 3, database_limit: 1, backup_size_mb: 0, split_limit: 0 })
  const [cpu, setCpu] = useState<{ settings: CpuSettings; nodes_per_class: Record<CpuClass, number> } | null>(null)
  const [env, setEnv] = useState<Record<string, string>>({})
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    api.get<Tpl[]>('/api/admin/templates').then(setTpls)
    api.get<Opt[]>('/api/admin/users').then(setUsers)
    api.get<Opt[]>('/api/admin/nodes?live=0').then(setNodes)
    api.get<{ settings: CpuSettings; nodes_per_class: Record<CpuClass, number> }>('/api/admin/settings/cpu').then(setCpu).catch(() => {})
  }, [])
  const tpl = useMemo(() => tpls.find((x) => x.id === f.template_id), [tpls, f.template_id])
  useEffect(() => setEnv(Object.fromEntries((tpl?.variables ?? []).map((v) => [v.env, v.default]))), [tpl])

  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      await api.post('/api/admin/servers', { ...f, node_id: f.node_id || undefined, image: f.image || undefined, cpu_class: f.cpu_class || undefined, env })
      onDone()
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form onSubmit={submit} className="space-y-5">
      {error && <Alert>{error}</Alert>}
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label={t('Name')}><Input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} required /></Field>
        <Field label={t('Besitzer')}>
          <Select value={f.owner_id} onChange={(e) => setF({ ...f, owner_id: e.target.value })} required>
            <option value="">{t('Bitte wählen …')}</option>
            {users.map((u) => <option key={u.id} value={u.id}>{u.username}</option>)}
          </Select>
        </Field>
        <Field label={t('Spiel (Gem)')}>
          <Select value={f.template_id} onChange={(e) => setF({ ...f, template_id: e.target.value, image: '' })} required>
            <option value="">{t('Bitte wählen …')}</option>
            {tpls.map((x) => <option key={x.id} value={x.id}>{t(x.category)} – {x.name}</option>)}
          </Select>
        </Field>
        <Field label={t('Image')}>
          <Select value={f.image} onChange={(e) => setF({ ...f, image: e.target.value })} disabled={!tpl}>
            <option value="">{t('Automatisch (passend zur Version)')}</option>
            {tpl?.images.map((i) => <option key={i.image} value={i.image}>{i.label}</option>)}
          </Select>
        </Field>
        {cpu?.settings.enabled && (
          <Field label={t('CPU-Klasse')} hint={f.cpu_class ? t('Server landet auf einem Node dieser Klasse') : t('Beliebig: schwächste Klasse mit freiem Platz')}>
            <Select value={f.cpu_class} onChange={(e) => setF({ ...f, cpu_class: e.target.value })}>
              <option value="">{t('Beliebig')}</option>
              {CPU_CLASSES.map((c) => <option key={c} value={c} disabled={!cpu.nodes_per_class[c]}>{CPU_LABEL[c]} ({cpu.nodes_per_class[c] === 1 ? t('1 Node') : t('{n} Nodes', { n: cpu.nodes_per_class[c] ?? 0 })})</option>)}
            </Select>
          </Field>
        )}
        <Field label={t('Node')} hint={cpu?.settings.enabled ? t('Automatisch: passend zur CPU-Klasse, dann meisten freien RAM') : t('Automatisch: Node mit dem meisten freien RAM')}>
          <Select value={f.node_id} onChange={(e) => setF({ ...f, node_id: e.target.value })}>
            <option value="">{t('Automatisch wählen')}</option>
            {nodes.map((n) => <option key={n.id} value={n.id}>{n.name}{cpu?.settings.enabled && n.cpu ? ` – ${CPU_LABEL[n.cpu.class]}` : ''}</option>)}
          </Select>
        </Field>
        <Field label={t('Zusätzliche Ports (gebucht)')} hint={t('Ohne die Ports, die das Spiel selbst braucht – die vergibt das Panel automatisch.')}><Input type="number" min={0} max={20} value={f.additional_ports} onChange={(e) => setF({ ...f, additional_ports: +e.target.value })} /></Field>
        <Field label={t('Backups')} hint={t('Anzahl im Paket')}><Input type="number" min={0} max={1000} value={f.backup_limit} onChange={(e) => setF({ ...f, backup_limit: +e.target.value })} /></Field>
        <Field label={t('Datenbanken')} hint={t('Anzahl im Paket')}><Input type="number" min={0} max={1000} value={f.database_limit} onChange={(e) => setF({ ...f, database_limit: +e.target.value })} /></Field>
        <Field label={t('Unterserver erlaubt')} hint={t('Kunde darf das Paket aufteilen (0 = aus)')}><Input type="number" min={0} max={50} value={f.split_limit} onChange={(e) => setF({ ...f, split_limit: +e.target.value })} /></Field>
        <Field label={t('RAM (MB)')}><Input type="number" min={128} value={f.memory_mb} onChange={(e) => setF({ ...f, memory_mb: +e.target.value })} /></Field>
        <Field label={t('CPU (%)')} hint={t('100 = 1 Kern, 0 = unbegrenzt (nur wenn erlaubt)')}><Input type="number" min={0} value={f.cpu_percent} onChange={(e) => setF({ ...f, cpu_percent: +e.target.value })} /></Field>
      </div>
      {tpl && tpl.variables.length > 0 && (
        <div>
          <p className="mb-3 text-sm font-medium">{t('Variablen')}</p>
          <div className="grid gap-4 sm:grid-cols-2">
            {tpl.variables.map((v) => (
              <Field key={v.env} label={t(v.name)} hint={v.env}>
                <Input value={env[v.env] ?? ''} onChange={(e) => setEnv({ ...env, [v.env]: e.target.value })} />
              </Field>
            ))}
          </div>
        </div>
      )}
      <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Server anlegen')}</Button></div>
    </form>
  )
}

export default function AdminServers() {
  const [params, setParams] = useSearchParams()
  const owner = params.get('owner')
  const ownerName = params.get('name')
  const [rows, setRows] = useState<Row[] | null>(null)
  const [q, setQ] = useState(params.get('q') ?? '')
  const [creating, setCreating] = useState(false)
  const [editing, setEditing] = useState<Row | null>(null)
  const [moving, setMoving] = useState<Row | null>(null)
  const [deleting, setDeleting] = useState<Row | null>(null)
  const [info, setInfo] = useState('')
  const [error, setError] = useState('')
  const load = useCallback(
    () => void api.get<Row[]>(`/api/admin/servers${owner ? `?owner_id=${encodeURIComponent(owner)}` : ''}`).then(setRows).catch((e) => setError(e.message)),
    [owner],
  )
  useEffect(load, [load])

  // Alle Wörter müssen vorkommen (Name, Kunde, Node, Adresse, Bestellnummer, Image, gesperrt).
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const filtered = (rows ?? []).filter((r) => {
    const hay = `${r.name} ${r.owner} ${r.node} ${r.address ?? ''} ${r.external_id ?? ''} ${r.image} ${r.cpu_class ?? ''} ${r.suspended ? `gesperrt ${t('gesperrt')}` : ''} ${r.id}`.toLowerCase()
    return words.every((w) => hay.includes(w))
  })

  async function suspend(r: Row) {
    if (!r.suspended && !confirm(t('„{name}“ sperren? Der Server wird sofort beendet.', { name: r.name }))) return
    await api.post(`/api/admin/servers/${r.id}/suspend`, { suspended: !r.suspended }).catch((e) => setError(e.message))
    load()
  }

  return (
    <>
      <PageHeader title={t('Alle Server')} subtitle={rows ? (rows.length === 1 ? t('1 Server') : t('{n} Server', { n: rows.length })) : undefined} actions={<Button icon={<Plus className="size-4" />} onClick={() => setCreating(true)}>{t('Server anlegen')}</Button>} />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}
      {info && <div className="mb-4"><Alert kind="ok">{info} {info.includes(t('Papierkorb')) && <Link className="underline" to="/admin/trash">{t('Zum Papierkorb')}</Link>}</Alert></div>}
      <Card>
        <div className="border-b border-line p-3">
          <div className="relative max-w-sm">
            <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
            <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('Filtern: Name, Kunde, Node, Adresse, Bestellnummer, „gesperrt“ …')} className="pl-9" />
          </div>
          {owner && (
            <span className="mt-3 inline-flex items-center gap-2 rounded-full bg-accent/10 px-3 py-1 text-sm text-accent">
              {t('Kunde: {name}', { name: ownerName ?? owner })}
              <button onClick={() => setParams({})} aria-label={t('Kundenfilter entfernen')} className="hover:text-fg"><X className="size-3.5" /></button>
            </span>
          )}
        </div>
        {!rows ? <Spinner /> : filtered.length === 0 ? <Empty icon={<Boxes className="size-6" />} title={rows.length ? t('Keine Treffer') : t('Noch keine Server')} /> : (
          <Table head={[t('Server'), t('Kunde'), t('Node'), t('Ressourcen'), '']}>
            {filtered.map((r) => (
              <tr key={r.id} className="hover:bg-surface-2/50">
                <td className="px-5 py-3">
                  <div className="flex items-center gap-3">
                  <GameIcon icon={r.template_icon} size="sm" />
                  <div className="min-w-0">
                  <Link to={`/server/${r.id}`} className="font-medium hover:text-accent">{r.name}</Link>
                  {r.suspended && <span className="ml-2 rounded-full bg-bad/10 px-2 py-0.5 text-xs text-bad">{t('gesperrt')}</span>}
                  {r.cpu_class && <span className={`ml-2 rounded-full px-2 py-0.5 text-xs ${CPU_BADGE[r.cpu_class]}`}>{CPU_LABEL[r.cpu_class]}</span>}
                  {r.parent_id && <span className="ml-2 rounded-full bg-surface-2 px-2 py-0.5 text-xs text-muted">{t('Unterserver von {name}', { name: rows?.find((p) => p.id === r.parent_id)?.name ?? '…' })}</span>}
                  {r.package && <span className="ml-2 rounded-full bg-accent/10 px-2 py-0.5 text-xs text-accent">{t('aufgeteilt: {n} von {max}', { n: r.package.children, max: r.split_limit ?? 0 })}</span>}
                  <p className="font-mono text-xs text-muted">{r.address}</p>
                  </div>
                  </div>
                </td>
                <td className="px-5 py-3">{r.owner}</td>
                <td className="px-5 py-3 text-muted">{r.node}</td>
                <td className="px-5 py-3 tabular-nums">
                  {r.memory_mb} MB
                  <span className="block text-xs text-muted">{r.cpu_percent ? `${r.cpu_percent} % CPU` : t('CPU frei')} · {r.disk_mb ? `${Math.round(r.disk_mb / 1024)} GB` : t('Platte frei')}</span>
                </td>
                <td className="px-5 py-3">
                  <div className="flex justify-end gap-1">
                    <Button variant="ghost" onClick={() => setEditing(r)} title={t('Ressourcen ändern')} aria-label={t('Ressourcen ändern')}><SlidersHorizontal className="size-4" /></Button>
                    <Button variant="ghost" onClick={() => setMoving(r)} title={t('Auf anderen Node umziehen')} aria-label={t('Umziehen')}><ArrowRightLeft className="size-4" /></Button>
                    <Button variant="ghost" onClick={() => suspend(r)} title={r.suspended ? t('Entsperren') : t('Sperren')} aria-label={r.suspended ? t('Entsperren') : t('Sperren')}>
                      {r.suspended ? <Unlock className="size-4" /> : <Lock className="size-4" />}
                    </Button>
                    <Button variant="ghost" onClick={() => setDeleting(r)} title={t('Löschen')} aria-label={t('Löschen')}><Trash2 className="size-4" /></Button>
                  </div>
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Card>
      <Modal open={!!editing} onClose={() => setEditing(null)} title={t('Ressourcen: {name}', { name: editing?.name ?? '' })}>
        {editing && <EditForm row={editing} onDone={() => { setEditing(null); load() }} />}
      </Modal>
      <Modal open={!!moving} onClose={() => { setMoving(null); load() }} title={t('Umziehen: {name}', { name: moving?.name ?? '' })}>
        {moving && <TransferForm serverId={moving.id} currentNode={moving.node} memoryMb={moving.memory_mb} onDone={load} />}
      </Modal>
      <Modal open={!!deleting} onClose={() => setDeleting(null)} title={t('Löschen: {name}', { name: deleting?.name ?? '' })}>
        {deleting && <DeleteForm row={deleting} onDone={(m) => { setDeleting(null); setInfo(m); load() }} />}
      </Modal>
      <Modal open={creating} onClose={() => setCreating(false)} title={t('Server anlegen')} wide>
        <CreateForm onDone={() => { setCreating(false); load() }} />
      </Modal>
    </>
  )
}
