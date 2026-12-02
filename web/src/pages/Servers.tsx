import { useEffect, useState } from 'react'
import { Link } from 'react-router'
import { Copy, Search, Server as ServerIcon } from 'lucide-react'
import { api, displayAddress, formatBytes, type ServerSummary } from '../api'
import { Alert, Card, Empty, Input, Meter, PageHeader, Spinner, StateBadge, cx } from '../components/ui'
import { GameIcon } from '../components/GameIcon'
import { useBranding, type Home } from '../branding'
import { CmsBlocks } from '../components/CmsBlocks'
import { useAuth } from '../auth'
import { t } from '../i18n'

/** Startseite: gespeicherte Bausteine (oder der Entwurf im Vorschau-Fenster der Design-Seite). */
function useHome() {
  const { homePreview } = useBranding()
  const [home, setHome] = useState<Home | null>(null)
  useEffect(() => {
    api.get<Home>('/api/home').then(setHome).catch(() => setHome(null))
  }, [])
  return homePreview ?? home
}

export function CopyAddress({ value }: { value: string }) {
  const [done, setDone] = useState(false)
  return (
    <button
      onClick={(e) => {
        e.preventDefault()
        navigator.clipboard?.writeText(value)
        setDone(true)
        setTimeout(() => setDone(false), 1200)
      }}
      className="group inline-flex items-center gap-1.5 rounded-sm bg-bg/60 px-1.5 py-0.5 font-mono text-[13px] text-muted ring-1 ring-line hover:text-fg"
      title={t('Adresse kopieren')}
    >
      {value}
      <Copy className="size-3.5 opacity-0 transition-opacity group-hover:opacity-100" />
      {done && <span className="font-sans text-xs text-ok">{t('kopiert')}</span>}
    </button>
  )
}

const STRIP: Record<string, string> = { running: 'bg-ok', starting: 'bg-warn animate-pulse', stopping: 'bg-warn animate-pulse', installing: 'bg-accent animate-pulse', offline: 'bg-line', unknown: 'bg-bad' }

