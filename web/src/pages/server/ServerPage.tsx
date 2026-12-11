import { Suspense, lazy, useCallback, useEffect, useState } from 'react'
import { NavLink, Route, Routes, useParams } from 'react-router'
import { BellOff, Cpu, Download, ExternalLink, Eye, EyeOff, Gamepad2, HardDrive, KeyRound, MemoryStick, Play, Power, RotateCw, Skull, Square, Timer } from 'lucide-react'
import { api, can, displayAddress, formatBytes, formatUptime, type Permission, type ServerDetail, type ServerState } from '../../api'
import { Alert, Button, Card, CardHeader, Field, Input, Select, Spinner, StateBadge, Switch, cx } from '../../components/ui'
import { CopyAddress } from '../Servers'
import Console from './Console'
import Files from './Files'
import Graphs from './Graphs'
import { ImageCard, VersionCard } from './Versions'
import Access from './Access'
import Activity from './Activity'
import Addons from './Addons'
import CrashHelp from './CrashHelp'
import Backups from './Backups'
import Databases from './Databases'
import Schedules from './Schedules'
import UsageTab from './Usage'
import Split from './Split'
import Players from './Players'
import Properties from './Properties'
import { GameIcon } from '../../components/GameIcon'
import { useServerSocket } from './useServerSocket'
import { t } from '../../i18n'

function Stat({ icon, label, value, sub }: { icon: React.ReactNode; label: string; value: string; sub?: string }) {
  return (
    <Card className="flex items-center gap-3 p-4">
      <div className="grid size-9 shrink-0 place-items-center rounded-lg bg-accent/10 text-accent [&>svg]:size-4">{icon}</div>
      <div className="min-w-0">
        <p className="text-xs text-muted">{label}</p>
        <p className="truncate text-[15px] font-semibold tabular-nums">
          {value} {sub && <span className="text-sm font-normal text-muted">{sub}</span>}
        </p>
      </div>
    </Card>
  )
}

