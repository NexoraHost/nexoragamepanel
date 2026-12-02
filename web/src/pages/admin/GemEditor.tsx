import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { Link, useNavigate, useParams } from 'react-router'
import { ArrowLeft, Braces, Download, Plus, Save, Trash2 } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Field, Input, PageHeader, Select, Spinner, Textarea, cx } from '../../components/ui'
import { GameIcon } from '../../components/GameIcon'
import { downloadGem } from './gem'
import { t } from '../../i18n'

const FORMAT = 'nexoforge/v1'

type Img = { label: string; image: string }
type Var = { name: string; description: string; env: string; default: string; user_viewable: boolean; user_editable: boolean; rules: string[]; license?: boolean; license_url?: string; license_install?: boolean }
type ConfigFile = { path: string; parser: string; find: Record<string, unknown> }
type Rule = { from?: string | null; to?: string | null; images: string[]; recommended?: string | null }
export type GemData = {
  format: string
  name: string
  description: string
  author: string
  images: Img[]
  startup: string
  stop: { type: 'command' | 'signal'; value: string }
  done_markers: string[]
  config_files: ConfigFile[]
  install: { image: string; entrypoint: string; script: string } | null
  /** Update vor jedem Start; `{}` = Installationsskript erneut ausführen. */
  update?: { image?: string; entrypoint?: string; script?: string } | null
  variables: Var[]
  features: string[]
  file_denylist: string[]
  compat?: { variable: string; rules: Rule[] } | null
  icon?: string | null
  /** Steam Workshop */
  workshop?: Workshop | null
  /** Darf als Unterserver (Server aufteilen) gewählt werden? Fehlt: ja */
  split?: boolean | null
  /** Mindest-RAM in MB (beim Aufteilen) */
  min_memory_mb?: number | null
}

type Workshop = { app_id: number; download: 'steamcmd' | 'server'; target?: string; lowercase?: boolean; keys_dir?: string; variable?: string; entry?: string; separator?: string; login?: boolean }

const EMPTY: GemData = {
  format: FORMAT,
  name: '',
  description: '',
  author: '',
  images: [{ label: 'Java 21', image: 'ghcr.io/pterodactyl/yolks:java_21' }],
  startup: 'java -Xms128M -Xmx{{SERVER_MEMORY}}M -jar {{SERVER_JARFILE}}',
  stop: { type: 'command', value: 'stop' },
  done_markers: [')! For help, type '],
  config_files: [],
  install: { image: 'ghcr.io/pterodactyl/installers:alpine', entrypoint: 'ash', script: `#!/bin/ash\ncd /mnt/server\n# ${t('Spieldateien herunterladen …')}\n` },
  variables: [{ name: t('Server-Datei'), description: t('Name der JAR-Datei'), env: 'SERVER_JARFILE', default: 'server.jar', user_viewable: true, user_editable: true, rules: ['required', 'string', 'max:64'] }],
  features: [],
  file_denylist: [],
  compat: null,
}

/** Häufige Images zum schnellen Hinzufügen. */
const IMAGE_SUGGESTIONS: Img[] = [
  ...[8, 11, 16, 17, 21, 25].map((n) => ({ label: `Java ${n}`, image: `ghcr.io/pterodactyl/yolks:java_${n}` })),
  { label: 'Debian', image: 'ghcr.io/pterodactyl/yolks:debian' },
  { label: 'SteamCMD (Debian)', image: 'ghcr.io/pterodactyl/games:source' },
  { label: t('Wine (Windows-Spiele)'), image: 'ghcr.io/parkervcp/yolks:wine_latest' },
  { label: 'Node.js 20', image: 'ghcr.io/parkervcp/yolks:nodejs_20' },
  { label: 'Python 3.12', image: 'ghcr.io/parkervcp/yolks:python_3.12' },
]
/** Beispiel: nur laden, wenn es wirklich etwas Neues gibt (gemerkte Version vergleichen). */
const UPDATE_EXAMPLE = `#!/bin/ash
# ${t('Läuft vor jedem Start im Serverordner (/mnt/server), wenn der Kunde Updates nicht ausgeschaltet hat.')}
cd /mnt/server
NEU=$(curl -s https://example.com/api/latest-version)   # ${t('neueste Version abfragen')}
ALT=$(cat .gem-version 2>/dev/null)
if [ -n "$NEU" ] && [ "$NEU" != "$ALT" ]; then
  echo "${t('Update auf $NEU …')}"
  curl -sfL -o "$SERVER_JARFILE" "https://example.com/download/$NEU" && echo "$NEU" > .gem-version
else
  echo "${t('Schon aktuell ($ALT)')}"
fi
`

const BUILTIN_VARS = ['SERVER_MEMORY', 'SERVER_PORT', 'SERVER_IP']
const PARSERS = ['properties', 'ini', 'json', 'yaml', 'file']

