import { useCallback, useEffect, useState } from 'react'
import { useNavigate } from 'react-router'
import { AlertTriangle, Info, Stethoscope, Wrench, X } from 'lucide-react'
import { api, can, type ServerDetail, type ServerState } from '../../api'
import { Button, Card, cx } from '../../components/ui'
import type { ServerSocket } from './useServerSocket'
import { t } from '../../i18n'

type Action =
  | { kind: 'set_image'; image: string; label: string }
  | { kind: 'set_variable'; env: string; value: string; label: string }
  | { kind: 'write_file'; path: string; content: string; label: string }
  | { kind: 'reinstall'; label: string }
  | { kind: 'open'; tab: string; path?: string; label: string }
type Finding = { level: 'error' | 'warn' | 'info'; title: string; text: string; action?: Action; detail?: string }

const CRASH = /\[(?:NexoraGamePanel|NexoForge)\] (Server unerwartet beendet|Start fehlgeschlagen|Server hat sich von selbst beendet)/

/** Nach einem Absturz: Ursache verständlich erklären und – wo möglich – per Knopf beheben. */
export default function CrashHelp({ server, socket, state, reload }: { server: ServerDetail; socket: ServerSocket; state: ServerState; reload: () => void }) {
  const navigate = useNavigate()
  const [findings, setFindings] = useState<Finding[] | null>(null)
  const [hidden, setHidden] = useState(false)
  const [busy, setBusy] = useState<string | null>(null)
  const [done, setDone] = useState<string | null>(null)
  const [error, setError] = useState('')

  const analyze = useCallback((manual: boolean) => {
    api.get<{ crashed: boolean; findings: Finding[] }>(`/api/servers/${server.id}/diagnose`).then((r) => {
      if (r.crashed || manual) {
        setFindings(manual && r.findings.length === 0 ? [{ level: 'info', title: t('Alles in Ordnung'), text: t('In den letzten Konsolenzeilen gibt es keine bekannten Probleme.') }] : r.findings)
        setHidden(false)
        setDone(null)
      }
    }).catch(() => {})
  }, [server.id])

  // Beim Öffnen (Server aus) und sobald ein Absturz in der Konsole erscheint.
  useEffect(() => {
    if (state === 'offline') analyze(false)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  useEffect(() => socket.onLine((line) => { if (CRASH.test(line)) setTimeout(() => analyze(false), 500) }), [socket, analyze])
  useEffect(() => { if (state === 'starting') setFindings(null) }, [state])

  async function run(f: Finding) {
    const a = f.action
    if (!a) return
    if (a.kind === 'open') return navigate(`/server/${server.id}/${a.tab}${a.path ? `?path=${encodeURIComponent(a.path)}` : ''}`)
    setBusy(f.title)
    setError('')
    try {
      if (a.kind === 'set_image') await api.put(`/api/servers/${server.id}/image`, { image: a.image })
      if (a.kind === 'set_variable') await api.put(`/api/servers/${server.id}/variables`, { [a.env]: a.value })
      if (a.kind === 'write_file') await api.put(`/api/servers/${server.id}/files/contents?path=${encodeURIComponent(a.path)}`, a.content)
      if (a.kind === 'reinstall') await api.post(`/api/servers/${server.id}/reinstall`)
      setDone(a.kind === 'reinstall' ? t('Neuinstallation läuft – danach starten.') : t('Erledigt – jetzt den Server starten.'))
      reload()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(null)
    }
  }

  const allowed = (a?: Action) => !a || a.kind === 'open' || (a.kind === 'write_file' ? can(server, 'files') : can(server, 'settings'))

  if (!findings || hidden) {
    return state === 'offline' && can(server, 'console') ? (
      <div className="mb-3 flex justify-end">
        <button type="button" onClick={() => analyze(true)} className="flex items-center gap-1.5 text-xs text-muted hover:text-fg"><Stethoscope className="size-3.5" /> {t('Probleme analysieren')}</button>
      </div>
    ) : null
  }
  return (
    <Card className="mb-4 border-warn/30">
      <div className="flex items-start justify-between gap-3 border-b border-line px-5 py-3">
        <p className="flex items-center gap-2 font-medium"><Stethoscope className="size-4 text-warn" /> {t('Was ist passiert?')}</p>
        <button type="button" onClick={() => setHidden(true)} className="text-muted hover:text-fg" aria-label={t('Schließen')}><X className="size-4" /></button>
      </div>
      <div className="divide-y divide-line">
        {findings.map((f) => (
          <div key={f.title} className="flex flex-wrap items-start justify-between gap-3 px-5 py-3">
            <div className="flex min-w-0 gap-3">
              {f.level === 'info' ? <Info className="mt-0.5 size-4 shrink-0 text-muted" /> : <AlertTriangle className={cx('mt-0.5 size-4 shrink-0', f.level === 'error' ? 'text-bad' : 'text-warn')} />}
              <div className="min-w-0">
                <p className="font-medium">{t(f.title)}</p>
                <p className="whitespace-pre-line break-words text-sm text-muted">{t(f.text)}</p>
                {f.detail && (
                  <>
                    <p className="mt-2 text-xs font-medium text-muted">{t('Meldung aus der Konsole:')}</p>
                    <pre className="mt-1 max-h-40 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-line bg-bg px-3 py-2 font-mono text-xs leading-relaxed text-muted">{f.detail}</pre>
                  </>
                )}
              </div>
            </div>
            {f.action && allowed(f.action) && (
              <Button variant={f.action.kind === 'open' ? 'secondary' : 'primary'} icon={<Wrench className="size-4" />} loading={busy === f.title} onClick={() => run(f)}>{t(f.action.label)}</Button>
            )}
          </div>
        ))}
      </div>
      {(done || error) && <p className={cx('border-t border-line px-5 py-2 text-sm', error ? 'text-bad' : 'text-ok')}>{error || done}</p>}
    </Card>
  )
}
