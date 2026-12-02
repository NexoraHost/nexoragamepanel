import { useCallback, useEffect, useState } from 'react'
import { CheckCircle2, Database, Pencil, Plus, Trash2, XCircle } from 'lucide-react'
import { api, ENGINE_LABELS } from '../../api'
import { Alert, Button, Card, Empty, Field, Input, Modal, PageHeader, Select, Spinner } from '../../components/ui'
import { t } from '../../i18n'

type Host = {
  id: string
  name: string
  engine: 'mysql' | 'postgres' | 'mongodb'
  host: string
  port: number
  username: string
  public_host: string
  public_port: number
  web_url: string | null
  max_databases: number
  node_id: string | null
  databases: number
}
type Form = { name: string; engine: string; host: string; port: string; username: string; password: string; public_host: string; public_port: string; web_url: string; max_databases: string; node_id: string }

const DEFAULT_PORT: Record<string, string> = { mysql: '3306', postgres: '5432', mongodb: '27017' }
const EMPTY: Form = { name: '', engine: 'mysql', host: '127.0.0.1', port: '', username: '', password: '', public_host: '', public_port: '', web_url: '', max_databases: '0', node_id: '' }

const PW = t('langes-passwort')
const SETUP: Record<string, string> = {
  mysql: `CREATE USER 'nexoforge'@'PANEL-IP' IDENTIFIED BY '${PW}';\nGRANT ALL PRIVILEGES ON *.* TO 'nexoforge'@'PANEL-IP' WITH GRANT OPTION;`,
  postgres: `CREATE ROLE nexoforge LOGIN CREATEDB CREATEROLE PASSWORD '${PW}';`,
  mongodb: `use admin\ndb.createUser({ user: "nexoforge", pwd: "${PW}", roles: ["userAdminAnyDatabase", "readWriteAnyDatabase"] })`,
}

