# Datenschutz mit NexoraGamePanel (DSGVO)

Diese Hinweise helfen dir als Hoster, das Panel datenschutzkonform zu betreiben und deine
Datenschutzerklärung zu ergänzen. Sie ersetzen keine Rechtsberatung.

## Rollen

- **Du (der Hoster)** bist Verantwortlicher im Sinne der DSGVO für die Daten deiner Kunden.
- **Das Panel läuft auf deinen Servern.** Kundendaten verlassen deine Infrastruktur nur an die
  Dienste, die du selbst einrichtest (siehe „Empfänger“).
- **Update-Prüfung:** Das Panel fragt neue Versionen bei den GitHub-Releases des Projekts ab
  (github.com/nexorahost/nexoragamepanel). Dabei werden **keine Kunden-, Benutzer- oder
  Serverdaten** übertragen.

## Welche Daten das Panel speichert

| Daten | Zweck | Aufbewahrung |
|---|---|---|
| Benutzername, E-Mail-Adresse, Passwort (nur als Argon2id-Hash), Kundennummer aus deinem Shop | Konto, Anmeldung, Zuordnung zum Vertrag | bis zur Löschung des Kontos |
| Zwei-Faktor-Geheimnis (verschlüsselt), Wiederherstellungscodes (gehasht) | Anmeldeschutz | bis zum Abschalten der 2FA |
| Sitzungen: IP-Adresse, Browserkennung, Zeitpunkte | angemeldet bleiben, „Angemeldete Geräte“ | 14 Tage |
| Aktivitätsprotokoll (wer hat wann was am Server getan) | Nachvollziehbarkeit, Missbrauchsabwehr, Support | einstellbar, Standard **180 Tage**; IP-Adressen darin nur **30 Tage** (einstellbar unter „E-Mail & Sicherheit → Datenschutz“) |
| Server: Name, Einstellungen, Dateien, Backups, Datenbanken (auch deren Sicherungen in den Backups) | Vertragserfüllung (Gameserver-Hosting) | bis zur Löschung des Servers, danach noch die Papierkorb-Frist (Standard 14 Tage, einstellbar, 0 = sofort) – auch im externen Backup-Speicher |
| Benachrichtigungs-Einstellungen, Discord-Webhook (verschlüsselt) | Benachrichtigungen | bis zur Änderung/Löschung |
| Ressourcen-Messwerte (RAM, CPU, Platte) | Statistik, Upgrade-Hinweis | 8 Tage (Server), 14 Tage (Nodes) |
| Geteilte Konsolen-Logs (IP- und E-Mail-Adressen werden vorher entfernt) | Support | 7 Tage |
| Einmal-Links (Passwort setzen, Einladung, Login-Link) | Anmeldung | bis zum Ablauf |
| Webhook-Zustellungen an deine Webseite | Shop-Anbindung | 30 bzw. 90 Tage |
| Sicherung der Panel-Datenbank | Wiederherstellung nach Ausfällen | lokal 7 Stück, extern 14 Stück (einstellbar); extern **verschlüsselt** |

Gelöschte Konten können bis zum Ablauf der Datenbank-Sicherungen noch in diesen Sicherungen
enthalten sein. Beim Wiederherstellen einer alten Sicherung solltest du zwischenzeitlich gelöschte
Konten erneut löschen.

## Rechte der Betroffenen

- **Auskunft und Datenübertragbarkeit (Art. 15, 20):** Jeder Benutzer lädt unter **„Mein Konto →
  Meine Daten“** alle zu ihm gespeicherten Daten als JSON-Datei herunter. Serverdateien gibt es per
  SFTP oder als Backup.
- **Löschung (Art. 17):**
  - Benutzer ohne eigene Server löschen ihr Konto selbst („Mein Konto → Konto löschen“).
  - Kunden mit Servern löschst du unter **„Benutzer“** – auf Wunsch samt aller Server, Backups
    (auch im externen Speicher) und Datenbanken. Das Löschen eines Kontos ist immer sofort
    endgültig, auch für Server, die im Papierkorb liegen.
  - In beiden Fällen werden IP-Adressen, Namen und E-Mail-Adressen aus dem Aktivitätsprotokoll
    entfernt.
- **Berichtigung (Art. 16):** E-Mail-Adresse und Passwort ändert jeder selbst unter „Mein Konto“; die
  alte E-Mail-Adresse wird über die Änderung informiert.

## Cookies und lokale Speicherung

Das Panel setzt **ein einziges, technisch notwendiges Cookie** (`nexo_session`, HttpOnly, Secure,
SameSite=Lax) für die Anmeldung. Es gibt kein Tracking, keine Analyse und keine Werbung. Im Browser
(localStorage) werden nur gespeichert: Sprache, helles/dunkles Design und der Befehlsverlauf der
Konsole. **Ein Cookie-Banner ist dafür nicht nötig** (§ 25 Abs. 2 TDDDG).

## Keine Inhalte von Dritten

Die Weboberfläche lädt **keine** Schriften, Skripte oder Bilder von fremden Servern; eine strenge
Content-Security-Policy erzwingt das. Symbole von Plugins und Mods holt das Panel selbst ab, sodass
Modrinth, Hangar und CurseForge die IP-Adressen deiner Besucher nicht sehen. Ausnahme: Was du selbst
unter „Design → Eigenes CSS“ einträgst, wird ebenfalls blockiert, wenn es fremde Server anspricht –
binde Schriften deshalb lokal ein.

## Empfänger (nur wenn du sie nutzt)

