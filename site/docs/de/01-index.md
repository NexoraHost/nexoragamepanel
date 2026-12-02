---
title: Überblick
slug: index
---
# Dokumentation

NexoraGamePanel ist ein freies Gameserver-Panel für Hoster und Communities. Es besteht aus zwei Teilen:

- **Panel** – Weboberfläche und API für dich und deine Kunden. Läuft auf einem eigenen Server mit Domain.
- **Node** – läuft auf jedem Gameserver-Rechner und startet die Spiele mit `crun` und cgroups v2, ganz ohne Docker.

Panel und Node können auf demselben Server laufen. Für viele Kunden empfehlen sich getrennte Rechner.

## Schnellstart

1. [Panel installieren](installation.html) – ein Befehl, danach Einrichtung im Browser.
2. [Node hinzufügen](nodes.html) – Befehl aus dem Panel auf dem Gameserver ausführen.
3. Unter **Gems → Mitgelieferte Gems** Spiele übernehmen, Kunden anlegen, Server anlegen.

Du kommst von Pterodactyl oder Pelican? Lies [Umzug von Pterodactyl](pterodactyl.html) – Benutzer, Eggs, Server und Dateien lassen sich übernehmen.

## Hilfe und Mitmachen

- Fehler melden und Wünsche: [GitHub Issues](https://github.com/NexoraHost/nexoragamepanel/issues)
- Fragen und Austausch: [GitHub Discussions](https://github.com/NexoraHost/nexoragamepanel/discussions)
- Neue Spiele und Designs per Pull Request – siehe [Gems](gems.html) und [Design](design.html).
