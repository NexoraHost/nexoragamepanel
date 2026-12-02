import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Ban, Crown, LogOut, Plus, RefreshCw, ShieldCheck, Trash2, Users } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Input, Spinner, Switch } from '../../components/ui'
import { t } from '../../i18n'

type Entry = { name?: string; uuid?: string; ip?: string; reason?: string; created?: string }
type Overview = {
  supported: boolean
  online_mode?: boolean
  live?: { online: boolean; players?: number; max?: number; sample?: { name: string; id?: string }[]; version?: string }
  whitelist?: Entry[]
  ops?: Entry[]
  banned?: Entry[]
  banned_ips?: Entry[]
  whitelist_enabled?: boolean
}

function Head({ name }: { name: string }) {
  // Keine externen Avatar-Dienste (würden die IP der Besucher weitergeben) – Initiale reicht.
  return <span aria-hidden className="grid size-6 shrink-0 place-items-center rounded bg-surface-2 text-xs font-semibold uppercase text-muted">{name.slice(0, 1)}</span>
}

/** Eine Liste (Whitelist, OPs, Banns) mit Hinzufügen/Entfernen. */
function ListCard({ title, subtitle, icon, items, addAction, removeAction, ip, reason, act }: {
  title: string; subtitle: string; icon: React.ReactNode; items: Entry[]; addAction: string; removeAction: string; ip?: boolean; reason?: boolean
  act: (action: string, name: string, reason?: string) => Promise<boolean>
}) {
  const [name, setName] = useState('')
  const [why, setWhy] = useState('')
  const [busy, setBusy] = useState(false)
  async function add(e: FormEvent) {
    e.preventDefault()
    if (!name.trim()) return
    setBusy(true)
    if (await act(addAction, name.trim(), why.trim())) {
      setName('')
      setWhy('')
    }
    setBusy(false)
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2">{icon}{title} <span className="text-sm font-normal text-muted">({items.length})</span></span>} subtitle={subtitle} />
      <form onSubmit={add} className="flex flex-wrap gap-2 border-b border-line p-4">
        <Input value={name} onChange={(e) => setName(e.target.value)} placeholder={ip ? t('IP-Adresse') : t('Spielername')} maxLength={ip ? 45 : 16} className="min-w-0 flex-1" aria-label={ip ? t('IP-Adresse') : t('Spielername')} />
        {reason && <Input value={why} onChange={(e) => setWhy(e.target.value)} placeholder={t('Grund (optional)')} maxLength={100} className="min-w-0 flex-1" aria-label={t('Grund (optional)')} />}
        <Button type="submit" variant="secondary" icon={<Plus className="size-4" />} loading={busy}>{t('Hinzufügen')}</Button>
      </form>
      {items.length === 0 ? <p className="p-4 text-sm text-muted">{t('Niemand eingetragen.')}</p> : (
        <ul className="max-h-80 divide-y divide-line overflow-y-auto">
          {items.map((e) => {
            const key = (ip ? e.ip : e.name) ?? '?'
            return (
              <li key={key} className="flex items-center gap-3 px-4 py-2 text-sm">
                {!ip && <Head name={key} />}
                <span className="min-w-0 flex-1 truncate">{key}{e.reason && e.reason !== 'Banned by an operator.' && <span className="text-xs text-muted"> · {e.reason}</span>}</span>
                <button type="button" title={t('Entfernen')} aria-label={t('Entfernen')} className="text-muted hover:text-bad" onClick={() => act(removeAction, key)}><Trash2 className="size-4" /></button>
              </li>
            )
          })}
        </ul>
      )}
    </Card>
  )
}

