import { useCallback, useEffect, useState } from 'react'
import { Archive, Cloud, CloudOff, CloudUpload, Database, Download, FolderOpen, Lock, LockOpen, Plus, RotateCcw, Trash2 } from 'lucide-react'
import { api, formatBytes } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Modal, Spinner, cx } from '../../components/ui'
import { locale, t } from '../../i18n'

type Backup = {
  id: string
  name: string
  state: 'running' | 'ok' | 'failed'
  size_bytes: number
  error: string | null
  automatic: boolean
  locked: boolean
  ignore: string[]
  created_at: string
  finished_at: string | null
  remote?: { state: 'none' | 'pending' | 'uploading' | 'ok' | 'failed'; error: string | null; local: boolean }
  databases?: DbDump[]
}

type DbDump = { label: string; database: string; engine: string; state: 'running' | 'ok' | 'failed'; size_bytes: number; error: string | null }
type Job = { state: 'running' | 'ok' | 'failed'; step: string; error: string | null }
type Data = { limit: number; size_limit_mb: number; used_bytes: number; external?: boolean; backups: Backup[]; db_restore?: Job | null }

const dbSize = (b: Backup) => (b.databases ?? []).filter((d) => d.state === 'ok').reduce((n, d) => n + d.size_bytes, 0)

const fmt = (d: string) => new Date(d).toLocaleString(locale(), { dateStyle: 'medium', timeStyle: 'short' })

function RestoreDialog({ serverId, backup, onClose, onDone }: { serverId: string; backup: Backup; onClose: () => void; onDone: (msg: string) => void }) {
  const [entries, setEntries] = useState<{ name: string; dir: boolean }[] | null>(null)
  const dbs = (backup.databases ?? []).filter((d) => d.state === 'ok')
  const [mode, setMode] = useState<'all' | 'some' | 'db'>('all')
  const [withDb, setWithDb] = useState(true)
  const [picked, setPicked] = useState<string[]>([])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (mode === 'some' && !entries) api.get<{ name: string; dir: boolean }[]>(`/api/servers/${serverId}/backups/${backup.id}/contents`).then(setEntries).catch((e) => setError(e.message))
  }, [mode, entries, serverId, backup.id])

  async function restore() {
    const db = dbs.length > 0 && (mode === 'db' || withDb)
    const parts = [
      mode === 'all' && t('Alle aktuellen Dateien des Servers werden durch das Backup ersetzt.'),
      mode === 'some' && t('Diese Einträge werden durch das Backup ersetzt: {list}.', { list: picked.join(', ') }),
      db && t('Die Datenbanken ({list}) werden auf den Stand des Backups zurückgesetzt.', { list: dbs.map((d) => d.label).join(', ') }),
    ].filter(Boolean)
    if (!confirm(`${parts.join(' ')} ${t('Fortfahren?')}`)) return
    setBusy(true)
    setError('')
    try {
      await api.post(`/api/servers/${serverId}/backups/${backup.id}/restore`, { paths: mode === 'some' ? picked : [], files: mode !== 'db', databases: db })
      onDone(mode === 'db' ? t('Datenbanken werden wiederhergestellt …') : t('Wiederherstellung läuft – Fortschritt in der Konsole.'))
    } catch (e) {
      setError((e as Error).message)
      setBusy(false)
    }
  }

  return (
    <Modal open onClose={onClose} title={t('Wiederherstellen: {name}', { name: backup.name })}>
      <div className="space-y-4">
        {error && <Alert>{error}</Alert>}
        <p className="text-sm text-muted">{t('Der Server muss dafür gestoppt sein.')}</p>
        <div className={cx('grid gap-2', dbs.length > 0 ? 'sm:grid-cols-3' : 'sm:grid-cols-2')}>
          {([
            ['all', t('Alles'), t('Kompletter Stand vom {date}', { date: fmt(backup.created_at) })],
            ['some', t('Nur Auswahl'), t('z. B. nur die Welt oder die Plugins')],
            ...(dbs.length > 0 ? [['db', t('Nur Datenbanken'), t('Dateien bleiben, wie sie sind')] as const] : []),
          ] as const).map(([m, title, d]) => (
            <button key={m} type="button" onClick={() => setMode(m)} className={cx('rounded-lg border px-3 py-2.5 text-left text-sm', mode === m ? 'border-accent bg-accent/10' : 'border-line hover:border-accent/40')}>
              <span className="block font-medium">{title}</span>
              <span className="block text-xs text-muted">{d}</span>
            </button>
          ))}
        </div>
        {mode === 'some' && (
          !entries ? <Spinner /> : (
            <div className="max-h-64 space-y-1 overflow-y-auto rounded-lg border border-line p-2">
              {entries.map((e) => (
                <label key={e.name} className="flex cursor-pointer items-center gap-2 rounded px-2 py-1 text-sm hover:bg-surface-2">
                  <input type="checkbox" className="accent-accent" checked={picked.includes(e.name)} onChange={(ev) => setPicked(ev.target.checked ? [...picked, e.name] : picked.filter((p) => p !== e.name))} />
                  {e.dir ? <FolderOpen className="size-4 text-accent" /> : <Archive className="size-4 text-muted" />}
                  <span className="truncate font-mono text-xs">{e.name}</span>
                </label>
              ))}
              {entries.length === 0 && <p className="p-2 text-sm text-muted">{t('Das Backup ist leer.')}</p>}
            </div>
          )
        )}
        {dbs.length > 0 && mode !== 'db' && (
          <label className="flex cursor-pointer items-start gap-2 rounded-lg border border-line px-3 py-2.5 text-sm">
            <input type="checkbox" className="mt-0.5 accent-accent" checked={withDb} onChange={(e) => setWithDb(e.target.checked)} />
            <span>
              <span className="block font-medium">{t('Datenbanken mit wiederherstellen')}</span>
              <span className="block text-xs text-muted">{dbs.map((d) => `${d.label} (${formatBytes(d.size_bytes)})`).join(', ')}</span>
            </span>
          </label>
        )}
        {mode === 'db' && (
          <ul className="space-y-1 rounded-lg border border-line p-3 text-sm">
            {dbs.map((d) => <li key={d.database} className="flex items-center gap-2"><Database className="size-4 text-accent" /><span className="font-medium">{d.label}</span><span className="text-xs text-muted">{d.engine} · {formatBytes(d.size_bytes)}</span></li>)}
          </ul>
        )}
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose}>{t('Abbrechen')}</Button>
          <Button variant="danger" icon={<RotateCcw className="size-4" />} loading={busy} disabled={mode === 'some' && picked.length === 0} onClick={restore}>{t('Wiederherstellen')}</Button>
        </div>
      </div>
    </Modal>
  )
}

