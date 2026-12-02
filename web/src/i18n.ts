/**
 * Sprache der Oberfläche. Deutsche Texte sind die Schlüssel; `t()` liefert auf Englisch die
 * Übersetzung (fehlt sie, bleibt der deutsche Text). Platzhalter: `t('{n} Server', { n: 3 })`.
 *
 * Reihenfolge: eigene Wahl (localStorage) → Standard des Hosters (Design) → Browser.
 * Umschalten lädt die Seite neu – so passen auch Texte in Konstanten.
 */
// Englische Texte werden nur bei Bedarf geladen (`loadLang`, vor dem ersten Rendern).
let en: Record<string, string> = {}
let en_patterns: Record<string, string> = {}

export type Lang = 'de' | 'en'

function detect(): Lang {
  try {
    const own = localStorage.getItem('nexo:lang')
    if (own === 'de' || own === 'en') return own
  } catch {
    /* kein Speicher (privates Fenster) */
  }
  const boot = (window as unknown as { __BRANDING__?: { settings?: { language?: string } } }).__BRANDING__
  const hoster = boot?.settings?.language
  if (hoster === 'de' || hoster === 'en') return hoster
  return navigator.language?.toLowerCase().startsWith('de') ? 'de' : 'en'
}

const lang: Lang = detect()
// Nur im Panel – eingebettete Bausteine laufen auf der Webseite des Hosters und lassen deren Sprache in Ruhe.
if ((window as unknown as { __BRANDING__?: unknown }).__BRANDING__) document.documentElement.lang = lang

/** Texte direkt setzen (eingebettete Bausteine, ein einzelnes Skript). */
export function setStrings(strings: Record<string, string>, patterns: Record<string, string>) {
  en = strings
  en_patterns = patterns
  compiled = null
}

let loading: Promise<void> | null = null
/** Übersetzungen für die gewählte Sprache laden. Muss vor dem ersten `t()` fertig sein. */
export function loadLang(): Promise<void> {
  if (lang !== 'en') return Promise.resolve()
  loading ??= Promise.all([import('./locales/en'), import('./locales/en.patterns')])
    .then(([a, b]) => setStrings(a.en, b.en_patterns))
    .catch(() => {
      /* Netzfehler: dann eben deutsch */
    })
  return loading
}

export function getLang(): Lang {
  return lang
}

export function setLang(l: Lang) {
  try {
    localStorage.setItem('nexo:lang', l)
  } catch {
    /* egal */
  }
  window.location.reload()
}

/** Gebietsschema für Datum/Zahlen. */
export function locale(): string {
  return lang === 'de' ? 'de-DE' : 'en-GB'
}

/**
 * Gleicher deutscher Text, andere Bedeutung: Kontext mit `|` anhängen, z. B. `t('Benutzer|Datenbank')`.
 * Auf Deutsch wird nur der Teil vor `|` angezeigt.
 */
export function t(text: string, vars?: Record<string, string | number | null | undefined>): string {
  const bar = text.indexOf('|')
  const plain = bar > 0 ? text.slice(0, bar) : text
  let out = lang === 'en' ? (en[text] ?? pattern(plain) ?? plain) : plain
  if (vars) out = out.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k] ?? '') : m))
  return out
}

/** Meldungen mit Werten (meist vom Server): deutsches Muster erkennen, Werte ins englische einsetzen. */
let compiled: { re: RegExp; names: string[]; en: string }[] | null = null
function pattern(text: string): string | undefined {
  compiled ??= Object.entries(en_patterns).map(([de, enText]) => {
    const names: string[] = []
    const src = de.replace(/[.*+?^$()[\]\\|]/g, '\\$&').replace(/\{(\w+)\}/g, (_, n: string) => (names.push(n), '([\\s\\S]+?)'))
    return { re: new RegExp(`^${src}$`), names, en: enText }
  })
  for (const p of compiled) {
    const m = p.re.exec(text)
    if (m) return p.en.replace(/\{(\w+)\}/g, (all, n: string) => (p.names.includes(n) ? m[p.names.indexOf(n) + 1] : all))
  }
  return undefined
}
