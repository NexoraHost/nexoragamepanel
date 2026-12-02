import { t } from './i18n'
// Schlanker API-Client: JSON, CSRF-Header, einheitliche Fehler.

export class ApiError extends Error {
  status: number
  /** Vollständige Fehlerantwort (z. B. `need_2fa` beim Login). */
  data: Record<string, unknown>
  constructor(status: number, message: string, data: Record<string, unknown> = {}) {
    super(message)
    this.status = status
    this.data = data
  }
}

type Method = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'

async function request<T>(method: Method, path: string, body?: unknown, raw = false): Promise<T> {
  const headers: Record<string, string> = { 'x-nexo-request': '1' }
  let payload: BodyInit | undefined
  if (body !== undefined) {
    if (typeof body === 'string') {
      payload = body
      headers['content-type'] = 'application/octet-stream'
    } else {
      payload = JSON.stringify(body)
      headers['content-type'] = 'application/json'
    }
  }
  const res = await fetch(path, { method, headers, body: payload, credentials: 'same-origin' })
  if (!res.ok) {
    let msg = res.statusText
    let data: Record<string, unknown> = {}
    try {
      data = (await res.json()) ?? {}
      msg = (data.error as string | undefined) ?? msg
    } catch {
      /* kein JSON */
    }
    // Feste Fehlermeldungen des Panels gibt es auch auf Englisch.
    msg = t(msg)
    if (res.status === 401 && !path.startsWith('/api/auth/')) {
      window.dispatchEvent(new Event('nexo:unauthorized'))
    }
    throw new ApiError(res.status, msg, data)
  }
  if (raw) return (await res.text()) as T
  if (res.status === 204) return undefined as T
  const text = await res.text()
  return (text ? JSON.parse(text) : undefined) as T
}

export const api = {
  get: <T>(p: string) => request<T>('GET', p),
  text: (p: string) => request<string>('GET', p, undefined, true),
  post: <T = void>(p: string, b?: unknown) => request<T>('POST', p, b ?? {}),
  put: <T = void>(p: string, b?: unknown) => request<T>('PUT', p, b),
  patch: <T = void>(p: string, b?: unknown) => request<T>('PATCH', p, b),
  del: <T = void>(p: string) => request<T>('DELETE', p),
}

// ---------- Typen ----------

export type User = { id: string; username: string; email: string; is_admin: boolean }

export type ServerState = 'offline' | 'installing' | 'starting' | 'running' | 'stopping' | 'unknown'

export type Stats = { memory_bytes: number; memory_limit_bytes: number; cpu_percent: number; pids: number; uptime_secs: number; disk_bytes?: number; disk_limit_bytes?: number; net_rx_bytes?: number; net_tx_bytes?: number }

export type Limits = { memory_mb: number; cpu_percent: number; disk_mb: number }

export type ServerSummary = {
  id: string
  name: string
  description: string
  suspended: boolean
  address: string | null
  node_public_ip: string
  limits: Limits
  state: ServerState
  installed: boolean | null
  stats: Stats | null
  template: string | null
  template_icon?: string | null
  disk?: { used_bytes: number; limit_bytes: number } | null
  node_ipv6?: string | null
  /** Server eines anderen Kunden, auf den man eingeladen wurde */
  shared?: boolean
  sleeping?: boolean
  /** Unterserver eines aufgeteilten Servers */
  parent_id?: string | null
}

export type Variable = { name: string; description: string; env: string; rules: string[] | string; editable: boolean; value: string; license?: boolean; license_url?: string; license_install?: boolean; port?: boolean; secret?: boolean; secret_set?: boolean }

/** Welche Images (z. B. Java-Versionen) zu einer Spielversion passen. */
export type Compat = { variable: string; version: string; known: boolean; allowed: string[]; recommended: string | null }

