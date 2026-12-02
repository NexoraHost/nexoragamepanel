import { useCallback, useEffect, useRef, useState } from 'react'
import { CheckCircle2, Download, HardDrive, RefreshCw, ScrollText } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Modal, PageHeader, Spinner, Table } from '../../components/ui'
import { t } from '../../i18n'

type PanelUpdate = { current: string; latest: string | null; update_available: boolean; supported: boolean; running: boolean; last_success: boolean | null; log: string | null }
type Node = { id: string; name: string; online: boolean; system: { version?: string; self_update?: boolean } | null }
type NodeUpdate = { version: string; running: boolean; last_success: boolean | null; log: string | null }

/** „0.1.10“ > „0.1.9“ (numerisch, Zusätze wie „-rc1“ ignoriert). */
function newer(a: string, b: string) {
  const p = (v: string) => v.split(/[-+]/)[0].split('.').map((x) => Number(x) || 0)
  const [x, y] = [p(a), p(b)]
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0)
  return false
}

function LogModal({ title, log, onClose }: { title: string; log: string | null; onClose: () => void }) {
  return (
    <Modal open onClose={onClose} title={title} wide>
      <pre className="max-h-[60vh] overflow-auto whitespace-pre-wrap rounded-lg bg-bg p-4 font-mono text-xs leading-relaxed text-muted">{log?.trim() || t('Noch kein Protokoll vorhanden.')}</pre>
    </Modal>
  )
}

