import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { Link } from 'react-router'
import { ArrowDownRight, ArrowUpRight, Check, ChevronDown, Copy, Cpu, Database, HardDrive, Info, Layers, Loader2, Network, Plus, Terminal, Trash2 } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Meter, Modal, PageHeader, Select, Spinner, Switch, Table, cx } from '../../components/ui'
import { CPU_BADGE, CPU_CLASSES, CPU_LABEL, ghz, type CpuClass, type CpuSettings, type NodeCpu } from './cpu'
import { t } from '../../i18n'

type Node = {
  id: string
  name: string
  url: string
  public_ip: string
  memory_mb: number
  disk_mb: number
  maintenance: boolean
  servers: number
  memory_used_mb: number
  ports_free: number
  ports_total: number
  online: boolean
  cpu?: NodeCpu
  overbook?: Overbook
  system: { version: string; network_mode: string; host: { cpus: number; memory_mb: number }; quota?: 'kernel' | 'measured'; apparmor?: boolean; usage?: { memory_total_mb: number; memory_used_mb: number; memory_cache_mb?: number; file_cache_mb?: number; load1: number; disk_used_mb?: number; disk_total_mb?: number }; ipv6?: { enabled: boolean; addresses: string[] }; firewall?: 'ufw' | 'firewalld' | 'nftables' | 'none'; api_allow?: { restricted: boolean; local_only: boolean; caller: string }; cache_limit_percent?: number } | null
}

type Recommendation = { level: 'wait' | 'ok' | 'raise' | 'lower'; percent: number; text: string }
type Overbook = { percent: number; capacity_mb: number; measured_hours: number | null; used_of_booked_p95: number | null; memory_p95: number | null; load_p95: number | null; recommendation: Recommendation }
export type Placement = { placement: 'fill' | 'balance'; auto: boolean; max_percent: number; target_percent: number; cpu_max_percent: number; cpu_load_limit: number }

/** Vorschläge zum Umverteilen, wenn ein Node fast voll ist (ausführen nur per Klick – die Adresse ändert sich). */
function TransferSuggestions() {
  const [list, setList] = useState<{ server_id: string; server: string; memory_mb: number; from: string; to: string; reason: string }[]>([])
  useEffect(() => {
    api.get<typeof list>('/api/admin/transfer/suggestions').then(setList).catch(() => {})
  }, [])
  if (list.length === 0) return null
  return (
    <Card className="mb-4 border-warn/30">
      <CardHeader title={t('Umverteilen empfohlen')} subtitle={t('Diese Nodes sind fast voll. Ein Umzug dauert kurz und ändert die Adresse des Servers – deshalb nur auf Klick (Alle Server → Umziehen).')} />
      <div className="divide-y divide-line text-sm">
        {list.map((x) => (
          <div key={x.server_id} className="flex flex-wrap items-center justify-between gap-2 px-5 py-3">
            <span><b>{x.server}</b> ({x.memory_mb} MB): {x.from} → {x.to}</span>
            <span className="text-xs text-muted">{t(x.reason)}</span>
          </div>
        ))}
      </div>
    </Card>
  )
}

/** Ist auf einem Node noch Platz für einen typischen Server (1 GB RAM, freie CPU, Port, keine Dauerlast)? */
/** Warum auf einem Node kein Platz mehr für einen typischen Server (1 GB RAM, 1 Kern, 1 Port) ist – leer = Platz frei. */
function fullReasons(n: Node): string[] {
  const why: string[] = []
  const ramFree = (n.overbook?.capacity_mb ?? n.memory_mb) - n.memory_used_mb
  const c = n.cpu
  if (n.ports_free === 0) why.push(n.ports_total === 0 ? t('keine Ports') : t('keine freien Ports'))
  if (ramFree < 1024) why.push(t('RAM voll'))
  if (c?.capacity_percent && (c.booked_percent ?? 0) + 100 > c.capacity_percent) why.push(t('CPU voll vergeben'))
  if (c?.load30 != null && c.load30 >= (c.load_limit ?? 100)) why.push(t('CPU-Last zu hoch'))
  return why
}

const gb = (mb: number) => `${(mb / 1024).toFixed(1).replace(/\.0$/, '')} GB`

/** Übersicht je CPU-Klasse: echte Ausstattung, was davon noch vergeben werden kann, Platte und Last. */
function ClassSummary({ nodes, classes }: { nodes: Node[]; classes: boolean }) {
  const groups: { key: string; label: ReactNode; items: Node[] }[] = classes
    ? CPU_CLASSES.map((c) => ({ key: c, label: <span className={`rounded-full px-2 py-0.5 text-xs ${CPU_BADGE[c]}`}>{CPU_LABEL[c]}</span>, items: nodes.filter((n) => n.cpu?.class === c) }))
    : [{ key: 'all', label: <span className="text-sm font-medium">{t('Alle Nodes')}</span>, items: nodes }]
  return (
    <Card className="mb-6">
      <CardHeader title={t('Kapazität')} subtitle={t('Groß: noch vergebbar · klein: echte Ausstattung der Nodes. „Voll“ = kein Platz mehr für einen Server mit 1 GB RAM und einem Kern.')} />
      <Table head={[classes ? t('Klasse') : '', t('Nodes'), t('Frei / voll'), 'RAM', 'CPU', t('Platte'), t('CPU-Last Ø')]}>
        {groups.map((g) => {
          const active = g.items.filter((n) => n.online && !n.maintenance)
          const reasons = active.map(fullReasons)
          const full = reasons.filter((r) => r.length > 0).length
          const why = [...new Set(reasons.flat())]
          const sum = (f: (n: Node) => number) => active.reduce((acc, n) => acc + f(n), 0)
          const ramFree = sum((n) => Math.max(0, (n.overbook?.capacity_mb ?? n.memory_mb) - n.memory_used_mb))
          const ramPhys = sum((n) => n.system?.usage?.memory_total_mb ?? n.system?.host.memory_mb ?? n.memory_mb)
          const ramGiven = sum((n) => n.memory_mb)
          const reserve = ramPhys > 0 ? Math.round((1 - ramGiven / ramPhys) * 100) : 0
          const cpuFree = sum((n) => Math.max(0, (n.cpu?.capacity_percent ?? 0) - (n.cpu?.booked_percent ?? 0)))
          const cores = sum((n) => n.cpu?.cores || n.system?.host.cpus || 0)
          const diskTotal = sum((n) => n.system?.usage?.disk_total_mb ?? 0)
          const diskFree = sum((n) => Math.max(0, (n.system?.usage?.disk_total_mb ?? 0) - (n.system?.usage?.disk_used_mb ?? 0)))
          const loads = active.map((n) => n.cpu?.load30).filter((v): v is number => v != null)
          const load = loads.length ? loads.reduce((a, b) => a + b, 0) / loads.length : null
          const offline = g.items.length - active.length
          const small = 'block text-xs text-muted'
          return (
            <tr key={g.key} className={cx('border-b border-line last:border-0', g.items.length === 0 && 'opacity-50')}>
              <td className="px-5 py-3">{g.label}</td>
              <td className="px-5 py-3 text-sm tabular-nums">{g.items.length}{offline > 0 && <span className={small}>{t('{n} offline/Wartung', { n: offline })}</span>}</td>
              <td className="px-5 py-3 text-sm tabular-nums">
                <span className="text-ok">{active.length - full}</span> / <span className={full ? 'text-warn' : 'text-muted'}>{full}</span>
                {why.length > 0 && <span className={cx(small, 'text-warn')}>{why.join(', ')}</span>}
              </td>
              <td className="px-5 py-3 text-sm tabular-nums">
                {t('{v} frei', { v: gb(ramFree) })}
                {ramPhys > 0 && <span className={small}>{t('von {v}', { v: gb(ramPhys) })}{reserve > 0 ? ` · ${t('{n} % Reserve', { n: reserve })}` : ''}</span>}
              </td>
              <td className="px-5 py-3 text-sm tabular-nums">
                {cores > 0 ? t('{n} Kerne frei', { n: (cpuFree / 100).toFixed(1).replace(/\.0$/, '') }) : '–'}
                {cores > 0 && <span className={small}>{t('{n} echte Kerne', { n: cores })}</span>}
              </td>
              <td className="px-5 py-3 text-sm tabular-nums">
                {diskTotal > 0 ? <>{t('{v} frei', { v: gb(diskFree) })}<span className={small}>{t('von {v}', { v: gb(diskTotal) })}</span></> : '–'}
              </td>
              <td className={cx('px-5 py-3 text-sm tabular-nums', load != null && load >= 75 && 'text-warn')}>{load == null ? '–' : `${load.toFixed(0)} %`}</td>
            </tr>
          )
        })}
      </Table>
    </Card>
  )
}

