import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { DemoLogin } from '../components/Demo'
import { KeyRound, LogIn, Mail, ShieldCheck } from 'lucide-react'
import { api } from '../api'
import { useAuth } from '../auth'
import { useBranding, type Branding } from '../branding'
import { BrandFooter, Logo } from '../components/Layout'
import { Alert, Button, Field, Input, cx } from '../components/ui'
import { LangToggle } from '../components/LangToggle'
import { t } from '../i18n'

/** Hintergrund der Login-Seite (auch für die Vorschau im Design-Editor). */
export function LoginBackdrop({ branding }: { branding: Branding | null }) {
  const mode = branding?.settings.login_background ?? 'gradient'
  if (mode === 'image' && branding?.background_url) {
    return (
      <>
        <div className="pointer-events-none absolute inset-0 bg-cover bg-center" style={{ backgroundImage: `url(${branding.background_url})` }} />
        <div className="pointer-events-none absolute inset-0 bg-bg/60 backdrop-blur-[2px]" />
      </>
    )
  }
  if (mode === 'plain') return null
  return (
    <>
      {/* Raster, das nach außen ausblendet, und Glut von unten. */}
      <div className="nf-grid pointer-events-none absolute inset-0 [mask-image:radial-gradient(ellipse_at_center,black_20%,transparent_70%)]" />
      <div className="pointer-events-none absolute -bottom-48 left-1/2 h-[420px] w-[900px] -translate-x-1/2 rounded-[50%] bg-accent/20 blur-3xl" />
    </>
  )
}

/** Öffentliche Seiten des Hosters (Regeln, FAQ …), die auf der Login-Seite verlinkt sein sollen. */
function CmsLoginLinks() {
  const [links, setLinks] = useState<{ slug: string; title: string }[]>([])
  useEffect(() => {
    api.get<{ slug: string; title: string; on_login: boolean }[]>('/api/cms/nav').then((n) => setLinks(n.filter((x) => x.on_login))).catch(() => {})
  }, [])
  if (links.length === 0) return null
  return (
    <div className="mt-5 flex flex-wrap justify-center gap-x-4 gap-y-1 text-sm">
      {links.map((l) => <a key={l.slug} href={`/seite/${l.slug}`} className="text-muted hover:text-accent">{t(l.title)}</a>)}
    </div>
  )
}

export function LoginCard({ preview, onSubmit, error, busy, form, setForm, extra }: {
  preview?: boolean
  extra?: ReactNode
  onSubmit?: (e: FormEvent) => void
  error?: string
  busy?: boolean
  form?: { login: string; password: string }
  setForm?: (f: { login: string; password: string }) => void
}) {
  const { branding } = useBranding()
  const s = branding?.settings
  return (
    <div className="relative w-full max-w-sm">
      <div className="mb-8 flex justify-center">
        <Logo large />
      </div>
      <form onSubmit={onSubmit ?? ((e) => e.preventDefault())} className="nf-card space-y-4 rounded-lg border border-line border-t-2 border-t-accent bg-surface/95 p-6 shadow-2xl shadow-black/40 backdrop-blur">
        <div>
          <h1 className="text-xl font-bold tracking-tight">{s?.login_title ? t(s.login_title) : t('Anmelden')}</h1>
          {s?.login_text && <p className="text-sm text-muted">{t(s.login_text)}</p>}
        </div>
        {error && <Alert>{error}</Alert>}
        <Field label={t('Benutzername oder E-Mail')}>
          <Input autoFocus={!preview} readOnly={preview} tabIndex={preview ? -1 : undefined} autoComplete="username" value={form?.login ?? ''} onChange={(e) => setForm?.({ ...form!, login: e.target.value })} required />
        </Field>
        <Field label={t('Passwort')}>
          <Input type="password" readOnly={preview} tabIndex={preview ? -1 : undefined} autoComplete="current-password" value={form?.password ?? ''} onChange={(e) => setForm?.({ ...form!, password: e.target.value })} required />
        </Field>
        <Button type={preview ? 'button' : 'submit'} tabIndex={preview ? -1 : undefined} loading={busy} icon={<LogIn className="size-4" />} className="w-full">
          {t('Anmelden')}
        </Button>
        {extra}
      </form>
      {!preview && <CmsLoginLinks />}
      <BrandFooter className="mt-6 justify-center" />
    </div>
  )
}

