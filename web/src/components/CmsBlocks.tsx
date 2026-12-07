import { useState } from 'react'
import {
  BookOpen, Calendar, ChevronDown, CircleHelp, CreditCard, FileText, Gamepad2, Globe, Headphones, Heart, Info, LifeBuoy, Link as LinkIcon, Mail, Map, Megaphone,
  MessageCircle, Play, Rocket, Server, Shield, ShoppingCart, Star, Trophy, Users, Zap, type LucideIcon,
} from 'lucide-react'
import { Markdown } from './Markdown'
import { cx } from './ui'
import { t } from '../i18n'

/** Symbole für Seiten und Karten (gleiche Namen wie im Backend, `cms::ICONS`). */
export const CMS_ICONS: Record<string, LucideIcon> = {
  'file-text': FileText, link: LinkIcon, 'life-buoy': LifeBuoy, 'message-circle': MessageCircle, 'shopping-cart': ShoppingCart, 'book-open': BookOpen,
  globe: Globe, mail: Mail, headphones: Headphones, 'credit-card': CreditCard, users: Users, megaphone: Megaphone, server: Server, gamepad: Gamepad2,
  shield: Shield, info: Info, star: Star, heart: Heart, zap: Zap, trophy: Trophy, rocket: Rocket, 'help-circle': CircleHelp, calendar: Calendar, map: Map,
}

export type Card = { icon: string; title: string; text: string; button_label: string; button_url: string }
export type Block =
  | { type: 'hero'; title: string; text: string; button_label: string; button_url: string; image: string | null; align: string }
  | { type: 'text'; markdown: string }
  | { type: 'image'; asset: string; alt: string; caption: string; width: string }
  | { type: 'cards'; title: string; columns: number; items: Card[] }
  | { type: 'faq'; title: string; items: { q: string; a: string }[] }
  | { type: 'button'; label: string; url: string; style: string }
  | { type: 'video'; url: string; title: string; provider?: string; video_id?: string }
  | { type: 'notice'; kind: string; text: string }
  | { type: 'divider' }
  | { type: 'spacer'; size: string }

const asset = (id: string) => `/api/cms/assets/${id}`
const external = (u: string) => /^https?:/i.test(u)

function LinkButton({ label, url, secondary, className }: { label: string; url: string; secondary?: boolean; className?: string }) {
  if (!label) return null
  return (
    <a
      href={url || '#'}
      {...(external(url) ? { target: '_blank', rel: 'noopener noreferrer' } : {})}
      className={cx(
        'nf-btn inline-flex items-center justify-center rounded-md px-4 py-2 text-sm font-semibold transition-colors',
        secondary ? 'border border-line bg-surface-2 text-fg hover:border-accent/50' : 'nf-btn-primary bg-accent text-on-accent hover:bg-accent-strong',
        className,
      )}
    >
      {label}
    </a>
  )
}

/** Video erst nach Klick laden (keine Daten an YouTube/Vimeo, bevor jemand das will). */
function Video({ b }: { b: Extract<Block, { type: 'video' }> }) {
  const [on, setOn] = useState(false)
  if (!b.provider || !b.video_id) return <p className="text-sm text-muted">{t('Video-Link ungültig')}</p>
  const src = b.provider === 'vimeo' ? `https://player.vimeo.com/video/${b.video_id}?autoplay=1&dnt=1` : `https://www.youtube-nocookie.com/embed/${b.video_id}?autoplay=1`
  return (
    <figure>
      <div className="relative aspect-video overflow-hidden rounded-lg border border-line bg-bg">
        {on ? (
          <iframe src={src} title={b.title || 'Video'} className="absolute inset-0 size-full" allow="autoplay; fullscreen; picture-in-picture" allowFullScreen referrerPolicy="strict-origin-when-cross-origin" />
        ) : (
          <button type="button" onClick={() => setOn(true)} className="nf-grid absolute inset-0 flex flex-col items-center justify-center gap-3 text-center">
            <span className="grid size-16 place-items-center rounded-full bg-accent text-on-accent shadow-lg"><Play className="size-7" /></span>
            <span className="font-medium">{b.title || t('Video abspielen')}</span>
            <span className="max-w-sm px-4 text-xs text-muted">{t('Beim Abspielen wird das Video von {p} geladen; dabei werden Daten an {p} übertragen.', { p: b.provider === 'vimeo' ? 'Vimeo' : 'YouTube' })}</span>
          </button>
        )}
      </div>
    </figure>
  )
}

function Faq({ b }: { b: Extract<Block, { type: 'faq' }> }) {
  const [open, setOpen] = useState<number | null>(0)
  return (
    <section>
      {b.title && <h2 className="mb-4 text-2xl font-bold tracking-tight">{b.title}</h2>}
      <div className="divide-y divide-line rounded-lg border border-line bg-surface">
        {b.items.map((f, i) => (
          <div key={i}>
            <button type="button" onClick={() => setOpen(open === i ? null : i)} className="flex w-full items-center justify-between gap-3 px-5 py-4 text-left font-medium" aria-expanded={open === i}>
              {f.q}
              <ChevronDown className={cx('size-4 shrink-0 text-muted transition-transform', open === i && 'rotate-180')} />
            </button>
            {open === i && <div className="px-5 pb-4 text-sm"><Markdown source={f.a} /></div>}
          </div>
        ))}
      </div>
    </section>
  )
}

