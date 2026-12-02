import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Bell, Copy, Download, FileDown, KeyRound, LogOut, Mail, Monitor, Send, ShieldCheck, ShieldOff, Trash2, X } from 'lucide-react'
import { api } from '../api'
import { locale, t } from '../i18n'
import { useAuth } from '../auth'
import { Alert, Button, Card, CardHeader, Field, Input, Modal, PageHeader, Spinner, Switch } from '../components/ui'

type Me = { username: string; email: string; is_admin: boolean; two_factor: boolean; recovery_left: number; two_factor_required: boolean }

function RecoveryCodes({ codes, onClose }: { codes: string[]; onClose: () => void }) {
  const text = codes.join('\n')
  return (
    <Modal open onClose={onClose} title={t('Wiederherstellungscodes')}>
      <div className="space-y-4">
        <Alert kind="info">{t('Bewahre diese Codes sicher auf (z. B. ausgedruckt oder im Passwort-Manager). Jeder Code funktioniert einmal, falls du dein Handy nicht hast. Sie werden nur jetzt angezeigt.')}</Alert>
        <pre className="grid grid-cols-2 gap-2 rounded-lg bg-surface-2 p-4 text-center font-mono text-sm">{codes.map((c) => <span key={c}>{c}</span>)}</pre>
        <div className="flex flex-wrap justify-end gap-2">
          <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => navigator.clipboard?.writeText(text)}>{t('Kopieren')}</Button>
          <a href={`data:text/plain;charset=utf-8,${encodeURIComponent(text + '\n')}`} download={t('wiederherstellungscodes.txt')}><Button variant="secondary" icon={<Download className="size-4" />}>{t('Herunterladen')}</Button></a>
          <Button onClick={onClose}>{t('Gespeichert')}</Button>
        </div>
      </div>
    </Modal>
  )
}

function TwoFactor({ me, reload }: { me: Me; reload: () => void }) {
  const [step, setStep] = useState<'idle' | 'password' | 'scan' | 'disable' | 'regen'>('idle')
  const [password, setPassword] = useState('')
  const [code, setCode] = useState('')
  const [setup, setSetup] = useState<{ secret: string; qr: string } | null>(null)
  const [codes, setCodes] = useState<string[] | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  const close = () => { setStep('idle'); setPassword(''); setCode(''); setError(''); setSetup(null) }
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

  return (
    <Card>
      <CardHeader
        title={<span className="flex items-center gap-2"><ShieldCheck className="size-4 text-accent" /> {t('Zwei-Faktor-Anmeldung')}</span>}
        subtitle={t('Zusätzlich zum Passwort ein Code aus einer App (z. B. Google Authenticator, Aegis, 1Password).')}
      />
      <div className="space-y-4 p-5">
        {me.two_factor_required && !me.two_factor && <Alert>{t('Für Administratoren ist die Zwei-Faktor-Anmeldung Pflicht. Bitte jetzt einrichten.')}</Alert>}
        {me.two_factor ? (
          <>
            <Alert kind="ok">{me.recovery_left === 1 ? t('Aktiv. Noch 1 Wiederherstellungscode übrig.') : t('Aktiv. Noch {n} Wiederherstellungscodes übrig.', { n: me.recovery_left })}</Alert>
            <div className="flex flex-wrap gap-2">
              <Button variant="secondary" onClick={() => setStep('regen')}>{t('Neue Wiederherstellungscodes')}</Button>
              {!me.two_factor_required && <Button variant="danger" icon={<ShieldOff className="size-4" />} onClick={() => setStep('disable')}>{t('Ausschalten')}</Button>}
            </div>
          </>
        ) : (
          <Button icon={<ShieldCheck className="size-4" />} onClick={() => setStep('password')}>{t('Einrichten')}</Button>
        )}
      </div>

      <Modal open={step === 'password' || step === 'scan'} onClose={close} title={t('Zwei-Faktor-Anmeldung einrichten')}>
        {step === 'password' ? (
          <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); run(async () => { setSetup(await api.post<{ secret: string; qr: string }>('/api/account/2fa/setup', { password })); setStep('scan') }) }}>
            {error && <Alert>{error}</Alert>}
            <Field label={t('Dein Passwort')}><Input type="password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} required /></Field>
            <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Weiter')}</Button></div>
          </form>
        ) : setup && (
          <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); run(async () => { const r = await api.post<{ recovery_codes: string[] }>('/api/account/2fa/enable', { code }); close(); setCodes(r.recovery_codes); reload() }) }}>
            {error && <Alert>{error}</Alert>}
            <p className="text-sm">{t('1. QR-Code mit der Authenticator-App scannen:')}</p>
            <div className="flex justify-center"><img src={setup.qr} alt={t('QR-Code')} className="size-52 rounded-lg bg-white p-2" /></div>
            <p className="text-center text-xs text-muted">{t('Oder Schlüssel eintippen:')} <code className="break-all font-mono">{setup.secret}</code></p>
            <Field label={t('2. Angezeigten Code eingeben')}><Input autoFocus inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} maxLength={7} className="text-center font-mono text-lg tracking-widest" required /></Field>
            <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Aktivieren')}</Button></div>
          </form>
        )}
      </Modal>

      <Modal open={step === 'disable'} onClose={close} title={t('Zwei-Faktor-Anmeldung ausschalten')}>
        <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); run(async () => { await api.post('/api/account/2fa/disable', { password, code }); close(); reload() }) }}>
          {error && <Alert>{error}</Alert>}
          <Field label={t('Dein Passwort')}><Input type="password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} required /></Field>
          <Field label={t('Aktueller Code oder Wiederherstellungscode')}><Input value={code} onChange={(e) => setCode(e.target.value)} required /></Field>
          <div className="flex justify-end"><Button type="submit" variant="danger" loading={busy}>{t('Ausschalten')}</Button></div>
        </form>
      </Modal>

      <Modal open={step === 'regen'} onClose={close} title={t('Neue Wiederherstellungscodes')}>
        <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); run(async () => { const r = await api.post<{ recovery_codes: string[] }>('/api/account/2fa/recovery', { password }); close(); setCodes(r.recovery_codes); reload() }) }}>
          {error && <Alert>{error}</Alert>}
          <p className="text-sm text-muted">{t('Die alten Codes werden ungültig.')}</p>
          <Field label={t('Dein Passwort')}><Input type="password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} required /></Field>
          <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Erzeugen')}</Button></div>
        </form>
      </Modal>
      {codes && <RecoveryCodes codes={codes} onClose={() => setCodes(null)} />}
    </Card>
  )
}

