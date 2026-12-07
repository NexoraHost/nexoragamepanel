# Öffentliche Demo einrichten

Die Demo ist ein ganz normales NexoraGamePanel mit eingeschaltetem **Demo-Modus**. Besucher
melden sich auf der Anmeldeseite mit einem Klick als **Hoster** oder als **Kunde** an. Sie
können sich alles ansehen, aber nichts ändern.

## Was der Demo-Modus macht

- **Anmeldung ohne Passwort:** Zwei Knöpfe auf der Anmeldeseite führen in die festen
  Demo-Konten (Standard: `demo-admin` und `demo-kunde`).
- **Schreibschutz für alle:** Jede Änderung wird abgelehnt, auch für den eigenen Admin. Erlaubt
  sind nur Anmelden, Abmelden und Start, Stopp oder Neustart von Servern.
- **Zusätzlich gesperrt:**
  - Konsolenbefehle (die Ausgaben bleiben sichtbar)
  - SFTP
  - Downloads von Backups und der Panel-Datenbanksicherung
  - der Datenexport
  - Datenbank-Passwörter (werden nur als `••••••••` angezeigt)
- **Datenschutz:** Von Besuchern werden keine IP-Adressen und keine Browser-Kennungen
  gespeichert. Das Protokoll und die Sitzungen werden nach einem Tag gelöscht.
- **Selbstheilung:** Alle 10 Minuten startet das Panel gestoppte, installierte Server wieder.
  Hat ein Besucher einen Server gestoppt, läuft er spätestens nach 10 Minuten wieder.
- **Hinweisband** oben im Panel, optional mit Link zur Buchung.

## Was du brauchst

- Einen kleinen eigenen VPS (Debian 12 oder Ubuntu 22.04+).
  4 GB RAM, 2 Kerne und 40 GB Platte reichen für Panel, Node und 2–3 kleine Spielserver.
- Eine Subdomain, z. B. `demo.example.com`, deren A-Eintrag auf den VPS zeigt.

## Einrichten

1. **Panel und Node auf einem Server installieren:**

   ```bash
   curl -fsSL https://github.com/nexorahost/nexoragamepanel/releases/latest/download/install.sh | bash -s -- panel --domain demo.example.com --email <deine E-Mail> --node
   ```

2. **Demo vorbereiten, solange der Demo-Modus noch aus ist.** Im Panel:
   - Zwei Benutzer anlegen: `demo-admin` (mit Admin-Rechten) und `demo-kunde` (ohne). Die
     Passwörter sind egal und werden nie gebraucht.
   - Gems aus „Mitgelieferte Gems“ übernehmen, z. B. Paper, Vanilla, Fabric, Velocity, Valheim
     und Palworld.
   - 2–3 Server für `demo-kunde` anlegen und installieren. Kleine Minecraft-Server (Paper,
     2 GB RAM) eignen sich am besten, weil sie schnell starten und eine lebendige Konsole
     zeigen. Optional einen Server für einen weiteren Beispielkunden anlegen, damit die
     Admin-Liste nicht leer ist.
   - Design nach Wunsch einstellen (Name, Farben, Logo), dazu optional einen Zeitplan und ein
     Backup, damit diese Bereiche etwas zeigen.
   - Alle Server einmal starten und prüfen, dass sie laufen.
     **Nur Server anlegen, die auch starten können**, denn die Selbstheilung startet jeden
     installierten Server.

3. **Demo-Modus einschalten.** In `/etc/nexoforge/panel.env` ergänzen:

   ```
   PANEL_DEMO=true
   # optional: Link im Hinweisband (nur https://)
   PANEL_DEMO_LINK=https://<deine Produktseite>/#pakete
   # optional, falls die Demo-Konten anders heißen
   # PANEL_DEMO_ADMIN=demo-admin
   # PANEL_DEMO_CUSTOMER=demo-kunde
   ```

   Danach das Panel neu starten:

   ```bash
   systemctl restart nexoforge-panel
   ```

   Im Demo-Modus zeigt das Panel statt der echten IP-Adressen Beispieladressen (203.0.113.x).

4. **Node als Attrappe laufen lassen (empfohlen).** In `/etc/nexoforge/node.env` ergänzen:

   ```
   NODE_DEMO=true
   ```

   Danach `systemctl restart nexoforge-node`. Die Server starten dann kein Spiel mehr: Die
   Konsole zeigt die letzte echte Ausgabe (IP-Adressen unkenntlich), Start und Stopp
   funktionieren, aber es ist kein Port offen und niemand kann sich verbinden. Die Server
   also vorher einmal echt laufen lassen (Schritt 2), damit die Konsole etwas zeigt.

5. **Testen:** `https://demo.example.com` öffnen. Auf der Anmeldeseite stehen die Knöpfe
   „Als Hoster“ und „Als Kunde“.

## Später etwas ändern

Im Demo-Modus kann auch dein eigener Admin nichts ändern. Für Änderungen:

1. In `/etc/nexoforge/panel.env` die Zeile `PANEL_DEMO=true` auskommentieren (`#` davor).
2. Panel neu starten, Änderungen machen.
3. Zeile wieder aktivieren und das Panel erneut neu starten.

Das gilt auch für **Updates**: Der Update-Knopf im Panel ist im Demo-Modus ebenfalls gesperrt.
Also Demo-Modus kurz ausschalten, Update einspielen, Demo-Modus wieder einschalten.
