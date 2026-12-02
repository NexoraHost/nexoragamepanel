import { useCallback, useEffect, useRef, useState } from 'react'
import { ArrowLeft, ChevronRight, Download, File as FileIcon, FileArchive, FilePlus, Folder, FolderPlus, Home, Loader2, PackageOpen, Pencil, Save, Trash2, Upload, X } from 'lucide-react'
import { api, formatBytes, type FileEntry } from '../../api'
import { Alert, Button, Card, Empty, Input, Modal, Spinner, cx } from '../../components/ui'
import { locale, t } from '../../i18n'

const EDITABLE_MAX = 2 * 1024 * 1024
const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name)
/** Unterstützte Archive (wie im Node, `archive.rs`). */
const isArchive = (name: string) => /\.(zip|jar|mrpack|tar|tar\.gz|tgz|tar\.zst|tzst)$/i.test(name)
type ArchiveStats = { files: number; dirs: number; bytes: number; skipped: number; archive?: string }

export default function Files({ id }: { id: string }) {
  // Ordner direkt öffnen (z. B. „plugins“ aus der Absturz-Erklärung).
  const [dir, setDir] = useState(() => new URLSearchParams(window.location.search).get('path')?.replace(/^\/+|\.\.+/g, '') ?? '')
  const [entries, setEntries] = useState<FileEntry[] | null>(null)
  const [error, setError] = useState('')
  const [editing, setEditing] = useState<{ path: string; content: string; original: string } | null>(null)
  const [prompt, setPrompt] = useState<{ kind: 'file' | 'folder' | 'rename'; value: string; from?: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [working, setWorking] = useState('')
  const [notice, setNotice] = useState('')
  const upload = useRef<HTMLInputElement>(null)
  const base = `/api/servers/${id}/files`

  const load = useCallback(async () => {
    setError('')
    try {
      setEntries(await api.get<FileEntry[]>(`${base}/list?path=${encodeURIComponent(dir)}`))
    } catch (e) {
      setError((e as Error).message)
      setEntries([])
    }
  }, [base, dir])

  useEffect(() => {
    setEntries(null)
    setSelected(new Set())
    setNotice('')
    load()
  }, [load])

  const toggle = (name: string) =>
    setSelected((cur) => {
      const next = new Set(cur)
      if (next.has(name)) next.delete(name)
      else next.add(name)
      return next
    })

  /** Packen/Entpacken: kann bei großen Archiven dauern – solange Hinweis statt Knöpfen. */
  async function archiveOp(op: 'compress' | 'decompress', body: Record<string, unknown>, label: string) {
    setWorking(label)
    setError('')
    setNotice('')
    try {
      const r = await api.post<ArchiveStats>(`${base}/${op}`, { root: dir, ...body })
      const parts = [
        op === 'compress' ? t('Gepackt: {name}', { name: r.archive?.split('/').pop() ?? '' }) : t('Entpackt'),
        t('{n} Dateien, {size}', { n: r.files, size: formatBytes(r.bytes) }),
      ]
      if (r.skipped) parts.push(t('{n} Verknüpfungen/Sonderdateien übersprungen', { n: r.skipped }))
      setNotice(parts.join(' · '))
      setSelected(new Set())
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setWorking('')
      load()
    }
  }

  async function removeSelected() {
    const names = [...selected]
    if (!confirm(t('{n} Einträge wirklich löschen? Ordner werden mit Inhalt gelöscht.', { n: names.length }))) return
    setWorking(t('Wird gelöscht …'))
    try {
      for (const n of names) await api.post(`${base}/delete`, { path: join(dir, n) })
      setSelected(new Set())
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setWorking('')
      load()
    }
  }

  async function open(e: FileEntry) {
    if (e.is_dir) return setDir(join(dir, e.name))
    // Archive nicht als Text öffnen, sondern Entpacken anbieten.
    if (isArchive(e.name) && !e.is_symlink) {
      if (confirm(t('„{name}“ hier entpacken? Vorhandene Dateien mit gleichem Namen werden überschrieben.', { name: e.name }))) archiveOp('decompress', { file: e.name }, t('{name} wird entpackt …', { name: e.name }))
      return
    }
    if (e.size > EDITABLE_MAX) return setError(t('Datei zu groß für den Editor – bitte herunterladen.'))
    try {
      const content = await api.text(`${base}/contents?path=${encodeURIComponent(join(dir, e.name))}`)
      setEditing({ path: join(dir, e.name), content, original: content })
    } catch (err) {
      setError((err as Error).message)
    }
  }

  async function save() {
    if (!editing) return
    setBusy(true)
    try {
      await api.put(`${base}/contents?path=${encodeURIComponent(editing.path)}`, editing.content)
      setEditing({ ...editing, original: editing.content })
      load()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  async function remove(e: FileEntry) {
    if (!confirm(`${t('„{name}“ wirklich löschen?', { name: e.name })}${e.is_dir ? ` ${t('Der Ordner wird mit Inhalt gelöscht.')}` : ''}`)) return
    try {
      await api.post(`${base}/delete`, { path: join(dir, e.name) })
      load()
    } catch (err) {
      setError((err as Error).message)
    }
  }

  async function download(e: FileEntry) {
    const res = await fetch(`${base}/contents?path=${encodeURIComponent(join(dir, e.name))}`)
    if (!res.ok) return setError(t('Download fehlgeschlagen'))
    const url = URL.createObjectURL(await res.blob())
    const a = Object.assign(document.createElement('a'), { href: url, download: e.name })
    a.click()
    URL.revokeObjectURL(url)
  }

  async function uploadFiles(files: FileList | null) {
    if (!files) return
    setBusy(true)
    try {
      for (const f of Array.from(files)) {
        const res = await fetch(`${base}/contents?path=${encodeURIComponent(join(dir, f.name))}`, {
          method: 'PUT',
          headers: { 'x-nexo-request': '1', 'content-type': 'application/octet-stream' },
          body: f,
        })
        if (!res.ok) throw new Error((await res.json().catch(() => ({}))).error ?? t('Upload von {name} fehlgeschlagen', { name: f.name }))
      }
      load()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
      if (upload.current) upload.current.value = ''
    }
  }

  async function submitPrompt() {
    if (!prompt?.value.trim()) return
    const target = join(dir, prompt.value.trim())
    try {
      if (prompt.kind === 'folder') await api.post(`${base}/mkdir`, { path: target })
      if (prompt.kind === 'rename') await api.post(`${base}/rename`, { from: join(dir, prompt.from!), to: target })
      if (prompt.kind === 'file') {
        setPrompt(null)
        return setEditing({ path: target, content: '', original: '\u0000' })
      }
      setPrompt(null)
      load()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  if (editing) {
    const dirty = editing.content !== editing.original
    return (
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-4 py-3">
          <button onClick={() => (!dirty || confirm(t('Änderungen verwerfen?'))) && setEditing(null)} className="inline-flex items-center gap-2 text-sm text-muted hover:text-fg">
            <ArrowLeft className="size-4" /> {t('Zurück')}
          </button>
          <span className="truncate font-mono text-sm">/{editing.path}</span>
          <Button onClick={save} loading={busy} disabled={!dirty} icon={<Save className="size-4" />}>
            {t('Speichern')}
          </Button>
        </div>
        {error && <div className="p-3"><Alert>{error}</Alert></div>}
        <textarea
          value={editing.content}
          onChange={(e) => setEditing({ ...editing, content: e.target.value })}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === 's') {
              e.preventDefault()
              save()
            }
          }}
          spellCheck={false}
          className="h-[60vh] w-full resize-none bg-bg p-4 font-mono text-sm leading-relaxed focus:outline-none"
          aria-label={t('Dateiinhalt')}
        />
      </Card>
    )
  }

  const crumbs = dir ? dir.split('/') : []
  return (
    <Card>
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-line px-4 py-3">
        <nav className="flex min-w-0 flex-wrap items-center gap-1 text-sm">
          <button onClick={() => setDir('')} className="rounded p-1 text-muted hover:text-fg" aria-label={t('Hauptverzeichnis')}>
            <Home className="size-4" />
          </button>
          {crumbs.map((c, i) => (
            <span key={i} className="flex items-center gap-1">
              <ChevronRight className="size-3.5 text-muted" />
              <button onClick={() => setDir(crumbs.slice(0, i + 1).join('/'))} className="hover:text-accent">
                {c}
              </button>
            </span>
          ))}
        </nav>
        <div className="flex flex-wrap gap-2">
          <Button variant="secondary" icon={<FilePlus className="size-4" />} onClick={() => setPrompt({ kind: 'file', value: '' })}>{t('Datei')}</Button>
          <Button variant="secondary" icon={<FolderPlus className="size-4" />} onClick={() => setPrompt({ kind: 'folder', value: '' })}>{t('Ordner')}</Button>
          <Button variant="secondary" loading={busy} icon={<Upload className="size-4" />} onClick={() => upload.current?.click()}>{t('Hochladen')}</Button>
          <input ref={upload} type="file" multiple hidden onChange={(e) => uploadFiles(e.target.files)} />
        </div>
      </div>
      {selected.size > 0 && (
        <div className="flex flex-wrap items-center gap-2 border-b border-line bg-accent/5 px-4 py-2 text-sm">
          <span className="mr-auto font-medium">{t('{n} ausgewählt', { n: selected.size })}</span>
          <Button variant="secondary" disabled={!!working} icon={<FileArchive className="size-4" />} onClick={() => archiveOp('compress', { files: [...selected] }, t('Wird gepackt …'))}>{t('Packen')}</Button>
          <Button variant="secondary" disabled={!!working} icon={<Trash2 className="size-4" />} onClick={removeSelected}>{t('Löschen')}</Button>
          <button onClick={() => setSelected(new Set())} className="rounded p-1.5 text-muted hover:bg-surface-2 hover:text-fg" title={t('Auswahl aufheben')} aria-label={t('Auswahl aufheben')}>
            <X className="size-4" />
          </button>
        </div>
      )}
      {working && <div className="p-3"><Alert kind="info"><span className="inline-flex items-center gap-2"><Loader2 className="size-4 animate-spin" /> {working} {t('Bei großen Archiven kann das einige Minuten dauern.')}</span></Alert></div>}
      {notice && <div className="p-3"><Alert kind="ok">{notice}</Alert></div>}
      {error && <div className="p-3"><Alert>{error}</Alert></div>}
      {!entries ? (
        <Spinner />
      ) : entries.length === 0 ? (
        <Empty icon={<Folder className="size-6" />} title={t('Ordner ist leer')} />
      ) : (
        <ul className="divide-y divide-line">
          <li className="flex items-center gap-3 px-4 py-1.5 text-xs text-muted">
            <input
              type="checkbox"
              className="size-4 accent-[var(--color-accent)]"
              checked={selected.size > 0 && selected.size === entries.length}
              ref={(el) => { if (el) el.indeterminate = selected.size > 0 && selected.size < entries.length }}
              onChange={(ev) => setSelected(ev.target.checked ? new Set(entries.map((x) => x.name)) : new Set())}
              aria-label={t('Alle auswählen')}
            />
            <span>{t('Alle auswählen')}</span>
          </li>
          {dir && (
            <li>
              <button onClick={() => setDir(crumbs.slice(0, -1).join('/'))} className="flex w-full items-center gap-3 px-4 py-2.5 text-sm text-muted hover:bg-surface-2">
                <ArrowLeft className="size-4" /> ..
              </button>
            </li>
          )}
          {entries.map((e) => (
            <li key={e.name} className={cx('group flex items-center gap-3 px-4 py-2 hover:bg-surface-2', selected.has(e.name) && 'bg-accent/5')}>
              <input type="checkbox" className="size-4 shrink-0 accent-[var(--color-accent)]" checked={selected.has(e.name)} onChange={() => toggle(e.name)} aria-label={t('{name} auswählen', { name: e.name })} />
              <button onClick={() => open(e)} className="flex min-w-0 flex-1 items-center gap-3 text-left text-sm">
                {e.is_dir ? <Folder className="size-4 shrink-0 text-accent" /> : <FileIcon className="size-4 shrink-0 text-muted" />}
                <span className={cx('truncate', e.is_symlink && 'italic text-muted')}>{e.name}</span>
              </button>
              <span className="hidden w-24 text-right text-xs text-muted tabular-nums sm:block">{e.is_dir ? '' : formatBytes(e.size)}</span>
              <span className="hidden w-36 text-right text-xs text-muted md:block">{new Date(e.modified * 1000).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' })}</span>
              <div className="flex shrink-0 justify-end gap-1 opacity-100 transition-opacity sm:w-[124px] sm:opacity-0 sm:group-hover:opacity-100">
                {!e.is_dir && !e.is_symlink && isArchive(e.name) && (
                  <button disabled={!!working} onClick={() => archiveOp('decompress', { file: e.name }, t('{name} wird entpackt …', { name: e.name }))} className="rounded p-1.5 text-muted hover:bg-bg hover:text-fg disabled:opacity-40" title={t('Hier entpacken')} aria-label={t('Hier entpacken')}>
                    <PackageOpen className="size-4" />
                  </button>
                )}
                {!e.is_dir && (
                  <button onClick={() => download(e)} className="rounded p-1.5 text-muted hover:bg-bg hover:text-fg" title={t('Herunterladen')} aria-label={t('Herunterladen')}>
                    <Download className="size-4" />
                  </button>
                )}
                <button onClick={() => setPrompt({ kind: 'rename', value: e.name, from: e.name })} className="rounded p-1.5 text-muted hover:bg-bg hover:text-fg" title={t('Umbenennen')} aria-label={t('Umbenennen')}>
                  <Pencil className="size-4" />
                </button>
                <button onClick={() => remove(e)} className="rounded p-1.5 text-muted hover:bg-bg hover:text-bad" title={t('Löschen')} aria-label={t('Löschen')}>
                  <Trash2 className="size-4" />
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
      <Modal open={!!prompt} onClose={() => setPrompt(null)} title={{ file: t('Neue Datei'), folder: t('Neuer Ordner'), rename: t('Umbenennen') }[prompt?.kind ?? 'file']}>
        <form onSubmit={(e) => (e.preventDefault(), submitPrompt())} className="space-y-4">
          <Input autoFocus value={prompt?.value ?? ''} onChange={(e) => prompt && setPrompt({ ...prompt, value: e.target.value })} placeholder={t('Name')} />
          <div className="flex justify-end gap-2">
            <Button type="button" variant="ghost" onClick={() => setPrompt(null)}>{t('Abbrechen')}</Button>
            <Button type="submit">OK</Button>
          </div>
        </form>
      </Modal>
    </Card>
  )
}
