# NexoraGamePanel API

Mit der API verbindest du das Panel mit deiner Webseite oder deinem Shop. Sie nutzt **dieselben
Endpunkte und Prüfungen wie die Weboberfläche** – alles, was ein Admin im Panel kann, kann deine
Webseite per API.

Enthalten sind die Verwaltungs-API (Kunden, Server, Nodes, Gems), Login-Links, Webhooks und die
Steuerung einzelner Server im Namen der Kunden (Power, Konsole, Dateien, Variablen, SFTP). Den
Kunden-Login im Panel kannst du abschalten, wenn deine Kunden nur über deine Webseite arbeiten.

## Anmeldung

API-Schlüssel erstellst du im Panel unter **Verwaltung → API & Webseite**.

```http
Authorization: Bearer nxf_…
Content-Type: application/json
```

- Basis-URL: die Adresse deines Panels, z. B. `https://panel.deine-firma.de`
- Schlüssel können auf IPs beschränkt und „nur lesen“ sein.
- Limit: 1200 Anfragen pro Minute und Schlüssel.
- Schlüssel nie im Browser verwenden – nur serverseitig (PHP, Node, …).
- Aus Sicherheitsgründen nur in der Weboberfläche (nicht per Schlüssel): API-Schlüssel,
  Webhooks, Einstellungen, E-Mail, Sicherheit/2FA, Backup-Speicher, Updates, Import von Pterodactyl/Pelican,
  Datenbank-Server, Server-Umzug auf einen bestimmten Node (`node_id`; Umzug per `cpu_class` ist erlaubt)
  sowie neue Nodes hinzufügen (Beitritts-Link oder `POST /api/admin/nodes`). Administratoren lassen
  sich per Schlüssel weder anlegen noch ändern.

### Fehler

Fehler kommen immer als JSON: `{ "error": "Beschreibung" }`

| Status | Bedeutung |
|---|---|
| 400 | Eingabe ungültig (Text erklärt, was) |
| 401 | Schlüssel fehlt oder ist ungültig |
| 403 | Nicht erlaubt (IP, nur-lesen) |
| 404 | Nicht gefunden |
| 409 | Konflikt (z. B. keine freien Ports) |
| 429 | Zu viele Anfragen |

## Kunden

| Methode | Pfad | Beschreibung |
|---|---|---|
| GET | `/api/admin/users?external_id=K-1001` | Kunden auflisten (optional nach Kundennummer filtern) |
| POST | `/api/admin/users` | Kunde anlegen |
| GET | `/api/admin/users/{id}` | Kunde abrufen |
| PATCH | `/api/admin/users/{id}` | `disabled`, `password` ändern |
| DELETE | `/api/admin/users/{id}` | Kunde löschen (nur ohne Server) |
| POST | `/api/admin/users/{id}/login-link` | Login-Link ohne Passwort |

```json
POST /api/admin/users
{ "username": "max123", "email": "max@example.com", "external_id": "K-1001" }
→ 201 { "id": "01a1…" }
```

`password` ist optional. Ohne Passwort meldet sich der Kunde über Login-Links an.

### Login-Link („Zum Panel“-Button)

```json
POST /api/admin/users/{id}/login-link
{ "redirect_to": "/server/2f3c…" }
→ { "url": "https://panel…/api/auth/sso/…", "expires_in": 60 }
```

Leite den Kunden direkt auf `url` weiter. Der Link gilt **einmal und 60 Sekunden**.
`redirect_to` (optional) muss ein Pfad im Panel sein.

## Server

| Methode | Pfad | Beschreibung |
|---|---|---|
| GET | `/api/admin/servers?external_id=B-5501&owner_id=…` | Server auflisten |
| POST | `/api/admin/servers` | Server anlegen (Node und Ports werden automatisch gewählt) |
| GET | `/api/servers/{id}` | Status, Adressen, Auslastung, Variablen |
| PATCH | `/api/admin/servers/{id}` | Up-/Downgrade: `{ "memory_mb", "cpu_percent", "disk_mb", "name", "description", "image", "cpu_class" }` – Ressourcen **wirken sofort, ohne Neustart**; `image` (aus dem Gem) beim nächsten Start; andere `cpu_class` → Umzug mit dem neuen Paket (siehe unten) |
| POST | `/api/admin/servers/{id}/suspend` | `{ "suspended": true }` sperren (stoppt sofort) / `false` entsperren |
| DELETE | `/api/admin/servers/{id}` | Server löschen: kommt in den **Papierkorb** (Frist einstellbar, Standard 14 Tage) und bleibt samt Dateien, Backups, Datenbanken und Ports wiederherstellbar. `?purge=true` löscht sofort endgültig |

**Server aufteilen:** Mit `"split_limit": 2` (bei `POST` und `PATCH`) darf der Kunde sein Paket selbst auf bis zu
zwei weitere Server verteilen. Bei einem aufgeteilten Server gelten die Werte von `PATCH /api/admin/servers/{id}`
als **Gesamtpaket** (Hauptserver + Unterserver, wie gebucht) – der Hauptserver bekommt, was die Unterserver nicht
nutzen. Kleiner als die Summe der Unterserver → `409`. Unterserver selbst ändert man über den Hauptserver.
Sperren, Löschen (Papierkorb) und Wiederherstellen gelten für die Unterserver mit. In der Liste haben Unterserver
`parent_id`, Hauptserver `split_limit` und `package` (Summe).

```json
POST /api/admin/servers
{
  "name": "Survival",
  "owner_external_id": "K-1001",
  "external_id": "B-5501",
  "template_id": "01a1…",
  "memory_mb": 4096,
  "cpu_percent": 200,
  "disk_mb": 20480,
  "additional_ports": 1,
  "cpu_class": "performance",
  "backup_limit": 3,
  "database_limit": 1,
  "env": { "MINECRAFT_VERSION": "latest" }
}
→ 201 { "id": "2f3c…", "node_id": "…", "address": "0.0.0.0:25565", "cpu_class": "performance" }
```