function PasswordCard() {
  const [f, setF] = useState({ current: '', a: '', b: '' })
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  async function submit(e: FormEvent) {
    e.preventDefault()
    setMsg(null)
    if (f.a !== f.b) return setMsg({ kind: 'error', text: t('Die neuen Passwörter stimmen nicht überein') })
    setBusy(true)
    try {
      await api.put('/api/account/password', { current: f.current, password: f.a })
      setF({ current: '', a: '', b: '' })
      setMsg({ kind: 'ok', text: t('Passwort geändert. Andere Geräte wurden abgemeldet.') })
    } catch (err) {
      setMsg({ kind: 'error', text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><KeyRound className="size-4 text-accent" /> {t('Passwort')}</span>} />
      <form onSubmit={submit} className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        <Field label={t('Aktuelles Passwort')}><Input type="password" autoComplete="current-password" value={f.current} onChange={(e) => setF({ ...f, current: e.target.value })} required /></Field>
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label={t('Neues Passwort')} hint={t('mind. 10 Zeichen')}><Input type="password" autoComplete="new-password" value={f.a} onChange={(e) => setF({ ...f, a: e.target.value })} minLength={10} required /></Field>
          <Field label={t('Wiederholen')}><Input type="password" autoComplete="new-password" value={f.b} onChange={(e) => setF({ ...f, b: e.target.value })} minLength={10} required /></Field>
        </div>
        <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Ändern')}</Button></div>
      </form>
    </Card>
  )
}

function EmailCard({ me, reload }: { me: Me; reload: () => void }) {
  const [f, setF] = useState({ email: me.email, password: '' })
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setMsg(null)
    try {
      await api.put('/api/account/email', f)
      setF({ ...f, password: '' })
      setMsg({ kind: 'ok', text: t('E-Mail-Adresse geändert.') })
      reload()
    } catch (err) {
      setMsg({ kind: 'error', text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Mail className="size-4 text-accent" /> {t('E-Mail-Adresse')}</span>} subtitle={t('Für „Passwort vergessen“ und Benachrichtigungen.')} />
      <form onSubmit={submit} className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        <Field label={t('E-Mail')}><Input type="email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} required /></Field>
        <Field label={t('Passwort zur Bestätigung')}><Input type="password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} required /></Field>
        <div className="flex justify-end"><Button type="submit" loading={busy} disabled={f.email === me.email}>{t('Speichern')}</Button></div>
      </form>
    </Card>
  )
}

type NotifyPrefs = {
  email: boolean
  discord: boolean
  events: string[]
  muted_servers: string[]
  available: { key: string; admin: boolean; default: boolean }[]
  mail_configured: boolean
}

const EVENT_LABELS: Record<string, [string, string]> = {
  crash: [t('Server abgestürzt'), t('Der Server hat sich unerwartet beendet.')],
  backup_failed: [t('Backup fehlgeschlagen'), t('Ein Backup konnte nicht erstellt oder hochgeladen werden.')],
  backup_ok: [t('Backup fertig'), t('Bei jedem erfolgreichen Backup.')],
  disk_full: [t('Speicherplatz fast voll'), t('Ab 90 % belegt.')],
  server_moved: [t('Server umgezogen'), t('Der Server läuft auf einem anderen Node – mit neuer Adresse.')],
  schedule_failed: [t('Zeitplan fehlgeschlagen'), t('Eine Aufgabe eines Zeitplans hat nicht geklappt.')],
  resources: [t('Arbeitsspeicher dauerhaft voll'), t('Der Server braucht vermutlich mehr RAM.')],
  node_offline: [t('Node nicht erreichbar'), t('Ein Node antwortet seit 90 Sekunden nicht.')],
  node_back: [t('Node wieder da'), t('Ein Node ist wieder erreichbar.')],
  transfer_failed: [t('Umzug fehlgeschlagen'), t('Ein Server-Umzug zwischen Nodes ist gescheitert.')],
  panel_backup_failed: [t('Panel-Sicherung fehlgeschlagen'), t('Die tägliche Sicherung der Panel-Datenbank hat nicht geklappt.')],
  node_disk: [t('Platte eines Nodes fast voll'), t('Ab 85 % belegt – bevor Server nicht mehr speichern können.')],
}

function NotificationsCard() {
  const [p, setP] = useState<NotifyPrefs | null>(null)
  const [discord, setDiscord] = useState('')
  const [names, setNames] = useState<Record<string, string>>({})
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [busy, setBusy] = useState('')
  useEffect(() => {
    api.get<NotifyPrefs>('/api/account/notifications').then(setP).catch((e) => setMsg({ ok: false, text: e.message }))
    api.get<{ id: string; name: string }[]>('/api/servers').then((l) => setNames(Object.fromEntries(l.map((x) => [x.id, x.name])))).catch(() => {})
  }, [])
  if (!p) return msg ? <Alert>{msg.text}</Alert> : null

  async function save(next: NotifyPrefs, discordUrl?: string) {
    setBusy('save')
    setMsg(null)
    try {
      await api.put('/api/account/notifications', { email: next.email, events: next.events, muted_servers: next.muted_servers, ...(discordUrl !== undefined && { discord_url: discordUrl }) })
      setP({ ...next, discord: discordUrl === undefined ? next.discord : discordUrl.trim() !== '' })
      if (discordUrl !== undefined) setDiscord('')
      setMsg({ ok: true, text: t('Gespeichert.') })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy('')
    }
  }
  async function test() {
    setBusy('test')
    setMsg(null)
    try {
      const r = await api.post<{ sent: string[] }>('/api/account/notifications/test')
      setMsg({ ok: true, text: t('Test gesendet an: {list}', { list: r.sent.map((c) => (c === 'email' ? t('E-Mail') : 'Discord')).join(', ') }) })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy('')
    }
  }
  const toggleEvent = (k: string, on: boolean) => save({ ...p, events: on ? [...p.events, k] : p.events.filter((x) => x !== k) })
  const groups = [
    { title: t('Meine Server'), items: p.available.filter((e) => !e.admin) },
    { title: t('Betrieb (nur Administratoren)'), items: p.available.filter((e) => e.admin) },
  ].filter((g) => g.items.length)

  return (
    <Card className="lg:col-span-2">
      <CardHeader title={<span className="flex items-center gap-2"><Bell className="size-4 text-accent" />{t('Benachrichtigungen')}</span>} subtitle={t('Worüber und wie du informiert wirst. Einzelne Server stellst du in deren Einstellungen stumm.')}
        actions={<Button variant="secondary" icon={<Send className="size-4" />} loading={busy === 'test'} onClick={test}>{t('Test senden')}</Button>} />
      <div className="grid gap-6 p-5 lg:grid-cols-2">
        <div className="space-y-5">
          {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
          <label className="flex items-center justify-between gap-4">
            <span>
              <span className="block text-sm font-medium">{t('Per E-Mail')}</span>
              <span className="block text-xs text-muted">{p.mail_configured ? t('An deine hinterlegte E-Mail-Adresse.') : t('Der Anbieter hat noch keinen E-Mail-Versand eingerichtet.')}</span>
            </span>
            <Switch on={p.email} disabled={busy === 'save'} label={t('Per E-Mail')} onChange={(v) => save({ ...p, email: v })} />
          </label>
          <div>
            <p className="text-sm font-medium">{t('Per Discord')}</p>
            {p.discord ? (
              <div className="mt-2 flex items-center justify-between gap-3 rounded-lg border border-line px-3 py-2 text-sm">
                <span className="text-ok">{t('Discord-Webhook eingerichtet')}</span>
                <Button variant="ghost" className="px-2 py-1" icon={<X className="size-4" />} onClick={() => save(p, '')}>{t('Entfernen')}</Button>
              </div>
            ) : (
              <form className="mt-2 flex gap-2" onSubmit={(e) => { e.preventDefault(); if (discord.trim()) save(p, discord) }}>
                <Input value={discord} onChange={(e) => setDiscord(e.target.value)} placeholder="https://discord.com/api/webhooks/…" aria-label={t('Discord-Webhook-Adresse')} autoComplete="off" />
                <Button type="submit" variant="secondary" disabled={!discord.trim()}>{t('Speichern')}</Button>
              </form>
            )}
            <p className="mt-1 text-xs text-muted">{t('In Discord: Kanal bearbeiten → Integrationen → Webhooks → Neuer Webhook → URL kopieren.')}</p>
          </div>
          {p.muted_servers.length > 0 && (
            <div>
              <p className="text-sm font-medium">{t('Stummgeschaltete Server')}</p>
              <ul className="mt-2 flex flex-wrap gap-2">
                {p.muted_servers.map((id) => (
                  <li key={id} className="flex items-center gap-1 rounded-full border border-line py-1 pl-3 pr-1 text-xs">
                    {names[id] ?? id.slice(0, 8)}
                    <button type="button" aria-label={t('Wieder benachrichtigen')} title={t('Wieder benachrichtigen')} className="rounded-full p-0.5 text-muted hover:text-fg" onClick={() => save({ ...p, muted_servers: p.muted_servers.filter((x) => x !== id) })}><X className="size-3.5" /></button>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
        <div className="space-y-5">
          {groups.map((g) => (
            <div key={g.title}>
              <p className="mb-2 text-xs font-medium uppercase tracking-wide text-muted">{g.title}</p>
              <div className="space-y-2.5">
                {g.items.map((e) => (
                  <label key={e.key} className="flex cursor-pointer items-start gap-3">
                    <input type="checkbox" className="mt-0.5 accent-accent" checked={p.events.includes(e.key)} disabled={busy === 'save'} onChange={(ev) => toggleEvent(e.key, ev.target.checked)} />
                    <span>
                      <span className="block text-sm">{EVENT_LABELS[e.key]?.[0] ?? e.key}</span>
                      <span className="block text-xs text-muted">{EVENT_LABELS[e.key]?.[1]}</span>
                    </span>
                  </label>
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
    </Card>
  )
}

type Session = { id: string; current: boolean; ip: string | null; user_agent: string | null; created_at: string; last_seen_at: string }

/** Gerät aus dem User-Agent grob beschreiben (z. B. „Firefox · Windows“). */
function device(ua: string | null) {
  if (!ua) return t('Unbekanntes Gerät')
  const browser = /Edg\//.test(ua) ? 'Edge' : /OPR\//.test(ua) ? 'Opera' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : ua.split(/[ /]/)[0]
  const os = /Windows/.test(ua) ? 'Windows' : /Android/.test(ua) ? 'Android' : /iPhone|iPad/.test(ua) ? 'iOS' : /Mac OS/.test(ua) ? 'macOS' : /Linux/.test(ua) ? 'Linux' : ''
  return os ? `${browser} · ${os}` : browser
}

function SessionsCard() {
  const [list, setList] = useState<Session[] | null>(null)
  const [all, setAll] = useState(false)
  const [msg, setMsg] = useState('')
  const load = useCallback(() => api.get<Session[]>('/api/account/sessions').then(setList).catch(() => setList([])), [])
  useEffect(() => { load() }, [load])
  if (!list) return null
  const fmt = (d: string) => new Date(d).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' })
  async function end(id?: string) {
    setMsg('')
    try {
      if (id) await api.del(`/api/account/sessions/${id}`)
      else {
        const r = await api.del<{ ended: number }>('/api/account/sessions')
        setMsg(r.ended === 1 ? t('1 andere Sitzung beendet.') : t('{n} andere Sitzungen beendet.', { n: r.ended }))
      }
    } catch (e) {
      setMsg((e as Error).message)
    }
    load()
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Monitor className="size-4 text-accent" />{t('Angemeldete Geräte')}</span>} subtitle={t('Fremdes Gerät dabei? Abmelden und das Passwort ändern.')}
        actions={list.length > 1 && <Button variant="secondary" icon={<LogOut className="size-4" />} onClick={() => end()}>{t('Alle anderen abmelden')}</Button>} />
      {msg && <div className="px-5 pt-4"><Alert kind="info">{msg}</Alert></div>}
      <ul className="divide-y divide-line">
        {(all ? list : [...list.filter((x) => x.current), ...list.filter((x) => !x.current)].slice(0, 5)).map((x) => (
          <li key={x.id} className="flex items-center gap-3 px-5 py-3 text-sm">
            <div className="min-w-0 flex-1">
              <p className="font-medium">{device(x.user_agent)} {x.current && <span className="ml-1 rounded bg-ok/10 px-1.5 text-xs text-ok">{t('dieses Gerät')}</span>}</p>
              <p className="text-xs text-muted">{x.ip ?? '–'} · {t('angemeldet {at}', { at: fmt(x.created_at) })} · {t('zuletzt aktiv {at}', { at: fmt(x.last_seen_at) })}</p>
            </div>
            {!x.current && <Button variant="ghost" onClick={() => end(x.id)}>{t('Abmelden')}</Button>}
          </li>
        ))}
      </ul>
      {list.length > 5 && (
        <button type="button" onClick={() => setAll(!all)} className="w-full border-t border-line px-5 py-2.5 text-left text-xs text-muted hover:text-fg">
          {all ? t('Weniger anzeigen') : t('{n} weitere anzeigen', { n: list.length - 5 })}
        </button>
      )}
    </Card>
  )
}

/** DSGVO: Auskunft (Export) und Löschung. */
function PrivacyCard({ me }: { me: Me }) {
  const [open, setOpen] = useState(false)
  const [f, setF] = useState({ password: '', code: '' })
  const [err, setErr] = useState('')
  const [busy, setBusy] = useState(false)
  async function del(e: FormEvent) {
    e.preventDefault()
    setErr('')
    setBusy(true)
    try {
      await api.post('/api/account/delete', f)
      window.location.replace('/')
    } catch (er) {
      setErr((er as Error).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><FileDown className="size-4 text-accent" />{t('Meine Daten')}</span>} subtitle={t('Alles, was das Panel zu dir speichert, als Datei – oder das Konto löschen.')} />
      <div className="space-y-4 p-5">
        <a href="/api/account/export" className="inline-flex items-center gap-2 rounded-lg bg-surface-2 px-3.5 py-2 text-sm font-medium hover:text-accent"><Download className="size-4" />{t('Daten herunterladen (JSON)')}</a>
        {!me.is_admin && (
          <div className="border-t border-line pt-4">
            {!open ? (
              <Button variant="danger" icon={<Trash2 className="size-4" />} onClick={() => setOpen(true)}>{t('Konto löschen')}</Button>
            ) : (
              <form onSubmit={del} className="space-y-3">
                <Alert>{t('Dein Konto und deine persönlichen Angaben werden endgültig gelöscht. Gehören dir noch Server, wende dich bitte an den Anbieter.')}</Alert>
                {err && <Alert>{err}</Alert>}
                <Field label={t('Passwort zur Bestätigung')}><Input type="password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} required autoComplete="current-password" /></Field>
                {me.two_factor && <Field label={t('Code aus der App')}><Input value={f.code} onChange={(e) => setF({ ...f, code: e.target.value })} required inputMode="numeric" autoComplete="one-time-code" /></Field>}
                <div className="flex gap-2"><Button type="submit" variant="danger" loading={busy}>{t('Endgültig löschen')}</Button><Button type="button" variant="ghost" onClick={() => setOpen(false)}>{t('Abbrechen')}</Button></div>
              </form>
            )}
          </div>
        )}
      </div>
    </Card>
  )
}

export default function Account() {
  const { refresh } = useAuth()
  const [me, setMe] = useState<Me | null>(null)
  const [error, setError] = useState('')
  const load = useCallback(() => {
    api.get<Me>('/api/account').then(setMe).catch((e) => setError(e.message))
  }, [])
  useEffect(load, [load])
  if (!me) return error ? <Alert>{error}</Alert> : <Spinner />
  return (
    <>
      <PageHeader title={t('Mein Konto')} subtitle={t('Angemeldet als {name}', { name: me.username })} />
      <div className="grid gap-4 lg:grid-cols-2">
        <TwoFactor me={me} reload={load} />
        <PasswordCard />
        <EmailCard me={me} reload={() => { load(); refresh() }} />
        <SessionsCard />
        <NotificationsCard />
        <PrivacyCard me={me} />
      </div>
    </>
  )
}
