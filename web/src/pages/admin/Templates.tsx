import { useCallback, useEffect, useRef, useState } from 'react'
import { Link, useNavigate } from 'react-router'
import { AlertTriangle, BookOpen, CheckCircle2, Copy, Download, FileJson, Gem, ImagePlus, Package, Pencil, Search, Trash2, Upload } from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, Empty, Field, Input, Modal, PageHeader, Spinner, Textarea, cx } from '../../components/ui'
import { GAME_ICONS, GameIcon, ICON_COLORS, parseBuiltin } from '../../components/GameIcon'
import { downloadGem } from './gem'
import { t } from '../../i18n'

type Tpl = { id: string; name: string; category: string; description: string | null; images: { label: string; image: string }[]; variables: unknown[]; has_install: boolean; icon: string | null; selectable?: boolean; source?: 'gem' | 'egg'; source_format?: string | null }

type Preview = {
  name: string
  description: string
  source: 'egg' | 'gem'
  source_format: string | null
  images: { label: string; image: string }[]
  variables: { name: string; env: string; default: string; user_editable: boolean }[]
  startup: string
  install: boolean
  config_files: number
  warnings: string[]
}
type Item = { file: string; data: unknown; preview?: Preview; error?: string; done?: boolean }

function PreviewCard({ item }: { item: Item }) {
  const p = item.preview
  if (item.error) return <Alert>{item.file}: {item.error}</Alert>
  if (!p) return <Spinner />
  return (
    <div className="rounded-lg border border-line">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-4 py-3">
        <div className="min-w-0">
          <p className="truncate font-medium">{p.name}</p>
          <p className="truncate text-xs text-muted">{item.file}</p>
        </div>
        {p.source === 'egg'
          ? <span className="rounded-full bg-warn/10 px-2 py-0.5 text-xs text-warn">{t('Egg ({format}) → wird zum Gem', { format: p.source_format ?? 'Egg' })}</span>
          : <span className="rounded-full bg-accent/10 px-2 py-0.5 text-xs text-accent">{t('NexoraGamePanel-Gem')}</span>}
      </div>
      <div className="space-y-2 px-4 py-3 text-sm">
        <div className="flex flex-wrap gap-1.5 text-xs">
          <span className="rounded-full bg-surface-2 px-2 py-0.5">{t('{n} Images', { n: p.images.length })}</span>
          <span className="rounded-full bg-surface-2 px-2 py-0.5">{t('{n} Variablen', { n: p.variables.length })}</span>
          {p.install && <span className="rounded-full bg-accent/10 px-2 py-0.5 text-accent">{t('Installer')}</span>}
          {p.config_files > 0 && <span className="rounded-full bg-surface-2 px-2 py-0.5">{t('{n} Konfigurationsdateien', { n: p.config_files })}</span>}
        </div>
        <p className="truncate font-mono text-xs text-muted" title={p.startup}>{p.startup}</p>
        {p.warnings.length === 0
          ? <p className="flex items-center gap-1.5 text-xs text-ok"><CheckCircle2 className="size-3.5" />{t('Alles wird übernommen – sollte direkt laufen.')}</p>
          : (
            <ul className="space-y-1 text-xs text-warn">
              {p.warnings.map((w) => <li key={w} className="flex gap-1.5"><AlertTriangle className="mt-0.5 size-3.5 shrink-0" />{t(w)}</li>)}
            </ul>
          )}
        {item.done && <p className="text-xs font-medium text-ok">{t('Importiert')}</p>}
      </div>
    </div>
  )
}

