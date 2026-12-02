import { useCallback, useEffect, useState } from 'react'
import { Link } from 'react-router'
import { SettingRow } from './Nodes'
import { AlertTriangle, RotateCcw, Trash2 } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Input, PageHeader, Spinner, Table } from '../../components/ui'
import { locale, t } from '../../i18n'

type Item = {
  id: string
  name: string
  external_id: string | null
  owner: string
  node: string
  deleted_at: string
  deleted_by: string | null
  purge_at: string
  memory_mb: number
  disk_mb: number
  purge_pending?: boolean
}
type Orphan = { id: string; name: string; node: string; first_seen: string; purge_at: string }
type Data = { days: number; servers: Item[]; orphans?: Orphan[] }

const fmt = (d: string) => new Date(d).toLocaleString(locale(), { dateStyle: 'medium', timeStyle: 'short' })

export function TrashSettings({ days, onSaved }: { days: number; onSaved: () => void }) {
  const [value, setValue] = useState(String(days))
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => setValue(String(days)), [days])
  async function save() {
    setBusy(true)
    setMsg(null)
    try {
      await api.put('/api/admin/trash/settings', { days: Number(value) })
      setMsg({ kind: 'ok', text: t('Gespeichert') })
      onSaved()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Trash2 className="size-4 text-accent" />{t('Papierkorb')}</span>} subtitle={t('Gelöschte Server bleiben samt Dateien, Backups und Datenbanken wiederherstellbar.')} />
      <SettingRow title={t('Tage im Papierkorb')} hint={t('0 = sofort endgültig löschen, höchstens 90.')}>
        <Input type="number" min={0} max={90} value={value} onChange={(e) => setValue(e.target.value)} className="!w-24 text-right" />
        <span className="text-sm text-muted">{t('Tage')}</span>
        {value !== String(days) && <Button loading={busy} onClick={save}>{t('Speichern')}</Button>}
      </SettingRow>
      {msg && <div className="border-t border-line px-5 py-3"><span className={msg.kind === 'ok' ? 'text-sm text-ok' : 'text-sm text-bad'}>{msg.text}</span></div>}
    </Card>
  )
}

