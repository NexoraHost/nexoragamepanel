# Gems: Spiele ins Panel bringen

Ein **Gem** sagt dem Panel, wie ein Spiel funktioniert: welches Programm-Paket (Image) es braucht,
wie es installiert, gestartet und gestoppt wird und was deine Kunden einstellen dürfen. Für jedes
Spiel, das du anbieten willst, brauchst du ein Gem. Ein Gem ist eine einzige Datei
(`name.gem.json`) und wird **nur in deinem Panel** gespeichert.

> Kurz gesagt: Für fast jedes Spiel gibt es schon fertige Vorlagen. Selbst bauen musst du nur, wenn es
> für dein Spiel noch keine gibt oder du etwas Besonderes willst.

## Drei Wege zum Gem

| Weg | Aufwand | Wann? |
|---|---|---|
| **1. Mitgelieferte Gems** | ein Klick | Minecraft (Paper), Valheim, Palworld |
| **2. Egg übernehmen** | 2 Minuten | Es gibt ein Pterodactyl- oder Pelican-Egg für das Spiel (für fast alle Spiele) |
| **3. Eigenes Gem bauen** | 30–60 Minuten | Es gibt noch nichts, oder du willst z. B. automatische Updates beim Start |

---

## 1. Mitgelieferte Gems

Im Panel unter **Gems → Mitgelieferte Gems** findest du über 50 fertige Gems – mit Suche und nach Kategorien sortiert:

- **Minecraft:** Paper, Purpur, Vanilla, Fabric, Forge, NeoForge, Velocity, Bedrock, PocketMine-MP
- **Survival:** Valheim, Palworld, Rust, ARK: Survival Evolved, 7 Days to Die, Project Zomboid, Don't Starve Together, Core Keeper, Necesse, Soulmask, The Front, Unturned, Hurtworld, Vintage Story, Barotrauma
- **Shooter:** Counter-Strike 2, Counter-Strike: Source, Team Fortress 2, Left 4 Dead 2, Insurgency: Sandstorm, Arma Reforger, Squad, Killing Floor 2, Mordhau, SCP: Secret Laboratory, Teeworlds
- **Sandbox & Bauen:** Terraria (auch tModLoader und TShock), Garry's Mod, Satisfactory, Factorio, Eco, Avorion, Veloren
- **Simulation & Strategie:** Euro Truck Simulator 2, American Truck Simulator, OpenTTD, Stationeers, Mindustry
- **Voice:** TeamSpeak 3, Mumble
- **Bots & Anwendungen:** Discord-Bots mit Node.js oder Python, Java-Anwendungen

Alle Variablen sind auf Deutsch beschrieben, Steam-Spiele aktualisieren sich auf Wunsch beim Start. Ein Klick auf
**Hinzufügen**, fertig. Neue Gems und Verbesserungen kommen automatisch über den Gem-Katalog dazu.

Einige Spiele brauchen für die öffentliche Serverliste ein Token des Herstellers (z. B. Steam-GSLT für
Counter-Strike, Team Fortress 2 und Unturned, Klei-Token für Don't Starve Together, ein Konto bei Strange Loop Games
für Eco). Das steht jeweils in der Beschreibung der Variablen.

---

## 2. Egg übernehmen

Pterodactyl und Pelican sind andere Gameserver-Panels. Ihre Spiel-Vorlagen heißen **Eggs**, und für
fast jedes Spiel gibt es eins. NexoraGamePanel wandelt Eggs beim Import automatisch in Gems um.

### Wo finde ich Eggs?

Die größte Sammlung ist das Projekt **Pelican Eggs** auf GitHub (frei nutzbar, MIT-Lizenz):