function ImportForm({ onDone }: { onDone: () => void }) {
  const [mode, setMode] = useState<'paste' | 'file'>('paste')
  const [json, setJson] = useState('')
  const [category, setCategory] = useState('')
  const [items, setItems] = useState<Item[]>([])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const file = useRef<HTMLInputElement>(null)

  async function check(list: { file: string; text: string }[]) {
    setError('')
    const parsed: Item[] = list.map(({ file, text }) => {
      try {
        return { file, data: JSON.parse(text) }
      } catch {
        return { file, data: null, error: t('Kein gültiges JSON') }
      }
    })
    setItems(parsed)
    const out = await Promise.all(parsed.map(async (it) => {
      if (it.error) return it
      try {
        return { ...it, preview: await api.post<Preview>('/api/admin/templates/preview', { data: it.data }) }
      } catch (e) {
        return { ...it, error: (e as Error).message }
      }
    }))
    setItems(out)
  }

  async function importAll() {
    setBusy(true)
    setError('')
    const out = [...items]
    for (let i = 0; i < out.length; i++) {
      if (!out[i].preview || out[i].done) continue
      try {
        await api.post('/api/admin/templates', { category: category || undefined, data: out[i].data })
        out[i] = { ...out[i], done: true }
      } catch (e) {
        out[i] = { ...out[i], error: (e as Error).message }
      }
    }
    setItems(out)
    setBusy(false)
    if (out.some((x) => x.done)) {
      onDone()
      setJson('')
    }
  }

  const ready = items.filter((x) => x.preview && !x.done).length
  return (
    <div className="space-y-4">
      <p className="text-sm text-muted">
        {t('Pterodactyl- und Pelican-Eggs werden beim Import automatisch in Gems umgewandelt; NexoraGamePanel-Gems (.gem.json) werden direkt übernommen.')}{' '}
        {t('Gems werden nur in deinem Panel gespeichert.')}{' '}
        <a className="text-accent" href="/hilfe/gems">{t('Eigenes Gem bauen')}</a> · <a className="text-accent" href="/docs/beispiel-paper.gem.json" download>{t('Beispiel-Gem')}</a>
      </p>
      <div className="grid grid-cols-2 gap-2">
        {([['paste', t('JSON einfügen'), t('Egg oder Gem aus der Zwischenablage')], ['file', t('Dateien hochladen'), t('Eine oder mehrere .json-Dateien')]] as const).map(([m, title, d]) => (
          <button key={m} type="button" onClick={() => { setMode(m); setItems([]) }} className={cx('rounded-lg border px-3 py-2.5 text-left text-sm', mode === m ? 'border-accent bg-accent/10' : 'border-line hover:border-accent/40')}>
            <span className="block font-medium">{title}</span>
            <span className="block text-xs text-muted">{d}</span>
          </button>
        ))}
      </div>
      {error && <Alert>{error}</Alert>}
      <Field label={t('Kategorie')} hint={t('z. B. Minecraft, Survival, Source-Engine')}><Input value={category} onChange={(e) => setCategory(e.target.value)} placeholder={t('Allgemein')} /></Field>
      {mode === 'paste' ? (
        <>
          <Textarea rows={10} value={json} onChange={(e) => { setJson(e.target.value); setItems([]) }} placeholder={'{\n  "meta": { "version": "PTDL_v2" },\n  "name": "Paper",\n  "docker_images": { … }\n}'} className="font-mono text-xs" />
          {items.length === 0 && <div className="flex justify-end"><Button variant="secondary" icon={<Search className="size-4" />} disabled={!json.trim()} onClick={() => check([{ file: t('Eingefügtes JSON'), text: json }])}>{t('Prüfen')}</Button></div>}
        </>
      ) : (
        <>
          <Button variant="secondary" icon={<Upload className="size-4" />} onClick={() => file.current?.click()} className="w-full py-6">{t('JSON-Dateien auswählen')}</Button>
          <input ref={file} type="file" accept=".json,application/json" multiple hidden onChange={async (e) => {
            const files = Array.from(e.target.files ?? [])
            e.target.value = ''
            await check(await Promise.all(files.map(async (f) => ({ file: f.name, text: await f.text() }))))
          }} />
        </>
      )}
      {items.length > 0 && (
        <div className="max-h-[45vh] space-y-3 overflow-y-auto">
          {items.map((it, i) => <PreviewCard key={`${it.file}${i}`} item={it} />)}
        </div>
      )}
      {items.length > 0 && (
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={() => setItems([])}>{t('Zurück')}</Button>
          <Button icon={<FileJson className="size-4" />} loading={busy} disabled={ready === 0} onClick={importAll}>{ready > 1 ? t('{n} importieren', { n: ready }) : t('Importieren')}</Button>
        </div>
      )}
    </div>
  )
}

