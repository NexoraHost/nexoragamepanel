/* eslint-disable no-control-regex -- ANSI-Steuerzeichen werden absichtlich gefiltert */
// <nexoforge-console server="…" token="…"> – Live-Konsole mit Status, Auslastung und Power-Buttons.

import { BASE_CSS, PanelClient, esc, loadBranding, themeCss } from './client'
import { t } from '../i18n'

const ANSI: Record<number, string> = {
  30: '#4b5263', 31: '#ef6b73', 32: '#8cc570', 33: '#e5c07b', 34: '#61afef', 35: '#c678dd', 36: '#56b6c2', 37: '#dcdfe4',
  90: '#7f848e', 91: '#ff7a85', 92: '#a5e075', 93: '#f0d197', 94: '#7ec2ff', 95: '#de9bf0', 96: '#6fd3df', 97: '#ffffff',
}

/** ANSI-Farben in sicheres HTML umwandeln (Text wird immer escaped). */
export function ansiToHtml(line: string): string {
  let out = ''
  let color: string | null = null
  let bold = false
  const parts = line.split(/\x1b\[([0-9;]*)m/)
  for (let i = 0; i < parts.length; i++) {
    if (i % 2 === 1) {
      const codes = parts[i] === '' ? [0] : parts[i].split(';').map(Number)
      for (let j = 0; j < codes.length; j++) {
        const c = codes[j]
        if (c === 0) [color, bold] = [null, false]
        else if (c === 1) bold = true
        else if (c === 22) bold = false
        else if (c === 39) color = null
        else if (ANSI[c]) color = ANSI[c]
        else if (c === 38 && codes[j + 1] === 2) {
          const [r, g, b] = codes.slice(j + 2, j + 5).map((n) => Math.max(0, Math.min(255, n | 0)))
          color = `rgb(${r},${g},${b})`
          j += 4
        } else if (c === 38 && codes[j + 1] === 5) {
          const n = codes[j + 2] | 0
          color = n < 16 ? (ANSI[n < 8 ? 30 + n : 82 + n] ?? null) : null
          j += 2
        }
      }
      continue
    }
    // Übrige Steuerzeichen entfernen (z. B. Cursor-Befehle von Spielen)
    const text = esc(parts[i].replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '').replace(/[\x00-\x08\x0b-\x1f\x7f]/g, ''))
    if (!text) continue
    const style = `${color ? `color:${color};` : ''}${bold ? 'font-weight:600;' : ''}`
    out += style ? `<span style="${style}">${text}</span>` : text
  }
  return out
}

const STATE_LABEL: Record<string, string> = { running: t('Online'), starting: t('Startet'), stopping: t('Stoppt'), installing: t('Installiert'), offline: t('Offline'), suspended: t('Gesperrt') }
const fmtBytes = (b: number) => (b > 1073741824 ? `${(b / 1073741824).toFixed(1)} GB` : `${Math.round(b / 1048576)} MB`)
const MAX_LINES = 1000

type ServerInfo = { name: string; state: string; suspended: boolean; limits: { memory_mb: number; cpu_percent: number }; stats: Stats | null }
type Stats = { memory_bytes: number; cpu_percent: number; uptime_secs: number }

export class NexoraGamePanelConsole extends HTMLElement {
  private client!: PanelClient
  private root = this.attachShadow({ mode: 'open' })
  private ws: WebSocket | null = null
  private stop = false
  private retry = 0
  private state = 'unknown'
  private history: string[] = []
  private cmdHistory: string[] = []
  private histPos = -1

  connectedCallback() {
    this.stop = false
    this.client = new PanelClient(this)
    const height = this.getAttribute('height') || '420px'
    this.root.innerHTML = `<style id="theme"></style><style>${BASE_CSS}
      .out{height:${esc(height)};overflow-y:auto;background:var(--nf-bg);padding:10px 14px;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:12.5px;line-height:1.5;white-space:pre-wrap;word-break:break-word}
      .daemon{color:var(--nf-accent)}
      form{display:flex;align-items:center;gap:8px;padding:8px 10px;border-top:1px solid var(--nf-line)}
      form input{flex:1;background:transparent;border:0;font-family:ui-monospace,Menlo,monospace;font-size:13px}
      .stats{display:flex;gap:14px}
    </style>
    <div class="box" part="box">
      <div class="bar"><div class="grow"><div class="title" id="name">…</div><div class="muted stats" id="stats"></div></div>
        <span class="badge" id="state"><span class="dot"></span><span>…</span></span>
        <span id="power"></span></div>
      <div id="err"></div>
      <div class="out" id="out" role="log" aria-live="polite"></div>
      <form id="form"><span style="color:var(--nf-accent)">›</span><input id="cmd" placeholder="${esc(t('Befehl eingeben … (↑/↓ Verlauf)'))}" autocomplete="off" aria-label="${esc(t('Konsolenbefehl'))}"></form>
    </div>`
    loadBranding(this.client.base).then((theme) => (this.root.getElementById('theme')!.textContent = themeCss(theme)))
    this.renderPower()
    this.root.getElementById('form')!.addEventListener('submit', (e) => (e.preventDefault(), this.send()))
    this.root.getElementById('cmd')!.addEventListener('keydown', (e) => this.historyKey(e as KeyboardEvent))
    this.refreshInfo()
    this.connect()
  }

