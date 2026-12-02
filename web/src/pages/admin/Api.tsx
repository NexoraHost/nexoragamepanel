import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { BookOpen, Check, Copy, Download, KeyRound, Plus, Send, Trash2, Webhook } from 'lucide-react'
import { api } from '../../api'
import { useBranding } from '../../branding'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Modal, PageHeader, Spinner, Table, cx } from '../../components/ui'
import { locale, t } from '../../i18n'

type Key = { id: string; name: string; prefix: string; read_only: boolean; allowed_ips: string[]; last_used_at: string | null; created_at: string }
type KeysResp = { keys: Key[] }
type Delivery = { id: number; event: string; attempts: number; status: number | null; error: string | null; delivered: boolean; created_at: string }
type Hook = { id: string; url: string; events: string[]; enabled: boolean; deliveries: Delivery[] }
type HooksResp = { events: string[]; webhooks: Hook[] }
type Settings = { customer_login: boolean; embed_origins: string[] }

const EVENT_LABELS: Record<string, string> = {
  'server.created': t('Server angelegt'),
  'server.installed': t('Server installiert'),
  'server.state_changed': t('Status geändert (online/offline …)'),
  'server.suspended': t('Server gesperrt'),
  'server.unsuspended': t('Server entsperrt'),
  'server.deleted': t('Server gelöscht'),
  'user.created': t('Kunde angelegt'),
  'user.deleted': t('Kunde gelöscht'),
  'server.crashed': t('Server abgestürzt'),
  'server.transferred': t('Server auf anderen Node umgezogen'),
  'server.gem_changed': t('Spiel gewechselt'),
  'backup.completed': t('Backup fertig'),
  'backup.failed': t('Backup fehlgeschlagen'),
  'schedule.failed': t('Zeitplan fehlgeschlagen'),
  'migration.completed': t('Pterodactyl-Umzug abgeschlossen'),
}
const fmt = (d: string | null) => (d ? new Date(d).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' }) : t('nie'))

function Secret({ label, value, hint }: { label: string; value: string; hint: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <div className="space-y-2">
      <Alert kind="ok">{hint}</Alert>
      <p className="text-sm font-medium">{label}</p>
      <div className="flex items-center gap-2 rounded-lg border border-line bg-bg p-3 font-mono text-xs break-all">
        <span className="flex-1">{value}</span>
        <button onClick={() => (navigator.clipboard?.writeText(value), setCopied(true))} className="shrink-0 rounded p-1.5 text-muted hover:text-fg" aria-label={t('Kopieren')}>
          {copied ? <Check className="size-4 text-ok" /> : <Copy className="size-4" />}
        </button>
      </div>
    </div>
  )
}

export default function Api() {
  const { branding } = useBranding()
  const [keys, setKeys] = useState<KeysResp | null>(null)
  const [hooks, setHooks] = useState<HooksResp | null>(null)
  const [settings, setSettings] = useState<Settings | null>(null)
  const [origins, setOrigins] = useState<string | null>(null)
  const [originsSaved, setOriginsSaved] = useState(false)
  const [error, setError] = useState('')
  const [newKey, setNewKey] = useState<{ open: boolean; name: string; read_only: boolean; ips: string; created?: string }>({ open: false, name: '', read_only: false, ips: '' })
  const [newHook, setNewHook] = useState<{ open: boolean; url: string; events: string[]; secret?: string }>({ open: false, url: '', events: [] })
  const [testResult, setTestResult] = useState<Record<string, string>>({})

  const load = useCallback(() => {
    api.get<KeysResp>('/api/admin/api-keys').then(setKeys).catch((e) => setError(e.message))
    api.get<HooksResp>('/api/admin/webhooks').then(setHooks).catch(() => {})
    api.get<Settings>('/api/admin/settings').then((r) => (setSettings(r), setOrigins(r.embed_origins.join('\n')))).catch(() => {})
  }, [])
  useEffect(load, [load])

  async function createKey(e: FormEvent) {
    e.preventDefault()
    setError('')
    try {
      const r = await api.post<{ key: string }>('/api/admin/api-keys', {
        name: newKey.name,
        read_only: newKey.read_only,
        allowed_ips: newKey.ips.split(/[\s,]+/).filter(Boolean),
      })
      setNewKey({ ...newKey, created: r.key })
      load()
    } catch (err) {
      setError((err as Error).message)
    }
  }

  async function createHook(e: FormEvent) {
    e.preventDefault()
    setError('')
    try {
      const r = await api.post<{ secret: string }>('/api/admin/webhooks', { url: newHook.url, events: newHook.events })
      setNewHook({ ...newHook, secret: r.secret })
      load()
    } catch (err) {
      setError((err as Error).message)
    }
  }

  async function testHook(id: string) {
    const r = await api.post<{ ok: boolean; status: number | null; error?: string }>(`/api/admin/webhooks/${id}/test`)
    setTestResult({ ...testResult, [id]: r.ok ? `✓ ${t('angekommen (HTTP {status})', { status: r.status })}` : `✗ ${r.error ?? t('fehlgeschlagen')}` })
  }

  async function toggleLogin(on: boolean) {
    if (!on && !confirm(t('Kunden-Login abschalten? Kunden können sich dann nicht mehr im Panel anmelden – die Verwaltung läuft nur noch über deine Webseite. Laufende Kunden-Sitzungen werden beendet.'))) return
    setSettings(await api.put<Settings>('/api/admin/settings', { customer_login: on }))
  }

  async function saveOrigins() {
    setError('')
    try {
      const r = await api.put<Settings>('/api/admin/settings', { embed_origins: (origins ?? '').split(/[\s,]+/).filter(Boolean) })
      setSettings(r)
      setOrigins(r.embed_origins.join('\n'))
      setOriginsSaved(true)
      setTimeout(() => setOriginsSaved(false), 2000)
    } catch (err) {
      setError((err as Error).message)
    }
  }

  if (!keys) return error ? <Alert>{error}</Alert> : <Spinner />
  const base = location.origin

  return (
    <>
      <PageHeader title={t('API & Webseite')} subtitle={t('Verbinde das Panel mit deiner Webseite oder deinem Shop.')} actions={<a href="/hilfe/api"><Button variant="secondary" icon={<BookOpen className="size-4" />}>{t('API-Dokumentation')}</Button></a>} />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}


      <div className="space-y-6">
          {settings && (
            <Card>
              <CardHeader title={t('Kunden-Login im Panel')} subtitle={t('Headless: Kunden verwalten ihre Server ausschließlich über deine Webseite.')} />
              <div className="flex flex-wrap items-center justify-between gap-4 p-5">
                <p className="text-sm">{settings.customer_login ? t('Kunden können sich im Panel anmelden.') : t('Nur Administratoren können sich im Panel anmelden.')}</p>
                <Button variant={settings.customer_login ? 'secondary' : 'primary'} onClick={() => toggleLogin(!settings.customer_login)}>
                  {settings.customer_login ? t('Kunden-Login abschalten') : t('Kunden-Login erlauben')}
                </Button>
              </div>
            </Card>
          )}

          {settings && (
            <Card>
              <CardHeader title={t('Bausteine für deine Webseite')} subtitle={t('Konsole und Dateimanager mit zwei Zeilen HTML in deinen Kundenbereich einbauen – im Design deines Panels.')} />
              <div className="grid gap-6 p-5 lg:grid-cols-2">
                <div className="space-y-3">
                  <Field label={t('Freigegebene Webseiten')} hint={t('Nur von diesen Adressen dürfen die Bausteine das Panel ansprechen. Eine pro Zeile, z. B. https://www.firma.de')}>
                    <textarea value={origins ?? ''} onChange={(e) => setOrigins(e.target.value)} rows={4} spellCheck={false} placeholder={t('https://www.firma.de')} className="w-full rounded-lg border border-line bg-bg px-3 py-2 font-mono text-sm focus:border-accent focus:outline-none" />
                  </Field>
                  <div className="flex items-center gap-3">
                    <Button onClick={saveOrigins}>{t('Speichern')}</Button>
                    {originsSaved && <span className="text-sm text-ok">✓ {t('gespeichert')}</span>}
                  </div>
                  <ol className="list-decimal space-y-1 pl-5 text-sm text-muted">
                    <li>{t('Webseite oben freigeben.')}</li>
                    <li>{t('Auf deinem Webserver eine kleine Adresse anlegen, die für den eingeloggten Kunden einen Token holt (rechts oben).')}</li>
                    <li>{t('Skript und Baustein in die Kundenseite einfügen (rechts unten).')}</li>
                  </ol>
                  <p className="text-xs text-muted">{t('Der API-Schlüssel bleibt auf deinem Server. Der Browser bekommt nur einen Token, der höchstens 60 Minuten gilt und nur für den einen Server und die gewählten Bereiche (console, power, files).')}</p>
                </div>
                <div className="space-y-3">
                  <pre className="overflow-x-auto rounded-lg border border-line bg-bg p-4 font-mono text-xs leading-relaxed text-muted">{`<?php // nexoforge-token.php – ${t('auf DEINEM Webserver')}
session_start();
$serverId = $_GET['server'] ?? '';
// ${t('WICHTIG: Kunde eingeloggt und gehört ihm dieser Server?')}
if (!kunde_besitzt_server($_SESSION['kunde'] ?? null, $serverId)) {
  http_response_code(403); exit;
}
$ch = curl_init("${base}/api/servers/$serverId/embed-token");
curl_setopt_array($ch, [
  CURLOPT_POST => true, CURLOPT_RETURNTRANSFER => true,
  CURLOPT_HTTPHEADER => ["Authorization: Bearer " . NEXOFORGE_KEY,
                         "Content-Type: application/json"],
  CURLOPT_POSTFIELDS => '{"scopes":["console","power","files"]}',
]);
header('Content-Type: application/json');
echo curl_exec($ch);`}</pre>
                  <pre className="overflow-x-auto rounded-lg border border-line bg-bg p-4 font-mono text-xs leading-relaxed text-muted">{`<script src="${base}/embed/nexoforge-embed.js" defer></script>

<nexoforge-console server="<server_id>"
  token-url="/nexoforge-token.php?server=<server_id>"></nexoforge-console>

<nexoforge-files server="<server_id>"
  token-url="/nexoforge-token.php?server=<server_id>"></nexoforge-files>`}</pre>
                </div>
              </div>
            </Card>
          )}

          <Card>
            <CardHeader title={t('API-Schlüssel')} subtitle={t('Für deine Webseite oder deinen Shop. Behandle sie wie Passwörter.')} actions={<Button icon={<Plus className="size-4" />} onClick={() => setNewKey({ open: true, name: '', read_only: false, ips: '' })}>{t('Schlüssel erstellen')}</Button>} />
            {keys.keys.length === 0 ? (
              <Empty icon={<KeyRound className="size-6" />} title={t('Noch keine Schlüssel')} />
            ) : (
              <Table head={[t('Name'), t('Schlüssel'), t('Rechte'), t('Zuletzt benutzt'), '']}>
                {keys.keys.map((k) => (
                  <tr key={k.id}>
                    <td className="px-5 py-3 font-medium">{k.name}</td>
                    <td className="px-5 py-3 font-mono text-xs text-muted">{k.prefix}…</td>
                    <td className="px-5 py-3">{k.read_only ? t('nur lesen') : t('lesen & schreiben')}{k.allowed_ips.length > 0 && <span className="block text-xs text-muted">{t('nur {ips}', { ips: k.allowed_ips.join(', ') })}</span>}</td>
                    <td className="px-5 py-3 text-muted">{fmt(k.last_used_at)}</td>
                    <td className="px-5 py-3 text-right">
                      <Button variant="ghost" aria-label={t('Schlüssel löschen')} onClick={async () => confirm(t('Schlüssel „{name}“ löschen? Anwendungen damit funktionieren sofort nicht mehr.', { name: k.name })) && (await api.del(`/api/admin/api-keys/${k.id}`), load())}><Trash2 className="size-4" /></Button>
                    </td>
                  </tr>
                ))}
              </Table>
            )}
          </Card>

          <Card>
            <CardHeader title="Webhooks" subtitle={t('Das Panel meldet Ereignisse an deine Webseite – signiert und mit automatischer Wiederholung.')} actions={<Button icon={<Plus className="size-4" />} onClick={() => setNewHook({ open: true, url: 'https://', events: [] })}>{t('Webhook hinzufügen')}</Button>} />
            {!hooks || hooks.webhooks.length === 0 ? (
              <Empty icon={<Webhook className="size-6" />} title={t('Noch keine Webhooks')} />
            ) : (
              <div className="divide-y divide-line">
                {hooks.webhooks.map((h) => (
                  <div key={h.id} className="space-y-3 p-5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="min-w-0">
                        <p className="truncate font-mono text-sm">{h.url}</p>
                        <p className="text-xs text-muted">{h.events.length ? h.events.map((e) => EVENT_LABELS[e] ?? e).join(' · ') : t('alle Ereignisse')}</p>
                      </div>
                      <div className="flex items-center gap-2">
                        {testResult[h.id] && <span className={cx('text-xs', testResult[h.id].startsWith('✓') ? 'text-ok' : 'text-bad')}>{testResult[h.id]}</span>}
                        <Button variant="secondary" icon={<Send className="size-4" />} onClick={() => testHook(h.id)}>{t('Testen')}</Button>
                        <Button variant="ghost" aria-label={t('Webhook löschen')} onClick={async () => confirm(t('Webhook löschen?')) && (await api.del(`/api/admin/webhooks/${h.id}`), load())}><Trash2 className="size-4" /></Button>
                      </div>
                    </div>
                    {h.deliveries.length > 0 && (
                      <ul className="space-y-1 text-xs">
                        {h.deliveries.slice(0, 5).map((d) => (
                          <li key={d.id} className="flex flex-wrap gap-x-3">
                            <span className={d.delivered ? 'text-ok' : d.attempts >= 8 ? 'text-bad' : 'text-warn'}>{d.delivered ? `✓ ${t('zugestellt')}` : d.attempts >= 8 ? `✗ ${t('aufgegeben')}` : `… ${t('Versuch {n}', { n: d.attempts })}`}</span>
                            <span>{EVENT_LABELS[d.event] ?? d.event}</span>
                            <span className="text-muted">{fmt(d.created_at)}</span>
                            {d.error && !d.delivered && <span className="text-muted">({d.error})</span>}
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                ))}
              </div>
            )}
          </Card>

          <Card>
            <CardHeader
              title={t('WHMCS-Modul')}
              subtitle={t('Fertiges Server-Modul: legt bei Bestellung Kunde und Server an, sperrt bei Zahlungsverzug, ändert Ressourcen bei Up-/Downgrade, löscht bei Kündigung (Papierkorb) und bietet „Zum Panel“ ohne Passwort.')}
              actions={<a href="/downloads/nexoragamepanel-whmcs.zip" download className="inline-flex items-center gap-2 rounded-md border border-line bg-surface-2 px-3.5 py-2 text-sm font-semibold hover:border-accent/50"><Download className="size-4" />{t('Herunterladen')}</a>}
            />
            <p className="px-5 py-3 text-sm text-muted">{t('Anleitung liegt im Download (README.md): Ordner hochladen, hier einen API-Schlüssel erstellen, in WHMCS als Server eintragen, Produkt anlegen.')}</p>
          </Card>

          <Card>
            <CardHeader title={t('Schnellstart')} subtitle={t('So legt dein Shop nach einer Bestellung Kunde und Server an.')} />
            <pre className="overflow-x-auto p-5 font-mono text-xs leading-relaxed text-muted">{`# ${t('Kunde anlegen (Kundennummer aus deinem Shop)')}
curl -X POST ${base}/api/admin/users \\
  -H "Authorization: Bearer nxf_…" -H "Content-Type: application/json" \\
  -d '{"username":"max123","email":"max@example.com","external_id":"K-1001"}'

# ${t('Server anlegen (Bestellnummer als external_id)')}
curl -X POST ${base}/api/admin/servers \\
  -H "Authorization: Bearer nxf_…" -H "Content-Type: application/json" \\
  -d '{"name":"Survival","owner_external_id":"K-1001","template_id":"…","memory_mb":4096,"external_id":"B-5501"}'

# ${t('„Zum Panel“-Button: Login-Link ohne Passwort (60 s gültig)')}
curl -X POST ${base}/api/admin/users/<user_id>/login-link -H "Authorization: Bearer nxf_…"`}</pre>
            <p className="border-t border-line px-5 py-3 text-xs text-muted">{t('Alle Endpunkte, Webhook-Signaturen und Beispiele:')} <a className="text-accent" href="/hilfe/api">{t('API-Dokumentation')}</a>{branding?.settings.name ? ` · ${branding.settings.name}` : ''}</p>
          </Card>
        </div>

      <Modal open={newKey.open} onClose={() => setNewKey({ ...newKey, open: false })} title={t('API-Schlüssel erstellen')}>
        {newKey.created ? (
          <div className="space-y-4">
            <Secret label={t('Dein API-Schlüssel')} value={newKey.created} hint={t('Jetzt kopieren – der Schlüssel wird aus Sicherheitsgründen nie wieder angezeigt.')} />
            <div className="flex justify-end"><Button onClick={() => setNewKey({ open: false, name: '', read_only: false, ips: '' })}>{t('Fertig')}</Button></div>
          </div>
        ) : (
          <form onSubmit={createKey} className="space-y-4">
            <Field label={t('Name')} hint={t('z. B. „Webseite“ oder „WHMCS“')}><Input autoFocus value={newKey.name} onChange={(e) => setNewKey({ ...newKey, name: e.target.value })} required /></Field>
            <Field label={t('Nur von diesen IPs (optional)')} hint={t('IP deines Webservers – Schlüssel funktioniert dann nirgends sonst. Mehrere mit Komma trennen.')}>
              <Input value={newKey.ips} onChange={(e) => setNewKey({ ...newKey, ips: e.target.value })} placeholder="203.0.113.5" />
            </Field>
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={newKey.read_only} onChange={(e) => setNewKey({ ...newKey, read_only: e.target.checked })} className="accent-accent" />
              {t('Nur lesen (z. B. für Statusanzeigen)')}
            </label>
            <div className="flex justify-end"><Button type="submit">{t('Erstellen')}</Button></div>
          </form>
        )}
      </Modal>

      <Modal open={newHook.open} onClose={() => setNewHook({ ...newHook, open: false })} title={t('Webhook hinzufügen')} wide>
        {newHook.secret ? (
          <div className="space-y-4">
            <Secret label={t('Signatur-Geheimnis')} value={newHook.secret} hint={t('Damit prüft deine Webseite, dass Meldungen wirklich vom Panel kommen. Wird nur jetzt angezeigt.')} />
            <div className="flex justify-end"><Button onClick={() => setNewHook({ open: false, url: '', events: [] })}>{t('Fertig')}</Button></div>
          </div>
        ) : (
          <form onSubmit={createHook} className="space-y-4">
            <Field label={t('Adresse deiner Webseite')} hint={t('Muss per HTTPS öffentlich erreichbar sein.')}><Input value={newHook.url} onChange={(e) => setNewHook({ ...newHook, url: e.target.value })} required /></Field>
            <div>
              <p className="mb-2 text-sm font-medium">{t('Ereignisse')} <span className="font-normal text-muted">{t('(keine Auswahl = alle)')}</span></p>
              <div className="grid gap-2 sm:grid-cols-2">
                {(hooks?.events ?? []).map((ev) => (
                  <label key={ev} className="flex items-center gap-2 text-sm">
                    <input type="checkbox" className="accent-accent" checked={newHook.events.includes(ev)} onChange={(e) => setNewHook({ ...newHook, events: e.target.checked ? [...newHook.events, ev] : newHook.events.filter((x) => x !== ev) })} />
                    {EVENT_LABELS[ev] ?? ev}
                  </label>
                ))}
              </div>
            </div>
            <div className="flex justify-end"><Button type="submit">{t('Hinzufügen')}</Button></div>
          </form>
        )}
      </Modal>
    </>
  )
}
