import { useEffect, useState } from 'react'
import { Eye, Server, ShieldCheck } from 'lucide-react'
import { api } from '../api'
import { useAuth } from '../auth'
import { Button } from './ui'
import { t } from '../i18n'

type DemoInfo = { enabled: boolean; link?: string | null }
let cached: Promise<DemoInfo> | null = null

/** Läuft das Panel als öffentliche Demo? (einmal je Seitenaufruf gefragt) */
export function useDemo(): DemoInfo | null {
  const [info, setInfo] = useState<DemoInfo | null>(null)
  useEffect(() => {
    cached ??= api.get<DemoInfo>('/api/demo').catch(() => ({ enabled: false }))
    cached.then(setInfo)
  }, [])
  return info
}

/** Anmeldeseite: mit einem Klick als Demo-Hoster oder Demo-Kunde hinein. */
export function DemoLogin({ onError }: { onError: (msg: string) => void }) {
  const demo = useDemo()
  const { refresh } = useAuth()
  const [busy, setBusy] = useState<string | null>(null)
  if (!demo?.enabled) return null
  async function enter(role: 'admin' | 'customer') {
    setBusy(role)
    onError('')
    try {
      await api.post('/api/auth/demo', { role })
      await refresh()
    } catch (e) {
      onError((e as Error).message)
    } finally {
      setBusy(null)
    }
  }
  return (
    <div className="space-y-2 border-t border-line pt-4">
      <p className="flex items-center gap-1.5 text-sm font-medium"><Eye className="size-4 text-accent" /> {t('Demo ansehen – ohne Anmeldung')}</p>
      <div className="grid grid-cols-2 gap-2">
        <Button type="button" variant="secondary" loading={busy === 'admin'} icon={<ShieldCheck className="size-4" />} onClick={() => enter('admin')}>{t('Als Hoster')}</Button>
        <Button type="button" variant="secondary" loading={busy === 'customer'} icon={<Server className="size-4" />} onClick={() => enter('customer')}>{t('Als Kunde')}</Button>
      </div>
    </div>
  )
}

/** Hinweisband oben im Panel während der Demo. */
export function DemoBanner() {
  const demo = useDemo()
  if (!demo?.enabled) return null
  return (
    <div className="mb-6 flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg border border-accent/30 bg-accent/10 px-4 py-3 text-sm">
      <Eye className="size-4 shrink-0 text-accent" />
      <span className="flex-1">{t('Das ist eine Demo: Sieh dir alles in Ruhe an – Änderungen sind abgeschaltet, Server lassen sich starten und stoppen.')}</span>
      {demo.link && <a href={demo.link} target="_blank" rel="noreferrer" className="font-medium text-accent hover:underline">{t('Jetzt buchen oder testen')} →</a>}
    </div>
  )
}
