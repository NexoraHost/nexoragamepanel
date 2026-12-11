import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react'
import { api } from './api'
import { t } from './i18n'
import type { Block } from './components/CmsBlocks'

export type BrandLink = { label: string; url: string }
export type NavLinkItem = { label: string; url: string; icon: string }

export type BrandSettings = {
  name: string
  tagline: string
  theme: 'dark' | 'light'
  preset: string
  colors: Record<string, string>
  radius: 'none' | 'small' | 'medium' | 'large'
  font: 'inter' | 'system' | 'rounded' | 'serif' | 'mono'
  login_title: string
  login_text: string
  login_background: 'gradient' | 'image' | 'plain'
  links: BrandLink[]
  custom_css: string
  hide_powered_by: boolean
  logo_only: boolean
  logo_height: number
  layout: 'sidebar' | 'topbar'
  density: 'normal' | 'compact'
  language?: '' | 'de' | 'en'
  theme_switch: boolean
  nav_links: NavLinkItem[]
  welcome_title: string
  welcome_text: string
  card_style: 'bordered' | 'flat' | 'elevated' | 'glass'
  button_style: 'solid' | 'gradient' | 'soft' | 'outline'
  button_shape: 'default' | 'pill'
  header_style: 'surface' | 'accent' | 'gradient' | 'transparent'
  nav_style: 'soft' | 'solid' | 'line'
  app_background: 'plain' | 'gradient' | 'grid' | 'dots' | 'image'
  background_dim: number
  accent2: string
  font_size: 'small' | 'normal' | 'large'
  heading_font: '' | 'inter' | 'system' | 'rounded' | 'serif' | 'mono'
  motion: boolean
  /** Nur in der Verwaltung (GET /api/admin/branding) enthalten. */
  home?: Home
}

/** Startseite der Kunden: Bausteine über und unter der Serverliste. */
export type Home = { blocks_top: Block[]; blocks_bottom: Block[]; server_list: boolean; server_view: 'grid' | 'list'; title: string }

/** Felder, die zu einem teilbaren Design (Theme) gehören – keine Texte, Logos, Links oder Startseite. */
export const STYLE_KEYS = [
  'theme', 'preset', 'colors', 'radius', 'font', 'heading_font', 'density', 'font_size', 'card_style', 'button_style', 'button_shape',
  'header_style', 'nav_style', 'app_background', 'background_dim', 'accent2', 'motion', 'login_background', 'layout', 'theme_switch', 'custom_css',
] as const satisfies readonly (keyof BrandSettings)[]
export type ThemeStyle = Partial<Pick<BrandSettings, (typeof STYLE_KEYS)[number]>>

export type Branding = {
  settings: BrandSettings
  logo_url: string | null
  logo_light_url: string | null
  icon_url: string | null
  login_logo_url: string | null
  welcome_url: string | null
  favicon_url: string | null
  background_url: string | null
  app_background_url?: string | null
  powered_by: boolean
  whitelabel_allowed: boolean
}

export const COLOR_KEYS = ['bg', 'surface', 'surface-2', 'line', 'fg', 'muted', 'accent', 'ok', 'warn', 'bad'] as const

// ---------- Farbberechnung (gleiche Logik wie im Backend) ----------

