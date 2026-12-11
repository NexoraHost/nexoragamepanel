import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { NavLink, Outlet, useLocation } from 'react-router'
import {
  BookOpen, Ellipsis, Boxes, ChevronDown, CreditCard, Database, FileText, Gamepad2, Gauge, Globe, HardDrive, Headphones,
  Gem, LifeBuoy, Link as LinkIcon, LogOut, ShieldAlert, UserCog, Mail, Megaphone, Menu, MessageCircle, Moon, Search as SearchIcon, Server,
  Settings, ShoppingCart, Sun, Trash2, Truck, Users, X, type LucideIcon,
} from 'lucide-react'
import { SearchButton, SearchPalette, useSearchShortcut } from './Search'
import { AnnouncementBanner } from './Announcements'
import { DemoBanner } from './Demo'
import { useBranding, useThemeMode } from '../branding'
import { api } from '../api'
import { LangToggle } from './LangToggle'
import { useAuth } from '../auth'
import { cx } from './ui'
import { CMS_ICONS } from './CmsBlocks'
import { BrandMark, BrandName } from './BrandMark'
import { t } from '../i18n'

/** Symbole für eigene Menüpunkte (Namen wie im Backend, `NAV_ICONS`). */
export const NAV_ICONS: Record<string, LucideIcon> = {
  link: LinkIcon, 'life-buoy': LifeBuoy, 'message-circle': MessageCircle, 'shopping-cart': ShoppingCart, 'book-open': BookOpen, globe: Globe,
  mail: Mail, headphones: Headphones, 'credit-card': CreditCard, 'file-text': FileText, users: Users, megaphone: Megaphone, server: Server,
  gamepad: Gamepad2,
}
/** Verständliche Namen der Symbole für die Auswahl im Design-Studio */
export const NAV_ICON_LABELS: Record<string, string> = {
  link: 'Link', 'life-buoy': 'Hilfe', 'message-circle': 'Chat / Discord', 'shopping-cart': 'Shop', 'book-open': 'Anleitung / Doku', globe: 'Webseite',
  mail: 'E-Mail', headphones: 'Support', 'credit-card': 'Bezahlen', 'file-text': 'Dokument', users: 'Community', megaphone: 'Neuigkeiten', server: 'Server',
  gamepad: 'Spiele',
}

/**
 * Logo des Betreibers: passend zur Variante (eigenes Logo für hell), in der eingestellten Höhe.
 * `compact` nutzt das kleine Symbol (falls hochgeladen), z. B. in der mobilen Kopfzeile.
 */
export function Logo({ compact = false, large = false, nameClass }: { compact?: boolean; large?: boolean; nameClass?: string }) {
  const { branding } = useBranding()
  const { mode } = useThemeMode()
  const s = branding?.settings
  const name = s?.name ?? 'NexoraGamePanel'
  const height = large ? Math.max(48, (s?.logo_height ?? 32) * 1.5) : (s?.logo_height ?? 32)
  const icon = compact ? branding?.icon_url : null
  const themed = mode === 'light' && branding?.logo_light_url ? branding.logo_light_url : branding?.logo_url
  const logo = icon || (large && branding?.login_logo_url) || themed || null
  const logoOnly = !!logo && !icon && !!s?.logo_only
  return (
    <div className="flex min-w-0 items-center gap-2.5">
      {logo ? (
        <img
          src={logo}
          alt={name}
          style={{ height, maxWidth: logoOnly || (large && branding?.login_logo_url) ? 260 : height }}
          className={cx('shrink-0 object-contain', !logoOnly && !(large && branding?.login_logo_url) && 'rounded-lg')}
        />
      ) : (
        // Ohne eigenes Logo: NexoraGamePanel-Symbol.
        <BrandMark size={height} className="shrink-0" />
      )}
      {!logoOnly && !(large && branding?.login_logo_url) && <BrandName name={name} className={cx('truncate font-bold tracking-tight', nameClass ?? 'text-lg')} />}
    </div>
  )
}

/** Fußzeile mit Betreiber-Links (Impressum, Datenschutz …) und ggf. „Powered by“. */
export function BrandFooter({ className }: { className?: string }) {
  const { branding } = useBranding()
  const links = branding?.settings.links ?? []
  if (!links.length && !branding?.powered_by) return null
  return (
    <div className={cx('flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted', className)}>
      {links.map((l) => (
        <a key={l.label + l.url} href={l.url} target="_blank" rel="noopener noreferrer" className="hover:text-fg">
          {t(l.label)}
        </a>
      ))}
      {(branding?.powered_by ?? true) && (
        <a href="https://nexoragamepanel.com" target="_blank" rel="noopener" className="opacity-70 hover:text-fg hover:opacity-100">{t('Powered by NexoraGamePanel')}</a>
      )}
    </div>
  )
}