Statt `owner_external_id` geht auch `owner_id`. Optional: `node_id`, `image`, `description`, `cpu_class`,
`backup_limit` (Anzahl Backups im Paket, Standard 3), `backup_size_mb` (Speicher aller Backups zusammen,
0 = unbegrenzt) und `database_limit` (Datenbanken, Standard 1).
Gems (Spiel-Vorlagen) und ihre Variablen: `GET /api/admin/templates`. Nodes: `GET /api/admin/nodes`.

**Gems** beschreiben ein Spiel (Format `nexoforge/v1`, Dateien `*.gem.json`). Der API-Pfad heißt aus
Kompatibilitätsgründen weiter `/templates`:

| Methode | Pfad | Zweck |
|---|---|---|
| GET | `/api/admin/templates` | Alle Gems – `source`: `gem` (Gem-Datei) oder `egg` (aus einem Egg umgewandelt), `source_format` z. B. `PTDL_v2` |
| POST | `/api/admin/templates/preview` | `{ "data": { … } }` – Vorschau ohne Speichern: Name, Herkunft, Images, Variablen, Startbefehl und `warnings` (was nach dem Import nicht automatisch funktioniert) |
| POST | `/api/admin/templates` | `{ "category": "Minecraft", "data": { … } }` – Gem-Datei oder Pterodactyl-/Pelican-Egg importieren (wird umgewandelt; gespeichert nur in diesem Panel) |
| GET | `/api/admin/templates/{id}` | `{ data, category, servers }` – Gem zum Bearbeiten/Exportieren |
| PUT | `/api/admin/templates/{id}` | `{ "category", "data" }` – Gem speichern; wird an alle Server weitergegeben, die es nutzen (gilt ab dem nächsten Start). Antwort: `servers_updated`, `servers_failed` |
| DELETE | `/api/admin/templates/{id}` | Gem löschen (bestehende Server laufen weiter) |

Gems werden geprüft (Images, Variablennamen, keine reservierten Variablen wie `LD_PRELOAD`, Dateipfade nur im
Serverordner, Shell bash/ash/sh …); bei Fehlern kommt `400` mit einer verständlichen Meldung.
Aufbau und Beispiele: [Gems selbst bauen](GEMS.md).

**CPU-Klassen** (z. B. Pakete „Standard“, „Performance“, „High-End“ im Shop): `cpu_class` =
`standard` | `performance` | `highend`. Der Server landet auf einem Node dieser Klasse; ist keiner
frei, kommt `409` (oder – falls im Panel eingestellt – ein Node einer stärkeren Klasse). Ohne
`cpu_class` wählt das Panel die schwächste Klasse mit freiem Platz. Die Klasse eines Nodes ergibt
sich automatisch aus seinem Prozessortakt (Grenzen im Panel einstellbar) oder wird fest gesetzt:
`PATCH /api/admin/nodes/{id}` mit `{ "cpu_class": "highend" }` bzw. `"auto"`. `GET /api/admin/nodes`
liefert je Node `cpu: { model, mhz, class, fixed }`. Sind CPU-Klassen im Panel ausgeschaltet, wird
`cpu_class` ignoriert.

**Verteilung und Überbuchung:** Ohne `node_id` verteilt das Panel neue Server nach der im Panel
gewählten Methode – „nacheinander auffüllen“ (vollster Node, der noch passt) oder „ausgleichend“
(prozentual leerster Node). Je Node darf mehr RAM vergeben werden, als physisch vorhanden ist:
`PATCH /api/admin/nodes/{id}` mit `{ "overbook_percent": 130 }` (100 = keine Überbuchung, Maximum
im Panel einstellbar). `GET /api/admin/nodes` liefert je Node `overbook: { percent, capacity_mb,
recommendation: { level, percent, text } }` – `level` ist `raise`, `lower`, `ok` oder `wait`
(noch zu wenig Messwerte). Upgrades (`PATCH /api/admin/servers/{id}`) dürfen bis zur Kapazität
inklusive Überbuchung gehen.

**Up- und Downgrade** (z. B. nach Paketwechsel im Shop):

```json
PATCH /api/admin/servers/{id}
{ "memory_mb": 8192, "cpu_percent": 400, "disk_mb": 40960, "backup_limit": 5, "database_limit": 2 }
→ 200 { "id": "…", "limits": { "memory_mb": 8192, "cpu_percent": 400, "disk_mb": 40960, "backups": 5, "databases": 2 } }
```

Nur die mitgeschickten Werte ändern sich. Läuft der Server, gelten RAM, CPU und Plattenplatz sofort –
ohne Neustart. Mehr RAM als auf dem Node frei ist → `409`. Wird der RAM unter den aktuellen Verbrauch
gesenkt, kann das Spiel abstürzen.

**Wechsel der CPU-Klasse** (empfohlen für Shops): `cpu_class` einfach mit dem Paket schicken.

```json
PATCH /api/admin/servers/{id}
{ "memory_mb": 8192, "cpu_percent": 400, "disk_mb": 40960, "cpu_class": "highend" }
→ 200 { "id": "…", "cpu_class": "highend", "limits": { … },
        "transfer": { "from": "node-1", "to": "node-7", "state": "running", "status_url": "/api/admin/servers/{id}/transfer" } }
```

Gehört der Node schon zur Klasse (oder ist es die gebuchte Klasse), gibt es kein `transfer` – das Paket gilt sofort.
Sonst zieht der Server auf einen Node der Klasse um; RAM, CPU, Platte und Klasse gelten ab dem Umschalten, schlägt
der Umzug fehl, bleibt alles beim Alten. Fortschritt per `GET /api/admin/servers/{id}/transfer`, die Adresse ändert
sich (Webhook `server.transferred`). Kein passender Node → `409` mit Grund. Aufgeteilte Server (Unterserver) können
nicht in eine andere Klasse wechseln. Alternativ geht `POST /api/admin/servers/{id}/transfer` mit `{ "cpu_class" }`
– dann ohne Paketänderung.

