# NexoraGamePanel

[English](README.md) · **Deutsch**

Freies Gameserver-Panel für Hoster und Communities: Weboberfläche und API in Rust und React, mit eigenem Node-Daemon. Docker wird nicht gebraucht, die Gameserver laufen mit `crun`, eigenem Netzwerk und Ressourcen-Limits.

Ein Projekt von [NexoraHost](https://nexorahost.com) – dort läuft es auch im eigenen Hosting-Betrieb. Projektseite: [nexoragamepanel.com](https://nexoragamepanel.com) · Live-Demo: [demo.nexoragamepanel.com](https://demo.nexoragamepanel.com) · Doku: [nexoragamepanel.com/docs](https://nexoragamepanel.com/docs/de/index.html)

Lizenz: [AGPL-3.0](LICENSE). Du darfst es frei nutzen, verändern und weitergeben. Wer eine veränderte Version für andere betreibt, zum Beispiel als Hoster, muss deren Quellcode ebenfalls unter der AGPL bereitstellen.

| Komponente | Läuft auf | Aufgabe |
|---|---|---|
| `nexo-panel` | Panel-Server | Weboberfläche, REST-API, Benutzer, Abrechnungsanbindung (WHMCS-Modul) |
| `nexo-node` | Gameserver-Maschinen | startet Server mit crun, Netzwerk-Isolation, Backups, SFTP |
| `gems/` | im Panel eingebettet | über 70 fertige Spiele-Vorlagen (Minecraft, ARK, Rust, Palworld, Valheim …) |

## Installation

Du brauchst:

- einen Server mit **Debian 12** oder neuer bzw. **Ubuntu 22.04** oder neuer und root-Zugang
- eine **Domain** (z. B. `panel.deine-firma.de`), deren A-Eintrag auf die IP dieses Servers zeigt

### 1. Panel installieren

Als root auf dem Server ausführen:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash
```

Am Ende zeigt das Terminal eine Adresse und einen **Einrichtungscode**. Öffne die Adresse im Browser, gib den Code ein und folge dem Assistenten:

1. Domain eintragen
2. Administrator anlegen
3. Fertig – das Panel holt sich automatisch ein SSL-Zertifikat

Code vergessen? Einen neuen gibt es als root mit `nexoforge-setup-code`.

### 2. Gameserver-Node hinzufügen

Im Panel unter **Nodes → Node hinzufügen** bekommst du einen fertigen Befehl mit einem Einmal-Link. Diesen Befehl als root auf dem Gameserver ausführen. Er sieht so aus:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- node --join https://panel.deine-firma.de/api/join/…
```

Der Node meldet sich danach von selbst im Panel.

### Alles auf einem Server

Panel und Gameserver auf derselben Maschine, ganz ohne Browser-Assistent. Ersetze Domain und E-Mail durch deine eigenen:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- panel --domain panel.deine-firma.de --email admin@deine-firma.de --node
```

Das Admin-Passwort steht am Ende im Terminal.

## Updates

Im Panel unter **Einstellungen → Updates** (Panel und Nodes per Knopfdruck) oder als root auf dem jeweiligen Server:

```bash
nexoforge-update
```

Updates kommen aus den [GitHub-Releases](https://github.com/nexorahost/nexoragamepanel/releases). Der Installer prüft die Ed25519-Signatur des Manifests gegen `scripts/release_public.pem` und die SHA-256-Prüfsummen der Pakete. Laufende Gameserver laufen während eines Updates weiter.

## Gems (Spiele-Vorlagen)

Jede Datei in `gems/` ist ein Spiel. Neue oder verbesserte Gems kommen mit dem nächsten Panel-Update zu allen Installationen. Admins übernehmen sie unter **Gems → Katalog**.

```json
{
  "slug": "palworld",
  "category": "Survival",
  "description": "Kurzbeschreibung für den Katalog",
  "icon": "builtin:…",
  "version": 3,
  "updated_at": "2026-11-29T21:23:17Z",
  "gem": { "format": "nexoforge/v1", "name": "Palworld", "…": "…" }
}
```

- Der Dateiname muss `slug` entsprechen.
- Erhöhe `version` bei jeder Änderung, sonst bieten bestehende Panels kein Update an.
- `cargo test -p nexo-panel` prüft, dass alle Gems gültig sind.
- Pterodactyl-Eggs lassen sich im Panel importieren und als Gem exportieren.

## Design und Themes

Unter **Einstellungen → Design** gibt es ein Design-Studio mit Live-Vorschau der echten Seiten (Startseite, Verwaltung, Login, Handy-Ansicht). Einstellbar sind:

- Farben, zweite Akzentfarbe für Verläufe, hell/dunkel
- Karten (Rahmen, flach, Schatten, Glas), Buttons (voll, Verlauf, sanft, Umriss, rund)
- Ecken, Schriften für Text und Überschriften, Schriftgröße
- Farbe der Menüleiste, Hintergrund des Panels (Verlauf, Raster, Punkte, eigenes Bild)
- Logos, Login-Seite, eigene Menüpunkte und eigenes CSS
- Startseite der Kunden aus Bausteinen: Banner, Text, Kacheln, Hinweise, Bilder, Videos, FAQ

Fertige Designs liegen in `themes/`. Ein Design lässt sich im Panel als Datei exportieren. Wenn du deins mit allen teilen willst, lege die Datei per Pull Request in `themes/` ab. `cargo test -p nexo-panel` prüft alle Themes.

## Entwicklung

```bash
cargo build && cargo test -p nexo-common -p nexo-panel -p nexo-node
cd web && pnpm install && pnpm dev     # Frontend mit Proxy auf 127.0.0.1:8080
```

Das Panel braucht PostgreSQL (`PANEL_DATABASE_URL`) und einen App-Schlüssel (`PANEL_APP_KEY`, 64 Hex-Zeichen). Vorlage: `.env.example`. Die `.env` wird nur in Debug-Builds aus dem Arbeitsverzeichnis gelesen.

## Release veröffentlichen

1. Version in `Cargo.toml` erhöhen.
2. Tag setzen und pushen, zum Beispiel `git tag v0.2.1 && git push origin v0.2.1`.
3. GitHub Actions baut statische Binaries (musl), signiert das Manifest, schreibt die Release-Notizen aus den Commits und aktualisiert die Webseite. Siehe `.github/workflows/release.yml`.

Einmalig nötig ist das Repository-Secret `RELEASE_SIGNING_KEY` mit dem privaten Ed25519-Schlüssel, der zu `scripts/release_public.pem` passt. Ohne diesen Schlüssel kann niemand Updates ausliefern, die bestehende Installationen annehmen. Bewahre ihn sicher auf und lade ihn nie ins Repository hoch.

Eigene Forks setzen `NEXO_RELEASES_URL=https://github.com/<konto>/<repo>/releases` (für Panel und Installer) und verwenden einen eigenen Schlüssel in `scripts/release_public.pem`.

## Sicherheit

Sicherheitslücken bitte nicht als öffentliches Issue melden. Nutze stattdessen die private Meldung unter **Security → Report a vulnerability** im Repository, siehe [SECURITY.md](SECURITY.md). Mitmachen: [CONTRIBUTING.md](CONTRIBUTING.md).