const itemCls = (active: boolean, top: boolean) =>
  cx(
    'flex items-center gap-3 rounded-md px-3 py-2 text-sm transition-colors whitespace-nowrap [&>svg]:shrink-0',
    top && 'gap-2 px-2.5 py-1.5',
    active
      ? cx('nf-nav-active bg-surface-2 font-medium text-fg [&>svg]:text-accent', top ? 'shadow-[inset_0_-2px_0_var(--color-accent)]' : 'shadow-[inset_3px_0_0_var(--color-accent)]')
      : 'text-muted hover:bg-surface-2/60 hover:text-fg',
  )

/** Zwischenüberschrift im Admin-Menü (nur in der Seitenleiste). */
function NavGroup({ label, top = false }: { label: string; top?: boolean }) {
  return top ? null : <p className="mt-5 mb-1 px-3 text-xs font-medium text-muted/70">{label}</p>
}

function NavItem({ to, icon, label, end, badge, top = false }: { to: string; icon: React.ReactNode; label: string; end?: boolean; badge?: boolean; top?: boolean }) {
  return (
    <NavLink to={to} end={end} className={({ isActive }) => itemCls(isActive, top)}>
      {icon}
      {label}
      {badge && <span className="ml-auto size-2 rounded-full bg-warn" title={t('Update verfügbar')} />}
    </NavLink>
  )
}

/** Hell/Dunkel umschalten (nur wenn der Betreiber es erlaubt). */
function ThemeToggle({ className }: { className?: string }) {
  const { mode, allowed, toggle } = useThemeMode()
  if (!allowed) return null
  return (
    <button onClick={toggle} className={cx('rounded-md p-2 text-muted hover:bg-surface-2 hover:text-fg', className)} title={mode === 'light' ? t('Dunkel') : t('Hell')} aria-label={t('Hell/Dunkel umschalten')}>
      {mode === 'light' ? <Moon className="size-4" /> : <Sun className="size-4" />}
    </button>
  )
}

/** Aufklappmenü der Kopfleiste („Verwaltung“, „Mehr“). */
function TopMenu({ label, icon, active, align = 'left', children }: { label: string; icon: React.ReactNode; active: boolean; align?: 'left' | 'right'; children: React.ReactNode }) {
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  const location = useLocation()
  useEffect(() => setOpen(false), [location.pathname])
  useEffect(() => {
    if (!open) return
    const close = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false)
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false)
    window.addEventListener('mousedown', close)
    window.addEventListener('keydown', esc)
    return () => (window.removeEventListener('mousedown', close), window.removeEventListener('keydown', esc))
  }, [open])
  return (
    <div ref={ref} className="relative shrink-0">
      <button onClick={() => setOpen(!open)} className={itemCls(active, true)} aria-expanded={open} aria-haspopup="menu">
        {icon} {label} <ChevronDown className="size-3.5" />
      </button>
      {open && (
        <div className={cx('absolute top-full z-50 mt-1 w-56 space-y-0.5 rounded-lg border border-line border-t-2 border-t-accent bg-surface p-1.5 shadow-xl', align === 'right' ? 'right-0' : 'left-0')} onClick={() => setOpen(false)}>
          {children}
        </div>
      )}
    </div>
  )
}

type TopItem = { key: string; render: (top: boolean) => React.ReactNode; active?: boolean }

/**
 * Menüpunkte der Kopfleiste: so viele wie hineinpassen, der Rest landet unter „Mehr“.
 * Die Breiten werden an einer unsichtbaren Kopie gemessen, damit nichts überlappt –
 * egal wie viele eigene Menüpunkte der Betreiber anlegt.
 */
