<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="branding/logo/NexoraGamePanel-Logo-B-dark.png">
    <img src="branding/logo/NexoraGamePanel-Logo-B-light.png" alt="NexoraGamePanel" width="420">
  </picture>
</p>

<p align="center">
  <b>Das freie Gameserver-Panel für Hoster und Communities.</b><br>
  Rust + React · ohne Docker · über 70 Spiele dabei · Umstieg von Pterodactyl in einer Stunde
</p>

<p align="center">
  <a href="https://demo.nexoragamepanel.com"><b>Live-Demo</b></a> ·
  <a href="https://nexoragamepanel.com">Projektseite</a> ·
  <a href="https://nexoragamepanel.com/docs/de/index.html">Doku</a> ·
  <a href="https://nexoragamepanel.com/docs/de/pterodactyl.html">Umstieg von Pterodactyl</a> ·
  <a href="README.md">English</a>
</p>

<p align="center">
  <a href="https://github.com/nexorahost/nexoragamepanel/releases/latest"><img alt="Neueste Version" src="https://img.shields.io/github/v/release/nexorahost/nexoragamepanel?label=release"></a>
  <a href="LICENSE"><img alt="Lizenz AGPL-3.0" src="https://img.shields.io/badge/licence-AGPL--3.0-blue"></a>
  <a href="https://github.com/nexorahost/nexoragamepanel/stargazers"><img alt="GitHub-Sterne" src="https://img.shields.io/github/stars/nexorahost/nexoragamepanel?style=flat"></a>
</p>

<p align="center">
  <img src="site/img/kunde_server.webp" alt="Serverseite mit Live-Konsole und Statistik" width="900">
</p>

NexoraGamePanel ist ein komplettes Gameserver-Panel: Weboberfläche und API in Rust und React, mit eigenem Node-Daemon. Die Gameserver laufen direkt mit `crun` und cgroups v2 – ohne Docker, mit weniger Overhead und mehr Servern pro Maschine. Ein einziger Befehl installiert alles, auch PostgreSQL und SSL.

Ein Projekt von [NexoraHost](https://nexorahost.com) – dort läuft es im eigenen Hosting-Betrieb mit echten Kunden. Lizenz: [AGPL-3.0](LICENSE). Du darfst es frei nutzen, verändern und weitergeben. Wer eine veränderte Version für andere betreibt, zum Beispiel als Hoster, muss deren Quellcode ebenfalls unter der AGPL bereitstellen.

## Warum NexoraGamePanel?

- **Kein Docker.** Schlanke Container mit `crun`, jeder Kunde in eigenem Netz und Namespace.
- **Über 70 Spiele fertig dabei** – Minecraft, ARK, Rust, Palworld, Valheim, DayZ und viele mehr. Pterodactyl- und Pelican-Eggs lassen sich importieren.
- **Umstieg in einer Stunde.** Die eingebaute Umzugshilfe übernimmt Benutzer, Eggs, Server und Dateien direkt aus Pterodactyl oder Pelican. Das alte Panel bleibt unverändert.
- **Deine Marke.** Design-Studio mit Live-Vorschau: Farben, Logos, Login-Seite und eine Kunden-Startseite aus Bausteinen. Ohne Code-Änderungen.
- **Für den Hosting-Betrieb gebaut.** WHMCS-Modul, REST-API, Webhooks, Login-Links, mehrere Nodes mit automatischer Platzierung und Server-Umzug.
- **Updates per Klick.** Signierte Releases für Panel und Nodes – laufende Server bleiben online.
- **Keine Lizenzschlüssel, keine Limits** bei Nodes, Servern oder Kunden.

## Bilder

Selbst ausprobieren in der [Live-Demo](https://demo.nexoragamepanel.com), als Hoster oder als Kunde.

| Kunden-Startseite | Verwaltung |
|---|---|
| <img src="site/img/kunde_home.webp" alt="Kunden-Startseite"> | <img src="site/img/admin_overview.webp" alt="Verwaltung"> |
| **Design-Studio** | **Auf dem Handy** |
| <img src="site/img/admin_design.webp" alt="Design-Studio"> | <img src="site/img/kunde_mobile.webp" alt="Handy-Ansicht" width="260"> |

## Im Vergleich mit Pterodactyl und Pelican

Pterodactyl und Pelican sind gute Projekte mit großen Communities. NexoraGamePanel geht einen anderen Weg:

| | NexoraGamePanel | Pterodactyl | Pelican |
|---|---|---|---|
| Panel / Daemon | Rust + React / Rust | PHP (Laravel) + React / Go (Wings) | PHP (Laravel, Filament) / Go (Wings) |
| Gameserver laufen mit | `crun` direkt, **ohne Docker** | Docker | Docker |
| Installation | **ein Befehl**, Einrichtung im Browser | mehrere manuelle Schritte | mehrere manuelle Schritte |
| Spiele | über 70 Gems dabei, Eggs importierbar | Eggs (große Community-Sammlung) | Eggs (große Community-Sammlung) |
| Eigenes Design | **eingebautes Design-Studio** | Themes per Code-Änderung oder Addon | Themes und Plugins |
| Abrechnung | WHMCS-Modul dabei | Community-Module | Community-Module |
| Community | neu und wachsend | **sehr groß** | groß |
| Lizenz | AGPL-3.0 | MIT | AGPL-3.0 |

Du nutzt eins davon? Hier ist die [Umzugs-Anleitung](https://nexoragamepanel.com/docs/de/pterodactyl.html).

## Was steckt drin

| Komponente | Läuft auf | Aufgabe |
|---|---|---|
| `nexo-panel` | Panel-Server | Weboberfläche, REST-API, Benutzer, Abrechnungsanbindung (WHMCS-Modul) |
| `nexo-node` | Gameserver-Maschinen | startet Server mit crun, Netzwerk-Isolation, Backups, SFTP |
| `gems/` | im Panel eingebettet | über 70 fertige Spiele-Vorlagen (Minecraft, ARK, Rust, Palworld, Valheim …) |

- **Kundenbereich:** Konsole, Dateimanager, SFTP, Unterbenutzer, Datenbanken, Zeitpläne, Mods, Spielwechsel.
- **Backups:** zstd, lokal oder auf S3, dazu tägliche Backups der Panel-Datenbank.
- **Anbindungen:** REST-API, Webhooks, Login-Links, einbettbare Konsole und Dateimanager, WHMCS-Modul.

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