const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16))
function luminance(hex: string) {
  const [r, g, b] = rgb(hex).map((c) => {
    const v = c / 255
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}
export const onColor = (hex: string) => (luminance(hex) > 0.3 ? '#0b0d12' : '#ffffff')
function strongColor(hex: string) {
  const f = luminance(hex) < 0.08 ? 1.25 : 0.85
  return '#' + rgb(hex).map((c) => Math.max(0, Math.min(255, Math.round(c * f))).toString(16).padStart(2, '0')).join('')
}
/** Zweite Verlaufsfarbe: Akzent um 40° im Farbkreis gedreht (gleiche Logik wie im Backend). */
export function shiftedColor(hex: string) {
  const [r, g, b] = rgb(hex).map((c) => c / 255)
  const max = Math.max(r, g, b), min = Math.min(r, g, b), l = (max + min) / 2, d = max - min
  let h = 0, s = 0
  if (d !== 0) {
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min)
    h = max === r ? (((g - b) / d) % 6 + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4
    h *= 60
  }
  h = (h + 40) % 360
  const c = (1 - Math.abs(2 * l - 1)) * s, x = c * (1 - Math.abs(((h / 60) % 2) - 1)), m = l - c / 2
  const [r1, g1, b1] = [[c, x, 0], [x, c, 0], [0, c, x], [0, x, c], [x, 0, c], [c, 0, x]][Math.floor(h / 60) % 6]
  return '#' + [r1, g1, b1].map((v) => Math.max(0, Math.min(255, Math.round((v + m) * 255))).toString(16).padStart(2, '0')).join('')
}
const validHex = (v: string) => /^#[0-9a-f]{6}$/i.test(v)

/** Kontrastverhältnis nach WCAG (1–21). */
export function contrast(a: string, b: string) {
  const [l1, l2] = [luminance(a), luminance(b)].sort((x, y) => y - x)
  return (l1 + 0.05) / (l2 + 0.05)
}

const RADII = {
  none: ['0px', '0px', '0px', '0px', '0px'],
  small: ['0.125rem', '0.25rem', '0.3rem', '0.4rem', '0.5rem'],
  medium: ['0.25rem', '0.375rem', '0.5rem', '0.75rem', '1rem'],
  large: ['0.375rem', '0.6rem', '0.85rem', '1.1rem', '1.5rem'],
}
const FONTS = {
  inter: 'Inter,ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",Arial,sans-serif',
  system: 'ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",Arial,sans-serif',
  rounded: 'ui-rounded,"SF Pro Rounded","Nunito","Varela Round",system-ui,sans-serif',
  serif: 'ui-serif,Georgia,Cambria,"Times New Roman",serif',
  mono: 'ui-monospace,SFMono-Regular,Menlo,Consolas,monospace',
}

/** Neutrale Farben der umschaltbaren zweiten Variante (gleiche Werte wie im Backend). */
const ALT_PALETTE = {
  light: { bg: '#f6f7fb', surface: '#ffffff', 'surface-2': '#eef0f6', line: '#dfe3ec', fg: '#141824', muted: '#5f6880', ok: '#059669', warn: '#d97706', bad: '#dc2626' },
  dark: { bg: '#0c0d10', surface: '#131418', 'surface-2': '#1a1c21', line: '#24262d', fg: '#ececef', muted: '#8b8d98', ok: '#3ecf8e', warn: '#f5a524', bad: '#f05252' },
} as const

export function cssVars(s: BrandSettings, appBackgroundUrl?: string | null) {
  const c = s.colors
  const accent = c.accent ?? '#a855f7'
  const [sm, md, lg, xl, xxl] = RADII[s.radius] ?? RADII.medium
  const font = FONTS[s.font] ?? FONTS.inter
  const heading = s.heading_font ? FONTS[s.heading_font] ?? font : font
  const accent2 = s.accent2 && validHex(s.accent2) ? s.accent2.toLowerCase() : shiftedColor(accent)
  let css =
    ':root{' +
    COLOR_KEYS.map((k) => (c[k] ? `--color-${k}:${c[k]};` : '')).join('') +
    `--color-accent-strong:${strongColor(accent)};--color-on-accent:${onColor(accent)};` +
    `--radius-sm:${sm};--radius-md:${md};--radius-lg:${lg};--radius-xl:${xl};--radius-2xl:${xxl};` +
    `--font-sans:${font};--font-heading:${heading};--color-accent-2:${accent2};--bg-dim:${Math.min(90, s.background_dim ?? 60) / 100};` +
    `color-scheme:${s.theme === 'light' ? 'light' : 'dark'};}`
  if (appBackgroundUrl) css += `:root{--app-bg-image:url("${appBackgroundUrl.replace(/["\\]/g, '')}")}`
  if (s.theme_switch) {
    const alt = s.theme === 'light' ? 'dark' : 'light'
    css += `:root[data-theme="${alt}"]{` + Object.entries({ ...ALT_PALETTE[alt], accent }).map(([k, v]) => `--color-${k}:${v};`).join('') + `color-scheme:${alt};}`
  }
  const base = s.font_size === 'small' ? 15 : s.font_size === 'large' ? 17 : 16
  const size = s.density === 'compact' ? base - 2 : base
  if (size !== 16) css += `html{font-size:${size}px}`
  return css
}

/** Stil-Optionen als data-Attribute auf <html> (Regeln in index.css, gleiche Namen wie im Backend). */
export function applyStyleAttrs(s: BrandSettings, el: HTMLElement = document.documentElement) {
  const d = el.dataset
  d.card = s.card_style ?? 'bordered'
  d.buttons = s.button_style ?? 'solid'
  d.shape = s.button_shape ?? 'default'
  d.header = s.header_style ?? 'surface'
  d.nav = s.nav_style ?? 'soft'
  d.bg = s.app_background ?? 'plain'
  d.motion = s.motion === false ? 'off' : 'on'
  d.tone = s.theme === 'light' ? 'light' : 'dark'
}

const THEME_KEY = 'nexo:theme'

/** Aktuelle Variante (hell/dunkel) – umschaltbar, wenn der Betreiber es erlaubt; Wahl bleibt im Browser. */
export function useThemeMode() {
  const { branding } = useBranding()
  const base = branding?.settings.theme ?? 'dark'
  const allowed = !!branding?.settings.theme_switch
  const [mode, setMode] = useState<'light' | 'dark'>(() => {
    const cur = document.documentElement.dataset.theme
    return cur === 'light' || cur === 'dark' ? cur : base
  })
  useEffect(() => {
    if (!allowed) {
      delete document.documentElement.dataset.theme
      setMode(base)
    }
  }, [allowed, base])
  // Alle Stellen (Logo, Schalter …) folgen der Umschaltung.
  useEffect(() => {
    const on = (e: Event) => setMode((e as CustomEvent<'light' | 'dark'>).detail)
    window.addEventListener('nexo:theme', on)
    return () => window.removeEventListener('nexo:theme', on)
  }, [])
  const toggle = useCallback(() => {
    const next = mode === 'light' ? 'dark' : 'light'
    document.documentElement.dataset.theme = next
    try {
      localStorage.setItem(THEME_KEY, next)
    } catch {
      /* privater Modus */
    }
    window.dispatchEvent(new CustomEvent('nexo:theme', { detail: next }))
  }, [mode])
  return { mode: allowed ? mode : base, allowed, toggle }
}

function styleEl(id: string) {
  let el = document.getElementById(id) as HTMLStyleElement | null
  if (!el) {
    el = document.createElement('style')
    el.id = id
    document.head.appendChild(el)
  }
  return el
}

/** Wendet ein Design sofort auf die ganze Seite an (auch für die Live-Vorschau). */
export function applyBranding(b: Branding) {
  styleEl('brand-vars').textContent = cssVars(b.settings, b.app_background_url)
  styleEl('brand-css').textContent = b.settings.custom_css
  applyStyleAttrs(b.settings)
  document.title = b.settings.name
  let icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]')
  if (b.favicon_url) {
    if (!icon) {
      icon = Object.assign(document.createElement('link'), { rel: 'icon' })
      document.head.appendChild(icon)
    }
    icon.href = b.favicon_url
  } else icon?.remove()
}

// ---------- Kontext ----------

type Ctx = {
  branding: Branding | null
  /** Gespeicherten Stand neu laden und anwenden. */
  reload: () => Promise<void>
  /** Stand übernehmen (z. B. nach dem Speichern). */
  set: (b: Branding) => void
  /** Vorschau anwenden, ohne zu speichern. */
  preview: (s: BrandSettings) => void
  /** Live-Vorschau aus der Design-Seite (nur im Vorschau-Fenster): Startseite zum Anzeigen. */
  homePreview: Home | null
}

/** Nachricht der Design-Seite an das Vorschau-Fenster (gleicher Ursprung). */
export type PreviewMessage = { type: 'nexo:preview'; branding: Branding; home: Home }
export const isPreviewFrame = () => window.parent !== window

const BrandingCtx = createContext<Ctx | null>(null)

declare global {
  interface Window {
    __BRANDING__?: Branding
  }
}

export function BrandingProvider({ children }: { children: ReactNode }) {
  const [branding, setBranding] = useState<Branding | null>(() => window.__BRANDING__ ?? null)
  const [homePreview, setHomePreview] = useState<Home | null>(null)

  const set = useCallback((b: Branding) => {
    setBranding(b)
    applyBranding(b)
  }, [])

  const reload = useCallback(async () => {
    try {
      set(await api.get<Branding>('/api/branding'))
    } catch {
      /* Standard-Design bleibt */
    }
  }, [set])

  useEffect(() => {
    if (!window.__BRANDING__) reload()
  }, [reload])

  // Im Vorschau-Fenster der Design-Seite: Entwurf übernehmen (nur vom eigenen Panel, nie von fremden Seiten).
  useEffect(() => {
    if (!isPreviewFrame()) return
    const on = (e: MessageEvent) => {
      if (e.origin !== window.location.origin || e.source !== window.parent) return
      const m = e.data as PreviewMessage
      if (m?.type !== 'nexo:preview' || !m.branding?.settings) return
      setBranding(m.branding)
      applyBranding(m.branding)
      setHomePreview(m.home ?? null)
    }
    window.addEventListener('message', on)
    window.parent.postMessage({ type: 'nexo:preview-ready' }, window.location.origin)
    return () => window.removeEventListener('message', on)
  }, [])

  const preview = useCallback(
    (s: BrandSettings) => {
      if (!branding) return
      const b = { ...branding, settings: s }
      setBranding(b)
      applyBranding(b)
    },
    [branding],
  )

  return <BrandingCtx.Provider value={{ branding, reload, set, preview, homePreview }}>{children}</BrandingCtx.Provider>
}

export function useBranding() {
  const c = useContext(BrandingCtx)
  if (!c) throw new Error('useBranding außerhalb von BrandingProvider')
  return c
}

// ---------- Vorlagen ----------

const darkStatus = { ok: '#34d399', warn: '#fbbf24', bad: '#f87171' }
const lightStatus = { ok: '#059669', warn: '#d97706', bad: '#dc2626' }

export type Preset = { id: string; label: string; theme: 'dark' | 'light'; colors: Record<string, string> }

export const PRESETS: Preset[] = [
  { id: 'graphit', label: t('Graphit (Standard)'), theme: 'dark', colors: { bg: '#0c0d10', surface: '#131418', 'surface-2': '#1a1c21', line: '#24262d', fg: '#ececef', muted: '#8b8d98', accent: '#8b5cf6', ok: '#3ecf8e', warn: '#f5a524', bad: '#f05252' } },
  { id: 'nexora', label: t('Nexora Violett'), theme: 'dark', colors: { bg: '#0b0a12', surface: '#13111d', 'surface-2': '#1b1828', line: '#2b2640', fg: '#efeaf8', muted: '#9b94b0', accent: '#a855f7', ok: '#4ade80', warn: '#fbbf24', bad: '#f87171' } },
  { id: 'forge', label: t('Schmiede'), theme: 'dark', colors: { bg: '#0e0d0c', surface: '#171513', 'surface-2': '#201d1a', line: '#302b26', fg: '#f1ece6', muted: '#9d948b', accent: '#ff7a1a', ok: '#4ade80', warn: '#fbbf24', bad: '#f87171' } },
  { id: 'nexo', label: t('Nexo Blau'), theme: 'dark', colors: { bg: '#0a0d14', surface: '#111623', 'surface-2': '#171d2c', line: '#232a3b', fg: '#e6e9f0', muted: '#8b93a7', accent: '#6d8bff', ...darkStatus } },
  { id: 'emerald', label: t('Smaragd'), theme: 'dark', colors: { bg: '#08110f', surface: '#0f1a17', 'surface-2': '#15241f', line: '#20352e', fg: '#e3efe9', muted: '#86a397', accent: '#34d399', ...darkStatus } },
  { id: 'ember', label: t('Glut'), theme: 'dark', colors: { bg: '#120c0a', surface: '#1b1310', 'surface-2': '#241915', line: '#36261f', fg: '#f2e8e3', muted: '#a8948a', accent: '#f97316', ...darkStatus } },
  { id: 'violet', label: t('Violett'), theme: 'dark', colors: { bg: '#0d0a14', surface: '#151022', 'surface-2': '#1d162e', line: '#2c2242', fg: '#ece6f5', muted: '#9a8fb0', accent: '#a78bfa', ...darkStatus } },
  { id: 'crimson', label: t('Karmesin'), theme: 'dark', colors: { bg: '#110a0c', surface: '#1a1013', 'surface-2': '#24161a', line: '#382128', fg: '#f3e6e9', muted: '#a88f95', accent: '#f43f5e', ...darkStatus } },
  { id: 'graphite', label: t('Anthrazit'), theme: 'dark', colors: { bg: '#0b0b0c', surface: '#141416', 'surface-2': '#1c1c1f', line: '#2a2a2e', fg: '#ededef', muted: '#8e8e96', accent: '#e4e4e7', ...darkStatus } },
  { id: 'light', label: t('Hell'), theme: 'light', colors: { bg: '#f6f7fb', surface: '#ffffff', 'surface-2': '#eef0f6', line: '#dfe3ec', fg: '#141824', muted: '#5f6880', accent: '#4f6ef7', ...lightStatus } },
  { id: 'light-green', label: t('Hell Grün'), theme: 'light', colors: { bg: '#f5f8f6', surface: '#ffffff', 'surface-2': '#ecf3ef', line: '#d9e6de', fg: '#12201a', muted: '#587064', accent: '#059669', ...lightStatus } },
  { id: 'light-sand', label: t('Sand'), theme: 'light', colors: { bg: '#f8f5ef', surface: '#fffdf9', 'surface-2': '#f1ece2', line: '#e4dccd', fg: '#231d14', muted: '#6f6352', accent: '#c2410c', ...lightStatus } },
]
