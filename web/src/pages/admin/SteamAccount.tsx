import { useCallback, useEffect, useState } from 'react'
import { KeyRound } from 'lucide-react'
import { SettingRow } from './Nodes'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Input } from '../../components/ui'
import { t } from '../../i18n'

type Steam = { user: string; password_set: boolean }

/** Steam-Konto des Hosters für Spiele, die nicht anonym, aber mit einem kostenlosen Konto laden (z. B. Arma 3). */
export function SteamAccountSettings() {
  const [data, setData] = useState<Steam | null>(null)
  const [user, setUser] = useState('')
  const [password, setPassword] = useState('')
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const load = useCallback(() => {
    api.get<Steam>('/api/admin/settings/steam').then((d) => { setData(d); setUser(d.user); setPassword('') }).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [])
  useEffect(load, [load])
  if (!data) return msg ? <Alert>{msg.text}</Alert> : null
  const changed = user.trim() !== data.user || password !== ''
  async function save(remove = false) {
    setBusy(true)
    setMsg(null)
    try {
      await api.put('/api/admin/settings/steam', remove ? { user: '' } : { user: user.trim(), password: password || undefined })
      setMsg({ kind: 'ok', text: remove ? t('Entfernt') : t('Gespeichert') })
      load()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card>
      <CardHeader
        title={<span className="flex items-center gap-2"><KeyRound className="size-4 text-accent" />{t('Steam-Konto für Downloads')}</span>}
        subtitle={t('Manche Spiele (z. B. Arma 3) lassen sich nicht anonym laden, ein kostenloses Steam-Konto ohne Käufe reicht aber. Ist hier eins hinterlegt, müssen deine Kunden nichts eintragen.')}
      />
      <SettingRow title={t('Steam-Benutzername')} hint={t('Am besten ein eigenes Zweitkonto nur dafür, ohne Käufe und mit abgeschaltetem Steam Guard.')}>
        <Input value={user} autoComplete="off" spellCheck={false} onChange={(e) => setUser(e.target.value)} className="!w-56" />
      </SettingRow>
      <SettingRow title={t('Passwort')} hint={t('Wird verschlüsselt gespeichert und nie wieder angezeigt. Der Node nutzt es nur zum Installieren, nie im laufenden Gameserver.')}>
        <Input type="password" value={password} autoComplete="new-password" placeholder={data.password_set ? t('Hinterlegt – zum Ändern neu eingeben') : ''} onChange={(e) => setPassword(e.target.value)} className="!w-56" />
      </SettingRow>
      {(changed || msg || data.user) && (
        <div className="flex items-center gap-3 border-t border-line px-5 py-3">
          {changed && <Button loading={busy} onClick={() => save()}>{t('Speichern')}</Button>}
          {!changed && data.user && <Button variant="ghost" loading={busy} onClick={() => save(true)}>{t('Konto entfernen')}</Button>}
          {msg && <span className={msg.kind === 'ok' ? 'text-sm text-ok' : 'text-sm text-bad'}>{msg.text}</span>}
        </div>
      )}
    </Card>
  )
}