**Plattenplatz (`disk_mb`, 0 = unbegrenzt):** Kann das Dateisystem des Nodes Projekt-Quotas (XFS oder ext4
mit `prjquota`), begrenzt der Kernel hart. Sonst misst der Node die Belegung jede Minute: Über dem Limit
wird Schreiben über Dateimanager/SFTP abgelehnt, der Server gestoppt und erst wieder gestartet, wenn Platz
frei ist. Belegung: `GET /api/servers/{id}` → `disk: { used_bytes, limit_bytes }`.

**IPv6:** Pro Node im Panel unter *Nodes* schaltbar. Wenn an, sind Gameserver zusätzlich unter
`[<IPv6 des Nodes>]:<Port>` erreichbar (`node_ipv6` in `GET /api/servers/{id}`).

## Backups, Zeitpläne, Datenbanken, Unterbenutzer

Alle Endpunkte gelten für den Besitzer, Admins und API-Schlüssel – sowie für Unterbenutzer mit dem
passenden Recht (sonst `403`).

**Backups** (Recht `backups`) – laufen im Hintergrund, der Server darf weiterlaufen:

| Methode | Pfad | Zweck |
|---|---|---|
| GET | `/api/servers/{id}/backups` | `{ limit, backups: [{ id, name, state, size_bytes, automatic, locked, databases: [{ label, database, engine, state, size_bytes, error }], … }], db_restore }` – `state`: `running`, `ok`, `failed`; `db_restore`: laufende bzw. gerade beendete Datenbank-Wiederherstellung |
| POST | `/api/servers/{id}/backups` | `{ "name": "…", "ignore": ["logs", "*.log"] }` → `202 { id }`; Limit voll → `409` |
| PATCH | `/api/servers/{id}/backups/{bid}` | `{ "name": "…", "locked": true }` – gesperrte werden nie automatisch gelöscht |
| DELETE | `/api/servers/{id}/backups/{bid}` | löschen (nicht bei gesperrten) |
| GET | `/api/servers/{id}/backups/{bid}/download` | `.tar.gz` herunterladen |
| GET | `/api/servers/{id}/backups/{bid}/contents` | Einträge der obersten Ebene (`[{ name, dir }]`) |
| POST | `/api/servers/{id}/backups/{bid}/restore` | `{ "paths": [] }` = alles (Dateien **und** Datenbanken), `{ "paths": ["world"] }` = nur Auswahl; `"databases": true/false` steuert die Datenbanken, `"files": false` stellt nur die Datenbanken wieder her. Server muss gestoppt sein; während der Datenbank-Wiederherstellung lässt er sich nicht starten |

Vor **Neuinstallation** und **Versionswechsel** wird automatisch gesichert (wenn das Paket Backups
enthält). Automatische Backups (auch aus Zeitplänen) ersetzen bei vollem Limit das älteste ungesperrte.

**Zeitpläne** (Recht `schedules`; Befehle/Start-Stopp/Backups darin brauchen zusätzlich `console`,
`power` bzw. `backups`):

```json
POST /api/servers/{id}/schedules
{
  "name": "Täglicher Neustart", "cron": "0 4 * * *", "enabled": true, "only_online": true,
  "tasks": [
    { "action": "command", "payload": "say Neustart in 5 Minuten!", "delay_secs": 0 },
    { "action": "power", "payload": "restart", "delay_secs": 300 }
  ]
}
```

`cron`: Minute Stunde Tag Monat Wochentag (Zeitzone des Panel-Servers). `action`: `command`, `power`
(`start`/`stop`/`restart`/`kill`) oder `backup`. Weitere: `GET`/`PUT`/`DELETE /api/servers/{id}/schedules[/{sid}]`,
`POST /api/servers/{id}/schedules/{sid}/run` (sofort), `POST /api/schedules/preview` `{ "cron": "…" }` → nächste Zeiten.

**Datenbanken** (Recht `databases`): Der Hoster hinterlegt Datenbank-Server unter *Datenbanken*
(`/api/admin/database-hosts`: MySQL/MariaDB, PostgreSQL, MongoDB). Jede Kunden-Datenbank bekommt
einen eigenen Benutzer, der nur diese Datenbank sieht.

| Methode | Pfad | Zweck |
|---|---|---|
| GET | `/api/servers/{id}/databases` | `{ limit, engines, databases: [{ label, engine, host, port, database, username, password, url, jdbc }] }` |
| POST | `/api/servers/{id}/databases` | `{ "label": "luckperms", "engine": "mysql" }` – `engine`: `mysql`, `postgres`, `mongodb` |
| POST | `/api/servers/{id}/databases/{dbid}/password` | neues Passwort |
| DELETE | `/api/servers/{id}/databases/{dbid}` | Datenbank mit allen Daten löschen |

Beim Löschen eines Servers werden seine Datenbanken mit entfernt.

**Unterbenutzer** (nur Besitzer): Einladung per Link – niemand kann so herausfinden, welche
E-Mail-Adressen ein Konto haben. Wer noch kein Konto hat, legt über den Link eines an.

| Methode | Pfad | Zweck |
|---|---|---|
| POST | `/api/servers/{id}/invites` | `{ "permissions": ["console", "power", "files"] }` → `{ url, expires_at }` (7 Tage, einmal nutzbar) |
| GET | `/api/servers/{id}/users` | Unterbenutzer und offene Einladungen |
| PUT | `/api/servers/{id}/users/{uid}` | `{ "permissions": […] }` |
| DELETE | `/api/servers/{id}/users/{uid}` | entfernen (Unterbenutzer dürfen sich selbst entfernen) |

Rechte: `console`, `power`, `files` (inkl. SFTP mit eigenem Passwort), `backups`, `schedules`,
`databases`, `settings` (Startparameter, Version, Neuinstallation). Unterbenutzer ohne `console` sehen
in der Konsole nur Status und Auslastung. `GET /api/servers` markiert geteilte Server mit `shared: true`;
`GET /api/servers/{id}` liefert `role` (`owner`, `admin`, `subuser`) und `permissions`.

## Weitere Funktionen pro Server