export type ServerDetail = {
  id: string
  name: string
  description: string
  image: string
  suspended: boolean
  limits: Limits
  addresses: { ip: string; port: number; primary: boolean; kind?: 'game' | 'game_extra' | 'extra'; label?: string }[]
  node_public_ip: string
  sftp: { host: string; port: number; username: string; panel_password?: boolean }
  variables: Variable[]
  state: ServerState
  installed: boolean | null
  stats: Stats | null
  template: string | null
  template_icon?: string | null
  disk?: { used_bytes: number; limit_bytes: number } | null
  node_ipv6?: string | null
  updates?: { supported: boolean; auto: boolean }
  images?: { label: string; image: string }[] | null
  compat?: Compat | null
  node_online: boolean
  /** owner = Besitzer, admin = Administrator, subuser = eingeladen */
  role?: 'owner' | 'admin' | 'subuser'
  permissions?: Permission[]
  limits_extra?: { backups: number; databases: number; backup_size_mb?: number }
  sleep?: { supported: boolean; enabled: boolean; minutes: number; sleeping: boolean }
  minecraft?: boolean
  /** Lizenz-Variablen ohne Wert – Start erst nach Eingabe durch den Kunden. */
  license_missing?: string[]
  /** Installation wartet auf eine Lizenz, die sie braucht (startet nach dem Eintragen von selbst). */
  install_waiting?: boolean
  /** Gem mit grafischer Oberfläche (Reiter „Bildschirm“). */
  desktop?: boolean
  /** Server aufteilen: Hauptserver (wenn Unterserver), erlaubte Anzahl, vorhandene Unterserver */
  split?: { parent: { id: string; name: string } | null; limit: number; children: number } | null
}

export type Permission = 'console' | 'power' | 'files' | 'backups' | 'schedules' | 'databases' | 'settings'

export const PERMISSION_LABELS: Record<Permission, { label: string; text: string }> = {
  console: { label: t('Konsole'), text: t('Ausgaben sehen und Befehle senden') },
  power: { label: t('Starten/Stoppen'), text: t('Start, Stopp, Neustart') },
  files: { label: t('Dateien'), text: t('Dateimanager und SFTP') },
  backups: { label: t('Backups'), text: t('Anlegen, wiederherstellen, herunterladen') },
  schedules: { label: t('Zeitpläne'), text: t('Automatische Aufgaben verwalten') },
  databases: { label: t('Datenbanken'), text: t('Anlegen und Zugangsdaten sehen') },
  settings: { label: t('Einstellungen'), text: t('Startparameter, Version, Neuinstallation') },
}

/** Darf der Benutzer das auf diesem Server? (Ältere Panels ohne Rechte-Angabe: ja.) */
export function can(server: ServerDetail, p: Permission) {
  return !server.permissions || server.permissions.includes(p)
}

export type FileEntry = { name: string; is_dir: boolean; is_symlink: boolean; size: number; modified: number; mode: number }

// ---------- Hilfen ----------

export function displayAddress(ip: string, port: number | string, nodeIp: string) {
  const host = ip === '0.0.0.0' || !ip ? nodeIp : ip
  return `${host}:${port}`
}

export function formatBytes(bytes: number) {
  if (!bytes) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1)
  return `${(bytes / 1024 ** i).toFixed(i === 0 ? 0 : 1)} ${units[i]}`
}

/** Datenrate (Bytes pro Sekunde) lesbar, z. B. „1.2 MB/s“. */
export function formatRate(bps: number) {
  return `${formatBytes(Math.round(bps))}/s`
}

export function formatUptime(secs: number) {
  if (!secs) return '–'
  const d = Math.floor(secs / 86400)
  const h = Math.floor((secs % 86400) / 3600)
  const m = Math.floor((secs % 3600) / 60)
  if (d) return t('{d}T {h}h', { d, h })
  if (h) return `${h}h ${m}m`
  return `${m}m ${secs % 60}s`
}

/** Datenbank-Arten. */
export const ENGINE_LABELS: Record<string, { label: string; text: string }> = {
  mysql: { label: 'MySQL / MariaDB', text: t('Für die meisten Plugins und Mods (LuckPerms, CoreProtect …), FiveM, Rust') },
  postgres: { label: 'PostgreSQL', text: t('Für Plugins und Tools, die PostgreSQL unterstützen') },
  mongodb: { label: 'MongoDB', text: t('Für Bots, Node.js-Spiele und Plugins mit MongoDB') },
}
