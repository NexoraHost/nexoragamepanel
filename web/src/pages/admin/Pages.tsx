import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { Link, useNavigate, useParams } from 'react-router'
import {
  ArrowDown, ArrowUp, Copy, Eye, EyeOff, FileText, Globe, Image as ImageIcon, LayoutTemplate, Lock, Plus, Save, Send, Trash2, Upload,
} from 'lucide-react'
import { api } from '../../api'
import { Alert, Button, Card, CardHeader, Empty, Field, Input, Modal, PageHeader, Select, Spinner, Switch, Table, Textarea, cx } from '../../components/ui'
import { CMS_ICONS, CmsBlocks, type Block } from '../../components/CmsBlocks'
import { t } from '../../i18n'

type PageInfo = { id: string; slug: string; title: string; icon: string; visibility: 'public' | 'customers'; in_menu: boolean; on_login: boolean; sort: number; published: boolean; changed: boolean; published_at: string | null; updated_at: string; draft?: Block[] }
type Asset = { id: string; name: string; url: string; size: number }

const slugify = (s: string) => s.toLowerCase().replace(/ä/g, 'ae').replace(/ö/g, 'oe').replace(/ü/g, 'ue').replace(/ß/g, 'ss').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 63)

/** Neue, leere Bausteine. */
const NEW: Record<Block['type'], () => Block> = {
  hero: () => ({ type: 'hero', title: t('Willkommen'), text: '', button_label: '', button_url: '', image: null, align: 'center' }),
  text: () => ({ type: 'text', markdown: '' }),
  image: () => ({ type: 'image', asset: '', alt: '', caption: '', width: 'wide' }),
  cards: () => ({ type: 'cards', title: '', columns: 3, items: [{ icon: 'star', title: '', text: '', button_label: '', button_url: '' }] }),
  faq: () => ({ type: 'faq', title: t('Häufige Fragen'), items: [{ q: '', a: '' }] }),
  button: () => ({ type: 'button', label: '', url: '', style: 'primary' }),
  video: () => ({ type: 'video', url: '', title: '' }),
  notice: () => ({ type: 'notice', kind: 'info', text: '' }),
  divider: () => ({ type: 'divider' }),
  spacer: () => ({ type: 'spacer', size: 'medium' }),
}
const LABEL: Record<Block['type'], string> = {
  hero: t('Titelbereich'), text: t('Text'), image: t('Bild'), cards: t('Karten'), faq: t('FAQ'), button: t('Button'), video: t('Video'), notice: t('Hinweis'), divider: t('Trennlinie'), spacer: t('Abstand'),
}

/** Fertige Seiten zum Starten. */
const TEMPLATES: { key: string; title: string; slug: string; icon: string; visibility: 'public' | 'customers'; blocks: () => Block[] }[] = [
  { key: 'start', title: t('Willkommen'), slug: 'willkommen', icon: 'star', visibility: 'customers', blocks: () => [
    { type: 'hero', title: t('Willkommen bei uns!'), text: t('Hier findest du alles rund um deine Gameserver.'), button_label: t('Zu meinen Servern'), button_url: '/', image: null, align: 'center' },
    { type: 'cards', title: '', columns: 3, items: [
      { icon: 'rocket', title: t('Schnell starten'), text: t('Server auswählen, starten, fertig.'), button_label: '', button_url: '' },
      { icon: 'life-buoy', title: t('Hilfe'), text: t('Fragen? Unser Support hilft gern.'), button_label: '', button_url: '' },
      { icon: 'shield', title: t('Sicher'), text: t('Tägliche Backups und geschützte Server.'), button_label: '', button_url: '' },
    ] },
  ] },
  { key: 'rules', title: t('Regeln'), slug: 'regeln', icon: 'shield', visibility: 'public', blocks: () => [{ type: 'text', markdown: t('# Regeln\n\n1. Respektvoller Umgang miteinander.\n2. Keine Cheats oder Exploits.\n3. Bei Fragen wende dich an den Support.') }] },
  { key: 'faq', title: t('FAQ'), slug: 'faq', icon: 'help-circle', visibility: 'public', blocks: () => [{ type: 'faq', title: t('Häufige Fragen'), items: [{ q: t('Wie starte ich meinen Server?'), a: t('Unter „Meine Server“ den Server öffnen und auf **Start** klicken.') }, { q: t('Wie lade ich Dateien hoch?'), a: t('Im Server unter **Dateien** oder per SFTP.') }] }] },
  { key: 'contact', title: t('Kontakt'), slug: 'kontakt', icon: 'mail', visibility: 'public', blocks: () => [{ type: 'cards', title: t('So erreichst du uns'), columns: 2, items: [
    { icon: 'mail', title: 'E-Mail', text: 'support@example.com', button_label: t('E-Mail schreiben'), button_url: 'mailto:support@example.com' },
    { icon: 'message-circle', title: 'Discord', text: t('Schnelle Hilfe in unserer Community.'), button_label: t('Discord öffnen'), button_url: 'https://discord.gg/' },
  ] }] },
]

