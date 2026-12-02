#!/usr/bin/env python3
"""Baut die Projektseite (nexoragamepanel.com): Startseite auf Deutsch und Englisch, Doku aus
site/docs/<sprache>/*.md, Changelog aus den GitHub-Releases, Spiele und Designs aus gems/ und themes/.

Aufruf: python3 site/build.py <ausgabe-ordner>     (braucht das Paket „markdown“)
Optional: GH_TOKEN für die GitHub-API (sonst ohne Anmeldung, reicht für gelegentliche Builds).
"""
import html, json, os, pathlib, re, shutil, sys, urllib.request

import markdown

root = pathlib.Path(__file__).resolve().parent.parent
site = root / "site"
out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else root / "_site")
REPO = "NexoraHost/nexoragamepanel"
if out.exists():
    shutil.rmtree(out)
shutil.copytree(site, out, ignore=shutil.ignore_patterns("build.py", "docs", "i18n.*.json", "index.html"))

# ---------------------------------------------------------------- Daten ---
games = []
for f in sorted((root / "gems").glob("*.json")):
    g = json.loads(f.read_text())
    games.append({"slug": g["slug"], "name": g["gem"].get("name", g["slug"]), "category": g.get("category") or "Sonstige",
                  "description": g.get("description") or g["gem"].get("description", ""), "icon": g.get("icon") or g["gem"].get("icon") or ""})
themes = []
for f in sorted((root / "themes").glob("*.json")):
    t = json.loads(f.read_text())
    themes.append({"id": f.stem, "name": t["name"], "description": t.get("description", ""), "style": t["style"]})
(out / "data.json").write_text(json.dumps({"games": games, "themes": themes}, ensure_ascii=False))

# ---------------------------------------------------------- Startseiten ---
CATS_EN = {"Sandbox & Bauen": "Sandbox & building", "Bots & Anwendungen": "Bots & apps", "Sonstige": "Other", "Strategie": "Strategy"}
LANGS = {
    "de": {"root": "", "docs": "docs/de/", "other_url": "en/", "other": "en", "label": "EN", "cats": {}},
    "en": {"root": "../", "docs": "../docs/en/", "other_url": "../", "other": "de", "label": "DE", "cats": CATS_EN},
}
template = (site / "index.html").read_text()
en_map = json.loads((site / "i18n.en.json").read_text())
for lang, c in LANGS.items():
    page = template
    if lang == "en":
        for de, en in en_map.items():
            if de not in page:
                raise SystemExit(f"Übersetzung passt nicht mehr zur Startseite: {de[:70]!r}")
            page = page.replace(de, en)
    for k, v in {"__LANG__": lang, "__ROOT__": c["root"], "__DOCS__": c["docs"], "__OTHER_LANG_URL__": c["other_url"],
                 "__OTHER_LANG__": c["other"], "__OTHER_LANG_LABEL__": c["label"], "__CATS__": json.dumps(c["cats"], ensure_ascii=False)}.items():
        page = page.replace(k, v)
    target = out / ("index.html" if lang == "de" else "en/index.html")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(page)

# --------------------------------------------------------------- Doku ---
UI = {
    "de": {"docs": "Dokumentation", "home": "Startseite", "changelog": "Changelog", "edit": "Diese Seite auf GitHub bearbeiten", "other": "English",
           "released": "veröffentlicht am", "no_releases": "Noch keine Releases.", "all": "Alle Releases auf GitHub"},
    "en": {"docs": "Documentation", "home": "Home", "changelog": "Changelog", "edit": "Edit this page on GitHub", "other": "Deutsch",
           "released": "released on", "no_releases": "No releases yet.", "all": "All releases on GitHub"},
}
md = lambda text: markdown.markdown(text, extensions=["tables", "fenced_code", "toc", "sane_lists"], extension_configs={"toc": {"permalink": False}})


def front(text):
    meta = {}
    if text.startswith("---\n"):
        head, text = text[4:].split("\n---\n", 1)
        for line in head.splitlines():
            k, _, v = line.partition(":")
            meta[k.strip()] = v.strip()
    return meta, text


