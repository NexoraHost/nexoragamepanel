---
title: Umzug von Pterodactyl
slug: pterodactyl
---
# Umzug von Pterodactyl und Pelican

NexoraGamePanel übernimmt **Benutzer, Eggs (als Gems), Server und ihre Dateien** direkt aus einem laufenden Pterodactyl- oder Pelican-Panel. Dein altes Panel bleibt dabei unverändert. Du kannst den Umzug in Ruhe testen und beliebig oft wiederholen – schon übernommene Benutzer und Server werden übersprungen.

Diese Anleitung führt dich Schritt für Schritt vom alten zum neuen Panel. Für die meisten Hoster dauert das etwa eine Stunde plus die Zeit zum Kopieren der Spielstände.

## Was übernommen wird

| Wird übernommen | Wird nicht übernommen |
|---|---|
| Benutzer mit Name und E-Mail | Passwörter – Kunden setzen sie per E-Mail-Link neu |
| Eggs, die von Servern benutzt werden (als Gems) | Unterbenutzer |
| Server mit RAM, CPU, Speicher, Anzahl Backups und Datenbanken | Zeitpläne |
| Startvariablen der Server | Datenbanken und ihre Inhalte |
| Anzahl der Ports pro Server | alte IP-Adressen und Ports |
| gesperrte Server bleiben gesperrt | vorhandene Backups |
| alle Dateien und Welten (optional) | API-Schlüssel |

## Überblick

| Schritt | Dauer |
|---|---|
| 1. Vorbereitung: Panel, Node, E-Mail, Firewall | ca. 20 Minuten |
| 2. Schlüssel in Pterodactyl anlegen | 5 Minuten |
| 3. Probelauf mit einem Server | ca. 15 Minuten |
| 4. Alle Server übernehmen | je nach Datenmenge |
| 5. Kunden informieren | 5 Minuten |
| 6. Umschalten und altes Panel abschalten | wenn alles läuft |

## Schritt 1: Vorbereitung

1. **NexoraGamePanel [installieren](installation.html)** – am besten auf einem eigenen Server oder einer eigenen VM. Pterodactyl kann parallel weiterlaufen.
2. **Mindestens einen [Node](nodes.html) verbinden.** Du kannst neue Maschinen nehmen oder eine bestehende Pterodactyl-Maschine. Docker und Wings dürfen dort weiterlaufen, solange die Ports nicht doppelt benutzt werden. Am saubersten ist eine eigene Maschine pro Panel.
3. **Genug Platz einplanen:** Der Node braucht so viel RAM und Speicher wie die Server, die du übernimmst, plus Platz für das Archiv beim Kopieren.
4. **Ports freigeben:** Der Node vergibt Ports aus seinem Bereich (Standard 25565–26565). Gib diesen Bereich einmal in der Firewall des Nodes und beim Anbieter frei, für **TCP und UDP**.
5. **E-Mail einrichten** unter *Einstellungen → E-Mail*, damit Kunden den Link zum Passwort-Setzen bekommen. Schick dir zum Test eine Mail.
6. **Design anpassen** unter *Einstellungen → Design* – Logo, Farben, Startseite. So sehen die Kunden beim ersten Login gleich deine Marke.

## Schritt 2: Schlüssel in Pterodactyl anlegen

- **Application-API-Schlüssel** (`ptla_…`) unter *Admin → Application API*. Lesen reicht für Benutzer, Nodes, Eggs und Server.
- **Client-API-Schlüssel** (`ptlc_…`) eines Root-Admins unter *Konto → API-Zugangsdaten*. Nur nötig, wenn auch die Dateien der Server umziehen sollen.

Bei Pelican heißen die Menüpunkte ähnlich. Lösche beide Schlüssel nach dem Umzug wieder.

## Schritt 3: Probelauf mit einem Server

Nimm zuerst einen eigenen Testserver oder einen kleinen Kundenserver.

Im NexoraGamePanel unter **Verwaltung → Umzug**:

1. **Verbindung:** Adresse des alten Panels und die Schlüssel eintragen, *Prüfen* klicken.
2. **Nodes zuordnen:** Jedem alten Node einen Node im NexoraGamePanel zuweisen – oder „nicht übernehmen“.
3. **Server wählen:** nur den einen Testserver.
4. **Optionen:** Dateien mit übernehmen. E-Mails an Kunden beim Probelauf **noch nicht** verschicken.
5. **Umzug starten** – der Fortschritt wird live angezeigt.

Danach den Server im neuen Panel starten und prüfen:

- Startet er ohne Fehler in der Konsole?
- Kannst du dich mit der **neuen Adresse** aus dem Spiel verbinden?
- Sind Welt, Einstellungen und Mods da?

