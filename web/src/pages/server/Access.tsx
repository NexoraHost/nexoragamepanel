import { useCallback, useEffect, useState } from 'react'
import { Copy, Link2, Pencil, Trash2, UserPlus, Users } from 'lucide-react'
import { api, PERMISSION_LABELS, type Permission } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Modal, Spinner } from '../../components/ui'
import { locale, t } from '../../i18n'

type SubUser = { id: string; username: string; permissions: Permission[]; created_at: string; last_login_at: string | null }
type Invite = { id: string; permissions: Permission[]; note: string; expires_at: string; created_at: string }
type Data = { permissions: Permission[]; max: number; users: SubUser[]; invites: Invite[] }

const fmt = (d: string) => new Date(d).toLocaleDateString(locale())

function PermPicker({ all, value, onChange }: { all: Permission[]; value: Permission[]; onChange: (v: Permission[]) => void }) {
  return (
    <div className="grid gap-2 sm:grid-cols-2">
      {all.map((p) => (
        <label key={p} className="flex cursor-pointer items-start gap-2 rounded-lg border border-line px-3 py-2 text-sm hover:border-accent/40">
          <input type="checkbox" className="mt-0.5 accent-accent" checked={value.includes(p)} onChange={(e) => onChange(e.target.checked ? [...value, p] : value.filter((x) => x !== p))} />
          <span>
            <span className="block font-medium">{PERMISSION_LABELS[p]?.label ?? p}</span>
            <span className="block text-xs text-muted">{PERMISSION_LABELS[p]?.text}</span>
          </span>
        </label>
      ))}
    </div>
  )
}

