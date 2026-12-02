import { useCallback, useEffect, useState } from 'react'
import { History } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Select, Spinner } from '../../components/ui'
import { locale, t } from '../../i18n'

type Entry = { id: number; at: string; action: string; user: string; details: Record<string, unknown> }

const LABELS: Record<string, string> = {
  'server.power.start': t('hat den Server gestartet'),
  'server.power.stop': t('hat den Server gestoppt'),
  'server.power.restart': t('hat den Server neu gestartet'),
  'server.power.kill': t('hat den Server sofort beendet'),
  'server.power.update': t('hat ein Update gestartet'),
  'server.reinstall': t('hat den Server neu installiert'),
  'server.variables': t('hat Startparameter geändert'),
  'server.version': t('hat die Version gewechselt'),
  'server.image': t('hat die Java-Version/Laufzeit gewechselt'),
  'server.auto_update': t('hat automatische Updates umgeschaltet'),
  'server.update': t('hat Ressourcen geändert'),
  'files.write': t('hat eine Datei gespeichert'),
  'files.delete': t('hat gelöscht'),
  'files.mkdir': t('hat einen Ordner angelegt'),
  'files.rename': t('hat umbenannt/verschoben'),
  'files.compress': t('hat Dateien gepackt'),
  'files.decompress': t('hat ein Archiv entpackt'),
  'sftp.login': t('hat sich per SFTP angemeldet'),
  'sftp.password': t('hat ein neues SFTP-Passwort erzeugt'),
  'backup.create': t('hat ein Backup erstellt'),
  'backup.delete': t('hat ein Backup gelöscht'),
  'backup.restore': t('hat ein Backup wiederhergestellt'),
  'backup.download': t('hat ein Backup heruntergeladen'),
  'schedule.create': t('hat einen Zeitplan angelegt'),
  'schedule.run': t('Zeitplan ausgeführt'),
  'database.create': t('hat eine Datenbank angelegt'),
  'database.delete': t('hat eine Datenbank gelöscht'),
  'database.password': t('hat ein Datenbank-Passwort erneuert'),
  'subuser.invite': t('hat jemanden eingeladen'),
  'subuser.join': t('hat die Einladung angenommen'),
  'subuser.update': t('hat Rechte geändert'),
  'subuser.remove': t('hat einen Zugriff entfernt'),
  'server.suspend': t('hat den Server gesperrt'),
  'server.unsuspend': t('hat den Server entsperrt'),
  'server.create': t('hat den Server angelegt'),
  'server.gem': t('hat das Spiel gewechselt'),
  'server.sleep': t('hat den Schlafmodus umgeschaltet'),
  'server.transfer': t('hat den Server auf einen anderen Node umgezogen'),
  'console.share': t('hat das Konsolen-Log geteilt'),
  'players.command': t('hat Spieler verwaltet'),
  'players.file': t('hat Spieler verwaltet'),
  'addon.install': t('hat ein Plugin/Mod installiert'),
  'addon.update': t('hat ein Plugin/Mod aktualisiert'),
  'addon.remove': t('hat ein Plugin/Mod entfernt'),
  'addon.modpack': t('hat ein Modpack installiert'),
  'schedule.update': t('hat einen Zeitplan geändert'),
  'schedule.delete': t('hat einen Zeitplan gelöscht'),
}

const FILTERS: [string, string][] = [['', t('Alles')], ['server.power', t('Start/Stopp')], ['files', t('Dateien')], ['sftp', 'SFTP'], ['backup', t('Backups')], ['server', t('Einstellungen')], ['subuser', t('Zugriff')], ['database', t('Datenbanken')], ['schedule', t('Zeitpläne')], ['addon', t('Plugins & Mods')], ['players', t('Spieler')]]

function detail(e: Entry) {
  const d = e.details ?? {}
  const parts: string[] = []
  for (const k of ['path', 'from', 'to', 'version', 'image', 'database', 'name']) {
    if (typeof d[k] === 'string') parts.push(k === 'from' ? `${d[k]} →` : String(d[k]))
  }
  if (Array.isArray(d.paths) && d.paths.length) parts.push(t('nur {paths}', { paths: (d.paths as string[]).join(', ') }))
  if (Array.isArray(d.permissions)) parts.push(t('Rechte: {list}', { list: (d.permissions as string[]).join(', ') }))
  if (Array.isArray(d.errors) && d.errors.length) parts.push(t('Fehler: {list}', { list: (d.errors as string[]).join('; ') }))
  if (typeof d.enabled === 'boolean') parts.push(d.enabled ? t('an') : t('aus'))
  return parts.join(' ')
}

/** Wer hat wann was gemacht (nur Besitzer). */
export default function Activity({ serverId }: { serverId: string }) {
  const [entries, setEntries] = useState<Entry[] | null>(null)
  const [filter, setFilter] = useState('')
  const [more, setMore] = useState(true)
  const [error, setError] = useState('')

  const load = useCallback((before?: string) => {
    const q = new URLSearchParams()
    if (before) q.set('before', before)
    if (filter) q.set('action', filter)
    api.get<{ entries: Entry[] }>(`/api/servers/${serverId}/activity?${q}`).then((r) => {
      setEntries((cur) => (before ? [...(cur ?? []), ...r.entries] : r.entries))
      setMore(r.entries.length === 50)
    }).catch((e) => setError(e.message))
  }, [serverId, filter])
  useEffect(() => load(), [load])

  return (
    <Card>
      <CardHeader
        title={t('Aktivität')}
        subtitle={t('Wer hat wann was auf diesem Server gemacht – auch eingeladene Personen.')}
        actions={<Select value={filter} onChange={(e) => setFilter(e.target.value)} className="w-40">{FILTERS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select>}
      />
      <div className="p-5">
        {error && <Alert>{error}</Alert>}
        {!entries ? <Spinner /> : entries.length === 0 ? (
          <Empty icon={<History className="size-6" />} title={t('Noch nichts passiert')} />
        ) : (
          <>
            <ol className="divide-y divide-line rounded-lg border border-line text-sm">
              {entries.map((e) => (
                <li key={e.id} className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 px-4 py-2.5">
                  <span className="min-w-0">
                    <span className="font-medium">{e.user}</span> {LABELS[e.action] ?? e.action}
                    {detail(e) && <span className="ml-1 break-all font-mono text-xs text-muted">{detail(e)}</span>}
                  </span>
                  <time className="shrink-0 text-xs text-muted">{new Date(e.at).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' })}</time>
                </li>
              ))}
            </ol>
            {more && <div className="mt-3 flex justify-center"><Button variant="ghost" onClick={() => load(entries[entries.length - 1].at)}>{t('Ältere laden')}</Button></div>}
          </>
        )}
      </div>
    </Card>
  )
}