export default function Players({ serverId, readOnly }: { serverId: string; readOnly: boolean }) {
  const [data, setData] = useState<Overview | null>(null)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const load = useCallback(() => api.get<Overview>(`/api/servers/${serverId}/players`).then(setData).catch((e) => setMsg({ ok: false, text: e.message })), [serverId])
  useEffect(() => {
    load()
    // Nur aktualisieren, solange der Tab sichtbar ist; beim Zurückkehren sofort neu laden.
    const timer = setInterval(() => { if (!document.hidden) load() }, 15000)
    const onShow = () => { if (!document.hidden) load() }
    document.addEventListener('visibilitychange', onShow)
    return () => { clearInterval(timer); document.removeEventListener('visibilitychange', onShow) }
  }, [load])

  async function act(action: string, name: string, reason = ''): Promise<boolean> {
    setMsg(null)
    try {
      const r = await api.post<{ applied: 'command' | 'file' }>(`/api/servers/${serverId}/players`, { action, name, reason })
      setMsg({ ok: true, text: r.applied === 'command' ? t('Erledigt – sofort wirksam.') : t('Gespeichert – wirkt beim nächsten Start.') })
      setTimeout(load, r.applied === 'command' ? 1200 : 0)
      return true
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
      return false
    }
  }

  if (!data) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  if (!data.supported) return <Alert kind="info">{t('Die Spieler-Verwaltung gibt es nur für Minecraft-Server.')}</Alert>
  const live = data.live
  const online = live?.sample ?? []

  return (
    <div className="space-y-4">
      {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
      {readOnly && <Alert kind="info">{t('Der Server ist gesperrt – Änderungen sind nicht möglich.')}</Alert>}
      {data.online_mode === false && <Alert kind="info">{t('Der Server läuft im Offline-Modus (online-mode=false): Spieler werden nur über ihren Namen erkannt.')}</Alert>}
      <Card>
        <CardHeader
          title={<span className="flex items-center gap-2"><Users className="size-4 text-accent" />{t('Gerade online')}</span>}
          subtitle={live?.online ? `${live.players ?? 0} / ${live.max ?? '?'}${live.version ? ` · ${live.version}` : ''}` : t('Server nicht erreichbar oder gestoppt')}
          actions={<Button variant="ghost" icon={<RefreshCw className="size-4" />} onClick={load} aria-label={t('Aktualisieren')} title={t('Aktualisieren')} />}
        />
        {!live?.online ? null : online.length === 0 ? (
          <p className="p-5 text-sm text-muted">{(live.players ?? 0) > 0 ? t('Der Server verrät die Namen der Spieler nicht.') : t('Niemand online.')}</p>
        ) : (
          <ul className="divide-y divide-line">
            {online.map((p) => (
              <li key={p.id ?? p.name} className="flex flex-wrap items-center gap-3 px-5 py-2.5 text-sm">
                <Head name={p.name} />
                <span className="min-w-0 flex-1 truncate font-medium">{p.name}</span>
                {!readOnly && <>
                  <Button variant="ghost" className="px-2 py-1" icon={<Crown className="size-4" />} onClick={() => act('op', p.name)}>OP</Button>
                  <Button variant="ghost" className="px-2 py-1" icon={<LogOut className="size-4" />} onClick={() => act('kick', p.name)}>{t('Kicken')}</Button>
                  <Button variant="ghost" className="px-2 py-1 text-bad" icon={<Ban className="size-4" />} onClick={() => confirm(t('{name} bannen?', { name: p.name })) && act('ban', p.name)}>{t('Bannen')}</Button>
                </>}
              </li>
            ))}
          </ul>
        )}
        {(live?.players ?? 0) > online.length && online.length > 0 && <p className="border-t border-line px-5 py-2 text-xs text-muted">{t('Der Server zeigt nur einen Teil der Spieler.')}</p>}
      </Card>
      {!readOnly && (
        <Card>
          <div className="flex items-center justify-between gap-4 p-5">
            <span>
              <span className="block text-sm font-medium">{t('Whitelist aktiv')}</span>
              <span className="block text-xs text-muted">{t('Nur eingetragene Spieler dürfen beitreten.')}</span>
            </span>
            <Switch on={!!data.whitelist_enabled} label={t('Whitelist aktiv')} onChange={(v) => act(v ? 'whitelist_on' : 'whitelist_off', '')} />
          </div>
        </Card>
      )}
      <div className="grid gap-4 lg:grid-cols-2">
        <ListCard act={act} title="Whitelist" subtitle={t('Wer beitreten darf, wenn die Whitelist aktiv ist.')} icon={<ShieldCheck className="size-4 text-accent" />} items={data.whitelist ?? []} addAction="whitelist_add" removeAction="whitelist_remove" />
        <ListCard act={act} title={t('Operatoren')} subtitle={t('Spieler mit vollen Rechten im Spiel.')} icon={<Crown className="size-4 text-warn" />} items={data.ops ?? []} addAction="op" removeAction="deop" />
        <ListCard act={act} title={t('Gebannte Spieler')} subtitle={t('Dürfen den Server nicht betreten.')} icon={<Ban className="size-4 text-bad" />} items={data.banned ?? []} addAction="ban" removeAction="pardon" reason />
        <ListCard act={act} title={t('Gebannte IP-Adressen')} subtitle={t('Sperrt alle Verbindungen von dieser Adresse.')} icon={<Ban className="size-4 text-bad" />} items={data.banned_ips ?? []} addAction="ban_ip" removeAction="pardon_ip" ip />
      </div>
    </div>
  )
}
