//! Absturz-Erklärung: liest die letzten Konsolenzeilen und erklärt typische Ursachen verständlich –
//! mit einem Knopf zur Lösung, wo das geht (Java-Version umstellen, EULA akzeptieren, neu installieren …).

use crate::{
    auth::CurrentUser,
    error::ApiResult,
    routes::servers::{access, ServerRow},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    routing::get,
    Json, Router,
};
use nexo_common::template::{java_major, Template};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::LazyLock;
use uuid::Uuid;

/// Präfix der Systemmeldungen des Nodes (alt: NexoForge, neu: NexoraGamePanel – ältere Nodes laufen weiter).
const DAEMON: [&str; 2] = ["[NexoraGamePanel]", "[NexoForge]"];

pub fn router() -> Router<AppState> {
    Router::new().route("/api/servers/{id}/diagnose", get(diagnose))
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Finding {
    /// error | warn | info
    pub level: &'static str,
    pub title: String,
    pub text: String,
    /// Vorgeschlagene Lösung, die das Panel per Knopf ausführen kann.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Value>,
    /// Die genaue Meldung aus der Konsole, an der die Ursache erkannt wurde (unübersetzt).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

static CLASS_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"class file version (\d+)(?:\.\d+)?\), this version of the Java Runtime only recognizes class file versions up to (\d+)").unwrap());
static NEEDS_JAVA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)requires (?:at least )?Java (\d+)").unwrap());
static TOO_NEW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Unsupported class file major version (\d+)").unwrap());
static PLUGIN_LOAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"Could not load '(?:plugins[/\\])?([^']+\.jar)'"#).unwrap());
static PLUGIN_ENABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Error occurred while enabling ([\w\-.]+)").unwrap());
static MOD_ISSUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(incompatible mods? found|mod resolution (?:failed|encountered)|requires (?:any version|version [^ ]+) of ([\w\-.]+)|Missing or unsupported mandatory dependencies)").unwrap());
static WORLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(corrupt(ed)? (chunk|region|level)|Save is corrupted|Premade world not found|failed to load level|Exception reading .*region|level\.dat.*(corrupt|error))").unwrap());
static ERRORISH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\bERROR\b|Exception|FATAL|Error:|failed)").unwrap());
/// Die eigentliche Absturzmeldung (wichtiger als irgendeine Fehlerzeile davor).
static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(critical error|fatal error|unhandled exception|segmentation fault|exception in thread|caused by:|panicked at|assertion failed|\bSIG(SEGV|ABRT|BUS|ILL)\b)").unwrap());
/// Bekanntes Rauschen, das fast jedes Spiel ausgibt und nichts mit dem Absturz zu tun hat.
static NOISE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(cpufreq|ALSA lib|Read-only file system|Shader|UpdateInvalidPlatformTracking|SymGetSymFromAddr|setlocale|dbus|XDG_RUNTIME_DIR|OpenVR|OpenXR|DXVK|Vulkan|fixme:|ProtonFixes|Xalia|No displays available|steamclient|sdk(32|64)|Failed to init SDL|libGL)").unwrap());
static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07").unwrap());
static EXIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((Exit-Code|Signal) (\d+)\)").unwrap());
static NOT_FOUND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"entrypoint\.sh: line \d+: (\S+): (No such file or directory|command not found|Permission denied)").unwrap());
static GLIBC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"GLIBC_[\d.]+'? not found").unwrap());

/// Zeile für die Anzeige: Farbcodes raus, nicht endlos lang.
fn clip(l: &str) -> String {
    ANSI.replace_all(l, "").trim().chars().take(300).collect()
}

