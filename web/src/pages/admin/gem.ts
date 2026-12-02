// Hilfen für Gems (Export als Datei).

/** Dateiname für den Export, z. B. „minecraft-paper.gem.json“. */
export const gemFileName = (name: string) =>
  `${name.toLowerCase().normalize('NFKD').replace(/[\u0300-\u036f]/g, '').replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'gem'}.gem.json`

export function downloadGem(name: string, data: unknown) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(data, null, 2) + '\n'], { type: 'application/json' }))
  const a = Object.assign(document.createElement('a'), { href: url, download: gemFileName(name) })
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