export default function Backups({ serverId, suspended }: { serverId: string; suspended: boolean }) {
  const [data, setData] = useState<Data | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const [creating, setCreating] = useState(false)
  const [form, setForm] = useState({ name: '', ignore: '' })
  const [restoring, setRestoring] = useState<Backup | null>(null)
  const [busy, setBusy] = useState(false)

  const load = useCallback(() => {
    api.get<Data>(`/api/servers/${serverId}/backups`).then(setData).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [serverId])
  useEffect(load, [load])
  // Solange ein Backup läuft, regelmäßig nachsehen.
  const running = data?.backups.some((b) => b.state === 'running' || b.remote?.state === 'pending' || b.remote?.state === 'uploading' || b.databases?.some((d) => d.state === 'running'))
  const dbRestoring = data?.db_restore?.state === 'running'
  useEffect(() => {
    if (!running && !dbRestoring) return
    const t = setInterval(load, 3000)
    return () => clearInterval(t)
  }, [running, dbRestoring, load])

  async function create() {
    setBusy(true)
    setMsg(null)
    try {
      await api.post(`/api/servers/${serverId}/backups`, { name: form.name, ignore: form.ignore.split('\n').map((l) => l.trim()).filter(Boolean) })
      setCreating(false)
      setForm({ name: '', ignore: '' })
      setMsg({ kind: 'info', text: t('Backup wird erstellt …') })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }

  async function act(fn: () => Promise<unknown>, ok?: string) {
    setMsg(null)
    try {
      await fn()
      if (ok) setMsg({ kind: 'ok', text: ok })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    }
  }

  if (!data) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  const used = data.backups.filter((b) => b.state !== 'failed').length

  return (
    <Card>
      <CardHeader
        title="Backups"
        subtitle={data.limit > 0 ? `${t('{n} von {max} genutzt', { n: used, max: data.limit })}${data.size_limit_mb > 0 ? ` · ${t('{used} von {max} Speicher', { used: formatBytes(data.used_bytes), max: formatBytes(data.size_limit_mb * 1048576) })}` : ''} · ${t('automatische Backups ersetzen bei vollem Limit das älteste ungesperrte')}` : t('Dein Paket enthält keine Backups.')}
        actions={data.limit > 0 && <Button icon={<Plus className="size-4" />} onClick={() => setCreating(true)} disabled={suspended || used >= data.limit || !!running}>{t('Backup erstellen')}</Button>}
      />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        {data.db_restore && (
          data.db_restore.state === 'running' ? <Alert kind="info"><span className="flex items-center gap-2"><Spinner />{t(data.db_restore.step)} {t('Der Server lässt sich erst danach starten.')}</span></Alert>
            : data.db_restore.state === 'failed' ? <Alert>{t('Datenbanken wiederherstellen fehlgeschlagen: {error}', { error: data.db_restore.error ?? '' })}</Alert>
              : <Alert kind="ok">{t(data.db_restore.step)}</Alert>
        )}
        {data.backups.length === 0 ? (
          <Empty icon={<Archive className="size-6" />} title={t('Noch keine Backups')} text={t('Sichere Welten, Plugins und Einstellungen – vor Versionswechseln passiert das automatisch.')} />
        ) : (
          <div className="divide-y divide-line rounded-lg border border-line">
            {data.backups.map((b) => (
              <div key={b.id} className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
                <div className="min-w-0">
                  <p className="flex items-center gap-2 truncate font-medium">
                    {b.locked && <Lock className="size-3.5 text-warn" />}
                    {b.name}
                    {b.automatic && <span className="rounded-full bg-surface-2 px-2 py-0.5 text-xs font-normal text-muted">{t('automatisch')}</span>}
                    {b.state === 'ok' && b.remote?.state === 'ok' && <span title={b.remote.local ? t('Auf dem Node und extern gesichert') : t('Nur extern gesichert')}><Cloud className="size-3.5 text-ok" /></span>}
                    {(b.remote?.state === 'pending' || b.remote?.state === 'uploading') && <span title={t('Wird extern gesichert …')}><CloudUpload className="size-3.5 animate-pulse text-accent" /></span>}
                    {b.remote?.state === 'failed' && <span title={t('Externe Sicherung fehlgeschlagen: {error}', { error: b.remote.error ?? '' })}><CloudOff className="size-3.5 text-warn" /></span>}
                    {(b.databases ?? []).length > 0 && (
                      <span
                        title={(b.databases ?? []).map((d) => d.state === 'ok' ? `${d.label}: ${t('gesichert')}` : d.state === 'running' ? `${d.label}: ${t('wird gesichert …')}` : `${d.label}: ${t('fehlgeschlagen')} – ${d.error ?? ''}`).join('\n')}
                        className={cx('inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs font-normal', b.databases!.some((d) => d.state === 'failed') ? 'bg-warn/15 text-warn' : 'bg-surface-2 text-muted')}
                      >
                        <Database className={cx('size-3', b.databases!.some((d) => d.state === 'running') && 'animate-pulse')} />
                        {t('{n} Datenbank(en)', { n: b.databases!.length })}
                      </span>
                    )}
                  </p>
                  <p className="text-xs text-muted">
                    {fmt(b.created_at)}
                    {b.state === 'ok' && ` · ${formatBytes(b.size_bytes + dbSize(b))}`}
                    {b.state === 'running' && ` · ${t('wird erstellt …')}`}
                    {b.ignore.length > 0 && ` · ${t('ohne {list}', { list: b.ignore.join(', ') })}`}
                  </p>
                  {b.state === 'failed' && <p className="text-xs text-bad">{t('Fehlgeschlagen: {error}', { error: b.error })}</p>}
                  {b.state === 'ok' && (b.databases ?? []).filter((d) => d.state === 'failed').map((d) => (
                    <p key={d.database} className="text-xs text-warn">{t('Datenbank „{name}“ nicht gesichert: {error}', { name: d.label, error: d.error ?? '' })}</p>
                  ))}
                </div>
                <div className="flex flex-wrap gap-1">
                  {b.state === 'running' && <Spinner />}
                  {b.state === 'ok' && (
                    <>
                      <Button variant="ghost" icon={<RotateCcw className="size-4" />} onClick={() => setRestoring(b)} disabled={suspended || dbRestoring}>{t('Wiederherstellen')}</Button>
                      <a href={`/api/servers/${serverId}/backups/${b.id}/download`}><Button variant="ghost" icon={<Download className="size-4" />}>{t('Download')}</Button></a>
                      <Button variant="ghost" title={b.locked ? t('Entsperren|Backup') : t('Sperren (wird nie automatisch gelöscht)')} icon={b.locked ? <LockOpen className="size-4" /> : <Lock className="size-4" />} onClick={() => act(() => api.patch(`/api/servers/${serverId}/backups/${b.id}`, { locked: !b.locked }))} />
                    </>
                  )}
                  {b.state !== 'running' && (
                    <Button variant="ghost" title={t('Löschen')} icon={<Trash2 className="size-4" />} disabled={b.locked} onClick={() => confirm(t('Backup „{name}“ löschen?', { name: b.name })) && act(() => api.del(`/api/servers/${serverId}/backups/${b.id}`), t('Backup gelöscht'))} />
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
      <Modal open={creating} onClose={() => setCreating(false)} title={t('Backup erstellen')}>
        <div className="space-y-4">
          <Field label={t('Name (optional)')}><Input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} placeholder={t('z. B. Vor dem großen Umbau')} maxLength={100} /></Field>
          <Field label={t('Nicht sichern (optional)')} hint={t('Ein Pfad pro Zeile, z. B. logs oder *.log – spart Platz und Zeit.')}>
            <textarea className="min-h-24 w-full rounded-lg border border-line bg-surface-2 px-3 py-2 font-mono text-xs" value={form.ignore} onChange={(e) => setForm({ ...form, ignore: e.target.value })} placeholder={'logs\ncache\n*.log'} />
          </Field>
          <p className="text-xs text-muted">{t('Das Backup läuft im Hintergrund, der Server kann weiterlaufen.')}{' '}{t('Datenbanken des Servers werden automatisch mitgesichert.')}</p>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setCreating(false)}>{t('Abbrechen')}</Button>
            <Button loading={busy} onClick={create}>{t('Erstellen')}</Button>
          </div>
        </div>
      </Modal>
      {restoring && <RestoreDialog serverId={serverId} backup={restoring} onClose={() => setRestoring(null)} onDone={(t) => { setRestoring(null); setMsg({ kind: 'info', text: t }) }} />}
    </Card>
  )
}