| Methode | Pfad | Zweck |
|---|---|---|
| GET | `/api/servers/{id}/activity?before=…&action=backup` | Aktivitätsprotokoll (nur Besitzer/Admin): `{ entries: [{ at, action, user, details }] }` – Admins erscheinen als „Support“, keine IP-Adressen |
| GET | `/api/servers/{id}/diagnose` | Absturz-Erklärung (Recht `console`): `{ crashed, findings: [{ level, title, text, action? }] }` – `action.kind`: `set_image`, `set_variable`, `write_file`, `reinstall`, `open` |
| GET | `/api/servers/{id}/addons/context` | Plugin-/Mod-Installer: erkannte Server-Art (`loader`), Spielversion, Quellen |
| GET | `/api/servers/{id}/addons/search?source=modrinth&q=…&loader=paper&version=1.21.4` | Suche (`source`: `modrinth`, `hangar`, `curseforge`; `kind=modpack` für Modpacks) |
| GET | `/api/servers/{id}/addons/versions?source=…&project=…&loader=…&version=…` | passende Versionen |
| POST | `/api/servers/{id}/addons/install` | `{ "source", "project", "version_id"?, "loader", "version" }` – inkl. Pflicht-Abhängigkeiten |
| GET | `/api/servers/{id}/addons` | installierte Erweiterungen mit `update` (neuere passende Version) |
| POST | `/api/servers/{id}/addons/{aid}/update` · DELETE `/api/servers/{id}/addons/{aid}` | aktualisieren · entfernen |
| POST | `/api/servers/{id}/addons/modpack` | `{ "project", "version_id"?, "loader", "version" }` – Modrinth-Modpack (Server gestoppt, Rechte `files` + `settings`); Fortschritt per `GET` |
| GET | `/api/servers/{id}/mods` | Mods für Spiele mit Mod-Plattform im Gem (z. B. Valheim): `{ enabled, community, loader, browse, installed: [{ id, package, name, version, loader, update }] }` |
| GET | `/api/servers/{id}/mods/search?q=…&page=1` | Thunderstore-Suche: `{ hits: [{ package, name, author, description, icon, downloads, categories, client_only, loader, url }], total }` |
| POST | `/api/servers/{id}/mods/install` | `{ "package": "Namespace-Name" }` – richtet beim ersten Mal den Mod-Loader ein, lädt Pflicht-Abhängigkeiten mit → `{ loader, installed, errors }`. Wirkt nach einem Neustart |
| POST | `/api/servers/{id}/mods/{aid}/update` · DELETE `/api/servers/{id}/mods/{aid}` | aktualisieren · entfernen (der Loader bleibt) |
| GET | `/api/servers/{id}/usage?range=24h` | Verlauf (alle 5 min, `range`: `24h` oder `7d` stündlich): `{ limits, points: [{ at, mem, mem_max, cpu, disk }], upgrade: { recommended, url } }` (MB bzw. %) |
| GET | `/api/servers/{id}/players` | Minecraft (Recht `console`): `{ supported, live: { online, players, max, sample, version }, whitelist, ops, banned, banned_ips, whitelist_enabled, online_mode }` |
| POST | `/api/servers/{id}/players` | `{ "action", "name", "reason"? }` – `whitelist_add/remove`, `op`/`deop`, `ban`/`pardon`, `kick`, `ban_ip`/`pardon_ip`, `whitelist_on/off`. Läuft der Server: Konsolenbefehl (`applied: "command"`), sonst Dateien (`applied: "file"`) |
| POST | `/api/servers/{id}/logshare` | Konsolen-Log teilen (Recht `console`, max. 10/Stunde): letzte 2000 Zeilen ohne IP-/E-Mail-Adressen → `{ url }`, 7 Tage öffentlich lesbar unter `/api/logs/{token}` |
| GET | `/api/servers/{id}/gems` | Spiele, auf die gewechselt werden darf (Recht `settings`): `{ current, gems: [{ id, name, category, description, icon }] }` |
| POST | `/api/servers/{id}/gem` | `{ "template_id", "wipe": true }` – Spiel wechseln (Server gestoppt). Vorher automatisch ein Backup (wenn im Paket), gleichnamige Variablen bleiben; `wipe` löscht alle bisherigen Dateien |
| GET | `/api/servers/{id}/split` | Aufteilen (nur Besitzer/Admin): `{ role: "parent", limit, count, own, total, unlimited, children: [{ id, name, limits, template, address }], gems }` – bei Unterservern `{ role: "child", parent }` |
| POST | `/api/servers/{id}/split` | `{ "name", "template_id", "memory_mb", "cpu_percent", "disk_mb", "backup_limit", "database_limit", "env" }` – Unterserver anlegen; die Ressourcen werden vom Hauptserver abgezogen |
| PATCH | `/api/servers/{id}/split/{child}` | `{ "memory_mb", "cpu_percent", "disk_mb", "backup_limit", "database_limit" }` – Ressourcen zwischen Haupt- und Unterserver verschieben (wirkt sofort) |
| DELETE | `/api/servers/{id}/split/{child}?confirm=<Name>` | Unterserver endgültig löschen, Ressourcen gehen an den Hauptserver zurück |
| GET | `/api/servers/{id}/workshop` | Steam Workshop (Recht `files`): `{ enabled, app_id, mode, items: [{ id, workshop_id, name, folder, updated }], job }` |
| POST | `/api/servers/{id}/workshop` | `{ "input": "Links, IDs oder Sammlung" }` – prüft über Steam, lädt bei `steamcmd` im Hintergrund (Server gestoppt; `202`), sonst nur Liste/Variable |
| POST | `/api/servers/{id}/workshop/update` · `/workshop/order` `{ "ids": [...] }` · DELETE `/workshop/{wid}` | alle neu laden · Ladereihenfolge · entfernen |
| GET | `/api/servers/{id}/workshop/search?q=…` | Suche im Workshop (nur mit Steam-Web-API-Schlüssel des Hosters) |

Downloads kommen nur von freigegebenen Servern (Modrinth, Hangar, CurseForge, GitHub-Releases, Thunderstore, Steam), nur per HTTPS
und – wo die Plattform eine liefert – mit passender Prüfsumme.


