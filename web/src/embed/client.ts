// Verbindung der Bausteine zum Panel: Basis-URL, Einbettungs-Token, Design.

import { t } from '../i18n'

const scriptOrigin = (() => {
  const src = (document.currentScript as HTMLScriptElement | null)?.src
  try {
    return src ? new URL(src).origin : location.origin
  } catch {
    return location.origin
  }
})()

export type TokenInfo = { serverId: string; scopes: string[]; expires: number }

/** Liest die (nicht geheimen) Angaben aus dem Token – die Prüfung macht ausschließlich das Panel. */
export function decodeToken(token: string): TokenInfo | null {
  try {
    const body = token.replace(/^nxe_/, '').split('.')[0].replace(/-/g, '+').replace(/_/g, '/')
    const c = JSON.parse(atob(body + '='.repeat((4 - (body.length % 4)) % 4)))
    return { serverId: c.s, scopes: c.sc ?? [], expires: c.e * 1000 }
  } catch {
    return null
  }
}

export class PanelClient {
  readonly base: string
  readonly server: string
  private token = ''
  private readonly tokenUrl: string | null
  private refreshing: Promise<void> | null = null

  constructor(el: HTMLElement) {
    this.base = (el.getAttribute('panel') || scriptOrigin).replace(/\/$/, '')
    this.server = el.getAttribute('server') || ''
    this.token = el.getAttribute('token') || ''
    this.tokenUrl = el.getAttribute('token-url')
  }

  /** Bereiche des Tokens; `null`, solange noch kein Token geladen ist. */
  get knownScopes(): string[] | null {
    return this.token ? (decodeToken(this.token)?.scopes ?? []) : null
  }

  get scopes(): string[] {
    return decodeToken(this.token)?.scopes ?? []
  }

  /** Holt bei Bedarf einen (neuen) Token von der Webseite des Betreibers (`token-url`). */
  async ensureToken(force = false) {
    const info = this.token ? decodeToken(this.token) : null
    const fresh = info && info.expires - Date.now() > 30_000
    if (fresh && !force) return
    if (!this.tokenUrl) {
      if (!this.token) throw new Error(t('Kein Token angegeben (Attribut token oder token-url)'))
      if (!fresh) throw new Error(t('Sitzung abgelaufen – bitte Seite neu laden'))
      return
    }
    this.refreshing ??= (async () => {
      const res = await fetch(this.tokenUrl!, { credentials: 'include', cache: 'no-store' })
      if (!res.ok) throw new Error(t('Token konnte nicht geladen werden'))
      const text = await res.text()
      let tok = text.trim()
      try {
        tok = JSON.parse(text).token ?? tok
      } catch {
        /* reiner Text */
      }
      this.token = tok
    })().finally(() => (this.refreshing = null))
    await this.refreshing
  }

  async request(method: string, path: string, body?: BodyInit, json = true): Promise<Response> {
    await this.ensureToken()
    const send = () =>
      fetch(`${this.base}/api/servers/${this.server}${path}`, {
        method,
        headers: { Authorization: `Bearer ${this.token}`, ...(body && json ? { 'Content-Type': 'application/json' } : {}) },
        body,
      })
    let res = await send()
    if (res.status === 401 && this.tokenUrl) {
      await this.ensureToken(true)
      res = await send()
    }
    if (!res.ok) {
      let msg = t('Fehler {status}', { status: res.status })
      try {
        msg = (await res.clone().json()).error ?? msg
      } catch {
        /* kein JSON */
      }
      // Feste Fehlermeldungen des Panels gibt es auch auf Englisch.
      throw new Error(t(msg))
    }
    return res
  }

  async json<T>(method: string, path: string, data?: unknown): Promise<T> {
    const res = await this.request(method, path, data === undefined ? undefined : JSON.stringify(data))
    const text = await res.text()
    return (text ? JSON.parse(text) : undefined) as T
  }
}

// ---------- Design aus dem Panel übernehmen ----------

let brandingPromise: Promise<Record<string, string>> | null = null

const RADIUS: Record<string, string> = { none: '0px', small: '4px', medium: '8px', large: '14px' }
const FONTS: Record<string, string> = {
  system: 'ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,Arial,sans-serif',
  rounded: 'ui-rounded,"SF Pro Rounded",system-ui,sans-serif',
  serif: 'ui-serif,Georgia,serif',
  mono: 'ui-monospace,SFMono-Regular,Menlo,Consolas,monospace',
}

