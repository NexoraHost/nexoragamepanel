import { Languages } from 'lucide-react'
import { getLang, setLang } from '../i18n'

/** Sprache umschalten (DE/EN) – merkt sich die Wahl im Browser. */
export function LangToggle({ className, compact }: { className?: string; compact?: boolean }) {
  const next = getLang() === 'de' ? 'en' : 'de'
  return (
    <button
      type="button"
      onClick={() => setLang(next)}
      className={className ?? cxLang(compact)}
      title={next === 'en' ? 'Switch to English' : 'Auf Deutsch umschalten'}
      aria-label={next === 'en' ? 'English' : 'Deutsch'}
    >
      {!compact && <Languages className="size-4" />} {next}
    </button>
  )
}

function cxLang(compact?: boolean) {
  return compact
    ? 'rounded-md px-1.5 py-2 text-xs font-medium uppercase text-muted hover:bg-surface-2 hover:text-fg'
    : 'flex items-center gap-1 rounded-md p-2 text-xs font-medium uppercase text-muted hover:bg-surface-2 hover:text-fg'
}