/** Lizenzschlüssel: verdeckt, mit Augen-Knopf zum Anzeigen. */
function SecretInput({ value, onChange, disabled, placeholder }: { value: string; onChange: (v: string) => void; disabled?: boolean; placeholder?: string }) {
  const [show, setShow] = useState(false)
  return (
    <span className="relative block">
      <Input type={show ? 'text' : 'password'} value={value} disabled={disabled} placeholder={placeholder} autoComplete="off" spellCheck={false} className="pr-10 font-mono" onChange={(e) => onChange(e.target.value.trim())} />
      <button type="button" className="absolute top-1/2 right-2 -translate-y-1/2 rounded p-1 text-muted hover:text-fg" title={show ? t('Verbergen') : t('Anzeigen')} onClick={() => setShow(!show)}>
        {show ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
      </button>
    </span>
  )
}

/** Hinweis + Link, wo es den Lizenzschlüssel gibt. */
function LicenseHint({ v }: { v: ServerDetail['variables'][number] }) {
  return (
    <span>
      {v.description && t(v.description)}
      {v.license_url && <> {' '}<a href={v.license_url} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-1 text-accent underline">{t('Schlüssel holen')} <ExternalLink className="size-3" /></a></>}
    </span>
  )
}

/**
 * Fehlende Lizenz: Der Server ist schon fertig installiert, startet aber erst mit dem Schlüssel
 * des Kunden (z. B. Lizenz des Spiels, Steam-Token). Eintragen und direkt starten.
 */
function LicenseCard({ server, offline, reload }: { server: ServerDetail; offline: boolean; reload: () => void }) {
  const vars = server.variables.filter((v) => v.license && server.license_missing?.includes(v.env))
  const [values, setValues] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  if (!vars.length) return null
  const canEdit = can(server, 'settings')
  const ready = vars.every((v) => (values[v.env] ?? '').trim())
  // Braucht schon die Installation eine dieser Lizenzen? Dann installiert der Server nach dem Speichern von selbst.
  const installs = server.install_waiting || vars.some((v) => v.license_install)
  const startToo = !installs && can(server, 'power') && offline && server.installed !== false && !server.suspended

  async function save() {
    setBusy(true)
    setError('')
    try {
      await api.put(`/api/servers/${server.id}/variables`, values)
      if (startToo) await api.post(`/api/servers/${server.id}/power`, { action: 'start' })
      reload()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card className="mb-6 border-accent/50">
      <CardHeader
        title={<span className="flex items-center gap-2"><KeyRound className="size-4 text-accent" /> {vars.length === 1 ? t('Lizenz eintragen') : t('Lizenzen eintragen')}</span>}
        subtitle={installs
          ? t('Für die Installation brauchen wir noch deine Lizenz. Sobald du sie gespeichert hast, wird dein Server automatisch eingerichtet – danach kannst du ihn starten.')
          : server.installed === false ? t('Der Server wird gerade eingerichtet. Trag schon mal deine Lizenz ein – danach kannst du ihn starten.') : t('Dein Server ist fertig eingerichtet. Es fehlt nur noch deine Lizenz, dann kann er starten.')}
      />
      <div className="space-y-4 p-5">
        {error && <Alert>{error}</Alert>}
        {!canEdit && <Alert kind="info">{t('Die Lizenz kann nur jemand mit dem Recht „Einstellungen“ eintragen.')}</Alert>}
        {vars.map((v) => (
          <Field key={v.env} label={t(v.name)} hint={<LicenseHint v={v} />}>
            <SecretInput value={values[v.env] ?? ''} disabled={!canEdit} onChange={(val) => setValues({ ...values, [v.env]: val })} />
          </Field>
        ))}
        {canEdit && (
          <div className="flex justify-end">
            <Button icon={startToo ? <Play className="size-4" /> : undefined} disabled={!ready} loading={busy} onClick={save}>{startToo ? t('Speichern und starten') : installs ? t('Speichern und installieren') : t('Speichern')}</Button>
          </div>
        )}
      </div>
    </Card>
  )
}

/** Eingabe passend zu den Regeln der Variable: Schalter (ja/nein), Auswahl (in:…), Zahl oder Text. */
function VariableInput({ v, value, onChange }: { v: ServerDetail['variables'][number]; value: string; onChange: (v: string) => void }) {
  // Konto-Zugangsdaten: Panel zeigt sie nie wieder an, leer lassen = unverändert.
  if (v.license || v.secret) return <SecretInput value={value} disabled={!v.editable} placeholder={v.secret_set ? t('Hinterlegt – zum Ändern neu eingeben') : undefined} onChange={onChange} />
  const rules = (Array.isArray(v.rules) ? v.rules : String(v.rules).split('|')).map((r) => r.trim())
  // Zusatzport: vergibt das Panel selbst (eigener, weitergeleiteter Port). Optionale nur an/aus.
  if (v.port) {
    const on = value.trim() !== ''
    return (
      <span className="flex items-center gap-3 py-1.5">
        {rules.includes('nullable') && <Switch on={on} disabled={!v.editable} onChange={(next) => onChange(next ? '0' : '')} label={t(v.name)} />}
        <span className="text-sm">{on ? (value === '0' ? t('wird beim Speichern vergeben') : value) : t('aus')}</span>
      </span>
    )
  }
  const arg = (name: string) => rules.find((r) => r.startsWith(`${name}:`))?.slice(name.length + 1)
  const options = arg('in')?.split(',')
  const bools = [['true', 'false'], ['1', '0']].find((pair) => options && options.length === 2 && pair.every((x) => options.includes(x)))
  if (rules.includes('boolean') || bools) {
    const numeric = bools ? bools[0] === '1' : ['0', '1'].includes(value)
    const on = value === 'true' || value === '1'
    return (
      <span className="flex items-center gap-3 py-1.5">
        <Switch on={on} disabled={!v.editable} onChange={(next) => onChange(numeric ? (next ? '1' : '0') : next ? 'true' : 'false')} label={t(v.name)} />
        <span className="text-sm text-muted">{on ? t('an') : t('aus')}</span>
      </span>
    )
  }
  if (options && options.length > 1) {
    return (
      <Select value={value} disabled={!v.editable} onChange={(e) => onChange(e.target.value)}>
        {!options.includes(value) && <option value={value}>{value || '–'}</option>}
        {options.map((o) => <option key={o} value={o}>{o}</option>)}
      </Select>
    )
  }
  if (rules.includes('integer') || rules.includes('numeric')) {
    const between = arg('between')?.split(',')
    return <Input type="number" value={value} disabled={!v.editable} min={between?.[0] ?? arg('min')} max={between?.[1] ?? arg('max')} onChange={(e) => onChange(e.target.value)} />
  }
  return <Input value={value} disabled={!v.editable} maxLength={Number(arg('max')) || undefined} onChange={(e) => onChange(e.target.value)} />
}

function Startup({ server, reload }: { server: ServerDetail; reload: () => void }) {
  const [values, setValues] = useState(() => Object.fromEntries(server.variables.map((v) => [v.env, v.value])))
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)

  async function save() {
    setBusy(true)
    setMsg(null)
    try {
      await api.put(`/api/servers/${server.id}/variables`, values)
      setMsg({ kind: 'ok', text: t('Gespeichert – wirkt beim nächsten Neustart.') })
      reload()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader title={t('Startparameter')} subtitle={`Image: ${server.image}`} actions={<Button onClick={save} loading={busy}>{t('Speichern')}</Button>} />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        {server.variables.length === 0 && <p className="text-sm text-muted">{t('Dieses Gem hat keine einstellbaren Variablen.')}</p>}
        <div className="grid gap-5 md:grid-cols-2">
          {server.variables.map((v) => (
            <Field key={v.env} label={<span title={v.env}>{t(v.name)}{v.license && <span className="ml-2 rounded-full bg-accent/15 px-2 py-0.5 text-xs font-normal text-accent">{t('Lizenz')}</span>}{v.port && <span className="ml-2 rounded-full bg-accent/15 px-2 py-0.5 text-xs font-normal text-accent">{t('automatisch')}</span>}</span>} hint={v.license ? <LicenseHint v={v} /> : v.description && t(v.description)}>
              <VariableInput v={v} value={values[v.env] ?? ''} onChange={(val) => setValues({ ...values, [v.env]: val })} />
            </Field>
          ))}
        </div>
      </div>
    </Card>
  )
}

/** Alle Ports des Servers mit Zweck – manche Spiele/Plugins wollen sie in ihrer Konfiguration. */
function PortsCard({ server }: { server: ServerDetail }) {
  if (server.addresses.length < 2) return null
  const label = (a: ServerDetail['addresses'][number]) => (a.kind === 'game' ? t('Spielport') : a.kind === 'extra' ? t('Zusatzport') : a.label ?? t('Spiel-Zusatzport'))
  return (
    <Card>
      <CardHeader title={t('Ports')} subtitle={t('Alle Ports gehören nur diesem Server und sind freigegeben (TCP und UDP).')} />
      <dl className="divide-y divide-line text-sm">
        {server.addresses.map((a) => (
          <div key={`${a.ip}:${a.port}`} className="flex items-center justify-between gap-4 px-5 py-3">
            <dt className="text-muted">
              {label(a)}
              {a.kind === 'game_extra' && <span className="ml-2 rounded-full bg-accent/15 px-2 py-0.5 text-xs text-accent">{t('automatisch')}</span>}
            </dt>
            <dd className="font-mono">{a.port}</dd>
          </div>
        ))}
      </dl>
      <p className="px-5 pb-4 text-xs text-muted">{t('Zusatzports kannst du frei nutzen, z. B. für Plugins wie eine Web-Karte oder Voice-Chat. Spieler verbinden sich immer über den Spielport.')}</p>
    </Card>
  )
}

function SftpCard({ server }: { server: ServerDetail }) {
  const { host, port, username } = server.sftp
  const panelPassword = server.sftp.panel_password !== false
  const owner = server.role === 'owner' || server.role === 'admin'
  const [fresh, setFresh] = useState<{ username: string; password: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const user = fresh?.username ?? username
  const rows: [string, string][] = [
    ['Server', `sftp://${host}`],
    ['Port', String(port)],
    [t('Benutzername'), user],
  ]
  async function generate() {
    if (!confirm(t('Neues SFTP-Passwort für diesen Server erzeugen? Ein früher erzeugtes SFTP-Passwort gilt danach nicht mehr.'))) return
    setBusy(true)
    setError('')
    try {
      const r = await api.post<{ username: string; password: string }>(`/api/servers/${server.id}/sftp-password`)
      setFresh({ username: r.username, password: r.password })
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader title={t('SFTP-Zugang')} subtitle={t('Dateien bequem mit FileZilla, WinSCP o. Ä. übertragen.')} />
      <div className="space-y-3 p-5 text-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="flex items-center justify-between gap-4">
            <span className="text-muted">{k}</span>
            <CopyAddress value={v} />
          </div>
        ))}
        <div className="flex items-center justify-between gap-4">
          <span className="text-muted">{t('Passwort')}</span>
          {fresh ? <CopyAddress value={fresh.password} /> : <span className="text-right">{panelPassword ? t('dein Panel-Passwort') : t('eigenes SFTP-Passwort (unten erzeugen)')}</span>}
        </div>
        {fresh && <Alert kind="ok">{t('Neues SFTP-Passwort erzeugt. Es wird nur jetzt angezeigt – bitte gleich im SFTP-Programm speichern.')}</Alert>}
        {!panelPassword && !fresh && <p className="text-xs text-muted">{t('Als Administrator meldest du dich aus Sicherheitsgründen nicht mit deinem Panel-Passwort an, sondern mit einem eigenen SFTP-Passwort für diesen Server.')}</p>}
        {error && <Alert kind="error">{error}</Alert>}
        <div className="flex flex-wrap gap-2 pt-1">
          <a href={`sftp://${encodeURIComponent(user)}@${host}:${port}`} className="inline-flex items-center gap-2 rounded-lg bg-surface-2 px-3.5 py-2 font-medium hover:text-accent">
            {t('Mit SFTP-Programm öffnen')}
          </a>
          {owner && <Button variant="secondary" icon={<KeyRound className="size-4" />} loading={busy} onClick={generate}>{t('SFTP-Passwort erzeugen')}</Button>}
        </div>
        <p className="text-xs text-muted">{t('Du hast über SFTP ausschließlich Zugriff auf die Dateien dieses Servers.')} {t('Nach 10 falschen Versuchen wird deine IP-Adresse für 15 Minuten gesperrt.')}</p>
      </div>
    </Card>
  )
}

/** Updates: automatisch beim Start (Update-Skript im Gem, AUTO_UPDATE/SteamCMD) und „Jetzt aktualisieren“. */
function UpdatesCard({ server }: { server: ServerDetail }) {
  const [auto, setAuto] = useState(server.updates?.auto ?? false)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  if (!server.updates?.supported) {
    return (
      <Card>
        <CardHeader title="Updates" subtitle={t('Dieses Spiel aktualisiert sich nicht automatisch beim Start.')} />
        <p className="p-5 text-sm text-muted">{t('Die neuesten Spieldateien holst du über „Neu installieren“ – deine Welten und Einstellungen bleiben dabei in der Regel erhalten.')}</p>
      </Card>
    )
  }
  async function toggle() {
    setBusy(true)
    setMsg(null)
    try {
      await api.put(`/api/servers/${server.id}/auto-update`, { enabled: !auto })
      setAuto(!auto)
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }
  async function updateNow() {
    if (!confirm(t('Server jetzt neu starten und dabei auf die neueste Version aktualisieren?'))) return
    setMsg(null)
    try {
      await api.post(`/api/servers/${server.id}/power`, { action: 'update' })
      setMsg({ ok: true, text: t('Update läuft – Fortschritt in der Konsole.') })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    }
  }
  return (
    <Card>
      <CardHeader title="Updates" subtitle={t('Vor jedem Start wird kurz geprüft, ob es eine neue Version gibt, und diese geladen.')} />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
        <label className="flex items-center justify-between gap-4">
          <span>
            <span className="block text-sm font-medium">{t('Beim Start automatisch aktualisieren')}</span>
            <span className="block text-xs text-muted">{t('Jeder Start prüft auf Updates. Aus: schnellerer Start, Version bleibt fest.')}</span>
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={auto}
            disabled={busy || server.suspended}
            onClick={toggle}
            className={cx('relative h-6 w-11 shrink-0 rounded-full transition-colors disabled:opacity-50', auto ? 'bg-accent' : 'bg-surface-2 ring-1 ring-line')}
          >
            <span className={cx('absolute top-0.5 size-5 rounded-full bg-white shadow transition-all', auto ? 'left-[22px]' : 'left-0.5')} />
          </button>
        </label>
        <Button variant="secondary" icon={<Download className="size-4" />} onClick={updateNow} disabled={server.suspended}>
          {t('Jetzt aktualisieren')}
        </Button>
      </div>
    </Card>
  )
}

function LeaveCard({ server }: { server: ServerDetail }) {
  async function leave() {
    if (!confirm(t('Zugriff auf „{name}“ aufgeben? Du brauchst danach eine neue Einladung.', { name: server.name }))) return
    const me = await api.get<{ id: string }>('/api/auth/me')
    await api.del(`/api/servers/${server.id}/users/${me.id}`)
    window.location.replace('/')
  }
  return (
    <Card>
      <CardHeader title={t('Geteilter Server')} subtitle={t('Du wurdest auf diesen Server eingeladen.')} />
      <div className="space-y-3 p-5 text-sm">
        <p className="text-muted">{t('Deine Rechte legt der Besitzer fest.')}</p>
        <Button variant="danger" onClick={leave}>{t('Server verlassen')}</Button>
      </div>
    </Card>
  )
}

type Gem = { id: string; name: string; category: string; description?: string | null; icon?: string | null }

/** Spiel wechseln (nur Gems, die der Anbieter freigegeben hat). */
function GemSwitchCard({ server, offline, reload }: { server: ServerDetail; offline: boolean; reload: () => void }) {
  const [gems, setGems] = useState<Gem[] | null>(null)
  const [current, setCurrent] = useState<string | null>(null)
  const [pick, setPick] = useState('')
  const [wipe, setWipe] = useState(true)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    api.get<{ current: string | null; gems: Gem[] }>(`/api/servers/${server.id}/gems`).then((r) => { setGems(r.gems); setCurrent(r.current) }).catch(() => setGems([]))
  }, [server.id])
  const choices = (gems ?? []).filter((g) => g.id !== current)
  if (!choices.length) return null
  const target = choices.find((g) => g.id === pick)
  const hasBackup = (server.limits_extra?.backups ?? 0) > 0
  async function go() {
    if (!target) return
    const warn = wipe ? t('Alle Dateien (Welten, Einstellungen, Plugins) werden gelöscht.') : t('Die bisherigen Dateien bleiben liegen.')
    if (!confirm(`${t('Auf „{name}“ wechseln?', { name: target.name })}\n\n${warn}${hasBackup ? `\n${t('Vorher wird automatisch ein Backup erstellt.')}` : ''}`)) return
    setBusy(true)
    setMsg(null)
    try {
      await api.post(`/api/servers/${server.id}/gem`, { template_id: target.id, wipe })
      setMsg({ ok: true, text: t('Wechsel gestartet – die Installation läuft, Fortschritt in der Konsole.') })
      setPick('')
      reload()
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Gamepad2 className="size-4 text-accent" />{t('Spiel wechseln')}</span>} subtitle={t('Stellt den Server auf ein anderes Spiel um. Adresse, Paket und Backups bleiben.')} />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
        <Field label={t('Neues Spiel')}>
          <Select value={pick} onChange={(e) => setPick(e.target.value)}>
            <option value="">{t('Bitte wählen …')}</option>
            {choices.map((g) => <option key={g.id} value={g.id}>{g.category ? `${t(g.category)} · ` : ''}{g.name}</option>)}
          </Select>
        </Field>
        {target?.description && <p className="text-xs text-muted">{t(target.description)}</p>}
        <label className="flex items-center justify-between gap-4">
          <span>
            <span className="block text-sm font-medium">{t('Alte Dateien löschen')}</span>
            <span className="block text-xs text-muted">{t('Empfohlen – sonst können Reste des alten Spiels stören.')}{hasBackup ? ` ${t('Ein Backup wird vorher erstellt.')}` : ''}</span>
          </span>
          <Switch on={wipe} onChange={setWipe} label={t('Alte Dateien löschen')} />
        </label>
        {!offline && <Alert kind="info">{t('Bitte den Server zuerst stoppen.')}</Alert>}
        <Button variant="danger" onClick={go} loading={busy} disabled={!target || !offline || server.suspended}>{t('Spiel wechseln')}</Button>
      </div>
    </Card>
  )
}

/** Benachrichtigungen für diesen Server stummschalten (Einstellungen im Konto). */
function MuteCard({ server }: { server: ServerDetail }) {
  type Prefs = { email: boolean; events: string[]; muted_servers: string[] }
  const [prefs, setPrefs] = useState<Prefs | null>(null)
  const [err, setErr] = useState('')
  useEffect(() => {
    api.get<Prefs>('/api/account/notifications').then(setPrefs).catch(() => {})
  }, [])
  if (!prefs) return null
  const muted = prefs.muted_servers.includes(server.id)
  async function toggle(on: boolean) {
    const next = { ...prefs!, muted_servers: on ? prefs!.muted_servers.filter((x) => x !== server.id) : [...prefs!.muted_servers, server.id] }
    setErr('')
    try {
      await api.put('/api/account/notifications', { email: next.email, events: next.events, muted_servers: next.muted_servers })
      setPrefs(next)
    } catch (e) {
      setErr((e as Error).message)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><BellOff className="size-4 text-accent" />{t('Benachrichtigungen')}</span>} subtitle={t('Was dir gemeldet wird (Absturz, Backups, Speicher …), stellst du unter „Mein Konto“ ein.')} />
      <div className="space-y-3 p-5">
        {err && <Alert>{err}</Alert>}
        <label className="flex items-center justify-between gap-4">
          <span>
            <span className="block text-sm font-medium">{t('Für diesen Server benachrichtigen')}</span>
            <span className="block text-xs text-muted">{muted ? t('Stumm – du bekommst zu diesem Server nichts.') : t('Aktiv')}</span>
          </span>
          <Switch on={!muted} onChange={toggle} label={t('Für diesen Server benachrichtigen')} />
        </label>
      </div>
    </Card>
  )
}

function Settings({ server, offline, reload }: { server: ServerDetail; offline: boolean; reload: () => void }) {
  const [msg, setMsg] = useState('')
  async function reinstall() {
    if (!confirm(t('Server neu installieren? Das Installationsskript läuft erneut; Dateien können überschrieben werden.'))) return
    try {
      await api.post(`/api/servers/${server.id}/reinstall`)
      setMsg(t('Neuinstallation gestartet – Fortschritt in der Konsole.'))
    } catch (e) {
      setMsg((e as Error).message)
    }
  }
  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <Card>
        <CardHeader title={t('Informationen')} />
        <dl className="divide-y divide-line text-sm">
          {[
            [t('Server-ID'), <code key="id" className="font-mono text-xs">{server.id}</code>],
            [t('Spiel'), server.template ?? '–'],
            [t('Arbeitsspeicher'), `${server.limits.memory_mb} MB`],
            ['CPU', server.limits.cpu_percent ? `${server.limits.cpu_percent} %` : t('unbegrenzt')],
            [t('Speicherplatz'), server.limits.disk_mb ? t('{used} von {max}', { used: formatBytes(server.disk?.used_bytes ?? 0), max: formatBytes(server.limits.disk_mb * 1048576) }) : t('{used} (unbegrenzt)', { used: formatBytes(server.disk?.used_bytes ?? 0) })],
            [t('Adresse'), server.addresses.filter((a) => a.primary).map((a) => displayAddress(a.ip, a.port, server.node_public_ip)).join(', ') || '–'],
            ...(server.node_ipv6 ? [['IPv6', server.addresses.filter((a) => a.ip === '0.0.0.0' || !a.ip).map((a) => `[${server.node_ipv6}]:${a.port}`).join(', ') || '–']] : []),
          ].map(([k, v]) => (
            <div key={k as string} className="flex justify-between gap-4 px-5 py-3">
              <dt className="text-muted">{k}</dt>
              <dd className="text-right">{v}</dd>
            </div>
          ))}
        </dl>
      </Card>
      <PortsCard server={server} />
      {can(server, 'files') && <SftpCard server={server} />}
      {can(server, 'settings') && <UpdatesCard server={server} />}
      {can(server, 'settings') && (
        <Card>
          <CardHeader title={t('Neu installieren')} subtitle={`${t('Führt das Installationsskript des Gems erneut aus.')}${(server.limits_extra?.backups ?? 0) > 0 ? ` ${t('Vorher wird automatisch ein Backup erstellt.')}` : ''}`} />
          <div className="space-y-3 p-5">
            {msg && <Alert kind="info">{msg}</Alert>}
            <Button variant="danger" onClick={reinstall} disabled={server.suspended}>{t('Neu installieren')}</Button>
          </div>
        </Card>
      )}
      <MuteCard server={server} />
      {can(server, 'settings') && <GemSwitchCard server={server} offline={offline} reload={reload} />}
      {server.role === 'subuser' && <LeaveCard server={server} />}
    </div>
  )
}

