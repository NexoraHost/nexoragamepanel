import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { ArrowRight, Check, Globe, Loader2, LockKeyhole, RefreshCw, ShieldCheck, UserRound } from 'lucide-react'
import { api, ApiError } from '../api'
import { t } from '../i18n'
import { Logo } from '../components/Layout'
import { Alert, Button, Field, Input, cx } from '../components/ui'

type Dns = { ok: boolean; resolves_to: string[]; expected: string[]; hint: string | null }

const STEPS = [
  { label: t('Code'), icon: LockKeyhole },
  { label: t('Domain'), icon: Globe },
  { label: t('Administrator'), icon: UserRound },
  { label: t('Fertig'), icon: ShieldCheck },
]

function Stepper({ step }: { step: number }) {
  return (
    <ol className="mb-8 flex items-center justify-between gap-1">
      {STEPS.map((s, i) => {
        const done = i < step
        const active = i === step
        const Icon = s.icon
        return (
          <li key={s.label} className="flex flex-1 items-center gap-1 last:flex-none">
            <div className="flex flex-col items-center gap-1.5">
              <div className={cx('grid size-9 place-items-center rounded-full border-2 transition-colors', done ? 'border-accent bg-accent text-on-accent' : active ? 'border-accent text-accent' : 'border-line text-muted')}>
                {done ? <Check className="size-4" /> : <Icon className="size-4" />}
              </div>
              <span className={cx('hidden text-xs sm:block', active ? 'font-medium text-fg' : 'text-muted')}>{s.label}</span>
            </div>
            {i < STEPS.length - 1 && <div className={cx('mb-5 h-0.5 flex-1 rounded sm:mb-6', done ? 'bg-accent' : 'bg-line')} />}
          </li>
        )
      })}
    </ol>
  )
}

function Panel({ title, text, children }: { title: string; text: ReactNode; children: ReactNode }) {
  return (
    <div className="rounded-2xl border border-line bg-surface p-6 shadow-2xl shadow-black/30 sm:p-8">
      <h1 className="text-xl font-semibold">{title}</h1>
      <p className="mt-1 mb-6 text-sm text-muted">{text}</p>
      {children}
    </div>
  )
}

