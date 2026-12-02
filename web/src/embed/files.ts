// <nexoforge-files server="…" token="…"> – Dateimanager (Liste, Editor, Hoch-/Herunterladen, Ordner, Umbenennen, Löschen).

import { BASE_CSS, PanelClient, esc, loadBranding, themeCss } from './client'
import { locale, t } from '../i18n'

type Entry = { name: string; is_dir: boolean; is_symlink: boolean; size: number; modified: number }

const EDITABLE_MAX = 2 * 1024 * 1024
const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name)
const q = (p: string) => `?path=${encodeURIComponent(p)}`
const fmtSize = (b: number) => (b < 1024 ? `${b} B` : b < 1048576 ? `${(b / 1024).toFixed(1)} KB` : b < 1073741824 ? `${(b / 1048576).toFixed(1)} MB` : `${(b / 1073741824).toFixed(1)} GB`)
const fmtDate = (s: number) => (s ? new Date(s * 1000).toLocaleString(locale(), { dateStyle: 'short', timeStyle: 'short' }) : '')
const ICON_DIR = '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>'
const ICON_FILE = '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2"><path d="M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9z"/><path d="M14 3v6h6"/></svg>'

export class NexoraGamePanelFiles extends HTMLElement {
  private client!: PanelClient
  private root = this.attachShadow({ mode: 'open' })
  private cwd = ''
  private entries: Entry[] = []
  private editing: { path: string; original: string } | null = null

  connectedCallback() {
    this.client = new PanelClient(this)
    this.cwd = (this.getAttribute('path') || '').replace(/^\/+|\/+$/g, '')
    const height = this.getAttribute('height') || '460px'
    this.root.innerHTML = `<style id="theme"></style><style>${BASE_CSS}
      .body{height:${esc(height)};overflow:auto}
      .crumbs{display:flex;flex-wrap:wrap;align-items:center;gap:2px;font-size:13px}
      .crumbs a{color:var(--nf-muted);cursor:pointer;padding:2px 4px;border-radius:4px;text-decoration:none}
      .crumbs a:hover{color:var(--nf-fg);background:var(--nf-surface-2)}
      table{width:100%;border-collapse:collapse;font-size:13px}
      td{padding:7px 14px;border-bottom:1px solid var(--nf-line);white-space:nowrap}
      tr:hover td{background:var(--nf-surface-2)}
      td.name{width:100%;max-width:0;overflow:hidden;text-overflow:ellipsis}
      td.name a{display:inline-flex;align-items:center;gap:8px;color:var(--nf-fg);cursor:pointer;text-decoration:none}
      td.name a svg{color:var(--nf-muted);flex:none} td.name a.dir svg{color:var(--nf-accent)}
      td.act{text-align:right} td.act button{padding:3px 8px;font-size:12px}
      .empty{padding:40px;text-align:center;color:var(--nf-muted)}
      textarea{width:100%;height:100%;border:0;border-radius:0;resize:none;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:12.5px;line-height:1.55;padding:12px 14px;tab-size:4}
      .drop{outline:2px dashed var(--nf-accent);outline-offset:-6px}
      @media (max-width:560px){td.size,td.date{display:none}}
    </style>
    <div class="box" part="box"><div id="bar" class="bar"></div><div id="err"></div><div class="body" id="body"></div></div>
    <input type="file" id="upload" multiple hidden>`
    loadBranding(this.client.base).then((theme) => (this.root.getElementById('theme')!.textContent = themeCss(theme)))
    const upload = this.root.getElementById('upload') as HTMLInputElement
    upload.addEventListener('change', () => this.upload(upload.files).finally(() => (upload.value = '')))
    const body = this.root.getElementById('body')!
    body.addEventListener('dragover', (e) => {
      if (this.editing) return
      e.preventDefault()
      body.classList.add('drop')
    })
    body.addEventListener('dragleave', () => body.classList.remove('drop'))
    body.addEventListener('drop', (e) => {
      body.classList.remove('drop')
      if (this.editing || !e.dataTransfer?.files.length) return
      e.preventDefault()
      this.upload(e.dataTransfer.files)
    })
    this.load()
  }