/// Analysiert die Zeilen des letzten Starts. `template`/`image` für passende Lösungsvorschläge.
pub fn analyze(lines: &[String], template: Option<&Template>, image: &str, crashed: bool, admin: bool) -> Vec<Finding> {
    // Nur der letzte Start zählt.
    let start = lines.iter().rposition(|l| DAEMON.iter().any(|d| l.contains(&format!("{d} Bereite Image")))).unwrap_or(0);
    let run = &lines[start..];
    let text = run.join("\n");
    let mut out = Vec::new();
    let ev = |needles: &[&str]| run.iter().rev().find(|l| needles.iter().any(|n| l.contains(n))).map(|l| clip(l));
    let rx = |r: &Regex| run.iter().rev().find(|l| r.is_match(l)).map(|l| clip(l));
    // Wie der letzte Start endete: (Exit-Code|Signal, Nummer).
    let exit = run.iter().rev().take(5).find(|l| DAEMON.iter().any(|d| l.contains(d)) && (l.contains("beendet") || l.contains("Start fehlgeschlagen")))
        .and_then(|l| EXIT.captures(l).map(|c| (c[1] == *"Signal", c[2].parse::<i32>().unwrap_or(-1))));
    let sig = |code: i32, signal: i32| crashed && matches!(exit, Some((false, c)) if c == code) || matches!(exit, Some((true, s)) if s == signal);
    let image_for_java = |major: u32| {
        template.and_then(|t| t.images.iter().find(|i| java_major(i).is_some_and(|m| m == major)).or_else(|| t.images.iter().find(|i| java_major(i).is_some_and(|m| m > major))))
    };
    let mut java_action = |needed: u32, title: &str, why: String| {
        let img = image_for_java(needed).filter(|i| i.image != image);
        out.push(Finding {
            level: "error",
            title: title.into(),
            text: format!("{why} {}", if img.is_some() { "Ein Klick stellt die passende Version ein – danach neu starten." } else { "Im Gem gibt es dafür kein passendes Image – bitte den Support fragen." }),
            action: img.map(|i| json!({ "kind": "set_image", "image": i.image, "label": format!("Auf {} umstellen", i.label) })),
            detail: ev(&["class file version", "requires Java", "requires at least Java"]),
        });
    };
    if let Some(c) = CLASS_VERSION.captures(&text) {
        let need: u32 = c[1].parse().unwrap_or(0);
        let have: u32 = c[2].parse().unwrap_or(0);
        if need > 44 {
            java_action(need - 44, "Java-Version zu alt", format!("Der Server braucht Java {}, eingestellt ist Java {}.", need - 44, have.saturating_sub(44)));
        }
    } else if let Some(c) = NEEDS_JAVA.captures(&text) {
        let need: u32 = c[1].parse().unwrap_or(0);
        if (8..=40).contains(&need) {
            java_action(need, "Java-Version zu alt", format!("Diese Spielversion braucht mindestens Java {need}."));
        }
    } else if TOO_NEW.is_match(&text) {
        // Alte Versionen (z. B. Minecraft 1.12 / Forge) laufen nicht auf ganz neuem Java.
        out.push(Finding {
            level: "error",
            title: "Java-Version zu neu".into(),
            text: "Dieses Spiel bzw. dieser Mod-Loader läuft nicht mit so neuem Java. Wähle unter „Startparameter“ eine ältere Java-Version (die empfohlene ist markiert).".into(),
            action: Some(json!({ "kind": "open", "tab": "startup", "label": "Java-Version wählen" })),
            detail: ev(&["Unsupported class file major version"]),
        });
    }
    if text.contains("You need to agree to the EULA") || text.contains("agree to the EULA in order to run") {
        let var = template.and_then(|t| t.variables.iter().find(|v| v.env.contains("EULA") && v.user_editable)).map(|v| v.env.clone());
        out.push(Finding {
            level: "error",
            title: "EULA nicht akzeptiert".into(),
            text: "Minecraft startet erst, wenn du die Lizenzbedingungen akzeptierst (https://aka.ms/MinecraftEULA).".into(),
            action: Some(match var {
                Some(env) => json!({ "kind": "set_variable", "env": env, "value": "true", "label": "EULA akzeptieren" }),
                None => json!({ "kind": "write_file", "path": "eula.txt", "content": "eula=true\n", "label": "EULA akzeptieren" }),
            }),
            detail: ev(&["agree to the EULA"]),
        });
    }
    let oom_kill = crashed && run.iter().rev().take(5).any(|l| l.contains("unerwartet beendet") && (l.contains("Exit-Code 137") || l.contains("Signal 9")));
    if text.contains("java.lang.OutOfMemoryError") || text.contains("Out of memory") || oom_kill {
        out.push(Finding {
            level: "error",
            title: "Arbeitsspeicher voll".into(),
            text: "Der Server hat mehr RAM gebraucht, als das Paket hat, und wurde beendet. Hilfe: weniger Plugins/Mods, kleinere Sichtweite (view-distance) – oder ein größeres Paket.".into(),
            action: None,
            detail: ev(&["OutOfMemoryError", "Out of memory", "Exit-Code 137", "Signal 9"]),
        });
    }
    // Neuere Spiele brauchen AVX/AVX2. Fehlt das in der VM (Proxmox-CPU-Typ kvm64/qemu64/x86-64-v2),
    // brechen sie mit SIGILL („Illegal instruction“) ab. Achtung: „(SIMD vectors?)“ schreibt die Unreal
    // Engine bei jedem Nullzeiger-Absturz – das ist KEIN Hinweis auf fehlendes AVX.
    if text.contains("Illegal instruction") || text.contains("requires AVX") || sig(132, 4) {
        out.push(Finding {
            level: "error",
            title: "Prozessor-Befehle fehlen (AVX)".into(),
            text: if admin {
                "Das Spiel braucht die Prozessor-Befehle AVX/AVX2, die VM dieses Nodes gibt sie aber nicht weiter (Proxmox-CPU-Typ z. B. „x86-64-v2-AES“, „kvm64“ oder „qemu64“). Lösung: In Proxmox unter Hardware → Prozessoren den Typ „host“ (oder „x86-64-v3“) einstellen und die VM komplett stoppen und wieder starten – ein Neustart von innen reicht nicht. Prüfen auf dem Node: grep -o -w 'avx\\|avx2' /proc/cpuinfo | sort -u"
            } else {
                "Das Spiel braucht Prozessor-Befehle (AVX/AVX2), die der Server-Rechner (Node) gerade nicht bereitstellt. An deiner Welt oder deinen Einstellungen liegt es nicht – bitte melde dich beim Support, dort lässt sich das beheben."
            }
            .into(),
            action: None,
            detail: ev(&["Illegal instruction", "requires AVX"]).or_else(|| ev(&["Signal 4", "Exit-Code 132"])),
        });
    }
    if let Some(c) = NOT_FOUND.captures(&text) {
        let (title, why) = match &c[2] {
            "command not found" => ("Befehl fehlt im Server-Image", if admin { "Die Startzeile ruft ein Programm auf, das im gewählten Image nicht installiert ist. Startzeile oder Image im Gem anpassen." } else { "Die Startzeile ruft ein Programm auf, das es auf dem Server nicht gibt. Bitte melde dich beim Support." }),
            "Permission denied" => ("Programmdatei nicht ausführbar", "Die Programmdatei des Spiels darf nicht gestartet werden (fehlende Ausführungsrechte). „Neu installieren“ stellt sie wieder her – Welten und Einstellungen bleiben erhalten."),
            _ => ("Programmdatei nicht gefunden", "Die Datei, mit der das Spiel gestartet wird, existiert nicht. Meist ist die Installation unvollständig oder das Spiel hat mit einem Update seine Ordner umbenannt. „Neu installieren“ lädt alles neu – Welten und Einstellungen bleiben erhalten."),
        };
        out.push(Finding {
            level: "error",
            title: title.into(),
            text: why.into(),
            action: (title != "Befehl fehlt im Server-Image").then(|| json!({ "kind": "reinstall", "label": "Neu installieren" })),
            detail: Some(format!("{}: {}", &c[1], &c[2])),
        });
    }
    if GLIBC.is_match(&text) {
        out.push(Finding {
            level: "error",
            title: "System-Bibliotheken zu alt".into(),
            text: "Das Spiel braucht eine neuere Version der System-Bibliothek glibc, als das eingestellte Image mitbringt. Unter „Startparameter“ ein neueres Image wählen – gibt es keins, bitte den Support fragen.".into(),
            action: Some(json!({ "kind": "open", "tab": "startup", "label": "Startparameter öffnen" })),
            detail: rx(&GLIBC),
        });
    }
    let steam = |t: &str, x: &str, d: Option<String>| Finding { level: "error", title: t.into(), text: x.into(), action: None, detail: d };
    if text.contains("No subscription") {
        out.push(steam("Steam: Spiel nicht frei herunterladbar", "Steam gibt die Serverdateien nur an ein Konto heraus, das das Spiel besitzt. Trage unter „Startparameter“ Steam-Benutzer und -Passwort eines solchen Kontos ein und installiere neu.", ev(&["No subscription"])));
    } else if text.contains("Invalid Password") || text.contains("Login Failure") || text.contains("Two-factor code mismatch") || text.contains("Invalid Login Auth Code") {
        out.push(steam("Steam-Anmeldung fehlgeschlagen", "Benutzername, Passwort oder Steam-Guard-Code stimmen nicht. Prüfe die Steam-Zugangsdaten unter „Startparameter“.", ev(&["Invalid Password", "Login Failure", "Two-factor", "Auth Code"])));
    } else if text.contains("Rate Limit Exceeded") {
        out.push(steam("Steam: zu viele Anmeldeversuche", "Steam hat weitere Anmeldungen vorübergehend gesperrt. Warte etwa 30 Minuten und versuche es dann erneut.", ev(&["Rate Limit Exceeded"])));
    } else if text.contains("Failed to install app") || text.contains("Missing configuration") || text.contains("Disk write failure") {
        out.push(steam("Steam-Download fehlgeschlagen", "Steam konnte die Serverdateien nicht vollständig laden – meist ein vorübergehendes Problem bei Steam. Einfach neu installieren bzw. neu starten; Welten bleiben erhalten.", ev(&["Failed to install app", "Missing configuration", "Disk write failure"])));
    }
    if text.contains("Could not resolve host") || text.contains("Temporary failure in name resolution") {
        out.push(Finding {
            level: "error",
            title: "Keine Internetverbindung".into(),
            text: "Der Server konnte eine Adresse im Internet nicht erreichen (Name nicht auflösbar). Ist die Adresse richtig, liegt es meist an einer kurzen Störung – später erneut versuchen.".into(),
            action: None,
            detail: ev(&["Could not resolve host", "Temporary failure in name resolution"]),
        });
    }
    if text.contains("FAILED TO BIND TO PORT") || text.contains("Address already in use") || text.contains("BindException") {
        out.push(Finding {
            level: "error",
            title: "Port belegt".into(),
            text: "Der Server (oder ein Plugin wie Dynmap/BlueMap/Votifier) will einen Port nutzen, der nicht frei ist bzw. nicht zu deinem Server gehört. Prüfe in der Konfiguration des Plugins den Port – oder frage nach einem zusätzlichen Port.".into(),
            action: None,
            detail: ev(&["FAILED TO BIND TO PORT", "Address already in use", "BindException"]),
        });
    }
    if text.contains("Unable to access jarfile") || text.contains("Invalid or corrupt jarfile") || text.contains("Could not find or load main class") {
        out.push(Finding {
            level: "error",
            title: "Server-Datei fehlt oder ist kaputt".into(),
            text: "Die Programmdatei des Servers ist nicht da oder beschädigt. „Neu installieren“ lädt sie neu – Welten und Einstellungen bleiben erhalten.".into(),
            action: Some(json!({ "kind": "reinstall", "label": "Neu installieren" })),
            detail: ev(&["Unable to access jarfile", "Invalid or corrupt jarfile", "Could not find or load main class"]),
        });
    }
    if text.contains("No space left on device") || text.contains("Speicherplatz voll") {
        out.push(Finding {
            level: "error",
            title: "Speicherplatz voll".into(),
            text: "Der Speicher deines Servers ist voll. Lösche alte Logs, Backups-Ordner von Plugins oder ungenutzte Welten.".into(),
            action: Some(json!({ "kind": "open", "tab": "files", "label": "Dateien öffnen" })),
            detail: ev(&["No space left on device", "Speicherplatz voll"]),
        });
    }
    if WORLD.is_match(&text) {
        out.push(Finding {
            level: "error",
            title: "Welt beschädigt".into(),
            text: "Die Welt-Dateien sind beschädigt (oft nach einem Absturz beim Speichern). Am sichersten: die Welt aus einem Backup wiederherstellen.".into(),
            action: Some(json!({ "kind": "open", "tab": "backups", "label": "Backups öffnen" })),
            detail: rx(&WORLD),
        });
    }
    let mut plugins: Vec<String> = PLUGIN_LOAD.captures_iter(&text).map(|c| c[1].to_string()).chain(PLUGIN_ENABLE.captures_iter(&text).map(|c| c[1].to_string())).collect();
    plugins.sort();
    plugins.dedup();
    if !plugins.is_empty() {
        out.push(Finding {
            level: "warn",
            title: format!("Plugin-Fehler: {}", plugins.iter().take(5).cloned().collect::<Vec<_>>().join(", ")),
            text: "Diese Plugins konnten nicht geladen werden. Meist passen sie nicht zur Serverversion oder brauchen ein weiteres Plugin. Aktualisiere oder entferne sie.".into(),
            action: Some(json!({ "kind": "open", "tab": "files", "path": "plugins", "label": "Plugins-Ordner öffnen" })),
            detail: rx(&PLUGIN_LOAD).or_else(|| rx(&PLUGIN_ENABLE)),
        });
    }
    let crash_after_mods = crashed && text.contains("LogSatisfactoryModLoader: Display: List of loaded mods") && (sig(139, 11) || text.contains("Critical error"));
    if crash_after_mods {
        let mods: Vec<String> = run.iter().filter_map(|l| l.split("LogSatisfactoryModLoader: Display: ").nth(1)).filter(|m| m.contains(": ") && !m.starts_with("List of")).map(clip).collect();
        let build = ev(&["LogInit: Build: "]).and_then(|l| l.split("Build: ").nth(1).map(str::to_string));
        out.push(Finding {
            level: "error",
            title: "Mods passen nicht zur Spielversion".into(),
            text: "Satisfactory stürzt direkt nach dem Laden der Mods ab. Fast immer gab es ein Spiel-Update und mindestens ein Mod (oder der Mod-Loader SML) ist dafür noch nicht angepasst. Lösung: im Ordner „FactoryGame/Mods“ die Mods auf eine Version für diese Spielversion aktualisieren – oder den Ordner zum Testen umbenennen (z. B. „Mods-aus“) und ohne Mods starten. Die Welt bleibt dabei erhalten.".into(),
            action: Some(json!({ "kind": "open", "tab": "files", "path": "FactoryGame/Mods", "label": "Mods-Ordner öffnen" })),
            detail: Some(format!("Spielversion: {}\nGeladene Mods: {}", build.unwrap_or_else(|| "?".into()), mods.join(", "))),
        });
    }
    if MOD_ISSUE.is_match(&text) && !crash_after_mods {
        out.push(Finding {
            level: "error",
            title: "Mods passen nicht zusammen".into(),
            text: "Mindestens ein Mod fehlt eine Abhängigkeit oder passt nicht zur Spiel-/Loader-Version. Die genaue Meldung steht in der Konsole direkt über dem Absturz.".into(),
            action: Some(json!({ "kind": "open", "tab": "files", "path": "mods", "label": "Mods-Ordner öffnen" })),
            detail: rx(&MOD_ISSUE),
        });
    }
    if out.is_empty() && crashed {
        let (title, why) = match exit {
            Some((false, 139)) | Some((true, 11)) | Some((false, 135)) | Some((true, 7)) => ("Absturz im Spielprogramm (Speicherzugriffsfehler)", "Das Spielprogramm selbst ist abgestürzt (SIGSEGV). Häufige Ursachen: ein Mod oder Plugin passt nicht zur Spielversion, Spieldateien sind beschädigt (dann hilft „Neu installieren“ – Welten bleiben erhalten) oder der Spielstand ist fehlerhaft."),
            Some((false, 134)) | Some((true, 6)) => ("Spiel hat sich selbst abgebrochen", "Das Spiel hat einen internen Fehler festgestellt und sich deshalb beendet (SIGABRT). Die entscheidende Meldung steht unten."),
            Some((false, 143)) | Some((true, 15)) => ("Server wurde von außen beendet", "Der Server hat ein Beenden-Signal bekommen, ohne dass im Panel gestoppt wurde – z. B. durch einen Neustart des Node-Rechners."),
            Some((false, 0)) => ("Spiel hat sich ohne Fehler beendet", "Das Spiel hat sich ordnungsgemäß beendet, obwohl niemand gestoppt hat. Meist fehlt eine Einstellung, Zustimmung oder Datei – die letzte Meldung des Spiels steht unten."),
            _ => ("Spiel mit Fehler beendet", "Das Spiel hat sich mit einem Fehlercode beendet. Die entscheidende Meldung steht unten."),
        };
        // Wichtigste Zeilen: die eigentliche Absturzmeldung, sonst die letzten echten Fehler, sonst die letzten Ausgaben.
        let game: Vec<&String> = run.iter().filter(|l| !DAEMON.iter().any(|d| l.starts_with(d)) && !NOISE.is_match(l) && !clip(l).is_empty()).collect();
        let pick = |f: &dyn Fn(&str) -> bool, n: usize| {
            let mut v: Vec<String> = game.iter().rev().filter(|l| f(l)).take(n).map(|l| clip(l)).collect();
            v.reverse();
            v
        };
        let mut lines = pick(&|l| KEY.is_match(l), 4);
        if lines.is_empty() {
            lines = pick(&|l| ERRORISH.is_match(l), 4);
        }
        if lines.is_empty() {
            lines = pick(&|_| true, 3);
        }
        if let Some((is_sig, n)) = exit {
            lines.push(if is_sig { format!("Signal {n}") } else { format!("Exit-Code {n}") });
        }
        out.push(Finding { level: "warn", title: title.into(), text: why.into(), action: None, detail: Some(lines.join("\n")) });
    }
    out
}