/** Vorschau: Video-Anbieter wie im Backend erkennen. */
export function withVideoIds(blocks: Block[]): Block[] {
  return blocks.map((b) => {
    if (b.type !== 'video') return b
    try {
      const u = new URL(b.url)
      const host = u.hostname.replace(/^(www|m)\./, '')
      if (host === 'youtu.be') return { ...b, provider: 'youtube', video_id: u.pathname.slice(1) }
      if (host === 'youtube.com' || host === 'youtube-nocookie.com') return { ...b, provider: 'youtube', video_id: u.searchParams.get('v') ?? u.pathname.split('/')[2] }
      if (host === 'vimeo.com' || host === 'player.vimeo.com') return { ...b, provider: 'vimeo', video_id: u.pathname.split('/').filter((x) => /^\d+$/.test(x)).pop() }
    } catch {
      /* ungültig */
    }
    return b
  })
}

// ------------------------------------------------------------------ Liste ---

function PageList() {
  const nav = useNavigate()
  const [pages, setPages] = useState<PageInfo[] | null>(null)
  const [error, setError] = useState('')
  const [creating, setCreating] = useState(false)
  const [form, setForm] = useState({ title: '', slug: '', tpl: '' })
  const load = useCallback(() => {
    api.get<PageInfo[]>('/api/admin/cms/pages').then(setPages).catch((e) => setError(e.message))
  }, [])
  useEffect(load, [load])

  async function create() {
    setError('')
    const tpl = TEMPLATES.find((x) => x.key === form.tpl)
    try {
      const p = await api.post<PageInfo>('/api/admin/cms/pages', {
        title: form.title, slug: form.slug, icon: tpl?.icon ?? 'file-text', visibility: tpl?.visibility ?? 'customers', in_menu: true, on_login: tpl?.visibility === 'public', sort: (pages?.length ?? 0) * 10, blocks: tpl?.blocks() ?? [],
      })
      nav(`/admin/pages/${p.id}`)
    } catch (e) {
      setError((e as Error).message)
    }
  }

  async function remove(p: PageInfo) {
    if (!confirm(t('Seite „{title}“ löschen?', { title: p.title }))) return
    await api.del(`/api/admin/cms/pages/${p.id}`).catch((e) => setError(e.message))
    load()
  }

  return (
    <>
      <PageHeader title={t('Seiten')} subtitle={t('Eigene Infoseiten für deine Kunden – aus Bausteinen, ohne Code. Z. B. Startseite, Regeln, FAQ, Kontakt. Bestellungen und Preise gehören in deinen Shop.')} actions={<Button icon={<Plus className="size-4" />} onClick={() => { setForm({ title: '', slug: '', tpl: '' }); setCreating(true) }}>{t('Neue Seite')}</Button>} />
      {error && <div className="mb-4"><Alert>{error}</Alert></div>}
      <Card>
        {!pages ? <div className="p-5"><Spinner /></div> : pages.length === 0 ? (
          <Empty icon={<FileText className="size-6" />} title={t('Noch keine Seiten')} text={t('Leg eine Seite an – leer oder aus einer Vorlage.')} action={<Button icon={<Plus className="size-4" />} onClick={() => setCreating(true)}>{t('Neue Seite')}</Button>} />
        ) : (
          <Table head={[t('Seite'), t('Sichtbar für'), t('Menü'), t('Status'), '']}>
            {pages.map((p) => {
              const Icon = CMS_ICONS[p.icon] ?? FileText
              return (
                <tr key={p.id} className="border-b border-line last:border-0">
                  <td className="px-5 py-3">
                    <Link to={`/admin/pages/${p.id}`} className="flex items-center gap-2 font-medium hover:text-accent"><Icon className="size-4 text-accent" />{p.title}</Link>
                    <p className="font-mono text-xs text-muted">/seite/{p.slug}</p>
                  </td>
                  <td className="px-5 py-3 text-sm">{p.visibility === 'public' ? <span className="flex items-center gap-1.5"><Globe className="size-3.5" />{t('Alle (auch ohne Anmeldung)')}</span> : <span className="flex items-center gap-1.5"><Lock className="size-3.5" />{t('Angemeldete Kunden')}</span>}</td>
                  <td className="px-5 py-3 text-sm text-muted">{[p.in_menu && t('Menü'), p.on_login && t('Login-Seite')].filter(Boolean).join(' · ') || '–'}</td>
                  <td className="px-5 py-3 text-sm">{!p.published ? <span className="text-muted">{t('Entwurf')}</span> : p.changed ? <span className="text-warn">{t('Änderungen nicht veröffentlicht')}</span> : <span className="text-ok">{t('Veröffentlicht')}</span>}</td>
                  <td className="px-5 py-3">
                    <div className="flex justify-end gap-1">
                      {p.published && <a href={`/seite/${p.slug}`} target="_blank" rel="noreferrer"><Button variant="ghost" icon={<Eye className="size-4" />} aria-label={t('Ansehen')} /></a>}
                      <Button variant="ghost" icon={<Trash2 className="size-4" />} onClick={() => remove(p)} aria-label={t('Löschen')} />
                    </div>
                  </td>
                </tr>
              )
            })}
          </Table>
        )}
      </Card>
      <Modal open={creating} onClose={() => setCreating(false)} title={t('Neue Seite')}>
        <div className="space-y-4">
          <div>
            <p className="mb-2 text-sm font-medium">{t('Vorlage')}</p>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
              {[{ key: '', title: t('Leer'), icon: 'file-text' }, ...TEMPLATES].map((x) => {
                const Icon = CMS_ICONS[x.icon] ?? LayoutTemplate
                return (
                  <button key={x.key} type="button" onClick={() => setForm({ ...form, tpl: x.key, title: form.title || (x.key ? x.title : ''), slug: form.slug || ('slug' in x ? x.slug : '') })}
                    className={cx('flex items-center gap-2 rounded-md border px-3 py-2 text-sm', form.tpl === x.key ? 'border-accent bg-accent/10' : 'border-line hover:border-accent/50')}>
                    <Icon className="size-4 text-accent" />{x.title}
                  </button>
                )
              })}
            </div>
          </div>
          <Field label={t('Titel')}><Input value={form.title} maxLength={80} onChange={(e) => setForm({ ...form, title: e.target.value, slug: form.slug && form.slug !== slugify(form.title) ? form.slug : slugify(e.target.value) })} /></Field>
          <Field label={t('Adresse')} hint={`/seite/${form.slug || '…'}`}><Input value={form.slug} onChange={(e) => setForm({ ...form, slug: slugify(e.target.value) })} /></Field>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setCreating(false)}>{t('Abbrechen')}</Button>
            <Button disabled={!form.title.trim() || !form.slug} onClick={create}>{t('Anlegen')}</Button>
          </div>
        </div>
      </Modal>
    </>
  )
}