  private error(msg: string) {
    this.root.getElementById('err')!.innerHTML = msg ? `<div class="error">${esc(msg)}</div>` : ''
  }

  private async run(fn: () => Promise<unknown>) {
    try {
      this.error('')
      await fn()
    } catch (e) {
      this.error((e as Error).message)
    }
  }

  private async load() {
    this.editing = null
    this.renderBar()
    this.root.getElementById('body')!.innerHTML = `<div class="empty">${esc(t('Lädt …'))}</div>`
    await this.run(async () => {
      this.entries = await this.client.json<Entry[]>('GET', `/files/list${q(this.cwd)}`)
      this.entries.sort((a, b) => Number(b.is_dir) - Number(a.is_dir) || a.name.localeCompare(b.name))
    })
    this.renderList()
  }

  private renderBar() {
    const bar = this.root.getElementById('bar')!
    if (this.editing) {
      bar.innerHTML = `<button class="ghost" data-a="back">← ${esc(t('Zurück'))}</button><span class="grow mono title">/${esc(this.editing.path)}</span>
        <button class="primary" data-a="save">${esc(t('Speichern'))}</button>`
    } else {
      const parts = this.cwd ? this.cwd.split('/') : []
      const crumbs = [`<a data-p="">/ home</a>`, ...parts.map((p, i) => `<span class="muted">/</span><a data-p="${esc(parts.slice(0, i + 1).join('/'))}">${esc(p)}</a>`)]
      bar.innerHTML = `<div class="grow crumbs">${crumbs.join('')}</div>
        <button data-a="newfile">${esc(t('Neue Datei'))}</button><button data-a="mkdir">${esc(t('Neuer Ordner'))}</button><button class="primary" data-a="upload">${esc(t('Hochladen'))}</button>`
    }
    bar.querySelectorAll<HTMLElement>('[data-p]').forEach((a) => a.addEventListener('click', () => ((this.cwd = a.dataset.p!), this.load())))
    bar.querySelectorAll<HTMLButtonElement>('button[data-a]').forEach((b) => b.addEventListener('click', () => this.barAction(b.dataset.a!)))
  }

  private barAction(a: string) {
    if (a === 'upload') return (this.root.getElementById('upload') as HTMLInputElement).click()
    if (a === 'save') return this.save()
    if (a === 'back') {
      const ta = this.root.querySelector('textarea')
      if (ta && ta.value !== this.editing?.original && !confirm(t('Änderungen verwerfen?'))) return
      return this.load()
    }
    if (a === 'mkdir') {
      const n = this.askName(t('Name des neuen Ordners'))
      if (n) this.run(async () => (await this.client.json('POST', '/files/mkdir', { path: join(this.cwd, n) }), this.load()))
    }
    if (a === 'newfile') {
      const n = this.askName(t('Name der neuen Datei'))
      if (n) this.openEditor(join(this.cwd, n), '', '\u0000')
    }
  }

  private askName(label: string, value = ''): string | null {
    const n = prompt(label, value)?.trim()
    if (!n) return null
    if (n.includes('/') || n === '.' || n === '..') {
      this.error(t('Ungültiger Name'))
      return null
    }
    return n
  }

  private renderList() {
    const body = this.root.getElementById('body')!
    if (!this.entries.length) {
      body.innerHTML = `<div class="empty">${esc(t('Dieser Ordner ist leer. Dateien hierher ziehen oder „Hochladen“ wählen.'))}</div>`
      return
    }
    body.innerHTML = `<table>${this.entries
      .map(
        (e, i) => `<tr data-i="${i}"><td class="name"><a class="${e.is_dir ? 'dir' : ''}" data-a="open">${e.is_dir ? ICON_DIR : ICON_FILE}<span>${esc(e.name)}</span></a></td>
        <td class="muted size">${e.is_dir ? '' : fmtSize(e.size)}</td><td class="muted date">${fmtDate(e.modified)}</td>
        <td class="act">${e.is_dir ? '' : `<button class="ghost" data-a="download" title="${esc(t('Herunterladen'))}">↓</button>`}<button class="ghost" data-a="rename" title="${esc(t('Umbenennen'))}">✎</button><button class="ghost" data-a="delete" title="${esc(t('Löschen'))}" style="color:var(--nf-bad)">✕</button></td></tr>`,
      )
      .join('')}</table>`
    body.querySelectorAll<HTMLElement>('[data-a]').forEach((el) =>
      el.addEventListener('click', () => this.rowAction(el.dataset.a!, this.entries[Number(el.closest('tr')!.dataset.i)])),
    )
  }