/** Eine Einstellung: links Name und Kurzbeschreibung, rechts das Bedienelement. */
export function SettingRow({ title, hint, children }: { title: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="grid items-center gap-x-6 gap-y-2 border-b border-line px-5 py-4 last:border-0 sm:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]">
      <div>
        <p className="text-sm font-medium">{title}</p>
        {hint && <p className="mt-0.5 text-xs text-muted">{hint}</p>}
      </div>
      <div className="flex flex-wrap items-center gap-2 sm:justify-end">{children}</div>
    </div>
  )
}

/** Längere Erklärung – nur auf Wunsch aufgeklappt. */
export function MoreInfo({ children }: { children: ReactNode }) {
  return (
    <details className="group border-t border-line px-5 py-3 text-xs text-muted">
      <summary className="flex cursor-pointer list-none items-center gap-1.5 hover:text-fg"><Info className="size-3.5" />{t('So funktioniert es')}<ChevronDown className="size-3.5 transition-transform group-open:rotate-180" /></summary>
      <div className="mt-2 space-y-1.5 leading-relaxed">{children}</div>
    </details>
  )
}

/** Speichern-Leiste einer Karte (nur bei Änderungen sichtbar) mit Rückmeldung. */
function SaveBar({ dirty, onSave, onReset, msg }: { dirty: boolean; onSave: () => void; onReset: () => void; msg: { ok: boolean; text: string } | null }) {
  if (!dirty && !msg) return null
  return (
    <div className="flex flex-wrap items-center justify-end gap-2 border-t border-line bg-surface-2/40 px-5 py-3">
      {msg && <span className={cx('mr-auto text-sm', msg.ok ? 'text-ok' : 'text-bad')}>{msg.text}</span>}
      {dirty && <><Button variant="ghost" onClick={onReset}>{t('Verwerfen')}</Button><Button onClick={onSave}>{t('Speichern')}</Button></>}
    </div>
  )
}

function Unit({ value, onChange, min, max, step, unit, width = '!w-24' }: { value: number; onChange: (v: number) => void; min: number; max: number; step?: number | string; unit: string; width?: string }) {
  return (
    <span className="flex items-center gap-2">
      <Input type="number" min={min} max={max} step={step} value={value} onChange={(e) => onChange(+e.target.value)} className={`${width} text-right`} />
      <span className="text-sm text-muted">{unit}</span>
    </span>
  )
}

/** Vergebbarer RAM eines Nodes (Rest bleibt als Reserve fürs System) – änderbar. */
function MemoryLimit({ n, onChange }: { n: Node; onChange: () => void }) {
  const phys = n.system?.usage?.memory_total_mb ?? n.system?.host.memory_mb
  async function edit() {
    const v = prompt(t('Wie viel RAM (MB) darf auf „{name}“ an Gameserver vergeben werden? Der Rest bleibt fürs System.', { name: n.name }), String(n.memory_mb))
    if (!v) return
    const mb = parseInt(v, 10)
    if (!mb || mb < 512) return alert(t('Bitte eine Zahl ab 512 eingeben.'))
    try {
      await api.patch(`/api/admin/nodes/${n.id}`, { memory_mb: mb })
      onChange()
    } catch (e) {
      alert((e as Error).message)
    }
  }
  return (
    <p className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted">
      <span>{t('Vergebbar: {v} von {p} physisch', { v: gb(n.memory_mb), p: phys ? gb(phys) : '?' })}{phys ? ` · ${t('{n} % Reserve fürs System', { n: Math.max(0, Math.round((1 - n.memory_mb / phys) * 100)) })}` : ''}</span>
      <button type="button" onClick={edit} className="text-accent hover:underline">{t('Ändern')}</button>
    </p>
  )
}

/** Datei-Cache begrenzen – wichtig, wenn der Node als VM läuft und der Host den Cache als belegt zählt. */
function CacheLimit({ n, onChange }: { n: Node; onChange: () => void }) {
  const use = n.system?.usage
  const limit = n.system?.cache_limit_percent
  if (!use || limit == null) return null
  const cache = use.file_cache_mb ?? use.memory_cache_mb ?? 0
  const pct = use.memory_total_mb ? Math.round((cache / use.memory_total_mb) * 100) : 0
  async function change(v: number) {
    try {
      await api.patch(`/api/admin/nodes/${n.id}`, { cache_limit_percent: v })
      onChange()
    } catch (e) {
      alert((e as Error).message)
    }
  }
  return (
    <p className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted">
      <span title={t('Linux nutzt freien RAM als Zwischenspeicher für Dateien. Für die Gameserver ist das harmlos, aber VM-Hosts wie Proxmox zählen ihn als belegten RAM. Mit einer Grenze gibt der Node den Cache frei, sobald er größer wird.')}>
        {t('Datei-Cache: {v} ({p} % vom RAM)', { v: gb(cache), p: pct })}
      </span>
      <label className="flex items-center gap-1">
        {t('höchstens')}
        <select className="rounded border border-line bg-surface px-1 py-0.5 text-xs" value={limit} onChange={(e) => change(Number(e.target.value))} aria-label={t('Grenze für den Datei-Cache')}>
          <option value={0}>{t('ohne Grenze')}</option>
          {[10, 20, 30, 40, 50, 60, 70, 80, 90].map((v) => <option key={v} value={v}>{v} %</option>)}
        </select>
      </label>
    </p>
  )
}