// ------------------------------------------------------------- Bildwahl ---

function AssetPicker({ onPick, onClose }: { onPick: (id: string) => void; onClose: () => void }) {
  const [assets, setAssets] = useState<Asset[] | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  const load = useCallback(() => {
    api.get<Asset[]>('/api/admin/cms/assets').then(setAssets).catch((e) => setError(e.message))
  }, [])
  useEffect(load, [load])
  async function upload(f: File) {
    setBusy(true)
    setError('')
    try {
      const res = await fetch(`/api/admin/cms/assets?name=${encodeURIComponent(f.name)}`, { method: 'POST', body: f, credentials: 'same-origin', headers: { 'x-nexo-request': '1' } })
      if (!res.ok) throw new Error((await res.json().catch(() => ({}))).error ?? res.statusText)
      const a: Asset = await res.json()
      onPick(a.id)
    } catch (e) {
      setError((e as Error).message)
      load()
    } finally {
      setBusy(false)
    }
  }
  async function remove(a: Asset) {
    if (!confirm(t('Bild löschen?'))) return
    await api.del(`/api/admin/cms/assets/${a.id}`).then(load).catch((e) => setError(e.message))
  }
  return (
    <Modal open wide onClose={onClose} title={t('Bild wählen')}>
      <div className="space-y-4">
        {error && <Alert>{error}</Alert>}
        <input ref={file} type="file" accept="image/png,image/jpeg,image/webp,image/gif" className="hidden" onChange={(e) => { const f = e.target.files?.[0]; if (f) upload(f); e.target.value = '' }} />
        <Button icon={<Upload className="size-4" />} loading={busy} onClick={() => file.current?.click()}>{t('Bild hochladen')}</Button>
        <p className="text-xs text-muted">{t('PNG, JPEG, WebP oder GIF, höchstens 4 MB.')}</p>
        {!assets ? <Spinner /> : assets.length === 0 ? <p className="text-sm text-muted">{t('Noch keine Bilder.')}</p> : (
          <div className="grid max-h-[50vh] grid-cols-2 gap-3 overflow-y-auto sm:grid-cols-4">
            {assets.map((a) => (
              <div key={a.id} className="group relative overflow-hidden rounded-md border border-line">
                <button type="button" onClick={() => onPick(a.id)} className="block w-full"><img src={a.url} alt={a.name} className="aspect-video w-full object-cover" loading="lazy" /></button>
                <button type="button" onClick={() => remove(a)} className="absolute top-1 right-1 hidden rounded bg-bg/80 p-1 text-bad group-hover:block" aria-label={t('Löschen')}><Trash2 className="size-3.5" /></button>
                <p className="truncate px-2 py-1 text-[11px] text-muted">{a.name}</p>
              </div>
            ))}
          </div>
        )}
      </div>
    </Modal>
  )
}

