import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { Keyboard, Maximize2, MonitorPlay, RefreshCw } from 'lucide-react'
import RFB from '@novnc/novnc/lib/rfb.js'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Input } from '../../components/ui'
import { t } from '../../i18n'

type Info = { ready: boolean; reason?: string | null; password: string }
type Status = 'wait' | 'connecting' | 'connected' | 'closed'

/** Zeichen → X11-Keysym (Latin-1 direkt, sonst Unicode-Keysym). */
function keysym(ch: string): number {
  const c = ch.codePointAt(0) ?? 0
  if (ch === '\n') return 0xff0d
  if (ch === '\t') return 0xff09
  if ((c >= 0x20 && c <= 0x7e) || (c >= 0xa0 && c <= 0xff)) return c
  return 0x01000000 + c
}

/** Grafische Oberfläche des Servers (z. B. Installer mit Produktschlüssel) direkt im Browser. */
export default function Desktop({ serverId, running }: { serverId: string; running: boolean }) {
  const screen = useRef<HTMLDivElement>(null)
  const rfb = useRef<RFB | null>(null)
  const [info, setInfo] = useState<Info | null>(null)
  const [error, setError] = useState('')
  const [status, setStatus] = useState<Status>('wait')
  const [text, setText] = useState('')
  const [attempt, setAttempt] = useState(0)

  const load = useCallback(() => {
    api.get<Info>(`/api/servers/${serverId}/desktop`).then((i) => { setInfo(i); setError('') }, (e: Error) => setError(e.message))
  }, [serverId])

  // Solange der Bildschirm noch nicht bereit ist (Server startet): regelmäßig nachfragen.
  useEffect(() => {
    load()
    if (status === 'connected') return
    const timer = window.setInterval(load, 4000)
    return () => window.clearInterval(timer)
  }, [load, status, running])

  const ready = !!info?.ready && running
  useEffect(() => {
    if (!ready || !screen.current || !info) return
    const url = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/servers/${serverId}/desktop/ws`
    setStatus('connecting')
    let conn: RFB
    try {
      conn = new RFB(screen.current, url, { credentials: { password: info.password }, shared: true })
    } catch (e) {
      setError(String(e))
      return
    }
    conn.scaleViewport = true
    conn.resizeSession = false
    conn.background = '#000'
    conn.addEventListener('connect', () => { setStatus('connected'); conn.focus() })
    conn.addEventListener('disconnect', () => setStatus('closed'))
    conn.addEventListener('credentialsrequired', () => conn.sendCredentials({ password: info.password }))
    rfb.current = conn
    return () => {
      rfb.current = null
      try { conn.disconnect() } catch { /* schon getrennt */ }
    }
    // Passwort ändert sich nicht – nur bei Bereitschaft/Neuversuch neu verbinden.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready, serverId, attempt])

  const typeText = (e: FormEvent) => {
    e.preventDefault()
    const conn = rfb.current
    if (!conn || !text) return
    for (const ch of text) conn.sendKey(keysym(ch), null)
    setText('')
    conn.focus()
  }

  return (
    <Card>
      <CardHeader
        title={<span className="inline-flex items-center gap-2"><MonitorPlay className="size-4" /> {t('Bildschirm')}</span>}
        subtitle={t('Die grafische Oberfläche des Servers – z. B. um den Produktschlüssel im Installer einzutragen. Maus und Tastatur funktionieren wie am PC.')}
        actions={
          <div className="flex gap-2">
            <Button variant="secondary" icon={<RefreshCw className="size-4" />} onClick={() => { setAttempt((a) => a + 1); load() }}>{t('Neu verbinden')}</Button>
            <Button variant="secondary" icon={<Maximize2 className="size-4" />} disabled={status !== 'connected'} onClick={() => screen.current?.requestFullscreen?.()}>{t('Vollbild')}</Button>
          </div>
        }
      />
      <div className="space-y-3 p-4">
        {error && <Alert>{error}</Alert>}
        {!running && <Alert kind="info">{t('Starte den Server – dann erscheint hier sein Bildschirm.')}</Alert>}
        {running && info && !info.ready && <Alert kind="info">{t('Bildschirm wird vorbereitet …')}{info.reason ? ` (${t(info.reason)})` : ''}</Alert>}
        {status === 'closed' && ready && <Alert kind="info">{t('Verbindung getrennt.')} <button className="underline" onClick={() => setAttempt((a) => a + 1)}>{t('Neu verbinden')}</button></Alert>}
        <div ref={screen} className="h-[70vh] min-h-80 w-full overflow-hidden rounded-md border border-line bg-black" />
        <form onSubmit={typeText} className="flex gap-2">
          <Input value={text} onChange={(e) => setText(e.target.value)} placeholder={t('Text eintippen, z. B. Produktschlüssel einfügen')} maxLength={500} autoComplete="off" className="font-mono" disabled={status !== 'connected'} />
          <Button type="submit" variant="secondary" icon={<Keyboard className="size-4" />} disabled={status !== 'connected' || !text}>{t('Eintippen')}</Button>
        </form>
        <p className="text-xs text-muted">{t('Tipp: Erst ins Eingabefeld auf dem Bildschirm klicken, dann „Eintippen“ – der Text wird Zeichen für Zeichen getippt.')}</p>
      </div>
    </Card>
  )
}
