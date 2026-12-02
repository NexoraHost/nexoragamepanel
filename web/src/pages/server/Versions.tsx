import { useEffect, useState } from 'react'
import { ArrowRightLeft, Coffee } from 'lucide-react'
import { api, type Compat, type ServerDetail, type ServerState } from '../../api'
import { Alert, Button, Card, CardHeader, Field, Input, cx } from '../../components/ui'
import { t } from '../../i18n'

/** Kennzeichnung eines Images für eine Spielversion: empfohlen / passt / passt nicht. */
function fit(image: string, c: Compat | null | undefined) {
  if (!c || !c.known) return null
  if (c.recommended === image) return { label: t('empfohlen'), cls: 'bg-ok/10 text-ok', bad: false }
  if (c.allowed.includes(image)) return { label: t('passt'), cls: 'bg-accent/10 text-accent', bad: false }
  return { label: t('passt nicht'), cls: 'bg-warn/10 text-warn', bad: true }
}

function ImageChoice({ images, value, onChange, compat, current }: { images: { label: string; image: string }[]; value: string; onChange: (v: string) => void; compat?: Compat | null; current: string }) {
  return (
    <div className="grid gap-2 sm:grid-cols-2">
      {images.map((i) => {
        const f = fit(i.image, compat)
        return (
          <button
            key={i.image}
            type="button"
            onClick={() => onChange(i.image)}
            className={cx('flex items-center justify-between gap-2 rounded-lg border px-3 py-2.5 text-left text-sm', value === i.image ? 'border-accent bg-accent/10' : 'border-line hover:border-accent/40')}
          >
            <span className="min-w-0">
              <span className="block truncate font-medium">{i.label}</span>
              {i.image === current && <span className="text-xs text-muted">{t('aktuell|Version')}</span>}
            </span>
            {f && <span className={cx('shrink-0 rounded-full px-2 py-0.5 text-xs', f.cls)}>{f.label}</span>}
          </button>
        )
      })}
    </div>
  )
}

