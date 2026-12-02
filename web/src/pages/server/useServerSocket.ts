import { useCallback, useEffect, useRef, useState } from 'react'
import type { ServerState, Stats } from '../../api'
import { t } from '../../i18n'

type Listener = (line: string) => void
const MAX_LINES = 1000
/** Verlaufspunkte für die Graphen (bei offener Konsole alle 2 s → 3 Minuten). */
export const HISTORY_POINTS = 90

/** Ein Messpunkt für die Graphen; Netzwerk als Rate (Bytes/s) aus den Zählern seit dem Start. */
export type Sample = { cpu: number; memory: number; rx: number; tx: number }

/** Live-Verbindung zur Konsole eines Servers (Status, Statistiken, Ausgaben) mit Auto-Reconnect. */
export function useServerSocket(id: string, enabled: boolean) {
  const [state, setState] = useState<ServerState>('unknown')
  const [stats, setStats] = useState<Stats | null>(null)
  const [history, setHistory] = useState<Sample[]>([])
  const last = useRef<{ at: number; rx: number; tx: number } | null>(null)
  const [connected, setConnected] = useState(false)
  const [error, setError] = useState('')
  const lines = useRef<string[]>([])
  const listeners = useRef(new Set<Listener>())
  const resetListeners = useRef(new Set<() => void>())
  const ws = useRef<WebSocket | null>(null)

  useEffect(() => {
    if (!enabled) return
    let stop = false
    let paused = false
    let retry = 0
    let timer: ReturnType<typeof setTimeout>
    let hideTimer: ReturnType<typeof setTimeout> | undefined

    const connect = () => {
      const proto = location.protocol === 'https:' ? 'wss:' : 'ws:'
      const sock = new WebSocket(`${proto}//${location.host}/api/servers/${id}/ws`)
      ws.current = sock
      sock.onopen = () => {
        retry = 0
        setConnected(true)
        setError('')
      }
      sock.onmessage = (ev) => {
        const msg = JSON.parse(ev.data) as { event: string; data: unknown }
        switch (msg.event) {
          case 'history':
            lines.current = (msg.data as string[]).slice(-MAX_LINES)
            resetListeners.current.forEach((l) => l())
            break
          case 'console': {
            const line = msg.data as string
            lines.current.push(line)
            // Selten kürzen statt bei jeder Zeile (spart Kopien bei schneller Ausgabe).
            if (lines.current.length > MAX_LINES * 1.5) lines.current = lines.current.slice(-MAX_LINES)
            listeners.current.forEach((l) => l(line))
            break
          }
          case 'status':
            setState(msg.data as ServerState)
            if (msg.data === 'offline') {
              last.current = null
              setHistory([])
            }
            break
          case 'stats': {
            const st = msg.data as Stats
            setStats(st)
            const now = performance.now()
            const rx = st.net_rx_bytes ?? 0
            const tx = st.net_tx_bytes ?? 0
            const prev = last.current
            const secs = prev ? (now - prev.at) / 1000 : 0
            // Zähler laufen seit dem Start; nach einem Neustart beginnen sie wieder bei 0.
            const rate = (cur: number, old: number) => (secs > 0 ? Math.max(0, cur >= old ? cur - old : cur) / secs : 0)
            last.current = { at: now, rx, tx }
            if (prev) {
              const sample = { cpu: st.cpu_percent, memory: st.memory_bytes, rx: rate(rx, prev.rx), tx: rate(tx, prev.tx) }
              setHistory((h) => (h.length >= HISTORY_POINTS ? [...h.slice(1 - HISTORY_POINTS), sample] : [...h, sample]))
            }
            break
          }
          case 'error':
            setError(t(String(msg.data)))
            break
        }
      }
      sock.onclose = () => {
        if (ws.current === sock) setConnected(false)
        if (stop || paused || ws.current !== sock) return
        retry = Math.min(retry + 1, 6)
        // Zufällig gestreut: Nach einem Panel-Neustart verbinden sich nicht alle Tabs im selben Moment neu.
        timer = setTimeout(connect, 500 * 2 ** retry * (0.5 + Math.random()))
      }
    }
    // Tab länger als 1 Minute im Hintergrund: Verbindung trennen (spart Node und Panel);
    // beim Zurückkehren sofort neu verbinden (Verlauf kommt mit).
    const onVisibility = () => {
      clearTimeout(hideTimer)
      if (document.hidden) {
        hideTimer = setTimeout(() => {
          paused = true
          clearTimeout(timer)
          ws.current?.close()
        }, 60_000)
      } else if (paused) {
        paused = false
        retry = 0
        connect()
      }
    }
    document.addEventListener('visibilitychange', onVisibility)
    connect()
    return () => {
      stop = true
      clearTimeout(timer)
      clearTimeout(hideTimer)
      document.removeEventListener('visibilitychange', onVisibility)
      ws.current?.close()
    }
  }, [id, enabled])

  const send = useCallback((command: string) => {
    if (ws.current?.readyState === WebSocket.OPEN) {
      ws.current.send(JSON.stringify({ event: 'command', data: command }))
      return true
    }
    return false
  }, [])

  const onLine = useCallback((l: Listener) => {
    listeners.current.add(l)
    return () => void listeners.current.delete(l)
  }, [])

  const onReset = useCallback((l: () => void) => {
    resetListeners.current.add(l)
    return () => void resetListeners.current.delete(l)
  }, [])

  return { state, stats, history, connected, error, lines, send, onLine, onReset }
}

export type ServerSocket = ReturnType<typeof useServerSocket>
