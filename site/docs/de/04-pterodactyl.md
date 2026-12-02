---
title: Umzug von Pterodactyl
slug: pterodactyl
---
# Umzug von Pterodactyl und Pelican

NexoraGamePanel übernimmt **Benutzer, Eggs (als Gems), Server und ihre Dateien** direkt aus einem laufenden Pterodactyl- oder Pelican-Panel. Pterodactyl bleibt dabei unverändert. Du kannst den Umzug in Ruhe testen und beliebig oft wiederholen – schon übernommene Benutzer und Server werden übersprungen.

## Vorbereitung

1. NexoraGamePanel [installieren](installation.html) und mindestens einen [Node](nodes.html) verbinden.
2. In Pterodactyl zwei Schlüssel anlegen:
    - **Application-API-Schlüssel** (`ptla_…`) unter *Admin → Application API*. Lesen reicht für Benutzer, Nodes, Eggs und Server.
    - **Client-API-Schlüssel** (`ptlc_…`) eines Root-Admins unter *Konto → API-Zugangsdaten*. Nur nötig, wenn auch die Dateien der Server umziehen sollen.

## Ablauf

Im NexoraGamePanel unter **Verwaltung → Umzug**:

1. **Verbindung:** Adresse des Pterodactyl-Panels und die Schlüssel eintragen, *Prüfen* klicken.
2. **Nodes zuordnen:** Jedem Pterodactyl-Node einen Node im NexoraGamePanel zuweisen – oder „nicht übernehmen“.
3. **Server wählen:** alle oder einzelne, filterbar nach Node, Spiel oder Besitzer.
4. **Optionen:** Dateien mit übernehmen, Kunden per E-Mail einen Link zum Festlegen des Passworts schicken.
5. **Umzug starten** – der Fortschritt wird live angezeigt.

## Gut zu wissen

- **Passwörter** lassen sich aus Pterodactyl nicht übernehmen. Kunden setzen ihr Passwort über den Link aus der E-Mail neu (E-Mail-Versand vorher unter *Einstellungen → E-Mail* einrichten).
- **Neue Adressen:** Server bekommen Ports aus dem Bereich deiner Nodes. Teile deinen Kunden die neuen Adressen mit.
- **Server bleiben gestoppt**, bis du sie startest. So kannst du in Ruhe prüfen und das alte Panel erst danach abschalten.
- **Eggs** werden zu Gems und sind danach unter *Gems* änderbar. Für viele Spiele gibt es zusätzlich fertige, mitgelieferte Gems.
- **Dateien** packt Pterodactyl zu einem Archiv, das NexoraGamePanel direkt an den Node weiterreicht. Bei großen Welten kann das dauern.