export default function Servers() {
  const [servers, setServers] = useState<ServerSummary[] | null>(null)
  const [error, setError] = useState('')
  const [q, setQ] = useState('')
  const { branding } = useBranding()
  const welcome = branding?.settings
  const home = useHome()
  const { user } = useAuth()
  const showList = !home || home.server_list || !!user?.is_admin
  const listView = home?.server_view === 'list'

  useEffect(() => {
    let alive = true
    const load = () =>
      api
        .get<ServerSummary[]>('/api/servers')
        .then((s) => alive && setServers(s))
        .catch((e) => alive && setError(e.message))
    load()
    // Nur aktualisieren, solange der Tab sichtbar ist; beim Zurückkehren sofort.
    const timer = setInterval(() => !document.hidden && load(), 8000)
    const onVisible = () => !document.hidden && load()
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      alive = false
      clearInterval(timer)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [])

  // Filter erst ab einigen Servern einblenden; alle Wörter müssen passen (Name, Spiel, Adresse, Status).
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const shown = (servers ?? []).filter((s) => {
    const addr = s.address ? displayAddress(...(s.address.split(':') as [string, string]), s.node_public_ip) : ''
    const hay = `${s.name} ${s.template ?? ''} ${addr} ${s.state} ${s.suspended ? `gesperrt suspended ${t('gesperrt')}` : ''}`.toLowerCase()
    return words.every((w) => hay.includes(w))
  })

  return (
    <>
      {(welcome?.welcome_title || welcome?.welcome_text || branding?.welcome_url) && (
        <Card className="mb-6 overflow-hidden">
          {branding?.welcome_url && <img src={branding.welcome_url} alt="" className="max-h-56 w-full object-cover" />}
          {(welcome?.welcome_title || welcome?.welcome_text) && (
            <div className="p-5">
              {welcome?.welcome_title && <h2 className="text-lg font-semibold">{welcome.welcome_title}</h2>}
              {welcome?.welcome_text && <p className="mt-1 whitespace-pre-line text-sm text-muted">{welcome.welcome_text}</p>}
            </div>
          )}
        </Card>
      )}
      {home && home.blocks_top.length > 0 && <div className="mb-8"><CmsBlocks blocks={home.blocks_top} /></div>}
      {showList && <>
      <PageHeader title={home?.title || t('Meine Server')} subtitle={servers ? (servers.length === 1 ? t('1 Server') : t('{n} Server', { n: servers.length })) : undefined} />
      {servers && servers.length > 4 && (
        <div className="relative mb-4 max-w-sm">
          <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('Server filtern: Name, Spiel, Adresse …')} className="pl-9" aria-label={t('Server filtern')} />
        </div>
      )}
      {error && <Alert>{error}</Alert>}
      {!servers ? (
        <Spinner />
      ) : servers.length === 0 ? (
        <Card>
          <Empty icon={<ServerIcon className="size-6" />} title={t('Noch keine Server')} text={t('Sobald ein Server für dich angelegt wurde, erscheint er hier.')} />
        </Card>
      ) : shown.length === 0 ? (
        <Card><Empty icon={<Search className="size-6" />} title={t('Keine Treffer')} text={t('Kein Server passt zu „{q}“.', { q })} /></Card>
      ) : (
        <div className={listView ? 'nf-card overflow-hidden rounded-xl border border-line bg-surface' : 'grid gap-4 sm:grid-cols-2 xl:grid-cols-3'}>
          {listView && (
            <div className="hidden gap-x-5 border-b border-line px-5 py-2.5 text-xs font-medium text-muted md:grid md:grid-cols-[minmax(0,2.2fr)_minmax(0,1.3fr)_120px_minmax(0,1.2fr)]">
              <span>{t('Name')}</span><span>{t('Adresse')}</span><span>{t('Status')}</span><span>{t('Auslastung')}</span>
            </div>
          )}
          {shown.map((s) => {
            const [ip, port] = (s.address ?? ':').split(':')
            const mem = s.stats?.memory_bytes ?? 0
            const memMax = s.limits.memory_mb * 1024 * 1024
            const cpuMax = s.limits.cpu_percent || 100
            if (listView)
              return (
                <Link key={s.id} to={`/server/${s.id}`} className="group grid items-center gap-x-5 gap-y-2 border-b border-line px-5 py-3.5 transition-colors last:border-b-0 hover:bg-surface-2/50 md:grid-cols-[minmax(0,2.2fr)_minmax(0,1.3fr)_120px_minmax(0,1.2fr)]">
                  <span className="flex min-w-0 items-center gap-3">
                    <GameIcon icon={s.template_icon} />
                    <span className="min-w-0">
                      <span className="block truncate font-semibold group-hover:text-accent">{s.name}</span>
                      <span className="block truncate text-sm text-muted">{s.template ?? t('Gameserver')}{s.shared && <span className="text-accent"> · {t('geteilt')}</span>}</span>
                    </span>
                  </span>
                  <span className="min-w-0">{s.address && <CopyAddress value={displayAddress(ip, port, s.node_public_ip)} />}</span>
                  <span><StateBadge state={s.state} suspended={s.suspended} sleeping={s.sleeping} /></span>
                  <span className="flex flex-col gap-1.5">
                    <span className="flex justify-between text-xs text-muted"><span>RAM</span><span className="tabular-nums">{formatBytes(mem)} / {formatBytes(memMax)}</span></span>
                    <span className="h-1 overflow-hidden rounded-full bg-surface-2"><span className={cx('block h-1 rounded-full', memMax && mem / memMax > 0.9 ? 'bg-bad' : 'bg-accent')} style={{ width: `${memMax ? Math.min(100, (mem / memMax) * 100) : 0}%` }} /></span>
                  </span>
                </Link>
              )
            return (
              <Link key={s.id} to={`/server/${s.id}`} className="group">
                <Card className="nf-lift relative h-full overflow-hidden p-5 pl-6 transition-colors group-hover:border-accent/50">
                  {/* Status-Leiste links: sofort sehen, welcher Server läuft. */}
                  <span className={cx('absolute inset-y-0 left-0 w-1', s.suspended ? 'bg-bad' : STRIP[s.state] ?? 'bg-line')} />
                  <div className="mb-4 flex items-start justify-between gap-3">
                    <div className="flex min-w-0 items-center gap-3">
                      <GameIcon icon={s.template_icon} />
                      <div className="min-w-0">
                        <h3 className="truncate font-semibold group-hover:text-accent">{s.name}</h3>
                        <p className="truncate text-sm text-muted">{s.template ?? t('Gameserver')}{s.shared && <span className="text-accent" title={t('Du wurdest auf diesen Server eingeladen')}> · {t('geteilt')}</span>}{s.parent_id && <span title={t('Unterserver eines aufgeteilten Servers')}> · {t('Teil von {name}', { name: servers?.find((p) => p.id === s.parent_id)?.name ?? '…' })}</span>}</p>
                      </div>
                    </div>
                    <StateBadge state={s.state} suspended={s.suspended} sleeping={s.sleeping} />
                  </div>
                  {s.address && <CopyAddress value={displayAddress(ip, port, s.node_public_ip)} />}
                  <div className="mt-4 space-y-3">
                    <Meter label="RAM" value={mem} max={memMax} detail={`${formatBytes(mem)} / ${formatBytes(memMax)}`} />
                    <Meter label="CPU" value={s.stats?.cpu_percent ?? 0} max={cpuMax} detail={`${(s.stats?.cpu_percent ?? 0).toFixed(0)} % / ${s.limits.cpu_percent || '∞'} %`} />
                  </div>
                </Card>
              </Link>
            )
          })}
        </div>
      )}
      </>}
      {home && home.blocks_bottom.length > 0 && <div className="mt-10"><CmsBlocks blocks={home.blocks_bottom} /></div>}
    </>
  )
}
