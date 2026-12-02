import { useEffect, useState } from 'react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Field, Input, Select, Switch } from '../../components/ui'
import { t } from '../../i18n'

type Kind = { type: 'text'; max?: number } | { type: 'number'; min: number; max: number } | { type: 'bool' } | { type: 'select'; options: string[] }
const FIELDS: { key: string; label: string; hint?: string; kind: Kind }[] = [
  { key: 'motd', label: t('Servernachricht (MOTD)'), hint: t('Erscheint in der Serverliste.'), kind: { type: 'text', max: 150 } },
  { key: 'max-players', label: t('Maximale Spieler'), kind: { type: 'number', min: 1, max: 1000 } },
  { key: 'gamemode', label: t('Spielmodus'), kind: { type: 'select', options: ['survival', 'creative', 'adventure', 'spectator'] } },
  { key: 'difficulty', label: t('Schwierigkeit'), kind: { type: 'select', options: ['peaceful', 'easy', 'normal', 'hard'] } },
  { key: 'view-distance', label: t('Sichtweite (Chunks)'), hint: t('Höher = mehr Last für den Server.'), kind: { type: 'number', min: 2, max: 32 } },
  { key: 'simulation-distance', label: t('Simulationsweite (Chunks)'), kind: { type: 'number', min: 2, max: 32 } },
  { key: 'spawn-protection', label: t('Spawnschutz (Blöcke)'), kind: { type: 'number', min: 0, max: 1000 } },
  { key: 'level-name', label: t('Weltordner'), kind: { type: 'text', max: 64 } },
  { key: 'level-seed', label: t('Seed'), hint: t('Wirkt nur bei einer neuen Welt.'), kind: { type: 'text', max: 64 } },
  { key: 'pvp', label: 'PvP', kind: { type: 'bool' } },
  { key: 'hardcore', label: 'Hardcore', kind: { type: 'bool' } },
  { key: 'allow-flight', label: t('Fliegen erlauben'), hint: t('Verhindert Kicks bei Mods/Plugins mit Flug.'), kind: { type: 'bool' } },
  { key: 'allow-nether', label: t('Nether erlauben'), kind: { type: 'bool' } },
  { key: 'spawn-monsters', label: t('Monster spawnen'), kind: { type: 'bool' } },
  { key: 'enable-command-block', label: t('Befehlsblöcke'), kind: { type: 'bool' } },
  { key: 'online-mode', label: t('Online-Modus'), hint: t('Prüft Accounts bei Mojang. Nur ausschalten hinter einem Proxy (BungeeCord/Velocity).'), kind: { type: 'bool' } },
  { key: 'enforce-secure-profile', label: t('Signierte Chat-Nachrichten erzwingen'), kind: { type: 'bool' } },
]
/** Standardwerte von Minecraft – gelten, wenn der Schlüssel in der Datei fehlt. */
const DEFAULTS: Record<string, string> = {
  motd: 'A Minecraft Server', 'max-players': '20', gamemode: 'survival', difficulty: 'easy', 'view-distance': '10', 'simulation-distance': '10',
  'spawn-protection': '16', 'level-name': 'world', 'level-seed': '', pvp: 'true', hardcore: 'false', 'allow-flight': 'false', 'allow-nether': 'true',
  'spawn-monsters': 'true', 'enable-command-block': 'false', 'online-mode': 'true', 'enforce-secure-profile': 'true',
}
/** Vom Panel verwaltet – nur anzeigen. */
const LOCKED = ['server-port', 'server-ip', 'query.port', 'rcon.port']

function parse(text: string): Record<string, string> {
  const out: Record<string, string> = {}
  for (const l of text.split(/\r?\n/)) {
    if (l.trimStart().startsWith('#')) continue
    const i = l.indexOf('=')
    if (i > 0) out[l.slice(0, i).trim()] = l.slice(i + 1)
  }
  return out
}