- [Steam-Spiele](https://github.com/pelican-eggs/games-steamcmd) – z. B. Rust, ARK, CS2, 7 Days to Die, Satisfactory
- [Spiele ohne Steam](https://github.com/pelican-eggs/games-standalone) – z. B. Terraria, Factorio
- [Minecraft](https://github.com/pelican-eggs/minecraft) – Java und Bedrock, viele Varianten
- [Discord-Bots und Programme](https://github.com/pelican-eggs/generic) – Node.js, Python, Java

### Schritt für Schritt

1. Öffne auf GitHub den Ordner des Spiels und klicke auf die Datei `egg-….json`.
2. Klicke oben rechts auf **Raw** und kopiere den ganzen Text (Strg+A, Strg+C).
3. Im Panel: **Gems → Gem oder Egg importieren → JSON einfügen**.
4. Text einfügen und auf **Prüfen** klicken. Die Vorschau zeigt, was übernommen wird.
5. Optional eine **Kategorie** eintragen (z. B. „Survival“) und auf **Importieren** klicken.
6. **Testen:** einen Server mit dem neuen Gem anlegen, starten und die Konsole beobachten (siehe Abschnitt 4).

Das Gem erscheint danach mit dem Schild **„Import (Egg)“**, damit du siehst, woher es kommt.

### Was bedeuten die Warnungen in der Vorschau?

| Warnung | Was heißt das? | Was tun? |
|---|---|---|
| Konfigurationsdatei … wird nicht automatisch angepasst | Das Egg will eine Datei in einem Format ändern, das NexoraGamePanel nicht kennt (z. B. XML). | Meist harmlos. Wenn der Server den falschen Port nutzt: Port in der Datei von Hand setzen oder im Startbefehl übergeben. |
| Gesperrte Dateien werden nicht durchgesetzt | Das Egg will Kunden verbieten, bestimmte Dateien zu ändern. | Nur wichtig, wenn Kunden damit Schaden anrichten könnten. |
| Kein Installationsskript | Das Egg lädt keine Spieldateien herunter. | Kunden müssen die Dateien selbst hochladen – oder du ergänzt ein Skript (Abschnitt 3). |
| Keine Startmeldung | Das Panel erkennt nicht, wann der Server fertig gestartet ist. | Er gilt dann sofort als „läuft“. Funktioniert trotzdem. |

---

## 3. Eigenes Gem bauen

Am einfachsten startest du mit einer Vorlage: Lade das [Beispiel-Gem](beispiel-paper.gem.json)
herunter oder exportiere ein vorhandenes Gem (Symbol **Exportieren** in der Gem-Übersicht) und passe
es in einem Texteditor an (z. B. Visual Studio Code oder Notepad++). Danach importierst du die Datei
wie unter 2. beschrieben.

### Schritt 1: Das Grundgerüst

```json
{
  "format": "nexoforge/v1",
  "name": "Mein Spiel",
  "description": "Kurze Beschreibung für dich und deine Kunden",
  "author": "Dein Name",
  "images": [ { "label": "Standard", "image": "ghcr.io/parkervcp/steamcmd:debian" } ],
  "install": { "image": "ghcr.io/parkervcp/installers:debian", "entrypoint": "bash", "script": "…" },
  "startup": "./mein_server --port {{SERVER_PORT}}",
  "done_markers": ["Server started"],
  "stop": { "type": "command", "value": "quit" },
  "variables": []
}
```

Die Zeile `"format": "nexoforge/v1"` muss immer genau so lauten.

### Schritt 2: Das Image wählen

Das **Image** ist die Laufzeitumgebung, in der dein Spiel läuft (Betriebssystem plus Programme wie
Java). Du musst kein eigenes bauen – nimm eines dieser bewährten:

| Spiel braucht … | Image |
|---|---|
| Java (Minecraft & Co.) | `ghcr.io/pterodactyl/yolks:java_21` (auch `java_8`, `java_17`, `java_25`) |
| SteamCMD (die meisten Steam-Spiele) | `ghcr.io/parkervcp/steamcmd:debian` |
| Node.js (Discord-Bots) | `ghcr.io/parkervcp/yolks:nodejs_20` |
| Python | `ghcr.io/parkervcp/yolks:python_3.12` |

Du kannst mehrere Images angeben. Das erste ist der Standard, Kunden können zu einem anderen wechseln
(z. B. eine ältere Java-Version).

### Schritt 3: Das Installationsskript

Das Skript läuft **einmal beim Anlegen** des Servers (und bei „Neu installieren“) und lädt die
Spieldateien herunter. Es arbeitet im Ordner `/mnt/server` – das ist später der Serverordner.

Beispiel für ein Steam-Spiel (die Steam-App-ID findest du z. B. auf steamdb.info):

```bash
#!/bin/bash
cd /mnt/server
mkdir -p steamcmd && cd steamcmd
curl -sSL https://steamcdn-a.akamaihd.net/client/steamcmd_linux.tar.gz | tar -xz
./steamcmd.sh +force_install_dir /mnt/server +login anonymous +app_update 123456 validate +quit
```

Für Java-Spiele reicht oft ein Download der Server-Datei:

```bash
#!/bin/ash
cd /mnt/server
curl -sSL -o server.jar "https://example.com/server.jar"
```

Im JSON steht das Skript in einer Zeile, Zeilenumbrüche werden als `\n` geschrieben. Tipp: Schreibe
das Skript zuerst normal und lass es von einem Online-Werkzeug („JSON string escape“) umwandeln.

### Schritt 4: Startbefehl und Platzhalter

Der Startbefehl ist genau das, was du in einer Konsole eintippen würdest, um den Server zu starten.
Mit Platzhaltern setzt das Panel die richtigen Werte ein:

| Platzhalter | Wird zu |
|---|---|
| `{{SERVER_PORT}}` | Port des Servers (z. B. 25565) |
| `{{SERVER_IP}}` | IP-Adresse des Servers |
| `{{SERVER_MEMORY}}` | gebuchter Arbeitsspeicher in MB |
| `{{NAME}}` | Wert einer eigenen Variable (Schritt 6) |

Beispiel: `java -Xmx{{SERVER_MEMORY}}M -jar server.jar --port {{SERVER_PORT}}`

### Schritt 5: Wann läuft der Server, wie wird er gestoppt?

- **`done_markers`:** Ein Text, den das Spiel in die Konsole schreibt, sobald es bereit ist. Starte den
  Server einmal und schau, was am Ende des Startens erscheint – z. B. `Server started` oder `Done`.
- **`stop`:** So wird der Server sauber beendet, ohne dass Spielstände verloren gehen. Entweder ein
  Befehl an die Konsole (`{"type": "command", "value": "stop"}`) oder ein Signal wie bei Strg+C
  (`{"type": "signal", "value": "SIGINT"}`).

### Schritt 6: Einstellungen für Kunden (Variablen)

Mit Variablen dürfen Kunden Dinge selbst einstellen, z. B. Servername, Passwort oder Spielversion.
Sie erscheinen beim Kunden auf der Serverseite unter **Startparameter**.

```json
"variables": [
  {
    "name": "Servername",
    "description": "So erscheint der Server in der Serverliste",
    "env": "SERVER_NAME",
    "default": "Mein Server",
    "user_viewable": true,
    "user_editable": true,
    "rules": ["required", "string", "max:60"]
  }
]
```

- `env` ist der Name, den du im Startbefehl als `{{SERVER_NAME}}` verwendest (nur `A–Z`, `0–9`, `_`).
- `user_editable: false` zeigt den Wert nur an; `user_viewable: false` versteckt ihn ganz.
- `rules` prüft die Eingabe, z. B. `required`, `integer`, `max:20`, `in:easy,normal,hard`.

### Schritt 7: Konfigurationsdateien automatisch anpassen

Viele Spiele lesen den Port aus einer Datei statt aus dem Startbefehl. Das Panel kann solche Dateien
**vor jedem Start** anpassen:

```json
"config_files": [
  { "path": "server.properties", "parser": "properties",
    "find": { "server-port": "{{server.build.default.port}}", "motd": "{{env.MOTD}}" } }
]
```

Unterstützte Formate: `properties`, `ini`, `json`, `yaml` und `file` (Zeilen, die mit dem Schlüssel
beginnen, werden ersetzt).

### Schritt 8 (optional): Automatische Updates beim Start

Mit `"update": {}` wird vor jedem Start das Installationsskript erneut ausgeführt – so ist der Server
immer aktuell. Kunden können das pro Server abschalten. Mehr dazu unter „Nachschlagen“.

### Schritt 9: Importieren und testen

Datei speichern, unter **Gems → Gem oder Egg importieren** hochladen, **Prüfen**, **Importieren** –
und wie im nächsten Abschnitt testen.

---

## 4. Gem testen und Fehler finden

1. Lege unter **Alle Server** einen Testserver mit dem Gem an (dir selbst als Besitzer).
2. Öffne die **Konsole** des Servers. Dort siehst du die Installation live.
3. Nach der Installation auf **Start** klicken und die Konsole beobachten.
4. Steht der Server auf **„Läuft“**, verbinde dich mit dem Spiel über die angezeigte Adresse.
5. Ändere eine Variable unter **Startparameter** und starte neu – kommt die Änderung im Spiel an?
6. Klicke auf **Stopp** – der Server sollte sich innerhalb weniger Sekunden sauber beenden.

### Häufige Fehler

| Was passiert | Ursache | Lösung |
|---|---|---|
| Installation bricht ab | Fehler im Skript oder Download-Adresse falsch | Konsole lesen; Skript Zeile für Zeile prüfen |
| Server startet und ist sofort wieder aus | Falscher Startbefehl oder Datei fehlt | In der Konsole steht der Grund; Dateinamen im Dateimanager prüfen |
| Bleibt ewig auf „Startet“ | `done_markers` passt nicht | Den tatsächlichen Text aus der Konsole übernehmen |
| Niemand kann sich verbinden | Spiel nutzt einen anderen Port | Port per Startbefehl oder Konfigurationsdatei setzen |
| Stopp dauert lange oder Spielstand fehlt | Falscher Stopp-Befehl | Richtigen Befehl oder `SIGINT` verwenden |
| „Gem ungültig: …“ beim Import | Pflichtfeld fehlt oder Tippfehler im JSON | Die Meldung nennt das Feld; JSON z. B. mit jsonlint.com prüfen |

Bei Abstürzen hilft auch die eingebaute **Absturzanalyse** in der Konsole des Servers.

---

## 5. Nachschlagen

### Alle Felder

| Feld | Pflicht | Bedeutung |
|---|---|---|
| `format` | ja | immer `nexoforge/v1` |
| `name` | ja | Anzeigename, 1–100 Zeichen |
| `description`, `author` | – | Text für die Gem-Übersicht |
| `icon` | – | Symbol `builtin:<name>:<#farbe>`, z. B. `builtin:rocket:#22d3ee` (oder im Panel per Klick wählen) |
| `images` | ja | 1–20 Laufzeit-Images; das erste ist der Standard |
| `startup` | ja | Startbefehl mit Platzhaltern |
| `stop` | ja | `{"type":"command","value":"stop"}` oder `{"type":"signal","value":"SIGINT"}` |
| `done_markers` | – | Texte in der Konsole, an denen „Server läuft“ erkannt wird |
| `config_files` | – | Dateien, die vor jedem Start angepasst werden |
| `install` | – | Installationsskript: `image`, `entrypoint` (`bash`, `ash` oder `sh`), `script`; höchstens eine Stunde |
| `update` | – | Update vor jedem Start |
| `variables` | – | Einstellungen pro Server |
| `compat` | – | Welche Images zu welcher Spielversion passen |
| `mods` | – | Mod-Plattform für das Spiel (Thunderstore), siehe „Mods für ein Spiel freischalten“ |
| `workshop` | – | Steam Workshop für das Spiel, siehe „Steam Workshop freischalten“ |
| `split` | – | `false`, wenn das Gem nicht als Unterserver gewählt werden darf (Standard: darf), siehe „Server aufteilen“ |
| `min_memory_mb` | – | Mindest-RAM in MB – darunter legt niemand einen Unterserver mit diesem Spiel an |

### Mods für ein Spiel freischalten (`mods`)

Für Minecraft erkennt das Panel Plugins und Mods von selbst. Für alle anderen Spiele steht im Gem, woher
die Mods kommen. Dann bekommen deine Kunden unter **Plugins & Mods** eine Suche mit Ein-Klick-Installation,
Updates und Entfernen. Benötigte Pakete werden automatisch mitinstalliert.

```json
"mods": {
  "source": "thunderstore",
  "community": "valheim",
  "loader": "denikson-BepInExPack_Valheim",
  "layout": "bepinex"
}
```

| Feld | Bedeutung |
|---|---|
| `source` | derzeit `thunderstore` |
| `community` | der Name aus der Thunderstore-Adresse: `thunderstore.io/c/`**`valheim`**`/` |
| `loader` | Mod-Loader als `Namespace-Name` (z. B. BepInEx). Wird vor dem ersten Mod automatisch eingerichtet: Liegt alles im Paket in einem Ordner, kommt dessen Inhalt direkt in den Serverordner |
| `layout` | `bepinex`: Mods landen wie bei r2modman in `BepInEx/plugins/<Mod>/`, Konfigurationen in `BepInEx/config/` (vorhandene Konfigurationen bleiben). `plain`: jeder Mod kommt in `dir/<Mod>/` |
| `dir` | Zielordner bei `plain`, z. B. `mods` |

Wichtig: Der Mod-Loader muss beim Start auch geladen werden. Das gehört in den Startbefehl, am besten
so, dass der Server ohne Mods normal startet. Beispiel aus dem mitgelieferten Valheim-Gem:

```bash
NF_PRELOAD=""; if [ -f BepInEx/core/BepInEx.Preloader.dll ]; then export DOORSTOP_ENABLED=1 DOORSTOP_TARGET_ASSEMBLY=./BepInEx/core/BepInEx.Preloader.dll; export LD_LIBRARY_PATH="./doorstop_libs"; NF_PRELOAD="libdoorstop_x64.so"; fi; export LD_LIBRARY_PATH="./linux64${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"; LD_PRELOAD="$NF_PRELOAD" ./valheim_server.x86_64 …
```

Die Werte für andere Spiele findest du meist im Startskript des Loader-Pakets (z. B. `start_server_bepinex.sh`).

### Steam Workshop freischalten (`workshop`)

Kunden fügen Mods per Workshop-Link, ID oder ganze Sammlung unter **Plugins & Mods** hinzu, ändern die
Ladereihenfolge, aktualisieren und entfernen sie. Das Panel prüft über Steam, ob ein Inhalt zum Spiel gehört.

Zwei Arten, je nach Spiel:

**Das Panel lädt (`"download": "steamcmd"`)** – z. B. Arma 3, DayZ, Space Engineers. Bei gestopptem Server
lädt SteamCMD die Mods in den Serverordner (als Benutzer des Servers, nicht als root; drei Versuche je Mod):

```json
"workshop": {
  "app_id": 107410,
  "download": "steamcmd",
  "target": "@{name}",
  "lowercase": true,
  "keys_dir": "keys",
  "variable": "MODS",
  "entry": "@{name}",
  "separator": ";",
  "login": true
}
```

**Das Spiel lädt selbst (`"download": "server"`)** – z. B. ARK (`-automanagedmods`) oder Spiele mit einer
Workshop-Liste in der Konfiguration. Das Panel schreibt nur die Liste in die Variable:

```json
"workshop": { "app_id": 346110, "download": "server", "variable": "MOD_IDS", "separator": "," }
```

| Feld | Bedeutung |
|---|---|
| `app_id` | Steam-App **des Spiels** (Workshop), nicht des Dedicated Servers – z. B. 107410 Arma 3, 221100 DayZ, 4000 Garry's Mod, 346110 ARK |
| `download` | `steamcmd` (Panel lädt) oder `server` (Spiel lädt selbst) |
| `target` | nur `steamcmd`: Zielordner je Mod relativ zum Serverordner, mit `{id}` und/oder `{name}` (Name aus dem Workshop-Titel, nur Buchstaben/Ziffern/`_`/`-`) |
| `lowercase` | Datei- und Ordnernamen klein schreiben (Arma/DayZ unter Linux) |
| `keys_dir` | zusätzlich alle `*.bikey` in diesen Ordner kopieren (Signaturprüfung bei Arma/DayZ) |
| `variable` | Variable des Gems, in die die Mod-Liste geschrieben wird (bei `server` Pflicht). Kunden müssen sie nicht ändern dürfen |
| `entry` | Eintrag je Mod in der Variable, Standard `{id}`, z. B. `@{name}` |
| `separator` | Trennzeichen zwischen den Einträgen, Standard `,` |
| `login` | Workshop nur mit Steam-Konto, das das Spiel besitzt (Arma 3, DayZ): nutzt die Variablen `STEAM_USER`/`STEAM_PASS` des Servers (ohne Steam Guard) |

Im Startbefehl nutzt du die Variable wie jede andere, z. B. `./arma3server -mod="{{MODS}}"`.

Stehen in der Variable schon Mod-IDs (von Hand eingetragen, z. B. bei bestehenden Servern), übernimmt
das Panel sie beim ersten Öffnen der Workshop-Seite in die Liste – in derselben Reihenfolge. Das geht,
wenn `entry` die reine ID ist (`{id}`) und bei `steamcmd` der Zielordner nur `{id}` nutzt.

Im Gem-Katalog haben **ARK: Survival Evolved** (Spiel lädt selbst, `MOD_ID`), **Squad** (Panel lädt nach
`SquadGame/Plugins/Mods/{id}`, `WORKSHOP_ITEMS`) und **Unturned** (Spiel lädt selbst, `WORKSHOP_IDS` →
`WorkshopDownloadConfig.json`) den Workshop schon eingebaut. Garry's Mod lädt Addons nur als ganze
Sammlung – dafür hat das Gem die Variable „Workshop-Kollektion“.

Die Suche im Workshop ist optional: Unter **Verwaltung → Sicherheit → Plugin- & Mod-Quellen** einen
kostenlosen Steam-Web-API-Schlüssel eintragen (steamcommunity.com/dev/apikey). Links und IDs funktionieren auch ohne.

### Server aufteilen (`split`, `min_memory_mb`)

Wenn du bei einem Server „Unterserver erlaubt“ setzt (Panel oder API/WHMCS `split_limit`), kann der Kunde sein
Paket selbst auf weitere Server verteilen – z. B. 16 GB in Lobby und Survival. Wählbar sind alle Gems, die für
Kunden freigegeben sind. Mit `"split": false` nimmst du ein Gem aus (z. B. Zusatzdienste, die nicht allein laufen),
mit `"min_memory_mb": 2048` verhinderst du zu kleine Unterserver.

### Variablen-Regeln

`required`, `nullable`, `string`, `integer`, `numeric`, `boolean`, `max:20`, `min:1`, `between:1,32`,
`in:a,b,c`, `regex:/^…$/`.

Nicht erlaubt als `env`: `STARTUP`, `HOME`, `USER`, `PATH`, `SHELL` und alles, was mit `LD_` oder
`NEXO_` beginnt (Schutz vor eingeschleustem Code).

### Platzhalter in Konfigurationsdateien

`{{server.build.default.port}}`, `{{server.build.default.ip}}`, `{{server.build.memory}}`,
`{{env.NAME}}`. Verschachtelte Schlüssel in JSON/YAML mit Punkt, z. B. `"listeners.*.host"`.

### Updates beim Start

```json
"update": {}
```

führt das **Installationsskript erneut** aus. Gut, wenn es nur Spieldateien lädt und keine
Einstellungen überschreibt.

```json
"update": { "script": "#!/bin/ash\ncd /mnt/server\n…" }
```

ist ein **eigenes Update-Skript** (optional mit `image` und `entrypoint`).

- Im Skript ist `NEXO_UPDATE=1` gesetzt (bei der Installation `0`) – so kann **ein** Skript beides.
- Ein Update darf höchstens 15 Minuten dauern. Schlägt es fehl, **startet der Server trotzdem** mit
  der bisherigen Version.
- SteamCMD-Images mit der Variable `AUTO_UPDATE` aktualisieren sich selbst beim Start; dafür gilt
  derselbe Schalter beim Kunden.
- Damit der Start schnell bleibt, sollte das Skript nur laden, wenn es wirklich etwas Neues gibt:

```sh
NEU=$(curl -s https://example.com/api/latest)
if [ "$NEU" != "$(cat .gem-version 2>/dev/null)" ]; then
  curl -sfL -o server.jar "https://example.com/download/$NEU" && echo "$NEU" > .gem-version
fi
```

### Passende Java-Version (`compat`)

```json
"compat": {
  "variable": "MINECRAFT_VERSION",
  "rules": [
    { "to": "1.16.5", "images": ["Java 8", "Java 11"], "recommended": "Java 11" },
    { "from": "1.17", "to": "1.20.4", "images": ["Java 17", "Java 21"], "recommended": "Java 17" },
    { "from": "1.20.5", "images": ["Java 21", "Java 25"], "recommended": "Java 21" }
  ]
}
```

Kunden sehen das beim Versionswechsel; eine unpassende Wahl wird nur gewarnt, nicht verboten. Für
Minecraft-Gems gelten ohne Angabe eingebaute Regeln.

### Gems teilen

**Exportieren** speichert ein Gem samt Symbol als `.gem.json`. Die Datei lässt sich in jedes andere
NexoraGamePanel importieren. **Als Kopie bearbeiten** legt eine Variante an, z. B. „Purpur“ aus „Paper“.

Die mitgelieferten Gems für Valheim und Palworld beruhen auf den Eggs von
[Pelican Eggs](https://github.com/pelican-eggs) (MIT-Lizenz, © Michael Parker and Contributors).