// noVNC nur laden, wenn jemand den Bildschirm öffnet (hält das Panel klein).
const Desktop = lazy(() => import('./Desktop'))

const tabs: { to: string; label: string; perm?: Permission; owner?: boolean; minecraft?: boolean; desktop?: boolean; split?: boolean }[] = [
  { to: '', label: t('Konsole') },
  { to: 'desktop', label: t('Bildschirm'), perm: 'console', desktop: true },
  { to: 'players', label: t('Spieler'), perm: 'console', minecraft: true },
  { to: 'stats', label: t('Statistik') },
  { to: 'files', label: t('Dateien'), perm: 'files' },
  { to: 'addons', label: t('Plugins & Mods'), perm: 'files' },
  { to: 'backups', label: t('Backups'), perm: 'backups' },
  { to: 'databases', label: t('Datenbanken'), perm: 'databases' },
  { to: 'schedules', label: t('Zeitpläne'), perm: 'schedules' },
  { to: 'startup', label: t('Startparameter'), perm: 'settings' },
  { to: 'split', label: t('Aufteilen'), owner: true, split: true },
  { to: 'access', label: t('Zugriff'), owner: true },
  { to: 'activity', label: t('Aktivität'), owner: true },
  { to: 'settings', label: t('Einstellungen') },
]