export default function Updates() {
  const [panel, setPanel] = useState<PanelUpdate | null>(null)
  const [nodes, setNodes] = useState<Node[] | null>(null)
  const [error, setError] = useState('')
  const [done, setDone] = useState('')
  const [checking, setChecking] = useState(false)
  const [busyNodes, setBusyNodes] = useState<Set<string>>(new Set())
  const [panelBusy, setPanelBusy] = useState(false)
  const [log, setLog] = useState<{ title: string; text: string | null } | null>(null)
  const startVersion = useRef<string | null>(null)

  const loadPanel = useCallback((refresh = false) => api.get<PanelUpdate>(`/api/admin/update${refresh ? '?refresh=1' : ''}`).then(setPanel), [])
  const loadNodes = useCallback(() => api.get<Node[]>('/api/admin/nodes').then(setNodes), [])
  useEffect(() => {
    loadPanel().catch((e) => setError(e.message))
    loadNodes().catch(() => setNodes([]))
  }, [loadPanel, loadNodes])

  // Panel-Update läuft: Panel startet dabei neu – bis die neue Version antwortet, weiter fragen.
  const panelRunning = panelBusy || !!panel?.running
  useEffect(() => {
    if (!panelRunning) return
    const timer = setInterval(async () => {
      const health = await fetch('/api/health').then((r) => (r.ok ? r.json() : null)).catch(() => null)
      if (!health) return // Panel startet gerade neu
      const p = await api.get<PanelUpdate>('/api/admin/update').catch(() => null)
      if (!p) return
      setPanel(p)
      if (startVersion.current && health.version !== startVersion.current && !p.running) {
        setPanelBusy(false)
        setDone(t('Panel auf Version {v} aktualisiert. Seite neu laden, um die neue Oberfläche zu sehen.', { v: health.version }))
        loadNodes().catch(() => {})
      } else if (!p.running && p.last_success === false) {
        setPanelBusy(false)
        setError(t('Das Update ist fehlgeschlagen – Details im Protokoll.'))
      }
    }, 3000)
    return () => clearInterval(timer)
  }, [panelRunning, loadNodes])

  // Node-Updates: Versionen beobachten, bis alle gestarteten fertig sind.
  useEffect(() => {
    if (busyNodes.size === 0) return
    const timer = setInterval(async () => {
      const list = await api.get<Node[]>('/api/admin/nodes').catch(() => null)
      if (!list) return
      setNodes(list)
      const latest = panel?.latest
      const still = new Set<string>()
      await Promise.all(
        [...busyNodes].map(async (id) => {
          const n = list.find((x) => x.id === id)
          if (latest && n?.system?.version && !newer(latest, n.system.version)) return
          const st = await api.get<NodeUpdate>(`/api/admin/nodes/${id}/update`).catch(() => null)
          if (st && !st.running && st.last_success === false) {
            setError(t('Update von Node „{name}“ fehlgeschlagen – Details im Protokoll.', { name: n?.name ?? id }))
            return
          }
          still.add(id)
        }),
      )
      setBusyNodes(still)
    }, 4000)
    return () => clearInterval(timer)
  }, [busyNodes, panel?.latest])

  async function check() {
    setChecking(true)
    setError('')
    await loadPanel(true).catch((e) => setError(e.message))
    await loadNodes().catch(() => {})
    setChecking(false)
  }

  async function updatePanel() {
    if (!panel || !confirm(t('Panel jetzt auf Version {v} aktualisieren?', { v: panel.latest }) + '\n\n' + t('Das Panel ist dabei ca. 10–30 Sekunden nicht erreichbar. Laufende Gameserver laufen weiter.'))) return
    setError('')
    setDone('')
    startVersion.current = panel.current
    try {
      await api.post('/api/admin/update')
      setPanelBusy(true)
    } catch (e) {
      setError((e as Error).message)
    }
  }

  async function updateNode(n: Node) {
    setError('')
    try {
      await api.post(`/api/admin/nodes/${n.id}/update`)
      setBusyNodes((s) => new Set(s).add(n.id))
    } catch (e) {
      setError(`${n.name}: ${(e as Error).message}`)
    }
  }

  async function showNodeLog(n: Node) {
    const st = await api.get<NodeUpdate>(`/api/admin/nodes/${n.id}/update`).catch((e) => ({ log: (e as Error).message }) as NodeUpdate)
    setLog({ title: t('Update-Protokoll: {name}', { name: n.name }), text: st.log })
  }

  if (!panel) return error ? <Alert>{error}</Alert> : <Spinner />
  const latest = panel.latest
  const outdated = (nodes ?? []).filter((n) => n.online && n.system?.version && n.system.self_update && latest && newer(latest, n.system.version) && !busyNodes.has(n.id))

  return (
    <>
      <PageHeader
        title={t('Updates')}
        subtitle={latest ? t('Neueste Version: {v}', { v: latest }) : t('Neueste Version gerade nicht abrufbar')}
        actions={<Button variant="secondary" icon={<RefreshCw className="size-4" />} loading={checking} onClick={check}>{t('Nach Updates suchen')}</Button>}
      />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}
      {done && (
        <div className="mb-4">
          <Alert kind="ok">
            {done} <button className="ml-1 underline" onClick={() => location.reload()}>{t('Jetzt neu laden')}</button>
          </Alert>
        </div>
      )}

      <Card className="mb-6">
        <CardHeader
          title={t('Panel')}
          subtitle={t('Installiert: Version {v}', { v: panel.current })}
          actions={
            <>
              {panel.log && <Button variant="ghost" icon={<ScrollText className="size-4" />} onClick={() => setLog({ title: t('Update-Protokoll: {name}', { name: t('Panel') }), text: panel.log })}>{t('Protokoll')}</Button>}
              {panel.update_available && panel.supported && (
                <Button icon={<Download className="size-4" />} loading={panelRunning} onClick={updatePanel}>
                  {panelRunning ? t('Wird aktualisiert …') : t('Auf {v} aktualisieren', { v: latest })}
                </Button>
              )}
            </>
          }
        />
        <div className="p-5 text-sm">
          {panelRunning ? (
            <p className="text-muted">{t('Update läuft – das neue Release wird geladen, die Signatur geprüft und das Panel neu gestartet. Diese Seite aktualisiert sich von selbst.')}</p>
          ) : panel.update_available ? (
            panel.supported ? (
              <p className="text-muted">{t('Version {v} ist verfügbar.', { v: latest })} {t('Das Update wird nur nach geprüfter Signatur installiert; Gameserver laufen währenddessen weiter. Steht der Node auf demselben Server, wird er gleich mit aktualisiert.')}</p>
            ) : (
              <Alert kind="info">{t('Version {v} ist verfügbar.', { v: latest })} {t('Dieses Panel wurde nicht mit dem Installer eingerichtet – bitte einmal den Update-Befehl aus der Anleitung auf dem Server ausführen. Danach geht es künftig per Knopfdruck.')} <a className="underline" href="https://github.com/nexorahost/nexoragamepanel" target="_blank" rel="noreferrer noopener">{t('Anleitung')}</a></Alert>
            )
          ) : (
            <p className="flex items-center gap-2 text-ok"><CheckCircle2 className="size-4" /> {t('Das Panel ist auf dem neuesten Stand.')}</p>
          )}
        </div>
      </Card>

      <Card>
        <CardHeader
          title={t('Nodes')}
          subtitle={t('Gameserver laufen während eines Node-Updates ohne Unterbrechung weiter.')}
          actions={outdated.length > 1 && <Button icon={<Download className="size-4" />} onClick={() => outdated.forEach(updateNode)}>{t('Alle aktualisieren ({n})', { n: outdated.length })}</Button>}
        />
        {!nodes ? (
          <Spinner />
        ) : nodes.length === 0 ? (
          <p className="p-5 text-sm text-muted">{t('Noch keine Nodes verbunden.')}</p>
        ) : (
          <Table head={[t('Node'), t('Version'), t('Status'), '']}>
            {nodes.map((n) => {
              const v = n.system?.version
              const busy = busyNodes.has(n.id)
              const behind = !!(v && latest && newer(latest, v))
              return (
                <tr key={n.id}>
                  <td className="px-5 py-3"><span className="inline-flex items-center gap-2 font-medium"><HardDrive className="size-4 text-muted" />{n.name}</span></td>
                  <td className="px-5 py-3 tabular-nums">{v ?? '–'}</td>
                  <td className="px-5 py-3 text-sm">
                    {!n.online ? <span className="text-bad">{t('nicht erreichbar')}</span> : busy ? <span className="text-warn">{t('wird aktualisiert …')}</span> : behind ? <span className="text-warn">{t('Update auf {v} verfügbar', { v: latest })}</span> : <span className="text-ok">{t('aktuell')}</span>}
                  </td>
                  <td className="px-5 py-3">
                    <div className="flex justify-end gap-1">
                      {n.online && <Button variant="ghost" onClick={() => showNodeLog(n)} title={t('Update-Protokoll')} aria-label={t('Update-Protokoll')}><ScrollText className="size-4" /></Button>}
                      {n.online && behind && !busy && (
                        n.system?.self_update ? (
                          <Button variant="secondary" icon={<Download className="size-4" />} onClick={() => updateNode(n)}>{t('Aktualisieren')}</Button>
                        ) : (
                          <span className="self-center text-xs text-muted">{t('einmalig von Hand aktualisieren')}</span>
                        )
                      )}
                    </div>
                  </td>
                </tr>
              )
            })}
          </Table>
        )}
      </Card>
      {log && <LogModal title={log.title} log={log.text} onClose={() => setLog(null)} />}
    </>
  )
}