/** Kleine Karte im Stil der Anmeldung (Code-Eingabe, Passwort vergessen). */
export function AuthCard({ title, text, children }: { title: string; text?: ReactNode; children: ReactNode }) {
  return (
    <div className="relative w-full max-w-sm">
      <div className="mb-8 flex justify-center"><Logo large /></div>
      <div className="nf-card space-y-4 rounded-lg border border-line border-t-2 border-t-accent bg-surface/95 p-6 shadow-2xl shadow-black/40 backdrop-blur">
        <div>
          <h1 className="text-lg font-semibold">{title}</h1>
          {text && <p className="text-sm text-muted">{text}</p>}
        </div>
        {children}
      </div>
      <BrandFooter className="mt-6 justify-center" />
    </div>
  )
}

export default function Login() {
  const { login, verify2fa } = useAuth()
  const { branding } = useBranding()
  const [form, setForm] = useState({ login: '', password: '' })
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [ticket, setTicket] = useState<string | null>(null)
  const [code, setCode] = useState('')
  const [mode, setMode] = useState<'login' | 'forgot' | 'sent'>('login')
  const [resetAvailable, setResetAvailable] = useState(false)

  useEffect(() => {
    api.get<{ password_reset: boolean }>('/api/auth/options').then((o) => setResetAvailable(o.password_reset)).catch(() => {})
  }, [])

  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      const tk = await login(form.login, form.password)
      if (tk) setTicket(tk)
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  async function submitCode(e: FormEvent) {
    e.preventDefault()
    if (!ticket) return
    setBusy(true)
    setError('')
    try {
      await verify2fa(ticket, code)
    } catch (err) {
      setError((err as Error).message)
      setCode('')
    } finally {
      setBusy(false)
    }
  }

  async function submitForgot(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      await api.post('/api/auth/forgot', { login: form.login })
      setMode('sent')
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  let card: ReactNode
  if (ticket) {
    card = (
      <AuthCard title={t('Bestätigungscode')} text={t('Gib den 6-stelligen Code aus deiner Authenticator-App ein – oder einen deiner Wiederherstellungscodes.')}>
        <form onSubmit={submitCode} className="space-y-4">
          {error && <Alert>{error}</Alert>}
          <Field label={t('Code')}>
            <Input autoFocus inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} maxLength={20} className="text-center font-mono text-lg tracking-widest" required />
          </Field>
          <Button type="submit" loading={busy} icon={<ShieldCheck className="size-4" />} className="w-full">{t('Bestätigen')}</Button>
          <button type="button" className="w-full text-center text-xs text-muted hover:text-fg" onClick={() => { setTicket(null); setCode(''); setError('') }}>{t('Zurück zur Anmeldung')}</button>
        </form>
      </AuthCard>
    )
  } else if (mode === 'forgot' || mode === 'sent') {
    card = (
      <AuthCard title={t('Passwort vergessen')} text={mode === 'sent' ? undefined : t('Wir schicken dir einen Link, mit dem du ein neues Passwort festlegst.')}>
        {mode === 'sent' ? (
          <div className="space-y-4">
            <Alert kind="ok">{t('Falls es ein Konto mit diesen Angaben gibt, ist jetzt eine E-Mail mit einem Link unterwegs (1 Stunde gültig).')}</Alert>
            <Button variant="secondary" className="w-full" onClick={() => setMode('login')}>{t('Zur Anmeldung')}</Button>
          </div>
        ) : (
          <form onSubmit={submitForgot} className="space-y-4">
            {error && <Alert>{error}</Alert>}
            <Field label={t('Benutzername oder E-Mail')}><Input autoFocus value={form.login} onChange={(e) => setForm({ ...form, login: e.target.value })} required /></Field>
            <Button type="submit" loading={busy} icon={<Mail className="size-4" />} className="w-full">{t('Link schicken')}</Button>
            <button type="button" className="w-full text-center text-xs text-muted hover:text-fg" onClick={() => setMode('login')}>{t('Zurück zur Anmeldung')}</button>
          </form>
        )}
      </AuthCard>
    )
  } else {
    card = (
      <LoginCard
        onSubmit={submit}
        error={error}
        busy={busy}
        form={form}
        setForm={setForm}
        extra={<>
          {resetAvailable && (
            <button type="button" className="flex w-full items-center justify-center gap-1.5 text-xs text-muted hover:text-fg" onClick={() => { setError(''); setMode('forgot') }}>
              <KeyRound className="size-3.5" /> {t('Passwort vergessen?')}
            </button>
          )}
          <DemoLogin onError={setError} />
        </>}
      />
    )
  }

  return (
    <div className={cx('relative flex min-h-full items-center justify-center overflow-hidden px-4 py-10')}>
      <LoginBackdrop branding={branding} />
      <div className="absolute top-4 right-4"><LangToggle /></div>
      {card}
    </div>
  )
}