function TopNav({ items, trailing }: { items: TopItem[]; trailing?: React.ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  const measure = useRef<HTMLDivElement>(null)
  const [fit, setFit] = useState(items.length)
  const sig = items.map((i) => i.key).join('|')
  useLayoutEffect(() => {
    const el = box.current
    const m = measure.current
    if (!el || !m) return
    const calc = () => {
      const kids = Array.from(m.children) as HTMLElement[]
      const widths = kids.slice(0, items.length).map((k) => k.offsetWidth)
      const more = kids[items.length]?.offsetWidth ?? 90
      const tail = kids[items.length + 1]?.offsetWidth ?? 0
      const gap = 4
      const avail = el.clientWidth - (tail ? tail + gap : 0)
      let used = 0
      let n = 0
      for (; n < widths.length; n++) {
        const rest = n + 1 < widths.length ? more + gap : 0
        if (used + widths[n] + rest > avail) break
        used += widths[n] + gap
      }
      setFit(n)
    }
    calc()
    const ro = new ResizeObserver(calc)
    ro.observe(el)
    return () => ro.disconnect()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sig])
  const shown = items.slice(0, fit)
  const hidden = items.slice(fit)
  return (
    <div ref={box} className="relative flex min-w-0 flex-1 items-center gap-1">
      {/* Messkopie: unsichtbar, gleiche Darstellung, nimmt keinen Platz ein. */}
      <div ref={measure} aria-hidden className="pointer-events-none invisible absolute left-0 top-0 flex items-center gap-1">
        {items.map((i) => <div key={i.key} className="shrink-0">{i.render(true)}</div>)}
        <div className="shrink-0"><span className={itemCls(false, true)}><Ellipsis className="size-4" /> {t('Mehr')} <ChevronDown className="size-3.5" /></span></div>
        {trailing && <div className="shrink-0">{trailing}</div>}
      </div>
      <nav className="flex min-w-0 items-center gap-1">
        {shown.map((i) => <div key={i.key} className="shrink-0">{i.render(true)}</div>)}
        {hidden.length > 0 && (
          <TopMenu label={t('Mehr')} icon={<Ellipsis className="size-4" />} active={hidden.some((i) => i.active)}>
            {hidden.map((i) => <div key={i.key}>{i.render(false)}</div>)}
          </TopMenu>
        )}
        {trailing}
      </nav>
    </div>
  )
}

export function Layout() {
  const { user, logout } = useAuth()
  const location = useLocation()
  const [need2fa, setNeed2fa] = useState(false)
  useEffect(() => {
    if (!user?.is_admin) return
    api.get<{ two_factor: boolean; two_factor_required: boolean }>('/api/account').then((a) => setNeed2fa(a.two_factor_required && !a.two_factor)).catch(() => {})
  }, [user, location.pathname])
  const { branding } = useBranding()
  const s = branding?.settings
  const topbar = s?.layout === 'topbar'
  const [open, setOpen] = useState(false)
  const icon = 'size-4'
  const [searching, setSearching] = useState(false)
  const openSearch = useCallback(() => (setOpen(false), setSearching(true)), [])
  useSearchShortcut(openSearch)
  // Admins: Hinweis-Punkt bei „Updates“, wenn eine neue Version bereitsteht (Server cacht 10 Min.).
  const [updateAvailable, setUpdateAvailable] = useState(false)
  useEffect(() => {
    if (!user?.is_admin) return
    api.get<{ update_available: boolean }>('/api/admin/update').then((u) => setUpdateAvailable(u.update_available)).catch(() => {})
  }, [user?.is_admin, location.pathname])

  const adminItems = (top: boolean) => (
    <>
      <NavItem top={top} to="/admin" end icon={<Gauge className={icon} />} label={t('Übersicht')} />
      <NavGroup top={top} label={t('Betrieb')} />
      <NavItem top={top} to="/admin/servers" icon={<Boxes className={icon} />} label={t('Alle Server')} />
      <NavItem top={top} to="/admin/users" icon={<Users className={icon} />} label={t('Benutzer')} />
      <NavItem top={top} to="/admin/nodes" icon={<HardDrive className={icon} />} label={t('Nodes')} />
      <NavItem top={top} to="/admin/databases" icon={<Database className={icon} />} label={t('Datenbanken')} />
      <NavGroup top={top} label={t('Inhalte')} />
      <NavItem top={top} to="/admin/templates" icon={<Gem className={icon} />} label={t('Gems')} />
      <NavItem top={top} to="/admin/pages" icon={<FileText className={icon} />} label={t('Seiten')} />
      <NavItem top={top} to="/admin/announcements" icon={<Megaphone className={icon} />} label={t('Ankündigungen')} />
      <NavItem top={top} to="/admin/migrate" icon={<Truck className={icon} />} label={t('Umzug')} />
      <NavItem top={top} to="/admin/trash" icon={<Trash2 className={icon} />} label={t('Papierkorb')} />
      <NavGroup top={top} label={t('System')} />
      <NavItem top={top} to="/admin/settings" icon={<Settings className={icon} />} label={t('Einstellungen')} badge={updateAvailable} />
    </>
  )
  // Eigene Seiten aus dem CMS, die im Menü stehen sollen.
  const [cmsNav, setCmsNav] = useState<{ slug: string; title: string; icon: string; in_menu: boolean }[]>([])
  useEffect(() => {
    api.get<{ slug: string; title: string; icon: string; in_menu: boolean }[]>('/api/cms/nav').then((n) => setCmsNav(n.filter((x) => x.in_menu))).catch(() => {})
  }, [location.pathname])
  type CmsNav = (typeof cmsNav)[number]
  type NavLinkCfg = NonNullable<typeof s>['nav_links'][number]
  const cmsLink = (p: CmsNav, top: boolean) => {
    const Icon = CMS_ICONS[p.icon] ?? FileText
    return <NavItem key={p.slug} top={top} to={`/seite/${p.slug}`} icon={<Icon className={icon} />} label={t(p.title)} />
  }
  const customLink = (l: NavLinkCfg, top: boolean) => {
    const Icon = NAV_ICONS[l.icon] ?? LinkIcon
    return (
      <a key={l.label + l.url} href={l.url} target="_blank" rel="noopener noreferrer" className={itemCls(false, top)}>
        <Icon className={icon} />
        {t(l.label)}
      </a>
    )
  }
  const cmsLinks = (top: boolean) => cmsNav.map((p) => cmsLink(p, top))
  const customLinks = (top: boolean) => (s?.nav_links ?? []).map((l) => customLink(l, top))

  const sideNav = (
    <nav className="flex flex-1 flex-col gap-1 overflow-y-auto" onClick={() => setOpen(false)}>
      <NavItem to="/" end icon={<Server className={icon} />} label={t('Meine Server')} />
      {cmsLinks(false)}
      {customLinks(false)}
      {user?.is_admin && (
        <>
          <p className="nf-eyebrow mt-6 mb-1 px-3">{t('Verwaltung')}</p>
          {adminItems(false)}
        </>
      )}
    </nav>
  )

  const userBox = (
    <div className="flex flex-col gap-2 border-t border-line pt-4">
      <div className="flex min-w-0 items-center gap-3" title={user?.username}>
        <div className="grid size-8 shrink-0 place-items-center rounded-full bg-accent/15 text-sm font-semibold uppercase text-accent">{user?.username.slice(0, 1)}</div>
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-medium">{user?.username}</p>
          <p className="truncate text-xs text-muted">{user?.is_admin ? t('Administrator') : t('Kunde')}</p>
        </div>
      </div>
      <div className="flex items-center justify-between">
      <ThemeToggle />
      <LangToggle compact />
      <NavLink to="/account" className="rounded-md p-2 text-muted hover:bg-surface-2 hover:text-fg" title={t('Mein Konto')} aria-label={t('Mein Konto')}>
        <UserCog className="size-4" />
      </NavLink>
      <button onClick={logout} className="rounded-md p-2 text-muted hover:bg-surface-2 hover:text-fg" title={t('Abmelden')} aria-label={t('Abmelden')}>
        <LogOut className="size-4" />
      </button>
      </div>
    </div>
  )

  const mobileBar = (
    <div className={cx('nf-chrome fixed inset-x-0 top-0 z-40 flex items-center justify-between border-b border-line bg-surface/90 px-4 py-3 backdrop-blur', topbar ? 'md:hidden' : 'lg:hidden')}>
      <Logo compact />
      <span className="flex items-center gap-1">
        <ThemeToggle />
        <button onClick={openSearch} className="rounded-md p-2 text-muted hover:text-fg" aria-label={t('Suchen')}>
          <SearchIcon className="size-5" />
        </button>
        <button onClick={() => setOpen(!open)} className="rounded-md p-2 text-muted hover:text-fg" aria-label={t('Menü')}>
          {open ? <X className="size-5" /> : <Menu className="size-5" />}
        </button>
      </span>
    </div>
  )

  const content = (
    <div className="mx-auto max-w-7xl">
      <DemoBanner />
      {need2fa && (
        <div className="mb-6 flex items-start gap-3 rounded-lg border border-warn/30 bg-warn/10 px-4 py-3 text-sm text-warn">
          <ShieldAlert className="mt-0.5 size-4 shrink-0" />
          <span>{t('Für Administratoren ist die Zwei-Faktor-Anmeldung Pflicht.')} <NavLink to="/account" className="underline">{t('Jetzt unter „Mein Konto“ einrichten')}</NavLink> {t('– bis dahin ist die Verwaltung gesperrt.')}</span>
        </div>
      )}
      <AnnouncementBanner />
      <Outlet />
      <BrandFooter className="mt-12 border-t border-line pt-6" />
    </div>
  )
  const mainKey = location.pathname.split('/').slice(0, 3).join('/')

  if (topbar) {
    return (
      <div className="min-h-full">
        <SearchPalette open={searching} onClose={() => setSearching(false)} admin={!!user?.is_admin} />
        <header className="nf-chrome sticky top-0 z-40 hidden border-b border-line bg-surface/90 backdrop-blur md:block">
          <div className="mx-auto flex max-w-7xl items-center gap-4 px-6 py-2.5">
            <NavLink to="/" className="shrink-0"><Logo /></NavLink>
            <TopNav
              items={[
                { key: 'home', render: (top) => <NavItem top={top} to="/" end icon={<Server className={icon} />} label={t('Meine Server')} />, active: location.pathname === '/' },
                ...cmsNav.map((p) => ({ key: `cms:${p.slug}`, render: (top: boolean) => cmsLink(p, top), active: location.pathname === `/seite/${p.slug}` })),
                ...(s?.nav_links ?? []).map((l) => ({ key: `link:${l.label}${l.url}`, render: (top: boolean) => customLink(l, top) })),
              ]}
              trailing={user?.is_admin ? <TopMenu label={t('Verwaltung')} icon={<Gauge className="size-4" />} active={location.pathname.startsWith('/admin')}>{adminItems(false)}</TopMenu> : undefined}
            />
            <button onClick={openSearch} className="flex shrink-0 items-center gap-2 rounded-md border border-line px-2.5 py-1.5 text-muted hover:border-accent/50 hover:text-fg" title={t('Suchen')} aria-label={t('Suchen')}>
              <SearchIcon className="size-4" />
              <kbd className="rounded border border-line px-1.5 font-sans text-[10px] max-lg:hidden">{/Mac|iPhone|iPad/.test(navigator.platform) ? '⌘' : t('Strg')} K</kbd>
            </button>
            <ThemeToggle />
            <LangToggle />
            <NavLink to="/account" className="flex max-w-32 items-center gap-1.5 truncate text-sm text-muted hover:text-fg" title={t('Mein Konto')}><UserCog className="size-4 shrink-0" />{user?.username}</NavLink>
            <button onClick={logout} className="rounded-md p-2 text-muted hover:bg-surface-2 hover:text-fg" title={t('Abmelden')} aria-label={t('Abmelden')}>
              <LogOut className="size-4" />
            </button>
          </div>
        </header>
        {mobileBar}
        {open && (
          <div className="fixed inset-0 z-30 flex flex-col gap-6 bg-surface p-4 pt-20 md:hidden">
            {sideNav}
            {userBox}
          </div>
        )}
        <main key={mainKey} className="min-w-0 px-4 pt-20 pb-10 sm:px-6 md:pt-8 lg:px-10">{content}</main>
      </div>
    )
  }

  return (
    <div className="flex min-h-full">
      <SearchPalette open={searching} onClose={() => setSearching(false)} admin={!!user?.is_admin} />
      <aside className="nf-chrome sticky top-0 hidden h-screen w-64 shrink-0 flex-col gap-5 border-r border-line bg-surface p-4 lg:flex">
        <div className="-mx-4 -mt-4 border-b border-line px-4 py-4" title={branding?.settings?.name}>
          <Logo nameClass="text-base" />
        </div>
        <SearchButton onClick={openSearch} />
        {sideNav}
        {userBox}
      </aside>
      {mobileBar}
      {open && (
        <div className="fixed inset-0 z-30 flex flex-col gap-6 bg-surface p-4 pt-20 lg:hidden">
          {sideNav}
          {userBox}
        </div>
      )}
      <main key={mainKey} className="min-w-0 flex-1 px-4 pt-20 pb-10 sm:px-6 lg:px-10 lg:pt-8">{content}</main>
    </div>
  )
}