| Dienst | Was übermittelt wird | Hinweis |
|---|---|---|
| Dein E-Mail-Server (SMTP) | E-Mail-Adresse, Benachrichtigungstexte | ggf. Vertrag zur Auftragsverarbeitung (AVV) mit dem Anbieter |
| Dein externer Backup-Speicher (S3) | Server-Backups und Panel-Sicherung, beides **verschlüsselt** – der Anbieter kann die Inhalte nicht lesen | AVV mit dem Speicheranbieter, Standort EU wählen |
| Discord (vom Benutzer selbst eingetragen) | Servername und Ereignis | Anbieter in den USA; der Benutzer entscheidet selbst |
| Mojang/Microsoft (`api.mojang.com`) | Minecraft-Spielername beim Bearbeiten von Whitelist/OPs/Banns | nötig, um die UUID des Spielers zu ermitteln; Anbieter in den USA |
| Modrinth, Hangar, CurseForge | Suchbegriffe, Spielversion (vom Panel aus, ohne Personenbezug) | – |
| Let's Encrypt | Domain und Admin-E-Mail für das TLS-Zertifikat | – |
| Deine Webseite (Webhooks, Login-Links) | Benutzer-ID, Benutzername, Kunden-/Bestellnummer | deine eigene Infrastruktur |

## Technische und organisatorische Maßnahmen (TOM)

- **Verschlüsselung der Übertragung:** HTTPS mit HSTS. Panel und Nodes sprechen über TLS mit
  Zertifikats-Pinning. SFTP statt FTP.
- **Verschlüsselung der Backups im externen Speicher:** Server-Backups werden auf dem Node mit
  XChaCha20-Poly1305 verschlüsselt, bevor sie hochgeladen werden (eigener Schlüssel je Backup,
  abgeleitet aus `PANEL_APP_KEY`). Veränderte oder abgeschnittene Backups werden beim
  Wiederherstellen erkannt und abgelehnt.
- **Festplattenverschlüsselung (empfohlen):** Serverdateien und Datenbank liegen auf Panel-Server
  und Nodes unverschlüsselt, weil die Gameserver sie im Klartext lesen müssen. Gegen Diebstahl oder
  Weitergabe von Festplatten bzw. Snapshots hilft Festplattenverschlüsselung (LUKS) beim
  Einrichten der Server.
- **Verschlüsselung gespeicherter Geheimnisse:** XChaCha20-Poly1305 mit `PANEL_APP_KEY` für
  2FA-Geheimnisse, SMTP-, S3- und Datenbank-Passwörter, Webhook-Geheimnisse und Discord-URLs.
  Tokens werden nur als SHA-256-Hash gespeichert, Passwörter mit Argon2id.
- **Zugriffskontrolle:**
  - Jeder Kunde sieht nur eigene oder geteilte Server.
  - Unterbenutzer bekommen einzeln vergebene Rechte.
  - Zwei-Faktor-Anmeldung, für Administratoren vorschreibbar.
  - Schutz gegen zu viele Fehlversuche bei Anmeldung, 2FA, SFTP und Passwort vergessen.
- **Trennung:** Jeder Gameserver läuft isoliert (eigener Benutzer, eigene Namespaces, AppArmor,
  Ressourcenlimits); Dateizugriff ist auf das eigene Verzeichnis beschränkt.
- **API-Schlüssel** für deinen Shop dürfen nichts an Zugangsdaten, Sicherungen, Updates oder
  Sicherheitseinstellungen ändern. Login-Links gibt es nie für Administratoren.
- **Protokollierung:** Aktivitätsprotokoll mit automatischer Löschfrist. Geteilte Logs werden
  geschwärzt, Einmal-Tokens nicht ins Server-Log geschrieben.
- **Verfügbarkeit:** tägliche Datenbank-Sicherung (extern verschlüsselt), Server-Backups,
  Gesundheitsübersicht mit Warnungen, Benachrichtigung bei Ausfällen.
- **Sicherheitsrelevante Änderungen:**
  - Beim Ändern von Passwort oder Zwei-Faktor-Anmeldung werden andere Sitzungen beendet.
  - E-Mail-Änderungen werden der alten Adresse gemeldet.
  - Benutzer sehen ihre angemeldeten Geräte und können sie abmelden.

## Textbaustein für deine Datenschutzerklärung

> **Kundenpanel.** Für die Verwaltung deiner Gameserver nutzen wir ein selbst betriebenes Panel. Wir
> verarbeiten dabei deine Kontodaten (Benutzername, E-Mail-Adresse), Anmeldedaten (IP-Adresse,
> Browserkennung, 14 Tage), ein Protokoll deiner Aktionen an deinen Servern (180 Tage, IP-Adressen
> darin 30 Tage) sowie die Inhalte deiner Server. Rechtsgrundlage ist die Erfüllung unseres Vertrags
> mit dir (Art. 6 Abs. 1 lit. b DSGVO) und unser berechtigtes Interesse an der Sicherheit unserer
> Systeme (Art. 6 Abs. 1 lit. f DSGVO). Das Panel setzt nur ein technisch notwendiges Cookie für die
> Anmeldung. Unter „Mein Konto → Meine Daten“ kannst du alle gespeicherten Daten herunterladen und
> dein Konto löschen. Wenn du Minecraft-Spieler über das Panel auf die Whitelist setzt, wird der
> Spielername an Mojang (Microsoft, USA) übermittelt, um die Spieler-ID zu ermitteln.

Passe Fristen und Empfänger an deine Einstellungen an (z. B. Name deines Backup-Speichers und
E-Mail-Anbieters).