/** Ports automatisch vergeben: Bereich und Blockgröße; aus = Ports pro Node von Hand. */
export function PortSettings() {
  type P = { auto: boolean; from: number; to: number; block: number }
  const [f, setF] = useState<P | null>(null)
  const [orig, setOrig] = useState<P | null>(null)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  useEffect(() => {
    api.get<P>('/api/admin/settings/ports').then((v) => { setF(v); setOrig(v) }).catch(() => {})
  }, [])
  if (!f || !orig) return null
  const dirty = JSON.stringify(f) !== JSON.stringify(orig)
  const set = (p: Partial<P>) => { setF({ ...f, ...p }); setMsg(null) }
  async function save(next = f!) {
    setMsg(null)
    try {
      const r = await api.put<{ added: number }>('/api/admin/settings/ports', next)
      setOrig(next)
      setMsg({ ok: true, text: r.added ? t('Gespeichert – {n} Ports vergeben.', { n: r.added }) : t('Gespeichert.') })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    }
  }
  return (
    <Card>
      <CardHeader
        title={<span className="flex items-center gap-2"><Network className="size-4 text-accent" />{t('Ports')}</span>}
        subtitle={f.auto ? t('Neue Nodes bekommen automatisch Ports; wird der Vorrat knapp, kommen weitere dazu.') : t('Aus – Ports trägst du pro Node unter „Nodes → Ports“ selbst ein.')}
        actions={<Switch on={f.auto} onChange={(v) => { const n = { ...f, auto: v }; setF(n); save(n) }} label={t('Ports automatisch vergeben')} />}
      />
      {f.auto && (
        <>
          <SettingRow title={t('Portbereich')} hint={t('Aus diesem Bereich werden Ports vergeben. Ports, die auf dem Node schon belegt sind, werden übersprungen.')}>
            <Unit value={f.from} onChange={(v) => set({ from: v })} min={1024} max={65535} unit={t('bis')} width="!w-28" />
            <Unit value={f.to} onChange={(v) => set({ to: v })} min={1024} max={65535} unit="" width="!w-28" />
          </SettingRow>
          <SettingRow title={t('Ports pro Block')} hint={t('So viele kommen auf einmal dazu (bei neuen Nodes und wenn weniger als 10 frei sind).')}>
            <Unit value={f.block} onChange={(v) => set({ block: v })} min={10} max={1000} step={10} unit={t('Ports')} />
          </SettingRow>
          <MoreInfo>
            <p>{t('Von Hand eingetragene Ports bleiben unverändert. Hat ein Node eine Firewall, muss der Bereich dort freigegeben sein – die Node-Seite zeigt den passenden Befehl.')}</p>
          </MoreInfo>
        </>
      )}
      <SaveBar dirty={f.auto && dirty} msg={msg} onSave={() => save()} onReset={() => { setF(orig); setMsg(null) }} />
    </Card>
  )
}

/** Verteilung der Server und Überbuchung (manuell oder automatisch). */
export function PlacementSettings({ cfg, onSaved }: { cfg: Placement; onSaved: () => void }) {
  const [f, setF] = useState(cfg)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const dirty = JSON.stringify(f) !== JSON.stringify(cfg)
  const set = (p: Partial<Placement>) => { setF({ ...f, ...p }); setMsg(null) }
  async function save() {
    setMsg(null)
    try {
      await api.put('/api/admin/settings/placement', f)
      setMsg({ ok: true, text: t('Gespeichert.') })
      onSaved()
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    }
  }
  const opts: [Placement['placement'], string, string][] = [
    ['fill', t('Nacheinander'), t('Erst ein Node voll, dann der nächste – leere Nodes bleiben frei (Wartung, Abschalten).')],
    ['balance', t('Ausgleichend'), t('Jeder neue Server kommt auf den leersten Node – alle ungefähr gleich belegt.')],
  ]
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Layers className="size-4 text-accent" />{t('Verteilung & Überbuchung')}</span>} subtitle={t('Wohin neue Server kommen und wie viel RAM vergeben werden darf.')} />
      <SettingRow title={t('Neue Server verteilen')} hint={opts.find((o) => o[0] === f.placement)?.[2]}>
        <div className="flex rounded-lg border border-line p-0.5 text-sm">
          {opts.map(([k, label]) => (
            <button key={k} type="button" onClick={() => set({ placement: k })} className={cx('rounded-md px-3 py-1.5', f.placement === k ? 'bg-accent/15 font-medium text-accent' : 'text-muted hover:text-fg')}>{label}</button>
          ))}
        </div>
      </SettingRow>
      <SettingRow title={t('Überbuchung automatisch anpassen')} hint={f.auto ? t('Das Panel stellt jeden Node anhand der Messwerte selbst ein.') : t('Du übernimmst Empfehlungen je Node per Klick.')}>
        <Switch on={f.auto} onChange={(v) => set({ auto: v })} label={t('Überbuchung automatisch anpassen')} />
      </SettingRow>
      <SettingRow title={t('Überbuchung höchstens')} hint={t('100 % = keine Überbuchung. Vergeben wird bis zu dieser Menge des physischen RAMs.')}>
        <Unit value={f.max_percent} onChange={(v) => set({ max_percent: v })} min={100} max={400} step={5} unit="%" />
      </SettingRow>
      <SettingRow title={t('Ziel: echter RAM-Verbrauch')} hint={t('So voll darf ein Node in Wirklichkeit werden, wenn er voll gebucht ist.')}>
        <Unit value={f.target_percent} onChange={(v) => set({ target_percent: v })} min={30} max={95} step={5} unit="%" />
      </SettingRow>
      <SettingRow title={t('CPU höchstens vergeben')} hint={t('Summe der CPU-Limits aller Server je Kern. 100 % = ein Kern pro 100 % Limit, 300 % = dreifach. Server ohne Limit zählen wie ein Kern.')}>
        <Unit value={f.cpu_max_percent} onChange={(v) => set({ cpu_max_percent: v })} min={100} max={1000} step={25} unit="%" />
      </SettingRow>
      <SettingRow title={t('Keine neuen Server ab CPU-Last')} hint={t('Echte CPU-Auslastung des Nodes im Mittel der letzten 30 Minuten.')}>
        <Unit value={f.cpu_load_limit} onChange={(v) => set({ cpu_load_limit: v })} min={30} max={100} step={5} unit="%" />
      </SettingRow>
      <MoreInfo>
        <p>{t('Das Panel misst alle 5 Minuten den echten RAM-Verbrauch und die CPU-Last jedes Nodes und empfiehlt daraus die Überbuchung (ab 6 Stunden Messdaten).')}</p>
        <p>{f.auto ? t('Automatisch: Senkungen sofort, Erhöhungen höchstens +10 % pro Tag und erst nach 24 Stunden Messdaten – nie über das Maximum.') : t('Empfehlungen übernimmst du je Node per Klick.')}</p>
        <p>{t('Jeder Gameserver bleibt dabei hart auf seinen eigenen RAM begrenzt.')}</p>
      </MoreInfo>
      <SaveBar dirty={dirty} msg={msg} onSave={save} onReset={() => { setF(cfg); setMsg(null) }} />
    </Card>
  )
}

/** Überbuchung eines Nodes: Wert, echte Auslastung und Empfehlung. */
function NodeOverbook({ n, auto, max, onChange }: { n: Node; auto: boolean; max: number; onChange: (pct: number) => void }) {
  const ob = n.overbook
  const [pct, setPct] = useState(ob?.percent ?? 100)
  if (!ob) return null
  const rec = ob.recommendation
  const use = n.system?.usage
  return (
    <div className="mb-4 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
        <span className="text-muted">
          {t('Überbuchung')} {ob.percent > 100 ? <span className="font-medium text-fg">{ob.percent} %</span> : t('aus')} · {t('vergeben werden bis zu')} <span className="text-fg">{ob.capacity_mb} MB</span>
        </span>
        {auto ? (
          <span className="rounded-full bg-accent/10 px-2 py-0.5 text-xs text-accent">{t('automatisch')}</span>
        ) : (
          <span className="flex items-center gap-1">
            <Input aria-label={t('Überbuchung in Prozent')} type="number" min={100} max={max} step={5} value={pct} onChange={(e) => setPct(+e.target.value)} className="!w-20 !py-1 text-sm" />
            <span className="text-sm text-muted">%</span>
            {pct !== ob.percent && <Button variant="secondary" onClick={() => onChange(pct)}>{t('Setzen')}</Button>}
          </span>
        )}
      </div>
      {use && <Meter label={t('RAM echt genutzt (jetzt)')} value={use.memory_used_mb} max={use.memory_total_mb || 1} detail={`${use.memory_used_mb} / ${use.memory_total_mb} MB`} />}
      <div className={`flex items-start gap-2 rounded-lg px-3 py-2 text-xs ${rec.level === 'raise' ? 'bg-ok/10 text-ok' : rec.level === 'lower' ? 'bg-warn/10 text-warn' : 'bg-surface-2/60 text-muted'}`}>
        {rec.level === 'raise' ? <ArrowUpRight className="mt-0.5 size-3.5 shrink-0" /> : rec.level === 'lower' ? <ArrowDownRight className="mt-0.5 size-3.5 shrink-0" /> : <Layers className="mt-0.5 size-3.5 shrink-0" />}
        <span className="flex-1">
          {t(rec.text)}
          {ob.measured_hours != null && rec.level !== 'wait' && (
            <span className="block opacity-80">
              {t('Messwerte: {h} Std. · RAM bis {ram} % · CPU bis {cpu} %', { h: ob.measured_hours, ram: ob.memory_p95 ?? '–', cpu: ob.load_p95 ?? '–' })}{ob.used_of_booked_p95 != null ? ` · ${t('genutzt vom Gebuchten: {n} %', { n: ob.used_of_booked_p95 })}` : ''}
            </span>
          )}
        </span>
        {!auto && (rec.level === 'raise' || rec.level === 'lower') && rec.percent !== ob.percent && (
          <Button variant="secondary" onClick={() => onChange(rec.percent)}>{t('{n} % übernehmen', { n: rec.percent })}</Button>
        )}
      </div>
    </div>
  )
}

