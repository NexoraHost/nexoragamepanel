import { useEffect, useState } from 'react'
import { Link, useParams, useSearchParams } from 'react-router'
import { LogIn } from 'lucide-react'
import { api } from '../api'
import { CmsBlocks, type Block } from '../components/CmsBlocks'
import { BrandFooter, Logo } from '../components/Layout'
import { Alert, Empty, Spinner } from '../components/ui'
import { t } from '../i18n'

type Page = { slug: string; title: string; public: boolean; preview: boolean; blocks: Block[] }

function usePage(slug: string | undefined, preview: boolean) {
  const [page, setPage] = useState<Page | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    if (!slug) return
    setPage(null)
    setError('')
    api.get<Page>(`/api/cms/pages/${encodeURIComponent(slug)}${preview ? '?preview=1' : ''}`)
      .then((p) => {
        setPage(p)
        document.title = p.title
      })
      .catch((e) => setError(e.message))
  }, [slug, preview])
  return { page, error }
}

/** Seite im angemeldeten Panel (innerhalb des normalen Layouts). */
export default function CmsPage() {
  const { slug } = useParams()
  const [params] = useSearchParams()
  const { page, error } = usePage(slug, params.get('vorschau') === '1')
  if (error) return <Empty icon={<LogIn className="size-6" />} title={t('Seite nicht gefunden')} text={error} />
  if (!page) return <Spinner />
  return (
    <>
      {page.preview && <div className="mb-6"><Alert kind="info">{t('Vorschau des Entwurfs – so sieht die Seite nach dem Veröffentlichen aus.')}</Alert></div>}
      <CmsBlocks blocks={page.blocks} />
    </>
  )
}

/** Öffentliche Seite ohne Anmeldung (z. B. Regeln, FAQ, Impressum des Hosters). */
export function PublicCmsPage({ slug }: { slug: string }) {
  const { page, error } = usePage(slug, false)
  return (
    <div className="min-h-full">
      <header className="border-b border-line bg-surface">
        <div className="mx-auto flex max-w-6xl items-center justify-between px-5 py-3">
          <Link to="/"><Logo /></Link>
          <a href="/" className="inline-flex items-center gap-2 rounded-md bg-accent px-3.5 py-2 text-sm font-semibold text-on-accent hover:bg-accent-strong"><LogIn className="size-4" />{t('Anmelden')}</a>
        </div>
      </header>
      <main className="mx-auto max-w-6xl px-5 py-10">
        {error ? <Empty icon={<LogIn className="size-6" />} title={t('Seite nicht gefunden')} text={t('Diese Seite gibt es nicht oder sie ist nur für angemeldete Kunden sichtbar.')} /> : !page ? <Spinner /> : <CmsBlocks blocks={page.blocks} />}
        <BrandFooter className="mt-12 border-t border-line pt-6" />
      </main>
    </div>
  )
}
