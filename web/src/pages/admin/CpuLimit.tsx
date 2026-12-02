import { useCallback, useEffect, useState } from 'react'
import { Gauge } from 'lucide-react'
import { SettingRow } from './Nodes'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Input, Switch } from '../../components/ui'
import { t } from '../../i18n'

type Limit = { allow_unlimited: boolean; default_percent: number }

/** „CPU 0 = unbegrenzt“ sperren oder bewusst erlauben. */
export function CpuLimitSettings() {
  const [data, setData] = useState<{ settings: Limit; unlimited_servers: number } | null>(null)
  const [f, setF] = useState<Limit | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const load = useCallback(() => {
    api.get<{ settings: Limit; unlimited_servers: number }>('/api/admin/settings/cpu-limit').then((d) => { setData(d); setF(d.settings) }).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [])
  useEffect(load, [load])
  if (!data || !f) return msg ? <Alert>{msg.text}</Alert> : null
  const changed = JSON.stringify(f) !== JSON.stringify(data.settings)
  async function save() {
    setBusy(true)
    setMsg(null)
    try {
      await api.put('/api/admin/settings/cpu-limit', f)
      setMsg({ kind: 'ok', text: t('Gespeichert') })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Gauge className="size-4 text-accent" />{t('CPU-Limit')}</span>} subtitle={t('Ein Server mit CPU 0 hat kein Limit und kann den ganzen Node auslasten.')} />
      <SettingRow title={t('Unbegrenzte CPU erlauben')} hint={t('Aus: Panel, Shop und API lehnen CPU 0 ab – jeder Server braucht ein Limit (100 = 1 Kern).')}>
        <Switch on={f.allow_unlimited} onChange={(v) => setF({ ...f, allow_unlimited: v })} label={t('Unbegrenzte CPU erlauben')} />
      </SettingRow>
      <SettingRow title={t('CPU für übernommene Server ohne Limit')} hint={t('Gilt beim Umzug aus Pterodactyl, wenn dort kein CPU-Limit gesetzt war (nur solange unbegrenzt aus ist).')}>
        <Input type="number" min={10} max={100000} value={f.default_percent} onChange={(e) => setF({ ...f, default_percent: Number(e.target.value) })} className="!w-28 text-right" disabled={f.allow_unlimited} />
        <span className="text-sm text-muted">%</span>
      </SettingRow>
      {data.unlimited_servers > 0 && (
        <div className="border-t border-line px-5 py-3 text-sm text-warn">
          {t('{n} Server laufen aktuell ohne CPU-Limit – unter Server → Bearbeiten ein Limit setzen.', { n: data.unlimited_servers })}
        </div>
      )}
      {(changed || msg) && (
        <div className="flex items-center gap-3 border-t border-line px-5 py-3">
          {changed && <Button loading={busy} onClick={save}>{t('Speichern')}</Button>}
          {msg && <span className={msg.kind === 'ok' ? 'text-sm text-ok' : 'text-sm text-bad'}>{msg.text}</span>}
        </div>
      )}
    </Card>
  )
}