/** CPU-Klassen: an/aus, Takt-Grenzen und Ausweichen auf stärkere Nodes. */
export function CpuClassSettings({ cfg, counts, onSaved }: { cfg: CpuSettings; counts: Record<CpuClass, number>; onSaved: () => void }) {
  const initial = { ...cfg, mid: cfg.mid_mhz / 1000, high: cfg.high_mhz / 1000 }
  const [f, setF] = useState(initial)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const dirty = f.upgrade !== cfg.upgrade || Math.round(f.mid * 1000) !== cfg.mid_mhz || Math.round(f.high * 1000) !== cfg.high_mhz
  async function save(next = f) {
    setMsg(null)
    try {
      await api.put('/api/admin/settings/cpu', { enabled: next.enabled, upgrade: next.upgrade, mid_mhz: Math.round(next.mid * 1000), high_mhz: Math.round(next.high * 1000) })
      setMsg({ ok: true, text: t('Gespeichert.') })
      onSaved()
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    }
  }
  return (
    <Card>
      <CardHeader
        title={<span className="flex items-center gap-2"><Cpu className="size-4 text-accent" />{t('CPU-Klassen')}</span>}
        subtitle={f.enabled ? t('Kunden buchen eine Prozessor-Klasse; neue Server landen auf einem passenden Node.') : t('Aus – Server landen auf dem Node mit dem meisten freien RAM.')}
        actions={<Switch on={f.enabled} onChange={(v) => { const n = { ...f, enabled: v }; setF(n); save(n) }} label={t('CPU-Klassen')} />}
      />
      {f.enabled && (
        <>
          <div className="grid gap-2 border-b border-line px-5 py-4 sm:grid-cols-3">
            {CPU_CLASSES.map((c) => (
              <div key={c} className="flex items-center justify-between gap-2 rounded-lg bg-surface-2/50 px-3 py-2 text-sm">
                <span className={`rounded-full px-2 py-0.5 text-xs ${CPU_BADGE[c]}`}>{CPU_LABEL[c]}</span>
                <span className="text-xs text-muted">{c === 'standard' ? t('unter {n} GHz', { n: f.mid }) : c === 'performance' ? t('ab {n} GHz', { n: f.mid }) : t('ab {n} GHz', { n: f.high })} · <span className="text-fg">{counts[c] === 1 ? t('1 Node') : t('{n} Nodes', { n: counts[c] ?? 0 })}</span></span>
              </div>
            ))}
          </div>
          <SettingRow title={t('Performance ab')} hint={t('Ab diesem Takt gilt ein Node als „Performance“.')}>
            <Unit value={f.mid} onChange={(v) => setF({ ...f, mid: v })} min={0.5} max={10} step="0.1" unit="GHz" />
          </SettingRow>
          <SettingRow title={t('High-End ab')} hint={t('Ab diesem Takt gilt ein Node als „High-End“.')}>
            <Unit value={f.high} onChange={(v) => setF({ ...f, high: v })} min={0.5} max={10} step="0.1" unit="GHz" />
          </SettingRow>
          <SettingRow title={t('Wenn voll: stärkere Klasse nutzen')} hint={t('Ist kein Node der gebuchten Klasse frei, kommt der Server auf eine stärkere.')}>
            <Switch on={f.upgrade} onChange={(v) => setF({ ...f, upgrade: v })} label={t('Wenn voll: stärkere Klasse nutzen')} />
          </SettingRow>
          <MoreInfo>
            <p>{t('Ohne Angabe beim Anlegen kommt ein Server in die schwächste passende Klasse – starke Nodes bleiben für die frei, die sie gebucht haben.')}</p>
            <p>{t('Maßgeblich ist der höchste Takt, den der Node meldet (Turbo, falls der Server ihn preisgibt – in VMs oft nur der Basistakt). Je Node lässt sich die Klasse auch fest einstellen.')}</p>
          </MoreInfo>
        </>
      )}
      <SaveBar dirty={f.enabled && dirty} msg={msg} onSave={() => save()} onReset={() => { setF({ ...initial, enabled: f.enabled }); setMsg(null) }} />
    </Card>
  )
}

type Alloc = { id: string; ip: string; port: number; server_id: string | null; server_name: string | null; conflict?: boolean }

function NodeForm({ onDone }: { onDone: () => void }) {
  const [f, setF] = useState({ name: '', url: 'https://', token: '', fingerprint: '', public_ip: '', memory_mb: 16384, disk_mb: 102400 })
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      await api.post('/api/admin/nodes', { ...f, public_ip: f.public_ip || undefined, fingerprint: f.fingerprint || undefined })
      onDone()
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <form onSubmit={submit} className="space-y-4">
      {error && <Alert>{error}</Alert>}
      <Field label={t('Name')}><Input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} required placeholder={t('z. B. FRA-01')} /></Field>
      <Field label={t('Daemon-URL')} hint={t('Adresse des Node-Daemons, z. B. https://203.0.113.10:8443')}>
        <Input value={f.url} onChange={(e) => setF({ ...f, url: e.target.value })} required />
      </Field>
      <Field label={t('Daemon-Token')} hint={t('NODE_TOKEN aus der .env des Nodes. Wird verschlüsselt gespeichert.')}>
        <Input type="password" value={f.token} onChange={(e) => setF({ ...f, token: e.target.value })} required />
      </Field>
      <Field label={t('Zertifikats-Fingerprint')} hint={t('Zeigt der Node-Installer an (oder: nexo-node fingerprint). Schützt die Verbindung vor Angreifern.')}>
        <Input value={f.fingerprint} onChange={(e) => setF({ ...f, fingerprint: e.target.value })} placeholder="AB:CD:EF:…" className="font-mono text-xs" required={f.url.startsWith('https://')} />
      </Field>
      <Field label={t('Öffentliche IP')} hint={t('Wird Spielern als Serveradresse angezeigt.')}>
        <Input value={f.public_ip} onChange={(e) => setF({ ...f, public_ip: e.target.value })} placeholder="203.0.113.10" />
      </Field>
      <div className="grid grid-cols-2 gap-4">
        <Field label={t('RAM für Server (MB)')}><Input type="number" min={512} value={f.memory_mb} onChange={(e) => setF({ ...f, memory_mb: +e.target.value })} /></Field>
        <Field label={t('Speicher (MB)')}><Input type="number" min={1024} value={f.disk_mb} onChange={(e) => setF({ ...f, disk_mb: +e.target.value })} /></Field>
      </div>
      <div className="flex justify-end"><Button type="submit" loading={busy}>{t('Verbindung testen & speichern')}</Button></div>
    </form>
  )
}