## Konto & Anmeldung

| Methode | Pfad | Zweck |
|---|---|---|
| POST | `/api/auth/login` | Bei aktiver Zwei-Faktor-Anmeldung: `{ "two_factor": true, "ticket": "…" }` statt Sitzung |
| POST | `/api/auth/2fa` | `{ "ticket", "code" }` – 6-stelliger Code oder Wiederherstellungscode → Sitzung |
| POST | `/api/auth/forgot` · `/api/auth/reset` | Passwort vergessen (`{ login }`, gleiche Antwort für alle) · neues Passwort (`{ token, password }`) |
| GET | `/api/account` | eigenes Konto inkl. `two_factor`, `recovery_left` |
| PUT | `/api/account/password` · `/api/account/email` | ändern (mit aktuellem Passwort) |
| POST | `/api/account/2fa/setup` · `enable` · `disable` · `recovery` | Zwei-Faktor-Anmeldung einrichten/ab­schalten, neue Wiederherstellungscodes |

| GET/PUT | `/api/account/notifications` | Benachrichtigungen: `{ email, discord_url?, events: ["crash", …], muted_servers: [id] }` – `discord_url` fehlt = unverändert, `""` = entfernen (nur `https://discord.com/api/webhooks/…`). GET liefert `discord: true/false` und `available` |
| POST | `/api/account/notifications/test` | Testnachricht an alle eingerichteten Kanäle → `{ sent: ["email", "discord"] }` |
| GET/DELETE | `/api/account/sessions` | Angemeldete Geräte `[{ id, current, ip, user_agent, created_at, last_seen_at }]` · alle anderen abmelden |
| DELETE | `/api/account/sessions/{id}` | einzelne Sitzung beenden |
| GET | `/api/account/export` | Alle eigenen Daten als JSON-Datei (DSGVO Art. 15/20) |
| POST | `/api/account/delete` | `{ "password", "code"? }` – eigenes Konto löschen (nur ohne eigene Server, nicht für Admins) |

Ereignisse: `crash`, `backup_failed`, `backup_ok`, `disk_full` (ab 90 %), `schedule_failed`, `resources` (RAM dauerhaft
voll); `server_moved` (Server auf anderen Node umgezogen, mit neuer Adresse); nur Admins: `node_offline`, `node_back`, `node_disk` (Node-Platte ab 85 %), `transfer_failed`, `panel_backup_failed`. Der Besitzer bekommt ohne
eigene Einstellung die Standard-Ereignisse; eingeladene Benutzer erst, wenn sie ihre Benachrichtigungen speichern.

Admins: `PATCH /api/admin/users/{id}` mit `{ "reset_2fa": true }` (Handy verloren) oder `{ "send_password_link": true }`.
`GET`/`PUT /api/admin/security` `{ require_2fa_admin }` – Zwei-Faktor-Anmeldung für Administratoren vorschreiben.
E-Mail-Versand: `GET`/`PUT /api/admin/mail`, Test: `POST /api/admin/mail/test` `{ "to" }`.

## Hoster-Verwaltung

| Methode | Pfad | Zweck |
|---|---|---|
| GET/PUT/DELETE | `/api/admin/backup-storage` | Externer Backup-Speicher (S3-kompatibel); wird beim Speichern mit Schreiben/Löschen geprüft |
| POST | `/api/admin/servers/{id}/transfer` | `{ "cpu_class": "performance" }` – das Panel wählt den besten Node dieser Klasse und stellt die gebuchte Klasse um (Up-/Downgrade; liegt der Server schon auf einem Node der Klasse: `200 { "moved": false }`, nur umgebucht), **oder** `{ "node_id" }` – auf einen bestimmten Node umziehen (nur in der Weboberfläche, mit API-Schlüssel `403`). Vorher wird geprüft, ob RAM, CPU, Ports und Last auf dem Ziel passen (sonst `409` mit Grund). Fortschritt per `GET`; die Adresse ändert sich, der Kunde wird benachrichtigt (`server_moved`) |
| GET | `/api/admin/transfer/suggestions` | Vorschläge, wenn Nodes über 90 % belegt sind |
| POST | `/api/admin/migrate/inspect` · `start` · GET `status` | Umzug von Pterodactyl/Pelican (Application- + Client-API-Schlüssel) |
| GET/PUT | `/api/admin/addons` | CurseForge-API-Schlüssel für den Installer |
| GET/POST | `/api/admin/db-backups` | Sicherungen der Panel-Datenbank auflisten · jetzt sichern (täglich automatisch; mit externem Speicher zusätzlich unter `panel-db/`) |
| PUT | `/api/admin/db-backups/settings` | `{ "enabled", "hour": 3, "keep": 7 }` |
| GET | `/api/admin/db-backups/file/{name}` | Sicherung herunterladen (nicht mit API-Schlüssel) |
| GET/PUT | `/api/admin/upgrade-url` | `{ "url" }` – Link „Paket erweitern“ für Server am RAM-Limit; Platzhalter `{server_id}`, `{external_id}` |
| GET | `/api/admin/health` | Gesundheitsübersicht: `{ panel, nodes: [{ online, version, outdated, memory, cpu_percent, load_percent, disk, net, uptime_secs, … }], warnings: [{ level, text, link }] }` |
| GET | `/api/admin/health/nodes/{id}?range=24h` | Verlauf eines Nodes (`24h` oder `7d`): `points: [{ at, mem, cpu, disk, rx, tx }]` (% bzw. Bytes/s) |
| GET/PUT | `/api/admin/privacy` | Aufbewahrung `{ "audit_days": 180, "ip_days": 30 }` – Aktivitätsprotokoll bzw. IP-Adressen darin |
| DELETE | `/api/admin/users/{id}?with_servers=true` | Benutzer löschen; mit `with_servers` auch alle seine Server (inkl. externer Backups). Personenbezug im Protokoll wird entfernt |
| PUT | `/api/admin/templates/{id}/selectable` | `{ "selectable": true }` – Kunden dürfen auf dieses Gem wechseln |