// --------------------------------------------------------- Baustein-Form ---

function Row({ children }: { children: ReactNode }) {
  return <div className="grid gap-3 sm:grid-cols-2">{children}</div>
}

function ImageField({ value, onChange }: { value: string | null; onChange: (id: string | null) => void }) {
  const [pick, setPick] = useState(false)
  return (
    <div className="flex items-center gap-3">
      {value ? <img src={`/api/cms/assets/${value}`} alt="" className="h-14 w-24 rounded border border-line object-cover" /> : <div className="grid h-14 w-24 place-items-center rounded border border-dashed border-line text-muted"><ImageIcon className="size-5" /></div>}
      <Button variant="secondary" onClick={() => setPick(true)}>{value ? t('Ändern') : t('Bild wählen')}</Button>
      {value && <Button variant="ghost" onClick={() => onChange(null)}>{t('Entfernen')}</Button>}
      {pick && <AssetPicker onClose={() => setPick(false)} onPick={(id) => { onChange(id); setPick(false) }} />}
    </div>
  )
}

function IconSelect({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  return (
    <Select value={value} onChange={(e) => onChange(e.target.value)}>
      <option value="">{t('ohne')}</option>
      {Object.keys(CMS_ICONS).map((k) => <option key={k} value={k}>{k}</option>)}
    </Select>
  )
}

function BlockForm({ b, set }: { b: Block; set: (b: Block) => void }) {
  switch (b.type) {
    case 'hero':
      return (
        <div className="space-y-3">
          <Field label={t('Überschrift')}><Input value={b.title} onChange={(e) => set({ ...b, title: e.target.value })} /></Field>
          <Field label={t('Untertitel')}><Textarea rows={2} className="!font-sans" value={b.text} onChange={(e) => set({ ...b, text: e.target.value })} /></Field>
          <Row>
            <Field label={t('Button-Text')}><Input value={b.button_label} onChange={(e) => set({ ...b, button_label: e.target.value })} /></Field>
            <Field label={t('Button-Link')}><Input value={b.button_url} placeholder="https://… oder /seite/…" onChange={(e) => set({ ...b, button_url: e.target.value })} /></Field>
          </Row>
          <Row>
            <Field label={t('Hintergrundbild')}><ImageField value={b.image} onChange={(image) => set({ ...b, image })} /></Field>
            <Field label={t('Ausrichtung')}><Select value={b.align} onChange={(e) => set({ ...b, align: e.target.value })}><option value="center">{t('Mittig')}</option><option value="left">{t('Links')}</option></Select></Field>
          </Row>
        </div>
      )
    case 'text':
      return <Field label={t('Text')} hint={t('Markdown: # Überschrift, **fett**, *kursiv*, - Liste, [Link](https://…)')}><Textarea rows={8} className="!font-sans" value={b.markdown} onChange={(e) => set({ ...b, markdown: e.target.value })} /></Field>
    case 'image':
      return (
        <div className="space-y-3">
          <ImageField value={b.asset || null} onChange={(id) => set({ ...b, asset: id ?? '' })} />
          <Row>
            <Field label={t('Alternativtext')} hint={t('Für Screenreader')}><Input value={b.alt} onChange={(e) => set({ ...b, alt: e.target.value })} /></Field>
            <Field label={t('Breite')}><Select value={b.width} onChange={(e) => set({ ...b, width: e.target.value })}><option value="narrow">{t('Schmal')}</option><option value="wide">{t('Normal')}</option><option value="full">{t('Volle Breite')}</option></Select></Field>
          </Row>
          <Field label={t('Bildunterschrift')}><Input value={b.caption} onChange={(e) => set({ ...b, caption: e.target.value })} /></Field>
        </div>
      )
    case 'cards':
      return (
        <div className="space-y-3">
          <Row>
            <Field label={t('Überschrift')}><Input value={b.title} onChange={(e) => set({ ...b, title: e.target.value })} /></Field>
            <Field label={t('Spalten')}><Select value={b.columns} onChange={(e) => set({ ...b, columns: Number(e.target.value) })}>{[1, 2, 3, 4].map((n) => <option key={n} value={n}>{n}</option>)}</Select></Field>
          </Row>
          {b.items.map((c, i) => (
            <div key={i} className="space-y-2 rounded-md border border-line p-3">
              <div className="flex items-center justify-between"><span className="text-xs text-muted">{t('Karte {n}', { n: i + 1 })}</span><Button variant="ghost" className="!p-1" icon={<Trash2 className="size-3.5" />} disabled={b.items.length <= 1} onClick={() => set({ ...b, items: b.items.filter((_, j) => j !== i) })} /></div>
              <Row>
                <Field label={t('Titel')}><Input value={c.title} onChange={(e) => set({ ...b, items: b.items.map((x, j) => (j === i ? { ...x, title: e.target.value } : x)) })} /></Field>
                <Field label={t('Symbol')}><IconSelect value={c.icon} onChange={(icon) => set({ ...b, items: b.items.map((x, j) => (j === i ? { ...x, icon } : x)) })} /></Field>
              </Row>
              <Field label={t('Text')}><Textarea rows={2} className="!font-sans" value={c.text} onChange={(e) => set({ ...b, items: b.items.map((x, j) => (j === i ? { ...x, text: e.target.value } : x)) })} /></Field>
              <Row>
                <Field label={t('Button-Text')}><Input value={c.button_label} onChange={(e) => set({ ...b, items: b.items.map((x, j) => (j === i ? { ...x, button_label: e.target.value } : x)) })} /></Field>
                <Field label={t('Button-Link')}><Input value={c.button_url} onChange={(e) => set({ ...b, items: b.items.map((x, j) => (j === i ? { ...x, button_url: e.target.value } : x)) })} /></Field>
              </Row>
            </div>
          ))}
          {b.items.length < 12 && <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => set({ ...b, items: [...b.items, { icon: '', title: '', text: '', button_label: '', button_url: '' }] })}>{t('Karte hinzufügen')}</Button>}
        </div>
      )
    case 'faq':
      return (
        <div className="space-y-3">
          <Field label={t('Überschrift')}><Input value={b.title} onChange={(e) => set({ ...b, title: e.target.value })} /></Field>
          {b.items.map((f, i) => (
            <div key={i} className="space-y-2 rounded-md border border-line p-3">
              <div className="flex items-center justify-between"><span className="text-xs text-muted">{t('Frage {n}', { n: i + 1 })}</span><Button variant="ghost" className="!p-1" icon={<Trash2 className="size-3.5" />} disabled={b.items.length <= 1} onClick={() => set({ ...b, items: b.items.filter((_, j) => j !== i) })} /></div>
              <Input value={f.q} placeholder={t('Frage')} onChange={(e) => set({ ...b, items: b.items.map((x, j) => (j === i ? { ...x, q: e.target.value } : x)) })} />
              <Textarea rows={3} className="!font-sans" value={f.a} placeholder={t('Antwort (Markdown möglich)')} onChange={(e) => set({ ...b, items: b.items.map((x, j) => (j === i ? { ...x, a: e.target.value } : x)) })} />
            </div>
          ))}
          <Button variant="secondary" icon={<Plus className="size-4" />} onClick={() => set({ ...b, items: [...b.items, { q: '', a: '' }] })}>{t('Frage hinzufügen')}</Button>
        </div>
      )
    case 'button':
      return (
        <Row>
          <Field label={t('Text')}><Input value={b.label} onChange={(e) => set({ ...b, label: e.target.value })} /></Field>
          <Field label={t('Link')}><Input value={b.url} placeholder="https://… oder /seite/…" onChange={(e) => set({ ...b, url: e.target.value })} /></Field>
          <Field label={t('Stil')}><Select value={b.style} onChange={(e) => set({ ...b, style: e.target.value })}><option value="primary">{t('Hervorgehoben')}</option><option value="secondary">{t('Schlicht')}</option></Select></Field>
        </Row>
      )
    case 'video':
      return (
        <Row>
          <Field label={t('YouTube- oder Vimeo-Link')}><Input value={b.url} placeholder="https://www.youtube.com/watch?v=…" onChange={(e) => set({ ...b, url: e.target.value })} /></Field>
          <Field label={t('Titel')}><Input value={b.title} onChange={(e) => set({ ...b, title: e.target.value })} /></Field>
        </Row>
      )
    case 'notice':
      return (
        <div className="space-y-3">
          <Field label={t('Art')}><Select value={b.kind} onChange={(e) => set({ ...b, kind: e.target.value })}><option value="info">{t('Info')}</option><option value="ok">{t('Erfolg')}</option><option value="warn">{t('Warnung')}</option><option value="error">{t('Wichtig')}</option></Select></Field>
          <Field label={t('Text')}><Textarea rows={3} className="!font-sans" value={b.text} onChange={(e) => set({ ...b, text: e.target.value })} /></Field>
        </div>
      )
    case 'spacer':
      return <Field label={t('Größe')}><Select value={b.size} onChange={(e) => set({ ...b, size: e.target.value })}><option value="small">{t('Klein')}</option><option value="medium">{t('Mittel')}</option><option value="large">{t('Groß')}</option></Select></Field>
    default:
      return <p className="text-sm text-muted">{t('Keine Einstellungen.')}</p>
  }
}

