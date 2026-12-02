import { useEffect, useState } from 'react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Input } from '../../components/ui'
import { t } from '../../i18n'

/** Link „Paket erweitern“, den Kunden sehen, wenn ihr Server dauerhaft am RAM-Limit läuft. */
export function UpgradeLinkCard() {
  const [url, setUrl] = useState<string | null>(null)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  useEffect(() => {
    api.get<{ url: string | null }>('/api/admin/upgrade-url').then((r) => setUrl(r.url ?? '')).catch(() => setUrl(''))
  }, [])
  if (url === null) return null
  async function save() {
    setMsg(null)
    try {
      await api.put('/api/admin/upgrade-url', { url })
      setMsg({ ok: true, text: t('Gespeichert.') })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    }
  }
  return (
    <Card>
      <CardHeader title={t('Upgrade-Link')} subtitle={t('Läuft ein Server dauerhaft am RAM-Limit, sieht der Kunde unter „Statistik“ einen Hinweis mit diesem Link.')} actions={<Button variant="secondary" onClick={save}>{t('Speichern')}</Button>} />
      <div className="space-y-2 p-5">
        {msg && <Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert>}
        <Input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://shop.example.com/upgrade?server={external_id}" aria-label={t('Upgrade-Link')} />
        <p className="text-xs text-muted">{t('Platzhalter: {server_id} (Panel-ID), {external_id} (ID aus deinem Shop). Leer = Hinweis ohne Link.')}</p>
      </div>
    </Card>
  )
}
