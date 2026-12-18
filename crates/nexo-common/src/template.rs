//! NexoraGamePanel-Vorlagen ("Blueprints") für Spiele + Import von Pterodactyl-/Pelican-Eggs.

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const FORMAT: &str = "nexoforge/v1";
/// Höchstzahl Images je Gem.
pub const MAX_IMAGES: usize = 50;

/// Variablen, an denen ein Minecraft-Gem erkannt wird.
const MC_VARS: &[&str] = &["MINECRAFT_VERSION", "MC_VERSION", "VANILLA_VERSION"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Template {
    pub format: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// Auswählbare Laufzeit-Images (z. B. verschiedene Java-Versionen).
    pub images: Vec<ImageOption>,
    /// Startbefehl; `{{VAR}}` wird durch Variablenwerte ersetzt.
    pub startup: String,
    pub stop: StopAction,
    /// Konsolenausgaben, an denen erkannt wird, dass der Server bereit ist.
    #[serde(default)]
    pub done_markers: Vec<String>,
    /// Konfigurationsdateien, die vor jedem Start angepasst werden.
    #[serde(default)]
    pub config_files: Vec<ConfigFile>,
    #[serde(default)]
    pub install: Option<InstallScript>,
    /// Kurzes Update vor jedem Start (z. B. neueste Spielversion laden), vom Kunden abschaltbar.
    /// Fehlende Felder kommen aus `install` – `{}` führt das Installationsskript erneut aus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateScript>,
    #[serde(default)]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub file_denylist: Vec<String>,
    /// Welche Images (z. B. Java-Versionen) zu welcher Spielversion passen. Mehrere sind erlaubt;
    /// eines kann empfohlen werden. Fehlt die Angabe, gelten bei Minecraft eingebaute Regeln.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<Compat>,
    /// Mitgeliefertes Symbol (`builtin:<name>:<#farbe>`), damit es beim Teilen erhalten bleibt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Schlafmodus: wie Spieler gezählt werden. Fehlt die Angabe, gilt bei Minecraft der Server-Ping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleep: Option<SleepCfg>,
    /// Mod-Plattform für dieses Spiel (z. B. Thunderstore für Valheim). So bekommt jedes Spiel
    /// eine Mod-Suche, ohne dass das Panel das Spiel kennen muss.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mods: Option<ModsCfg>,
    /// Steam Workshop: Kunden fügen Mods per Workshop-Link hinzu (eigenes Feld, damit ältere Panels
    /// Gems mit Workshop weiter einlesen können).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop: Option<WorkshopCfg>,
    /// Server aufteilen: darf dieses Spiel als Unterserver angelegt werden? Fehlt die Angabe: ja.
    /// `false` bei Gems, die nicht eigenständig laufen (z. B. nur ein Zusatzdienst).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<bool>,
    /// Mindest-RAM in MB, mit dem das Spiel sinnvoll läuft (gilt beim Aufteilen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_memory_mb: Option<i64>,
}

/// Steam-Workshop-Anbindung eines Gems.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkshopCfg {
    /// Steam-App der Workshop-Inhalte, z. B. 107410 (Arma 3), 4000 (Garry's Mod), 346110 (ARK)
    pub app_id: u32,
    /// `steamcmd`: das Panel lädt die Mods per SteamCMD in den Serverordner.
    /// `server`: das Spiel lädt selbst – das Panel pflegt nur die Liste in `variable`.
    #[serde(default = "default_ws_download")]
    pub download: String,
    /// Zielordner je Mod (nur `steamcmd`), Platzhalter `{id}` und `{name}`, z. B. `@{name}` oder `mods/{id}`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    /// Datei- und Ordnernamen klein schreiben (Arma/DayZ unter Linux)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lowercase: bool,
    /// Zusätzlich alle Schlüsseldateien (`*.bikey`) in diesen Ordner kopieren, z. B. `keys`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub keys_dir: String,
    /// Variable, in die die Mod-Liste geschrieben wird, z. B. `MODS` oder `WORKSHOP_IDS`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub variable: String,
    /// Eintrag je Mod in der Variable (Platzhalter wie bei `target`), Standard `{id}`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub entry: String,
    /// Trennzeichen zwischen den Einträgen, Standard `,`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub separator: String,
    /// Mit dem Steam-Konto aus den Variablen `STEAM_USER`/`STEAM_PASS` laden statt anonym
    /// (nötig bei Spielen, deren Workshop nur Besitzer laden dürfen, z. B. Arma 3, DayZ)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub login: bool,
}

fn default_ws_download() -> String {
    "steamcmd".into()
}

/// Ordnername aus einem Workshop-Titel: nur Buchstaben, Ziffern, `_` und `-`.
pub fn workshop_slug(title: &str, id: u64) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if (c.is_whitespace() || c == '.') && !out.ends_with('_') {
            out.push('_');
        }
        if out.len() >= 60 {
            break;
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.is_empty() { id.to_string() } else { out }
}

impl WorkshopCfg {
    pub fn separator(&self) -> &str {
        if self.separator.is_empty() { "," } else { &self.separator }
    }

    pub fn entry_pattern(&self) -> &str {
        if self.entry.is_empty() { "{id}" } else { &self.entry }
    }

    /// Platzhalter `{id}`/`{name}` füllen (`name` ist bereits ein sicherer Ordnername).
    pub fn fill(pattern: &str, id: u64, name: &str) -> String {
        pattern.replace("{id}", &id.to_string()).replace("{name}", name)
    }

    /// Wert der Mod-Variable für diese Mods (in Reihenfolge).
    pub fn variable_value(&self, mods: &[(u64, String)]) -> String {
        mods.iter().map(|(id, name)| Self::fill(self.entry_pattern(), *id, name)).collect::<Vec<_>>().join(self.separator())
    }

