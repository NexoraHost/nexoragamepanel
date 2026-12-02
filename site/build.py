#!/usr/bin/env python3
"""Erzeugt die Daten der Projektseite (Spiele + Designs) aus gems/ und themes/.

Aufruf: python3 site/build.py <ausgabe-ordner>   (kopiert die Seite und schreibt data.json)
"""
import json, pathlib, shutil, sys

root = pathlib.Path(__file__).resolve().parent.parent
out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else root / "_site")
if out.exists():
    shutil.rmtree(out)
shutil.copytree(root / "site", out, ignore=shutil.ignore_patterns("build.py"))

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
print(f"{len(games)} Spiele, {len(themes)} Designs → {out}")
