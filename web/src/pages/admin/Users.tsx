import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Link, useSearchParams } from 'react-router'
import { Plus, Search, Trash2, Users as UsersIcon } from 'lucide-react'
import { api } from '../../api'
import { useAuth } from '../../auth'
import { Alert, Button, Card, Empty, Field, Input, Modal, PageHeader, Spinner, Table } from '../../components/ui'
import { locale, t } from '../../i18n'

type U = { id: string; username: string; email: string; is_admin: boolean; disabled: boolean; last_login_at: string | null; servers: number; external_id: string | null; two_factor?: boolean }

function UserForm({ onDone }: { onDone: () => void }) {
  const [f, setF] = useState({ username: '', email: '', password: '', is_admin: false })
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      await api.post('/api/admin/users', f)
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
      <Field label={t('Benutzername')}><Input value={f.username} onChange={(e) => setF({ ...f, username: e.target.value })} required /></Field>
      <Field label={t('E-Mail')}><Input type="email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} required /></Field>
      <Field label={t('Passwort')} hint={t('Mindestens 10 Zeichen')}><Input type="password" autoComplete="new-password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} required minLength={10} /></Field>
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={f.is_admin} onChange={(e) => setF({ ...f, is_admin: e.target.checked })} className="accent-accent" />
        {t('Administrator')}
      </label>
      <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Anlegen')}</Button></div>
    </form>
  )
}

export default function Users() {
  const { user: me } = useAuth()
  const [params] = useSearchParams()
  const [q, setQ] = useState(params.get('q') ?? '')
  const [list, setList] = useState<U[] | null>(null)
  const [creating, setCreating] = useState(false)
  const [error, setError] = useState('')
  const load = useCallback(() => void api.get<U[]>('/api/admin/users').then(setList), [])
  useEffect(load, [load])

  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const shown = (list ?? []).filter((u) => {
    const hay = `${u.username} ${u.email} ${u.external_id ?? ''} ${u.is_admin ? `admin ${t('Admin')}` : `kunde ${t('Kunde')}`} ${u.disabled ? `gesperrt ${t('gesperrt')}` : ''}`.toLowerCase()
    return words.every((w) => hay.includes(w))
  })

  const [info, setInfo] = useState('')
  async function patch(u: U, body: Record<string, unknown>, ok?: string) {
    setError('')
    setInfo('')
    try {
      await api.patch(`/api/admin/users/${u.id}`, body)
      if (ok) setInfo(ok)
    } catch (e) {
      setError((e as Error).message)
    }
    load()
  }

  async function remove(u: U) {
    const withServers = u.servers > 0
    const text = withServers
      ? t('{name} löschen? Dazu gehören {n} Server – sie werden mit allen Dateien, Backups und Datenbanken unwiderruflich gelöscht.', { name: u.username, n: u.servers })
      : t('{name} endgültig löschen? Persönliche Angaben werden auch aus dem Aktivitätsprotokoll entfernt.', { name: u.username })
    if (!confirm(text)) return
    setError('')
    setInfo('')
    try {
      await api.del(`/api/admin/users/${u.id}${withServers ? '?with_servers=true' : ''}`)
      setInfo(t('{name} wurde gelöscht.', { name: u.username }))
    } catch (e) {
      setError((e as Error).message)
    }
    load()
  }

  return (
    <>
      <PageHeader title={t('Benutzer')} subtitle={t('Kunden und Administratoren')} actions={<Button icon={<Plus className="size-4" />} onClick={() => setCreating(true)}>{t('Benutzer anlegen')}</Button>} />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}
      {info && <div className="mb-4"><Alert kind="ok">{info}</Alert></div>}
      <Card>
        <div className="border-b border-line p-3">
          <div className="relative max-w-sm">
            <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
            <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('Suchen: Name, E-Mail, Kundennummer …')} className="pl-9" />
          </div>
        </div>
        {!list ? <Spinner /> : shown.length === 0 ? <Empty icon={<UsersIcon className="size-6" />} title={list.length ? t('Keine Treffer') : t('Keine Benutzer')} /> : (
          <Table head={[t('Benutzer'), t('Rolle'), t('Server'), t('Letzter Login'), '']}>
            {shown.map((u) => (
              <tr key={u.id} className={u.disabled ? 'opacity-50' : ''}>
                <td className="px-5 py-3">
                  <p className="font-medium">{u.username}{u.external_id && <span className="ml-2 rounded bg-surface-2 px-1.5 font-mono text-[11px] text-muted">{u.external_id}</span>}</p>
                  <p className="text-xs text-muted">{u.email}</p>
                </td>
                <td className="px-5 py-3">{u.is_admin ? <span className="text-accent">{t('Admin')}</span> : t('Kunde')}{u.disabled && <span className="ml-2 text-bad">{t('gesperrt')}</span>}{u.two_factor && <span className="ml-2 rounded bg-ok/10 px-1.5 text-xs text-ok" title={t('Zwei-Faktor-Anmeldung aktiv')}>2FA</span>}</td>
                <td className="px-5 py-3 tabular-nums">
                  {u.servers > 0 ? <Link to={`/admin/servers?owner=${u.id}&name=${encodeURIComponent(u.username)}`} className="text-accent hover:underline">{t('{n} anzeigen', { n: u.servers })}</Link> : 0}
                </td>
                <td className="px-5 py-3 text-muted">{u.last_login_at ? new Date(u.last_login_at).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' }) : t('nie')}</td>
                <td className="px-5 py-3 text-right">
                  <span className="inline-flex flex-wrap justify-end gap-1">
                    {u.email && <Button variant="ghost" title={t('E-Mail mit Link zum Passwort-Setzen schicken')} onClick={() => confirm(t('{name} einen Link zum Passwort-Setzen schicken?', { name: u.username })) && patch(u, { send_password_link: true }, t('Link an {email} geschickt.', { email: u.email }))}>{t('Passwort-Link')}</Button>}
                    {u.two_factor && u.id !== me?.id && <Button variant="ghost" onClick={() => confirm(t('Zwei-Faktor-Anmeldung von {name} zurücksetzen (z. B. Handy verloren)?', { name: u.username })) && patch(u, { reset_2fa: true }, t('2FA zurückgesetzt.'))}>{t('2FA zurücksetzen')}</Button>}
                    {u.id !== me?.id && (
                      <Button variant="ghost" onClick={() => patch(u, { disabled: !u.disabled })}>{u.disabled ? t('Entsperren') : t('Sperren')}</Button>
                    )}
                    {u.id !== me?.id && <Button variant="ghost" className="text-bad" title={t('Benutzer löschen')} aria-label={t('Benutzer löschen')} icon={<Trash2 className="size-4" />} onClick={() => remove(u)} />}
                  </span>
                </td>
              </tr>
            ))}
          </Table>
        )}
      </Card>
      <Modal open={creating} onClose={() => setCreating(false)} title={t('Benutzer anlegen')}>
        <UserForm onDone={() => { setCreating(false); load() }} />
      </Modal>
    </>
  )
}
