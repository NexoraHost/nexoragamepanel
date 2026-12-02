import { useId } from 'react'

/** Symbol von NexoraGamePanel: gefaltetes „N“ mit Play-Pfeil (passend zur NexoraHost-Familie). */
export function BrandMark({ size = 32, className }: { size?: number; className?: string }) {
  const id = useId().replace(/:/g, '')
  return (
    <svg viewBox="4 6 58 54" width={size} height={size} className={className} aria-hidden="true">
      <defs>
        <linearGradient id={`${id}a`} x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#c76bff" /><stop offset="1" stopColor="#7a1fe0" /></linearGradient>
        <linearGradient id={`${id}b`} x1="0" y1="0" x2="1" y2="1"><stop offset="0" stopColor="#5b12b8" /><stop offset="1" stopColor="#a21caf" /></linearGradient>
        <linearGradient id={`${id}c`} x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#e879f9" /><stop offset="1" stopColor="#9b30ff" /></linearGradient>
      </defs>
      <path d="M6 8 L19 8 L45 46 L45 56 L38 56 Z" fill={`url(#${id}b)`} />
      <path d="M6 8 L19 14 L19 56 L6 56 Z" fill={`url(#${id}a)`} />
      <path d="M36 8 L49 8 L49 30 L36 22 Z" fill={`url(#${id}c)`} />
      <path d="M41 33 L60 45 L41 57 Z" fill={`url(#${id}c)`} />
    </svg>
  )
}

/** Schriftzug: „Nexora“ in Textfarbe, „GamePanel“ im Verlauf. Andere Namen (eigene Marke des Hosters) normal. */
export function BrandName({ name, className }: { name: string; className?: string }) {
  if (name !== 'NexoraGamePanel') return <span className={className}>{name}</span>
  return (
    <span className={className}>
      Nexora<span className="nf-brand-grad bg-gradient-to-r from-[#9b30ff] to-[#d946ef] bg-clip-text text-transparent">GamePanel</span>
    </span>
  )
}