function NoRight() {
  return <Alert kind="info">{t('Dafür hast du auf diesem Server keine Berechtigung.')}</Alert>
}

export default function ServerPage() {
  const { id = '' } = useParams()
  const [server, setServer] = useState<ServerDetail | null>(null)
  const [error, setError] = useState('')
  const [pending, setPending] = useState<string | null>(null)
  const socket = useServerSocket(id, !!server && !server.suspended)

  const reload = useCallback(() => {
    api.get<ServerDetail>(`/api/servers/${id}`).then(setServer).catch((e) => setError(e.message))
  }, [id])
  useEffect(reload, [reload])

  if (error && !server) return <Alert>{error}</Alert>
  if (!server) return <Spinner />

  const state: ServerState = socket.connected ? socket.state : server.state
  const stats = socket.stats ?? server.stats
  const primary = server.addresses.find((a) => a.primary)
  const offline = state === 'offline'
  const busy = state === 'starting' || state === 'stopping' || state === 'installing'

  async function power(action: string) {
    setPending(action)
    setError('')
    try {
      await api.post(`/api/servers/${id}/power`, { action })
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setTimeout(() => setPending(null), 600)
    }
  }

  return (
    <>
      <div className="mb-6 flex flex-wrap items-start justify-between gap-4">
        <div className="flex min-w-0 items-start gap-4">
        <GameIcon icon={server.template_icon} size="lg" className="mt-0.5 hidden sm:grid" />
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="truncate text-[24px] leading-tight font-semibold tracking-tight">{server.name}</h1>
            <StateBadge state={state} suspended={server.suspended} sleeping={server.sleep?.sleeping} />
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-3 text-sm text-muted">
            {primary && <CopyAddress value={displayAddress(primary.ip, primary.port, server.node_public_ip)} />}
            {server.template && <span>· {server.template}</span>}
          </div>
        </div>
        </div>
        {can(server, 'power') && <div className="flex flex-wrap items-center gap-2">
          {/* Hauptaktion je nach Zustand: Starten oder Stoppen. */}
          {offline ? (
            <Button icon={<Play className="size-4" />} disabled={server.suspended || !!server.license_missing?.length} title={server.license_missing?.length ? t('Erst die Lizenz eintragen') : undefined} loading={pending === 'start'} onClick={() => power('start')}>
              {t('Starten')}
            </Button>
          ) : (
            <Button variant="secondary" icon={<Square className="size-4" />} disabled={state === 'installing'} loading={pending === 'stop'} onClick={() => power('stop')}>
              {t('Stoppen')}
            </Button>
          )}
          <div role="group" aria-label={t('Weitere Aktionen')} className="flex overflow-hidden rounded-md border border-line bg-surface">
            <button type="button" className="inline-flex items-center gap-2 px-3 py-2 text-sm font-medium transition-colors hover:bg-surface-2 disabled:cursor-not-allowed disabled:opacity-40" disabled={offline || state === 'installing' || server.suspended || pending === 'restart'} onClick={() => power('restart')}>
              <RotateCw className={cx('size-4', pending === 'restart' && 'animate-spin')} />{t('Neustart')}
            </button>
            {/* Immer da, solange der Prozess lebt: Ein hängender Server bleibt oft auf „läuft“/„startet“ stehen. */}
            {(state === 'starting' || state === 'running' || state === 'stopping') && (
              <button
                type="button"
                className="inline-flex items-center gap-2 border-l border-line px-3 py-2 text-sm font-medium text-bad transition-colors hover:bg-bad/10"
                onClick={() => (state === 'stopping' || confirm(t('Server sofort hart beenden? Nicht gespeicherte Spielstände gehen verloren – nur nutzen, wenn er nicht mehr reagiert.'))) && power('kill')}
                title={t('Prozess sofort beenden – nur wenn er nicht mehr reagiert')}
              >
                <Skull className="size-4" />{t('Erzwingen')}
              </button>
            )}
          </div>
        </div>}
      </div>

      {server.suspended && <div className="mb-4"><Alert>{t('Dieser Server ist gesperrt. Bitte wende dich an den Support.')}</Alert></div>}
      {!server.node_online && <div className="mb-4"><Alert>{t('Der Node dieses Servers ist gerade nicht erreichbar.')}</Alert></div>}
      {(error || socket.error) && <div className="mb-4"><Alert>{error || socket.error}</Alert></div>}
      <LicenseCard server={server} offline={offline} reload={reload} />

      <div className="mb-6 grid grid-cols-2 gap-3 lg:grid-cols-5">
        <Stat icon={<MemoryStick className="size-4" />} label="RAM" value={formatBytes(stats?.memory_bytes ?? 0)} sub={`/ ${formatBytes(server.limits.memory_mb * 1048576)}`} />
        <Stat icon={<Cpu className="size-4" />} label="CPU" value={`${(stats?.cpu_percent ?? 0).toFixed(1)} %`} sub={server.limits.cpu_percent ? `/ ${server.limits.cpu_percent} %` : undefined} />
        <Stat icon={<Timer className="size-4" />} label={t('Laufzeit')} value={formatUptime(stats?.uptime_secs ?? 0)} />
        <Stat
          icon={<HardDrive className="size-4" />}
          label={t('Speicher')}
          value={formatBytes(stats?.disk_bytes ?? server.disk?.used_bytes ?? 0)}
          sub={server.limits.disk_mb ? `/ ${formatBytes(server.limits.disk_mb * 1048576)}` : undefined}
        />
        <Stat icon={<Power className="size-4" />} label={t('Konsole')} value={socket.connected ? t('verbunden') : server.suspended ? t('gesperrt') : t('verbinde …')} />
      </div>

      <nav className="mb-4 flex gap-1 overflow-x-auto border-b border-line">
        {tabs.filter((t) => (!t.perm || can(server, t.perm)) && (!t.owner || server.role !== 'subuser') && (!t.minecraft || server.minecraft) && (!t.desktop || server.desktop) && (!t.split || !!server.split && (server.split.limit > 0 || server.split.children > 0 || !!server.split.parent))).map((t) => (
          <NavLink
            key={t.to}
            to={`/server/${id}${t.to ? `/${t.to}` : ''}`}
            end
            className={({ isActive }) =>
              cx('-mb-px whitespace-nowrap border-b-2 px-4 py-2.5 text-sm transition-colors', isActive ? 'border-accent bg-surface-2/60 font-medium text-fg' : 'border-transparent text-muted hover:bg-surface-2/40 hover:text-fg')
            }
          >
            {t.label}
          </NavLink>
        ))}
      </nav>

      <Routes>
        <Route
          index
          element={
            <>
              {can(server, 'console') && <CrashHelp server={server} socket={socket} state={state} reload={reload} />}
              {can(server, 'console') ? <Console serverId={id} serverName={server.name} socket={socket} disabled={offline || busy && state !== 'starting' || server.suspended} /> : <Alert kind="info">{t('Die Konsole siehst du mit dem Recht „Konsole“.')}</Alert>}
              {!offline && !server.suspended && <Graphs history={socket.history} stats={stats} memoryLimit={server.limits.memory_mb * 1048576} cpuLimit={server.limits.cpu_percent} />}
            </>
          }
        />
        <Route path="files" element={!can(server, 'files') ? <NoRight /> : server.suspended ? <Alert>{t('Gesperrt.')}</Alert> : <Files id={id} />} />
        <Route path="addons" element={can(server, 'files') ? <Addons serverId={id} offline={offline} canSettings={can(server, 'settings')} /> : <NoRight />} />
        <Route path="backups" element={can(server, 'backups') ? <Backups serverId={id} suspended={server.suspended} /> : <NoRight />} />
        <Route path="databases" element={can(server, 'databases') ? <Databases serverId={id} suspended={server.suspended} /> : <NoRight />} />
        <Route path="schedules" element={can(server, 'schedules') ? <Schedules serverId={id} can={(p) => can(server, p)} /> : <NoRight />} />
        <Route path="split" element={server.role !== 'subuser' ? <Split serverId={id} onChanged={reload} /> : <NoRight />} />
        <Route path="access" element={server.role !== 'subuser' ? <Access serverId={id} /> : <NoRight />} />
        <Route path="activity" element={server.role !== 'subuser' ? <Activity serverId={id} /> : <NoRight />} />
        <Route
          path="startup"
          element={
            !can(server, 'settings') ? <NoRight /> : <div className="space-y-6">
              <VersionCard key={`v-${server.image}-${server.compat?.version}`} server={server} state={state} reload={reload} />
              <ImageCard key={`i-${server.image}`} server={server} reload={reload} />
              <Startup server={server} reload={reload} />
              {server.minecraft && can(server, 'files') && <Properties serverId={id} readOnly={server.suspended} />}
            </div>
          }
        />
        <Route path="settings" element={<Settings server={server} offline={offline} reload={reload} />} />
        <Route path="stats" element={<UsageTab serverId={id} live={{ online: !offline && !server.suspended, history: socket.history, stats, memoryLimit: server.limits.memory_mb * 1048576, cpuLimit: server.limits.cpu_percent }} />} />
        <Route path="desktop" element={can(server, 'console') && server.desktop ? <Suspense fallback={<Spinner />}><Desktop serverId={id} running={state === 'running' || state === 'starting'} /></Suspense> : <NoRight />} />
        <Route path="players" element={can(server, 'console') && server.minecraft ? <Players serverId={id} readOnly={server.suspended} /> : <NoRight />} />
      </Routes>
    </>
  )
}