Klappt etwas nicht, lösche den Server im neuen Panel, passe Gem oder Node an und starte den Umzug erneut. Ein gelöschter Server wird beim nächsten Lauf wieder komplett übernommen.

## Schritt 4: Alle Server übernehmen

1. Unter **Verwaltung → Umzug** alle Server wählen (oder Node für Node).
2. **Dateien mit übernehmen** und **E-Mails an Kunden** einschalten.
3. Nutzt du **WHMCS** mit dem Pterodactyl-Modul, lass **Mit WHMCS verknüpfen** eingeschaltet (siehe unten).
4. Starten. Die übernommenen Server bleiben **gestoppt**, bis du sie startest.

Tipp: Bei großen Welten Node für Node vorgehen, zum Beispiel nachts, wenn wenige Spieler online sind.

### WHMCS

Das WHMCS-Modul von Pterodactyl speichert bei jedem Server die Nummer des WHMCS-Dienstes. Mit **Mit WHMCS verknüpfen** übernimmt der Umzug diese Nummer. So findet WHMCS die Server im neuen Panel wieder – Verlängern, Sperren, Paketwechsel und „Zum Panel“ funktionieren weiter.

1. Das mitgelieferte Modul aus `integrations/whmcs` in WHMCS hochladen und einen Server-Eintrag für das NexoraGamePanel anlegen (siehe Anleitung im Ordner).
2. Server mit **Mit WHMCS verknüpfen** übernehmen.
3. In WHMCS bei deinen Produkten unter *Moduleinstellungen* das Modul auf **NexoraGamePanel** umstellen.

Hast du schon ohne diese Option umgezogen? Starte den Umzug mit **alle Server** noch einmal – schon übernommene Server werden dann nur nachträglich verknüpft, nichts wird doppelt angelegt.

## Schritt 5: Kunden informieren

Jeder Server bekommt eine **neue Adresse** (IP und Port). Die neuen Adressen stehen im Umzugs-Protokoll und unter *Server* in der Verwaltung. Eine Vorlage für deine Ankündigung:

> **Wir ziehen auf ein neues Gameserver-Panel um.**
> Am *[Datum]* zwischen *[Uhrzeit]* und *[Uhrzeit]* ziehen alle Gameserver auf unser neues Panel um. Deine Welten und Einstellungen kommen mit.
>
> - Du bekommst eine E-Mail mit einem Link, über den du dein Passwort für das neue Panel festlegst.
> - Dein Server hat danach eine **neue Adresse**. Du findest sie nach dem Login im neuen Panel.
> - Das neue Panel erreichst du unter *[panel.deine-firma.de]*.
>
> Fragen? Melde dich einfach bei uns.

## Schritt 6: Umschalten

Damit kein Spielstand verloren geht, den du nach dem Kopieren noch geändert hast:

1. Den Server im **alten** Panel stoppen.
2. Den schon übernommenen Server im **neuen** Panel löschen.
3. Den Umzug für diesen Server noch einmal starten – jetzt mit dem neuesten Stand.
4. Den Server im neuen Panel starten.

Bei wenigen, kleinen Servern kannst du auch gleich so vorgehen: alle alten Server stoppen, dann erst übernehmen.

Wenn alle Server laufen und deine Kunden sich anmelden können, kannst du das alte Panel abschalten. Lösche vorher die API-Schlüssel aus Schritt 2.

## Gut zu wissen

- **Passwörter** lassen sich aus Pterodactyl nicht übernehmen. Kunden setzen ihr Passwort über den Link aus der E-Mail neu. Hat ein Kunde die Mail nicht bekommen, schickst du sie unter *Benutzer → Passwort-Link* erneut.
- **Schon vorhandene Konten:** Gibt es im neuen Panel schon ein Konto mit derselben E-Mail, wird dieses benutzt.
- **Eggs** werden zu Gems in der Kategorie „Pterodactyl“ und sind danach unter *Gems* änderbar. Für viele Spiele gibt es zusätzlich fertige, mitgelieferte Gems, auf die du einen Server später per Spielwechsel umstellen kannst.
- **Dateien** packt Pterodactyl zu einem Archiv, das NexoraGamePanel direkt an den Node weiterreicht. Bei großen Welten kann das dauern. Klappt das Kopieren nicht, wird der Server wieder entfernt, damit ein erneuter Lauf ihn vollständig holt.
- **Unterbenutzer, Zeitpläne und Datenbanken** legst du im neuen Panel neu an. Datenbank-Inhalte exportierst du vorher im alten Panel (z. B. mit phpMyAdmin) und importierst sie danach.
- **Bestehende Server ohne WHMCS-Verknüpfung:** Unter *Server* beim Regler-Symbol („Ressourcen ändern“) kannst du die **Externe ID** von Hand eintragen, zum Beispiel `whmcs-service-123` für den WHMCS-Dienst 123.
