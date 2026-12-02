import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Megaphone, Pencil, Plus, Trash2 } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, Empty, Field, Input, Modal, PageHeader, Select, Spinner, Textarea, cx } from '../../components/ui'
import { LEVEL_STYLE, fmtRange, type Announcement } from '../../components/Announcements'
import { t } from '../../i18n'

type Form = { title: string; body: string; level: Announcement['level']; audience: Announcement['audience']; starts_at: string; ends_at: string; dismissible: boolean }
const empty: Form = { title: '', body: '', level: 'info', audience: 'all', starts_at: '', ends_at: '', dismissible: true }

/** ISO → Wert für <input type="datetime-local"> (lokale Zeit). */
const toLocal = (iso: string | null) => (iso ? new Date(new Date(iso).getTime() - new Date().getTimezoneOffset() * 60_000).toISOString().slice(0, 16) : '')
const toIso = (local: string) => (local ? new Date(local).toISOString() : null)

function status(a: Announcement) {
  const now = Date.now()
  if (a.starts_at && new Date(a.starts_at).getTime() > now) return { label: t('geplant'), cls: 'bg-accent/10 text-accent' }
  if (a.ends_at && new Date(a.ends_at).getTime() <= now) return { label: t('abgelaufen'), cls: 'bg-surface-2 text-muted' }
  return { label: t('sichtbar'), cls: 'bg-ok/10 text-ok' }
}

const AUDIENCE = { all: t('Alle'), customers: t('Nur Kunden'), admins: t('Nur Admins') }

export default function Announcements() {
  const [list, setList] = useState<Announcement[] | null>(null)
  const [editing, setEditing] = useState<Announcement | 'new' | null>(null)
  const [f, setF] = useState<Form>(empty)
  const [error, setError] = useState('')
  const load = useCallback(() => void api.get<Announcement[]>('/api/admin/announcements').then(setList).catch((e) => setError(e.message)), [])
  useEffect(load, [load])

  function open(a: Announcement | 'new') {
    setError('')
    setEditing(a)
    setF(a === 'new' ? empty : { title: a.title, body: a.body, level: a.level, audience: a.audience, starts_at: toLocal(a.starts_at), ends_at: toLocal(a.ends_at), dismissible: a.dismissible })
  }
  async function save(e: FormEvent) {
    e.preventDefault()
    setError('')
    const body = { ...f, starts_at: toIso(f.starts_at), ends_at: toIso(f.ends_at) }
    try {
      if (editing === 'new') await api.post('/api/admin/announcements', body)
      else if (editing) await api.patch(`/api/admin/announcements/${editing.id}`, body)
      setEditing(null)
      load()
    } catch (err) {
      setError((err as Error).message)
    }
  }
  async function remove(a: Announcement) {
    if (!confirm(t('„{name}“ löschen?', { name: a.title }))) return
    await api.del(`/api/admin/announcements/${a.id}`).catch((e) => setError(e.message))
    load()
  }

  return (
    <>
      <PageHeader title={t('Ankündigungen')} subtitle={t('Banner für Wartungen und Neuigkeiten – erscheinen oben auf jeder Seite.')} actions={<Button icon={<Plus className="size-4" />} onClick={() => open('new')}>{t('Neue Ankündigung')}</Button>} />
      {error && !editing && <div className="mb-4"><Alert>{error}</Alert></div>}
      <Card>
        {!list ? <Spinner /> : list.length === 0 ? (
          <Empty icon={<Megaphone className="size-6" />} title={t('Noch keine Ankündigungen')} text={t('Z. B. „Geplante Wartung am Sonntag 2–4 Uhr“ – mit Zeitraum erscheint und verschwindet sie automatisch.')} />
        ) : (
          <ul className="divide-y divide-line">
            {list.map((a) => {
              const { cls, icon: Icon, label } = LEVEL_STYLE[a.level]
              const st = status(a)
              return (
                <li key={a.id} className="flex flex-wrap items-start gap-4 px-5 py-4">
                  <span className={cx('grid size-9 shrink-0 place-items-center rounded-lg border', cls)}><Icon className="size-4" /></span>
                  <div className="min-w-0 flex-1">
                    <p className="flex flex-wrap items-center gap-2 font-medium">
                      {a.title}
                      <span className={cx('rounded-full px-2 py-0.5 text-xs font-normal', st.cls)}>{st.label}</span>
                    </p>
                    {a.body && <p className="mt-0.5 line-clamp-2 whitespace-pre-line text-sm text-muted">{a.body}</p>}
                    <p className="mt-1 text-xs text-muted">{label} · {AUDIENCE[a.audience]}{fmtRange(a) ? ` · ${fmtRange(a)}` : ''}{a.dismissible ? '' : ` · ${t('nicht wegklickbar')}`}</p>
                  </div>
                  <div className="flex gap-1">
                    <Button variant="ghost" onClick={() => open(a)} aria-label={t('Bearbeiten')}><Pencil className="size-4" /></Button>
                    <Button variant="ghost" onClick={() => remove(a)} aria-label={t('Löschen')}><Trash2 className="size-4" /></Button>
                  </div>
                </li>
              )
            })}
          </ul>
        )}
      </Card>
      <Modal open={!!editing} onClose={() => setEditing(null)} title={editing === 'new' ? t('Neue Ankündigung') : t('Ankündigung bearbeiten')} wide>
        <form onSubmit={save} className="space-y-4">
          {error && <Alert>{error}</Alert>}
          <Field label={t('Titel')}><Input value={f.title} maxLength={120} required onChange={(e) => setF({ ...f, title: e.target.value })} placeholder={t('Geplante Wartung')} /></Field>
          <Field label={t('Text')} hint={t('Optional, bis 2000 Zeichen')}><Textarea rows={4} value={f.body} maxLength={2000} onChange={(e) => setF({ ...f, body: e.target.value })} className="font-sans" /></Field>
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label={t('Art')}>
              <Select value={f.level} onChange={(e) => setF({ ...f, level: e.target.value as Form['level'] })}>
                <option value="info">{t('Info')}</option>
                <option value="success">{t('Neuigkeit')}</option>
                <option value="warning">{t('Hinweis')}</option>
                <option value="maintenance">{t('Wartung (nicht wegklickbar)')}</option>
              </Select>
            </Field>
            <Field label={t('Für')}>
              <Select value={f.audience} onChange={(e) => setF({ ...f, audience: e.target.value as Form['audience'] })}>
                <option value="all">{AUDIENCE.all}</option>
                <option value="customers">{AUDIENCE.customers}</option>
                <option value="admins">{AUDIENCE.admins}</option>
              </Select>
            </Field>
            <Field label={t('Sichtbar ab')} hint={t('leer = sofort')}><Input type="datetime-local" value={f.starts_at} onChange={(e) => setF({ ...f, starts_at: e.target.value })} /></Field>
            <Field label={t('Sichtbar bis')} hint={t('leer = bis gelöscht')}><Input type="datetime-local" value={f.ends_at} onChange={(e) => setF({ ...f, ends_at: e.target.value })} /></Field>
          </div>
          {f.level !== 'maintenance' && (
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={f.dismissible} onChange={(e) => setF({ ...f, dismissible: e.target.checked })} className="accent-accent" />
              {t('Kunden dürfen das Banner ausblenden')}
            </label>
          )}
          <div className="flex justify-end"><Button type="submit">{t('Speichern')}</Button></div>
        </form>
      </Modal>
    </>
  )
}