/** Java-Version (bzw. Image) wechseln – wirkt beim nächsten Start. */
export function ImageCard({ server, reload }: { server: ServerDetail; reload: () => void }) {
  const [value, setValue] = useState(server.image)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const images = server.images ?? []
  if (images.length < 2) return null
  const compat = server.compat
  const f = fit(value, compat)

  async function save() {
    setBusy(true)
    setMsg(null)
    try {
      const r = await api.put<{ warning: string | null }>(`/api/servers/${server.id}/image`, { image: value })
      setMsg(r.warning ? { kind: 'info', text: t(r.warning) } : { kind: 'ok', text: t('Gespeichert – wirkt beim nächsten Neustart.') })
      reload()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader
        title={<span className="flex items-center gap-2"><Coffee className="size-4 text-accent" /> {t('Java-Version / Laufzeit')}</span>}
        subtitle={compat?.known ? t('Passend zu Version {version} markiert – mehrere können funktionieren.', { version: compat.version }) : t('Welche Laufzeit der Server nutzt.')}
        actions={<Button onClick={save} loading={busy} disabled={value === server.image}>{t('Übernehmen')}</Button>}
      />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        <ImageChoice images={images} value={value} onChange={setValue} compat={compat} current={server.image} />
        {f?.bad && value !== server.image && (
          <Alert kind="info">{t('Laut Gem passt diese Version nicht zu {version}. Wenn du dir sicher bist (z. B. für bestimmte Mods), kannst du sie trotzdem nutzen.', { version: compat?.version })}</Alert>
        )}
      </div>
    </Card>
  )
}

/** Spielversion wechseln: passende Java-Version vorschlagen, dann neu installieren (Daten bleiben). */
export function VersionCard({ server, state, reload }: { server: ServerDetail; state: ServerState; reload: () => void }) {
  const compat = server.compat
  const [version, setVersion] = useState(compat?.version ?? '')
  const [preview, setPreview] = useState<Compat | null>(compat ?? null)
  const [image, setImage] = useState(server.image)
  // Selbst gewählte Java-Version bleibt; sonst wird die Empfehlung vorausgewählt.
  const [manual, setManual] = useState(false)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)

  // Beim Tippen prüfen, welche Java-Versionen passen; Empfehlung vorauswählen.
  useEffect(() => {
    if (!compat) return
    const v = version.trim()
    if (!v) return
    const timer = setTimeout(() => {
      api
        .get<Compat | null>(`/api/servers/${server.id}/compat?version=${encodeURIComponent(v)}`)
        .then((c) => {
          setPreview(c)
          if (v === compat.version && !manual) setImage(server.image)
          else if (c?.known) setImage((cur) => (manual && c.allowed.includes(cur) ? cur : c.recommended ?? cur))
        })
        .catch(() => {})
    }, 250)
    return () => clearTimeout(timer)
  }, [version, compat, server.id, server.image, manual])

  if (!compat) return null
  const variable = server.variables.find((v) => v.env === compat.variable)
  if (variable && !variable.editable) return null
  const offline = state === 'offline'
  const f = fit(image, preview)
  const changed = version.trim() !== compat.version || image !== server.image

  async function apply() {
    const label = server.images?.find((i) => i.image === image)?.label ?? image
    const backup = (server.limits_extra?.backups ?? 0) > 0
    if (!confirm(`${t('Auf Version {version} mit {label} wechseln?', { version: version.trim(), label })}\n\n${t('Die neue Version wird installiert. Welten, Plugins und Einstellungen bleiben erhalten.')} ${backup ? t('Vorher wird automatisch ein Backup erstellt.') : t('Wichtige Daten bitte vorher sichern.')}`)) return
    setBusy(true)
    setMsg(null)
    try {
      const r = await api.post<{ warning: string | null; backup?: boolean }>(`/api/servers/${server.id}/version`, { version: version.trim(), image })
      setMsg({ kind: r.warning ? 'info' : 'ok', text: `${r.backup ? t('Backup und Installation laufen – Fortschritt siehst du in der Konsole.') : t('Installation läuft – Fortschritt siehst du in der Konsole.')}${r.warning ? ` ${t(r.warning)}` : ''}` })
      reload()
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader
        title={<span className="flex items-center gap-2"><ArrowRightLeft className="size-4 text-accent" /> {t('Version wechseln')}</span>}
        subtitle={`${t('Aktuell: {version}', { version: compat.version || '–' })}${variable ? ` · ${variable.name}` : ''}`}
      />
      <div className="space-y-4 p-5">
        {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
        <Field label={t('Neue Version')} hint={variable?.description || t('z. B. 1.21.4 oder latest')}>
          <Input value={version} onChange={(e) => setVersion(e.target.value)} placeholder={t('z. B. 1.21.4')} maxLength={64} />
        </Field>
        {(server.images?.length ?? 0) > 1 && (
          <div>
            <p className="mb-2 text-sm font-medium">{t('Java-Version dazu')}</p>
            <ImageChoice images={server.images ?? []} value={image} onChange={(v) => (setImage(v), setManual(true))} compat={preview} current={server.image} />
            {preview && !preview.known && version.trim() && <p className="mt-2 text-xs text-muted">{t('Diese Version kennt das Gem nicht – bitte selbst die passende Java-Version wählen.')}</p>}
            {f?.bad && <p className="mt-2 text-xs text-warn">{t('Laut Gem passt diese Java-Version nicht zu {version} – der Server startet damit wahrscheinlich nicht.', { version: preview?.version })}</p>}
          </div>
        )}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p className="text-xs text-muted">{offline ? t('Welten, Plugins und Einstellungen bleiben erhalten.') : t('Zum Wechseln den Server zuerst stoppen.')}</p>
          <Button onClick={apply} loading={busy} disabled={!offline || !changed || !version.trim() || server.suspended}>{t('Version wechseln & installieren')}</Button>
        </div>
      </div>
    </Card>
  )
}