**Wiederherstellen der Panel-Datenbank:** Panel stoppen, `nexo-panel restore-db <datei>` als root ausführen
(stellt die Sicherung in einer Transaktion wieder her), Panel starten. Sicherungen im externen Speicher
(`panel-db/….dump.enc`) sind verschlüsselt; `restore-db` entschlüsselt sie mit dem `PANEL_APP_KEY` – **diesen
Schlüssel sicher aufbewahren**, ohne ihn ist die externe Sicherung wertlos.

**Datenbanken im Backup:** Jedes Backup sichert die Datenbanken des Servers mit (MySQL/MariaDB über
`mariadb-dump`/`mysqldump`, PostgreSQL über `pg_dump`, MongoDB über `mongodump` – das jeweilige Programm muss auf dem
Panel-Server installiert sein; der Installer richtet `mariadb-client` und PostgreSQL ein, `pg_dump` muss mindestens die
Version des Datenbank-Servers haben, für MongoDB die „MongoDB Database Tools“ installieren). Die Abzüge werden sofort
verschlüsselt und liegen unter `/var/lib/nexoforge-panel/db-dumps` bzw. im externen Speicher. Beim Wiederherstellen
wird ein Abzug erst vollständig geprüft, dann die Datenbank geleert und eingespielt; eine inzwischen gelöschte
Datenbank wird mit denselben Zugangsdaten neu angelegt.

**Papierkorb:**

| Methode | Pfad | Beschreibung |
|---|---|---|
| GET | `/api/admin/trash` | `{ days, servers: [{ id, name, external_id, owner, node, deleted_at, deleted_by, purge_at, … }] }` |
| POST | `/api/admin/trash/{id}/restore` | Server zurückholen (bleibt gestoppt) → Webhook `server.restored` |
| DELETE | `/api/admin/trash/{id}` | sofort endgültig löschen |
| GET/PUT | `/api/admin/trash/settings` | `{ "days": 0–90 }` – 0 = Löschen ist immer sofort endgültig |

Server im Papierkorb sind für Kunden, Zeitpläne und Kapazitätsrechnung unsichtbar; ihre externe ID bleibt belegt
(neuer Server mit gleicher ID → `409`). Beim Löschen eines Benutzers werden seine Server im Papierkorb endgültig gelöscht.

**Server-Backups im externen Speicher** werden ebenfalls verschlüsselt hochgeladen (ab Node 0.1.5; ältere Nodes laden
unverschlüsselt hoch, das Panel merkt sich das je Backup). Herunterladen, Inhalt anzeigen und Wiederherstellen
entschlüsseln automatisch. Auch hier gilt: ohne `PANEL_APP_KEY` sind diese Backups nicht mehr lesbar.

**API-Schlüssel** dürfen nicht: API-Schlüssel, Design, E-Mail-Versand, Backup-Speicher,
Datenbank-Sicherungen, Datenbank-Server, Sicherheit/Datenschutz, Updates (Panel und Nodes), Import von Pterodactyl/Pelican,
Server auf einen bestimmten Node umziehen (`node_id` – per `cpu_class` geht es),
Ankündigungen, Plugin-Quellen und Upgrade-Link ändern. Login-Links gibt es nur für Kunden.

**Laufende Vorgänge** (Server-Umzug, Pterodactyl-Umzug, Modpacks, Zeitpläne mit Wartezeit) werden in der Datenbank
festgehalten: Nach einem Neustart des Panels werden Umzüge sauber zurückgerollt bzw. abgeschlossen und Zeitpläne
setzen nach der Wartezeit fort.

## Server steuern im Namen der Kunden

| Methode | Pfad | Beschreibung |
|---|---|---|
| POST | `/api/servers/{id}/power` | `{ "action": "start" \| "stop" \| "restart" \| "kill" \| "update" }` – `update` = Neustart mit Update der Spieldateien |
| PUT | `/api/servers/{id}/image` | `{ "image": "ghcr.io/…:java_21" }` – Java-Version/Laufzeit aus dem Gem wechseln, wirkt beim nächsten Start; Antwort enthält ggf. `warning` |
| GET | `/api/servers/{id}/compat?version=1.20.4` | Welche Images zu einer Spielversion passen: `{ known, allowed, recommended }` (mehrere möglich) |
| POST | `/api/servers/{id}/version` | `{ "version": "1.20.4", "image": "…" }` – Spielversion wechseln und neu installieren (Server muss gestoppt sein; ohne `image` die Empfehlung). Welten/Plugins bleiben |
| PUT | `/api/servers/{id}/auto-update` | `{ "enabled": true }` – vor jedem Start kurz aktualisieren (Standard: an; nur wenn das Gem Updates kann) |
| POST | `/api/servers/{id}/command` | `{ "command": "say Hallo" }` |
| POST | `/api/servers/{id}/reinstall` | Neu installieren |
| PUT | `/api/servers/{id}/variables` | `{ "MINECRAFT_VERSION": "1.21.4" }` – Kunden dürfen keine Shell-Zeichen (`; & \| $ \` < > \\ " '`) setzen |
| GET | `/api/servers/{id}/files/list?path=/` | Ordner auflisten |
| GET | `/api/servers/{id}/files/contents?path=server.properties` | Datei lesen |
| PUT | `/api/servers/{id}/files/contents?path=…` | Datei schreiben (Body = Inhalt) |
| POST | `/api/servers/{id}/files/delete` | `{ "path": "…" }` |
| POST | `/api/servers/{id}/files/mkdir` | `{ "path": "…" }` |
| POST | `/api/servers/{id}/files/rename` | `{ "from": "…", "to": "…" }` |
| POST | `/api/servers/{id}/sftp-password` | Neues SFTP-Passwort nur für diesen Server |
| POST | `/api/servers/{id}/console-ticket` | Ticket für eine eingebettete Live-Konsole |
| POST | `/api/servers/{id}/embed-token` | Token für die Bausteine (siehe unten) |

### Updates der Spiele

