import {
  Anchor, Axe, Bomb, Bot, Box, Car, Castle, Cog, Crosshair, Crown, Dices, Factory, Flame, Gamepad2, Ghost, Globe, Mountain, Music, Pickaxe, Plane,
  Radio, Rocket, Server, Shield, Skull, Sword, Swords, Target, Tent, Trees, Trophy, WandSparkles, Zap, type LucideIcon,
} from 'lucide-react'
import { cx } from './ui'

/** Mitgelieferte Spiel-Symbole (Namen wie im Backend, `GAME_ICONS`). */
export const GAME_ICONS: Record<string, LucideIcon> = {
  gamepad: Gamepad2, pickaxe: Pickaxe, axe: Axe, sword: Sword, swords: Swords, crosshair: Crosshair, target: Target, shield: Shield, skull: Skull,
  ghost: Ghost, castle: Castle, mountain: Mountain, trees: Trees, tent: Tent, car: Car, rocket: Rocket, plane: Plane, anchor: Anchor,
  factory: Factory, cog: Cog, flame: Flame, zap: Zap, bomb: Bomb, wand: WandSparkles, crown: Crown, trophy: Trophy, dice: Dices, bot: Bot,
  radio: Radio, music: Music, globe: Globe, box: Box,
}

export const ICON_COLORS = ['#4ade80', '#34d399', '#22d3ee', '#38bdf8', '#60a5fa', '#818cf8', '#c084fc', '#f472b6', '#f87171', '#f97316', '#fb923c', '#facc15', '#a3e635', '#94a3b8']

export function parseBuiltin(icon: string | null | undefined): { name: string; color: string } | null {
  const m = icon?.match(/^builtin:([a-z0-9]+):(#[0-9a-fA-F]{6})$/)
  return m && GAME_ICONS[m[1]] ? { name: m[1], color: m[2] } : null
}

const SIZES = { sm: ['size-8', 'size-4'], md: ['size-10', 'size-5'], lg: ['size-12', 'size-6'] } as const

/** Symbol eines Spiels/Gems: mitgeliefertes Symbol in Farbe, eigenes Bild oder Standard. */
export function GameIcon({ icon, size = 'md', className }: { icon: string | null | undefined; size?: keyof typeof SIZES; className?: string }) {
  const [box, glyph] = SIZES[size]
  const builtin = parseBuiltin(icon)
  if (builtin) {
    const Icon = GAME_ICONS[builtin.name]
    return (
      <span className={cx('grid shrink-0 place-items-center rounded-lg', box, className)} style={{ background: `color-mix(in srgb, ${builtin.color} 16%, transparent)`, color: builtin.color }}>
        <Icon className={glyph} />
      </span>
    )
  }
  if (icon && icon.startsWith('/api/templates/')) {
    return <img src={icon} alt="" className={cx('shrink-0 rounded-lg object-cover', box, className)} loading="lazy" />
  }
  return (
    <span className={cx('grid shrink-0 place-items-center rounded-lg bg-surface-2 text-muted', box, className)}>
      <Server className={glyph} />
    </span>
  )
}