type CatalogGem = { slug: string; name: string; category: string; description: string; icon: string | null; version: number; template_id: string | null; installed_version: number | null; update: boolean }

/** Eintrag in der Liste. */
type Entry = { key: string; name: string; category: string; icon: string | null; text: string; state: 'new' | 'have' | 'update'; version?: number; take: () => void }

/**
 * Mitgelieferte Gems: kommen aus dem Gem-Katalog, der im Panel steckt (mit Updates bei
 * neuen Panel-Versionen). Mit Suche und nach Kategorien.
 */
function BundledGems({ onDone }: { onDone: () => void }) {
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState('')
  const [info, setInfo] = useState('')
  const [q, setQ] = useState('')
  const [catalog, setCatalog] = useState<{ gems: CatalogGem[] } | null>(null)
  const loadCatalog = useCallback(() => {
    api.get<{ gems: CatalogGem[] }>('/api/admin/gem-catalog').then(setCatalog).catch((e) => (setError(e.message), setCatalog({ gems: [] })))
  }, [])
  useEffect(loadCatalog, [loadCatalog])

  async function takeCatalog(g: CatalogGem) {
    if (g.update && !confirm(t('{name} auf Version {v} aktualisieren? Das Update gilt sofort für alle Server mit diesem Gem (wirkt beim nächsten Start bzw. bei Neuinstallation).', { name: g.name, v: g.version }))) return
    setBusy(g.slug)
    setError('')
    setInfo('')
    try {
      const r = await api.post<{ updated: boolean; servers_updated?: number; servers_failed?: number }>(`/api/admin/gem-catalog/${g.slug}/import`)
      setInfo(r.updated ? t('{name} aktualisiert ({n} Server übernommen{failed}).', { name: g.name, n: r.servers_updated ?? 0, failed: r.servers_failed ? t(', {n} nicht erreichbar', { n: r.servers_failed }) : '' }) : t('{name} hinzugefügt.', { name: g.name }))
      loadCatalog()
      onDone()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(null)
    }
  }

  if (!catalog) return <Spinner />
  const entries: Entry[] = catalog.gems.map((g) => ({ key: g.slug, name: g.name, category: g.category || t('Sonstige'), icon: g.icon, text: g.description, version: g.version, state: g.update ? 'update' : g.template_id ? 'have' : 'new', take: () => takeCatalog(g) }))
  const words = q.toLowerCase().split(/\s+/).filter(Boolean)
  const shown = entries.filter((e) => words.every((w) => `${e.name} ${e.category} ${e.text}`.toLowerCase().includes(w)))
  const groups = [...new Set(shown.map((e) => e.category))].sort((a, b) => a.localeCompare(b))
  return (
    <div className="space-y-4">
      <p className="text-sm text-muted">{t('Fertige, getestete Gems – ein Klick, und du kannst Server damit anlegen.')} {t('Neue Gems und Updates erscheinen hier automatisch.')}</p>
      {error && <Alert>{error}</Alert>}
      {info && <Alert kind="ok">{info}</Alert>}
      <div className="relative">
        <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
        <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('{n} Spiele durchsuchen …', { n: entries.length })} className="pl-9" aria-label={t('Gems durchsuchen')} />
      </div>
      <div className="max-h-[60vh] overflow-y-auto rounded-lg border border-line">
        {shown.length === 0 && <p className="p-4 text-sm text-muted">{t('Keine Treffer')}</p>}
        {groups.map((cat) => (
          <div key={cat}>
            <p className="sticky top-0 z-10 border-b border-line bg-surface-2 px-4 py-1.5 font-mono text-[11px] uppercase tracking-wider text-muted">{cat} · {shown.filter((e) => e.category === cat).length}</p>
            <div className="divide-y divide-line">
              {shown.filter((e) => e.category === cat).map((g) => (
                <div key={g.key} className="flex items-center gap-3 px-4 py-3">
                  <GameIcon icon={g.icon} />
                  <div className="min-w-0 flex-1">
                    <p className="font-medium">{g.name}{g.version !== undefined && <span className="ml-1.5 font-mono text-[11px] font-normal text-muted">v{g.version}</span>}</p>
                    <p className="line-clamp-2 text-xs text-muted">{g.text}</p>
                  </div>
                  {g.state === 'update' ? (
                    <Button variant="secondary" loading={busy === g.key} onClick={g.take}>{t('Update auf v{v}', { v: g.version ?? 0 })}</Button>
                  ) : g.state === 'have' ? (
                    <span className="flex items-center gap-1 text-xs text-ok"><CheckCircle2 className="size-3.5" />{t('Vorhanden')}</span>
                  ) : (
                    <Button variant="secondary" loading={busy === g.key} onClick={g.take}>{t('Hinzufügen')}</Button>
                  )}
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
      <p className="text-xs text-muted">{t('Installationswege nach den Eggs von Pelican Eggs und Pterodactyl (MIT-Lizenz), für NexoraGamePanel überarbeitet.')}</p>
    </div>
  )
}

/** Symbol einer Vorlage wählen: mitgeliefertes Symbol + Farbe oder eigenes Bild. */
function IconPicker({ tpl, onDone }: { tpl: Tpl; onDone: () => void }) {
  const current = parseBuiltin(tpl.icon)
  const [name, setName] = useState(current?.name ?? 'gamepad')
  const [color, setColor] = useState(current?.color ?? ICON_COLORS[4])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  async function save(icon: string | null) {
    setBusy(true)
    setError('')
    try {
      await api.put(`/api/admin/templates/${tpl.id}/icon`, { icon })
      onDone()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  async function upload(f: File) {
    setBusy(true)
    setError('')
    try {
      const res = await fetch(`/api/admin/templates/${tpl.id}/icon/image`, { method: 'PUT', headers: { 'x-nexo-request': '1', 'content-type': 'application/octet-stream' }, body: f, credentials: 'same-origin' })
      if (!res.ok) throw new Error((await res.json().catch(() => ({})))?.error ?? t('Hochladen fehlgeschlagen'))
      onDone()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  const preview = `builtin:${name}:${color}`
  return (
    <div className="space-y-5">
      {error && <Alert>{error}</Alert>}
      <div className="flex items-center gap-4 rounded-lg bg-surface-2/60 p-4">
        <GameIcon icon={preview} size="lg" />
        <div className="min-w-0">
          <p className="font-medium">{tpl.name}</p>
          <p className="text-sm text-muted">{t('So erscheint das Spiel bei Servern, in der Suche und auf der Serverseite.')}</p>
        </div>
      </div>
      <div>
        <p className="mb-2 text-sm font-medium">{t('Symbol')}</p>
        <div className="grid grid-cols-8 gap-1.5">
          {Object.entries(GAME_ICONS).map(([key, Icon]) => (
            <button key={key} type="button" onClick={() => setName(key)} aria-label={key} title={key}
              className={cx('grid aspect-square place-items-center rounded-lg border', key === name ? 'border-accent bg-accent/10 text-accent' : 'border-line text-muted hover:text-fg')}>
              <Icon className="size-5" />
            </button>
          ))}
        </div>
      </div>
      <div>
        <p className="mb-2 text-sm font-medium">{t('Farbe')}</p>
        <div className="flex flex-wrap items-center gap-2">
          {ICON_COLORS.map((c) => (
            <button key={c} type="button" onClick={() => setColor(c)} aria-label={t('Farbe {color}', { color: c })}
              className={cx('size-7 rounded-full ring-offset-2 ring-offset-surface', c === color && 'ring-2 ring-fg')} style={{ background: c }} />
          ))}
          <input type="color" value={color} onChange={(e) => setColor(e.target.value)} className="size-8 cursor-pointer rounded-md border border-line bg-transparent p-0.5" aria-label={t('Eigene Farbe')} />
        </div>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line pt-4">
        <div className="flex gap-2">
          <Button variant="secondary" icon={<ImagePlus className="size-4" />} loading={busy} onClick={() => file.current?.click()}>{t('Eigenes Bild')}</Button>
          <input ref={file} type="file" accept="image/png,image/jpeg,image/webp,image/svg+xml" hidden onChange={(e) => e.target.files?.[0] && upload(e.target.files[0])} />
          {tpl.icon && <Button variant="ghost" onClick={() => save(null)}>{t('Standard')}</Button>}
        </div>
        <Button loading={busy} onClick={() => save(preview)}>{t('Übernehmen')}</Button>
      </div>
      <p className="text-xs text-muted">{t('Eigenes Bild: PNG, JPEG, WebP oder SVG, quadratisch, max. 512 KB. Für Logos von Spielen brauchst du die Erlaubnis des Rechteinhabers.')}</p>
    </div>
  )
}

export default function Templates() {
  const nav = useNavigate()
  const [list, setList] = useState<Tpl[] | null>(null)
  const [importing, setImporting] = useState(false)
  const [bundled, setBundled] = useState(false)
  const [picking, setPicking] = useState<Tpl | null>(null)
  const load = useCallback(() => void api.get<Tpl[]>('/api/admin/templates').then(setList), [])
  useEffect(load, [load])

  async function exportGem(tpl: Tpl) {
    const r = await api.get<{ data: Record<string, unknown> }>(`/api/admin/templates/${tpl.id}`)
    downloadGem(tpl.name, r.data)
  }
  async function copyGem(tpl: Tpl) {
    const r = await api.get<{ data: Record<string, unknown>; category: string }>(`/api/admin/templates/${tpl.id}`)
    const created = await api.post<{ id: string }>('/api/admin/templates', { category: r.category, data: { ...r.data, name: t('{name} (Kopie)', { name: tpl.name }) } })
    nav(`/admin/templates/${created.id}`)
  }

  async function remove(tpl: Tpl) {
    if (!confirm(t('Gem „{name}“ löschen? Bestehende Server laufen weiter.', { name: tpl.name }))) return
    await api.del(`/api/admin/templates/${tpl.id}`)
    load()
  }

  const groups = (list ?? []).reduce<Record<string, Tpl[]>>((acc, tpl) => ((acc[tpl.category] ??= []).push(tpl), acc), {})
  return (
    <>
      <PageHeader
        title={t('Gems')}
        subtitle={t('Ein Gem beschreibt ein Spiel: Images, Start, Installation und Einstellungen. Neue Gems kommen per Datei: Egg einfügen oder eigene Gem-Datei hochladen.')}
        actions={
          <>
            <a href="/hilfe/gems"><Button variant="ghost" icon={<BookOpen className="size-4" />}>{t('Anleitung')}</Button></a>
            <a href="/docs/beispiel-paper.gem.json" download><Button variant="ghost" icon={<Download className="size-4" />}>{t('Beispiel-Gem')}</Button></a>
            <Button variant="secondary" icon={<Package className="size-4" />} onClick={() => setBundled(true)}>{t('Mitgelieferte Gems')}</Button>
            <Button icon={<FileJson className="size-4" />} onClick={() => setImporting(true)}>{t('Gem oder Egg importieren')}</Button>
          </>
        }
      />
      {!list ? <Spinner /> : list.length === 0 ? (
        <Card><Empty icon={<Gem className="size-6" />} title={t('Noch keine Gems')} text={t('Importiere Pterodactyl- oder Pelican-Eggs oder eine eigene Gem-Datei – tausende Spiele sind sofort verfügbar.')} action={<div className="flex flex-wrap justify-center gap-2"><Button icon={<Package className="size-4" />} onClick={() => setBundled(true)}>{t('Mitgelieferte Gems')}</Button><Button variant="secondary" icon={<FileJson className="size-4" />} onClick={() => setImporting(true)}>{t('Gem oder Egg importieren')}</Button></div>} /></Card>
      ) : (
        <div className="space-y-6">
          {Object.entries(groups).map(([cat, items]) => (
            <section key={cat}>
              <h2 className="mb-3 text-sm font-medium uppercase tracking-wide text-muted">{cat}</h2>
              <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
                {items.map((tpl) => (
                  <Card key={tpl.id} className="flex flex-col p-5">
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-3">
                        <button onClick={() => setPicking(tpl)} title={t('Symbol ändern')} aria-label={t('Symbol ändern')} className="rounded-lg hover:ring-2 hover:ring-accent/60">
                          <GameIcon icon={tpl.icon} />
                        </button>
                        <h3 className="truncate font-semibold">{tpl.name}</h3>
                      </div>
                      <div className="flex shrink-0">
                        <Link to={`/admin/templates/${tpl.id}`} className="rounded p-1 text-muted hover:text-fg" title={t('Bearbeiten')} aria-label={t('Gem bearbeiten')}><Pencil className="size-4" /></Link>
                        <button onClick={() => copyGem(tpl)} className="rounded p-1 text-muted hover:text-fg" title={t('Als Kopie bearbeiten')} aria-label={t('Gem kopieren')}><Copy className="size-4" /></button>
                        <button onClick={() => exportGem(tpl)} className="rounded p-1 text-muted hover:text-fg" title={t('Exportieren (.gem.json)')} aria-label={t('Gem exportieren')}><Download className="size-4" /></button>
                        <button onClick={() => remove(tpl)} className="rounded p-1 text-muted hover:text-bad" title={t('Löschen')} aria-label={t('Gem löschen')}><Trash2 className="size-4" /></button>
                      </div>
                    </div>
                    <p className="mt-1 line-clamp-2 flex-1 text-sm text-muted">{tpl.description || t('Keine Beschreibung')}</p>
                    <div className="mt-4 flex flex-wrap gap-1.5 text-xs">
                      <span className="rounded-full bg-surface-2 px-2 py-0.5">{t('{n} Images', { n: tpl.images?.length ?? 0 })}</span>
                      <span className="rounded-full bg-surface-2 px-2 py-0.5">{t('{n} Variablen', { n: tpl.variables?.length ?? 0 })}</span>
                      {tpl.has_install && <span className="rounded-full bg-accent/10 px-2 py-0.5 text-accent">{t('Installer')}</span>}
                      {tpl.source === 'egg' && <span className="rounded-full bg-warn/10 px-2 py-0.5 text-warn" title={t('Aus einem Egg importiert und in ein Gem umgewandelt')}>{t('Import (Egg)')}{tpl.source_format && tpl.source_format !== 'Egg' ? ` · ${tpl.source_format}` : ''}</span>}
                    </div>
                    <label className="mt-3 flex cursor-pointer items-center gap-2 border-t border-line pt-3 text-xs text-muted" title={t('Kunden können ihren Server in den Einstellungen selbst auf dieses Spiel umstellen.')}>
                      <input type="checkbox" className="accent-accent" checked={!!tpl.selectable} onChange={async (e) => {
                        const on = e.target.checked
                        await api.put(`/api/admin/templates/${tpl.id}/selectable`, { selectable: on }).then(() => setList((l) => l && l.map((x) => (x.id === tpl.id ? { ...x, selectable: on } : x)))).catch((err) => alert(err.message))
                      }} />
                      {t('Kunden dürfen auf dieses Spiel wechseln')}
                    </label>
                  </Card>
                ))}
              </div>
            </section>
          ))}
        </div>
      )}
      <Modal open={!!picking} onClose={() => setPicking(null)} title={t('Symbol wählen')}>
        {picking && <IconPicker key={picking.id} tpl={picking} onDone={() => { setPicking(null); load() }} />}
      </Modal>
      <Modal open={bundled} onClose={() => setBundled(false)} title={t('Mitgelieferte Gems')}>
        <BundledGems onDone={load} />
      </Modal>
      <Modal open={importing} onClose={() => setImporting(false)} title={t('Gem oder Egg importieren')} wide>
        <ImportForm onDone={load} />
      </Modal>
    </>
  )
}
