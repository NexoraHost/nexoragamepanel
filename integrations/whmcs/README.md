# NexoraGamePanel – WHMCS-Modul

Verkauft Gameserver über WHMCS: Bei einer Bestellung legt das Modul Kunde und Server im Panel an,
sperrt bei Zahlungsverzug, entsperrt nach Zahlung, ändert Ressourcen bei Up-/Downgrades und löscht
bei Kündigung. Kunden kommen mit „Zum Panel“ ohne Passwort direkt auf ihren Server.

Voraussetzungen: WHMCS 8.x, PHP mit cURL, ein API-Schlüssel aus dem Panel (Einstellungen → API).

## 1. Hochladen

Den Ordner `modules/servers/nexoragamepanel` in dein WHMCS-Verzeichnis kopieren, sodass die Datei hier liegt:

```
<whmcs>/modules/servers/nexoragamepanel/nexoragamepanel.php
```

## 2. API-Schlüssel im Panel

Im Panel unter **Verwaltung → API & Webseite → Schlüssel erstellen**:

- Name z. B. „WHMCS“
- **nicht** „nur lesen“
- Empfohlen: auf die IP deines WHMCS-Servers beschränken

Den Schlüssel (`nxf_…`) gleich kopieren – er wird nur einmal angezeigt.

## 3. Server in WHMCS eintragen

**System Settings → Servers → Add New Server**

| Feld | Wert |
|---|---|
| Module | NexoraGamePanel |
| Hostname | Adresse des Panels, z. B. `panel.deine-firma.de` |
| Passwort (oder Access Hash) | der API-Schlüssel `nxf_…` |
| Secure (SSL) | an |

Mit **Test Connection** prüfen.

## 4. Produkt anlegen

**Products/Services → Create a New Product**, Typ „Other“, Reiter **Module Settings**:

| Einstellung | Bedeutung |
|---|---|
| Gem (Spiel) | Spiel-Vorlage aus dem Panel (Liste wird geladen) |
| RAM (MB), CPU (%), Speicher (MB) | Ressourcen; CPU 100 % = ein Kern, Speicher 0 = unbegrenzt |
| Backups, Datenbanken, Zusätzliche Ports | Paket-Grenzen |
| CPU-Klasse | Standard / Performance / High-End oder automatisch |
| Variablen | Startparameter, eine pro Zeile: `NAME=Wert` |
| Sofort endgültig löschen | aus = Kündigung legt den Server in den Papierkorb des Panels (wiederherstellbar bis zum Ablauf der Frist) |
| Unterserver erlaubt | Kunde darf sein Paket selbst auf so viele weitere Server aufteilen (0 = aus) |

„Automatically setup the product as soon as the first payment is received“ wählen.

### Kunden wählen lassen (optional)

- **Ressourcen:** konfigurierbare Option mit dem Namen der Einstellung, z. B. `memory_mb|Arbeitsspeicher`
  mit Werten wie `4096|4 GB`, `8192|8 GB`. Gilt auch für `cpu_percent`, `disk_mb`, `backup_limit`,
  `database_limit`, `additional_ports`, `cpu_class`, `split_limit` und `template_id` (Spiel).
- **Startparameter:** konfigurierbare Option oder Eigenes Feld mit Namen `env:NAME`, z. B.
  `env:MINECRAFT_VERSION|Minecraft-Version`.

Bei einem Up-/Downgrade wirken neue Ressourcen im Panel sofort, ohne Neustart. Wird eine andere
CPU-Klasse gebucht, zieht das Panel den Server mit dem neuen Paket auf einen Node dieser Klasse um
(kurzer Stopp, die Adresse ändert sich, der Kunde wird benachrichtigt).

## Was passiert wann?

| WHMCS | Panel |
|---|---|
| Erstellen | Kunde (Kennung `whmcs-client-<ID>`) und Server (Kennung `whmcs-service-<ID>`) anlegen. Gibt es den Kunden schon mit gleicher E-Mail, wird er verwendet. Liegt der Server im Papierkorb, wird er zurückgeholt. |
| Sperren / Entsperren | Server sperren (stoppt sofort) / freigeben – Unterserver mit |
| Paket ändern | RAM, CPU, Speicher, Backups, Datenbanken, Unterserver anpassen; andere CPU-Klasse → Umzug auf einen Node dieser Klasse. Bei aufgeteilten Servern gilt das als Gesamtpaket – der Hauptserver bekommt, was die Unterserver nicht nutzen. |
| Kündigen | Server samt Unterservern löschen → Papierkorb des Panels (oder sofort endgültig, siehe oben) |
| „Zum Panel“ | Login-Link ohne Passwort (einmal gültig, 60 Sekunden) direkt auf den Server |

Die Adresse des Servers steht im Dienst unter „Dedizierte IP“ und im Kundenbereich.

## Fehlersuche

- **Utilities → Logs → Module Log** aktivieren: alle Aufrufe ans Panel mit Antwort (der API-Schlüssel
  wird ausgeblendet).
- `401` – Schlüssel falsch · `403` – Schlüssel nur-lesen oder IP nicht
  freigegeben · `409` – z. B. keine freie Node/Ports