export default function Setup({ initialDomain, serverIps }: { initialDomain: string | null; serverIps: string[] }) {
  const [step, setStep] = useState(0)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [code, setCode] = useState('')
  const [domain, setDomain] = useState(initialDomain ?? '')
  const [email, setEmail] = useState('')
  const [dns, setDns] = useState<Dns | null>(null)
  const [admin, setAdmin] = useState({ username: 'admin', password: '', confirm: '' })
  const [target, setTarget] = useState<string | null>(null)
  const [waited, setWaited] = useState(0)

  async function run(fn: () => Promise<void>) {
    setBusy(true)
    setError('')
    try {
      await fn()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  const submitCode = (e: FormEvent) => (e.preventDefault(), run(async () => {
    await api.post('/api/setup/verify', { code })
    setStep(1)
  }))

  const submitDomain = (e?: FormEvent) => (e?.preventDefault(), run(async () => {
    const r = await api.post<{ ok: boolean; dns: Dns }>('/api/setup/domain', { domain, email })
    setDns(r.dns)
    if (r.ok) setStep(2)
  }))

  const submitAdmin = (e: FormEvent) => (e.preventDefault(), run(async () => {
    if (admin.password !== admin.confirm) throw new Error(t('Die Passwörter stimmen nicht überein'))
    try {
      await api.post('/api/setup/admin', { username: admin.username, password: admin.password })
    } catch (err) {
      // Admin schon angelegt (z. B. Seite neu geladen) → weiter.
      if (!(err instanceof ApiError && err.status === 409) && !(err as Error).message.includes('existiert bereits')) throw err
    }
    setStep(3)
  }))

  const finish = () => run(async () => {
    const r = await api.post<{ url: string }>('/api/setup/finish')
    setTarget(r.url)
  })

  // Nach dem Abschluss warten, bis HTTPS unter der Domain erreichbar ist, dann weiterleiten.
  useEffect(() => {
    if (!target) return
    let stop = false
    const tick = async () => {
      while (!stop) {
        try {
          await fetch(`${target}/api/health`, { mode: 'no-cors', cache: 'no-store' })
          if (!stop) window.location.href = target
          return
        } catch {
          setWaited((w) => w + 3)
          await new Promise((r) => setTimeout(r, 3000))
        }
      }
    }
    tick()
    return () => {
      stop = true
    }
  }, [target])

  const ipList = (dns?.expected.length ? dns.expected : serverIps).filter((ip) => !ip.includes(':'))

  return (
    <div className="relative flex min-h-full items-start justify-center overflow-hidden px-4 py-10 sm:items-center">
      <div className="pointer-events-none absolute -top-40 left-1/2 size-[600px] -translate-x-1/2 rounded-full bg-accent/10 blur-3xl" />
      <div className="relative w-full max-w-xl">
        <div className="mb-8 flex justify-center"><Logo /></div>
        <Stepper step={target ? 4 : step} />
        {error && <div className="mb-4"><Alert>{error}</Alert></div>}

        {step === 0 && (
          <Panel title={t('Willkommen!')} text={<>{t('Richte dein Panel in wenigen Schritten ein.')} {t('Gib dazu den Einrichtungscode ein, den der Installer im Terminal angezeigt hat.')}</>}>
            <form onSubmit={submitCode} className="space-y-4">
              <Field label={t('Einrichtungscode')} hint={t('Code verloren? Im Terminal: nexo-panel setup-code')}>
                <Input autoFocus value={code} onChange={(e) => setCode(e.target.value.toUpperCase())} placeholder="XXXX-XXXX" className="text-center font-mono text-lg tracking-[0.3em]" maxLength={9} required />
              </Field>
              <Button type="submit" loading={busy} className="w-full" icon={<ArrowRight className="size-4" />}>{t('Weiter')}</Button>
            </form>
          </Panel>
        )}

        {step === 1 && (
          <Panel title={t('Domain festlegen')} text={t('Unter dieser Adresse erreichen dich deine Kunden. Sie ist Pflicht – nur so gibt es ein HTTPS-Zertifikat und sichere Logins.')}>
            <form onSubmit={submitDomain} className="space-y-4">
              <Field label={t('Domain')}><Input autoFocus value={domain} onChange={(e) => setDomain(e.target.value)} placeholder={t('panel.deine-firma.de')} required /></Field>
              <Field label={t('E-Mail')} hint={t("Für den Administrator und Let's Encrypt (Hinweise zum Zertifikat).")}><Input type="email" value={email} onChange={(e) => setEmail(e.target.value)} placeholder={t('admin@deine-firma.de')} required /></Field>
              {ipList.length > 0 && !dns && (
                <div className="rounded-lg border border-line bg-bg/60 p-4 text-sm">
                  <p className="mb-2 font-medium">{t('Vorher beim Domain-Anbieter eintragen:')}</p>
                  <code className="block font-mono text-xs text-muted">{(domain || t('panel.deine-firma.de'))}  A  {ipList[0]}</code>
                </div>
              )}
              {dns && !dns.ok && (
                <div className="space-y-2 rounded-lg border border-warn/30 bg-warn/10 p-4 text-sm">
                  <p className="font-medium text-warn">{t('Die Domain zeigt noch nicht auf diesen Server.')}</p>
                  {dns.hint && <p>{dns.hint}</p>}
                  <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 font-mono text-xs">
                    <dt className="text-muted">{t('Benötigt:')}</dt><dd>{domain}  A  {ipList[0] ?? '–'}</dd>
                    <dt className="text-muted">{t('Aktuell:')}</dt><dd>{dns.resolves_to.length ? dns.resolves_to.join(', ') : t('kein Eintrag')}</dd>
                  </dl>
                </div>
              )}
              <Button type="submit" loading={busy} className="w-full" icon={dns && !dns.ok ? <RefreshCw className="size-4" /> : <ArrowRight className="size-4" />}>
                {dns && !dns.ok ? t('Erneut prüfen') : t('Prüfen und weiter')}
              </Button>
            </form>
          </Panel>
        )}

        {step === 2 && (
          <Panel title={t('Administrator anlegen')} text={t('Mit diesem Konto verwaltest du Nodes, Spiele, Kunden und das Design.')}>
            <form onSubmit={submitAdmin} className="space-y-4">
              <Field label={t('Benutzername')}><Input autoFocus value={admin.username} onChange={(e) => setAdmin({ ...admin, username: e.target.value })} autoComplete="username" required /></Field>
              <Field label={t('Passwort')} hint={t('Mindestens 10 Zeichen')}><Input type="password" value={admin.password} onChange={(e) => setAdmin({ ...admin, password: e.target.value })} autoComplete="new-password" minLength={10} required /></Field>
              <Field label={t('Passwort wiederholen')}><Input type="password" value={admin.confirm} onChange={(e) => setAdmin({ ...admin, confirm: e.target.value })} autoComplete="new-password" required /></Field>
              <Button type="submit" loading={busy} className="w-full" icon={<ArrowRight className="size-4" />}>{t('Weiter')}</Button>
            </form>
          </Panel>
        )}

        {step === 3 && !target && (
          <Panel title={t('Fast geschafft')} text={t('Zum Abschluss wird HTTPS für deine Domain eingerichtet. Danach geht es direkt zur Anmeldung.')}>
            <dl className="mb-6 space-y-2 text-sm">
              {[[t('Adresse'), `https://${domain}`], [t('Administrator'), admin.username]].map(([k, v]) => (
                <div key={k} className="flex justify-between gap-4 border-b border-line pb-2"><dt className="text-muted">{k}</dt><dd className="font-medium">{v}</dd></div>
              ))}
            </dl>
            <Button onClick={finish} loading={busy} className="w-full" icon={<ShieldCheck className="size-4" />}>{t('Einrichtung abschließen')}</Button>
          </Panel>
        )}

        {target && (
          <Panel title={t('HTTPS wird eingerichtet …')} text={t("Das Zertifikat wird bei Let's Encrypt angefordert. Das dauert meist unter einer Minute.")}>
            <div className="flex items-center gap-3 text-sm">
              <Loader2 className="size-5 animate-spin text-accent" />
              <span>{t('Warte auf {target}', { target })} {waited > 0 && <span className="text-muted">({waited}s)</span>}</span>
            </div>
            {waited >= 90 && (
              <p className="mt-4 text-sm text-muted">
                {t('Dauert es länger? Prüfe, ob Port 80 und 443 erreichbar sind. Du kannst die Seite auch direkt öffnen:')} <a className="text-accent underline" href={target}>{target}</a>
              </p>
            )}
          </Panel>
        )}
      </div>
    </div>
  )
}
