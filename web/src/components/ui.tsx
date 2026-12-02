import { useEffect, useLayoutEffect, useRef, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes } from 'react'
import { Loader2, X } from 'lucide-react'
import type { ServerState } from '../api'
import { t } from '../i18n'

export function cx(...c: (string | false | null | undefined)[]) {
  return c.filter(Boolean).join(' ')
}

type Variant = 'primary' | 'secondary' | 'danger' | 'ghost' | 'success'

const variants: Record<Variant, string> = {
  primary: 'bg-accent text-on-accent hover:bg-accent-strong shadow-[0_1px_0_rgb(255_255_255/0.18)_inset,0_4px_14px_-6px_var(--color-accent)]',
  secondary: 'bg-surface-2 text-fg border border-line hover:border-accent/50',
  danger: 'bg-bad/15 text-bad border border-bad/30 hover:bg-bad/25',
  success: 'bg-ok/15 text-ok border border-ok/30 hover:bg-ok/25',
  ghost: 'text-muted hover:text-fg hover:bg-surface-2',
}

export function Button({
  variant = 'primary',
  loading,
  icon,
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; loading?: boolean; icon?: ReactNode }) {
  return (
    <button
      {...rest}
      disabled={rest.disabled || loading}
      className={cx(
        'nf-btn inline-flex items-center justify-center gap-2 rounded-md px-3.5 py-2 text-sm font-semibold transition-colors',
        variant === 'primary' && 'nf-btn-primary',
        'disabled:cursor-not-allowed disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-accent',
        variants[variant],
        className,
      )}
    >
      {loading ? <Loader2 className="size-4 animate-spin" /> : icon}
      {children}
    </button>
  )
}

export function Card({ className, children }: { className?: string; children: ReactNode }) {
  return <div className={cx('nf-card rounded-lg border border-line bg-surface', className)}>{children}</div>
}

export function CardHeader({ title, subtitle, actions }: { title: ReactNode; subtitle?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-start justify-between gap-3 border-b border-line px-5 py-4">
      <div>
        <h2 className="font-semibold">{title}</h2>
        {subtitle && <p className="mt-0.5 text-sm text-muted">{subtitle}</p>}
      </div>
      {actions && <div className="flex flex-wrap gap-2">{actions}</div>}
    </div>
  )
}

export function Field({ label, hint, children }: { label: ReactNode; hint?: ReactNode; children: ReactNode }) {
  return (
    <label className="block">
      <span className="mb-1.5 block text-sm font-medium">{label}</span>
      {children}
      {hint && <span className="mt-1 block text-xs text-muted">{hint}</span>}
    </label>
  )
}

const inputCls =
  'w-full rounded-md border border-line bg-bg px-3 py-2 text-sm placeholder:text-muted/60 focus:border-accent focus:outline-none focus:ring-2 focus:ring-accent/20 disabled:opacity-60'

export function Input(props: InputHTMLAttributes<HTMLInputElement>) {
  return <input {...props} className={cx(inputCls, props.className)} />
}

export function Select(props: SelectHTMLAttributes<HTMLSelectElement>) {
  return <select {...props} className={cx(inputCls, 'appearance-none', props.className)} />
}

export function Textarea(props: React.ComponentProps<'textarea'>) {
  return <textarea {...props} className={cx(inputCls, 'font-mono', props.className)} />
}

const stateMeta: Record<ServerState, { label: string; cls: string; dot: string }> = {
  running: { label: t('Online'), cls: 'text-ok bg-ok/10', dot: 'bg-ok' },
  starting: { label: t('Startet'), cls: 'text-warn bg-warn/10', dot: 'bg-warn animate-pulse' },
  stopping: { label: t('Stoppt'), cls: 'text-warn bg-warn/10', dot: 'bg-warn animate-pulse' },
  installing: { label: t('Installiert'), cls: 'text-accent bg-accent/10', dot: 'bg-accent animate-pulse' },
  offline: { label: t('Offline'), cls: 'text-muted bg-surface-2', dot: 'bg-muted' },
  unknown: { label: t('Unbekannt'), cls: 'text-bad bg-bad/10', dot: 'bg-bad' },
}

export function StateBadge({ state, suspended, sleeping }: { state: ServerState; suspended?: boolean; sleeping?: boolean }) {
  if (suspended)
    return <span className="inline-flex items-center gap-1.5 rounded-sm bg-bad/10 px-2 py-0.5 font-mono text-[11px] font-medium uppercase tracking-wider text-bad">{t('Gesperrt')}</span>
  if (sleeping && state === 'offline')
    return <span className="inline-flex items-center gap-1.5 rounded-sm bg-accent/10 px-2 py-0.5 font-mono text-[11px] font-medium uppercase tracking-wider text-accent" title={t('Startet automatisch, sobald sich jemand verbindet')}>💤 {t('Schläft')}</span>
  const m = stateMeta[state] ?? stateMeta.unknown
  return (
    <span className={cx('inline-flex items-center gap-1.5 rounded-sm px-2 py-0.5 font-mono text-[11px] font-medium uppercase tracking-wider', m.cls)}>
      <span className={cx('size-1.5 rounded-[1px]', m.dot)} />
      {m.label}
    </span>
  )
}

