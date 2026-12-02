import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { CloudUpload, Database, Download } from 'lucide-react'
import { api, formatBytes } from '../../api'
import { Alert, Button, Card, CardHeader, Field, Input, PageHeader, Spinner, Switch } from '../../components/ui'
import { locale, t } from '../../i18n'

type Stats = { ok: number; pending: number; failed: number; bytes: number }
type Settings = { configured: boolean; endpoint?: string; region?: string; bucket?: string; prefix?: string; access_key?: string; path_style?: boolean; keep_local?: boolean; enabled?: boolean; stats: Stats }

type DbBackups = { enabled: boolean; hour: number; keep: number; last_at: string | null; last_error: string | null; external: boolean; files: { name: string; size: number; at: string }[]; restore: string }

/** Tägliche Sicherung der Panel-Datenbank (Benutzer, Server, Einstellungen). */
function PanelDbBackup() {
  const [d, setD] = useState<DbBackups | null>(null)
  const [f, setF] = useState({ enabled: true, hour: 3, keep: 7 })
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [busy, setBusy] = useState('')
  const load = useCallback(() => api.get<DbBackups>('/api/admin/db-backups').then((x) => { setD(x); setF({ enabled: x.enabled, hour: x.hour, keep: x.keep }) }).catch((e) => setMsg({ ok: false, text: e.message })), [])
  useEffect(() => { load() }, [load])
  if (!d) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  async function save() {
    setBusy('save')
    setMsg(null)
    try {
      await api.put('/api/admin/db-backups/settings', f)
      setMsg({ ok: true, text: t('Gespeichert.') })
      load()
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy('')
    }
  }
  async function now() {
    setBusy('now')
    setMsg(null)
    try {
      const r = await api.post<{ name: string; size: number }>('/api/admin/db-backups')
      setMsg({ ok: true, text: t('Sicherung erstellt: {name} ({size})', { name: r.name, size: formatBytes(r.size) }) })
      load()
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
      load()
    } finally {
      setBusy('')
    }
  }
  return (
    <Card className="mt-4">
      <CardHeader title={<span className="flex items-center gap-2"><Database className="size-4 text-accent" />{t('Sicherung der Panel-Datenbank')}</span>}
        subtitle={d.external ? t('Täglich lokal und zusätzlich im externen Speicher oben (Ordner panel-db/).') : t('Täglich lokal auf diesem Server. Mit externem Speicher (oben) zusätzlich außer Haus.')}
        actions={<Button variant="secondary" loading={busy === 'now'} onClick={now}>{t('Jetzt sichern')}</Button>} />
      <div className="grid gap-6 p-5 lg:grid-cols-2">
        <div className="space-y-4">
          {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
          {d.last_error && <Alert>{t('Letzte Sicherung fehlgeschlagen: {error}', { error: d.last_error })}</Alert>}
          <label className="flex items-center justify-between gap-4">
            <span>
              <span className="block text-sm font-medium">{t('Tägliche Sicherung')}</span>
              <span className="block text-xs text-muted">{d.last_at ? t('Zuletzt: {at}', { at: new Date(d.last_at).toLocaleString(locale()) }) : t('Noch keine Sicherung.')}</span>
            </span>
            <Switch on={f.enabled} onChange={(v) => setF({ ...f, enabled: v })} label={t('Tägliche Sicherung')} />
          </label>
          <div className="grid grid-cols-2 gap-4">
            <Field label={t('Uhrzeit (Stunde)')}><Input type="number" min={0} max={23} value={f.hour} onChange={(e) => setF({ ...f, hour: Number(e.target.value) })} /></Field>
            <Field label={t('Aufbewahren (Anzahl)')} hint={d.external ? t('Extern doppelt so viele.') : undefined}><Input type="number" min={1} max={90} value={f.keep} onChange={(e) => setF({ ...f, keep: Number(e.target.value) })} /></Field>
          </div>
          <div className="flex justify-end"><Button loading={busy === 'save'} onClick={save}>{t('Speichern')}</Button></div>
          <div className="rounded-lg border border-line p-3 text-xs">
            <p className="mb-1 font-medium">{t('Wiederherstellen')}</p>
            <p className="mb-2 text-muted">{t('Panel stoppen, dann auf diesem Server als root ausführen und das Panel wieder starten:')}</p>
            <code className="block break-all font-mono">{d.restore}</code>
          </div>
        </div>
        <div>
          <p className="mb-2 text-sm font-medium">{t('Vorhandene Sicherungen')}</p>
          {d.files.length === 0 ? <p className="text-sm text-muted">{t('Noch keine Sicherung.')}</p> : (
            <ul className="divide-y divide-line rounded-lg border border-line text-sm">
              {d.files.map((x) => (
                <li key={x.name} className="flex items-center gap-3 px-3 py-2">
                  <span className="min-w-0 flex-1 truncate font-mono text-xs">{x.name}</span>
                  <span className="shrink-0 text-xs tabular-nums text-muted">{formatBytes(x.size)}</span>
                  <a href={`/api/admin/db-backups/file/${encodeURIComponent(x.name)}`} className="text-muted hover:text-accent" title={t('Herunterladen')} aria-label={t('Herunterladen')}><Download className="size-4" /></a>
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </Card>
  )
}

export default function BackupStorage() {
  const [cur, setCur] = useState<Settings | null>(null)
  const [f, setF] = useState({ endpoint: '', region: '', bucket: '', prefix: 'nexoforge', access_key: '', secret_key: '', path_style: true, keep_local: true, enabled: true })
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)

  const load = useCallback(() => {
    api.get<Settings>('/api/admin/backup-storage').then((s) => {
      setCur(s)
      if (s.configured) setF({ endpoint: s.endpoint ?? '', region: s.region ?? '', bucket: s.bucket ?? '', prefix: (s.prefix ?? '').replace(/\/$/, ''), access_key: s.access_key ?? '', secret_key: '', path_style: s.path_style ?? true, keep_local: s.keep_local ?? true, enabled: s.enabled ?? true })
    }).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [])
  useEffect(load, [load])

  async function save(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setMsg(null)
    try {
      await api.put('/api/admin/backup-storage', f)
      setMsg({ kind: 'ok', text: t('Gespeichert – Schreiben und Löschen im Speicher funktionieren. Neue Backups werden ab jetzt hochgeladen.') })
      load()
    } catch (err) {
      setMsg({ kind: 'error', text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }

  async function remove() {
    if (!confirm(t('Externen Speicher abschalten? Backups, die nur dort liegen, lassen sich danach im Panel nicht mehr wiederherstellen (sie bleiben aber im Bucket).'))) return
    await api.del('/api/admin/backup-storage').catch((e) => setMsg({ kind: 'error', text: e.message }))
    load()
  }

  if (!cur) return <Spinner />
  const set = (p: Partial<typeof f>) => setF({ ...f, ...p })
  return (
    <>
      <PageHeader title={t('Backup-Speicher')} subtitle={t('Backups zusätzlich außerhalb der Nodes sichern – fällt ein Node aus, sind die Backups trotzdem da.')} />
      <div className="grid gap-4 xl:grid-cols-[2fr_1fr]">
        <Card>
          <CardHeader title={<span className="flex items-center gap-2"><CloudUpload className="size-4 text-accent" /> {t('S3-kompatibler Speicher')}</span>} subtitle={t('Jeder S3-kompatible Speicher – Zugangsdaten bekommst du bei deinem Anbieter.')} />
          <form onSubmit={save} className="space-y-4 p-5">
            {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
            <div className="grid gap-4 md:grid-cols-[2fr_1fr]">
              <Field label={t('Endpunkt')}><Input value={f.endpoint} onChange={(e) => set({ endpoint: e.target.value })} placeholder="https://s3.example.com" required /></Field>
              <Field label="Region"><Input value={f.region} onChange={(e) => set({ region: e.target.value })} placeholder="eu-central-1" required /></Field>
              <Field label="Bucket"><Input value={f.bucket} onChange={(e) => set({ bucket: e.target.value })} placeholder={t('meine-backups')} required /></Field>
              <Field label={t('Ordner im Bucket')} hint={t('optional')}><Input value={f.prefix} onChange={(e) => set({ prefix: e.target.value })} /></Field>
              <Field label={t('Zugriffsschlüssel (Access Key)')}><Input value={f.access_key} onChange={(e) => set({ access_key: e.target.value })} autoComplete="off" required /></Field>
              <Field label={t('Geheimer Schlüssel')} hint={cur.configured ? t('Leer lassen = unverändert') : undefined}><Input type="password" value={f.secret_key} onChange={(e) => set({ secret_key: e.target.value })} autoComplete="new-password" required={!cur.configured} /></Field>
            </div>
            <div className="space-y-2 text-sm">
              <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={f.keep_local} onChange={(e) => set({ keep_local: e.target.checked })} /> {t('Kopie auch auf dem Node behalten')} <span className="text-xs text-muted">{t('(schnelles Wiederherstellen; aus = spart Platz auf den Nodes)')}</span></label>
              <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={f.path_style} onChange={(e) => set({ path_style: e.target.checked })} /> {t('Pfad-Adressen')} <span className="text-xs text-muted">{t('(endpunkt/bucket – für fast alle Anbieter außer AWS)')}</span></label>
              <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={f.enabled} onChange={(e) => set({ enabled: e.target.checked })} /> {t('Aktiv')}</label>
            </div>
            <Alert kind="info">{t('Die Zugangsdaten kennt nur das Panel. Nodes bekommen nur zeitlich begrenzte Links für einzelne Backups – ein übernommener Node kommt nicht an fremde Backups.')}</Alert>
            <div className="flex justify-end gap-2">
              {cur.configured && <Button type="button" variant="ghost" onClick={remove}>{t('Abschalten')}</Button>}
              <Button type="submit" loading={busy}>{t('Prüfen & speichern')}</Button>
            </div>
          </form>
        </Card>
        <Card>
          <CardHeader title={t('Stand')} />
          <dl className="divide-y divide-line text-sm">
            {([[t('Extern gesichert'), t('{n} Backups · {size}', { n: cur.stats.ok, size: formatBytes(cur.stats.bytes) })], [t('Wird hochgeladen'), String(cur.stats.pending)], [t('Fehlgeschlagen'), String(cur.stats.failed)]] as [string, string][]).map(([k, v]) => (
              <div key={k} className="flex justify-between gap-4 px-5 py-3"><dt className="text-muted">{k}</dt><dd className="tabular-nums">{v}</dd></div>
            ))}
          </dl>
        </Card>
      </div>
      <PanelDbBackup />
    </>
  )
}