// ---------------------------------------------------------------- Editor ---

/** Liste von Bausteinen bearbeiten (Seiten und Startseite der Kunden). */
export function BlockList({ blocks, onChange, open, setOpen, max = 60, addTitle }: { blocks: Block[]; onChange: (b: Block[]) => void; open: number | null; setOpen: (i: number | null) => void; max?: number; addTitle?: string }) {
  const move = (i: number, d: number) => {
    const j = i + d
    if (j < 0 || j >= blocks.length) return
    const next = [...blocks]
    ;[next[i], next[j]] = [next[j], next[i]]
    onChange(next)
    setOpen(j)
  }
  return (
    <>
      {blocks.map((b, i) => (
        <Card key={i} className={cx(open === i && 'border-accent/50')}>
          <div className="flex items-center gap-2 px-4 py-2.5">
            <button type="button" onClick={() => setOpen(open === i ? null : i)} className="flex-1 text-left text-sm font-medium">{i + 1}. {LABEL[b.type]}</button>
            <Button variant="ghost" className="!p-1.5" icon={<ArrowUp className="size-4" />} disabled={i === 0} onClick={() => move(i, -1)} aria-label={t('Nach oben')} />
            <Button variant="ghost" className="!p-1.5" icon={<ArrowDown className="size-4" />} disabled={i === blocks.length - 1} onClick={() => move(i, 1)} aria-label={t('Nach unten')} />
            <Button variant="ghost" className="!p-1.5" icon={<Copy className="size-4" />} disabled={blocks.length >= max} onClick={() => onChange([...blocks.slice(0, i + 1), structuredClone(b), ...blocks.slice(i + 1)])} aria-label={t('Kopieren')} />
            <Button variant="ghost" className="!p-1.5" icon={<Trash2 className="size-4" />} onClick={() => onChange(blocks.filter((_, j) => j !== i))} aria-label={t('Löschen')} />
          </div>
          {open === i && <div className="border-t border-line p-4"><BlockForm b={b} set={(nb) => onChange(blocks.map((x, j) => (j === i ? nb : x)))} /></div>}
        </Card>
      ))}

      <Card>
        <CardHeader title={addTitle ?? t('Baustein hinzufügen')} />
        <div className="grid grid-cols-2 gap-2 p-4 sm:grid-cols-3">
          {(Object.keys(NEW) as Block['type'][]).map((k) => (
            <Button key={k} variant="secondary" className="justify-start" icon={<Plus className="size-4" />} disabled={blocks.length >= max} onClick={() => { onChange([...blocks, NEW[k]()]); setOpen(blocks.length) }}>{LABEL[k]}</Button>
          ))}
        </div>
      </Card>
    </>
  )
}