async fn diagnose(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row: ServerRow = access(&s, &user, id).await?.require("console")?;
    let lines: Vec<String> = s.node(row.node_id).await?.get(&format!("/api/servers/{id}/logs")).await?;
    let template: Option<Template> = match row.template_id {
        Some(t) => sqlx::query_as::<_, (Value,)>("SELECT data FROM templates WHERE id = $1").bind(t).fetch_optional(&s.db).await?.and_then(|(d,)| serde_json::from_value(d).ok()),
        None => None,
    };
    let crashed = lines.iter().rev().take(3).any(|l| DAEMON.iter().any(|d| l.contains(d)) && ["Server unerwartet beendet", "Start fehlgeschlagen", "Server hat sich von selbst beendet"].iter().any(|m| l.contains(m)));
    let findings = analyze(&lines, template.as_ref(), &row.image, crashed, user.is_admin);
    Ok(Json(json!({ "crashed": crashed, "findings": findings })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexo_common::template::{ImageOption, StopAction, Variable};

    fn tpl() -> Template {
        let j = |n: u32| ImageOption { label: format!("Java {n}"), image: format!("ghcr.io/pterodactyl/yolks:java_{n}") };
        Template {
            format: nexo_common::template::FORMAT.into(), name: "Paper".into(), description: String::new(), author: String::new(),
            images: vec![j(17), j(21), j(25)], startup: "java -jar server.jar".into(), stop: StopAction::Command("stop".into()), done_markers: vec![], config_files: vec![],
            install: None, update: None,
            variables: vec![Variable { name: "EULA".into(), description: String::new(), env: "MINECRAFT_EULA".into(), default: "false".into(), user_viewable: true, user_editable: true, rules: vec![], license: false, license_url: String::new(), license_install: false }],
            features: vec![], file_denylist: vec![], compat: None, icon: None, sleep: None, mods: None, workshop: None, split: None, min_memory_mb: None,
        }
    }
    fn lines(v: &[&str]) -> Vec<String> {
        let mut l = vec!["alt: Unable to access jarfile server.jar".to_string(), "[NexoraGamePanel] Bereite Image ghcr.io/pterodactyl/yolks:java_17 vor".to_string()];
        l.extend(v.iter().map(|s| s.to_string()));
        l
    }

    #[test]
    fn java_eula_oom_plugins() {
        let t = tpl();
        let f = analyze(&lines(&["Exception in thread \"main\" java.lang.UnsupportedClassVersionError: io/papermc/paperclip/Main has been compiled by a more recent version of the Java Runtime (class file version 65.0), this version of the Java Runtime only recognizes class file versions up to 61.0", "[NexoraGamePanel] Server unerwartet beendet (Exit-Code 1)"]), Some(&t), "ghcr.io/pterodactyl/yolks:java_17", true, false);
        assert_eq!(f.len(), 1, "nur der letzte Start zählt: {f:?}");
        assert_eq!(f[0].action.as_ref().unwrap()["image"], "ghcr.io/pterodactyl/yolks:java_21");
        let f = analyze(&lines(&["[ServerMain] You need to agree to the EULA in order to run the server. Go to eula.txt for more info."]), Some(&t), "x", true, false);
        assert_eq!(f[0].action.as_ref().unwrap()["kind"], "set_variable");
        let f = analyze(&lines(&["[NexoraGamePanel] Server unerwartet beendet (Exit-Code 137)"]), Some(&t), "x", true, false);
        assert_eq!(f[0].title, "Arbeitsspeicher voll");
        let f = analyze(&lines(&["[Server thread/ERROR]: Could not load 'plugins/OldPlugin.jar' in folder 'plugins'", "Error occurred while enabling Essentials v2.0 (Is it up to date?)"]), Some(&t), "x", false, false);
        assert!(f[0].title.contains("OldPlugin.jar") && f[0].title.contains("Essentials"), "{f:?}");
        let f = analyze(&lines(&["random", "[NexoForge] Server unerwartet beendet (Exit-Code 1)"]), Some(&t), "x", true, false);
        assert_eq!((f[0].title.as_str(), f[0].detail.as_deref()), ("Spiel mit Fehler beendet", Some("random\nExit-Code 1")));
        assert!(analyze(&lines(&["Done (3.2s)! For help, type \"help\""]), Some(&t), "x", false, false).is_empty());
    }

    #[test]
    fn precise_causes() {
        let t = tpl();
        // Satisfactory auf einer VM ohne AVX
        let sat = lines(&[
            "[63:63:20261119,170241.819323:ERROR file_io_posix.cc:145] open /sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq: No such file or directory (2)",
            "\x1b[33m[2026.11.19-16.02.42:827][ 0]LogUnixPlatformFile: Warning: open('/var/tmp/UECrashContext-43.xml', Flags=0x00080041) failed: errno=30 (Read-only file system)\x1b[0m",
            "[2026.11.19-16.02.42:837][ 0]LogCore: === Critical error: ===",
            "Unhandled Exception: SIGSEGV: unaligned memory access at address 0x0000000000000000 (SIMD vectors?)",
            "[2026.11.19-16.02.42:837][ 0]LogCore: Fatal error!",
            "[NexoraGamePanel] Server unerwartet beendet (Exit-Code 139)",
        ]);
        // „(SIMD vectors?)“ allein ist kein AVX-Problem, sondern ein gewöhnlicher Absturz
        let f = analyze(&sat, Some(&t), "x", true, false);
        assert_eq!(f[0].title, "Absturz im Spielprogramm (Speicherzugriffsfehler)", "{f:?}");
        assert!(f[0].detail.as_deref().unwrap().contains("Unhandled Exception: SIGSEGV"));
        // echtes AVX-Problem: SIGILL
        let ill = lines(&["Illegal instruction (core dumped)", "[NexoraGamePanel] Server unerwartet beendet (Exit-Code 132)"]);
        let f = analyze(&ill, Some(&t), "x", true, false);
        assert_eq!(f[0].title, "Prozessor-Befehle fehlen (AVX)");
        assert!(!f[0].text.contains("Proxmox"), "Kunde sieht keine Admin-Hinweise");
        assert!(analyze(&ill, Some(&t), "x", true, true)[0].text.contains("Proxmox"));
        // Satisfactory mit Mods nach einem Spiel-Update
        let modded = lines(&["LogInit: Build: ++FactoryGame+rel-main-1.2.6-CL-520140", "[..]LogSatisfactoryModLoader: Display: List of loaded mods:", "[..]LogSatisfactoryModLoader: Display: RefinedPower: 2026.3.28", "[..]LogSatisfactoryModLoader: Display: SML: 3.12.0", "Unhandled Exception: SIGSEGV: unaligned memory access at address 0x0000000000000000 (SIMD vectors?)", "[NexoraGamePanel] Server unerwartet beendet (Exit-Code 139)"]);
        let f = analyze(&modded, Some(&t), "x", true, false);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].title, "Mods passen nicht zur Spielversion");
        assert_eq!(f[0].detail.as_deref(), Some("Spielversion: ++FactoryGame+rel-main-1.2.6-CL-520140\nGeladene Mods: RefinedPower: 2026.3.28, SML: 3.12.0"));
        // Programmdatei fehlt
        let f = analyze(&lines(&["/entrypoint.sh: line 98: ./TSSGame/Binaries/Linux/TSSGameServer-Linux-Shipping: No such file or directory", "[NexoraGamePanel] Server unerwartet beendet (Exit-Code 127)"]), Some(&t), "x", true, false);
        assert_eq!(f[0].title, "Programmdatei nicht gefunden");
        assert_eq!(f[0].detail.as_deref(), Some("./TSSGame/Binaries/Linux/TSSGameServer-Linux-Shipping: No such file or directory"));
        assert_eq!(f[0].action.as_ref().unwrap()["kind"], "reinstall");
        // Unbekannter Absturz: Signal erklärt, Rauschen raus, Absturzmeldung als Detail
        let f = analyze(&lines(&["ALSA lib pcm.c:2722:(snd_pcm_open_noupdate) Unknown PCM default", "Loading world", "ERROR: something odd", "Segmentation fault (core dumped)", "[NexoraGamePanel] Server unerwartet beendet (Exit-Code 139)"]), Some(&t), "x", true, false);
        assert_eq!(f[0].title, "Absturz im Spielprogramm (Speicherzugriffsfehler)");
        assert_eq!(f[0].detail.as_deref(), Some("Segmentation fault (core dumped)\nExit-Code 139"));
        // Steam-Konto nötig
        let f = analyze(&lines(&["ERROR! Failed to install app '107410' (No subscription)"]), Some(&t), "x", true, false);
        assert_eq!(f[0].title, "Steam: Spiel nicht frei herunterladbar");
    }
}