function onColor(hex: string) {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4))
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.45 ? '#0b0d12' : '#ffffff'
}

/** Farben, Ecken und Schrift aus der Design-Seite des Panels (überschreibbar per CSS-Variablen `--nexoforge-*`). */
export function loadBranding(base: string) {
  brandingPromise ??= fetch(`${base}/api/branding`)
    .then((r) => r.json())
    .then((b) => {
      const s = b.settings ?? {}
      const c = s.colors ?? {}
      return {
        bg: c.bg ?? '#0a0d14',
        surface: c.surface ?? '#111623',
        surface2: c['surface-2'] ?? '#171d2c',
        line: c.line ?? '#232a3b',
        fg: c.fg ?? '#e6e9f0',
        muted: c.muted ?? '#8b93a7',
        accent: c.accent ?? '#a855f7',
        onAccent: onColor(c.accent ?? '#a855f7'),
        ok: c.ok ?? '#34d399',
        warn: c.warn ?? '#fbbf24',
        bad: c.bad ?? '#f87171',
        radius: RADIUS[s.radius] ?? RADIUS.medium,
        font: FONTS[s.font] ?? FONTS.system,
      }
    })
    .catch(() => ({}) as Record<string, string>)
  return brandingPromise
}

export function themeCss(theme: Record<string, string>) {
  const v = (name: string, key: string, fallback: string) => `--nf-${name}: var(--nexoforge-${name}, ${theme[key] ?? fallback});`
  return `:host{${v('bg', 'bg', '#0b0a12')}${v('surface', 'surface', '#13111d')}${v('surface-2', 'surface2', '#1b1828')}${v('line', 'line', '#2b2640')}${v('fg', 'fg', '#efeaf8')}${v('muted', 'muted', '#9b94b0')}${v('accent', 'accent', '#a855f7')}${v('on-accent', 'onAccent', '#fff')}${v('ok', 'ok', '#34d399')}${v('warn', 'warn', '#fbbf24')}${v('bad', 'bad', '#f87171')}${v('radius', 'radius', '8px')}${v('font', 'font', 'system-ui,sans-serif')}}`
}

export const BASE_CSS = `
:host{display:block;font-family:var(--nf-font);color:var(--nf-fg);font-size:14px;line-height:1.45}
*{box-sizing:border-box}
.box{background:var(--nf-surface);border:1px solid var(--nf-line);border-radius:calc(var(--nf-radius) * 1.5);overflow:hidden}
.bar{display:flex;flex-wrap:wrap;align-items:center;gap:8px;padding:10px 14px;border-bottom:1px solid var(--nf-line)}
.grow{flex:1;min-width:0}
.title{font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.muted{color:var(--nf-muted);font-size:12px}
button{font:inherit;font-size:13px;border:1px solid var(--nf-line);background:var(--nf-surface-2);color:var(--nf-fg);border-radius:var(--nf-radius);padding:6px 12px;cursor:pointer}
button:hover{border-color:var(--nf-muted)} button:disabled{opacity:.45;cursor:not-allowed}
button.primary{background:var(--nf-accent);border-color:var(--nf-accent);color:var(--nf-on-accent)}
button.ok{color:var(--nf-ok)} button.bad{color:var(--nf-bad)} button.ghost{background:transparent;border-color:transparent;color:var(--nf-muted)}
input,textarea{font:inherit;color:var(--nf-fg);background:var(--nf-bg);border:1px solid var(--nf-line);border-radius:var(--nf-radius);padding:7px 10px;outline:none}
input:focus,textarea:focus{border-color:var(--nf-accent)}
.badge{display:inline-flex;align-items:center;gap:6px;font-size:12px;padding:2px 9px;border-radius:999px;background:var(--nf-surface-2);color:var(--nf-muted)}
.dot{width:7px;height:7px;border-radius:50%;background:currentColor}
.s-running{color:var(--nf-ok)} .s-starting,.s-stopping{color:var(--nf-warn)} .s-installing{color:var(--nf-accent)} .s-unknown{color:var(--nf-bad)}
.error{margin:10px 14px;padding:8px 12px;border-radius:var(--nf-radius);background:color-mix(in srgb,var(--nf-bad) 12%,transparent);color:var(--nf-bad);font-size:13px}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}
`

export function esc(s: string) {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!)
}