    pub fn validate(&self, variables: &[Variable]) -> std::result::Result<(), String> {
        let rel = |p: &str| {
            !p.is_empty()
                && p.len() <= 120
                && !p.starts_with('/')
                && p.split('/').all(|x| !x.is_empty() && x != "." && x != "..")
                && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.@{}/".contains(&b))
        };
        if self.app_id == 0 {
            return Err("Workshop: Steam-App-ID angeben (z. B. 107410)".into());
        }
        let has_var = |name: &str| variables.iter().any(|v| v.env == name);
        match self.download.as_str() {
            "steamcmd" => {
                if !rel(&self.target) || !(self.target.contains("{id}") || self.target.contains("{name}")) {
                    return Err("Workshop: Zielordner relativ im Serverordner mit {id} oder {name}, z. B. @{name}".into());
                }
            }
            "server" => {
                if self.variable.is_empty() {
                    return Err("Workshop: Wenn das Spiel selbst lädt, eine Variable für die Mod-Liste angeben".into());
                }
            }
            _ => return Err("Workshop: Download „steamcmd“ oder „server“".into()),
        }
        if !self.keys_dir.is_empty() && !rel(&self.keys_dir) {
            return Err("Workshop: Schlüssel-Ordner relativ im Serverordner, z. B. keys".into());
        }
        if !self.variable.is_empty() && !has_var(&self.variable) {
            return Err(format!("Workshop: Variable „{}“ gibt es im Gem nicht", self.variable));
        }
        if self.entry.len() > 60 || self.entry.chars().any(|c| c.is_control() || "\"'`$\\".contains(c)) {
            return Err("Workshop: Eintrag bis 60 Zeichen, ohne Anführungszeichen und $".into());
        }
        if self.separator.len() > 3 || self.separator.chars().any(|c| c.is_control() || "\"'`$\\".contains(c)) {
            return Err("Workshop: Trennzeichen höchstens 3 Zeichen, z. B. , oder ;".into());
        }
        if self.login && !(has_var("STEAM_USER") && has_var("STEAM_PASS")) {
            return Err("Workshop: Steam-Login braucht die Variablen STEAM_USER und STEAM_PASS".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModsCfg {
    /// Plattform – derzeit `thunderstore`
    pub source: String,
    /// Community auf Thunderstore, z. B. `valheim` oder `v-rising`
    pub community: String,
    /// Mod-Loader-Paket, das vor dem ersten Mod installiert wird, z. B. `denikson-BepInExPack_Valheim`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub loader: String,
    /// Wohin Mods entpackt werden: `bepinex` (BepInEx/plugins/<Mod>/ …) oder `plain` (`dir`/<Mod>/)
    #[serde(default = "default_layout")]
    pub layout: String,
    /// Zielordner bei `plain`, z. B. `mods`
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dir: String,
}

fn default_layout() -> String {
    "bepinex".into()
}

impl ModsCfg {
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.source != "thunderstore" {
            return Err("Mods: Quelle muss „thunderstore“ sein".into());
        }
        let slug = |s: &str| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !slug(&self.community) {
            return Err("Mods: Community wie in der Thunderstore-Adresse, z. B. valheim".into());
        }
        if !self.loader.is_empty() && !package_name_ok(&self.loader) {
            return Err("Mods: Loader als Namespace-Name, z. B. denikson-BepInExPack_Valheim".into());
        }
        match self.layout.as_str() {
            "bepinex" => Ok(()),
            "plain" => {
                let ok = !self.dir.is_empty() && self.dir.len() <= 100 && !self.dir.starts_with('/') && self.dir.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
                    && self.dir.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./ ".contains(&b));
                if ok { Ok(()) } else { Err("Mods: bei „plain“ einen Zielordner angeben, z. B. mods".into()) }
            }
            _ => Err("Mods: Layout „bepinex“ oder „plain“".into()),
        }
    }
}

/// Darf eine Variable mit diesem Namen an Server übergeben werden? Gesperrt sind Namen, mit denen sich
/// fremder Code in Prozesse (auch den Installer als root) laden ließe.
pub fn env_key_allowed(k: &str) -> bool {
    const FORBIDDEN: &[&str] = &["PATH", "HOME", "BASH_ENV", "ENV", "IFS", "SHELLOPTS", "PS4", "PROMPT_COMMAND", "NODE_OPTIONS", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "PERL5OPT", "RUBYOPT"];
    const FORBIDDEN_PREFIX: &[&str] = &["LD_", "PYTHON", "GCONV_", "LOCPATH", "MALLOC_", "GLIBC_", "GIT_", "NPM_CONFIG_", "P_SERVER_"];
    // Harmlose Namen aus verbreiteten Eggs, die nur zufällig mit einem gesperrten Präfix beginnen.
    const ALLOWED: &[&str] = &["GIT_ADDRESS", "GIT_BRANCH", "GIT_USERNAME", "GIT_ACCESS_TOKEN"];
    if ALLOWED.contains(&k) {
        return true;
    }
    let upper = k.to_ascii_uppercase();
    !k.is_empty()
        && k.len() <= 128
        && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !k.as_bytes()[0].is_ascii_digit()
        && !FORBIDDEN.contains(&upper.as_str())
        && !FORBIDDEN_PREFIX.iter().any(|p| upper.starts_with(p))
}

/// Thunderstore-Paket `Namespace-Name` (der Name selbst enthält kein „-“).
pub fn package_name_ok(p: &str) -> bool {
    let Some((ns, name)) = p.rsplit_once('-') else { return false };
    let part = |s: &str| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-');
    part(ns) && part(name) && !name.contains('-') && !ns.starts_with(['-', '.']) && !ns.contains("..")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SleepCfg {
    /// minecraft (Java-Server-Ping) | a2s (Steam-Abfrage) | none (kein Schlafmodus)
    pub query: String,
    /// Abfrage-Port relativ zum Hauptport (z. B. 1 bei vielen Steam-Spielen).
    #[serde(default)]
    pub port_offset: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Compat {
    /// Variable mit der Spielversion, z. B. `MINECRAFT_VERSION`.
    pub variable: String,
    pub rules: Vec<CompatRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompatRule {
    /// Versionsbereich einschließlich, z. B. `1.18` bis `1.20.4`; leer = offen.
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    /// Passende Images (Image-Adresse oder Bezeichnung aus `images`).
    pub images: Vec<String>,
    /// Empfohlenes Image (eines aus `images`).
    #[serde(default)]
    pub recommended: Option<String>,
}

/// Ergebnis der Prüfung für eine konkrete Spielversion.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CompatCheck {
    pub variable: String,
    pub version: String,
    /// Version erkannt und eine Regel passt – sonst sind alle Images erlaubt.
    pub known: bool,
    /// Passende Images (Image-Adressen).
    pub allowed: Vec<String>,
    pub recommended: Option<String>,
}

/// Spielversion vergleichbar machen: „1.20.4“ → [1, 20, 4]; „latest“ → neueste; Snapshots → unbekannt.
pub fn parse_version(v: &str) -> Option<Vec<u64>> {
    let v = v.trim().to_lowercase();
    if matches!(v.as_str(), "latest" | "release" | "newest" | "current") {
        return Some(vec![u64::MAX]);
    }
    let core = v.split(['-', '+', '_', ' ']).next().unwrap_or("");
    if core.is_empty() || core.contains('w') {
        return None; // z. B. Snapshot 24w14a
    }
    let parts: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty() && p.len() <= 4)
}

fn cmp_version(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

/// Java-Hauptversion aus Bezeichnung oder Image-Adresse, z. B. „Java 21“ / „yolks:java_21“ → 21.
pub fn java_major(img: &ImageOption) -> Option<u32> {
    for text in [&img.label, &img.image] {
        let t = text.to_lowercase();
        if let Some(pos) = t.find("java") {
            let digits: String = t[pos + 4..].trim_start_matches([' ', '_', '-', ':']).chars().take_while(char::is_ascii_digit).collect();
            if let Ok(n) = digits.parse::<u32>() {
                return Some(n);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImageOption {
    pub label: String,
    pub image: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum StopAction {
    /// Text, der an die Konsole (stdin) gesendet wird, z. B. `stop`.
    Command(String),
    /// Signalname, z. B. `SIGINT`.
    Signal(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConfigFile {
    pub path: String,
    /// properties | ini | json | yaml | file
    pub parser: String,
    /// Schlüssel → neuer Wert (Platzhalter wie `{{server.build.default.port}}` erlaubt).
    pub find: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InstallScript {
    pub image: String,
    pub entrypoint: String,
    pub script: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UpdateScript {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Variable {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub env: String,
    #[serde(default)]
    pub default: String,
    #[serde(default = "yes")]
    pub user_viewable: bool,
    #[serde(default = "yes")]
    pub user_editable: bool,
    /// Validierungsregeln im Laravel-Stil (aus Eggs übernommen), z. B. `["required", "string", "max:20"]`.
    /// Als Liste gespeichert, damit `|` innerhalb von `regex:`-Regeln erhalten bleibt.
    #[serde(default, deserialize_with = "rules_list")]
    pub rules: Vec<String>,
    /// Lizenz/Schlüssel, den der Kunde selbst eintragen muss (z. B. Lizenzschlüssel des Spiels,
    /// Steam-Token). Installiert wird ohne; gestartet erst, wenn ein Wert gesetzt ist. Der Kunde
    /// sieht und ändert sie immer (unabhängig von `user_viewable`/`user_editable`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub license: bool,
    /// Wo der Kunde den Schlüssel bekommt (https-Link, optional).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license_url: String,
    /// Lizenz wird schon zum Installieren gebraucht (z. B. Download-Link oder Seriennummer aus dem
    /// Kundenkonto des Herstellers): Die Installation wartet, bis der Kunde sie eingetragen hat,
    /// und startet dann von selbst. Nur zusammen mit `license`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub license_install: bool,
}

impl Variable {
    /// Kunden dürfen sie sehen (Lizenz-Variablen immer).
    pub fn customer_viewable(&self) -> bool {
        self.license || self.user_viewable
    }

    /// Kunden dürfen sie ändern (Lizenz-Variablen immer).
    pub fn customer_editable(&self) -> bool {
        self.license || (self.user_viewable && self.user_editable)
    }

    /// Zugangsdaten zu einem fremden Konto (Steam, Hersteller): Das Panel nimmt sie an, zeigt sie
    /// aber nie wieder an (auch nicht Unterbenutzern oder über die API), nur „hinterlegt“.
    /// RCON-/Server-Passwörter bleiben lesbar – die braucht der Kunde zum Verbinden.
    pub fn write_only(&self) -> bool {
        let e = self.env.to_ascii_uppercase();
        let secret = e.contains("PASS") || e.ends_with("_PW") || e.contains("TOKEN") || e.contains("SECRET");
        secret && (self.license || e.starts_with("STEAM_"))
    }

    /// Konto-Zugangsdaten, die das Panel nie selbst erzeugen darf (ein erfundenes Steam-Passwort
    /// führt nur zu Fehlanmeldungen und im schlimmsten Fall zur Sperre des Kontos).
    pub fn account_credential(&self) -> bool {
        let e = self.env.to_ascii_uppercase();
        self.license || e.starts_with("STEAM_") || e.starts_with("SLG_")
    }
}

/// Akzeptiert Regeln als Liste oder als `|`-getrennten Text (wie Laravel).
fn rules_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => split_rules(&s),
        Value::Array(a) => a.into_iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    })
}

fn split_rules(s: &str) -> Vec<String> {
    s.split('|').map(str::trim).filter(|r| !r.is_empty()).map(str::to_string).collect()
}

fn yes() -> bool {
    true
}

/// Konfig-Parser, die der Node beim Start anwenden kann.
pub const SUPPORTED_PARSERS: &[&str] = &["properties", "ini", "json", "yaml", "yml", "file"];

/// Herkunft einer importierten Datei: `None` = NexoraGamePanel-Gem, sonst das Egg-Format (z. B. `PTDL_v2`).
pub fn egg_format(v: &Value) -> Option<String> {
    if v.get("format").and_then(Value::as_str) == Some(FORMAT) {
        return None;
    }
    Some(v.pointer("/meta/version").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("Egg").to_string())
}

impl Template {
    /// Hinweise, was nach dem Import nicht (vollständig) funktioniert.
    pub fn import_warnings(&self) -> Vec<String> {
        let blocked: Vec<&str> = self.variables.iter().map(|v| v.env.as_str()).filter(|e| !env_key_allowed(e)).collect();
        let mut pre = Vec::new();
        if !blocked.is_empty() {
            pre.push(format!("Variablen {} sind aus Sicherheitsgründen gesperrt – Server mit diesem Gem lassen sich so nicht anlegen. Bitte im Gem umbenennen (auch im Installationsskript).", blocked.join(", ")));
        }
        let mut w = pre;
        for f in &self.config_files {
            if !SUPPORTED_PARSERS.contains(&f.parser.as_str()) {
                w.push(format!("Konfigurationsdatei „{}“ (Format {}) wird beim Start nicht automatisch angepasst – Port und Einstellungen dort ggf. von Hand setzen", f.path, f.parser));
            }
        }
        if !self.file_denylist.is_empty() {
            w.push(format!("Gesperrte Dateien ({}) werden nicht durchgesetzt – Kunden können sie im Dateimanager ändern", self.file_denylist.join(", ")));
        }
        if self.install.is_none() {
            w.push("Kein Installationsskript – Spieldateien müssen Kunden selbst hochladen".into());
        }
        if self.done_markers.is_empty() {
            w.push("Keine Startmeldung angegeben – der Server gilt sofort nach dem Start als „läuft“".into());
        }
        w
    }

    /// Kompatibilitätsregeln: aus der Vorlage oder – für Minecraft – eingebaut (nach Java-Version
    /// der Images). `None`, wenn es keine Regeln gibt (dann sind alle Images frei wählbar).
    pub fn effective_compat(&self) -> Option<Compat> {
        if let Some(c) = &self.compat {
            return Some(c.clone());
        }
        let variable = MC_VARS.iter().copied().find(|v| self.variables.iter().any(|x| x.env == *v))?;
        let javas: Vec<(u32, &ImageOption)> = self.images.iter().filter_map(|i| java_major(i).map(|j| (j, i))).collect();
        if javas.len() < 2 {
            return None;
        }
        // (von, bis, Java min, Java max, empfohlen) – mehrere Java-Versionen sind bewusst erlaubt.
        type McRule = (Option<&'static str>, Option<&'static str>, u32, u32, u32);
        const MC: &[McRule] = &[
            (None, Some("1.12.2"), 8, 11, 8),
            (Some("1.13"), Some("1.16.5"), 8, 16, 11),
            (Some("1.17"), Some("1.17.1"), 16, 17, 17),
            (Some("1.18"), Some("1.20.4"), 17, 21, 17),
            (Some("1.20.5"), Some("1.21.99"), 21, 99, 21),
            (Some("26.1"), None, 25, 99, 25),
        ];
        let rules = MC
            .iter()
            .map(|(from, to, min, max, rec)| {
                let images: Vec<String> = javas.iter().filter(|(j, _)| (*min..=*max).contains(j)).map(|(_, i)| i.image.clone()).collect();
                // Empfehlung: gewünschte Version, sonst die niedrigste passende vorhandene.
                let recommended = javas.iter().find(|(j, _)| j == rec).map(|(_, i)| i.image.clone()).or_else(|| {
                    javas.iter().filter(|(j, _)| (*min..=*max).contains(j)).min_by_key(|(j, _)| *j).map(|(_, i)| i.image.clone())
                });
                CompatRule { from: from.map(str::to_string), to: to.map(str::to_string), images, recommended }
            })
            .collect();
        Some(Compat { variable: variable.to_string(), rules })
    }

    /// Welche Images passen zu dieser Spielversion? `None` ohne Regeln.
    pub fn check_compat(&self, version: &str) -> Option<CompatCheck> {
        let c = self.effective_compat()?;
        let resolve = |name: &str| self.images.iter().find(|i| i.image == name || i.label == name).map(|i| i.image.clone());
        let all: Vec<String> = self.images.iter().map(|i| i.image.clone()).collect();
        let unknown = || CompatCheck { variable: c.variable.clone(), version: version.to_string(), known: false, allowed: all.clone(), recommended: None };
        let Some(v) = parse_version(version) else { return Some(unknown()) };
        let rule = c.rules.iter().find(|r| {
            let from_ok = r.from.as_deref().and_then(parse_version).is_none_or(|f| cmp_version(&v, &f).is_ge());
            let to_ok = r.to.as_deref().and_then(parse_version).is_none_or(|t| cmp_version(&v, &t).is_le());
            from_ok && to_ok
        });
        let Some(rule) = rule else { return Some(unknown()) };
        let allowed: Vec<String> = rule.images.iter().filter_map(|n| resolve(n)).collect();
        let recommended = rule.recommended.as_deref().and_then(resolve).filter(|r| allowed.contains(r)).or_else(|| allowed.first().cloned());
        Some(CompatCheck { variable: c.variable, version: version.to_string(), known: true, allowed, recommended })
    }

    /// Prüft ein Gem auf Vollständigkeit und gefährliche Inhalte (für Editor und Import).
    /// Liefert eine verständliche Fehlermeldung mit der betroffenen Stelle.
    /// Das Update-Skript mit allen Angaben (fehlende aus der Installation, sonst Laufzeit-Image + sh).
    pub fn update_script(&self, runtime_image: &str) -> Option<InstallScript> {
        let u = self.update.as_ref()?;
        let i = self.install.as_ref();
        Some(InstallScript {
            script: u.script.clone().or_else(|| i.map(|i| i.script.clone()))?,
            image: u.image.clone().or_else(|| i.map(|i| i.image.clone())).unwrap_or_else(|| runtime_image.to_string()),
            entrypoint: u.entrypoint.clone().or_else(|| i.map(|i| i.entrypoint.clone())).unwrap_or_else(|| "sh".into()),
        })
    }

    /// Kann sich das Spiel beim Start aktualisieren? Eigenes Update-Skript im Gem, oder das Image macht
    /// es selbst (Pterodactyl-Yolks mit AUTO_UPDATE / SteamCMD).
    pub fn updates_supported(&self) -> bool {
        let has = |name: &str| self.variables.iter().any(|v| v.env == name);
        self.update.is_some() || has("AUTO_UPDATE") || has("SRCDS_APPID") || self.install.as_ref().is_some_and(|i| i.script.contains("steamcmd"))
    }

    /// Wie beim Schlafmodus Spieler gezählt werden: (Protokoll, Port-Abstand) – `None` = nicht möglich.
    pub fn sleep_query(&self) -> Option<(String, i32)> {
        match &self.sleep {
            Some(c) if c.query == "none" => None,
            Some(c) => Some((c.query.clone(), c.port_offset)),
            None => self
                .variables
                .iter()
                .any(|v| MC_VARS.contains(&v.env.as_str()))
                .then(|| ("minecraft".to_string(), 0)),
        }
    }

    /// Definiert das Gem selbst eine Variable `AUTO_UPDATE` (z. B. Steam-Spiele aus Pterodactyl-Eggs)?
    /// Nur dann steht der Auto-Update-Schalter in den Variablen des Servers – sonst ist er eine
    /// interne Einstellung (Panel: Spalte `auto_update`, Node: `ServerSpec::auto_update`).
    pub fn defines_auto_update(&self) -> bool {
        self.variables.iter().any(|v| v.env == "AUTO_UPDATE")
    }

    /// Updates beim Start an? Mit Gem-Variable entscheidet `AUTO_UPDATE`, sonst die interne
    /// Einstellung (`None` = noch nie umgeschaltet; dann gilt ein alter `AUTO_UPDATE`-Wert, Standard: an).
    pub fn auto_update_effective(&self, env: &std::collections::BTreeMap<String, String>, internal: Option<bool>) -> bool {
        match internal {
            Some(on) if !self.defines_auto_update() => on && self.updates_supported(),
            _ => self.auto_update_enabled(env),
        }
    }

    /// Updates beim Start an? Schalter ist `AUTO_UPDATE` – Standard: an.
    pub fn auto_update_enabled(&self, env: &std::collections::BTreeMap<String, String>) -> bool {
        let value = env
            .get("AUTO_UPDATE")
            .cloned()
            .or_else(|| self.variables.iter().find(|v| v.env == "AUTO_UPDATE").map(|v| v.default.clone()))
            .unwrap_or_else(|| "1".into());
        let v = value.trim();
        self.updates_supported() && v != "0" && !v.eq_ignore_ascii_case("false")
    }

    /// Lizenz-Variablen ohne Wert – solange es welche gibt, startet der Server nicht.
    pub fn missing_licenses(&self, env: &std::collections::BTreeMap<String, String>) -> Vec<&Variable> {
        self.variables.iter().filter(|v| v.license && env.get(&v.env).unwrap_or(&v.default).trim().is_empty()).collect()
    }

    /// Zusatzport-Variablen (Query, RCON, Reliable …): Namen auf `_PORT`, außer dem Hauptport und
    /// Ports externer Dienste (Datenbanken). Das Panel vergibt dafür eigene Ports des Servers,
    /// sonst nutzen alle Server denselben festen Standardwert und der Node leitet ihn nicht weiter.
    pub fn port_vars(&self) -> Vec<&Variable> {
        const EXTERNAL: [&str; 7] = ["DB", "SQL", "DATABASE", "REDIS", "MONGO", "POSTGRES", "SMTP"];
        self.variables
            .iter()
            .filter(|v| {
                let e = v.env.to_ascii_uppercase();
                e.ends_with("_PORT") && e != "SERVER_PORT" && !v.license && !EXTERNAL.iter().any(|x| e.contains(x))
            })
            .collect()
    }

    /// Lizenz-Variablen ohne Wert, die schon die Installation braucht – solange es welche gibt,
    /// wird nicht installiert (die Installation startet, sobald der Kunde sie einträgt).
    pub fn missing_install_licenses(&self, env: &std::collections::BTreeMap<String, String>) -> Vec<&Variable> {
        self.missing_licenses(env).into_iter().filter(|v| v.license_install).collect()
    }

    pub fn validate(&self) -> std::result::Result<(), String> {
        let len = |s: &str| s.chars().count();
        let ctrl = |s: &str| s.chars().any(|c| c.is_control() && c != '\n' && c != '\t' && c != '\r');
        let image_ok = |i: &str| !i.is_empty() && i.len() <= 255 && i.chars().all(|c| c.is_ascii_alphanumeric() || "./:_@-".contains(c));
        if self.format != FORMAT {
            return Err(format!("Format muss „{FORMAT}“ sein"));
        }
        if self.name.trim().is_empty() || len(&self.name) > 100 || ctrl(&self.name) {
            return Err("Name: 1–100 Zeichen".into());
        }
        if len(&self.description) > 4000 || len(&self.author) > 200 {
            return Err("Beschreibung bis 4000, Autor bis 200 Zeichen".into());
        }
        if self.images.is_empty() || self.images.len() > MAX_IMAGES {
            return Err(format!("Mindestens ein und höchstens {MAX_IMAGES} Images"));
        }
        for i in &self.images {
            if i.label.trim().is_empty() || len(&i.label) > 60 {
                return Err(format!("Image „{}“: Bezeichnung 1–60 Zeichen", i.image));
            }
            if !image_ok(&i.image) {
                return Err(format!("Image „{}“: ungültige Adresse (z. B. ghcr.io/pterodactyl/yolks:java_21)", i.image));
            }
        }
        if self.startup.trim().is_empty() || len(&self.startup) > 4000 || ctrl(&self.startup) {
            return Err("Startbefehl: 1–4000 Zeichen".into());
        }
        match &self.stop {
            StopAction::Command(c) if c.trim().is_empty() || len(c) > 200 || ctrl(c) => return Err("Stopp-Befehl: 1–200 Zeichen".into()),
            StopAction::Signal(sig) if !(sig.starts_with("SIG") && (5..=10).contains(&sig.len()) && sig[3..].chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())) => {
                return Err(format!("Stopp-Signal „{sig}“ ungültig (z. B. SIGINT, SIGTERM)"));
            }
            _ => {}
        }
        if self.done_markers.len() > 20 || self.done_markers.iter().any(|m| len(m) > 300) {
            return Err("Höchstens 20 Bereit-Texte mit je bis 300 Zeichen".into());
        }
        if self.variables.len() > 100 {
            return Err("Höchstens 100 Variablen".into());
        }
        let mut seen = std::collections::HashSet::new();
        for v in &self.variables {
            let ok = v.env.len() <= 64
                && v.env.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && v.env.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !ok {
                return Err(format!("Variable „{}“: Name nur aus Buchstaben, Ziffern und _ (z. B. SERVER_JARFILE)", v.env));
            }
            let upper = v.env.to_ascii_uppercase();
            if ["STARTUP", "HOME", "USER", "PATH", "SHELL"].contains(&upper.as_str()) || upper.starts_with("LD_") || upper.starts_with("NEXO_") {
                return Err(format!("Variable „{}“ ist reserviert", v.env));
            }
            if !seen.insert(v.env.as_str()) {
                return Err(format!("Variable „{}“ ist doppelt", v.env));
            }
            if v.name.trim().is_empty() || len(&v.name) > 100 || len(&v.description) > 1000 || len(&v.default) > 4096 || v.rules.len() > 20 {
                return Err(format!("Variable „{}“: Anzeigename 1–100 Zeichen, Standardwert bis 4096", v.env));
            }
            if v.default.contains(['\n', '\r', '\0']) {
                return Err(format!("Variable „{}“: Standardwert ohne Zeilenumbrüche", v.env));
            }
            if !v.license_url.is_empty()
                && (!v.license_url.starts_with("https://") || v.license_url.len() > 300 || v.license_url.chars().any(|c| c.is_whitespace() || c.is_control() || "\"'<>`".contains(c)))
            {
                return Err(format!("Variable „{}“: Link zur Lizenz muss mit https:// beginnen (bis 300 Zeichen)", v.env));
            }
            if v.license_install && !v.license {
                return Err(format!("Variable „{}“: „Für die Installation nötig“ nur bei Lizenz-Variablen", v.env));
            }
            if !v.license_url.is_empty() && !v.license {
                return Err(format!("Variable „{}“: Link zur Lizenz nur bei Lizenz-Variablen", v.env));
            }
        }
        if self.variables.iter().filter(|v| v.license).count() > 5 {
            return Err("Höchstens 5 Lizenz-Variablen".into());
        }
        if self.config_files.len() > 30 {
            return Err("Höchstens 30 Konfigurationsdateien".into());
        }
        for f in &self.config_files {
            if f.path.is_empty() || f.path.len() > 255 || f.path.starts_with('/') || f.path.split(['/', '\\']).any(|p| p == "..") || ctrl(&f.path) {
                return Err(format!("Konfigurationsdatei „{}“: relativer Pfad im Serverordner, ohne „..“", f.path));
            }
            if !matches!(f.parser.as_str(), "properties" | "ini" | "file" | "json" | "yaml" | "yml" | "xml") {
                return Err(format!("Konfigurationsdatei „{}“: Format properties, ini, json, yaml oder file", f.path));
            }
            if f.find.len() > 200 {
                return Err(format!("Konfigurationsdatei „{}“: höchstens 200 Einträge", f.path));
            }
        }
        if let Some(m) = &self.mods {
            m.validate()?;
        }
        if let Some(w) = &self.workshop {
            w.validate(&self.variables)?;
        }
        if self.min_memory_mb.is_some_and(|m| !(128..=1_048_576).contains(&m)) {
            return Err("Mindest-RAM: 128–1048576 MB".into());
        }
        if let Some(i) = &self.install {
            if !image_ok(&i.image) {
                return Err(format!("Installations-Image „{}“ ungültig", i.image));
            }
            if !matches!(i.entrypoint.as_str(), "bash" | "ash" | "sh" | "/bin/bash" | "/bin/ash" | "/bin/sh") {
                return Err("Installation: Shell muss bash, ash oder sh sein".into());
            }
            if i.script.len() > 200_000 {
                return Err("Installationsskript: höchstens 200 KB".into());
            }
        }
        if let Some(u) = &self.update {
            if u.script.is_none() && self.install.is_none() {
                return Err("Update: eigenes Skript angeben oder ein Installationsskript, das erneut läuft".into());
            }
            if u.image.as_deref().is_some_and(|i| !image_ok(i)) {
                return Err("Update-Image ungültig".into());
            }
            if u.entrypoint.as_deref().is_some_and(|e| !matches!(e, "bash" | "ash" | "sh" | "/bin/bash" | "/bin/ash" | "/bin/sh")) {
                return Err("Update: Shell muss bash, ash oder sh sein".into());
            }
            if u.script.as_ref().is_some_and(|s| s.trim().is_empty() || s.len() > 200_000) {
                return Err("Update-Skript: 1 Zeichen bis 200 KB".into());
            }
        }
        if self.features.len() > 30 || self.file_denylist.len() > 500 {
            return Err("Zu viele Funktionen oder gesperrte Dateien".into());
        }
        if let Some(c) = &self.compat {
            if !self.variables.iter().any(|v| v.env == c.variable) {
                return Err(format!("Kompatibilität: Variable „{}“ gibt es nicht", c.variable));
            }
            if c.rules.len() > 50 {
                return Err("Kompatibilität: höchstens 50 Regeln".into());
            }
            for r in &c.rules {
                for name in r.images.iter().chain(r.recommended.iter()) {
                    if !self.images.iter().any(|i| &i.image == name || &i.label == name) {
                        return Err(format!("Kompatibilität: Image „{name}“ gehört nicht zum Gem"));
                    }
                }
            }
        }
        if let Some(c) = &self.sleep {
            if !matches!(c.query.as_str(), "minecraft" | "a2s" | "none") || !(-100..=100).contains(&c.port_offset) {
                return Err("Schlafmodus: Abfrage minecraft, a2s oder none, Port-Abstand −100…100".into());
            }
        }
        if let Some(icon) = &self.icon {
            if icon.len() > 64 || !icon.starts_with("builtin:") {
                return Err("Symbol ungültig".into());
            }
        }
        Ok(())
    }

    /// Erkennt das Format automatisch: NexoraGamePanel-Vorlage oder Pterodactyl-/Pelican-Egg.
    pub fn from_json(raw: &str) -> Result<Self> {
        Self::from_egg_or_template(&serde_json::from_str(raw)?)
    }

    /// Wie `from_json`, aber für bereits geparstes JSON.
    pub fn from_egg_or_template(v: &Value) -> Result<Self> {
        if v.get("format").and_then(Value::as_str) == Some(FORMAT) {
            return Ok(serde_json::from_value(v.clone())?);
        }
        Self::from_egg(v)
    }

    /// Importiert ein Pterodactyl-Egg (PTDL_v1/v2) oder Pelican-Egg (PLCN_v1+).
    pub fn from_egg(egg: &Value) -> Result<Self> {
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();

        let mut images = Vec::new();
        match egg.get("docker_images") {
            Some(Value::Object(map)) => {
                for (label, image) in map {
                    if let Some(image) = image.as_str() {
                        images.push(ImageOption { label: label.clone(), image: image.to_string() });
                    }
                }
            }
            Some(Value::Array(list)) => {
                for image in list.iter().filter_map(Value::as_str) {
                    images.push(ImageOption { label: image.to_string(), image: image.to_string() });
                }
            }
            _ => {}
        }
        // Ältere Eggs (PTDL_v1): Liste unter „images“.
        if images.is_empty() {
            for image in egg.get("images").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                images.push(ImageOption { label: image.to_string(), image: image.to_string() });
            }
        }
        if images.is_empty() {
            if let Some(image) = egg.get("docker_image").and_then(Value::as_str) {
                images.push(ImageOption { label: image.to_string(), image: image.to_string() });
            }
        }
        if images.is_empty() {
            bail!("Egg enthält kein Docker-Image");
        }
        // Manche Community-Eggs bringen sehr viele Images mit: doppelte raus, Bezeichnungen kürzen,
        // bei mehr als MAX_IMAGES das Standard-Image des Eggs behalten und den Rest abschneiden.
        let mut seen = std::collections::HashSet::new();
        images.retain(|i| seen.insert(i.image.clone()));
        for i in &mut images {
            if i.label.trim().is_empty() {
                i.label = i.image.clone();
            }
            if i.label.chars().count() > 60 {
                i.label = i.label.chars().take(60).collect();
            }
        }
        if images.len() > MAX_IMAGES {
            let default = egg.get("docker_image").and_then(Value::as_str).unwrap_or_default();
            let keep = images.iter().position(|i| i.image == default).filter(|&p| p >= MAX_IMAGES);
            if let Some(p) = keep {
                images.swap(MAX_IMAGES - 1, p);
            }
            images.truncate(MAX_IMAGES);
        }

        let config = egg.get("config").cloned().unwrap_or(Value::Null);
        let stop_raw = s(&config, "stop");
        // Pterodactyl schreibt Strg+C als „^C“ oder (escaped) „^^C“.
        let stop = if stop_raw.starts_with('^') {
            match stop_raw.trim_start_matches('^') {
                "C" | "c" => StopAction::Signal("SIGINT".into()),
                "" => StopAction::Signal("SIGTERM".into()),
                sig => StopAction::Signal(normalize_signal(sig)),
            }
        } else if stop_raw.is_empty() {
            StopAction::Signal("SIGTERM".into())
        } else {
            StopAction::Command(stop_raw)
        };

        let startup_cfg = embedded_json(config.get("startup"))?;
        let done_markers = match startup_cfg.get("done") {
            Some(Value::String(d)) => vec![d.clone()],
            Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => vec![],
        };

        let mut config_files = Vec::new();
        if let Value::Object(files) = embedded_json(config.get("files"))? {
            for (path, spec) in files {
                let parser = s(&spec, "parser");
                let find = spec.get("find").and_then(Value::as_object).cloned().unwrap_or_default();
                // Bei Pterodactyl ist „/pfad“ relativ zum Serverordner gemeint.
                let path = path.trim_start_matches('/').to_string();
                config_files.push(ConfigFile { path, parser: if parser.is_empty() { "file".into() } else { parser }, find });
            }
        }

        let install = egg
            .pointer("/scripts/installation")
            .filter(|i| !s(i, "script").trim().is_empty())
            .map(|i| InstallScript {
                image: s(i, "container"),
                entrypoint: {
                    let e = s(i, "entrypoint");
                    if e.is_empty() { "bash".into() } else { e }
                },
                script: s(i, "script").replace("\r\n", "\n"),
            });

        let variables: Vec<Variable> = egg
            .get("variables")
            .and_then(Value::as_array)
            .map(|vars| {
                vars.iter()
                    .map(|v| Variable {
                        name: s(v, "name"),
                        description: s(v, "description"),
                        env: s(v, "env_variable"),
                        default: match v.get("default_value") {
                            Some(Value::String(d)) => d.clone(),
                            Some(Value::Null) | None => String::new(),
                            Some(other) => other.to_string(),
                        },
                        user_viewable: v.get("user_viewable").and_then(Value::as_bool).unwrap_or(true),
                        user_editable: v.get("user_editable").and_then(Value::as_bool).unwrap_or(true),
                        rules: match v.get("rules") {
                            Some(Value::Array(r)) => r.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                            Some(Value::String(r)) => split_rules(r),
                            _ => Vec::new(),
                        },
                        // Eggs kennen das nicht – der Hoster markiert es im Gem-Editor.
                        license: false,
                        license_url: String::new(),
                        license_install: false,
                    })
                    .filter(|v| !v.env.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let str_list = |k: &str| {
            egg.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };

        let startup = match egg.get("startup") {
            Some(Value::String(st)) => st.clone(),
            // Neuere Pelican-Eggs: mehrere benannte Startbefehle – der erste ist Standard.
            Some(Value::Object(map)) => map.values().find_map(Value::as_str).unwrap_or_default().to_string(),
            _ => String::new(),
        };
        if startup.trim().is_empty() {
            return Err(anyhow!("Egg enthält keinen Startbefehl"));
        }
        // `LD_…`-Variablen sind gesperrt (sonst ließe sich z. B. per LD_PRELOAD fremder Code laden).
        // Manche Eggs (z. B. Valheim) brauchen aber einen festen Bibliothekspfad: Ist er für Kunden
        // nicht änderbar und ein einfacher Pfad, wird er fest in den Startbefehl geschrieben.
        let (fixed, variables): (Vec<Variable>, Vec<Variable>) = variables.into_iter().partition(|v| {
            v.env == "LD_LIBRARY_PATH" && !v.user_editable && !v.default.is_empty() && v.default.len() <= 200 && v.default.bytes().all(|b| b.is_ascii_alphanumeric() || b"./_:-".contains(&b))
        });
        let startup = match fixed.first() {
            Some(v) => format!("export LD_LIBRARY_PATH=\"{}\"; {startup}", v.default),
            None => startup,
        };

        Ok(Template {
            format: FORMAT.into(),
            name: s(egg, "name"),
            description: s(egg, "description"),
            author: s(egg, "author"),
            images,
            startup,
            stop,
            done_markers,
            config_files,
            install,
            variables,
            features: str_list("features"),
            file_denylist: str_list("file_denylist"),
            update: None,
            compat: None,
            sleep: None,
            mods: None,
            workshop: None,
            split: None,
            min_memory_mb: None,
            icon: None,
        })
    }
}

/// Eggs speichern `config.*` oft als JSON-String; beide Varianten werden akzeptiert.
fn embedded_json(v: Option<&Value>) -> Result<Value> {
    Ok(match v {
        Some(Value::String(s)) if s.trim().is_empty() => Value::Null,
        Some(Value::String(s)) => serde_json::from_str(s)?,
        Some(other) => other.clone(),
        None => Value::Null,
    })
}

fn normalize_signal(sig: &str) -> String {
    let up = sig.trim().to_ascii_uppercase();
    if up.starts_with("SIG") { up } else { format!("SIG{up}") }
}

/// Ersetzt `{{VAR}}` bzw. `{{ VAR }}` durch Werte aus `lookup`; unbekannte Platzhalter bleiben stehen.
pub fn render_placeholders(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let key = after[..end].trim();
                match lookup(key) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str(&rest[start..start + 2 + end + 2]),
                }
                rest = &after[end + 2..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_vars() {
        let load = |f: &str| {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{}/../../gems/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
            Template::from_egg_or_template(&v["gem"]).unwrap()
        };
        let names = |t: &Template| t.port_vars().iter().map(|v| v.env.clone()).collect::<Vec<_>>();
        assert_eq!(names(&load("satisfactory.json")), ["RELIABLE_PORT"]);
        assert_eq!(names(&load("rust.json")).len(), 3);
        let mut t = load("satisfactory.json");
        t.variables[0].env = "MYSQL_PORT".into();
        assert!(names(&t).is_empty());
    }

    fn mc() -> Template {
        let java = |n: u32| ImageOption { label: format!("Java {n}"), image: format!("ghcr.io/pterodactyl/yolks:java_{n}") };
        Template {
            format: FORMAT.into(), name: "Paper".into(), description: String::new(), author: String::new(),
            images: [8, 11, 16, 17, 21, 25].into_iter().map(java).collect(),
            startup: "java -jar server.jar".into(), stop: StopAction::Command("stop".into()), done_markers: vec![], config_files: vec![],
            install: None,
            variables: vec![Variable { name: "Version".into(), description: String::new(), env: "MINECRAFT_VERSION".into(), default: "latest".into(), user_viewable: true, user_editable: true, rules: vec![], license: false, license_url: String::new(), license_install: false }],
            features: vec![], file_denylist: vec![], update: None, compat: None, icon: None, sleep: None, mods: None, workshop: None, split: None, min_memory_mb: None,
        }
    }

    #[test]
    fn minecraft_java_ranges() {
        let t = mc();
        let j = |c: &CompatCheck| c.allowed.iter().map(|i| i.rsplit('_').next().unwrap().to_string()).collect::<Vec<_>>().join(",");
        let rec = |c: &CompatCheck| c.recommended.as_deref().unwrap().rsplit('_').next().unwrap().to_string();
        let c = t.check_compat("1.12.2").unwrap();
        assert_eq!((j(&c).as_str(), rec(&c).as_str()), ("8,11", "8"));
        let c = t.check_compat("1.16.5").unwrap();
        assert_eq!((j(&c).as_str(), rec(&c).as_str()), ("8,11,16", "11"));
        let c = t.check_compat("1.18.2").unwrap();
        assert_eq!((j(&c).as_str(), rec(&c).as_str()), ("17,21", "17"), "zwei Java-Versionen passen");
        let c = t.check_compat("1.20.4").unwrap();
        assert_eq!(j(&c), "17,21");
        let c = t.check_compat("1.20.5").unwrap();
        assert_eq!((j(&c).as_str(), rec(&c).as_str()), ("21,25", "21"));
        let c = t.check_compat("1.21.10").unwrap();
        assert_eq!(j(&c), "21,25");
        let c = t.check_compat("26.1").unwrap();
        assert_eq!((j(&c).as_str(), rec(&c).as_str()), ("25", "25"));
        let c = t.check_compat("latest").unwrap();
        assert_eq!(rec(&c), "25");
        let c = t.check_compat("24w14a").unwrap();
        assert!(!c.known && c.allowed.len() == 6 && c.recommended.is_none(), "Snapshot: alles erlaubt, keine Empfehlung");
        assert_eq!(t.check_compat("1.20.4-R0.1").unwrap().allowed.len(), 2);
    }

    #[test]
    fn update_script_and_switch() {
        let mut t = mc();
        t.install = Some(InstallScript { image: "inst:1".into(), entrypoint: "ash".into(), script: "dl".into() });
        assert!(t.update_script("rt:1").is_none());
        t.update = Some(UpdateScript::default());
        let u = t.update_script("rt:1").unwrap();
        assert_eq!((u.image.as_str(), u.entrypoint.as_str(), u.script.as_str()), ("inst:1", "ash", "dl"));
        t.update = Some(UpdateScript { script: Some("check".into()), ..Default::default() });
        assert_eq!(t.update_script("rt:1").unwrap().script, "check");
        let env = |v: &str| std::collections::BTreeMap::from([("AUTO_UPDATE".to_string(), v.to_string())]);
        assert!(t.auto_update_enabled(&Default::default()), "Standard: an");
        assert!(!t.auto_update_enabled(&env("0")) && !t.auto_update_enabled(&env("false")));
        // Gem ohne eigene AUTO_UPDATE-Variable (Minecraft): interne Einstellung gilt, alter Wert nur ohne sie.
        assert!(!t.defines_auto_update());
        assert!(!t.auto_update_effective(&Default::default(), Some(false)));
        assert!(t.auto_update_effective(&env("0"), Some(true)), "interne Einstellung schlägt alten Variablenwert");
        assert!(!t.auto_update_effective(&env("0"), None), "ohne interne Einstellung zählt der alte Wert");
        assert!(t.auto_update_effective(&Default::default(), None), "Standard: an");
        // Gem mit eigener Variable (Steam-Spiele): nur die Variable zählt.
        let mut steam = t.clone();
        steam.variables.push(Variable { name: "Auto".into(), description: String::new(), env: "AUTO_UPDATE".into(), default: "1".into(), user_viewable: true, user_editable: true, rules: vec![], license: false, license_url: String::new(), license_install: false });
        assert!(steam.defines_auto_update());
        assert!(!steam.auto_update_effective(&env("0"), Some(true)));
        assert!(steam.auto_update_effective(&Default::default(), Some(false)));
        assert!(t.validate().is_ok());
        t.install = None;
        t.update = Some(UpdateScript::default());
        assert!(t.validate().is_err(), "ohne Skript und ohne Installation");
        t.update = Some(UpdateScript { script: Some("x".into()), entrypoint: Some("python3".into()), ..Default::default() });
        assert!(t.validate().is_err());
        t.update = Some(UpdateScript { script: Some("x".into()), ..Default::default() });
        assert_eq!(t.update_script("rt:1").unwrap().image, "rt:1");
        t.update = None;
        assert!(!t.updates_supported() && !t.auto_update_enabled(&Default::default()));
    }

    #[test]
    fn validation() {
        assert_eq!(mc().validate(), Ok(()));
        let bad = |f: fn(&mut Template)| {
            let mut t = mc();
            f(&mut t);
            t.validate().is_err()
        };
        assert!(bad(|t| t.name.clear()));
        assert!(bad(|t| t.images.clear()));
        assert!(bad(|t| t.images[0].image = "evil image; rm".into()));
        assert!(bad(|t| t.variables[0].env = "lower-case".into()));
        assert!(bad(|t| t.variables[0].env = "LD_PRELOAD".into()));

        assert!(bad(|t| t.variables.push(t.variables[0].clone())), "doppelte Variable");
        assert!(bad(|t| t.stop = StopAction::Signal("KILLALL".into())));
        assert!(bad(|t| t.config_files.push(ConfigFile { path: "../../etc/passwd".into(), parser: "file".into(), find: Map::new() })));
        assert!(bad(|t| t.config_files.push(ConfigFile { path: "/etc/x".into(), parser: "file".into(), find: Map::new() })));
        assert!(bad(|t| t.install = Some(InstallScript { image: "alpine".into(), entrypoint: "python3".into(), script: "x".into() })));
        assert!(bad(|t| t.compat = Some(Compat { variable: "NOPE".into(), rules: vec![] })));
        let mut ok = mc();
        ok.stop = StopAction::Signal("SIGINT".into());
        ok.config_files.push(ConfigFile { path: "config/paper.yml".into(), parser: "yaml".into(), find: Map::new() });
        assert_eq!(ok.validate(), Ok(()));
    }

    #[test]
    fn compat_rules_in_template_win() {
        let mut t = mc();
        t.compat = Some(Compat {
            variable: "MINECRAFT_VERSION".into(),
            rules: vec![CompatRule { from: Some("1.0".into()), to: None, images: vec!["Java 21".into()], recommended: None }],
        });
        let c = t.check_compat("1.8").unwrap();
        assert_eq!(c.allowed, vec!["ghcr.io/pterodactyl/yolks:java_21".to_string()], "Bezeichnung wird aufgelöst");
        // Kein Minecraft, keine Regeln → keine Prüfung.
        let mut other = mc();
        other.variables[0].env = "GAME_VERSION".into();
        assert!(other.check_compat("1.0").is_none());
        assert_eq!(java_major(&ImageOption { label: "Temurin".into(), image: "eclipse-temurin:21-jre".into() }), None);
        assert_eq!(java_major(&ImageOption { label: "Java 17 (LTS)".into(), image: "x".into() }), Some(17));
    }

    const PAPER_EGG: &str = r##"{
        "meta": {"version": "PTDL_v2"},
        "name": "Paper",
        "author": "parker@pterodactyl.io",
        "description": "High performance Spigot fork",
        "features": ["eula", "java_version"],
        "docker_images": {"Java 21": "ghcr.io/pterodactyl/yolks:java_21", "Java 17": "ghcr.io/pterodactyl/yolks:java_17"},
        "file_denylist": [],
        "startup": "java -Xms128M -Xmx{{SERVER_MEMORY}}M -jar {{SERVER_JARFILE}}",
        "config": {
            "files": "{\r\n    \"server.properties\": {\r\n        \"parser\": \"properties\",\r\n        \"find\": {\r\n            \"server-ip\": \"0.0.0.0\",\r\n            \"server-port\": \"{{server.build.default.port}}\"\r\n        }\r\n    }\r\n}",
            "startup": "{\r\n    \"done\": \")! For help, type \"\r\n}",
            "logs": "{}",
            "stop": "stop"
        },
        "scripts": {"installation": {"script": "#!/bin/ash\r\necho hi", "container": "ghcr.io/pterodactyl/installers:alpine", "entrypoint": "ash"}},
        "variables": [
            {"name": "Server Jar File", "description": "", "env_variable": "SERVER_JARFILE", "default_value": "server.jar", "user_viewable": true, "user_editable": true, "rules": "required|string|max:20", "field_type": "text"},
            {"name": "Build Number", "description": "", "env_variable": "BUILD_NUMBER", "default_value": "latest", "user_viewable": true, "user_editable": false, "rules": ["required", "string"], "field_type": "text"}
        ]
    }"##;

    #[test]
    fn imports_pterodactyl_egg() {
        let t = Template::from_json(PAPER_EGG).unwrap();
        assert_eq!(t.name, "Paper");
        assert_eq!(t.images.len(), 2);
        assert_eq!(t.stop, StopAction::Command("stop".into()));
        assert_eq!(t.done_markers, vec![")! For help, type ".to_string()]);
        assert_eq!(t.config_files[0].path, "server.properties");
        assert_eq!(t.config_files[0].parser, "properties");
        let install = t.install.as_ref().unwrap();
        assert_eq!(install.entrypoint, "ash");
        assert!(!install.script.contains('\r'));
        assert_eq!(t.variables.len(), 2);
        assert_eq!(t.variables[1].rules, vec!["required", "string"]);
        assert!(!t.variables[1].user_editable);

        // Rundreise über das eigene Format.
        let own = serde_json::to_string(&t).unwrap();
        assert_eq!(Template::from_json(&own).unwrap(), t);
    }

    #[test]
    fn maps_signal_stop() {
        let egg = r#"{"name":"x","docker_images":{"a":"img"},"startup":"run","config":{"stop":"^C"}}"#;
        assert_eq!(Template::from_json(egg).unwrap().stop, StopAction::Signal("SIGINT".into()));
        let egg = r#"{"name":"x","docker_image":"img","startup":"run","config":{"stop":"^SIGTERM"}}"#;
        assert_eq!(Template::from_json(egg).unwrap().stop, StopAction::Signal("SIGTERM".into()));
    }

    #[test]
    fn egg_with_many_images() {
        let mut imgs = serde_json::Map::new();
        for n in 0..70 {
            imgs.insert(format!("Java {n}"), serde_json::json!(format!("ghcr.io/x/yolks:java_{n}")));
        }
        imgs.insert("Doppelt".into(), serde_json::json!("ghcr.io/x/yolks:java_1"));
        let egg = serde_json::json!({"name":"Forge Enhanced","docker_images":imgs,"docker_image":"ghcr.io/x/yolks:java_69","startup":"run","config":{"stop":"stop"}});
        let t = Template::from_egg(&egg).unwrap();
        assert_eq!(t.images.len(), MAX_IMAGES);
        assert!(t.images.iter().any(|i| i.image == "ghcr.io/x/yolks:java_69"));
        assert!(t.validate().is_ok(), "{:?}", t.validate());
    }


    #[test]
    fn egg_quirks() {
        let egg = serde_json::json!({
            "meta": { "version": "PTDL_v1" }, "name": "Alt", "images": ["ghcr.io/pterodactyl/games:source"],
            "startup": "./srcds_run", "config": { "stop": "^^C", "startup": "{}", "files": "{}", "logs": "{}" },
            "scripts": { "installation": { "script": "echo", "container": "debian", "entrypoint": "bash" } },
            "variables": [{ "name": "Name", "env_variable": "srv_name", "default_value": "x", "user_viewable": true, "user_editable": true, "rules": "string" }],
        });
        let t = Template::from_egg(&egg).unwrap();
        assert_eq!(t.images[0].image, "ghcr.io/pterodactyl/games:source");
        assert_eq!(t.stop, StopAction::Signal("SIGINT".into()));
        t.validate().unwrap();
    }

    #[test]
    fn renders_placeholders() {
        let out = render_placeholders("java -Xmx{{SERVER_MEMORY}}M -jar {{ JAR }} {{UNKNOWN}} {{", |k| match k {
            "SERVER_MEMORY" => Some("1024".into()),
            "JAR" => Some("server.jar".into()),
            _ => None,
        });
        assert_eq!(out, "java -Xmx1024M -jar server.jar {{UNKNOWN}} {{");
    }

    #[test]
    fn egg_library_path_moves_into_startup() {
        let mut egg = serde_json::json!({
            "meta": {"version": "PTDL_v2"}, "name": "Valheim", "docker_images": {"x": "ghcr.io/parkervcp/games:valheim"},
            "startup": "./valheim_server.x86_64 -port {{SERVER_PORT}}", "config": {"stop": "^C"},
            "variables": [{"name": "Lib", "env_variable": "LD_LIBRARY_PATH", "default_value": "./linux64", "user_viewable": false, "user_editable": false, "rules": "required|string"}]
        });
        let t = Template::from_egg(&egg).unwrap();
        assert!(t.validate().is_ok());
        assert!(t.variables.is_empty() && t.startup.starts_with("export LD_LIBRARY_PATH=\"./linux64\"; ./valheim_server"));
        // Vom Kunden änderbar oder kein einfacher Pfad: bleibt gesperrt.
        egg["variables"][0]["user_editable"] = serde_json::json!(true);
        assert!(Template::from_egg(&egg).unwrap().validate().is_err());
        egg["variables"][0]["user_editable"] = serde_json::json!(false);
        egg["variables"][0]["default_value"] = serde_json::json!("$(id)");
        assert!(Template::from_egg(&egg).unwrap().validate().is_err());
    }

    #[test]
    fn license_needed_for_install() {
        let t = Template::from_egg_or_template(&serde_json::from_str(include_str!("../../../templates/farming-simulator-25.gem.json")).unwrap()).unwrap();
        t.validate().unwrap();
        let env = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<std::collections::BTreeMap<_, _>>();
        // Ohne Werte: beide Lizenzen fehlen, beide braucht schon die Installation.
        assert_eq!(t.missing_install_licenses(&env(&[])).len(), 2);
        assert_eq!(t.missing_install_licenses(&env(&[("LS25_DOWNLOAD", "upload")])).len(), 1);
        assert!(t.missing_install_licenses(&env(&[("LS25_DOWNLOAD", "upload"), ("LS25_SERIAL", "ABCD")])).is_empty());
        // Feld bleibt beim Speichern/Teilen erhalten.
        let back: Template = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
        assert!(back.variables.iter().filter(|v| v.license_install).count() == 2);
        // Gewöhnliche Lizenz (nur zum Starten) zählt nicht als Installations-Lizenz.
        let mut t2 = t.clone();
        t2.variables.iter_mut().for_each(|v| v.license_install = false);
        assert!(t2.missing_install_licenses(&env(&[])).is_empty());
        assert_eq!(t2.missing_licenses(&env(&[])).len(), 2);
        // „Für die Installation nötig“ ohne Lizenz-Häkchen ist ungültig.
        let mut t3 = t.clone();
        t3.variables[0].license = false;
        t3.variables[0].license_url.clear();
        assert!(t3.validate().is_err());
    }
}
