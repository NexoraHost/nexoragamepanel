---
title: Installation
slug: installation
---
# Installation

## Voraussetzungen

- Server mit **Debian 12** oder neuer bzw. **Ubuntu 22.04** oder neuer, 64 Bit (x86_64)
- root-Zugang
- eine **Domain** oder Subdomain (z. B. `panel.deine-firma.de`), deren A-Eintrag auf die IP des Servers zeigt
- offene Ports **80** und **443** (für das SSL-Zertifikat und das Panel)

Für das Panel allein reichen 1 CPU-Kern und 1 GB RAM. Auf Nodes richtet sich der Bedarf nach den Spielen.

## Panel installieren

Als root ausführen:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash
```

Der Installer richtet PostgreSQL, das Panel, den Webserver Caddy und den Update-Dienst ein. Am Ende zeigt er eine Adresse und einen **Einrichtungscode**. Im Browser:

1. Einrichtungscode eingeben
2. Domain eintragen – das Panel prüft, ob sie auf den Server zeigt
3. Administrator anlegen (Zwei-Faktor-Anmeldung wird direkt danach verlangt)

Danach holt sich das Panel automatisch ein Let's-Encrypt-Zertifikat und ist unter `https://deine-domain` erreichbar.

Code verloren? Als root `nexoforge-setup-code` ausführen.

## Ohne Browser einrichten

Domain und E-Mail direkt mitgeben. Das Admin-Passwort steht am Ende im Terminal:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- panel --domain panel.deine-firma.de --email admin@deine-firma.de
```

Mit `--node` am Ende wird zusätzlich ein Node auf demselben Server eingerichtet und verbunden.

## Was wo liegt

| Pfad | Inhalt |
|---|---|
| `/etc/nexoforge/panel.env` | Einstellungen des Panels (Datenbank, App-Schlüssel) |
| `/var/lib/nexoforge-panel` | Zustand des Panels, Datenbank-Sicherungen |
| `/usr/local/lib/nexoforge` | installierte Versionen von Panel und Node |
| `/etc/caddy/nexoforge.caddy` | Webserver-Konfiguration (wird vom Panel verwaltet) |

Dienste: `nexoforge-panel`, `nexoforge-node`, `caddy`. Protokolle: `journalctl -u nexoforge-panel`.