function Section({ title, subtitle, children, actions }: { title: string; subtitle?: string; children: ReactNode; actions?: ReactNode }) {
  return (
    <Card>
      <CardHeader title={title} subtitle={subtitle} actions={actions} />
      <div className="space-y-4 p-5">{children}</div>
    </Card>
  )
}

const mono = 'font-mono text-xs'

/** Bringt ein geladenes Gem in eine vollständige Form (fehlende Felder ergänzen). */
function normalize(d: Partial<GemData>): GemData {
  return {
    ...EMPTY,
    ...d,
    images: d.images ?? [],
    done_markers: d.done_markers ?? [],
    config_files: d.config_files ?? [],
    variables: (d.variables ?? []).map((v) => ({ ...v, description: v.description ?? '', default: v.default ?? '', rules: Array.isArray(v.rules) ? v.rules : [] })),
    features: d.features ?? [],
    file_denylist: d.file_denylist ?? [],
    install: d.install ?? null,
    update: d.update ?? null,
    compat: d.compat ?? null,
    stop: d.stop ?? EMPTY.stop,
  }
}

/** Werte in Konfigurationsdateien als Text bearbeiten; Nicht-Text (Zahl, Liste …) bleibt JSON. */
function findRows(find: Record<string, unknown>) {
  return Object.entries(find).map(([k, v]) => ({ key: k, value: typeof v === 'string' ? v : JSON.stringify(v), json: typeof v !== 'string' }))
}
function rowsToFind(rows: { key: string; value: string; json: boolean }[]) {
  const out: Record<string, unknown> = {}
  for (const r of rows) {
    if (!r.key.trim()) continue
    if (r.json) {
      try {
        out[r.key] = JSON.parse(r.value)
        continue
      } catch {
        /* als Text speichern */
      }
    }
    out[r.key] = r.value
  }
  return out
}