export default function AdminDatabases() {
  const [hosts, setHosts] = useState<Host[] | null>(null)
  const [nodes, setNodes] = useState<{ id: string; name: string }[]>([])
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [edit, setEdit] = useState<{ id: string | null; form: Form } | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [tests, setTests] = useState<Record<string, { ok: boolean; error?: string }>>({})

  const load = useCallback(() => {
    api.get<Host[]>('/api/admin/database-hosts').then(setHosts).catch((e) => setMsg({ kind: 'error', text: e.message }))
    api.get<{ id: string; name: string }[]>('/api/admin/nodes?live=0').then(setNodes).catch(() => {})
  }, [])
  useEffect(load, [load])

  async function save() {
    if (!edit) return
    setBusy(true)
    setError('')
    const f = edit.form
    const body = {
      name: f.name, engine: f.engine, host: f.host, port: f.port ? +f.port : undefined, username: f.username, password: f.password,
      public_host: f.public_host, public_port: f.public_port ? +f.public_port : undefined, web_url: f.web_url || null,
      max_databases: +f.max_databases || 0, node_id: f.node_id || null,
    }
    try {
      if (edit.id) await api.put(`/api/admin/database-hosts/${edit.id}`, body)
      else await api.post('/api/admin/database-hosts', body)
      setEdit(null)
      setMsg({ kind: 'ok', text: t('Gespeichert – Verbindung erfolgreich geprüft.') })
      load()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  async function test(h: Host) {
    const r = await api.post<{ ok: boolean; error?: string }>(`/api/admin/database-hosts/${h.id}/test`).catch((e) => ({ ok: false, error: (e as Error).message }))
    setTests((prev) => ({ ...prev, [h.id]: r }))
  }

  const set = (p: Partial<Form>) => edit && setEdit({ ...edit, form: { ...edit.form, ...p } })

  return (
    <>
      <PageHeader
        title={t('Datenbanken')}
        subtitle={t('Am einfachsten: unter Nodes → „Datenbank“ MariaDB direkt auf dem Node einrichten (läuft dann neben den Spielen und wird hier automatisch eingetragen). Danach legen Kunden ihre Datenbanken selbst an (im Server unter „Datenbanken“). Jede Datenbank bekommt einen eigenen Benutzer, der nur sie sieht.')}
        actions={<Button icon={<Plus className="size-4" />} onClick={() => { setError(''); setEdit({ id: null, form: EMPTY }) }}>{t('Datenbank-Server')}</Button>}
      />
      {msg && <div className="mb-4"><Alert kind={msg.kind}>{msg.text}</Alert></div>}
      {!hosts ? <Spinner /> : hosts.length === 0 ? (
        <Card><Empty icon={<Database className="size-6" />} title={t('Noch kein Datenbank-Server')} text={t('Hinterlege einen MySQL/MariaDB-, PostgreSQL- oder MongoDB-Server. Wie viele Datenbanken ein Kunde anlegen darf, stellst du pro Server ein (Standard: 1).')} /></Card>
      ) : (
        <div className="grid gap-4 lg:grid-cols-2">
          {hosts.map((h) => (
            <Card key={h.id} className="p-5">
              <div className="flex items-start justify-between gap-3">
                <div className="min-w-0">
                  <p className="font-semibold">{h.name}</p>
                  <p className="text-sm text-muted">{ENGINE_LABELS[h.engine]?.label} · {h.host}:{h.port}</p>
                  <p className="text-xs text-muted">{t('Für Kunden: {addr}', { addr: `${h.public_host}:${h.public_port}` })}{h.node_id ? ` · ${t('bevorzugt für {name}', { name: nodes.find((n) => n.id === h.node_id)?.name ?? t('Node') })}` : ''}</p>
                  <p className="mt-2 text-sm">{h.databases === 1 ? t('1 Datenbank') : t('{n} Datenbanken', { n: h.databases })}{h.max_databases ? ` ${t('von max. {n}', { n: h.max_databases })}` : ''}</p>
                  {tests[h.id] && (
                    <p className={tests[h.id].ok ? 'mt-1 flex items-center gap-1 text-xs text-ok' : 'mt-1 flex items-center gap-1 text-xs text-bad'}>
                      {tests[h.id].ok ? <CheckCircle2 className="size-3.5" /> : <XCircle className="size-3.5" />} {tests[h.id].ok ? t('Verbindung ok') : tests[h.id].error}
                    </p>
                  )}
                </div>
                <div className="flex shrink-0 gap-1">
                  <Button variant="ghost" onClick={() => test(h)}>{t('Testen')}</Button>
                  <Button variant="ghost" title={t('Bearbeiten')} icon={<Pencil className="size-4" />} onClick={() => { setError(''); setEdit({ id: h.id, form: { name: h.name, engine: h.engine, host: h.host, port: String(h.port), username: h.username, password: '', public_host: h.public_host, public_port: String(h.public_port), web_url: h.web_url ?? '', max_databases: String(h.max_databases), node_id: h.node_id ?? '' } }) }} />
                  <Button variant="ghost" title={t('Entfernen')} icon={<Trash2 className="size-4" />} disabled={h.databases > 0} onClick={() => confirm(t('„{name}“ entfernen?', { name: h.name })) && api.del(`/api/admin/database-hosts/${h.id}`).then(load).catch((e) => setMsg({ kind: 'error', text: e.message }))} />
                </div>
              </div>
            </Card>
          ))}
        </div>
      )}

      {edit && (
        <Modal open onClose={() => setEdit(null)} title={edit.id ? t('Datenbank-Server bearbeiten') : t('Datenbank-Server hinzufügen')} wide>
          <div className="space-y-4">
            {error && <Alert>{error}</Alert>}
            <div className="grid gap-4 md:grid-cols-2">
              <Field label={t('Name')}><Input value={edit.form.name} onChange={(e) => set({ name: e.target.value })} placeholder={t('z. B. MariaDB Frankfurt')} /></Field>
              <Field label={t('Art')} hint={ENGINE_LABELS[edit.form.engine]?.text}>
                <Select value={edit.form.engine} disabled={!!edit.id} onChange={(e) => set({ engine: e.target.value })}>
                  {Object.entries(ENGINE_LABELS).map(([k, v]) => <option key={k} value={k}>{v.label}</option>)}
                </Select>
              </Field>
              <Field label={t('Adresse (vom Panel aus)')}><Input value={edit.form.host} onChange={(e) => set({ host: e.target.value })} /></Field>
              <Field label={t('Port')}><Input value={edit.form.port} onChange={(e) => set({ port: e.target.value.replace(/\D/g, '') })} placeholder={DEFAULT_PORT[edit.form.engine]} /></Field>
              <Field label={t('Verwaltungs-Benutzer')}><Input value={edit.form.username} onChange={(e) => set({ username: e.target.value })} autoComplete="off" /></Field>
              <Field label={t('Passwort')} hint={edit.id ? t('Leer lassen = unverändert') : t('Wird verschlüsselt gespeichert')}><Input type="password" value={edit.form.password} onChange={(e) => set({ password: e.target.value })} autoComplete="new-password" /></Field>
              <Field label={t('Adresse für Kunden')} hint={t('Leer = wie oben. Meist die öffentliche IP oder ein Hostname.')}><Input value={edit.form.public_host} onChange={(e) => set({ public_host: e.target.value })} /></Field>
              <Field label={t('Port für Kunden')}><Input value={edit.form.public_port} onChange={(e) => set({ public_port: e.target.value.replace(/\D/g, '') })} placeholder={t('wie oben')} /></Field>
              <Field label={t('Weboberfläche (optional)')} hint={t('z. B. phpMyAdmin oder Adminer – Kunden bekommen einen Knopf dorthin')}><Input value={edit.form.web_url} onChange={(e) => set({ web_url: e.target.value })} placeholder="https://db.example.com" /></Field>
              <Field label={t('Höchstens Datenbanken')} hint={t('0 = unbegrenzt')}><Input value={edit.form.max_databases} onChange={(e) => set({ max_databases: e.target.value.replace(/\D/g, '') })} /></Field>
              <Field label={t('Bevorzugt für Node')} hint={t('Server auf diesem Node bekommen ihre Datenbanken hier (kurze Wege)')}>
                <Select value={edit.form.node_id} onChange={(e) => set({ node_id: e.target.value })}>
                  <option value="">{t('alle Nodes')}</option>
                  {nodes.map((n) => <option key={n.id} value={n.id}>{n.name}</option>)}
                </Select>
              </Field>
            </div>
            <details className="rounded-lg border border-line p-3 text-sm">
              <summary className="cursor-pointer font-medium">{t('So legst du den Verwaltungs-Benutzer an')}</summary>
              <pre className="mt-2 overflow-x-auto rounded bg-surface-2 p-3 font-mono text-xs">{SETUP[edit.form.engine]}</pre>
              <p className="mt-2 text-xs text-muted">{t('Das Panel legt damit pro Kunden-Datenbank einen eigenen Benutzer an, der nur diese Datenbank sieht. Kunden bekommen nie den Verwaltungs-Zugang.')}</p>
            </details>
            <div className="flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setEdit(null)}>{t('Abbrechen')}</Button>
              <Button loading={busy} onClick={save}>{t('Prüfen & speichern')}</Button>
            </div>
          </div>
        </Modal>
      )}
    </>
  )
}
