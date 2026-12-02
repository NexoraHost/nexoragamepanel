import { t } from '../../i18n'

export type CpuClass = 'standard' | 'performance' | 'highend'
export type CpuSettings = { enabled: boolean; mid_mhz: number; high_mhz: number; upgrade: boolean }
export type NodeCpu = { model: string; mhz: number; class: CpuClass; fixed: boolean; cores?: number; booked_percent?: number; capacity_percent?: number; load30?: number | null; load_limit?: number }

export const CPU_CLASSES: CpuClass[] = ['standard', 'performance', 'highend']
// Klassennamen sind in DE und EN gleich (und 'Standard' ist als Schlüssel schon mit 'Default' belegt) – daher ohne t().
export const CPU_LABEL: Record<CpuClass, string> = { standard: 'Standard', performance: 'Performance', highend: 'High-End' }
export const CPU_BADGE: Record<CpuClass, string> = {
  standard: 'bg-surface-2 text-muted',
  performance: 'bg-accent/10 text-accent',
  highend: 'bg-warn/10 text-warn',
}

export const ghz = (mhz: number) => (mhz ? `${(mhz / 1000).toFixed(2).replace(/0$/, '')} GHz` : t('Takt unbekannt'))