export default function GemEditor() {
  const { id } = useParams()
  const isNew = !id || id === 'new'
  const nav = useNavigate()
  const [gem, setGem] = useState<GemData | null>(isNew ? EMPTY : null)
  const [category, setCategory] = useState(t('Allgemein'))
  const [servers, setServers] = useState(0)
  const [error, setError] = useState('')
  const [msg, setMsg] = useState('')
  const [busy, setBusy] = useState(false)
  const [rawOpen, setRawOpen] = useState(false)
  const [raw, setRaw] = useState('')
  const startupRef = useRef<HTMLTextAreaElement>(null)

  useEffect(() => {
    if (isNew) return
    api
      .get<{ data: Partial<GemData>; category: string; servers: number }>(`/api/admin/templates/${id}`)
      .then((r) => {
        setGem(normalize(r.data))
        setCategory(r.category)
        setServers(r.servers)
      })
      .catch((e) => setError(e.message))
  }, [id, isNew])

  const update = (patch: Partial<GemData>) => setGem((g) => (g ? { ...g, ...patch } : g))
  const usedVars = useMemo(() => new Set((gem?.startup.match(/\{\{([A-Z0-9_]+)\}\}/g) ?? []).map((m) => m.slice(2, -2))), [gem?.startup])

  if (!gem) return error ? <Alert>{error}</Alert> : <Spinner />

  function insertVar(name: string) {
    const el = startupRef.current
    const token = `{{${name}}}`
    if (!el) return update({ startup: gem!.startup + token })
    const [a, b] = [el.selectionStart, el.selectionEnd]
    update({ startup: gem!.startup.slice(0, a) + token + gem!.startup.slice(b) })
    requestAnimationFrame(() => {
      el.focus()
      el.setSelectionRange(a + token.length, a + token.length)
    })
  }

  async function save() {
    setBusy(true)
    setError('')
    setMsg('')
    try {
      const data = rawOpen ? JSON.parse(raw) : gem
      if (isNew) {
        const r = await api.post<{ id: string }>('/api/admin/templates', { category, data })
        nav(`/admin/templates/${r.id}`, { replace: true })
        setMsg(t('Gem angelegt.'))
      } else {
        const r = await api.put<{ servers_updated: number; servers_failed: number }>(`/api/admin/templates/${id}`, { category, data })
        if (rawOpen) setGem(normalize(data))
        setMsg(
          r.servers_updated + r.servers_failed > 0
            ? (r.servers_updated === 1 ? t('Gespeichert und an 1 Server weitergegeben – gilt ab dem nächsten Start.') : t('Gespeichert und an {n} Server weitergegeben – gilt ab dem nächsten Start.', { n: r.servers_updated })) +
              (r.servers_failed ? ' ' + (r.servers_failed === 1 ? t('1 Server war nicht erreichbar.') : t('{n} Server waren nicht erreichbar.', { n: r.servers_failed })) : '')
            : t('Gespeichert.'),
        )
      }
      window.scrollTo({ top: 0, behavior: 'smooth' })
    } catch (e) {
      setError(e instanceof SyntaxError ? t('JSON fehlerhaft: {error}', { error: e.message }) : (e as Error).message)
      window.scrollTo({ top: 0, behavior: 'smooth' })
    } finally {
      setBusy(false)
    }
  }

  function toggleRaw() {
    if (!rawOpen) {
      setRaw(JSON.stringify(gem, null, 2))
      setRawOpen(true)
    } else {
      try {
        setGem(normalize(JSON.parse(raw)))
        setRawOpen(false)
        setError('')
      } catch (e) {
        setError(t('JSON fehlerhaft: {error}', { error: (e as Error).message }))
      }
    }
  }

  const setVar = (i: number, patch: Partial<Var>) => update({ variables: gem.variables.map((v, j) => (j === i ? { ...v, ...patch } : v)) })
  const setImg = (i: number, patch: Partial<Img>) => update({ images: gem.images.map((v, j) => (j === i ? { ...v, ...patch } : v)) })

  return (
    <>
      <Link to="/admin/templates" className="mb-4 inline-flex items-center gap-1.5 text-sm text-muted hover:text-fg"><ArrowLeft className="size-4" /> Gems</Link>
      <PageHeader
        title={isNew ? t('Neues Gem') : gem.name || t('Gem bearbeiten')}
        subtitle={isNew ? t('Beschreibe, wie das Spiel gestartet und installiert wird.') : servers === 1 ? t('Wird von 1 Server genutzt – Änderungen gelten dort ab dem nächsten Start.') : t('Wird von {n} Servern genutzt – Änderungen gelten dort ab dem nächsten Start.', { n: servers })}
        actions={
          <>
            <Button variant="ghost" icon={<Braces className="size-4" />} onClick={toggleRaw}>{rawOpen ? t('Formular') : 'JSON'}</Button>
            {!isNew && <Button variant="secondary" icon={<Download className="size-4" />} onClick={() => downloadGem(gem.name, gem)}>{t('Exportieren')}</Button>}
            <Button icon={<Save className="size-4" />} loading={busy} onClick={save}>{t('Speichern')}</Button>
          </>
        }
      />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}
      {msg && <div className="mb-4"><Alert kind="ok">{msg}</Alert></div>}

      {rawOpen ? (
        <Card>
          <CardHeader title={t('Gem als JSON')} subtitle={t('Format {format} – für Profis oder zum Einfügen aus einer Datei.', { format: FORMAT })} />
          <div className="p-5"><Textarea rows={30} value={raw} onChange={(e) => setRaw(e.target.value)} className={mono} spellCheck={false} /></div>
        </Card>
      ) : (
        <div className="space-y-6">
          <Section title={t('Allgemein')}>
            <div className="flex items-start gap-4">
              <GameIcon icon={gem.icon} size="lg" />
              <div className="grid flex-1 gap-4 md:grid-cols-2">
                <Field label={t('Name')}><Input value={gem.name} maxLength={100} onChange={(e) => update({ name: e.target.value })} placeholder={t('z. B. Minecraft Paper')} required /></Field>
                <Field label={t('Kategorie')} hint={t('Gruppiert die Gems in der Liste')}><Input value={category} maxLength={60} onChange={(e) => setCategory(e.target.value)} placeholder="Minecraft" /></Field>
                <Field label={t('Autor')}><Input value={gem.author} maxLength={200} onChange={(e) => update({ author: e.target.value })} placeholder={t('optional')} /></Field>
                <Field label={t('Beschreibung')}><Input value={gem.description} maxLength={4000} onChange={(e) => update({ description: e.target.value })} placeholder={t('Kurz, was das Gem macht')} /></Field>
              </div>
            </div>
            <p className="text-xs text-muted">{t('Das Symbol änderst du in der Gem-Liste per Klick darauf.')}</p>
          </Section>

          <Section title={t('Images')} subtitle={t('Laufzeitumgebungen zur Auswahl, z. B. verschiedene Java-Versionen. Das erste ist der Standard.')}>
            {gem.images.map((img, i) => (
              <div key={i} className="flex flex-wrap items-center gap-2">
                <Input value={img.label} maxLength={60} onChange={(e) => setImg(i, { label: e.target.value })} placeholder={t('Bezeichnung')} className="!w-44" />
                <Input value={img.image} onChange={(e) => setImg(i, { image: e.target.value.trim() })} placeholder="ghcr.io/…:tag" className={cx('min-w-0 flex-1', mono)} />
                <Button variant="ghost" onClick={() => update({ images: gem.images.filter((_, j) => j !== i) })} aria-label={t('Image entfernen')}><Trash2 className="size-4" /></Button>
              </div>
            ))}
            <div className="flex flex-wrap items-center gap-1.5">
              <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => update({ images: [...gem.images, { label: '', image: '' }] })}>Image</Button>
              {IMAGE_SUGGESTIONS.filter((s) => !gem.images.some((i) => i.image === s.image)).map((s) => (
                <button key={s.image} onClick={() => update({ images: [...gem.images, s] })} className="rounded-full border border-line px-2.5 py-1 text-xs text-muted hover:border-accent hover:text-fg">+ {s.label}</button>
              ))}
            </div>
          </Section>

          <Section title={t('Bildschirm')} subtitle={t('Für Spiele mit grafischer Oberfläche, z. B. ein Installer, in dem der Kunde seinen Produktschlüssel einträgt.')}>
            <label className="flex items-start gap-2 text-sm">
              <input type="checkbox" className="mt-0.5 accent-accent" checked={gem.features.includes('desktop')}
                onChange={(e) => update({ features: e.target.checked ? [...gem.features.filter((f) => f !== 'desktop'), 'desktop'] : gem.features.filter((f) => f !== 'desktop') })} />
              <span>
                {t('Reiter „Bildschirm“ für Kunden anzeigen')}
                <span className="block text-xs text-muted">{t('Das Image muss im Container einen VNC-Server auf Port $NEXO_DESKTOP_PORT mit dem Passwort $NEXO_DESKTOP_PASSWORD starten (DISPLAY=:0 ist gesetzt). Der Bildschirm ist nur über das Panel erreichbar.')}</span>
              </span>
            </label>
          </Section>

          <Section title={t('Start & Stopp')}>
            <Field label={t('Startbefehl')} hint={t('Platzhalter werden beim Start ersetzt – Klick fügt ein.')}>
              <Textarea ref={startupRef} rows={3} value={gem.startup} onChange={(e) => update({ startup: e.target.value })} className={mono} spellCheck={false} />
            </Field>
            <div className="flex flex-wrap gap-1.5">
              {[...BUILTIN_VARS, ...gem.variables.map((v) => v.env).filter(Boolean)].map((v) => (
                <button key={v} onClick={() => insertVar(v)} className={cx('rounded-md border px-2 py-0.5 font-mono text-xs', usedVars.has(v) ? 'border-accent/50 bg-accent/10 text-accent' : 'border-line text-muted hover:text-fg')}>{`{{${v}}}`}</button>
              ))}
            </div>
            <div className="grid gap-4 md:grid-cols-2">
              <Field label={t('Stoppen per')}>
                <div className="flex gap-2">
                  <Select value={gem.stop.type} onChange={(e) => update({ stop: { type: e.target.value as 'command' | 'signal', value: e.target.value === 'signal' ? 'SIGINT' : 'stop' } })} className="!w-40">
                    <option value="command">{t('Befehl')}</option>
                    <option value="signal">Signal</option>
                  </Select>
                  {gem.stop.type === 'signal' ? (
                    <Select value={gem.stop.value} onChange={(e) => update({ stop: { ...gem.stop, value: e.target.value } })}>
                      {['SIGINT', 'SIGTERM', 'SIGQUIT', 'SIGHUP', 'SIGKILL'].map((s) => <option key={s}>{s}</option>)}
                    </Select>
                  ) : (
                    <Input value={gem.stop.value} maxLength={200} onChange={(e) => update({ stop: { ...gem.stop, value: e.target.value } })} placeholder="stop" className={mono} />
                  )}
                </div>
              </Field>
              <Field label={t('Online, sobald die Konsole zeigt')} hint={t('Eine Zeile pro Text')}>
                <Textarea rows={2} value={gem.done_markers.join('\n')} onChange={(e) => update({ done_markers: e.target.value.split('\n') })} onBlur={() => update({ done_markers: gem.done_markers.filter((m) => m.trim()) })} className={mono} />
              </Field>
            </div>
          </Section>

          <Section title={t('Variablen')} subtitle={t('Einstellungen pro Server (z. B. Version, Karte, Passwort). Im Startbefehl als {{NAME}} nutzbar.')}>
            {gem.variables.map((v, i) => (
              <div key={i} className="space-y-3 rounded-lg border border-line p-4">
                <div className="grid gap-3 md:grid-cols-3">
                  <Field label={t('Anzeigename')}><Input value={v.name} maxLength={100} onChange={(e) => setVar(i, { name: e.target.value })} /></Field>
                  <Field label={t('Name (Umgebungsvariable)')}><Input value={v.env} onChange={(e) => setVar(i, { env: e.target.value.toUpperCase().replace(/[^A-Z0-9_]/g, '_') })} className={mono} placeholder="MINECRAFT_VERSION" /></Field>
                  <Field label={t('Standardwert')}><Input value={v.default} onChange={(e) => setVar(i, { default: e.target.value })} className={mono} /></Field>
                </div>
                <div className="grid gap-3 md:grid-cols-3">
                  <Field label={t('Beschreibung')}><Input value={v.description} onChange={(e) => setVar(i, { description: e.target.value })} /></Field>
                  <Field label={t('Regeln')} hint={t('Eine pro Zeile, z. B. required, integer, max:20, in:a,b')}>
                    <Textarea rows={2} value={v.rules.join('\n')} onChange={(e) => setVar(i, { rules: e.target.value.split('\n') })} onBlur={() => setVar(i, { rules: v.rules.map((r) => r.trim()).filter(Boolean) })} className={mono} />
                  </Field>
                  <div className="flex flex-col justify-center gap-2 text-sm">
                    <label className="flex items-center gap-2"><input type="checkbox" checked={v.user_viewable || !!v.license} disabled={!!v.license} onChange={(e) => setVar(i, { user_viewable: e.target.checked, user_editable: e.target.checked && v.user_editable })} className="accent-accent" /> {t('Kunden sehen sie')}</label>
                    <label className="flex items-center gap-2"><input type="checkbox" checked={(v.user_editable && v.user_viewable) || !!v.license} disabled={!v.user_viewable || !!v.license} onChange={(e) => setVar(i, { user_editable: e.target.checked })} className="accent-accent" /> {t('Kunden dürfen ändern')}</label>
                    <label className="flex items-center gap-2" title={t('Der Server wird komplett installiert, startet aber erst, wenn der Kunde seinen Schlüssel eingetragen hat.')}>
                      <input type="checkbox" checked={!!v.license} onChange={(e) => setVar(i, e.target.checked ? { license: true, user_viewable: true, user_editable: true } : { license: false, license_url: '', license_install: false })} className="accent-accent" /> {t('Lizenz vom Kunden')}
                    </label>
                    <Button variant="ghost" icon={<Trash2 className="size-4" />} className="self-start" onClick={() => update({ variables: gem.variables.filter((_, j) => j !== i) })}>{t('Entfernen')}</Button>
                  </div>
                </div>
                {v.license && (
                  <div className="grid gap-3 rounded-md bg-accent/5 p-3 md:grid-cols-[2fr_3fr]">
                    <Field label={t('Wo bekommt der Kunde den Schlüssel?')} hint={t('Optionaler Link (https://), wird neben dem Eingabefeld angezeigt')}>
                      <Input value={v.license_url ?? ''} maxLength={300} placeholder="https://" onChange={(e) => setVar(i, { license_url: e.target.value.trim() })} className={mono} />
                    </Field>
                    <div className="space-y-2 self-center text-xs text-muted">
                      <label className="flex items-start gap-2 text-sm text-fg">
                        <input type="checkbox" checked={!!v.license_install} onChange={(e) => setVar(i, { license_install: e.target.checked })} className="mt-0.5 accent-accent" />
                        <span>{t('Schon für die Installation nötig')}<span className="block text-xs text-muted">{t('Z. B. Download-Link oder Seriennummer aus dem Konto des Herstellers. Die Installation wartet, bis der Kunde ihn eingetragen hat, und startet dann von selbst.')}</span></span>
                      </label>
                      <p>{v.license_install
                        ? t('Der Server wird erst installiert, sobald der Kunde den Wert eingetragen hat – im Server erscheint dafür ein eigenes Feld. Das Installationsskript bekommt ihn als Umgebungsvariable.')
                        : t('Der Server wird komplett installiert. Gestartet wird er erst, wenn der Kunde den Schlüssel eingetragen hat – im Server erscheint dafür ein eigenes Feld.')}{' '}{t('Der Wert wird verdeckt angezeigt. Leer lassen als Standardwert, „required“ ist nicht nötig.')}</p>
                    </div>
                  </div>
                )}
              </div>
            ))}
            <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => update({ variables: [...gem.variables, { name: '', description: '', env: '', default: '', user_viewable: true, user_editable: true, rules: [] }] })}>Variable</Button>
          </Section>

          <Section title={t('Konfigurationsdateien')} subtitle={t('Werden vor jedem Start angepasst. Platzhalter: {{server.build.default.port}}, {{server.build.default.ip}}, {{server.build.memory}}, {{env.NAME}}.')}>
            {gem.config_files.map((f, i) => {
              const rows = findRows(f.find)
              const setFile = (patch: Partial<ConfigFile>) => update({ config_files: gem.config_files.map((x, j) => (j === i ? { ...x, ...patch } : x)) })
              const setRows = (r: typeof rows) => setFile({ find: rowsToFind(r) })
              return (
                <div key={i} className="space-y-3 rounded-lg border border-line p-4">
                  <div className="flex flex-wrap items-center gap-2">
                    <Input value={f.path} onChange={(e) => setFile({ path: e.target.value })} placeholder="server.properties" className={cx('min-w-0 flex-1', mono)} />
                    <Select value={f.parser} onChange={(e) => setFile({ parser: e.target.value })} className="!w-36">
                      {PARSERS.map((p) => <option key={p}>{p}</option>)}
                    </Select>
                    <Button variant="ghost" onClick={() => update({ config_files: gem.config_files.filter((_, j) => j !== i) })} aria-label={t('Datei entfernen')}><Trash2 className="size-4" /></Button>
                  </div>
                  {rows.map((r, k) => (
                    <div key={k} className="flex items-center gap-2">
                      <Input value={r.key} onChange={(e) => setRows(rows.map((x, j) => (j === k ? { ...x, key: e.target.value } : x)))} placeholder="server-port" className={cx('!w-56', mono)} />
                      <span className="text-muted">=</span>
                      <Input value={r.value} onChange={(e) => setRows(rows.map((x, j) => (j === k ? { ...x, value: e.target.value } : x)))} placeholder="{{server.build.default.port}}" className={cx('min-w-0 flex-1', mono)} />
                      <Button variant="ghost" onClick={() => setRows(rows.filter((_, j) => j !== k))} aria-label={t('Eintrag entfernen')}><Trash2 className="size-4" /></Button>
                    </div>
                  ))}
                  <Button variant="ghost" icon={<Plus className="size-4" />} onClick={() => setFile({ find: { ...f.find, [t('neu{n}', { n: rows.length + 1 })]: '' } })}>{t('Eintrag')}</Button>
                </div>
              )
            })}
            <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => update({ config_files: [...gem.config_files, { path: 'server.properties', parser: 'properties', find: { 'server-port': '{{server.build.default.port}}', 'server-ip': '0.0.0.0' } }] })}>{t('Konfigurationsdatei')}</Button>
          </Section>

          <Section
            title={t('Installation')}
            subtitle={t('Läuft beim Anlegen und bei „Neu installieren“ im Serverordner (/mnt/server). Vorhandene Dateien bleiben.')}
            actions={
              <label className="flex items-center gap-2 text-sm">
                <input type="checkbox" checked={!!gem.install} onChange={(e) => update({ install: e.target.checked ? EMPTY.install : null, ...(!e.target.checked && gem.update && gem.update.script === undefined ? { update: null } : {}) })} className="accent-accent" /> {t('Installationsskript')}
              </label>
            }
          >
            {gem.install ? (
              <>
                <div className="grid gap-4 md:grid-cols-[1fr_10rem]">
                  <Field label={t('Image für die Installation')}><Input value={gem.install.image} onChange={(e) => update({ install: { ...gem.install!, image: e.target.value.trim() } })} className={mono} /></Field>
                  <Field label="Shell">
                    <Select value={gem.install.entrypoint} onChange={(e) => update({ install: { ...gem.install!, entrypoint: e.target.value } })}>
                      {['bash', 'ash', 'sh'].map((s) => <option key={s}>{s}</option>)}
                    </Select>
                  </Field>
                </div>
                <Field label={t('Skript')}><Textarea rows={14} value={gem.install.script} onChange={(e) => update({ install: { ...gem.install!, script: e.target.value } })} className={mono} spellCheck={false} /></Field>
              </>
            ) : (
              <p className="text-sm text-muted">{t('Ohne Skript: Der Server startet mit leerem Ordner – Dateien kommen per Dateimanager oder SFTP.')}</p>
            )}
          </Section>

          <Section
            title={t('Updates beim Start')}
            subtitle={t('Läuft vor jedem Start kurz im Serverordner und lädt neue Versionen. Kunden können es pro Server ausschalten (Standard: an). Schlägt es fehl, startet der Server mit der bisherigen Version.')}
          >
            <div className="grid gap-2 sm:grid-cols-3">
              {([
                ['off', t('Keine Updates'), t('Neue Versionen nur über „Neu installieren“.')],
                ['install', t('Installationsskript erneut'), t('Gut, wenn es nur Spieldateien lädt und Einstellungen nicht überschreibt.')],
                ['own', t('Eigenes Update-Skript'), t('Prüft selbst, ob es etwas Neues gibt – am schnellsten.')],
              ] as const).map(([mode, title, text]) => {
                const current = !gem.update ? 'off' : gem.update.script !== undefined ? 'own' : 'install'
                const disabled = mode === 'install' && !gem.install
                return (
                  <button
                    key={mode}
                    type="button"
                    disabled={disabled}
                    onClick={() => update({ update: mode === 'off' ? null : mode === 'install' ? {} : { script: gem.update?.script ?? UPDATE_EXAMPLE } })}
                    className={cx('rounded-lg border px-3 py-2.5 text-left text-sm disabled:opacity-40', current === mode ? 'border-accent bg-accent/10' : 'border-line hover:border-accent/40')}
                  >
                    <span className="block font-medium">{title}</span>
                    <span className="block text-xs text-muted">{disabled ? t('Braucht ein Installationsskript.') : text}</span>
                  </button>
                )
              })}
            </div>
            {gem.update?.script !== undefined && gem.update && (
              <>
                <div className="grid gap-4 md:grid-cols-[1fr_10rem]">
                  <Field label={t('Image für das Update')} hint={gem.install ? t('Leer = wie bei der Installation ({image})', { image: gem.install.image }) : t('Leer = Laufzeit-Image des Servers')}>
                    <Input value={gem.update.image ?? ''} onChange={(e) => update({ update: { ...gem.update!, image: e.target.value.trim() || undefined } })} className={mono} placeholder={gem.install?.image ?? ''} />
                  </Field>
                  <Field label="Shell">
                    <Select value={gem.update.entrypoint ?? ''} onChange={(e) => update({ update: { ...gem.update!, entrypoint: e.target.value || undefined } })}>
                      <option value="">{gem.install ? t('wie Installation ({shell})', { shell: gem.install.entrypoint }) : 'sh'}</option>
                      {['bash', 'ash', 'sh'].map((s) => <option key={s}>{s}</option>)}
                    </Select>
                  </Field>
                </div>
                <Field label={t('Update-Skript')} hint={t('Variablen des Servers sind verfügbar (z. B. $MINECRAFT_VERSION), dazu NEXO_UPDATE=1.')}>
                  <Textarea rows={12} value={gem.update.script} onChange={(e) => update({ update: { ...gem.update!, script: e.target.value } })} className={mono} spellCheck={false} />
                </Field>
              </>
            )}
          </Section>

          <Section
            title={t('Versionen & Laufzeit')}
            subtitle={t('Optional: Welche Images zu welcher Spielversion passen (mehrere möglich). Für Minecraft gelten ohne Angabe eingebaute Regeln.')}
            actions={
              <label className="flex items-center gap-2 text-sm">
                <input type="checkbox" checked={!!gem.compat} onChange={(e) => update({ compat: e.target.checked ? { variable: gem.variables[0]?.env ?? '', rules: [] } : null })} className="accent-accent" /> {t('Eigene Regeln')}
              </label>
            }
          >
            {gem.compat ? (
              <>
                <Field label={t('Variable mit der Spielversion')}>
                  <Select value={gem.compat.variable} onChange={(e) => update({ compat: { ...gem.compat!, variable: e.target.value } })}>
                    {gem.variables.map((v) => <option key={v.env} value={v.env}>{v.name || v.env} ({v.env})</option>)}
                  </Select>
                </Field>
                {gem.compat.rules.map((r, i) => {
                  const setRule = (patch: Partial<Rule>) => update({ compat: { ...gem.compat!, rules: gem.compat!.rules.map((x, j) => (j === i ? { ...x, ...patch } : x)) } })
                  return (
                    <div key={i} className="space-y-3 rounded-lg border border-line p-4">
                      <div className="flex flex-wrap items-end gap-2">
                        <Field label={t('Von Version')}><Input value={r.from ?? ''} onChange={(e) => setRule({ from: e.target.value || null })} placeholder={t('leer = ältere')} className="!w-32" /></Field>
                        <Field label={t('Bis Version')}><Input value={r.to ?? ''} onChange={(e) => setRule({ to: e.target.value || null })} placeholder={t('leer = neuere')} className="!w-32" /></Field>
                        <Field label={t('Empfohlen')}>
                          <Select value={r.recommended ?? ''} onChange={(e) => setRule({ recommended: e.target.value || null })}>
                            <option value="">–</option>
                            {r.images.map((im) => <option key={im} value={im}>{gem.images.find((x) => x.image === im)?.label ?? im}</option>)}
                          </Select>
                        </Field>
                        <Button variant="ghost" onClick={() => update({ compat: { ...gem.compat!, rules: gem.compat!.rules.filter((_, j) => j !== i) } })} aria-label={t('Regel entfernen')}><Trash2 className="size-4" /></Button>
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {gem.images.map((im) => {
                          const on = r.images.includes(im.image)
                          return (
                            <button key={im.image} onClick={() => setRule({ images: on ? r.images.filter((x) => x !== im.image) : [...r.images, im.image], recommended: on && r.recommended === im.image ? null : r.recommended })}
                              className={cx('rounded-full border px-2.5 py-1 text-xs', on ? 'border-accent bg-accent/10 text-accent' : 'border-line text-muted hover:text-fg')}>
                              {im.label || im.image}
                            </button>
                          )
                        })}
                      </div>
                    </div>
                  )
                })}
                <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => update({ compat: { ...gem.compat!, rules: [...gem.compat!.rules, { from: null, to: null, images: [], recommended: null }] } })}>{t('Regel')}</Button>
              </>
            ) : (
              <p className="text-sm text-muted">{t('Ohne eigene Regeln sind alle Images frei wählbar.')}</p>
            )}
          </Section>

          <Section
            title={t('Steam Workshop')}
            subtitle={t('Optional: Kunden fügen Mods per Workshop-Link oder Sammlung hinzu.')}
            actions={
              <label className="flex items-center gap-2 text-sm">
                <input type="checkbox" checked={!!gem.workshop} onChange={(e) => update({ workshop: e.target.checked ? { app_id: 0, download: 'steamcmd', target: 'mods/{id}' } : null })} className="accent-accent" /> {t('Workshop anbieten')}
              </label>
            }
          >
            {gem.workshop ? (() => {
              const w = gem.workshop
              const setW = (patch: Partial<Workshop>) => update({ workshop: { ...w, ...patch } })
              return (
                <>
                  <div className="grid gap-4 md:grid-cols-2">
                    <Field label={t('Steam-App-ID des Workshops')} hint={t('Die App des Spiels, nicht des Servers – z. B. 107410 (Arma 3), 221100 (DayZ), 4000 (Garry\'s Mod), 346110 (ARK)')}>
                      <Input type="number" min={1} value={w.app_id || ''} onChange={(e) => setW({ app_id: Number(e.target.value) })} />
                    </Field>
                    <Field label={t('Wer lädt die Mods?')}>
                      <Select value={w.download} onChange={(e) => setW({ download: e.target.value as Workshop['download'] })}>
                        <option value="steamcmd">{t('Das Panel per SteamCMD (in den Serverordner)')}</option>
                        <option value="server">{t('Das Spiel selbst beim Start (Panel pflegt nur die Liste)')}</option>
                      </Select>
                    </Field>
                  </div>
                  {w.download === 'steamcmd' && (
                    <div className="grid gap-4 md:grid-cols-2">
                      <Field label={t('Zielordner je Mod')} hint={t('Relativ zum Serverordner, mit {id} oder {name} – z. B. @{name} (Arma/DayZ) oder mods/{id}')}>
                        <Input value={w.target ?? ''} onChange={(e) => setW({ target: e.target.value })} className={mono} placeholder="@{name}" />
                      </Field>
                      <Field label={t('Schlüssel (.bikey) kopieren nach')} hint={t('Optional, z. B. keys (Arma/DayZ)')}>
                        <Input value={w.keys_dir ?? ''} onChange={(e) => setW({ keys_dir: e.target.value || undefined })} className={mono} placeholder="keys" />
                      </Field>
                    </div>
                  )}
                  <div className="grid gap-4 md:grid-cols-3">
                    <Field label={t('Variable für die Mod-Liste')} hint={w.download === 'server' ? t('Pflicht – z. B. MODS oder WORKSHOP_IDS') : t('Optional')}>
                      <Select value={w.variable ?? ''} onChange={(e) => setW({ variable: e.target.value || undefined })}>
                        <option value="">–</option>
                        {gem.variables.map((v) => <option key={v.env} value={v.env}>{v.name || v.env} ({v.env})</option>)}
                      </Select>
                    </Field>
                    <Field label={t('Eintrag je Mod')} hint={t('Standard {id}; z. B. @{name}')}>
                      <Input value={w.entry ?? ''} onChange={(e) => setW({ entry: e.target.value || undefined })} className={mono} placeholder="{id}" />
                    </Field>
                    <Field label={t('Trennzeichen')} hint={t('Standard ,')}>
                      <Input value={w.separator ?? ''} maxLength={3} onChange={(e) => setW({ separator: e.target.value || undefined })} className={mono} placeholder="," />
                    </Field>
                  </div>
                  <div className="flex flex-wrap gap-x-6 gap-y-2 text-sm">
                    {w.download === 'steamcmd' && (
                      <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={!!w.lowercase} onChange={(e) => setW({ lowercase: e.target.checked || undefined })} /> {t('Dateinamen klein schreiben (Arma/DayZ unter Linux)')}</label>
                    )}
                    {w.download === 'steamcmd' && (
                      <label className="flex items-center gap-2"><input type="checkbox" className="accent-accent" checked={!!w.login} onChange={(e) => setW({ login: e.target.checked || undefined })} /> {t('Steam-Konto nötig (STEAM_USER/STEAM_PASS des Servers)')}</label>
                    )}
                  </div>
                </>
              )
            })() : (
              <p className="text-sm text-muted">{t('Ohne Workshop zeigt „Plugins & Mods“ die übrigen Quellen des Spiels.')}</p>
            )}
          </Section>

          <Section title={t('Server aufteilen')} subtitle={t('Kunden mit freigeschaltetem Aufteilen können aus ihrem Paket weitere Server anlegen.')}>
            <div className="grid items-end gap-4 md:grid-cols-2">
              <label className="flex items-center gap-2 text-sm">
                <input type="checkbox" className="accent-accent" checked={gem.split !== false} onChange={(e) => update({ split: e.target.checked ? null : false })} />
                {t('Als Unterserver wählbar (aus bei Gems, die nicht eigenständig laufen)')}
              </label>
              <Field label={t('Mindest-RAM (MB)')} hint={t('Optional – darunter kann kein Unterserver mit diesem Spiel angelegt werden')}>
                <Input type="number" min={128} value={gem.min_memory_mb ?? ''} onChange={(e) => update({ min_memory_mb: e.target.value ? Number(e.target.value) : null })} placeholder="128" />
              </Field>
            </div>
          </Section>

          <div className="flex justify-end gap-2">
            {!isNew && <Button variant="secondary" icon={<Download className="size-4" />} onClick={() => downloadGem(gem.name, gem)}>{t('Exportieren')}</Button>}
            <Button icon={<Save className="size-4" />} loading={busy} onClick={save}>{t('Speichern')}</Button>
          </div>
        </div>
      )}
    </>
  )
}