  disconnectedCallback() {
    this.stop = true
    this.ws?.close()
  }

  private error(msg: string) {
    this.root.getElementById('err')!.innerHTML = msg ? `<div class="error">${esc(msg)}</div>` : ''
  }

  private renderPower() {
    const el = this.root.getElementById('power')!
    const scopes = this.client.knownScopes
    if (scopes ? !scopes.includes('power') : !this.getAttribute('token-url')) {
      el.innerHTML = ''
      return
    }
    const off = this.state === 'offline'
    el.innerHTML = `<button class="ok" data-a="start" ${off ? '' : 'disabled'}>${t('Start')}</button>
      <button data-a="restart" ${off || this.state === 'installing' ? 'disabled' : ''}>${t('Neustart')}</button>
      <button class="bad" data-a="${this.state === 'stopping' ? 'kill' : 'stop'}" ${off || this.state === 'installing' ? 'disabled' : ''}>${this.state === 'stopping' ? t('Kill') : t('Stop')}</button>`
    el.querySelectorAll('button').forEach((b) =>
      b.addEventListener('click', async () => {
        b.disabled = true
        try {
          await this.client.json('POST', '/power', { action: b.dataset.a })
          this.error('')
        } catch (e) {
          this.error((e as Error).message)
        }
      }),
    )
  }

  private setState(s: string) {
    this.state = s
    const el = this.root.getElementById('state')!
    el.className = `badge s-${s}`
    el.lastElementChild!.textContent = STATE_LABEL[s] ?? s
    this.renderPower()
    this.dispatchEvent(new CustomEvent('nexoforge-state', { detail: { state: s } }))
  }

  private setStats(s: Stats | null, limitMb?: number) {
    if (!s) return
    const mem = limitMb ? `${fmtBytes(s.memory_bytes)} / ${fmtBytes(limitMb * 1048576)}` : fmtBytes(s.memory_bytes)
    this.root.getElementById('stats')!.innerHTML = `<span>RAM ${mem}</span><span>CPU ${s.cpu_percent.toFixed(0)} %</span>`
  }

  private limitMb = 0
  private async refreshInfo() {
    try {
      const i = await this.client.json<ServerInfo>('GET', '')
      this.root.getElementById('name')!.textContent = i.name
      this.limitMb = i.limits.memory_mb
      this.setStats(i.stats, this.limitMb)
      if (this.state === 'unknown') this.setState(i.suspended ? 'suspended' : i.state)
    } catch (e) {
      this.error((e as Error).message)
    }
  }

  private print(lines: string[], reset = false) {
    const out = this.root.getElementById('out')!
    const atBottom = out.scrollHeight - out.scrollTop - out.clientHeight < 40
    if (reset) {
      this.history = []
      out.innerHTML = ''
    }
    const html = lines.map((l) => `<div${(l.startsWith('[NexoraGamePanel]') || l.startsWith('[NexoForge]')) ? ' class="daemon"' : ''}>${ansiToHtml(l) || '&nbsp;'}</div>`).join('')
    out.insertAdjacentHTML('beforeend', html)
    this.history.push(...lines)
    while (out.childElementCount > MAX_LINES) out.firstElementChild!.remove()
    if (atBottom || reset) out.scrollTop = out.scrollHeight
  }

  private async connect() {
    if (this.stop) return
    try {
      const ticket = await this.client.json<{ websocket_url: string }>('POST', '/console-ticket')
      const ws = new WebSocket(ticket.websocket_url)
      this.ws = ws
      ws.onopen = () => {
        this.retry = 0
        this.error('')
        this.renderPower()
      }
      ws.onmessage = (ev) => {
        const m = JSON.parse(ev.data)
        if (m.event === 'history') this.print(m.data, true)
        else if (m.event === 'console') this.print([m.data])
        else if (m.event === 'status') this.setState(m.data)
        else if (m.event === 'stats') this.setStats(m.data, this.limitMb)
        else if (m.event === 'error') this.error(t(m.data))
      }
      ws.onclose = () => this.reconnect()
    } catch (e) {
      this.error((e as Error).message)
      this.reconnect()
    }
  }

  private reconnect() {
    if (this.stop) return
    this.retry = Math.min(this.retry + 1, 6)
    setTimeout(() => this.connect(), 500 * 2 ** this.retry)
  }

  private send() {
    const input = this.root.getElementById('cmd') as HTMLInputElement
    const c = input.value.trim()
    if (!c || this.ws?.readyState !== WebSocket.OPEN) return
    this.ws.send(JSON.stringify({ event: 'command', data: c }))
    this.cmdHistory = [c, ...this.cmdHistory.filter((x) => x !== c)].slice(0, 50)
    this.histPos = -1
    input.value = ''
  }

  private historyKey(e: KeyboardEvent) {
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
    e.preventDefault()
    this.histPos = Math.max(-1, Math.min(this.cmdHistory.length - 1, this.histPos + (e.key === 'ArrowUp' ? 1 : -1)))
    ;(this.root.getElementById('cmd') as HTMLInputElement).value = this.histPos === -1 ? '' : this.cmdHistory[this.histPos]
  }
}