/** Geänderte Werte in die Datei schreiben – Kommentare, Reihenfolge und unbekannte Schlüssel bleiben. */
function apply(text: string, changes: Record<string, string>) {
  const left = { ...changes }
  const lines = text.split(/\r?\n/).map((l) => {
    if (l.trimStart().startsWith('#')) return l
    const i = l.indexOf('=')
    const k = i > 0 ? l.slice(0, i).trim() : ''
    if (k in left) {
      const v = left[k]
      delete left[k]
      return `${k}=${v}`
    }
    return l
  })
  while (lines.length && lines[lines.length - 1] === '') lines.pop()
  return [...lines, ...Object.entries(left).map(([k, v]) => `${k}=${v}`)].join('\n') + '\n'
}

export default function Properties({ serverId, readOnly }: { serverId: string; readOnly: boolean }) {
  const path = `/api/servers/${serverId}/files/contents?path=server.properties`
  const [raw, setRaw] = useState<string | null>(null)
  const [values, setValues] = useState<Record<string, string>>({})
  const [missing, setMissing] = useState(false)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    api.text(path).then((txt) => { setRaw(txt); setValues({ ...DEFAULTS, ...parse(txt) }) }).catch(() => setMissing(true))
  }, [path])

  if (missing) return (
    <Card>
      <CardHeader title="server.properties" />
      <p className="p-5 text-sm text-muted">{t('Die Datei entsteht beim ersten Start des Servers.')}</p>
    </Card>
  )
  if (raw === null) return null
  const orig = parse(raw)
  const changed = Object.fromEntries(FIELDS.filter((f) => values[f.key] !== undefined && values[f.key] !== (orig[f.key] ?? DEFAULTS[f.key] ?? '')).map((f) => [f.key, values[f.key].replace(/[\r\n]/g, ' ')]))

  async function save() {
    setBusy(true)
    setMsg(null)
    try {
      const text = apply(raw!, changed)
      await api.put(path, text)
      setRaw(text)
      setMsg({ ok: true, text: t('Gespeichert – wirkt beim nächsten Neustart.') })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader title={t('Spieleinstellungen')} subtitle={t('Die wichtigsten Werte aus server.properties. Alles Weitere im Dateimanager.')}
        actions={!readOnly && <Button onClick={save} loading={busy} disabled={!Object.keys(changed).length}>{t('Speichern')}</Button>} />
      <div className="space-y-5 p-5">
        {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
        <div className="grid gap-5 md:grid-cols-2">
          {FIELDS.filter((f) => f.kind.type !== 'bool').map((f) => {
            const v = values[f.key] ?? ''
            const set = (x: string) => setValues({ ...values, [f.key]: x })
            return (
              <Field key={f.key} label={f.label} hint={<>{f.hint} <code className="text-muted/70">{f.key}</code></>}>
                {f.kind.type === 'select' ? (
                  <Select value={v} disabled={readOnly} onChange={(e) => set(e.target.value)}>
                    {!f.kind.options.includes(v) && <option value={v}>{v || '–'}</option>}
                    {f.kind.options.map((o) => <option key={o} value={o}>{o}</option>)}
                  </Select>
                ) : f.kind.type === 'number' ? (
                  <Input type="number" min={f.kind.min} max={f.kind.max} value={v} disabled={readOnly} onChange={(e) => set(e.target.value)} />
                ) : (
                  <Input value={v} maxLength={f.kind.type === 'text' ? f.kind.max : undefined} disabled={readOnly} onChange={(e) => set(e.target.value)} />
                )}
              </Field>
            )
          })}
        </div>
        <div className="grid gap-x-6 gap-y-3 md:grid-cols-2">
          {FIELDS.filter((f) => f.kind.type === 'bool').map((f) => (
            <label key={f.key} className="flex items-center justify-between gap-4">
              <span className="min-w-0">
                <span className="block text-sm font-medium">{f.label}</span>
                {f.hint && <span className="block text-xs text-muted">{f.hint}</span>}
              </span>
              <Switch on={values[f.key] === 'true'} disabled={readOnly} label={f.label} onChange={(on) => setValues({ ...values, [f.key]: on ? 'true' : 'false' })} />
            </label>
          ))}
        </div>
        <p className="text-xs text-muted">
          {t('Vom Panel verwaltet:')} {LOCKED.filter((k) => orig[k] !== undefined).map((k) => <code key={k} className="mr-2">{k}={orig[k] || '–'}</code>)}
        </p>
      </div>
    </Card>
  )
}