/** Befehl mit eigenem Kopier-Knopf. */
function CmdBox({ step, title, cmd }: { step: number; title: string; cmd: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <div className="space-y-1.5">
      <p className="text-xs font-medium"><span className="mr-1.5 inline-grid size-5 place-items-center rounded-full bg-accent/15 text-accent">{step}</span>{title}</p>
      <div className="relative rounded-lg border border-line bg-bg p-3 pr-12 font-mono text-xs break-all">
        {cmd || '…'}
        <button
          onClick={() => {
            navigator.clipboard?.writeText(cmd)
            setCopied(true)
            setTimeout(() => setCopied(false), 1500)
          }}
          className="absolute top-2 right-2 rounded p-1.5 text-muted hover:bg-surface-2 hover:text-fg"
          aria-label={t('Befehl kopieren')}
        >
          {copied ? <Check className="size-4 text-ok" /> : <Copy className="size-4" />}
        </button>
      </div>
    </div>
  )
}

/**
 * „Node hinzufügen“: fertige Befehle mit Einmal-Link – der Node meldet sich selbst an.
 * Absichtlich zwei Schritte statt „curl … | bash“: Browser wie Opera (Einfügeschutz) blockieren
 * das Kopieren solcher Befehle. Frische Server haben oft kein curl – Schritt 1 holt es nach.
 */
function JoinCommand({ known, onJoined }: { known: string[]; onJoined: () => void }) {
  const [cmd, setCmd] = useState<{ fetch: string; join: string } | null>(null)
  const [error, setError] = useState('')
  const [joined, setJoined] = useState<string | null>(null)
  useEffect(() => {
    api
      .post<{ token: string; installer_url: string; join_url?: string }>('/api/admin/nodes/join-token')
      .then((r) => setCmd({
        fetch: `command -v curl >/dev/null || { apt-get update -qq && apt-get install -y -qq curl ca-certificates >/dev/null; }; curl -fsSLo nexora-install.sh ${r.installer_url}`,
        join: `bash nexora-install.sh node --join ${r.join_url ?? `${location.origin}/api/join/${r.token}`}`,
      }))
      .catch((e) => setError(e.message))
  }, [])
  // Warten, bis der neue Node auftaucht.
  useEffect(() => {
    if (!cmd || joined) return
    const timer = setInterval(async () => {
      const list = await api.get<Node[]>('/api/admin/nodes').catch(() => [])
      const fresh = list.find((n) => !known.includes(n.id))
      if (fresh) {
        setJoined(fresh.name)
        onJoined()
      }
    }, 3000)
    return () => clearInterval(timer)
  }, [cmd, joined, known, onJoined])
  if (error) return <Alert>{error}</Alert>
  return (
    <div className="space-y-4 text-sm">
      <p>{t('Führe diese zwei Befehle nacheinander als')} <b>root</b> {t('auf der neuen Maschine aus (Debian 12/13 oder Ubuntu 22.04/24.04). Sie installieren alles und verbinden den Node automatisch mit diesem Panel.')}</p>
      <CmdBox step={1} title={t('Installer laden')} cmd={cmd?.fetch ?? ''} />
      <CmdBox step={2} title={t('Node verbinden')} cmd={cmd?.join ?? ''} />
      <p className="text-xs text-muted">{t('Der Link ist einmalig und 1 Stunde gültig.')}</p>
      {joined ? (
        <Alert kind="ok">{t('Node „{name}“ ist verbunden! Füge jetzt unter „Ports“ die Spiel-Ports hinzu.', { name: joined })}</Alert>
      ) : (
        <div className="flex items-center gap-2 text-muted"><Loader2 className="size-4 animate-spin" /> {t('Warte auf den Node …')}</div>
      )}
    </div>
  )
}

