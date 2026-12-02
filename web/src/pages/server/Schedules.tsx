import { useCallback, useEffect, useState } from 'react'
import { CalendarClock, Pencil, Play, Plus, Trash2, X } from 'lucide-react'
import { api, type Permission } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Modal, Select, Spinner, cx } from '../../components/ui'
import { locale, t } from '../../i18n'

type Task = { action: 'command' | 'power' | 'backup'; payload: string; delay_secs: number }
type Schedule = {
  id: string
  name: string
  cron: string
  enabled: boolean
  only_online: boolean
  tasks: Task[]
  next_run: string | null
  last_run: string | null
  last_result: string | null
  running: boolean
}
type Draft = Omit<Schedule, 'id' | 'next_run' | 'last_run' | 'last_result' | 'running'>

const fmt = (d: string) => new Date(d).toLocaleString(locale(), { weekday: 'short', day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' })
const DAYS = [t('So'), t('Mo'), t('Di'), t('Mi'), t('Do'), t('Fr'), t('Sa')]

/** Fertige Vorlagen – decken die häufigsten Wünsche ab. */
const PRESETS: { label: string; draft: Draft; needs: Permission[] }[] = [
  {
    label: t('Täglicher Neustart mit Ansage'),
    needs: ['console', 'power'],
    draft: {
      name: t('Täglicher Neustart'), cron: '0 4 * * *', enabled: true, only_online: true,
      tasks: [
        { action: 'command', payload: t('say Server startet in 5 Minuten neu!'), delay_secs: 0 },
        { action: 'command', payload: t('say Server startet in 1 Minute neu!'), delay_secs: 240 },
        { action: 'command', payload: 'save-all', delay_secs: 50 },
        { action: 'power', payload: 'restart', delay_secs: 10 },
      ],
    },
  },
  { label: t('Tägliches Backup'), needs: ['backups'], draft: { name: t('Tägliches Backup'), cron: '30 3 * * *', enabled: true, only_online: false, tasks: [{ action: 'backup', payload: '', delay_secs: 0 }] } },
  { label: t('Stündlich speichern'), needs: ['console'], draft: { name: t('Speichern'), cron: '0 * * * *', enabled: true, only_online: true, tasks: [{ action: 'command', payload: 'save-all', delay_secs: 0 }] } },
  { label: t('Abends stoppen'), needs: ['power'], draft: { name: t('Nachts aus'), cron: '0 1 * * *', enabled: true, only_online: true, tasks: [{ action: 'power', payload: 'stop', delay_secs: 0 }] } },
]

/** Cron-Ausdruck verständlich beschreiben (häufige Fälle). */
function describe(cron: string) {
  const [m, h, dom, mon, dow] = cron.split(' ')
  const time = /^\d+$/.test(m) && /^\d+$/.test(h) ? t('{time} Uhr', { time: `${h.padStart(2, '0')}:${m.padStart(2, '0')}` }) : null
  if (dom === '*' && mon === '*') {
    if (time && dow === '*') return t('täglich um {time}', { time })
    if (time && /^[0-7](,[0-7])*$/.test(dow)) return t('{days} um {time}', { days: dow.split(',').map((d) => DAYS[+d % 7]).join(', '), time })
    if (time && dow === '1-5') return t('Mo–Fr um {time}', { time })
    if (/^\d+$/.test(m) && h === '*' && dow === '*') return t('stündlich zur Minute {m}', { m })
    if (/^\*\/\d+$/.test(m) && h === '*' && dow === '*') return t('alle {n} Minuten', { n: m.slice(2) })
    if (m === '0' && /^\*\/\d+$/.test(h) && dow === '*') return t('alle {n} Stunden', { n: h.slice(2) })
  }
  return cron
}

const ACTIONS: { value: Task['action']; label: string; perm: Permission }[] = [
  { value: 'command', label: t('Befehl senden'), perm: 'console' },
  { value: 'power', label: t('Start/Stopp'), perm: 'power' },
  { value: 'backup', label: t('Backup erstellen'), perm: 'backups' },
]

function Editor({ serverId, initial, onClose, onSaved, can }: { serverId: string; initial: Schedule | Draft; onClose: () => void; onSaved: () => void; can: (p: Permission) => boolean }) {
  const [d, setD] = useState<Draft>({ name: initial.name, cron: initial.cron, enabled: initial.enabled, only_online: initial.only_online, tasks: initial.tasks })
  const [preview, setPreview] = useState<{ next: string[] } | { error: string } | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const id = 'id' in initial ? initial.id : null

  useEffect(() => {
    const timer = setTimeout(() => {
      api.post<{ next: string[] }>('/api/schedules/preview', { cron: d.cron }).then(setPreview).catch((e) => setPreview({ error: e.message }))
    }, 300)
    return () => clearTimeout(timer)
  }, [d.cron])

  const setTask = (i: number, patch: Partial<Task>) => setD({ ...d, tasks: d.tasks.map((x, j) => (j === i ? { ...x, ...patch } : x)) })

  async function save() {
    setBusy(true)
    setError('')
    try {
      if (id) await api.put(`/api/servers/${serverId}/schedules/${id}`, d)
      else await api.post(`/api/servers/${serverId}/schedules`, d)
      onSaved()
    } catch (e) {
      setError((e as Error).message)
      setBusy(false)
    }
  }

  return (
    <Modal open onClose={onClose} title={id ? t('Zeitplan bearbeiten') : t('Neuer Zeitplan')} wide>
      <div className="space-y-5">
        {error && <Alert>{error}</Alert>}
        <div className="grid gap-4 md:grid-cols-2">
          <Field label={t('Name')}><Input value={d.name} onChange={(e) => setD({ ...d, name: e.target.value })} maxLength={100} /></Field>
          <Field
            label={t('Wann')}
            hint={preview && 'next' in preview ? (preview.next.length ? `${describe(d.cron)} · ${t('nächste: {list}', { list: preview.next.slice(0, 3).map(fmt).join(', ') })}` : t('tritt nie ein')) : preview && 'error' in preview ? <span className="text-bad">{preview.error}</span> : t('Minute Stunde Tag Monat Wochentag')}
          >
            <Input value={d.cron} onChange={(e) => setD({ ...d, cron: e.target.value })} className="font-mono" placeholder="0 4 * * *" />
          </Field>
        </div>
        <div className="flex flex-wrap gap-2 text-xs">
          {[[t('täglich 4 Uhr'), '0 4 * * *'], [t('alle 6 Std.'), '0 */6 * * *'], [t('stündlich'), '0 * * * *'], [t('alle 30 Min.'), '*/30 * * * *'], [t('Mo–Fr 18 Uhr'), '0 18 * * 1-5'], [t('sonntags 3 Uhr'), '0 3 * * 0']].map(([l, c]) => (
            <button key={c} type="button" onClick={() => setD({ ...d, cron: c })} className={cx('rounded-full border px-2.5 py-1', d.cron === c ? 'border-accent bg-accent/10 text-accent' : 'border-line text-muted hover:text-fg')}>{l}</button>
          ))}
        </div>

        <div className="space-y-2">
          <p className="text-sm font-medium">{t('Aufgaben (nacheinander)')}</p>
          {d.tasks.map((task, i) => (
            <div key={i} className="grid items-end gap-2 rounded-lg border border-line p-3 md:grid-cols-[9rem_10rem_1fr_auto]">
              <Field label={i === 0 ? t('Warten vorher') : t('Danach warten')}>
                <Select value={task.delay_secs} onChange={(e) => setTask(i, { delay_secs: +e.target.value })}>
                  {[0, 5, 10, 30, 50, 60, 120, 240, 300, 600, 900, 1800, 3600].map((s) => <option key={s} value={s}>{s === 0 ? t('sofort') : s < 60 ? t('{n} Sek.', { n: s }) : t('{n} Min.', { n: s / 60 })}</option>)}
                </Select>
              </Field>
              <Field label={t('Aktion')}>
                <Select value={task.action} onChange={(e) => setTask(i, { action: e.target.value as Task['action'], payload: e.target.value === 'power' ? 'restart' : '' })}>
                  {ACTIONS.map((a) => <option key={a.value} value={a.value} disabled={!can(a.perm)}>{a.label}</option>)}
                </Select>
              </Field>
              {task.action === 'command' && <Field label={t('Befehl')}><Input value={task.payload} onChange={(e) => setTask(i, { payload: e.target.value })} placeholder={t('say Hallo!')} className="font-mono" /></Field>}
              {task.action === 'power' && (
                <Field label={t('Was')}>
                  <Select value={task.payload} onChange={(e) => setTask(i, { payload: e.target.value })}>
                    <option value="restart">{t('Neustart')}</option>
                    <option value="start">{t('Starten')}</option>
                    <option value="stop">{t('Stoppen')}</option>
                    <option value="kill">{t('Sofort beenden')}</option>
                  </Select>
                </Field>
              )}
              {task.action === 'backup' && <p className="pb-2 text-sm text-muted">{t('Ersetzt bei vollem Limit das älteste ungesperrte Backup.')}</p>}
              <Button variant="ghost" title={t('Entfernen')} icon={<X className="size-4" />} onClick={() => setD({ ...d, tasks: d.tasks.filter((_, j) => j !== i) })} disabled={d.tasks.length === 1} />
            </div>
          ))}
          <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => setD({ ...d, tasks: [...d.tasks, { action: can('console') ? 'command' : can('power') ? 'power' : 'backup', payload: can('console') ? '' : can('power') ? 'restart' : '', delay_secs: 0 }] })} disabled={d.tasks.length >= 20}>{t('Aufgabe')}</Button>
        </div>

        <div className="flex flex-wrap gap-5 text-sm">
          <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={d.enabled} onChange={(e) => setD({ ...d, enabled: e.target.checked })} /> {t('Aktiv')}</label>
          <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={d.only_online} onChange={(e) => setD({ ...d, only_online: e.target.checked })} /> {t('Nur wenn der Server läuft')}</label>
        </div>
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose}>{t('Abbrechen')}</Button>
          <Button loading={busy} onClick={save}>{t('Speichern')}</Button>
        </div>
      </div>
    </Modal>
  )
}

