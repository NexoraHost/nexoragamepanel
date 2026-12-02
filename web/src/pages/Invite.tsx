import { useEffect, useState, type FormEvent } from 'react'
import { Check, LogIn, UserPlus } from 'lucide-react'
import { api, PERMISSION_LABELS, type Permission } from '../api'
import { useAuth } from '../auth'
import { useBranding } from '../branding'
import { BrandFooter, Logo } from '../components/Layout'
import { Alert, Button, Field, Input, Spinner, cx } from '../components/ui'
import { LoginBackdrop } from './Login'
import { locale, t } from '../i18n'

type InviteInfo = { server: string; game: string | null; invited_by: string; permissions: Permission[]; expires_at: string; logged_in_as: string | null; registration: boolean }

/** Einladung auf einen Server annehmen – angemeldet mit einem Klick, sonst anmelden oder Konto anlegen. */
export default function Invite({ token }: { token: string }) {
  const { user, login, verify2fa, refresh } = useAuth()
  const [ticket, setTicket] = useState<string | null>(null)
  const [code, setCode] = useState('')
  const { branding } = useBranding()
  const [info, setInfo] = useState<InviteInfo | null>(null)
  const [error, setError] = useState('')
  const [mode, setMode] = useState<'login' | 'register'>('register')
  const [form, setForm] = useState({ login: '', password: '', username: '', email: '', password2: '' })
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    api.get<InviteInfo>(`/api/invites/${encodeURIComponent(token)}`).then(setInfo).catch((e) => setError(e.message))
  }, [token])

  const done = (serverId: string) => window.location.replace(`/server/${serverId}`)

  async function accept() {
    setBusy(true)
    setError('')
    try {
      const r = await api.post<{ server_id: string }>(`/api/invites/${encodeURIComponent(token)}/accept`)
      done(r.server_id)
    } catch (e) {
      setError((e as Error).message)
      setBusy(false)
    }
  }

  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      if (ticket) {
        await verify2fa(ticket, code)
        const r = await api.post<{ server_id: string }>(`/api/invites/${encodeURIComponent(token)}/accept`)
        done(r.server_id)
      } else if (mode === 'login') {
        const tk = await login(form.login, form.password)
        if (tk) {
          setTicket(tk)
          setBusy(false)
          return
        }
        const r = await api.post<{ server_id: string }>(`/api/invites/${encodeURIComponent(token)}/accept`)
        done(r.server_id)
      } else {
        if (form.password !== form.password2) throw new Error(t('Die Passwörter stimmen nicht überein'))
        const r = await api.post<{ server_id: string }>(`/api/invites/${encodeURIComponent(token)}/register`, { username: form.username, email: form.email, password: form.password })
        await refresh()
        done(r.server_id)
      }
    } catch (err) {
      setError((err as Error).message)
      setBusy(false)
    }
  }

  return (
    <div className="relative flex min-h-full items-center justify-center overflow-hidden px-4 py-10">
      <LoginBackdrop branding={branding} />
      <div className="relative w-full max-w-md">
        <div className="mb-8 flex justify-center"><Logo large /></div>
        <div className="space-y-5 rounded-2xl border border-line bg-surface p-6 shadow-2xl shadow-black/30">
          {!info && !error && <Spinner />}
          {!info && error && (
            <>
              <h1 className="text-lg font-semibold">{t('Einladung')}</h1>
              <Alert>{error}</Alert>
              <a href="/" className="text-sm text-accent">{t('Zur Startseite')}</a>
            </>
          )}
          {info && (
            <>
              <div>
                <h1 className="text-lg font-semibold">{t('Einladung zu „{server}“', { server: info.server })}</h1>
                <p className="text-sm text-muted">
                  {info.game ? t('{name} lädt dich ein ({game}).', { name: info.invited_by, game: info.game }) : t('{name} lädt dich ein.', { name: info.invited_by })}{' '}
                  {t('Gültig bis {date}.', { date: new Date(info.expires_at).toLocaleDateString(locale()) })}
                </p>
              </div>
              <div>
                <p className="mb-2 text-xs font-medium uppercase tracking-wide text-muted">{t('Du darfst')}</p>
                <ul className="grid gap-1.5 text-sm sm:grid-cols-2">
                  {info.permissions.map((p) => (
                    <li key={p} className="flex items-center gap-2"><Check className="size-4 text-ok" /> {PERMISSION_LABELS[p]?.label ?? p}</li>
                  ))}
                </ul>
              </div>
              {error && <Alert>{error}</Alert>}
              {user ? (
                <div className="space-y-3">
                  <p className="text-sm text-muted">{t('Angemeldet als')} <span className="font-medium text-fg">{user.username}</span>.</p>
                  <Button className="w-full" loading={busy} icon={<Check className="size-4" />} onClick={accept}>{t('Einladung annehmen')}</Button>
                </div>
              ) : (
                <form onSubmit={submit} className="space-y-4">
                  <div className="grid grid-cols-2 gap-1 rounded-lg bg-surface-2 p-1 text-sm">
                    {(['register', 'login'] as const).map((m) => (
                      <button key={m} type="button" onClick={() => setMode(m)} disabled={m === 'register' && !info.registration} className={cx('rounded-md px-3 py-1.5 disabled:opacity-40', mode === m ? 'bg-surface font-medium shadow' : 'text-muted')}>
                        {m === 'register' ? t('Neues Konto') : t('Ich habe ein Konto')}
                      </button>
                    ))}
                  </div>
                  {ticket ? (
                    <>
                      <Field label={t('Code aus der Authenticator-App')}><Input autoFocus inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} maxLength={20} required /></Field>
                      <Button type="submit" className="w-full" loading={busy} icon={<LogIn className="size-4" />}>{t('Bestätigen & annehmen')}</Button>
                    </>
                  ) : mode === 'login' || !info.registration ? (
                    <>
                      <Field label={t('Benutzername oder E-Mail')}><Input autoComplete="username" value={form.login} onChange={(e) => setForm({ ...form, login: e.target.value })} required /></Field>
                      <Field label={t('Passwort')}><Input type="password" autoComplete="current-password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} required /></Field>
                      <Button type="submit" className="w-full" loading={busy} icon={<LogIn className="size-4" />}>{t('Anmelden & annehmen')}</Button>
                    </>
                  ) : (
                    <>
                      <Field label={t('Benutzername')} hint={t('3–32 Zeichen: Buchstaben, Zahlen, . _ -')}><Input autoComplete="username" value={form.username} onChange={(e) => setForm({ ...form, username: e.target.value })} required minLength={3} maxLength={32} /></Field>
                      <Field label={t('E-Mail')}><Input type="email" autoComplete="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} required /></Field>
                      <div className="grid gap-4 sm:grid-cols-2">
                        <Field label={t('Passwort')} hint={t('mind. 10 Zeichen')}><Input type="password" autoComplete="new-password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} required minLength={10} /></Field>
                        <Field label={t('Wiederholen')}><Input type="password" autoComplete="new-password" value={form.password2} onChange={(e) => setForm({ ...form, password2: e.target.value })} required minLength={10} /></Field>
                      </div>
                      <Button type="submit" className="w-full" loading={busy} icon={<UserPlus className="size-4" />}>{t('Konto anlegen & annehmen')}</Button>
                    </>
                  )}
                </form>
              )}
            </>
          )}
        </div>
        <BrandFooter className="mt-6 justify-center" />
      </div>
    </div>
  )
}
