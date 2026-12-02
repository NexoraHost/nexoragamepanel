import { useEffect } from 'react'
import { Link, Navigate, useParams } from 'react-router'
import { ArrowLeft } from 'lucide-react'
import { Markdown, headings } from '../components/Markdown'
import { cx } from '../components/ui'
import { t } from '../i18n'
import gems from '../../public/docs/GEMS.md?raw'
import apiDoc from '../../public/docs/API.md?raw'
import privacy from '../../public/docs/DATENSCHUTZ.md?raw'

/** Anleitungen im Panel als lesbare Seite (statt roher Markdown-Datei). */
const DOCS: Record<string, { title: string; source: string }> = {
  gems: { title: 'Gems', source: gems },
  api: { title: 'API', source: apiDoc },
  datenschutz: { title: 'Datenschutz', source: privacy },
}
const LINKS: Record<string, string> = { 'GEMS.md': '/hilfe/gems', 'API.md': '/hilfe/api', 'DATENSCHUTZ.md': '/hilfe/datenschutz' }

/** Relative Links der Anleitungen auf Panel-Adressen abbilden. */
export function docLink(href: string) {
  if (LINKS[href]) return LINKS[href]
  if (/^[\w.-]+\.json$/.test(href)) return `/docs/${href}`
  return href
}

export default function Help() {
  const { doc = '' } = useParams()
  const d = DOCS[doc]
  useEffect(() => {
    if (d) document.title = `${d.title} – ${t('Anleitung')}`
  }, [d])
  if (!d) return <Navigate to="/hilfe/gems" replace />
  const toc = headings(d.source).filter((h) => h.level === 2)
  return (
    <div className="grid gap-8 xl:grid-cols-[minmax(0,1fr)_240px]">
      <article className="min-w-0 max-w-3xl">
        <button type="button" onClick={() => history.back()} className="mb-6 inline-flex items-center gap-1.5 text-sm text-muted hover:text-fg">
          <ArrowLeft className="size-4" />{t('Zurück')}
        </button>
        <Markdown source={d.source} link={docLink} />
      </article>
      {toc.length > 2 && (
        <aside className="hidden xl:block">
          <nav className="sticky top-8 space-y-1 text-sm">
            <p className="mb-2 text-xs font-medium uppercase tracking-wider text-muted">{t('Inhalt')}</p>
            {toc.map((h) => <a key={h.id} href={`#${h.id}`} className={cx('block rounded px-2 py-1 text-muted hover:bg-surface-2 hover:text-fg')}>{h.text}</a>)}
            <div className="border-t border-line pt-2">
              {Object.entries(DOCS).filter(([k]) => k !== doc).map(([k, v]) => <Link key={k} to={`/hilfe/${k}`} className="block rounded px-2 py-1 text-muted hover:text-fg">{t('Anleitung')}: {v.title}</Link>)}
            </div>
          </nav>
        </aside>
      )}
    </div>
  )
}