export default function Schedules({ serverId, can }: { serverId: string; can: (p: Permission) => boolean }) {
  const [data, setData] = useState<{ timezone: string; schedules: Schedule[] } | null>(null)
  const [editing, setEditing] = useState<Schedule | Draft | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)

  const load = useCallback(() => {
    api.get<{ timezone: string; schedules: Schedule[] }>(`/api/servers/${serverId}/schedules`).then(setData).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [serverId])
  useEffect(load, [load])

  async function act(fn: () => Promise<unknown>, ok: string) {
    setMsg(null)
    try {
      await fn()
      setMsg({ kind: 'ok', text: ok })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    }
  }

  if (!data) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  const presets = PRESETS.filter((p) => p.needs.every(can))

  return (
    <Card>
      <CardHeader
        title={t('Zeitpläne')}
        subtitle={t('Aufgaben automatisch ausführen – Uhrzeiten in {tz}.', { tz: data.timezone })}
        actions={<Button icon={<Plus className="size-4" />} onClick={() => setEditing({ name: '', cron: '0 4 * * *', enabled: true, only_online: false, tasks: [{ action: can('console') ? 'command' : can('power') ? 'power' : 'backup', payload: can('console') ? '' : can('power') ? 'restart' : '', delay_secs: 0 }] })}>{t('Neuer Zeitplan')}</Button>}
      />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        {presets.length > 0 && (
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs text-muted">{t('Vorlagen:')}</span>
            {presets.map((p) => (
              <button key={p.label} type="button" onClick={() => setEditing(p.draft)} className="rounded-full border border-line px-3 py-1 text-xs hover:border-accent/40 hover:text-accent">{p.label}</button>
            ))}
          </div>
        )}
        {data.schedules.length === 0 ? (
          <Empty icon={<CalendarClock className="size-6" />} title={t('Noch keine Zeitpläne')} text={t('Zum Beispiel jede Nacht neu starten (mit Ansage im Spiel) oder täglich ein Backup.')} />
        ) : (
          <div className="divide-y divide-line rounded-lg border border-line">
            {data.schedules.map((sc) => (
              <div key={sc.id} className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
                <div className="min-w-0">
                  <p className="flex items-center gap-2 font-medium">
                    {sc.name}
                    {!sc.enabled && <span className="rounded-full bg-surface-2 px-2 py-0.5 text-xs font-normal text-muted">{t('pausiert')}</span>}
                    {sc.running && <span className="rounded-full bg-accent/10 px-2 py-0.5 text-xs font-normal text-accent">{t('läuft')}</span>}
                  </p>
                  <p className="text-xs text-muted">
                    {describe(sc.cron)} · {t(sc.tasks.length === 1 ? '{n} Aufgabe' : '{n} Aufgaben', { n: sc.tasks.length })}
                    {sc.enabled && sc.next_run && ` · ${t('nächste: {list}', { list: fmt(sc.next_run) })}`}
                  </p>
                  {sc.last_run && <p className={cx('text-xs', sc.last_result === 'erfolgreich' ? 'text-muted' : 'text-warn')}>{t('Zuletzt {date}: {result}', { date: fmt(sc.last_run), result: t(sc.last_result ?? '') })}</p>}
                </div>
                <div className="flex gap-1">
                  <Button variant="ghost" title={t('Jetzt ausführen')} icon={<Play className="size-4" />} disabled={sc.running} onClick={() => act(() => api.post(`/api/servers/${serverId}/schedules/${sc.id}/run`), t('Wird jetzt ausgeführt.'))} />
                  <Button variant="ghost" title={t('Bearbeiten')} icon={<Pencil className="size-4" />} onClick={() => setEditing(sc)} />
                  <Button variant="ghost" title={t('Löschen')} icon={<Trash2 className="size-4" />} onClick={() => confirm(t('Zeitplan „{name}“ löschen?', { name: sc.name })) && act(() => api.del(`/api/servers/${serverId}/schedules/${sc.id}`), t('Gelöscht.'))} />
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
      {editing && <Editor serverId={serverId} initial={editing} can={can} onClose={() => setEditing(null)} onSaved={() => { setEditing(null); load() }} />}
    </Card>
  )
}