Gems mit Update (Feld `update`, siehe [Gems selbst bauen](GEMS.md)) führen vor jedem Start kurz ihr
Update-Skript aus. Eggs mit der Variable `AUTO_UPDATE` oder einer Steam-App-ID (`SRCDS_APPID`) aktualisieren
sich beim Start selbst (z. B. per SteamCMD). Standard ist **an**; Kunden können es pro Server abschalten.
`GET /api/servers/{id}` liefert `updates: { supported, auto }`. `power` mit `"action": "update"` startet den
Server neu und aktualisiert dabei einmalig, auch wenn das automatische Update aus ist. Schlägt ein Update
fehl, startet der Server mit der bisherigen Version. Ohne Update im Gem holt `reinstall` die neuesten Dateien.

### Live-Konsole auf deiner Webseite

1. Deine Webseite holt **serverseitig** ein Ticket:
   `POST /api/servers/{id}/console-ticket` → `{ "websocket_url": "wss://…?ticket=…", "expires_in": 60 }`
2. Der Browser des Kunden verbindet sich direkt mit `websocket_url` (einmalig, 60 s).
3. Nachrichten vom Panel (JSON):
   - `{"event":"history","data":["Zeile", …]}` – bisherige Ausgabe
   - `{"event":"console","data":"Zeile"}` – neue Ausgabe
   - `{"event":"status","data":"running"}` – `offline`, `installing`, `starting`, `running`, `stopping`
   - `{"event":"stats","data":{"memory_bytes":…,"cpu_percent":…,"uptime_secs":…,"disk_bytes":…,"net_rx_bytes":…,"net_tx_bytes":…}}` – Netzwerk = Bytes seit dem Start (eingehend/ausgehend)
4. Befehl senden: `{"event":"command","data":"say Hallo"}`

```js
const { websocket_url } = await fetch('/meine-webseite/konsole-ticket?server=…').then(r => r.json())
const ws = new WebSocket(websocket_url)
ws.onmessage = (e) => {
  const m = JSON.parse(e.data)
  if (m.event === 'console') ausgabe.textContent += m.data + '\n'
}
befehl.onsubmit = () => ws.send(JSON.stringify({ event: 'command', data: eingabe.value }))
```

### SFTP

```json
POST /api/servers/{id}/sftp-password
→ { "host": "203.0.113.10", "port": 2022, "username": "max123.2f3c1a9b", "password": "…" }
```

Das Passwort gilt nur für diesen Server. Ein neuer Aufruf erzeugt ein neues Passwort (das alte wird ungültig).

## Bausteine: Konsole & Dateimanager einbetten

Fertige Oberflächen für deinen Kundenbereich – ohne eigene Programmierung, im Design deines Panels
(Farben, Ecken, Schrift aus *Design*). Sie laufen in einem abgeschotteten Bereich (Shadow DOM) und
stören das CSS deiner Webseite nicht.

**1. Webseite freigeben:** *API & Webseite → Bausteine* → z. B. `https://www.firma.de` eintragen.
Nur freigegebene Adressen dürfen das Panel aus dem Browser ansprechen (CORS, ohne Cookies).

**2. Token-Adresse auf deinem Webserver:** Sie prüft, ob der eingeloggte Kunde den Server besitzt,
und holt dann mit dem API-Schlüssel einen Token:

```
POST /api/servers/{id}/embed-token
{ "scopes": ["console", "power", "files"], "ttl_minutes": 30 }
→ { "token": "nxe_…", "server_id": "…", "scopes": [...], "expires_at": "…", "script_url": "https://panel…/embed/nexoforge-embed.js" }
```

| Bereich | erlaubt |
|---|---|
| *(immer)* | Name, Status und Auslastung des Servers lesen |
| `console` | Live-Konsole und Befehle |
| `power` | Start, Stopp, Neustart, Kill |
| `files` | Dateien lesen, schreiben, hochladen, löschen, umbenennen |

Der Token gilt nur für **diesen einen Server**, höchstens 60 Minuten, und kann nichts anderes
(kein SFTP-Passwort, keine Neuinstallation, keine Variablen, keine anderen Server). Er ist signiert und
nicht fälschbar. Ist der Server gesperrt, funktioniert er nicht. Der API-Schlüssel kommt nie in den Browser.

```php
<?php // nexoforge-token.php
session_start();
$serverId = $_GET['server'] ?? '';
if (!kunde_besitzt_server($_SESSION['kunde'] ?? null, $serverId)) { http_response_code(403); exit; }
$ch = curl_init("https://panel.firma.de/api/servers/$serverId/embed-token");
curl_setopt_array($ch, [
  CURLOPT_POST => true, CURLOPT_RETURNTRANSFER => true,
  CURLOPT_HTTPHEADER => ['Authorization: Bearer ' . NEXOFORGE_KEY, 'Content-Type: application/json'],
  CURLOPT_POSTFIELDS => json_encode(['scopes' => ['console', 'power', 'files']]),
]);
header('Content-Type: application/json');
echo curl_exec($ch);
```

**3. In die Kundenseite einfügen:**

```html
<script src="https://panel.firma.de/embed/nexoforge-embed.js" defer></script>

<nexoforge-console server="SERVER_ID" token-url="/nexoforge-token.php?server=SERVER_ID"></nexoforge-console>
<nexoforge-files   server="SERVER_ID" token-url="/nexoforge-token.php?server=SERVER_ID"></nexoforge-files>
```

Mit `token-url` holt sich der Baustein rechtzeitig vor Ablauf selbst einen neuen Token (der Browser sendet
dabei die Cookies deiner Webseite mit). Alternativ `token="nxe_…"` direkt angeben – dann gilt die Seite bis
zum Ablauf des Tokens.

| Attribut | Bedeutung |
|---|---|
| `server` | Server-ID (Pflicht) |
| `token-url` / `token` | Token-Quelle (eins von beiden) |
| `panel` | Adresse des Panels – nur nötig, wenn das Skript von woanders geladen wird |
| `height` | Höhe des Inhalts, z. B. `600px` (Standard 420px / 460px) |
| `path` | nur Dateimanager: Startordner |

