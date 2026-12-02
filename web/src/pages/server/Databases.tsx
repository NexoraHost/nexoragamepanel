import { useCallback, useEffect, useState } from 'react'
import { Copy, Database, ExternalLink, Eye, EyeOff, KeyRound, Lock, Plus, Trash2 } from 'lucide-react'
import { api, ENGINE_LABELS } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Modal, Select, Spinner } from '../../components/ui'
import { t } from '../../i18n'

type Db = {
  id: string
  label: string
  engine: 'mysql' | 'postgres' | 'mongodb'
  database: string
  username: string
  password: string
  host: string
  port: number
  web_url: string | null
  url: string
  jdbc: string | null
  created_at: string
  tls_required?: boolean
  tls_from_server?: boolean
}

function Copyable({ value, secret }: { value: string; secret?: boolean }) {
  const [show, setShow] = useState(!secret)
  const [copied, setCopied] = useState(false)
  return (
    <span className="flex min-w-0 items-center gap-1">
      <code className="truncate rounded bg-surface-2 px-2 py-0.5 font-mono text-xs">{show ? value : '•'.repeat(16)}</code>
      {secret && (
        <button type="button" className="text-muted hover:text-fg" title={show ? t('Verbergen') : t('Anzeigen')} onClick={() => setShow(!show)}>
          {show ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
        </button>
      )}
      <button type="button" className="text-muted hover:text-fg" title={t('Kopieren')} onClick={() => navigator.clipboard?.writeText(value).then(() => { setCopied(true); setTimeout(() => setCopied(false), 1200) })}>
        <Copy className={copied ? 'size-3.5 text-ok' : 'size-3.5'} />
      </button>
    </span>
  )
}

export default function Databases({ serverId, suspended }: { serverId: string; suspended: boolean }) {
  const [data, setData] = useState<{ limit: number; engines: string[]; databases: Db[] } | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [creating, setCreating] = useState(false)
  const [form, setForm] = useState({ label: '', engine: 'mysql' })
  const [busy, setBusy] = useState(false)

  const load = useCallback(() => {
    api.get<{ limit: number; engines: string[]; databases: Db[] }>(`/api/servers/${serverId}/databases`).then((d) => {
      setData(d)
      setForm((f) => (d.engines.includes(f.engine) ? f : { ...f, engine: d.engines[0] ?? 'mysql' }))
    }).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [serverId])
  useEffect(load, [load])

  async function create() {
    setBusy(true)
    setMsg(null)
    try {
      await api.post(`/api/servers/${serverId}/databases`, form)
      setCreating(false)
      setForm({ ...form, label: '' })
      setMsg({ kind: 'ok', text: t('Datenbank angelegt.') })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }

  async function act(fn: () => Promise<unknown>, ok: string) {
    setMsg(null)
    try {
      await fn()
      setMsg({ kind: 'ok', text: ok })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    }
  }

  if (!data) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  const full = data.databases.length >= data.limit
  const none = data.engines.length === 0

  return (
    <Card>
      <CardHeader
        title={t('Datenbanken')}
        subtitle={data.limit > 0 ? t('{n} von {max} genutzt', { n: data.databases.length, max: data.limit }) : t('Dein Paket enthält keine Datenbanken.')}
        actions={data.limit > 0 && <Button icon={<Plus className="size-4" />} onClick={() => setCreating(true)} disabled={suspended || full || none}>{t('Datenbank anlegen')}</Button>}
      />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        {none && data.limit > 0 && <Alert kind="info">{t('Der Anbieter hat noch keinen Datenbank-Server eingerichtet.')}</Alert>}
        {data.databases.length === 0 ? (
          <Empty icon={<Database className="size-6" />} title={t('Noch keine Datenbank')} text={t('Viele Plugins (z. B. LuckPerms, CoreProtect) speichern Daten in einer Datenbank – sicherer und schneller als in Dateien.')} />
        ) : (
          data.databases.map((d) => (
            <div key={d.id} className="rounded-lg border border-line">
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-4 py-3">
                <p className="font-medium">{d.label} <span className="ml-1 rounded-full bg-surface-2 px-2 py-0.5 text-xs font-normal text-muted">{ENGINE_LABELS[d.engine]?.label ?? d.engine}</span></p>
                <div className="flex gap-1">
                  {d.web_url && <a href={d.web_url} target="_blank" rel="noreferrer noopener"><Button variant="ghost" icon={<ExternalLink className="size-4" />}>{t('Verwalten')}</Button></a>}
                  <Button variant="ghost" title={t('Neues Passwort')} icon={<KeyRound className="size-4" />} onClick={() => confirm(t('Neues Passwort erzeugen? Das alte gilt sofort nicht mehr – Plugin-Konfigurationen danach anpassen.')) && act(() => api.post(`/api/servers/${serverId}/databases/${d.id}/password`), t('Neues Passwort gesetzt.'))} />
                  <Button variant="ghost" title={t('Löschen')} icon={<Trash2 className="size-4" />} onClick={() => confirm(t('Datenbank „{name}“ mit allen Daten löschen?', { name: d.label })) && act(() => api.del(`/api/servers/${serverId}/databases/${d.id}`), t('Datenbank gelöscht.'))} />
                </div>
              </div>
              <dl className="grid gap-x-6 gap-y-2 px-4 py-3 text-sm md:grid-cols-2">
                {([[t('Adresse'), `${d.host}:${d.port}`], [t('Datenbank'), d.database], [t('Benutzer|Datenbank'), d.username], [t('Passwort'), d.password, true], [t('Verbindungs-URL'), d.url, true], ...(d.jdbc ? [[t('JDBC (Java-Plugins)'), d.jdbc]] : [])] as [string, string, boolean?][]).map(([k, v, secret]) => (
                  <div key={k} className="flex min-w-0 items-center justify-between gap-3">
                    <dt className="shrink-0 text-muted">{k}</dt>
                    <dd className="min-w-0"><Copyable value={v} secret={secret} /></dd>
                  </div>
                ))}
              </dl>
              {d.tls_required && (
                <p className="flex items-start gap-2 border-t border-line px-4 py-2.5 text-xs text-muted">
                  <Lock className="mt-0.5 size-3.5 shrink-0" />
                  <span>
                    {d.tls_from_server
                      ? t('Verbindung nur verschlüsselt (SSL/TLS) – auch vom Gameserver aus, da die Datenbank auf einem anderen Server liegt. In Plugins SSL aktivieren (z. B. useSSL=true).')
                      : t('Von außen (z. B. HeidiSQL) nur verschlüsselt – dort „SSL verwenden“ aktivieren. Dein Gameserver verbindet sich intern und braucht das nicht.')}
                  </span>
                </p>
              )}
            </div>
          ))
        )}
      </div>
      <Modal open={creating} onClose={() => setCreating(false)} title={t('Datenbank anlegen')}>
        <div className="space-y-4">
          <Field label={t('Name')} hint={t('z. B. luckperms – nur a–z, 0–9 und _')}>
            <Input value={form.label} onChange={(e) => setForm({ ...form, label: e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '') })} maxLength={20} autoFocus />
          </Field>
          <Field label={t('Art')} hint={ENGINE_LABELS[form.engine]?.text}>
            <Select value={form.engine} onChange={(e) => setForm({ ...form, engine: e.target.value })}>
              {data.engines.map((e) => <option key={e} value={e}>{ENGINE_LABELS[e]?.label ?? e}</option>)}
            </Select>
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setCreating(false)}>{t('Abbrechen')}</Button>
            <Button loading={busy} disabled={!form.label} onClick={create}>{t('Anlegen')}</Button>
          </div>
        </div>
      </Modal>
    </Card>
  )
}
