import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Check, Download, ExternalLink, ImageUp, LayoutGrid, Link2, List, Maximize2, Minimize2, Monitor, Plus, RotateCcw, Save, Smartphone, Trash2, TriangleAlert, Upload } from 'lucide-react'
import { api, type ServerSummary } from '../../api'
import {
  COLOR_KEYS, PRESETS, STYLE_KEYS, contrast, onColor, shiftedColor, useBranding,
  type BrandSettings, type Branding, type Home, type PreviewMessage, type ThemeStyle,
} from '../../branding'
import { Alert, Button, Card, Field, Input, PageHeader, Spinner, Switch, Textarea, cx } from '../../components/ui'
import { LoginBackdrop, LoginCard } from '../Login'
import { NAV_ICON_LABELS, NAV_ICONS } from '../../components/Layout'
import { BlockList, withVideoIds } from './Pages'
import { locale, t } from '../../i18n'

const COLOR_LABELS: Record<string, string> = {
  bg: t('Hintergrund'),
  surface: t('Flächen'),
  'surface-2': t('Flächen (hervorgehoben)'),
  line: t('Linien'),
  fg: t('Text'),
  muted: t('Text (gedämpft)'),
  accent: t('Akzent'),
  ok: t('Erfolg'),
  warn: t('Warnung'),
  bad: t('Fehler'),
}

const DEFAULT_HOME: Home = { blocks_top: [], blocks_bottom: [], server_list: true, server_view: 'grid', title: '' }

// ------------------------------------------------------------------ Bausteine der Seite ---

function Segmented<T extends string>({ value, options, onChange }: { value: T; options: { value: T; label: ReactNode }[]; onChange: (v: T) => void }) {
  return (
    <div className="inline-flex flex-wrap gap-1 rounded-lg border border-line bg-bg p-1">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          onClick={() => onChange(o.value)}
          className={cx('rounded-md px-3 py-1.5 text-sm transition-colors', value === o.value ? 'bg-accent text-on-accent' : 'text-muted hover:text-fg')}
        >
          {o.label}
        </button>
      ))}
    </div>
  )
}

/** Auswahl mit kleinem Vorschaubild je Möglichkeit. */
function Tiles<T extends string>({ value, options, onChange, cols = 2 }: { value: T; options: { value: T; label: string; hint?: string; sample: ReactNode }[]; onChange: (v: T) => void; cols?: 2 | 3 | 4 }) {
  return (
    <div className={cx('grid gap-2', cols === 2 ? 'grid-cols-2' : cols === 3 ? 'grid-cols-3' : 'grid-cols-2 sm:grid-cols-4')}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          onClick={() => onChange(o.value)}
          title={o.hint}
          className={cx('relative overflow-hidden rounded-lg border-2 text-left transition-colors', value === o.value ? 'border-accent' : 'border-line hover:border-muted/50')}
        >
          <div className="grid h-16 place-items-center overflow-hidden bg-bg p-2">{o.sample}</div>
          {/* Häkchen als Ecke oben rechts – neben dem Namen wurde es bei schmalen Kacheln abgeschnitten */}
          {value === o.value && <span className="absolute right-1 top-1 grid size-4 place-items-center rounded-full bg-accent text-on-accent"><Check className="size-3" /></span>}
          <div className="bg-surface-2 px-2.5 py-1.5 text-xs">
            <span className="block truncate font-medium">{o.label}</span>
          </div>
        </button>
      ))}
    </div>
  )
}

function Section({ title, hint, children }: { title: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="space-y-2.5">
      <div>
        <p className="text-sm font-medium">{title}</p>
        {hint && <p className="text-xs text-muted">{hint}</p>}
      </div>
      {children}
    </div>
  )
}