/** Texte eines Bausteins durch t() schicken: Gibt es zu einem deutschen Text eine Übersetzung
 * (z. B. Beispielinhalte der Demo), erscheint sie auf Englisch – alles andere bleibt, wie der Hoster es schrieb. */
const SKIP = new Set(['type', 'image', 'url', 'button_url', 'icon', 'kind', 'align', 'size', 'provider', 'video_id', 'columns'])
function localize<T>(v: T, key = ''): T {
  if (typeof v === 'string') return (SKIP.has(key) || !v ? v : t(v)) as T
  if (Array.isArray(v)) return v.map((x) => localize(x)) as T
  if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, localize(x, k)])) as T
  return v
}

export function CmsBlock({ b: raw }: { b: Block }) {
  const b = localize(raw)
  switch (b.type) {
    case 'hero':
      return (
        <section className={cx('nf-card relative overflow-hidden rounded-xl border border-line bg-surface', b.image ? 'min-h-72' : '')}>
          {b.image && <img src={asset(b.image)} alt="" className="absolute inset-0 size-full object-cover opacity-40" />}
          <div className={cx('relative px-6 py-14 sm:px-12', b.align === 'left' ? 'text-left' : 'text-center')}>
            <h1 className="text-3xl font-bold tracking-tight sm:text-5xl">{b.title}</h1>
            {b.text && <p className={cx('mt-4 text-lg text-muted', b.align !== 'left' && 'mx-auto max-w-2xl')}>{b.text}</p>}
            {b.button_label && <LinkButton className="mt-8" label={b.button_label} url={b.button_url} />}
          </div>
        </section>
      )
    case 'text':
      return <div className="max-w-3xl"><Markdown source={b.markdown} /></div>
    case 'image':
      return (
        <figure className={cx(b.width === 'narrow' ? 'mx-auto max-w-xl' : b.width === 'full' ? '' : 'mx-auto max-w-4xl')}>
          <img src={asset(b.asset)} alt={b.alt} className="w-full rounded-lg border border-line" loading="lazy" />
          {b.caption && <figcaption className="mt-2 text-center text-sm text-muted">{b.caption}</figcaption>}
        </figure>
      )
    case 'cards':
      return (
        <section>
          {b.title && <h2 className="mb-4 text-2xl font-bold tracking-tight">{b.title}</h2>}
          <div className={cx('grid gap-4', b.columns >= 4 ? 'sm:grid-cols-2 lg:grid-cols-4' : b.columns === 3 ? 'sm:grid-cols-2 lg:grid-cols-3' : b.columns === 2 ? 'sm:grid-cols-2' : '')}>
            {b.items.map((c, i) => {
              const Icon = CMS_ICONS[c.icon]
              return (
                <div key={i} className="nf-card flex flex-col rounded-lg border border-line bg-surface p-5">
                  {Icon && <span className="mb-3 grid size-10 place-items-center rounded-md bg-accent/10 text-accent"><Icon className="size-5" /></span>}
                  {c.title && <h3 className="font-semibold">{c.title}</h3>}
                  {c.text && <div className="mt-1 flex-1 text-sm text-muted"><Markdown source={c.text} /></div>}
                  {c.button_label && <LinkButton className="mt-4 self-start" secondary label={c.button_label} url={c.button_url} />}
                </div>
              )
            })}
          </div>
        </section>
      )
    case 'faq':
      return <Faq b={b} />
    case 'button':
      return <div><LinkButton label={b.label} url={b.url} secondary={b.style === 'secondary'} /></div>
    case 'video':
      return <Video b={b} />
    case 'notice': {
      const cls = { ok: 'border-ok/30 bg-ok/10', warn: 'border-warn/30 bg-warn/10', error: 'border-bad/30 bg-bad/10', info: 'border-accent/30 bg-accent/10' }[b.kind] ?? 'border-accent/30 bg-accent/10'
      return <div className={cx('rounded-md border border-l-[3px] px-4 py-3 text-sm', cls)}><Markdown source={b.text} /></div>
    }
    case 'divider':
      return <hr className="border-line" />
    case 'spacer':
      return <div className={b.size === 'small' ? 'h-2' : b.size === 'large' ? 'h-16' : 'h-8'} />
    default:
      return null
  }
}

/** Ganze Seite aus Bausteinen. */
export function CmsBlocks({ blocks }: { blocks: Block[] }) {
  return (
    <div className="space-y-8">
      {blocks.map((b, i) => <CmsBlock key={i} b={b} />)}
    </div>
  )
}