function Allocations({ node, onChange }: { node: Node; onChange: () => void }) {
  const [list, setList] = useState<Alloc[] | null>(null)
  const [f, setF] = useState({ ip: '0.0.0.0', ports: '' })
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error'; text: string } | null>(null)
  const load = useCallback(() => void api.get<Alloc[]>(`/api/admin/nodes/${node.id}/allocations`).then(setList), [node.id])
  useEffect(load, [load])
  async function add(e: FormEvent) {
    e.preventDefault()
    try {
      const r = await api.post<{ added: number; skipped_busy?: number[]; skipped_duplicate?: number[] }>(`/api/admin/nodes/${node.id}/allocations`, f)
      const parts = [r.added === 1 ? t('1 Port hinzugefügt') : t('{n} Ports hinzugefügt', { n: r.added })]
      const list = (p: number[]) => (p.length > 8 ? `${p.slice(0, 8).join(', ')} …` : p.join(', '))
      if (r.skipped_duplicate?.length) parts.push(t('übersprungen, weil schon vorhanden: {p}', { p: list(r.skipped_duplicate) }))
      if (r.skipped_busy?.length) parts.push(t('übersprungen, weil der Node sie selbst nutzt: {p}', { p: list(r.skipped_busy) }))
      setMsg({ kind: r.added === 0 && parts.length > 1 ? 'error' : 'ok', text: parts.join(' – ') })
      setF({ ...f, ports: '' })
      load()
      onChange()
    } catch (err) {
      setMsg({ kind: 'error', text: (err as Error).message })
    }
  }
  async function reassign(a: Alloc) {
    try {
      const r = await api.post<{ port: number }>(`/api/admin/allocations/${a.id}/reassign`)
      setMsg({ kind: 'ok', text: t('„{server}“ hat jetzt Port {port} statt {old} – gilt nach dem nächsten Neustart des Servers', { server: a.server_name ?? '', port: r.port, old: a.port }) })
    } catch (err) {
      setMsg({ kind: 'error', text: (err as Error).message })
    }
    load()
    onChange()
  }
  async function remove(a: Alloc) {
    await api.del(`/api/admin/allocations/${a.id}`).catch((e) => setMsg({ kind: 'error', text: e.message }))
    load()
    onChange()
  }
  return (
    <div className="space-y-4">
      <form onSubmit={add} className="grid gap-3 sm:grid-cols-[1fr_2fr_auto] sm:items-end">
        <Field label={t('IP')} hint={t('0.0.0.0 = alle IPs des Nodes')}><Input value={f.ip} onChange={(e) => setF({ ...f, ip: e.target.value })} /></Field>
        <Field label={t('Ports')} hint={t('z. B. 25565-25600, 27015')}><Input value={f.ports} onChange={(e) => setF({ ...f, ports: e.target.value })} required /></Field>
        <Button type="submit" icon={<Plus className="size-4" />} className="mb-5">{t('Hinzufügen')}</Button>
      </form>
      {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
      {!list ? <Spinner /> : (
        <div className="max-h-80 overflow-y-auto rounded-lg border border-line">
          <Table head={[t('Adresse'), t('Belegt durch'), '']}>
            {list.map((a) => (
              <tr key={a.id}>
                <td className="px-5 py-2 font-mono text-xs">{a.ip}:{a.port}</td>
                <td className="px-5 py-2 text-muted">
                  {a.server_name ?? <span className="text-ok">{t('frei')}</span>}
                  {a.conflict && <span className="ml-2 text-bad">{t('doppelt belegt')}</span>}
                </td>
                <td className="px-5 py-2 text-right">
                  {a.conflict && (
                    <button onClick={() => reassign(a)} className="rounded px-2 py-1 text-xs text-bad hover:bg-bad/10">{t('Neu vergeben')}</button>
                  )}
                  {!a.server_id && (
                    <button onClick={() => remove(a)} className="rounded p-1 text-muted hover:text-bad" aria-label={t('Port entfernen')}><Trash2 className="size-4" /></button>
                  )}
                </td>
              </tr>
            ))}
          </Table>
        </div>
      )}
    </div>
  )
}

/** Zusammenhängende Ports zu Bereichen zusammenfassen. */
function ranges(ports: number[]): [number, number][] {
  const out: [number, number][] = []
  for (const p of [...new Set(ports)].sort((a, b) => a - b)) {
    const last = out[out.length - 1]
    if (last && p === last[1] + 1) last[1] = p
    else out.push([p, p])
  }
  return out
}

/** Firewall auf dem Node: Befehle, um die Spielerports freizugeben. */
type NodeDb = { installed: boolean; running: boolean; last_success: boolean | null; log: string | null; version: string | null; tls?: boolean; host_id: string | null; error: string | null }

/** MariaDB direkt auf dem Node einrichten – Kunden-Datenbanken liegen dann neben dem Spiel. */
function NodeDatabase({ node }: { node: Node }) {
  const [st, setSt] = useState<NodeDb | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const load = useCallback(() => {
    api.get<NodeDb>(`/api/admin/nodes/${node.id}/database`).then((v) => { setSt(v); setError('') }).catch((e) => setError(e.message))
  }, [node.id])
  useEffect(load, [load])
  // Während der Einrichtung alle 3 s nachsehen.
  useEffect(() => {
    if (!st?.running && !busy) return
    const id = setInterval(load, 3000)
    return () => clearInterval(id)
  }, [st?.running, busy, load])
  useEffect(() => { if (st && !st.running) setBusy(false) }, [st])
  async function start() {
    setError('')
    setBusy(true)
    try {
      await api.post(`/api/admin/nodes/${node.id}/database`)
      setTimeout(load, 1500)
    } catch (e) {
      setError((e as Error).message)
      setBusy(false)
    }
  }
  if (!st && !error) return <Spinner />
  const running = busy || !!st?.running
  const ready = !!st?.installed && !!st.host_id && !running
  return (
    <div className="space-y-4 text-sm">
      <p className="text-muted">{t('MariaDB läuft dann direkt auf diesem Node – auf demselben Server wie die Spiele. Kein Umweg übers Netz, keine zusätzliche Latenz. Kunden legen ihre Datenbanken selbst im Server unter „Datenbanken“ an; jede bekommt einen eigenen Benutzer, der nur auf diese eine Datenbank zugreifen darf.')}</p>
      {error && <Alert kind="error">{error}</Alert>}
      {st?.error && <Alert kind="error">{t(st.error)}</Alert>}
      {ready && (
        <Alert kind="ok">
          {t('MariaDB ist eingerichtet und als Datenbank-Server dieses Nodes eingetragen.')}{st?.version && st.version !== 'test' ? ` (${st.version})` : ''}{' '}
          <Link to="/admin/databases" className="font-medium underline">{t('Zu den Datenbank-Servern')}</Link>
        </Alert>
      )}
      {ready && !st?.tls && <Alert kind="info">{t('Diese MariaDB wurde vor Version 0.1.16 eingerichtet und nimmt Verbindungen von außen noch unverschlüsselt an. Node aktualisieren (passiert dann automatisch) oder „Erneut einrichten“ klicken.')}</Alert>}
      {!st?.installed && !running && st?.last_success === false && <Alert kind="error">{t('Die letzte Einrichtung ist fehlgeschlagen – Details im Protokoll unten.')}</Alert>}
      <ul className="list-disc space-y-1 pl-5 text-muted">
        <li>{t('Gameserver erreichen die Datenbank über die IP des Nodes, Port 3306.')}</li>
        <li>{t('Kunden können sich auch von außen verbinden (z. B. mit HeidiSQL) – nur verschlüsselt (SSL/TLS). Port 3306/TCP muss dafür in einer externen Firewall offen sein.')}</li>
        <li>{t('Das Panel bekommt ein eigenes Verwaltungskonto, das nur von der IP des Panels aus funktioniert – ebenfalls nur verschlüsselt, mit geprüftem Zertifikat.')}</li>
        <li>{t('MariaDB nutzt RAM und Platte des Nodes – bei sehr vollen Nodes etwas Reserve lassen.')}</li>
      </ul>
      {(running || (st?.log && !ready)) && (
        <pre className="max-h-64 overflow-auto rounded-md border border-line bg-bg p-3 text-xs whitespace-pre-wrap">{st?.log || t('Wird gestartet …')}</pre>
      )}
      <div className="flex justify-end gap-2">
        {running ? (
          <Button loading disabled>{t('Wird eingerichtet … (1–3 Minuten)')}</Button>
        ) : (
          <Button icon={<Database className="size-4" />} variant={ready ? 'secondary' : 'primary'} onClick={start}>
            {st?.installed ? t('Erneut einrichten') : t('MariaDB einrichten')}
          </Button>
        )}
      </div>
    </div>
  )
}

/** Node-API auf die Adresse des Panels beschränken (NODE_API_ALLOW). */
function ApiAllowHelp({ node, onClose }: { node: Node; onClose: () => void }) {
  const ip = node.system?.api_allow?.caller ?? ''
  const f = '/etc/nexoforge/node.env'
  const text = `grep -q '^NODE_API_ALLOW=' ${f} && sed -i 's/^NODE_API_ALLOW=.*/NODE_API_ALLOW=${ip}/' ${f} || echo 'NODE_API_ALLOW=${ip}' >> ${f}\nsystemctl restart nexoforge-node`
  return (
    <Modal open onClose={onClose} title={t('Node-API absichern: {name}', { name: node.name })} wide>
      <div className="space-y-4 text-sm">
        <Alert kind="info">{t('Die Node-API nimmt im Moment Verbindungen von jeder Adresse an (geschützt durch den Node-Schlüssel). Sicherer: nur das Panel zulassen. Das Panel verbindet sich gerade von {ip}.', { ip })}</Alert>
        <p>{t('Auf dem Node als root ausführen (laufende Gameserver bleiben an):')}</p>
        <pre className="overflow-auto whitespace-pre-wrap break-all rounded-lg border border-line bg-bg p-3 font-mono text-xs">{text}</pre>
        <p className="text-xs text-muted">{t('Ändert sich später die Adresse des Panels (Umzug, neue IP), muss sie hier neu eingetragen werden – sonst ist der Node nicht erreichbar. Mehrere Adressen mit Komma trennen.')}</p>
        <Button variant="secondary" onClick={() => navigator.clipboard?.writeText(text)}>{t('Kopieren')}</Button>
      </div>
    </Modal>
  )
}

function FirewallHelp({ node, onClose }: { node: Node; onClose: () => void }) {
  const [ports, setPorts] = useState<number[] | null>(null)
  useEffect(() => {
    api.get<Alloc[]>(`/api/admin/nodes/${node.id}/allocations`).then((l) => setPorts(l.map((a) => a.port))).catch(() => setPorts([]))
  }, [node.id])
  const fw = node.system?.firewall
  const rs = ranges(ports ?? [])
  const cmds = fw === 'ufw'
    ? rs.flatMap(([a, b]) => ['tcp', 'udp'].map((pr) => `ufw allow ${a === b ? a : `${a}:${b}`}/${pr}`))
    : fw === 'firewalld'
      ? [...rs.flatMap(([a, b]) => ['tcp', 'udp'].map((pr) => `firewall-cmd --permanent --add-port=${a === b ? a : `${a}-${b}`}/${pr}`)), 'firewall-cmd --reload']
      : rs.length ? [`nft add rule inet filter input tcp dport { ${rs.map(([a, b]) => (a === b ? a : `${a}-${b}`)).join(', ')} } accept`, `nft add rule inet filter input udp dport { ${rs.map(([a, b]) => (a === b ? a : `${a}-${b}`)).join(', ')} } accept`] : []
  const text = cmds.join('\n')
  return (
    <Modal open onClose={onClose} title={t('Firewall auf {name}', { name: node.name })} wide>
      <div className="space-y-4 text-sm">
        <Alert kind="info">{t('Auf diesem Node ist eine Firewall ({fw}) aktiv. Spieler erreichen Server – und den Schlafmodus – nur, wenn die Ports freigegeben sind.', { fw: fw ?? '' })}</Alert>
        {ports === null ? <Spinner /> : !rs.length ? <p className="text-muted">{t('Dieser Node hat noch keine Ports. Lege zuerst Ports an.')}</p> : (
          <>
            <p>{t('Auf dem Node als root ausführen:')}</p>
            <pre className="max-h-72 overflow-auto rounded-lg border border-line bg-bg p-3 font-mono text-xs">{text}</pre>
            {fw === 'nftables' && <p className="text-xs text-muted">{t('Tabelle/Kette („inet filter input“) an deine Regeln anpassen.')}</p>}
            <Button variant="secondary" onClick={() => navigator.clipboard?.writeText(text)}>{t('Kopieren')}</Button>
          </>
        )}
      </div>
    </Modal>
  )
}

export default function Nodes() {
  const [nodes, setNodes] = useState<Node[] | null>(null)
  const [creating, setCreating] = useState(false)
  const [joining, setJoining] = useState(false)
  const [ports, setPorts] = useState<Node | null>(null)
  const [firewall, setFirewall] = useState<Node | null>(null)
  const [apiAllow, setApiAllow] = useState<Node | null>(null)
  const [database, setDatabase] = useState<Node | null>(null)
  const [error, setError] = useState('')
  const [cpu, setCpu] = useState<{ settings: CpuSettings; nodes_per_class: Record<CpuClass, number> } | null>(null)
  const [placement, setPlacement] = useState<Placement | null>(null)
  const load = useCallback(() => {
    api.get<Placement>('/api/admin/settings/placement').then(setPlacement).catch(() => {})
    api.get<Node[]>('/api/admin/nodes').then(setNodes).catch((e) => setError(e.message))
    api.get<{ settings: CpuSettings; nodes_per_class: Record<CpuClass, number> }>('/api/admin/settings/cpu').then(setCpu).catch(() => {})
  }, [])
  useEffect(load, [load])
  // Aus der Suche: zum Node springen (#node-<id>), sobald die Liste da ist.
  useEffect(() => {
    if (nodes && location.hash) document.getElementById(location.hash.slice(1))?.scrollIntoView({ block: 'start' })
  }, [nodes])

  async function setOverbook(n: Node, percent: number) {
    setError('')
    await api.patch(`/api/admin/nodes/${n.id}`, { overbook_percent: percent }).catch((e) => setError(e.message))
    load()
  }

  async function setClass(n: Node, value: string) {
    setError('')
    await api.patch(`/api/admin/nodes/${n.id}`, { cpu_class: value }).catch((e) => setError(e.message))
    load()
  }

  async function remove(n: Node) {
    if (!confirm(t('Node „{name}“ entfernen?', { name: n.name }))) return
    await api.del(`/api/admin/nodes/${n.id}`).catch((e) => setError(e.message))
    load()
  }
  async function toggleIpv6(n: Node) {
    const on = !n.system?.ipv6?.enabled
    if (on && !n.system?.ipv6?.addresses.length && !confirm(t('Dieser Node hat keine öffentliche IPv6-Adresse. Trotzdem einschalten?'))) return
    setError('')
    await api.patch(`/api/admin/nodes/${n.id}`, { ipv6: on }).catch((e) => setError(e.message))
    load()
  }
  async function toggleMaintenance(n: Node) {
    await api.patch(`/api/admin/nodes/${n.id}`, { maintenance: !n.maintenance })
    load()
  }

  return (
    <>
      <PageHeader
        title={t('Nodes')}
        subtitle={t('Maschinen, auf denen Gameserver laufen')}
        actions={
          <>
            <Button variant="ghost" onClick={() => setCreating(true)}>{t('Manuell verbinden')}</Button>
            <Button icon={<Terminal className="size-4" />} onClick={() => setJoining(true)}>{t('Node hinzufügen')}</Button>
          </>
        }
      />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}
      {nodes && nodes.length > 0 && <ClassSummary nodes={nodes} classes={!!cpu?.settings.enabled} />}
      <TransferSuggestions />
      <p className="mb-4 text-sm text-muted">{t('Platzierung, Überbuchung, CPU-Klassen und automatische Ports stellst du unter')} <Link className="text-accent hover:underline" to="/admin/settings/servers">{t('Einstellungen → Server & Nodes')}</Link> {t('ein.')}</p>
      {!nodes ? <Spinner /> : nodes.length === 0 ? (
        <Card><Empty icon={<HardDrive className="size-6" />} title={t('Noch kein Node')} text={t('Ein Befehl auf der Gameserver-Maschine genügt – sie verbindet sich danach automatisch.')} action={<Button icon={<Plus className="size-4" />} onClick={() => setJoining(true)}>{t('Node hinzufügen')}</Button>} /></Card>
      ) : (
        <div className="grid gap-4 lg:grid-cols-2">
          {nodes.map((n) => (
            <div key={n.id} id={`node-${n.id}`} className="scroll-mt-24 rounded-xl target:ring-2 target:ring-accent">
            <Card className="p-5">
              <div className="mb-4 flex items-start justify-between gap-3">
                <div>
                  <div className="flex items-center gap-2">
                    <span className={`size-2 rounded-full ${n.online ? 'bg-ok' : 'bg-bad'}`} />
                    <h3 className="font-semibold">{n.name}</h3>
                    {n.maintenance && <span className="rounded-full bg-warn/10 px-2 py-0.5 text-xs text-warn">{t('Wartung')}</span>}
                  </div>
                  <p className="mt-1 font-mono text-xs text-muted">{n.url}</p>
                </div>
                <div className="text-right text-xs text-muted">
                  {n.system ? <>v{n.system.version} · {n.system.host.cpus === 1 ? t('1 Kern') : t('{n} Kerne', { n: n.system.host.cpus })} · {t('Netz: {mode}', { mode: n.system.network_mode })}</> : t('offline')}
                </div>
              </div>
              {n.cpu && (
                <div className="mb-3 flex flex-wrap items-center justify-between gap-2 rounded-lg bg-surface-2/60 px-3 py-2 text-sm">
                  <span className="flex min-w-0 items-center gap-2">
                    <Cpu className="size-4 shrink-0 text-muted" />
                    <span className="truncate" title={n.cpu.model}>{n.cpu.model || t('Prozessor unbekannt')}</span>
                    <span className="shrink-0 text-muted">· {ghz(n.cpu.mhz)}</span>
                  </span>
                  {cpu?.settings.enabled && (
                    <span className="flex items-center gap-2">
                      <span className={`rounded-full px-2 py-0.5 text-xs ${CPU_BADGE[n.cpu.class]}`}>{CPU_LABEL[n.cpu.class]}</span>
                      <Select aria-label={t('CPU-Klasse')} value={n.cpu.fixed ? n.cpu.class : 'auto'} onChange={(e) => setClass(n, e.target.value)} className="!w-auto !py-1 text-xs">
                        <option value="auto">{t('Automatisch')}</option>
                        {CPU_CLASSES.map((c) => <option key={c} value={c}>{t('Fest: {label}', { label: CPU_LABEL[c] })}</option>)}
                      </Select>
                    </span>
                  )}
                </div>
              )}
              {n.system && (
                <div className="mb-4 flex flex-wrap gap-2 text-xs">
                  <span className={`rounded-full px-2 py-0.5 ${n.system.ipv6?.enabled ? 'bg-ok/10 text-ok' : 'bg-surface-2 text-muted'}`}>
                    IPv6 {n.system.ipv6?.enabled ? `${t('an')}${n.system.ipv6.addresses[0] ? ` · ${n.system.ipv6.addresses[0]}` : ''}` : t('aus')}
                  </span>
                  {n.system.firewall && n.system.firewall !== 'none' && (
                    <button type="button" onClick={() => setFirewall(n)} className="rounded-full bg-warn/10 px-2 py-0.5 text-warn hover:bg-warn/20" title={t('Spielerports in der Firewall freigeben')}>
                      {t('Firewall aktiv ({fw}) – Ports prüfen', { fw: n.system.firewall })}
                    </button>
                  )}
                  {n.system.api_allow && !n.system.api_allow.local_only && (n.system.api_allow.restricted ? (
                    <span className="rounded-full bg-ok/10 px-2 py-0.5 text-ok" title={t('Die Node-API nimmt nur Verbindungen von freigegebenen Adressen an.')}>{t('Node-API nur für das Panel')}</span>
                  ) : (
                    <button type="button" onClick={() => setApiAllow(n)} className="rounded-full bg-warn/10 px-2 py-0.5 text-warn hover:bg-warn/20" title={t('Node-API auf die Adresse des Panels beschränken')}>
                      {t('Node-API für alle Adressen offen')}
                    </button>
                  ))}
                  {n.system.apparmor === false && (
                    <span className="rounded-full bg-warn/10 px-2 py-0.5 text-warn" title={t('Ohne AppArmor fehlt eine Schutzschicht für die Gameserver. Auf Debian/Ubuntu: apt install apparmor, dann Neustart.')}>
                      {t('AppArmor fehlt')}
                    </span>
                  )}
                  <span className={`rounded-full px-2 py-0.5 ${n.system.quota === 'kernel' ? 'bg-ok/10 text-ok' : 'bg-surface-2 text-muted'}`} title={n.system.quota === 'kernel' ? t('Plattenplatz wird vom Kernel hart begrenzt') : t('Plattenplatz wird gemessen; bei Überschreitung wird der Server gestoppt. Für harte Grenzen: XFS oder ext4 mit prjquota.')}>
                    {t('Speicherlimits: {mode}', { mode: n.system.quota === 'kernel' ? t('Kernel (hart)') : t('gemessen') })}
                  </span>
                </div>
              )}
              {placement && <NodeOverbook key={n.overbook?.percent} n={n} auto={placement.auto} max={placement.max_percent} onChange={(p) => setOverbook(n, p)} />}
              <div className="space-y-3">
                {n.cpu?.capacity_percent ? (
                  <Meter label={t('CPU vergeben ({cores} Kerne)', { cores: n.cpu.cores ?? 0 })} value={n.cpu.booked_percent ?? 0} max={n.cpu.capacity_percent} detail={`${n.cpu.booked_percent ?? 0} / ${n.cpu.capacity_percent} %`} />
                ) : null}
                {n.cpu?.load30 != null && (
                  <Meter label={t('CPU echt (Ø 30 Minuten)')} value={n.cpu.load30} max={100} detail={`${n.cpu.load30.toFixed(1)} %${n.cpu.load30 >= (n.cpu.load_limit ?? 100) ? ` · ${t('keine neuen Server')}` : ''}`} />
                )}
                {n.system?.usage?.disk_total_mb ? (
                  <Meter label={t('Platte (gesamt, inkl. System und Images)')} value={n.system.usage.disk_used_mb ?? 0} max={n.system.usage.disk_total_mb} detail={`${gb(n.system.usage.disk_used_mb ?? 0)} / ${gb(n.system.usage.disk_total_mb)}`} />
                ) : null}
                <MemoryLimit n={n} onChange={load} />
                <CacheLimit n={n} onChange={load} />
                <Meter label={t('RAM vergeben')} value={n.memory_used_mb} max={n.overbook?.capacity_mb || n.memory_mb} detail={`${n.memory_used_mb} / ${n.overbook?.capacity_mb ?? n.memory_mb} MB${n.overbook && n.overbook.percent > 100 ? ` ${t('(physisch {n} MB)', { n: n.memory_mb })}` : ''}`} />
                <Meter label={t('Ports belegt')} value={n.ports_total - n.ports_free} max={n.ports_total || 1} detail={`${n.ports_total - n.ports_free} / ${n.ports_total}`} />
              </div>
              <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-line pt-4">
                <span className="text-sm text-muted">{n.servers === 1 ? t('1 Server') : t('{n} Server', { n: n.servers })} · IP {n.public_ip}</span>
                <div className="flex flex-wrap gap-2">
                  <Button variant="secondary" icon={<Network className="size-4" />} onClick={() => setPorts(n)}>{t('Ports')}</Button>
                  <Button variant="secondary" icon={<Database className="size-4" />} onClick={() => setDatabase(n)} disabled={!n.online}>{t('Datenbank')}</Button>
                  {n.system && n.system.network_mode === 'bridge' && (
                    <Button variant="ghost" onClick={() => toggleIpv6(n)} title={t('IPv6 für Gameserver – wirkt bei laufenden Servern nach dem nächsten Neustart')}>
                      {n.system.ipv6?.enabled ? t('IPv6 aus') : t('IPv6 an')}
                    </Button>
                  )}
                  <Button variant="ghost" onClick={() => toggleMaintenance(n)}>{n.maintenance ? t('Wartung beenden') : t('Wartung')}</Button>
                  <Button variant="ghost" onClick={() => remove(n)} disabled={n.servers > 0} title={n.servers > 0 ? t('Erst alle Server entfernen') : undefined} aria-label={t('Node entfernen')}><Trash2 className="size-4" /></Button>
                </div>
              </div>
            </Card>
            </div>
          ))}
        </div>
      )}
      <Modal open={joining} onClose={() => setJoining(false)} title={t('Node hinzufügen')} wide>
        {joining && <JoinCommand known={(nodes ?? []).map((n) => n.id)} onJoined={load} />}
      </Modal>
      <Modal open={creating} onClose={() => setCreating(false)} title={t('Node manuell verbinden')}>
        <NodeForm onDone={() => { setCreating(false); load() }} />
      </Modal>
      <Modal open={!!ports} onClose={() => setPorts(null)} title={t('Ports – {name}', { name: ports?.name ?? '' })} wide>
        {ports && <Allocations node={ports} onChange={load} />}
      </Modal>
      <Modal open={!!database} onClose={() => { setDatabase(null); load() }} title={t('Datenbank auf {name}', { name: database?.name ?? '' })} wide>
        {database && <NodeDatabase node={database} />}
      </Modal>
      {firewall && <FirewallHelp node={firewall} onClose={() => setFirewall(null)} />}
      {apiAllow && <ApiAllowHelp node={apiAllow} onClose={() => setApiAllow(null)} />}
    </>
  )
}
