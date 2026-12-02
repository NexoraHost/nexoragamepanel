import { useEffect, useState } from 'react'
import { CheckCircle2, Info, Megaphone, TriangleAlert, Wrench, X } from 'lucide-react'
import { api } from '../api'
import { cx } from './ui'
import { locale, t } from '../i18n'

export type Announcement = {
  id: string
  title: string
  body: string
  level: 'info' | 'success' | 'warning' | 'maintenance'
  audience: 'all' | 'customers' | 'admins'
  starts_at: string | null
  ends_at: string | null
  dismissible: boolean
  created_at: string
}

const DISMISSED = 'nexo:dismissed-announcements'
export const LEVEL_STYLE: Record<Announcement['level'], { cls: string; icon: typeof Info; label: string }> = {
  info: { cls: 'border-accent/30 bg-accent/10 text-accent', icon: Info, label: t('Info') },
  success: { cls: 'border-ok/30 bg-ok/10 text-ok', icon: CheckCircle2, label: t('Neuigkeit') },
  warning: { cls: 'border-warn/30 bg-warn/10 text-warn', icon: TriangleAlert, label: t('Hinweis') },
  maintenance: { cls: 'border-bad/30 bg-bad/10 text-bad', icon: Wrench, label: t('Wartung') },
}

function dismissed(): string[] {
  try {
    return JSON.parse(localStorage.getItem(DISMISSED) || '[]')
  } catch {
    return []
  }
}

export const fmtRange = (a: Announcement) => {
  const f = (d: string) => new Date(d).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' })
  if (a.starts_at && a.ends_at) return `${f(a.starts_at)} – ${f(a.ends_at)}`
  if (a.ends_at) return t('bis {date}', { date: f(a.ends_at) })
  return ''
}

/** Banner mit aktuellen Ankündigungen (Wartung, Neuigkeiten) – alle 5 Minuten aktualisiert. */
export function AnnouncementBanner() {
  const [list, setList] = useState<Announcement[]>([])
  const [hidden, setHidden] = useState<string[]>(dismissed)
  useEffect(() => {
    const load = () => api.get<Announcement[]>('/api/announcements').then(setList).catch(() => {})
    load()
    const timer = setInterval(() => { if (!document.hidden) load() }, 300_000)
    return () => clearInterval(timer)
  }, [])
  const visible = list.filter((a) => !(a.dismissible && hidden.includes(a.id)))
  if (!visible.length) return null
  function hide(id: string) {
    const next = [...hidden, id].slice(-50)
    setHidden(next)
    try {
      localStorage.setItem(DISMISSED, JSON.stringify(next))
    } catch {
      /* privater Modus */
    }
  }
  return (
    <div className="mb-6 space-y-2">
      {visible.map((a) => {
        const { cls, icon: Icon } = LEVEL_STYLE[a.level] ?? LEVEL_STYLE.info
        const range = fmtRange(a)
        return (
          <div key={a.id} role="status" className={cx('flex items-start gap-3 rounded-lg border px-4 py-3 text-sm', cls)}>
            <Icon className="mt-0.5 size-4 shrink-0" />
            <div className="min-w-0 flex-1">
              <p className="font-medium">{a.title}{range && <span className="ml-2 font-normal opacity-80">{range}</span>}</p>
              {a.body && <p className="mt-0.5 whitespace-pre-line text-fg/80">{a.body}</p>}
            </div>
            {a.dismissible && (
              <button onClick={() => hide(a.id)} className="rounded p-0.5 opacity-70 hover:opacity-100" aria-label={t('Ausblenden')}>
                <X className="size-4" />
              </button>
            )}
          </div>
        )
      })}
    </div>
  )
}

export { Megaphone }
