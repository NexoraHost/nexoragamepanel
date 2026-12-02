import { useState, type FormEvent } from 'react'
import { KeyRound } from 'lucide-react'
import { api } from '../api'
import { useBranding } from '../branding'
import { Alert, Button, Field, Input } from '../components/ui'
import { AuthCard, LoginBackdrop } from './Login'
import { t } from '../i18n'

/** Neues Passwort über den Link aus der E-Mail festlegen (Passwort vergessen oder neues Konto). */
export default function ResetPassword({ token }: { token: string }) {
  const { branding } = useBranding()
  const [pw, setPw] = useState({ a: '', b: '' })
  const [error, setError] = useState('')
  const [done, setDone] = useState(false)
  const [busy, setBusy] = useState(false)

  async function submit(e: FormEvent) {
    e.preventDefault()
    setError('')
    if (pw.a !== pw.b) return setError(t('Die Passwörter stimmen nicht überein'))
    setBusy(true)
    try {
      await api.post('/api/auth/reset', { token, password: pw.a })
      setDone(true)
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="relative flex min-h-full items-center justify-center overflow-hidden px-4 py-10">
      <LoginBackdrop branding={branding} />
      <AuthCard title={t('Passwort festlegen')} text={done ? undefined : t('Wähle ein Passwort mit mindestens 10 Zeichen.')}>
        {done ? (
          <div className="space-y-4">
            <Alert kind="ok">{t('Passwort gespeichert. Du kannst dich jetzt anmelden.')}</Alert>
            <a href="/"><Button className="w-full">{t('Zur Anmeldung')}</Button></a>
          </div>
        ) : (
          <form onSubmit={submit} className="space-y-4">
            {error && <Alert>{error}</Alert>}
            <Field label={t('Neues Passwort')}><Input type="password" autoComplete="new-password" autoFocus value={pw.a} onChange={(e) => setPw({ ...pw, a: e.target.value })} minLength={10} required /></Field>
            <Field label={t('Wiederholen')}><Input type="password" autoComplete="new-password" value={pw.b} onChange={(e) => setPw({ ...pw, b: e.target.value })} minLength={10} required /></Field>
            <Button type="submit" loading={busy} icon={<KeyRound className="size-4" />} className="w-full">{t('Speichern')}</Button>
          </form>
        )}
      </AuthCard>
    </div>
  )
}
