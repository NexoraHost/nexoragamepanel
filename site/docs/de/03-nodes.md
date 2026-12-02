---
title: Nodes
slug: nodes
---
# Nodes

Ein Node ist ein Rechner, auf dem die Gameserver laufen. Jeder Kunde bekommt eigene Netze, Benutzer-Namespaces und Ressourcen-Grenzen.

## Voraussetzungen

- Debian 12+ oder Ubuntu 22.04+ mit **cgroups v2** (Standard bei aktuellen Versionen)
- root-Zugang
- Port **8443** für das Panel erreichbar (nur vom Panel aus nötig)
- Port **2022** für SFTP, falls Kunden per SFTP arbeiten
- die **Spiel-Ports** (TCP und UDP) für Spieler – Standardbereich 25565–26565, änderbar unter *Einstellungen → Server & Nodes*

## Node hinzufügen

1. Im Panel **Nodes → Node hinzufügen** öffnen.
2. Den angezeigten Befehl kopieren – er enthält einen Einmal-Link, der eine Stunde gilt.
3. Als root auf dem Gameserver ausführen:

```bash
curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- node --join https://panel.deine-firma.de/api/join/…
```

Der Node richtet sich ein, erzeugt ein Zertifikat und meldet sich selbst im Panel an. Die Verbindung zwischen Panel und Node ist per Zertifikat abgesichert (Pinning).

## Firewall

Ist `ufw` aktiv, gibt der Installer 8443 und 2022 frei. Die Spiel-Ports musst du selbst freigeben, zum Beispiel:

```bash
ufw allow 25565:26565/tcp
ufw allow 25565:26565/udp
```

## Datenbanken für Kunden

Kunden-Datenbanken (MariaDB) laufen direkt auf dem Node. Einrichten im Panel unter **Nodes → Datenbank** oder bei der Node-Installation mit `--database`.

## Spiele mit Steam-Konto

Einige Spiele lassen sich nur mit einem Steam-Konto herunterladen. Ein kostenloses Konto ohne Käufe reicht zum Beispiel für Arma 3: Unter *Einstellungen → Server & Nodes → Steam-Konto für Downloads* eintragen – am besten ein eigenes Zweitkonto ohne Steam Guard. Spiele, die gekauft sein müssen (z. B. DayZ), fragen den Kunden nach seinem eigenen Konto.

Manche neuere Spiele (z. B. Palworld, Sons of the Forest) brauchen eine CPU mit **AVX**. Prüfen mit `grep -o avx /proc/cpuinfo | head -1`.