export default function Trash() {
  const [data, setData] = useState<Data | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const load = useCallback(() => {
    api.get<Data>('/api/admin/trash').then(setData).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [])
  useEffect(load, [load])

  async function restore(r: Item) {
    if (!confirm(t('„{name}“ wiederherstellen? Der Server erscheint wieder beim Kunden und bleibt gestoppt.', { name: r.name }))) return
    setBusy(r.id)
    setMsg(null)
    try {
      const res = await api.post<{ owner_disabled: boolean; warning: string | null }>(`/api/admin/trash/${r.id}/restore`)
      const extra = [res.owner_disabled && t('Hinweis: Das Konto des Besitzers ist deaktiviert.'), res.warning && t(res.warning)].filter(Boolean).join(' ')
      setMsg({ kind: 'ok', text: `${t('„{name}“ wiederhergestellt.', { name: r.name })}${extra ? ` ${extra}` : ''}` })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  async function purge(r: Item) {
    if (!confirm(t('„{name}“ endgültig löschen? Dateien, Backups und Datenbanken werden unwiderruflich gelöscht.', { name: r.name }))) return
    setBusy(r.id)
    setMsg(null)
    try {
      await api.del(`/api/admin/trash/${r.id}`)
      setMsg({ kind: 'ok', text: t('„{name}“ endgültig gelöscht.', { name: r.name }) })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  async function purgeOrphan(o: Orphan) {
    if (!confirm(t('„{name}“ jetzt von der Node löschen? Das Panel kennt diesen Server nicht – seine Dateien werden unwiderruflich gelöscht.', { name: o.name || o.id }))) return
    setBusy(o.id)
    setMsg(null)
    try {
      await api.del(`/api/admin/trash/orphans/${o.id}`)
      setMsg({ kind: 'ok', text: t('„{name}“ endgültig gelöscht.', { name: o.name || o.id }) })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  if (!data) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  return (
    <>
      <PageHeader title={t('Papierkorb')} subtitle={data.days > 0 ? t('Gelöschte Server bleiben {n} Tage wiederherstellbar', { n: data.days }) : t('Gelöschte Server werden sofort endgültig gelöscht')} />
      <div className="space-y-6">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        <Card>
          {data.servers.length === 0 ? (
            <div className="p-5"><Empty icon={<Trash2 className="size-6" />} title={t('Der Papierkorb ist leer')} text={t('Gelöschte Server landen hier und lassen sich mit einem Klick zurückholen – z. B. wenn ein Kunde nach dem Löschen doch noch bezahlt.')} /></div>
          ) : (
            <Table head={[t('Server'), t('Besitzer'), t('Gelöscht'), t('Endgültig weg am'), '']}>
              {data.servers.map((r) => (
                <tr key={r.id} className="border-b border-line last:border-0">
                  <td className="px-5 py-3">
                    <p className="font-medium">{r.name}</p>
                    <p className="text-xs text-muted">{r.node} · {r.memory_mb} MB RAM{r.external_id ? ` · ${r.external_id}` : ''}</p>
                  </td>
                  <td className="px-5 py-3">{r.owner}</td>
                  <td className="px-5 py-3 text-sm">
                    {fmt(r.deleted_at)}
                    {r.deleted_by && <p className="text-xs text-muted">{t('von {name}', { name: r.deleted_by })}</p>}
                  </td>
                  <td className="px-5 py-3 text-sm">
                    {r.purge_pending ? <span className="text-warn">{t('Löschen läuft – wird stündlich erneut versucht')}</span> : fmt(r.purge_at)}
                  </td>
                  <td className="px-5 py-3">
                    <div className="flex justify-end gap-1">
                      {!r.purge_pending && <Button variant="ghost" icon={<RotateCcw className="size-4" />} loading={busy === r.id} onClick={() => restore(r)}>{t('Wiederherstellen')}</Button>}
                      <Button variant="ghost" title={t('Endgültig löschen')} aria-label={t('Endgültig löschen')} icon={<Trash2 className="size-4" />} disabled={busy === r.id} onClick={() => purge(r)} />
                    </div>
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </Card>
        {!!data.orphans?.length && (
          <Card>
            <CardHeader
              title={<span className="flex items-center gap-2"><AlertTriangle className="size-4 text-warn" />{t('Server ohne Panel-Eintrag')}</span>}
              subtitle={t('Diese Server liegen auf einer Node, das Panel kennt sie aber nicht (z. B. nach dem Zurückspielen einer älteren Panel-Sicherung). Sie werden nach der Papierkorb-Frist automatisch gelöscht.')}
            />
            <Table head={[t('Server'), t('Node'), t('Entdeckt'), t('Endgültig weg am'), '']}>
              {data.orphans.map((o) => (
                <tr key={o.id} className="border-b border-line last:border-0">
                  <td className="px-5 py-3"><p className="font-medium">{o.name || '–'}</p><p className="font-mono text-xs text-muted">{o.id}</p></td>
                  <td className="px-5 py-3">{o.node}</td>
                  <td className="px-5 py-3 text-sm">{fmt(o.first_seen)}</td>
                  <td className="px-5 py-3 text-sm">{fmt(o.purge_at)}</td>
                  <td className="px-5 py-3">
                    <div className="flex justify-end">
                      <Button variant="ghost" title={t('Jetzt löschen')} aria-label={t('Jetzt löschen')} icon={<Trash2 className="size-4" />} loading={busy === o.id} onClick={() => purgeOrphan(o)} />
                    </div>
                  </td>
                </tr>
              ))}
            </Table>
          </Card>
        )}
        <p className="text-sm text-muted">{t('Die Frist stellst du unter')} <Link className="text-accent hover:underline" to="/admin/settings/servers">{t('Einstellungen → Server & Nodes')}</Link> {t('ein.')}</p>
      </div>
    </>
  )
}
