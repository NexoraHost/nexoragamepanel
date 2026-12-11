import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { FileLock2, Mail, Puzzle, Send, ShieldCheck } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Field, Input, PageHeader, Select, Spinner } from '../../components/ui'
import { t } from '../../i18n'

type MailSettings = { configured: boolean; host?: string; port?: number; security?: string; username?: string; has_password?: boolean; from_address?: string; from_name?: string }

export function MailCard() {
  const [cur, setCur] = useState<MailSettings | null>(null)
  const [f, setF] = useState({ host: '', port: '587', security: 'starttls', username: '', password: '', from_address: '', from_name: '' })
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string; detail?: string } | null>(null)
  const [to, setTo] = useState('')
  const [busy, setBusy] = useState(false)

  const load = useCallback(() => {
    api.get<MailSettings>('/api/admin/mail').then((m) => {
      setCur(m)
      if (m.configured) setF({ host: m.host ?? '', port: String(m.port ?? 587), security: m.security ?? 'starttls', username: m.username ?? '', password: '', from_address: m.from_address ?? '', from_name: m.from_name ?? '' })
    }).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [])
  useEffect(load, [load])

  const store = () => api.put('/api/admin/mail', { ...f, port: +f.port, password: f.password || null })

  async function save(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setMsg(null)
    try {
      await store()
      setMsg({ kind: 'ok', text: t('Gespeichert. Schicke eine Test-E-Mail, um es zu prüfen.') })
      load()
    } catch (err) {
      setMsg({ kind: 'error', text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }

  // Testen speichert vorher – sonst würde mit den alten Angaben getestet.
  async function test() {
    setBusy(true)
    setMsg(null)
    try {
      await store()
      load()
      const r = await api.post<{ ok: boolean; error?: string; detail?: string }>('/api/admin/mail/test', { to })
      setMsg(r.ok
        ? { kind: 'ok', text: t('Hat geklappt! Die Test-E-Mail ist an {to} unterwegs.', { to }) }
        : { kind: 'error', text: t(r.error ?? 'Die E-Mail konnte nicht verschickt werden. Prüfe die Angaben.'), detail: r.detail })
    } catch (err) {
      setMsg({ kind: 'error', text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }

  // Verschlüsselung gewählt → passenden Standard-Port eintragen (eigene Ports bleiben)
  const setSecurity = (security: string) => {
    const standard = ['', '25', '465', '587', '80', '443', '8080', '8443'].includes(f.port)
    const port = !standard ? f.port : security === 'tls' ? '465' : security === 'starttls' ? '587' : '25'
    setF({ ...f, security, port })
  }
  // Benutzer ist meist die E-Mail-Adresse – als Absender übernehmen, solange dort nichts anderes steht
  const setUser = (username: string) => {
    const follow = !f.from_address || f.from_address === f.username
    setF({ ...f, username, from_address: follow && username.includes('@') ? username : f.from_address })
  }
  const webPort = ['80', '443', '8080', '8443'].includes(f.port)
  const needLogin = f.security !== 'none'

  if (!cur) return <Spinner />
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Mail className="size-4 text-accent" /> {t('E-Mail-Versand')}</span>} subtitle={t('Für „Passwort vergessen“, Einladungen per E-Mail und Konten nach einem Umzug.')} />
      <form onSubmit={save} className="space-y-4 p-5">
        {msg && (
          <Alert kind={msg.kind}>
            {msg.text}
            {msg.detail && (
              <details className="mt-2 text-xs opacity-80">
                <summary className="cursor-pointer">{t('Technische Details')}</summary>
                <code className="mt-1 block break-all">{msg.detail}</code>
              </details>
            )}
          </Alert>
        )}
        {!cur.configured && <Alert kind="info">{t('Noch nicht eingerichtet – „Passwort vergessen“ wird auf der Anmeldeseite erst danach angezeigt.')}</Alert>}
        <div className="grid gap-4 md:grid-cols-[1fr_7rem_10rem]">
          <Field label={t('SMTP-Server')}><Input value={f.host} onChange={(e) => setF({ ...f, host: e.target.value })} placeholder="smtp.example.com" required /></Field>
          <Field label="Port"><Input value={f.port} onChange={(e) => setF({ ...f, port: e.target.value.replace(/\D/g, '') })} required /></Field>
          <Field label={t('Verschlüsselung')}>
            <Select value={f.security} onChange={(e) => setSecurity(e.target.value)}>
              <option value="starttls">STARTTLS</option>
              <option value="tls">SSL/TLS</option>
              <option value="none">{t('keine')}</option>
            </Select>
          </Field>
        </div>
        {webPort && <Alert kind="error">{t('Dieser Port ist für Webseiten, nicht für E-Mail. Nimm Port 465 mit SSL/TLS oder Port 587 mit STARTTLS.')}</Alert>}
        <p className="text-xs text-muted">{t('Die Angaben bekommst du von deinem E-Mail-Anbieter. Meist: Port 465 mit SSL/TLS, Benutzer und Passwort wie bei der Anmeldung im Webmail.')}</p>
        <div className="grid gap-4 md:grid-cols-2">
          <Field label={t('Benutzer')} hint={t('Meist die volle E-Mail-Adresse des Postfachs')}><Input value={f.username} onChange={(e) => setUser(e.target.value)} placeholder="noreply@example.com" autoComplete="off" required={needLogin} /></Field>
          <Field label={t('Passwort')} hint={cur.has_password ? t('Leer lassen = unverändert') : t('Das Passwort dieses Postfachs')}><Input type="password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} autoComplete="new-password" required={needLogin && !cur.has_password} /></Field>
          <Field label={t('Absender-Adresse')} hint={t('Am besten dieselbe Adresse wie beim Benutzer')}><Input type="email" value={f.from_address} onChange={(e) => setF({ ...f, from_address: e.target.value })} placeholder="noreply@example.com" required /></Field>
          <Field label={t('Absender-Name (optional)')}><Input value={f.from_name} onChange={(e) => setF({ ...f, from_name: e.target.value })} placeholder={t('Dein Hosting')} /></Field>
        </div>
        <div className="flex flex-wrap items-end justify-between gap-3 border-t border-line pt-4">
          <div className="flex items-end gap-2">
            <Field label={t('Test an')}><Input type="email" value={to} onChange={(e) => setTo(e.target.value)} placeholder={t('du@example.com')} /></Field>
            <Button type="button" variant="secondary" icon={<Send className="size-4" />} disabled={!to || !f.host} loading={busy} onClick={test}>{t('Testen')}</Button>
          </div>
          <div className="flex gap-2">
            {cur.configured && <Button type="button" variant="ghost" onClick={() => confirm(t('E-Mail-Versand abschalten?')) && api.put('/api/admin/mail', { host: 'x', port: 1, security: 'none', from_address: 'x@x.de', remove: true }).then(load)}>{t('Abschalten')}</Button>}
            <Button type="submit" loading={busy}>{t('Speichern')}</Button>
          </div>
        </div>
      </form>
    </Card>
  )
}

export function TwoFactorPolicy() {
  const [s, setS] = useState<{ require_2fa_admin: boolean; admins_without_2fa: number } | null>(null)
  const [error, setError] = useState('')
  const load = useCallback(() => {
    api.get<{ require_2fa_admin: boolean; admins_without_2fa: number }>('/api/admin/security').then(setS).catch((e) => setError(e.message))
  }, [])
  useEffect(load, [load])
  async function toggle() {
    if (!s) return
    setError('')
    try {
      await api.put('/api/admin/security', { require_2fa_admin: !s.require_2fa_admin })
      load()
    } catch (e) {
      setError((e as Error).message)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><ShieldCheck className="size-4 text-accent" /> {t('Zwei-Faktor-Anmeldung')}</span>} subtitle={t('Jeder kann sie unter „Mein Konto“ einschalten. Für Administratoren kannst du sie vorschreiben.')} />
      <div className="space-y-4 p-5">
        {error && <Alert>{error}</Alert>}
        {!s ? <Spinner /> : (
          <>
            <label className="flex items-center justify-between gap-4">
              <span>
                <span className="block text-sm font-medium">{t('Für Administratoren Pflicht')}</span>
                <span className="block text-xs text-muted">{t('Admins ohne 2FA kommen nur noch auf „Mein Konto“, bis sie sie eingerichtet haben.')}</span>
              </span>
              <input type="checkbox" className="size-5 accent-accent" checked={s.require_2fa_admin} onChange={toggle} />
            </label>
            {s.admins_without_2fa > 0 && <p className="text-xs text-warn">{s.admins_without_2fa === 1 ? t('1 Administrator ohne 2FA.') : t('{n} Administratoren ohne 2FA.', { n: s.admins_without_2fa })}</p>}
          </>
        )}
      </div>
    </Card>
  )
}

/** Eine Zeile „Dienst – eingerichtet? – Schlüssel speichern/entfernen“. */
function KeyRow({ label, has, placeholder, hint, onSave }: { label: string; has: boolean | null; placeholder: string; hint?: string; onSave: (v: string) => Promise<void> }) {
  const [key, setKey] = useState('')
  const [busy, setBusy] = useState(false)
  const save = async (v: string) => {
    setBusy(true)
    try {
      await onSave(v)
      setKey('')
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="grid items-center gap-x-6 gap-y-2 px-5 py-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]">
      <div>
        <p className="text-sm font-medium">{label}</p>
        <p className="mt-0.5 text-xs">{has === null ? '…' : has ? <span className="text-ok">{t('eingerichtet')}</span> : <span className="text-muted">{t('nicht eingerichtet')}</span>}</p>
        {hint && <p className="mt-0.5 text-xs text-muted">{hint}</p>}
      </div>
      <div className="flex gap-2">
        <Input type="password" value={key} onChange={(e) => setKey(e.target.value)} placeholder={has ? t('Neuen Schlüssel eingeben') : placeholder} autoComplete="off" />
        <Button loading={busy} disabled={!key} onClick={() => save(key)}>{t('Speichern')}</Button>
        {has && <Button variant="ghost" onClick={() => save('')}>{t('Entfernen')}</Button>}
      </div>
    </div>
  )
}

export function AddonSources() {
  const [cf, setCf] = useState<boolean | null>(null)
  const [steam, setSteam] = useState<boolean | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const load = useCallback(() => {
    api.get<{ curseforge: boolean }>('/api/admin/addons').then((r) => setCf(r.curseforge)).catch(() => {})
    api.get<{ steam_key: boolean }>('/api/admin/workshop').then((r) => setSteam(r.steam_key)).catch(() => {})
  }, [])
  useEffect(load, [load])
  const saver = (url: string, field: string, removed: string) => async (value: string) => {
    setMsg(null)
    try {
      await api.put(url, { [field]: value })
      setMsg({ kind: 'ok', text: value ? t('Schlüssel geprüft und gespeichert.') : removed })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Puzzle className="size-4 text-accent" /> {t('Plugin- & Mod-Quellen')}</span>} subtitle={t('Modrinth, Hangar, Thunderstore und Steam-Workshop-Links funktionieren sofort. CurseForge und die Suche im Steam Workshop brauchen je einen eigenen, kostenlosen Schlüssel.')} />
      <KeyRow label="CurseForge" has={cf} placeholder={t('CurseForge-API-Schlüssel')} hint="console.curseforge.com" onSave={saver('/api/admin/addons', 'curseforge_key', t('CurseForge entfernt.'))} />
      <div className="border-t border-line" />
      <KeyRow label={t('Steam Workshop – Suche')} has={steam} placeholder={t('Steam-Web-API-Schlüssel')} hint="steamcommunity.com/dev/apikey" onSave={saver('/api/admin/workshop', 'steam_key', t('Steam-Schlüssel entfernt.'))} />
      {msg && <div className="border-t border-line px-5 py-3"><span className={msg.kind === 'ok' ? 'text-sm text-ok' : 'text-sm text-bad'}>{msg.text}</span></div>}
    </Card>
  )
}

/** Aufbewahrungsfristen (DSGVO: Speicherbegrenzung). */
export function Retention() {
  const [f, setF] = useState<{ audit_days: number; ip_days: number } | null>(null)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  useEffect(() => {
    api.get<{ audit_days: number; ip_days: number }>('/api/admin/privacy').then(setF).catch(() => {})
  }, [])
  if (!f) return null
  async function save(e: FormEvent) {
    e.preventDefault()
    setMsg(null)
    try {
      await api.put('/api/admin/privacy', f)
      setMsg({ ok: true, text: t('Gespeichert.') })
    } catch (err) {
      setMsg({ ok: false, text: (err as Error).message })
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><FileLock2 className="size-4 text-accent" /> {t('Datenschutz')}</span>} subtitle={t('Wie lange das Panel Protokolle aufbewahrt. Ältere Einträge werden automatisch gelöscht.')} />
      <form onSubmit={save} className="space-y-4 p-5">
        {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
        <div className="grid grid-cols-2 gap-4">
          <Field label={t('Aktivität (Tage)')} hint={t('30–730')}><Input type="number" min={30} max={730} value={f.audit_days} onChange={(e) => setF({ ...f, audit_days: Number(e.target.value) })} /></Field>
          <Field label={t('IP-Adressen (Tage)')} hint={t('1–180, danach nur noch ohne IP')}><Input type="number" min={1} max={180} value={f.ip_days} onChange={(e) => setF({ ...f, ip_days: Number(e.target.value) })} /></Field>
        </div>
        <p className="text-xs text-muted">{t('Sitzungen enden nach 14 Tagen, Einmal-Links nach Ablauf, Messwerte nach 8–14 Tagen. Hinweise für deine Datenschutzerklärung:')} <a href="/hilfe/datenschutz" className="text-accent">DATENSCHUTZ.md</a></p>
        <div className="flex justify-end"><Button type="submit">{t('Speichern')}</Button></div>
      </form>
    </Card>
  )
}

export default function AdminSecurity() {
  return (
    <>
      <PageHeader title={t('E-Mail & Sicherheit')} subtitle={t('E-Mail-Versand des Panels und Regeln für die Anmeldung.')} />
      <div className="grid gap-4 xl:grid-cols-[2fr_1fr]">
        <MailCard />
        <div className="space-y-4">
          <TwoFactorPolicy />
          <Retention />
          <AddonSources />
        </div>
      </div>
    </>
  )
}
