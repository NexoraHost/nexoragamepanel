import { lazy, Suspense, useCallback, useEffect, useState, type ReactNode } from 'react'
import { Navigate, NavLink, useParams } from 'react-router'
import { CloudUpload, Download, FileLock2, Mail, Palette, Plug, Server } from 'lucide-react'
import { api } from '../../api'
import { PageHeader, Spinner, cx } from '../../components/ui'
import { t } from '../../i18n'
import { CpuClassSettings, PlacementSettings, PortSettings, type Placement } from './Nodes'
import { AddonSources, MailCard, Retention, TwoFactorPolicy } from './Security'
import { UpgradeLinkCard } from './UpgradeLink'
import { TrashSettings } from './Trash'
import { CpuLimitSettings } from './CpuLimit'
import { SteamAccountSettings } from './SteamAccount'
import type { CpuClass, CpuSettings } from './cpu'

const Design = lazy(() => import('./Design'))
const BackupStorage = lazy(() => import('./BackupStorage'))
const Api = lazy(() => import('./Api'))
const Updates = lazy(() => import('./Updates'))

type Section = { key: string; label: string; icon: ReactNode; hint: string }

const icon = 'size-4 shrink-0'
const GROUPS: { title: string; items: Section[] }[] = [
  {
    title: t('Erscheinungsbild'),
    items: [{ key: 'design', label: t('Design'), icon: <Palette className={icon} />, hint: t('Logo, Farben, Login-Seite, Menü') }],
  },
  {
    title: t('Betrieb'),
    items: [
      { key: 'servers', label: t('Server & Nodes'), icon: <Server className={icon} />, hint: t('Platzierung, CPU-Klassen, Ports, Plugins, Papierkorb') },
      { key: 'backups', label: t('Backups & Speicher'), icon: <CloudUpload className={icon} />, hint: t('Externer Speicher, Sicherung der Panel-Datenbank') },
    ],
  },
  {
    title: t('Kommunikation'),
    items: [
      { key: 'mail', label: t('E-Mail'), icon: <Mail className={icon} />, hint: t('Versand für Benachrichtigungen und Passwort-Links') },
      { key: 'api', label: t('API & Webseite'), icon: <Plug className={icon} />, hint: t('Shop-Anbindung, Webhooks, Upgrade-Link') },
    ],
  },
  {
    title: t('Sicherheit'),
    items: [{ key: 'security', label: t('Sicherheit & Datenschutz'), icon: <FileLock2 className={icon} />, hint: t('Zwei-Faktor-Pflicht, Aufbewahrungsfristen') }],
  },
  {
    title: t('System'),
    items: [
      { key: 'updates', label: t('Updates'), icon: <Download className={icon} />, hint: t('Panel und Nodes aktualisieren') },
    ],
  },
]
const ALL = GROUPS.flatMap((g) => g.items)

/** Kleine Überschrift für Seiten, die nur aus Karten bestehen. */
function Head({ section }: { section: Section }) {
  return <PageHeader title={section.label} subtitle={section.hint} />
}

function ServersSection({ section }: { section: Section }) {
  const [placement, setPlacement] = useState<Placement | null>(null)
  const [cpu, setCpu] = useState<{ settings: CpuSettings; nodes_per_class: Record<CpuClass, number> } | null>(null)
  const [trashDays, setTrashDays] = useState<number | null>(null)
  const load = useCallback(() => {
    api.get<Placement>('/api/admin/settings/placement').then(setPlacement).catch(() => {})
    api.get<{ settings: CpuSettings; nodes_per_class: Record<CpuClass, number> }>('/api/admin/settings/cpu').then(setCpu).catch(() => {})
    api.get<{ days: number }>('/api/admin/trash/settings').then((r) => setTrashDays(r.days)).catch(() => {})
  }, [])
  useEffect(load, [load])
  return (
    <>
      <Head section={section} />
      <div className="space-y-4">
        {placement ? <PlacementSettings key={JSON.stringify(placement)} cfg={placement} onSaved={load} /> : <Spinner />}
        {cpu && <CpuClassSettings key={JSON.stringify(cpu.settings)} cfg={cpu.settings} counts={cpu.nodes_per_class} onSaved={load} />}
        <CpuLimitSettings />
        <PortSettings />
        <SteamAccountSettings />
        <AddonSources />
        {trashDays !== null && <TrashSettings days={trashDays} onSaved={load} />}
      </div>
    </>
  )
}

function Content({ section }: { section: Section }) {
  switch (section.key) {
    case 'design':
      return <Design />
    case 'servers':
      return <ServersSection section={section} />
    case 'backups':
      return <BackupStorage />
    case 'mail':
      return (
        <>
          <Head section={section} />
          <MailCard />
        </>
      )
    case 'api':
      return (
        <>
          <Api />
          <div className="mt-6"><UpgradeLinkCard /></div>
        </>
      )
    case 'security':
      return (
        <>
          <Head section={section} />
          <div className="space-y-4">
            <TwoFactorPolicy />
            <Retention />
          </div>
        </>
      )
    case 'updates':
      return <Updates />
    default:
      return null
  }
}

export default function Settings() {
  const { section } = useParams()
  const [updateAvailable, setUpdateAvailable] = useState(false)
  useEffect(() => {
    api.get<{ update_available: boolean }>('/api/admin/update').then((u) => setUpdateAvailable(u.update_available)).catch(() => {})
  }, [])
  const current = ALL.find((s) => s.key === section)
  if (!current) return <Navigate to="/admin/settings/design" replace />
  return (
    <div className="grid gap-6 lg:grid-cols-[220px_minmax(0,1fr)]">
      <aside className="min-w-0 lg:sticky lg:top-8 lg:self-start">
        <p className="mb-3 text-lg font-semibold tracking-tight">{t('Einstellungen')}</p>
        {/* Schmal: waagerecht scrollbar; breit: gruppiert untereinander. */}
        <nav className="-mx-1 flex gap-1 overflow-x-auto pb-2 lg:mx-0 lg:flex-col lg:gap-0 lg:overflow-visible lg:pb-0">
          {GROUPS.map((g) => (
            <div key={g.title} className="contents lg:mb-4 lg:block">
              <p className="hidden px-3 pb-1 text-[11px] font-medium uppercase tracking-wider text-muted/70 lg:block">{g.title}</p>
              {g.items.map((s) => (
                <NavLink
                  key={s.key}
                  to={`/admin/settings/${s.key}`}
                  className={({ isActive }) => cx('flex shrink-0 items-center gap-2 whitespace-nowrap rounded-lg px-3 py-2 text-sm transition-colors', isActive ? 'bg-accent/10 font-medium text-accent' : 'text-muted hover:bg-surface-2 hover:text-fg')}
                >
                  {s.icon}
                  {s.label}
                  {s.key === 'updates' && updateAvailable && <span className="ml-auto size-2 rounded-full bg-warn" title={t('Update verfügbar')} />}
                </NavLink>
              ))}
            </div>
          ))}
        </nav>
      </aside>
      <section className="min-w-0">
        <Suspense fallback={<Spinner />}>
          <Content key={current.key} section={current} />
        </Suspense>
      </section>
    </div>
  )
}