/** Unterbenutzer: Freunde/Team per Link einladen und Rechte festlegen (nur Besitzer). */
export default function Access({ serverId }: { serverId: string }) {
  const [data, setData] = useState<Data | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [inviting, setInviting] = useState(false)
  const [perms, setPerms] = useState<Permission[]>(['console', 'power', 'files'])
  const [note, setNote] = useState('')
  const [email, setEmail] = useState('')
  const [mailed, setMailed] = useState(false)
  const [link, setLink] = useState<string | null>(null)
  const [editing, setEditing] = useState<SubUser | null>(null)
  const [busy, setBusy] = useState(false)

  const load = useCallback(() => {
    api.get<Data>(`/api/servers/${serverId}/users`).then(setData).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [serverId])
  useEffect(load, [load])

  async function invite() {
    setBusy(true)
    setMsg(null)
    try {
      const r = await api.post<{ url: string; mailed: boolean }>(`/api/servers/${serverId}/invites`, { permissions: perms, note, email: email || undefined })
      setLink(r.url)
      setMailed(r.mailed)
      setNote('')
      setEmail('')
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
      setInviting(false)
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
  const count = data.users.length + data.invites.length

  return (
    <Card>
      <CardHeader
        title={t('Zugriff')}
        subtitle={t('Lade Freunde oder dein Team ein und lege fest, was sie dürfen.')}
        actions={<Button icon={<UserPlus className="size-4" />} disabled={count >= data.max} onClick={() => { setLink(null); setInviting(true) }}>{t('Person einladen')}</Button>}
      />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        {data.users.length === 0 && data.invites.length === 0 ? (
          <Empty icon={<Users className="size-6" />} title={t('Nur du hast Zugriff')} text={t('Eingeladene melden sich mit ihrem eigenen Konto an – dein Passwort gibst du nie weiter.')} />
        ) : (
          <div className="divide-y divide-line rounded-lg border border-line">
            {data.users.map((u) => (
              <div key={u.id} className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
                <div className="min-w-0">
                  <p className="font-medium">{u.username}</p>
                  <p className="text-xs text-muted">{u.permissions.map((p) => PERMISSION_LABELS[p]?.label ?? p).join(' · ')}</p>
                  <p className="text-xs text-muted">{t('seit {date}', { date: fmt(u.created_at) })}{u.last_login_at ? ` · ${t('zuletzt angemeldet {date}', { date: fmt(u.last_login_at) })}` : ''}</p>
                </div>
                <div className="flex gap-1">
                  <Button variant="ghost" title={t('Rechte ändern')} icon={<Pencil className="size-4" />} onClick={() => setEditing(u)} />
                  <Button variant="ghost" title={t('Entfernen')} icon={<Trash2 className="size-4" />} onClick={() => confirm(t('Zugriff für {name} entfernen?', { name: u.username })) && act(() => api.del(`/api/servers/${serverId}/users/${u.id}`), t('Zugriff entfernt.'))} />
                </div>
              </div>
            ))}
            {data.invites.map((i) => (
              <div key={i.id} className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
                <div className="min-w-0">
                  <p className="flex items-center gap-2 font-medium"><Link2 className="size-4 text-muted" /> {t('Offene Einladung')}{i.note ? `: ${i.note}` : ''}</p>
                  <p className="text-xs text-muted">{i.permissions.map((p) => PERMISSION_LABELS[p]?.label ?? p).join(' · ')} · {t('gültig bis {date}', { date: fmt(i.expires_at) })}</p>
                </div>
                <Button variant="ghost" title={t('Einladung zurückziehen')} icon={<Trash2 className="size-4" />} onClick={() => act(() => api.del(`/api/servers/${serverId}/invites/${i.id}`), t('Einladung zurückgezogen.'))} />
              </div>
            ))}
          </div>
        )}
      </div>

      <Modal open={inviting} onClose={() => setInviting(false)} title={t('Person einladen')}>
        {link ? (
          <div className="space-y-4">
            <Alert kind="ok">{mailed ? t('Einladung per E-Mail verschickt. Du kannst den Link auch selbst weitergeben – er gilt 7 Tage und nur einmal.') : t('Einladung erstellt. Schicke diesen Link an die Person – er gilt 7 Tage und nur einmal.')}</Alert>
            <div className="flex gap-2">
              <Input readOnly value={link} className="font-mono text-xs" onFocus={(e) => e.target.select()} />
              <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => navigator.clipboard?.writeText(link)}>{t('Kopieren')}</Button>
            </div>
            <p className="text-xs text-muted">{t('Der Link wird nur jetzt angezeigt. Wer ihn hat, kann die Einladung annehmen – also nur an die richtige Person schicken.')}</p>
            <div className="flex justify-end"><Button onClick={() => setInviting(false)}>{t('Fertig')}</Button></div>
          </div>
        ) : (
          <div className="space-y-4">
            <div className="grid gap-4 sm:grid-cols-2">
              <Field label={t('E-Mail (optional)')} hint={t('Link direkt per E-Mail schicken')}><Input type="email" value={email} onChange={(e) => setEmail(e.target.value)} /></Field>
              <Field label={t('Notiz (optional)')} hint={t('Nur für dich, z. B. „Max“')}><Input value={note} onChange={(e) => setNote(e.target.value)} maxLength={100} /></Field>
            </div>
            <div>
              <p className="mb-2 text-sm font-medium">{t('Rechte')}</p>
              <PermPicker all={data.permissions} value={perms} onChange={setPerms} />
            </div>
            <div className="flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setInviting(false)}>{t('Abbrechen')}</Button>
              <Button loading={busy} disabled={perms.length === 0} onClick={invite}>{t('Link erstellen')}</Button>
            </div>
          </div>
        )}
      </Modal>

      {editing && (
        <Modal open onClose={() => setEditing(null)} title={t('Rechte von {name}', { name: editing.username })}>
          <div className="space-y-4">
            <PermPicker all={data.permissions} value={editing.permissions} onChange={(p) => setEditing({ ...editing, permissions: p })} />
            <div className="flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setEditing(null)}>{t('Abbrechen')}</Button>
              <Button disabled={editing.permissions.length === 0} onClick={() => { const u = editing; setEditing(null); act(() => api.put(`/api/servers/${serverId}/users/${u.id}`, { permissions: u.permissions }), t('Rechte gespeichert.')) }}>{t('Speichern')}</Button>
            </div>
          </div>
        </Modal>
      )}
    </Card>
  )
}