function Editor({ id }: { id: string }) {
  const nav = useNavigate()
  const [page, setPage] = useState<PageInfo | null>(null)
  const [blocks, setBlocks] = useState<Block[]>([])
  const [meta, setMeta] = useState<Omit<PageInfo, 'id' | 'published' | 'changed' | 'published_at' | 'updated_at' | 'draft'> | null>(null)
  const [open, setOpen] = useState<number | null>(0)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [saved, setSaved] = useState('')

  const apply = useCallback((p: PageInfo) => {
    setPage(p)
    setBlocks(p.draft ?? [])
    const m = { slug: p.slug, title: p.title, icon: p.icon, visibility: p.visibility, in_menu: p.in_menu, on_login: p.on_login, sort: p.sort }
    setMeta(m)
    setSaved(JSON.stringify({ m, b: p.draft ?? [] }))
  }, [])
  useEffect(() => {
    api.get<PageInfo>(`/api/admin/cms/pages/${id}`).then(apply).catch((e) => setMsg({ ok: false, text: e.message }))
  }, [id, apply])
  const dirty = meta ? JSON.stringify({ m: meta, b: blocks }) !== saved : false
  const preview = useMemo(() => withVideoIds(blocks), [blocks])

  async function save(publish = false) {
    if (!meta) return
    setBusy(publish ? 'publish' : 'save')
    setMsg(null)
    try {
      let p = await api.put<PageInfo>(`/api/admin/cms/pages/${id}`, { ...meta, blocks })
      if (publish) p = await api.post<PageInfo>(`/api/admin/cms/pages/${id}/publish`)
      apply(p)
      setMsg({ ok: true, text: publish ? t('Veröffentlicht – die Seite ist jetzt unter /seite/{slug} zu sehen.', { slug: p.slug }) : t('Entwurf gespeichert.') })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }
  async function unpublish() {
    if (!confirm(t('Seite offline nehmen? Der Entwurf bleibt erhalten.'))) return
    try {
      apply(await api.post<PageInfo>(`/api/admin/cms/pages/${id}/unpublish`))
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    }
  }


  if (!page || !meta) return msg ? <Alert>{msg.text}</Alert> : <Spinner />
  return (
    <>
      <PageHeader
        title={meta.title || t('Seite')}
        subtitle={<><Link to="/admin/pages" className="hover:text-fg">{t('Seiten')}</Link> · <span className="font-mono">/seite/{meta.slug}</span> · {!page.published ? t('Entwurf') : page.changed ? t('Änderungen nicht veröffentlicht') : t('Veröffentlicht')}</>}
        actions={<>
          <a href={`/seite/${page.slug}?vorschau=1`} target="_blank" rel="noreferrer"><Button variant="secondary" icon={<Eye className="size-4" />}>{t('Vorschau')}</Button></a>
          {page.published && <Button variant="ghost" icon={<EyeOff className="size-4" />} onClick={unpublish}>{t('Offline nehmen')}</Button>}
          <Button variant="secondary" icon={<Save className="size-4" />} loading={busy === 'save'} disabled={!dirty} onClick={() => save(false)}>{t('Speichern')}</Button>
          <Button icon={<Send className="size-4" />} loading={busy === 'publish'} disabled={!dirty && page.published && !page.changed} onClick={() => save(true)}>{t('Veröffentlichen')}</Button>
        </>}
      />
      {msg && <div className="mb-4"><Alert kind={msg.ok ? 'ok' : 'error'}>{msg.text}</Alert></div>}
      <div className="grid gap-6 xl:grid-cols-[minmax(0,460px)_minmax(0,1fr)]">
        <div className="space-y-4">
          <Card>
            <CardHeader title={t('Einstellungen')} />
            <div className="space-y-3 p-5">
              <Row>
                <Field label={t('Titel')}><Input value={meta.title} maxLength={80} onChange={(e) => setMeta({ ...meta, title: e.target.value })} /></Field>
                <Field label={t('Adresse')}><Input value={meta.slug} onChange={(e) => setMeta({ ...meta, slug: slugify(e.target.value) })} /></Field>
              </Row>
              <Row>
                <Field label={t('Sichtbar für')}><Select value={meta.visibility} onChange={(e) => setMeta({ ...meta, visibility: e.target.value as 'public' | 'customers' })}><option value="customers">{t('Angemeldete Kunden')}</option><option value="public">{t('Alle (auch ohne Anmeldung)')}</option></Select></Field>
                <Field label={t('Symbol')}><IconSelect value={meta.icon} onChange={(icon) => setMeta({ ...meta, icon: icon || 'file-text' })} /></Field>
              </Row>
              <div className="flex flex-wrap gap-5 text-sm">
                <label className="flex items-center gap-2"><Switch on={meta.in_menu} onChange={(in_menu) => setMeta({ ...meta, in_menu })} label={t('Im Menü')} />{t('Im Menü anzeigen')}</label>
                <label className="flex items-center gap-2"><Switch on={meta.on_login} disabled={meta.visibility !== 'public'} onChange={(on_login) => setMeta({ ...meta, on_login })} label={t('Auf der Login-Seite')} />{t('Link auf der Login-Seite')}</label>
              </div>
              <Field label={t('Reihenfolge im Menü')} hint={t('Kleinere Zahl = weiter oben')}><Input type="number" className="!w-28" value={meta.sort} onChange={(e) => setMeta({ ...meta, sort: Number(e.target.value) || 0 })} /></Field>
            </div>
          </Card>

          <BlockList blocks={blocks} onChange={setBlocks} open={open} setOpen={setOpen} />

          <Button variant="ghost" onClick={() => nav('/admin/pages')}>{t('Zurück zur Übersicht')}</Button>
        </div>

        <div className="xl:sticky xl:top-6 xl:self-start">
          <p className="nf-eyebrow mb-3">{t('Live-Vorschau')}</p>
          <div className="max-h-[calc(100vh-8rem)] overflow-y-auto rounded-xl border border-dashed border-line bg-bg p-5">
            {blocks.length === 0 ? <p className="py-16 text-center text-sm text-muted">{t('Noch leer – links einen Baustein hinzufügen.')}</p> : <CmsBlocks blocks={preview} />}
          </div>
        </div>
      </div>
    </>
  )
}

export default function Pages() {
  const { id } = useParams()
  return id ? <Editor id={id} /> : <PageList />
}