def releases():
    req = urllib.request.Request(f"https://api.github.com/repos/{REPO}/releases?per_page=50", headers={"Accept": "application/vnd.github+json", "User-Agent": "nexoragamepanel-site"})
    if os.environ.get("GH_TOKEN"):
        req.add_header("Authorization", f"Bearer {os.environ['GH_TOKEN']}")
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            return [x for x in json.load(r) if not x.get("draft")]
    except Exception as e:  # Seite trotzdem bauen
        print(f"Hinweis: Releases nicht abrufbar ({e})", file=sys.stderr)
        return []


DOC_CSS = (site / "docs" / "docs.css").read_text() if (site / "docs" / "docs.css").exists() else ""
rel = releases()
for lang in ("de", "en"):
    ui = UI[lang]
    pages = []
    for f in sorted((site / "docs" / lang).glob("*.md")):
        meta, body = front(f.read_text())
        if meta.get("source"):
            extra = (root / meta["source"]).read_text()
            extra = re.sub(r"^# .*\n", "", extra, count=1) if body.lstrip().startswith("#") else extra
            body = body + "\n" + extra
        pages.append({"slug": meta["slug"], "title": meta["title"], "body": body, "file": f.relative_to(root).as_posix()})
    # Changelog aus den Releases
    parts = [f"# {ui['changelog']}\n"]
    for r in rel:
        date = (r.get("published_at") or "")[:10]
        parts.append(f"## {html.escape(r['name'] or r['tag_name'])}\n\n<p class=\"meta\">{ui['released']} {date} · <a href=\"{r['html_url']}\">{r['tag_name']}</a></p>\n\n{r.get('body') or ''}\n")
    if not rel:
        parts.append(ui["no_releases"])
    parts.append(f"\n[{ui['all']}](https://github.com/{REPO}/releases)\n")
    pages.append({"slug": "changelog", "title": ui["changelog"], "body": "\n".join(parts), "file": None})

    nav = "".join(f'<a href="{p["slug"]}.html" data-slug="{p["slug"]}">{html.escape(p["title"])}</a>' for p in pages)
    other = "en" if lang == "de" else "de"
    for p in pages:
        content = md(p["body"])
        edit = f'<p class="edit"><a href="https://github.com/{REPO}/edit/main/{p["file"]}">{ui["edit"]}</a></p>' if p["file"] else ""
        doc = f"""<!doctype html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html.escape(p['title'])} – NexoraGamePanel</title>
<link rel="icon" href="../../favicon.svg" type="image/svg+xml">
<link rel="alternate" hreflang="{other}" href="../{other}/{p['slug']}.html">
<link rel="stylesheet" href="../docs.css">
</head>
<body>
<header><div class="wrap">
  <a class="brand" href="{'../../' if lang == 'de' else '../../en/'}"><img src="../../mark.svg" alt=""><span>Nexora<b>GamePanel</b></span></a>
  <span class="crumb">{ui['docs']}</span>
  <nav><a href="https://github.com/{REPO}">GitHub</a><a class="lang" href="../{other}/{p['slug']}.html" hreflang="{other}">{ui['other']}</a></nav>
</div></header>
<div class="wrap layout">
  <aside><nav class="side">{nav.replace(f'data-slug="{p["slug"]}"', 'class="on" aria-current="page"')}</nav></aside>
  <main class="doc">{content}{edit}</main>
</div>
<footer><div class="wrap"><a href="{'../../' if lang == 'de' else '../../en/'}">{ui['home']}</a><a href="https://nexorahost.com/impressum">{'Impressum' if lang == 'de' else 'Legal notice'}</a><a href="https://nexorahost.com/Datenschutz">{'Datenschutz' if lang == 'de' else 'Privacy'}</a></div></footer>
</body>
</html>
"""
        target = out / "docs" / lang / f"{p['slug']}.html"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(doc)
shutil.copy(site / "docs" / "docs.css", out / "docs" / "docs.css")
(out / "docs" / "index.html").write_text('<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="0; url=de/index.html"><a href="de/index.html">Dokumentation</a>\n')
print(f"{len(games)} Spiele, {len(themes)} Designs, {len(rel)} Releases → {out}")