**Design anpassen** (optional, überschreibt das Panel-Design):

```css
nexoforge-console, nexoforge-files {
  --nexoforge-accent: #ff6600; --nexoforge-surface: #ffffff; --nexoforge-fg: #111;
  --nexoforge-bg: #f6f7f9; --nexoforge-line: #e3e5ea; --nexoforge-radius: 6px;
}
```

Weitere Variablen: `--nexoforge-surface-2`, `-muted`, `-ok`, `-warn`, `-bad`, `-on-accent`, `-font`.
Die Konsole meldet Statuswechsel als Ereignis: `el.addEventListener('nexoforge-state', e => e.detail.state)`.

## Webhooks

Unter **API & Webseite → Webhooks** legst du eine HTTPS-Adresse fest. Das Panel schickt dann bei
Ereignissen einen `POST`:

```json
{
  "event": "server.installed",
  "created_at": "2026-11-11T18:00:00Z",
  "data": { "server_id": "2f3c…", "external_id": "B-5501" }
}
```

| Ereignis | `data` |
|---|---|
| `server.created` | `server_id`, `external_id`, `owner_id`, `address` |
| `server.installed` | `server_id`, `external_id` |
| `server.state_changed` | `server_id`, `external_id`, `from`, `to` |
| `server.suspended` / `server.unsuspended` | `server_id`, `external_id` |
| `server.deleted` | `server_id`, `external_id`, `restorable` (`true` = liegt im Papierkorb) |
| `server.restored` | `server_id`, `external_id` – aus dem Papierkorb zurückgeholt |
| `user.created` | `user_id`, `username`, `external_id` |
| `user.deleted` | `user_id` |
| `server.crashed` | `server_id`, `external_id`, `at`, `kind` (`crash` = Fehlercode, `selfstop` = ohne Stopp beendet – viele Images melden Abstürze so) |
| `server.transferred` | `server_id`, `external_id`, `from_node`, `to_node`, `address` (neue Adresse), `cpu_class` (bei Umzug per Klasse) |
| `server.gem_changed` | `server_id`, `external_id`, `template_id`, `template` |
| `backup.completed` / `backup.failed` | `server_id`, `external_id`, `backup_id`, `name`, `size_bytes`, `error` |
| `schedule.failed` | `server_id`, `external_id`, `schedule_id`, `name`, `error` |
| `migration.completed` | `source`, `ok`, `servers`, `errors` |

Antworte mit HTTP 2xx. Sonst wird bis zu 8-mal neu zugestellt (nach 30 s, 2 min, 10 min, 30 min, 1 h, 2 h, 6 h, 12 h).

### Signatur prüfen (Pflicht!)

Header: `X-NexoForge-Timestamp`, `X-NexoForge-Signature: sha256=<hex>`, `X-NexoForge-Event`, `X-NexoForge-Delivery`.
Signiert ist `"<timestamp>.<roher body>"` mit HMAC-SHA256 und deinem Geheimnis (`whsec_…`).
Lehne Meldungen ab, deren Zeitstempel älter als 5 Minuten ist.

**PHP**
```php
$body = file_get_contents('php://input');
$ts   = $_SERVER['HTTP_X_NEXOFORGE_TIMESTAMP'] ?? '';
$sig  = $_SERVER['HTTP_X_NEXOFORGE_SIGNATURE'] ?? '';
$soll = 'sha256=' . hash_hmac('sha256', $ts . '.' . $body, getenv('NEXOFORGE_WEBHOOK_SECRET'));
if (!hash_equals($soll, $sig) || abs(time() - (int)$ts) > 300) { http_response_code(401); exit; }
$event = json_decode($body, true);
```

**Node.js**
```js
import crypto from 'node:crypto'
function pruefen(rawBody, ts, sig, secret) {
  const soll = 'sha256=' + crypto.createHmac('sha256', secret).update(`${ts}.${rawBody}`).digest('hex')
  return sig.length === soll.length && crypto.timingSafeEqual(Buffer.from(sig), Buffer.from(soll))
    && Math.abs(Date.now() / 1000 - Number(ts)) < 300
}
```

## WHMCS

Fertiges Server-Modul zum Herunterladen: **Verwaltung → API & Webseite → WHMCS-Modul**
(`/downloads/nexoragamepanel-whmcs.zip`, Anleitung im Zip). Es nutzt nur die Endpunkte oben:
Kunden mit `external_id` `whmcs-client-<ID>`, Server mit `whmcs-service-<ID>`, Sperren, `PATCH`
für Up-/Downgrades, `DELETE` (Papierkorb) bei Kündigung und Login-Links für „Zum Panel“.

## Typische Abläufe

**Bestellung:** Kunde suchen (`GET /api/admin/users?external_id=…`) → falls nicht vorhanden anlegen →
Server anlegen mit Bestellnummer als `external_id` → auf Webhook `server.installed` warten → Kunde informieren.

**Zahlungsverzug:** Server per `external_id` suchen → `POST /api/admin/servers/{id}/suspend {"suspended": true}`.
Nach Zahlung `{"suspended": false}`.

**Kündigung:** `DELETE /api/admin/servers/{id}` (löscht alle Dateien unwiderruflich).

**„Zum Panel“-Button (Pro):** Login-Link anfordern und Kunden weiterleiten.

**Komplett auf der eigenen Webseite (Headless):** Kunden-Login unter *API & Webseite* abschalten;
Status, Power, Konsole (Ticket), Dateien und SFTP-Zugang über die Endpunkte oben – oder einfach die
fertigen Bausteine für Konsole und Dateimanager einbetten.

## Sicherheit

- Schlüssel nur serverseitig speichern, nie im Browser oder in öffentlichen Repositories.
- Pro Anwendung einen eigenen Schlüssel, nach Möglichkeit mit IP-Beschränkung.
- API-Schlüssel können keine anderen API-Schlüssel verwalten.
- Alle Aktionen per API stehen im Audit-Log.
- Einbettungs-Tokens nur ausgeben, nachdem deine Webseite geprüft hat, dass der Kunde den Server besitzt.