export function Meter({ value, max, label, detail }: { value: number; max: number; label: string; detail: string }) {
  const pct = max > 0 ? Math.min(100, (value / max) * 100) : 0
  const color = pct > 90 ? 'bg-bad' : pct > 70 ? 'bg-warn' : 'bg-accent'
  return (
    <div>
      <div className="mb-1 flex justify-between text-xs">
        <span className="text-muted">{label}</span>
        <span className="font-mono text-[11px] tabular-nums">{detail}</span>
      </div>
      <div className="relative h-1.5 overflow-hidden rounded-[1px] bg-surface-2">
        <div className={cx('h-full transition-all duration-500', color)} style={{ width: `${pct}%` }} />
        {/* Skalenstriche alle 10 % */}
        <div className="pointer-events-none absolute inset-0 bg-[repeating-linear-gradient(to_right,transparent_0,transparent_calc(10%-1px),var(--color-surface)_calc(10%-1px),var(--color-surface)_10%)]" />
      </div>
    </div>
  )
}

export function Alert({ kind = 'error', children }: { kind?: 'error' | 'info' | 'ok'; children: ReactNode }) {
  const cls = { error: 'border-bad/30 bg-bad/10 text-bad', info: 'border-accent/30 bg-accent/10 text-accent', ok: 'border-ok/30 bg-ok/10 text-ok' }[kind]
  return <div className={cx('rounded-md border border-l-[3px] px-3.5 py-2.5 text-sm', cls)}>{children}</div>
}

export function Modal({ open, onClose, title, children, wide }: { open: boolean; onClose: () => void; title: string; children: ReactNode; wide?: boolean }) {
  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, onClose])
  if (!open) return null
  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/60 p-4 pt-[8vh] backdrop-blur-sm" onMouseDown={onClose}>
      <div className={cx('w-full rounded-lg border border-line border-t-2 border-t-accent bg-surface shadow-2xl', wide ? 'max-w-3xl' : 'max-w-lg')} onMouseDown={(e) => e.stopPropagation()}>
        <div className="flex items-center justify-between border-b border-line px-5 py-3.5">
          <h3 className="font-semibold">{title}</h3>
          <button onClick={onClose} className="rounded-md p-1 text-muted hover:bg-surface-2 hover:text-fg" aria-label={t('Schließen')}>
            <X className="size-4" />
          </button>
        </div>
        <div className="p-5">{children}</div>
      </div>
    </div>
  )
}

export function Empty({ icon, title, text, action }: { icon: ReactNode; title: string; text?: string; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 px-6 py-14 text-center">
      <div className="nf-grid mb-1 rounded-md border border-line bg-surface-2 p-3 text-muted">{icon}</div>
      <p className="font-medium">{title}</p>
      {text && <p className="max-w-sm text-sm text-muted">{text}</p>}
      {action && <div className="mt-3">{action}</div>}
    </div>
  )
}

export function Spinner() {
  return (
    <div className="flex justify-center py-16 text-muted">
      <Loader2 className="size-6 animate-spin" />
    </div>
  )
}

export function PageHeader({ title, subtitle, actions }: { title: string; subtitle?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="mb-6 flex flex-wrap items-end justify-between gap-4">
      <div>
        <div className="mb-2 h-0.5 w-8 bg-accent" />
        <h1 className="text-2xl font-bold tracking-tight">{title}</h1>
        {subtitle && <p className="mt-1 text-sm text-muted">{subtitle}</p>}
      </div>
      {actions && <div className="flex flex-wrap gap-2">{actions}</div>}
    </div>
  )
}

export function Table({ head, children }: { head: string[]; children: ReactNode }) {
  // Am Handy wird jede Zeile zur Karte (CSS „nf-table“ in index.css). Dafür bekommt jede Zelle
  // ihre Spaltenüberschrift als data-label – auch für später nachgeladene Zeilen.
  const body = useRef<HTMLTableSectionElement>(null)
  const key = head.join('\u0000')
  useLayoutEffect(() => {
    const el = body.current
    if (!el) return
    const label = () =>
      el.querySelectorAll(':scope > tr').forEach((tr) => {
        let col = 0
        for (const cell of Array.from(tr.children) as HTMLTableCellElement[]) {
          const l = cell.colSpan > 1 ? '' : (head[col] ?? '')
          if (cell.dataset.label !== l) cell.dataset.label = l
          col += cell.colSpan || 1
        }
      })
    label()
    const mo = new MutationObserver(label)
    mo.observe(el, { childList: true, subtree: true })
    return () => mo.disconnect()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key])
  return (
    <div className="overflow-x-auto">
      <table className="nf-table w-full text-left text-sm">
        <thead>
          <tr className="border-b border-line bg-surface-2/40 font-mono text-[11px] uppercase tracking-wider text-muted">
            {head.map((h, i) => (
              <th key={i} className="px-5 py-3 font-medium">
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody ref={body} className="divide-y divide-line">{children}</tbody>
      </table>
    </div>
  )
}

/** Ein/Aus-Schalter (gleiches Aussehen wie überall im Panel). */
export function Switch({ on, onChange, disabled, label }: { on: boolean; onChange: (v: boolean) => void; disabled?: boolean; label?: string }) {
  return (
    <button type="button" role="switch" aria-checked={on} aria-label={label} disabled={disabled} onClick={() => onChange(!on)}
      className={cx('relative h-6 w-11 shrink-0 rounded-md transition-colors disabled:opacity-50', on ? 'bg-accent' : 'bg-surface-2 ring-1 ring-line')}>
      <span className={cx('absolute top-0.5 size-5 rounded-[3px] shadow transition-all', on ? 'left-[22px] bg-on-accent' : 'left-0.5 bg-muted')} />
    </button>
  )
}