  private rowAction(a: string, e: Entry) {
    const path = join(this.cwd, e.name)
    if (a === 'open') {
      if (e.is_dir) return ((this.cwd = path), this.load())
      if (e.size > EDITABLE_MAX) return this.error(t('Datei zu groß für den Editor – bitte herunterladen.'))
      return this.run(async () => {
        const text = await (await this.client.request('GET', `/files/contents${q(path)}`)).text()
        this.openEditor(path, text, text)
      })
    }
    if (a === 'download')
      return this.run(async () => {
        const blob = await (await this.client.request('GET', `/files/contents${q(path)}`)).blob()
        const url = URL.createObjectURL(blob)
        const link = Object.assign(document.createElement('a'), { href: url, download: e.name })
        this.root.appendChild(link)
        link.click()
        link.remove()
        setTimeout(() => URL.revokeObjectURL(url), 1000)
      })
    if (a === 'rename') {
      const n = this.askName(t('Neuer Name'), e.name)
      if (n && n !== e.name) this.run(async () => (await this.client.json('POST', '/files/rename', { from: path, to: join(this.cwd, n) }), this.load()))
    }
    if (a === 'delete' && confirm(e.is_dir ? t('„{name}“ wirklich löschen? Der Ordner wird mit Inhalt gelöscht.', { name: e.name }) : t('„{name}“ wirklich löschen?', { name: e.name })))
      this.run(async () => (await this.client.json('POST', '/files/delete', { path }), this.load()))
  }

  private openEditor(path: string, content: string, original: string) {
    this.editing = { path, original }
    this.renderBar()
    const body = this.root.getElementById('body')!
    body.innerHTML = `<textarea spellcheck="false" aria-label="${esc(t('Dateiinhalt'))}"></textarea>`
    const ta = body.querySelector('textarea')!
    ta.value = content
    ta.addEventListener('keydown', (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key === 's') {
        e.preventDefault()
        this.save()
      } else if (e.key === 'Tab' && !e.shiftKey) {
        e.preventDefault()
        ta.setRangeText('\t', ta.selectionStart, ta.selectionEnd, 'end')
      }
    })
    ta.focus()
  }

  private async save() {
    const ta = this.root.querySelector('textarea')
    if (!ta || !this.editing) return
    const btn = this.root.querySelector<HTMLButtonElement>('button[data-a="save"]')!
    btn.disabled = true
    await this.run(async () => {
      await this.client.request('PUT', `/files/contents${q(this.editing!.path)}`, ta.value, false)
      this.editing!.original = ta.value
      btn.textContent = t('Gespeichert') + ' ✓'
      setTimeout(() => (btn.textContent = t('Speichern')), 1500)
    })
    btn.disabled = false
  }

  private async upload(files: FileList | null) {
    if (!files?.length) return
    const body = this.root.getElementById('body')!
    for (const [i, f] of Array.from(files).entries()) {
      body.insertAdjacentHTML('afterbegin', i === 0 ? '<div class="empty" id="up"></div>' : '')
      this.root.getElementById('up')!.textContent = t('Lade hoch: {name} ({i}/{n}) …', { name: f.name, i: i + 1, n: files.length })
      try {
        await this.client.request('PUT', `/files/contents${q(join(this.cwd, f.name))}`, f, false)
      } catch (e) {
        this.error(`${f.name}: ${(e as Error).message}`)
        break
      }
    }
    const err = this.root.getElementById('err')!.innerHTML
    await this.load()
    if (err) this.root.getElementById('err')!.innerHTML = err
  }
}