function ColorInput({ label, value, onChange }: { label: string; value: string; onChange: (v: string) => void }) {
  const [text, setText] = useState(value)
  useEffect(() => setText(value), [value])
  return (
    <label className="flex items-center gap-3">
      <input type="color" value={value} onChange={(e) => onChange(e.target.value)} className="size-9 shrink-0 cursor-pointer rounded-md border border-line bg-transparent p-0.5" aria-label={label} />
      <span className="min-w-0 flex-1">
        <span className="block text-sm">{label}</span>
        <input
          value={text}
          onChange={(e) => {
            setText(e.target.value)
            if (/^#[0-9a-fA-F]{6}$/.test(e.target.value)) onChange(e.target.value.toLowerCase())
          }}
          className="w-24 bg-transparent font-mono text-xs text-muted focus:text-fg focus:outline-none"
          aria-label={`${label} (Hex)`}
        />
      </span>
    </label>
  )
}

type AssetKind = 'logo' | 'logo_light' | 'icon' | 'login_logo' | 'welcome' | 'favicon' | 'background' | 'app_background'

function AssetUpload({ kind, label, hint, url, onChange }: { kind: AssetKind; label: string; hint: string; url: string | null | undefined; onChange: (b: Branding) => void }) {
  const input = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  async function upload(file: File | undefined) {
    if (!file) return
    setBusy(true)
    setError('')
    try {
      const res = await fetch(`/api/admin/branding/${kind}`, { method: 'PUT', headers: { 'x-nexo-request': '1', 'content-type': 'application/octet-stream' }, body: file })
      const data = await res.json()
      if (!res.ok) throw new Error(data.error ?? t('Upload fehlgeschlagen'))
      onChange(data)
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
      if (input.current) input.current.value = ''
    }
  }
  async function remove() {
    onChange(await api.del<Branding>(`/api/admin/branding/${kind}`))
  }
  return (
    <div>
      <p className="mb-1.5 text-sm font-medium">{label}</p>
      <div className="flex items-center gap-3">
        <div className="grid size-14 shrink-0 place-items-center overflow-hidden rounded-lg border border-dashed border-line bg-bg">
          {url ? <img src={url} alt="" className="max-h-12 max-w-12 object-contain" /> : <ImageUp className="size-5 text-muted" />}
        </div>
        <div className="flex flex-wrap gap-2">
          <Button type="button" variant="secondary" loading={busy} onClick={() => input.current?.click()}>{url ? t('Ersetzen') : t('Hochladen')}</Button>
          {url && <Button type="button" variant="ghost" onClick={remove} aria-label={t('{label} entfernen', { label })}><Trash2 className="size-4" /></Button>}
        </div>
        <input ref={input} type="file" accept="image/png,image/jpeg,image/webp,image/svg+xml,image/x-icon" hidden onChange={(e) => upload(e.target.files?.[0])} />
      </div>
      <p className="mt-1.5 text-xs text-muted">{hint}</p>
      {error && <div className="mt-2"><Alert>{error}</Alert></div>}
    </div>
  )
}

const LINK_SUGGESTIONS = [t('Impressum'), t('Datenschutz'), 'Support', 'Discord', 'Status']

// ------------------------------------------------------------------ Live-Vorschau ---

type PreviewPage = 'home' | 'server' | 'admin' | 'login'

/** Vorschau des echten Panels in einem Rahmen; der Entwurf wird per postMessage hineingereicht. */
function LivePreview({ branding, draft, page, setPage }: { branding: Branding; draft: BrandSettings; page: PreviewPage; setPage: (p: PreviewPage) => void }) {
  const [device, setDevice] = useState<'desktop' | 'mobile'>('desktop')
  const [big, setBig] = useState(false)
  const [serverId, setServerId] = useState<string | null>(null)
  const frame = useRef<HTMLIFrameElement>(null)
  const box = useRef<HTMLDivElement>(null)
  const [boxWidth, setBoxWidth] = useState(600)

  useEffect(() => {
    api.get<ServerSummary[]>('/api/servers').then((s) => setServerId(s[0]?.id ?? null)).catch(() => {})
  }, [])
  useEffect(() => {
    const el = box.current
    if (!el) return
    const ro = new ResizeObserver(() => setBoxWidth(el.clientWidth))
    ro.observe(el)
    return () => ro.disconnect()
  }, [big])
  useEffect(() => {
    if (!big) return
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setBig(false)
    window.addEventListener('keydown', esc)
    return () => window.removeEventListener('keydown', esc)
  }, [big])

  const message = useMemo<PreviewMessage>(() => {
    const home = draft.home ?? DEFAULT_HOME
    return { type: 'nexo:preview', branding: { ...branding, settings: draft }, home: { ...home, blocks_top: withVideoIds(home.blocks_top), blocks_bottom: withVideoIds(home.blocks_bottom) } }
  }, [branding, draft])
  const send = useCallback(() => frame.current?.contentWindow?.postMessage(message, window.location.origin), [message])
  useEffect(send, [send])
  // Das Vorschau-Fenster meldet sich, sobald es bereit ist (auch nach Navigation darin).
  useEffect(() => {
    const on = (e: MessageEvent) => {
      if (e.origin === window.location.origin && e.source === frame.current?.contentWindow && e.data?.type === 'nexo:preview-ready') send()
    }
    window.addEventListener('message', on)
    return () => window.removeEventListener('message', on)
  }, [send])

  const src = page === 'server' && serverId ? `/server/${serverId}` : page === 'admin' ? '/admin' : '/'
  const [w, h] = device === 'desktop' ? [1280, big ? 800 : 900] : [390, 780]
  const maxH = big ? window.innerHeight - 140 : Infinity
  const scale = Math.min(1, boxWidth / w, maxH / h)

  const view = (
    <div className={cx('space-y-3', big && 'fixed inset-0 z-[100] overflow-auto bg-bg/95 p-4 backdrop-blur sm:p-8')}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Segmented<PreviewPage>
          value={page}
          onChange={setPage}
          options={[
            { value: 'home', label: t('Startseite') },
            ...(serverId ? [{ value: 'server' as const, label: t('Server') }] : []),
            { value: 'admin', label: t('Verwaltung') },
            { value: 'login', label: t('Login') },
          ]}
        />
        <div className="flex items-center gap-1">
          {page !== 'login' && (
            <Segmented value={device} onChange={setDevice} options={[{ value: 'desktop', label: <Monitor className="size-4" aria-label={t('Desktop')} /> }, { value: 'mobile', label: <Smartphone className="size-4" aria-label={t('Handy')} /> }]} />
          )}
          <Button variant="secondary" icon={big ? <Minimize2 className="size-4" /> : <Maximize2 className="size-4" />} onClick={() => setBig(!big)}>{big ? t('Schließen') : t('Groß')}</Button>
        </div>
      </div>
      <div ref={box} className="relative overflow-hidden rounded-xl border border-line bg-bg">
        {page === 'login' ? (
          <div className="relative flex h-[560px] items-center justify-center overflow-hidden">
            <LoginBackdrop branding={{ ...branding, settings: draft }} />
            <div className="pointer-events-none origin-center scale-[0.85]"><LoginCard preview /></div>
          </div>
        ) : (
          <div style={{ height: h * scale }} className={cx((device === 'mobile' || big) && 'flex justify-center')}>
            <iframe
              ref={frame}
              key={src}
              src={src}
              title={t('Live-Vorschau')}
              onLoad={send}
              style={{ width: w, height: h, flexShrink: 0, transform: `scale(${scale})`, transformOrigin: device === 'mobile' || big ? 'top center' : 'top left' }}
              className="border-0 bg-bg"
            />
          </div>
        )}
      </div>
      <p className="text-xs text-muted">{t('Echte Seiten deines Panels mit deinem Entwurf – du kannst darin klicken. Gespeichert wird erst mit „Speichern“.')}</p>
    </div>
  )
  // Großansicht direkt unter <body>, damit keine Kopfleiste darüber liegt.
  return big ? createPortal(view, document.body) : view
}

// ------------------------------------------------------------------ Themes ---

type ThemeFile = { id?: string; name: string; author?: string; description?: string; style: ThemeStyle }

function pickStyle(s: BrandSettings): ThemeStyle {
  const out: Record<string, unknown> = {}
  for (const k of STYLE_KEYS) out[k] = s[k]
  return out as ThemeStyle
}

function ThemeCard({ theme, active, onPick }: { theme: ThemeFile; active: boolean; onPick: () => void }) {
  const c = theme.style.colors ?? {}
  const accent = c.accent ?? '#a855f7'
  const accent2 = theme.style.accent2 || shiftedColor(accent)
  const grad = theme.style.button_style === 'gradient'
  const tags = [
    theme.style.theme === 'light' ? t('hell') : t('dunkel'),
    theme.style.card_style === 'glass' && t('Glas'),
    theme.style.app_background && theme.style.app_background !== 'plain' && t('Hintergrund'),
    theme.style.header_style && ['accent', 'gradient'].includes(theme.style.header_style) && t('farbiges Menü'),
  ].filter(Boolean) as string[]
  return (
    <button type="button" onClick={onPick} className={cx('overflow-hidden rounded-xl border-2 text-left transition-colors', active ? 'border-accent' : 'border-line hover:border-muted/50')}>
      <div className="flex h-24 gap-2 p-2.5" style={{ background: theme.style.app_background === 'gradient' ? `radial-gradient(120px 80px at 10% 0%, ${accent}40, transparent), radial-gradient(120px 80px at 100% 0%, ${accent2}30, transparent), ${c.bg}` : c.bg }}>
        <div className="w-10 rounded-md" style={{ background: ['accent', 'gradient'].includes(theme.style.header_style ?? '') ? `linear-gradient(180deg, ${accent}, ${theme.style.header_style === 'gradient' ? accent2 : accent})` : c.surface, border: `1px solid ${c.line}` }} />
        <div className="flex flex-1 flex-col gap-1.5">
          <div className="flex-1 rounded-md p-1.5" style={{ background: theme.style.card_style === 'glass' ? `${c.surface}a0` : c.surface, border: theme.style.card_style === 'bordered' || theme.style.card_style === 'glass' ? `1px solid ${c.line}` : '1px solid transparent', boxShadow: theme.style.card_style === 'elevated' ? '0 6px 14px -6px rgb(0 0 0 / .5)' : undefined }}>
            <div className="h-1.5 w-2/3 rounded-full" style={{ background: c.fg, opacity: 0.85 }} />
            <div className="mt-1 h-1.5 w-1/3 rounded-full" style={{ background: c.muted }} />
          </div>
          <div className="h-4 w-14 self-end" style={{ background: grad ? `linear-gradient(135deg, ${accent}, ${accent2})` : theme.style.button_style === 'outline' ? 'transparent' : accent, boxShadow: theme.style.button_style === 'outline' ? `inset 0 0 0 1.5px ${accent}` : undefined, borderRadius: theme.style.button_shape === 'pill' ? 999 : 4 }} />
        </div>
      </div>
      <div className="space-y-1 bg-surface-2 px-3 py-2">
        <div className="flex items-center justify-between gap-2 text-sm font-medium">{theme.name}{active && <Check className="size-4 text-accent" />}</div>
        {theme.description && <p className="line-clamp-2 text-xs text-muted">{t(theme.description)}</p>}
        <div className="flex flex-wrap gap-1">{tags.map((x) => <span key={x} className="rounded bg-bg px-1.5 py-0.5 text-[10px] text-muted">{x}</span>)}</div>
      </div>
    </button>
  )
}

function ThemesTab({ draft, branding, apply, setMsg }: { draft: BrandSettings; branding: Branding; apply: (s: ThemeStyle) => void; setMsg: (m: { kind: 'ok' | 'error'; text: string }) => void }) {
  const [themes, setThemes] = useState<ThemeFile[] | null>(null)
  const file = useRef<HTMLInputElement>(null)
  useEffect(() => {
    api.get<ThemeFile[]>('/api/admin/branding/themes').then(setThemes).catch(() => setThemes([]))
  }, [])

  /** Bilder gehören nicht zum Theme – ohne eigenes Bild auf Verlauf ausweichen. */
  function usable(style: ThemeStyle): ThemeStyle {
    const s = { ...style }
    if (s.app_background === 'image' && !branding.app_background_url) s.app_background = 'gradient'
    if (s.login_background === 'image' && !branding.background_url) s.login_background = 'gradient'
    return s
  }

  function exportTheme() {
    const data: ThemeFile = { name: t('{name} Design', { name: draft.name }), author: draft.name, description: '', style: pickStyle(draft) }
    const blob = new Blob([JSON.stringify({ format: 'nexoragamepanel-theme/v1', ...data }, null, 2) + '\n'], { type: 'application/json' })
    const a = Object.assign(document.createElement('a'), { href: URL.createObjectURL(blob), download: `${draft.name.toLowerCase().replace(/[^a-z0-9]+/g, '-') || 'design'}.theme.json` })
    a.click()
    URL.revokeObjectURL(a.href)
  }

  async function importTheme(f: File | undefined) {
    if (!f) return
    try {
      if (f.size > 100_000) throw new Error(t('Datei zu groß'))
      const raw = JSON.parse(await f.text())
      const style = (raw?.style ?? raw) as Record<string, unknown>
      const picked: Record<string, unknown> = {}
      for (const k of STYLE_KEYS) if (k in style) picked[k] = style[k]
      if (!Object.keys(picked).length) throw new Error(t('Keine Design-Datei'))
      apply(usable(picked as ThemeStyle))
      setMsg({ kind: 'ok', text: t('„{name}“ übernommen – sieh dir die Vorschau an und speichere.', { name: String(raw?.name ?? f.name) }) })
    } catch (e) {
      setMsg({ kind: 'error', text: t('Datei konnte nicht gelesen werden: {e}', { e: (e as Error).message }) })
    } finally {
      if (file.current) file.current.value = ''
    }
  }

  return (
    <div className="space-y-5">
      <Section title={t('Fertige Designs')} hint={t('Ein Klick übernimmt Farben und Stil. Name, Logos, Texte und Startseite bleiben, wie sie sind.')}>
        {!themes ? <Spinner /> : (
          <div className="grid gap-3 sm:grid-cols-2">
            {themes.map((th) => <ThemeCard key={th.id ?? th.name} theme={th} active={draft.preset === th.style.preset} onPick={() => apply(usable(th.style))} />)}
          </div>
        )}
      </Section>
      <Section title={t('Design teilen')} hint={t('Als Datei sichern, auf einem anderen Panel einspielen – oder im GitHub-Repo unter themes/ für alle einreichen.')}>
        <div className="flex flex-wrap gap-2">
          <Button variant="secondary" icon={<Download className="size-4" />} onClick={exportTheme}>{t('Exportieren')}</Button>
          <Button variant="secondary" icon={<Upload className="size-4" />} onClick={() => file.current?.click()}>{t('Aus Datei laden')}</Button>
          <a href="https://github.com/nexorahost/nexoragamepanel/tree/main/themes" target="_blank" rel="noreferrer"><Button variant="ghost" icon={<ExternalLink className="size-4" />}>{t('Themes auf GitHub')}</Button></a>
          <input ref={file} type="file" accept="application/json,.json" hidden onChange={(e) => importTheme(e.target.files?.[0])} />
        </div>
      </Section>
    </div>
  )
}

// ------------------------------------------------------------------ Seite ---

type Tab = 'themes' | 'colors' | 'style' | 'brand' | 'nav' | 'home' | 'login' | 'more'
const TABS: { id: Tab; label: string; page?: PreviewPage }[] = [
  { id: 'themes', label: t('Designs') },
  { id: 'colors', label: t('Farben') },
  { id: 'style', label: t('Stil') },
  { id: 'brand', label: t('Marke') },
  { id: 'nav', label: t('Menü') },
  { id: 'home', label: t('Startseite'), page: 'home' },
  { id: 'login', label: t('Login'), page: 'login' },
  { id: 'more', label: t('Mehr') },
]

export default function Design() {
  const { set: setGlobal } = useBranding()
  const [branding, setBranding] = useState<Branding | null>(null)
  const [saved, setSaved] = useState<BrandSettings | null>(null)
  const [draft, setDraft] = useState<BrandSettings | null>(null)
  const [tab, setTab] = useState<Tab>('themes')
  const [page, setPage] = useState<PreviewPage>('home')
  const [advanced, setAdvanced] = useState(false)
  const [openTop, setOpenTop] = useState<number | null>(null)
  const [openBottom, setOpenBottom] = useState<number | null>(null)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const [busy, setBusy] = useState(false)

  const adopt = useCallback((b: Branding) => {
    const s = { ...b.settings, home: b.settings.home ?? DEFAULT_HOME }
    setBranding(b)
    setSaved(s)
    setDraft(s)
  }, [])
  useEffect(() => {
    api.get<Branding>('/api/admin/branding').then(adopt).catch((e) => setMsg({ kind: 'error', text: e.message }))
  }, [adopt])

  if (!branding || !draft || !saved) return msg ? <Alert>{msg.text}</Alert> : <Spinner />

  const home = draft.home ?? DEFAULT_HOME
  const dirty = JSON.stringify(draft) !== JSON.stringify(saved)
  const update = (patch: Partial<BrandSettings>) => {
    setDraft({ ...draft, ...patch })
    setMsg(null)
  }
  const setHome = (patch: Partial<Home>) => update({ home: { ...home, ...patch } })
  const setColor = (k: string, v: string) => update({ colors: { ...draft.colors, [k]: v }, preset: 'custom' })
  const selectTab = (id: Tab) => {
    setTab(id)
    const p = TABS.find((x) => x.id === id)?.page
    if (p) setPage(p)
  }

  async function save() {
    setBusy(true)
    try {
      await api.put<Branding>('/api/admin/branding', draft)
      const b = await api.get<Branding>('/api/admin/branding')
      adopt(b)
      setGlobal(b)
      setMsg({ kind: 'ok', text: t('Design gespeichert – gilt ab sofort für alle Benutzer.') })
    } catch (e) {
      setMsg({ kind: 'error', text: (e as Error).message })
    } finally {
      setBusy(false)
    }
  }

  async function resetAll() {
    if (!confirm(t('Gesamtes Design inkl. Logo und Bilder auf den Standard zurücksetzen?'))) return
    await api.post<Branding>('/api/admin/branding/reset')
    const b = await api.get<Branding>('/api/admin/branding')
    adopt(b)
    setGlobal(b)
  }

  // Bilder werden sofort gespeichert; der Entwurf bleibt erhalten.
  const assetChanged = (b: Branding) => {
    setBranding({ ...b, settings: saved })
    setGlobal({ ...b, settings: saved })
  }

  const c = draft.colors
  const textContrast = contrast(c.fg, c.bg)
  const mutedContrast = contrast(c.muted, c.surface)
  const accent2Auto = !draft.accent2

  const box = (cls: string, extra?: React.CSSProperties) => <div className={cls} style={extra} />

  return (
    <>
      <PageHeader
        title={t('Design-Studio')}
        subtitle={t('Gestalte dein Panel – rechts siehst du sofort die echten Seiten mit deinem Entwurf.')}
        actions={<Button variant="ghost" icon={<RotateCcw className="size-4" />} onClick={resetAll}>{t('Standard')}</Button>}
      />
      {msg && <div className="mb-4"><Alert kind={msg.kind}>{msg.text}</Alert></div>}

      <div className="grid gap-6 xl:grid-cols-[380px_minmax(0,1fr)]">
        <div className="min-w-0 space-y-4">
          <div className="flex flex-wrap gap-1 rounded-lg border border-line bg-surface p-1">
            {TABS.map((x) => (
              <button key={x.id} type="button" onClick={() => selectTab(x.id)} className={cx('rounded-md px-2.5 py-1.5 text-sm transition-colors', tab === x.id ? 'bg-accent text-on-accent' : 'text-muted hover:bg-surface-2 hover:text-fg')}>
                {x.label}
              </button>
            ))}
          </div>

          <Card>
            <div className="space-y-6 p-5">
              {tab === 'themes' && <ThemesTab draft={draft} branding={branding} apply={(s) => update(s)} setMsg={setMsg} />}

              {tab === 'colors' && (
                <>
                  <Section title={t('Farbvorlagen')}>
                    <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
                      {PRESETS.map((p) => {
                        const active = draft.preset === p.id
                        return (
                          <button key={p.id} type="button" onClick={() => update({ colors: { ...p.colors }, theme: p.theme, preset: p.id })} className={cx('overflow-hidden rounded-lg border-2 text-left transition-colors', active ? 'border-accent' : 'border-line hover:border-muted/50')}>
                            <div className="flex h-12 items-end gap-1.5 p-2" style={{ background: p.colors.bg }}>
                              <div className="h-7 flex-1 rounded" style={{ background: p.colors.surface, border: `1px solid ${p.colors.line}` }} />
                              <div className="grid size-6 place-items-center rounded" style={{ background: p.colors.accent, color: onColor(p.colors.accent) }}>{active && <Check className="size-3.5" />}</div>
                            </div>
                            <div className="bg-surface-2 px-2 py-1 text-xs font-medium">{t(p.label)}</div>
                          </button>
                        )
                      })}
                    </div>
                  </Section>
                  <div className="grid gap-4 sm:grid-cols-2">
                    <ColorInput label={t('Akzentfarbe')} value={c.accent} onChange={(v) => setColor('accent', v)} />
                    <div>
                      <ColorInput label={t('Zweite Akzentfarbe')} value={draft.accent2 || shiftedColor(c.accent)} onChange={(v) => update({ accent2: v })} />
                      <label className="mt-1.5 flex items-center gap-2 text-xs text-muted">
                        <input type="checkbox" checked={accent2Auto} onChange={(e) => update({ accent2: e.target.checked ? '' : shiftedColor(c.accent) })} className="accent-accent" />
                        {t('Automatisch passend (für Verläufe)')}
                      </label>
                    </div>
                  </div>
                  <Section title={t('Grundton')}>
                    <Segmented value={draft.theme} onChange={(theme) => update({ theme })} options={[{ value: 'dark', label: t('Dunkel') }, { value: 'light', label: t('Hell') }]} />
                  </Section>
                  <label className="flex items-start gap-2 text-sm">
                    <input type="checkbox" checked={draft.theme_switch} onChange={(e) => update({ theme_switch: e.target.checked })} className="mt-0.5 accent-accent" />
                    <span>{t('Kunden dürfen zwischen hell und dunkel wechseln')}<span className="block text-xs text-muted">{t('Die zweite Variante nutzt neutrale Farben mit deiner Akzentfarbe. Die Wahl merkt sich jeder Browser.')}</span></span>
                  </label>
                  <button type="button" onClick={() => setAdvanced(!advanced)} className="text-sm text-accent hover:underline">{advanced ? t('Weniger Optionen') : t('Alle Farben einzeln anpassen')}</button>
                  {advanced && (
                    <div className="grid gap-4 rounded-lg border border-line bg-bg/50 p-4 sm:grid-cols-2">
                      {COLOR_KEYS.map((k) => <ColorInput key={k} label={COLOR_LABELS[k]} value={c[k]} onChange={(v) => setColor(k, v)} />)}
                    </div>
                  )}
                  {(textContrast < 4.5 || mutedContrast < 3) && (
                    <div className="flex items-start gap-2 rounded-lg border border-warn/30 bg-warn/10 px-3.5 py-2.5 text-sm text-warn">
                      <TriangleAlert className="mt-0.5 size-4 shrink-0" />
                      <span>{t('Geringer Kontrast ({ratio}:1 für Text) – manche Kunden können Inhalte schlecht lesen. Empfohlen sind mindestens 4,5:1.', { ratio: textContrast.toLocaleString(locale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }) })}</span>
                    </div>
                  )}
                </>
              )}

              {tab === 'style' && (
                <>
                  <Section title={t('Karten')}>
                    <Tiles
                      value={draft.card_style}
                      onChange={(card_style) => update({ card_style })}
                      cols={4}
                      options={[
                        { value: 'bordered', label: t('Rahmen'), sample: box('h-10 w-14 rounded border border-line bg-surface') },
                        { value: 'flat', label: t('Flach'), sample: box('h-10 w-14 rounded bg-surface') },
                        { value: 'elevated', label: t('Schatten'), sample: box('h-10 w-14 rounded bg-surface', { boxShadow: '0 8px 18px -6px rgb(0 0 0 / .55)' }) },
                        { value: 'glass', label: t('Glas'), sample: <div className="relative h-10 w-14"><div className="absolute left-1 top-1 size-6 rounded-full bg-accent/70" /><div className="absolute inset-0 rounded border border-fg/10 bg-surface/50 backdrop-blur-sm" /></div> },
                      ]}
                    />
                  </Section>
                  <Section title={t('Buttons')}>
                    <Tiles
                      value={draft.button_style}
                      onChange={(button_style) => update({ button_style })}
                      cols={4}
                      options={[
                        { value: 'solid', label: t('Voll'), sample: box('h-6 w-14 rounded bg-accent') },
                        { value: 'gradient', label: t('Verlauf'), sample: box('h-6 w-14 rounded', { background: 'linear-gradient(135deg, var(--color-accent), var(--color-accent-2))' }) },
                        { value: 'soft', label: t('Sanft'), sample: box('h-6 w-14 rounded bg-accent/20') },
                        { value: 'outline', label: t('Umriss'), sample: box('h-6 w-14 rounded border-2 border-accent') },
                      ]}
                    />
                    <Segmented value={draft.button_shape} onChange={(button_shape) => update({ button_shape })} options={[{ value: 'default', label: t('Wie die Ecken') }, { value: 'pill', label: t('Ganz rund') }]} />
                  </Section>
                  <Section title={t('Ecken')}>
                    <Segmented value={draft.radius} onChange={(radius) => update({ radius })} options={[{ value: 'none', label: t('Eckig') }, { value: 'small', label: t('Leicht') }, { value: 'medium', label: t('Rund') }, { value: 'large', label: t('Sehr rund') }]} />
                  </Section>
                  <Section title={t('Schrift')} hint={t('Inter wird mit dem Panel ausgeliefert, die übrigen sind Systemschriften – es werden keine Schriften von fremden Servern geladen (DSGVO).')}>
                    <Segmented value={draft.font} onChange={(font) => update({ font })} options={[{ value: 'inter', label: 'Inter' }, { value: 'system', label: t('System') }, { value: 'rounded', label: t('Rund') }, { value: 'serif', label: <span style={{ fontFamily: 'ui-serif, Georgia, serif' }}>{t('Klassisch')}</span> }, { value: 'mono', label: <span className="font-mono">{t('Technisch')}</span> }]} />
                    <p className="pt-1 text-xs text-muted">{t('Überschriften')}</p>
                    <Segmented value={draft.heading_font} onChange={(heading_font) => update({ heading_font })} options={[{ value: '', label: t('Wie Text') }, { value: 'inter', label: 'Inter' }, { value: 'system', label: t('System') }, { value: 'rounded', label: t('Rund') }, { value: 'serif', label: <span style={{ fontFamily: 'ui-serif, Georgia, serif' }}>{t('Klassisch')}</span> }, { value: 'mono', label: <span className="font-mono">{t('Technisch')}</span> }]} />
                  </Section>
                  <div className="grid gap-5 sm:grid-cols-2">
                    <Section title={t('Schriftgröße')}>
                      <Segmented value={draft.font_size} onChange={(font_size) => update({ font_size })} options={[{ value: 'small', label: 'A-' }, { value: 'normal', label: 'A' }, { value: 'large', label: 'A+' }]} />
                    </Section>
                    <Section title={t('Abstände')}>
                      <Segmented value={draft.density} onChange={(density) => update({ density })} options={[{ value: 'normal', label: t('Normal') }, { value: 'compact', label: t('Kompakt') }]} />
                    </Section>
                  </div>
                  <Section title={t('Hintergrund des Panels')}>
                    <Tiles
                      value={draft.app_background}
                      onChange={(app_background) => update({ app_background })}
                      cols={3}
                      options={[
                        { value: 'plain', label: t('Schlicht'), sample: box('size-full rounded bg-bg ring-1 ring-line') },
                        { value: 'gradient', label: t('Verlauf'), sample: box('size-full rounded ring-1 ring-line', { background: 'radial-gradient(60px 40px at 15% 0%, color-mix(in srgb, var(--color-accent) 45%, transparent), transparent), radial-gradient(60px 40px at 100% 0%, color-mix(in srgb, var(--color-accent-2) 35%, transparent), transparent), var(--color-bg)' }) },
                        { value: 'grid', label: t('Raster'), sample: box('nf-grid size-full rounded bg-bg ring-1 ring-line', { backgroundSize: '10px 10px' }) },
                        { value: 'dots', label: t('Punkte'), sample: box('size-full rounded bg-bg ring-1 ring-line', { backgroundImage: 'radial-gradient(var(--color-muted) 1px, transparent 1.2px)', backgroundSize: '8px 8px' }) },
                        { value: 'image', label: t('Bild'), sample: branding.app_background_url ? <img src={branding.app_background_url} alt="" className="size-full rounded object-cover" /> : <ImageUp className="size-5 text-muted" /> },
                      ]}
                    />
                    {draft.app_background === 'image' && (
                      <div className="space-y-3 rounded-lg border border-line bg-bg/40 p-3">
                        <AssetUpload kind="app_background" label={t('Hintergrundbild')} hint={t('Großes Bild, z. B. 1920×1080, JPEG/WebP, max. 4 MB.')} url={branding.app_background_url} onChange={assetChanged} />
                        <div>
                          <p className="mb-1 text-sm">{t('Abdunkeln: {n} %', { n: draft.background_dim })}</p>
                          <input type="range" min={0} max={90} step={5} value={draft.background_dim} onChange={(e) => update({ background_dim: +e.target.value })} className="w-full accent-[var(--color-accent)]" aria-label={t('Abdunkeln')} />
                          <p className="text-xs text-muted">{t('Damit Text auf dem Bild gut lesbar bleibt.')}</p>
                        </div>
                      </div>
                    )}
                  </Section>
                  <label className="flex items-center gap-3 text-sm">
                    <Switch on={draft.motion} onChange={(motion) => update({ motion })} label={t('Animationen')} />
                    <span>{t('Animationen und Hover-Effekte')}</span>
                  </label>
                </>
              )}

              {tab === 'brand' && (
                <>
                  <div className="grid gap-4 sm:grid-cols-2">
                    <Field label={t('Name')}><Input value={draft.name} maxLength={40} onChange={(e) => update({ name: e.target.value })} /></Field>
                    <Field label={t('Slogan')}><Input value={draft.tagline} maxLength={80} onChange={(e) => update({ tagline: e.target.value })} /></Field>
                  </div>
                  <AssetUpload kind="logo" label={t('Logo')} hint={t('PNG, SVG oder WebP, max. 1 MB. Wird sofort gespeichert.')} url={branding.logo_url} onChange={assetChanged} />
                  {branding.logo_url && (
                    <label className="flex items-center gap-2 text-sm">
                      <input type="checkbox" checked={draft.logo_only} onChange={(e) => update({ logo_only: e.target.checked })} className="accent-accent" />
                      {t('Nur Logo zeigen (Logo enthält den Namen bereits)')}
                    </label>
                  )}
                  <div>
                    <p className="mb-1.5 text-sm font-medium">{t('Logo-Größe in der Navigation: {n} px', { n: draft.logo_height })}</p>
                    <input type="range" min={20} max={64} step={2} value={draft.logo_height} onChange={(e) => update({ logo_height: +e.target.value })} className="w-full accent-[var(--color-accent)]" aria-label={t('Logo-Größe')} />
                  </div>
                  <AssetUpload kind="logo_light" label={t('Logo für helle Darstellung')} hint={t('Wird gezeigt, wenn das Panel hell ist (z. B. dunkle Schrift).')} url={branding.logo_light_url} onChange={assetChanged} />
                  <AssetUpload kind="icon" label={t('Kleines Symbol')} hint={t('Quadratisch, für die mobile Kopfzeile. Max. 256 KB.')} url={branding.icon_url} onChange={assetChanged} />
                  <AssetUpload kind="favicon" label={t('Favicon')} hint={t('Symbol im Browser-Tab, quadratisch (PNG, SVG oder ICO), max. 256 KB.')} url={branding.favicon_url} onChange={assetChanged} />
                </>
              )}

              {tab === 'nav' && (
                <>
                  <Section title={t('Aufbau')}>
                    <Tiles
                      value={draft.layout}
                      onChange={(layout) => update({ layout })}
                      options={[
                        { value: 'sidebar', label: t('Seitenleiste'), sample: <div className="flex h-10 w-16 gap-1"><div className="w-4 rounded-sm bg-accent/60" /><div className="flex-1 rounded-sm bg-surface-2" /></div> },
                        { value: 'topbar', label: t('Kopfleiste'), sample: <div className="flex h-10 w-16 flex-col gap-1"><div className="h-2.5 rounded-sm bg-accent/60" /><div className="flex-1 rounded-sm bg-surface-2" /></div> },
                      ]}
                    />
                  </Section>
                  <Section title={t('Farbe der Leiste')}>
                    <Tiles
                      value={draft.header_style}
                      onChange={(header_style) => update({ header_style })}
                      cols={4}
                      options={[
                        { value: 'surface', label: t('Fläche'), sample: box('h-10 w-6 rounded-sm border border-line bg-surface') },
                        { value: 'accent', label: t('Akzent'), sample: box('h-10 w-6 rounded-sm bg-accent') },
                        { value: 'gradient', label: t('Verlauf'), sample: box('h-10 w-6 rounded-sm', { background: 'linear-gradient(180deg, var(--color-accent), var(--color-accent-2))' }) },
                        { value: 'transparent', label: t('Glas'), sample: box('h-10 w-6 rounded-sm border border-fg/10 bg-surface/40') },
                      ]}
                    />
                  </Section>
                  <Section title={t('Aktiver Menüpunkt')}>
                    <Segmented value={draft.nav_style} onChange={(nav_style) => update({ nav_style })} options={[{ value: 'soft', label: t('Hinterlegt') }, { value: 'solid', label: t('Farbig') }, { value: 'line', label: t('Nur Linie') }]} />
                  </Section>
                  <Section title={t('Standardsprache')} hint={t('Gilt für alle, die keine eigene Sprache gewählt haben. Jeder kann selbst umschalten.')}>
                    <Segmented value={draft.language ?? ''} onChange={(language) => update({ language })} options={[{ value: '', label: t('Automatisch') }, { value: 'de', label: 'Deutsch' }, { value: 'en', label: 'English' }]} />
                  </Section>
                  <Section title={t('Eigene Menüpunkte')} hint={t('Z. B. Support, Discord, Shop oder Status-Seite – öffnen sich in einem neuen Tab.')}>
                    <div className="space-y-2">
                      {draft.nav_links.map((l, i) => {
                        const setL = (patch: Partial<typeof l>) => update({ nav_links: draft.nav_links.map((x, j) => (j === i ? { ...x, ...patch } : x)) })
                        const Icon = NAV_ICONS[l.icon] ?? Link2
                        return (
                          <div key={i} className="space-y-2 rounded-lg border border-line p-2.5">
                            <div className="flex items-center gap-2">
                              <span className="grid size-9 shrink-0 place-items-center rounded-md border border-line text-muted"><Icon className="size-4" /></span>
                              <select value={l.icon} onChange={(e) => setL({ icon: e.target.value })} aria-label={t('Symbol')} className="h-9 rounded-md border border-line bg-bg px-2 text-sm">
                                {Object.keys(NAV_ICONS).map((k) => <option key={k} value={k}>{t(NAV_ICON_LABELS[k] ?? k)}</option>)}
                              </select>
                              <Input value={l.label} maxLength={30} placeholder={t('Text')} onChange={(e) => setL({ label: e.target.value })} className="min-w-0 flex-1" />
                              <Button variant="ghost" onClick={() => update({ nav_links: draft.nav_links.filter((_, j) => j !== i) })} aria-label={t('Menüpunkt entfernen')}><Trash2 className="size-4" /></Button>
                            </div>
                            <Input value={l.url} placeholder="https://…" onChange={(e) => setL({ url: e.target.value })} />
                          </div>
                        )
                      })}
                    </div>
                    {draft.nav_links.length < 8 && <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => update({ nav_links: [...draft.nav_links, { label: '', url: 'https://', icon: 'life-buoy' }] })}>{t('Menüpunkt hinzufügen')}</Button>}
                  </Section>
                </>
              )}

              {tab === 'home' && (
                <>
                  <p className="text-sm text-muted">{t('Stelle die Startseite deiner Kunden aus Bausteinen zusammen: Banner, Texte, Kacheln mit Links, Hinweise, Bilder, Videos oder FAQ. Bilder kommen aus der Mediathek der Seiten.')}</p>
                  <Section title={t('Über der Serverliste')}>
                    <div className="space-y-3"><BlockList blocks={home.blocks_top} onChange={(blocks_top) => setHome({ blocks_top })} open={openTop} setOpen={setOpenTop} max={20} addTitle={t('Baustein oben hinzufügen')} /></div>
                  </Section>
                  <Section title={t('Serverliste')}>
                    <div className="space-y-3 rounded-lg border border-line p-3">
                      <label className="flex items-center gap-3 text-sm">
                        <Switch on={home.server_list} onChange={(server_list) => setHome({ server_list })} label={t('Serverliste zeigen')} />
                        <span>{t('Serverliste zeigen')}<span className="block text-xs text-muted">{t('Admins sehen sie immer.')}</span></span>
                      </label>
                      <Field label={t('Überschrift')}><Input value={home.title} maxLength={80} placeholder={t('Meine Server')} onChange={(e) => setHome({ title: e.target.value })} /></Field>
                      <Segmented value={home.server_view} onChange={(server_view) => setHome({ server_view })} options={[{ value: 'grid', label: <span className="flex items-center gap-1.5"><LayoutGrid className="size-4" />{t('Kacheln')}</span> }, { value: 'list', label: <span className="flex items-center gap-1.5"><List className="size-4" />{t('Liste')}</span> }]} />
                    </div>
                  </Section>
                  <Section title={t('Unter der Serverliste')}>
                    <div className="space-y-3"><BlockList blocks={home.blocks_bottom} onChange={(blocks_bottom) => setHome({ blocks_bottom })} open={openBottom} setOpen={setOpenBottom} max={20} addTitle={t('Baustein unten hinzufügen')} /></div>
                  </Section>
                  <Section title={t('Einfache Begrüßung')} hint={t('Ältere, einfache Variante: Titel, Text und Bannerbild ganz oben.')}>
                    <Field label={t('Begrüßung')}><Input value={draft.welcome_title} maxLength={80} placeholder={t('Willkommen bei …')} onChange={(e) => update({ welcome_title: e.target.value })} /></Field>
                    <Field label={t('Begrüßungstext')}><Textarea rows={3} value={draft.welcome_text} maxLength={1000} onChange={(e) => update({ welcome_text: e.target.value })} className="font-sans" /></Field>
                    <AssetUpload kind="welcome" label={t('Banner-Bild')} hint={t('Breites Bild, z. B. 1600×400, JPEG/WebP, max. 4 MB.')} url={branding.welcome_url} onChange={assetChanged} />
                  </Section>
                </>
              )}

              {tab === 'login' && (
                <>
                  <Field label={t('Überschrift')}><Input value={draft.login_title} maxLength={80} onChange={(e) => update({ login_title: e.target.value })} /></Field>
                  <Field label={t('Text')}><Input value={draft.login_text} maxLength={300} onChange={(e) => update({ login_text: e.target.value })} /></Field>
                  <Section title={t('Hintergrund')}>
                    <Segmented value={draft.login_background} onChange={(login_background) => update({ login_background })} options={[{ value: 'gradient', label: t('Farbverlauf') }, { value: 'image', label: t('Bild') }, { value: 'plain', label: t('Schlicht') }]} />
                  </Section>
                  {draft.login_background === 'image' && <AssetUpload kind="background" label={t('Hintergrundbild')} hint={t('JPEG/WebP empfohlen, max. 4 MB, z. B. 1920×1080.')} url={branding.background_url} onChange={assetChanged} />}
                  <AssetUpload kind="login_logo" label={t('Logo auf der Login-Seite')} hint={t('Größer und ohne Namen daneben, z. B. dein komplettes Firmenlogo.')} url={branding.login_logo_url} onChange={assetChanged} />
                </>
              )}

              {tab === 'more' && (
                <>
                  <Section title={t('Links in der Fußzeile')} hint={t('Impressum und Datenschutzerklärung sind in Deutschland Pflicht.')}>
                    {draft.links.map((l, i) => (
                      <div key={i} className="flex gap-2">
                        <Input value={l.label} placeholder={t('Text')} onChange={(e) => update({ links: draft.links.map((x, j) => (j === i ? { ...x, label: e.target.value } : x)) })} className="!w-32" />
                        <Input value={l.url} placeholder="https://…" onChange={(e) => update({ links: draft.links.map((x, j) => (j === i ? { ...x, url: e.target.value } : x)) })} className="min-w-0 flex-1" />
                        <Button variant="ghost" onClick={() => update({ links: draft.links.filter((_, j) => j !== i) })} aria-label={t('Link entfernen')}><Trash2 className="size-4" /></Button>
                      </div>
                    ))}
                    <div className="flex flex-wrap gap-2">
                      {LINK_SUGGESTIONS.filter((s) => !draft.links.some((l) => l.label === s)).map((s) => (
                        <Button key={s} variant="secondary" icon={<Plus className="size-3.5" />} disabled={draft.links.length >= 8} onClick={() => update({ links: [...draft.links, { label: s, url: 'https://' }] })}>{s}</Button>
                      ))}
                      <Button variant="ghost" icon={<Link2 className="size-4" />} disabled={draft.links.length >= 8} onClick={() => update({ links: [...draft.links, { label: '', url: 'https://' }] })}>{t('Eigener Link')}</Button>
                    </div>
                  </Section>
                  <label className="flex items-center gap-3 text-sm">
                    <Switch on={draft.hide_powered_by} onChange={(hide_powered_by) => update({ hide_powered_by })} label={t('Hinweis ausblenden')} />
                    {t('Hinweis „Powered by NexoraGamePanel“ ausblenden')}
                  </label>
                  <Section title={t('Eigenes CSS')} hint={t('Für Feinheiten, die oben nicht einstellbar sind. Wird nach dem Standard-Design geladen.')}>
                    <Textarea rows={8} value={draft.custom_css} onChange={(e) => update({ custom_css: e.target.value })} placeholder={`/* ${t('Beispiel')} */\nh1 { letter-spacing: -0.02em; }`} spellCheck={false} />
                    <p className="text-xs text-muted">{t('Bilder und Schriften von fremden Servern werden aus Sicherheitsgründen nicht geladen.')}</p>
                  </Section>
                </>
              )}
            </div>
          </Card>
        </div>

        <div className="min-w-0 xl:sticky xl:top-6 xl:self-start">
          <LivePreview branding={branding} draft={draft} page={page} setPage={setPage} />
        </div>
      </div>

      {/* Speichern-Leiste */}
      <div className={cx('fixed inset-x-0 bottom-0 z-40 border-t border-line bg-surface/95 backdrop-blur transition-transform lg:left-64', dirty ? 'translate-y-0' : 'translate-y-full')}>
        <div className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-3 px-4 py-3 sm:px-6 lg:px-10">
          <span className="text-sm">{t('Ungespeicherte Änderungen – rechts siehst du die Vorschau.')}</span>
          <div className="flex gap-2">
            <Button variant="ghost" onClick={() => { setDraft(saved); setMsg(null) }}>{t('Verwerfen')}</Button>
            <Button onClick={save} loading={busy} icon={<Save className="size-4" />}>{t('Speichern')}</Button>
          </div>
        </div>
      </div>
    </>
  )
}
