pub mod addons;
pub mod gamemods;
pub mod gemcatalog;
pub mod cms;
pub mod admin;
pub mod backups;
pub mod databases;
pub mod nodedb;
pub mod dbdump;
pub mod dbbackup;
pub mod diagnose;
pub mod gemswitch;
pub mod health;
pub mod schedules;
pub mod subusers;
pub mod join;
pub mod logshare;
pub mod migrate;
pub mod players;
pub mod ports;
pub mod privacy;
pub mod remote;
pub mod capacity;
pub mod cpu;
pub mod design;
pub mod search;
pub mod servers;
pub mod sleep;
pub mod split;
pub mod steam;
pub mod storage;
pub mod transfer;
pub mod trash;
pub mod update;
pub mod usage;
pub mod workshop;

use crate::error::{bad, ApiResult};
use nexo_common::template::Template;
use std::collections::BTreeMap;

/// Zeichen, mit denen sich in einer Shell Befehle anhängen, umleiten oder einschleusen lassen.
const SHELL_META: &[char] = &[';', '&', '|', '`', '$', '<', '>', '\\', '"', '\'', '\n', '\r'];

/// Prüft Variablenwerte gegen die Regeln der Vorlage (Laravel-Syntax aus Eggs:
/// `required|string|max:20`, `integer|min:1`, `in:a,b`, `boolean` …).
/// Liefert die vollständige Variablenliste (Standardwerte + Eingaben).
/// Für Werte, die der Aufrufer selbst schickt – unbekannte Variablen werden abgelehnt.
pub fn validate_variables(t: &Template, input: &BTreeMap<String, String>, admin: bool) -> ApiResult<BTreeMap<String, String>> {
    check_changes(t, input, admin)?;
    validate_stored(t, input)
}

/// Gesamtstand prüfen (gespeicherte Werte samt Änderungen) gegen die Regeln aller Gem-Variablen.
/// Gespeicherte Variablen, die das Gem nicht (mehr) kennt, werden übersprungen und bleiben
/// unverändert – „unbekannte Variable“ gibt es nur für Werte, die der Aufrufer selbst schickt
/// (siehe `check_changes`).
pub fn validate_stored(t: &Template, env: &BTreeMap<String, String>) -> ApiResult<BTreeMap<String, String>> {
    let mut out: BTreeMap<String, String> = t.variables.iter().map(|v| (v.env.clone(), v.default.clone())).collect();
    out.extend(env.iter().map(|(k, v)| (k.clone(), v.clone())));
    for var in &t.variables {
        let value = out.get(&var.env).map(String::as_str).unwrap_or("");
        // Lizenz noch nicht eingetragen: erlaubt (Server installiert schon, startet aber erst danach).
        if var.license && value.trim().is_empty() {
            check_rules(&var.name, value, &[])?;
            continue;
        }
        check_rules(&var.name, value, &var.rules)?;
    }
    Ok(out)
}

/// Nur die geänderten Werte prüfen: unbekannte Variable, Berechtigung, Shell-Zeichen. Die Regeln
/// (Pflicht, Format) prüft `validate_variables` am Gesamtstand – so kann ein API-Aufruf auch nur
/// einzelne Werte ändern (z. B. nur die Steam-Zugangsdaten).
pub fn check_changes(t: &Template, input: &BTreeMap<String, String>, admin: bool) -> ApiResult<()> {
    for (k, v) in input {
        let Some(var) = t.variables.iter().find(|x| &x.env == k) else {
            return Err(bad(format!("unbekannte Variable {k}")));
        };
        if !admin && !var.customer_editable() {
            return Err(bad(format!("{} darf nicht geändert werden", var.name)));
        }
        // Werte landen im Startbefehl, den Images per Shell auswerten (`sh -c`, `eval` in den
        // Yolks). Kunden dürfen deshalb keine Shell-Steuerzeichen setzen – sonst könnten sie
        // über eine Variable beliebige Programme statt des Spiels starten.
        // Ausnahme: Lizenz-Variablen, die im Startbefehl gar nicht vorkommen (z. B. Download-Link
        // mit „&“ in der Adresse, nur vom Installationsskript als Umgebungsvariable gelesen).
        let shell_safe_needed = !(var.license && !t.startup.contains(var.env.as_str()));
        if !admin && !shell_safe_needed && v.contains(['\n', '\r', '\0']) {
            return Err(bad(format!("{}: keine Zeilenumbrüche erlaubt", var.name)));
        }
        if !admin && shell_safe_needed {
            if let Some(c) = v.chars().find(|c| SHELL_META.contains(c)) {
                return Err(bad(format!("{}: das Zeichen „{c}“ ist nicht erlaubt", var.name)));
            }
        }
    }
    Ok(())
}

/// Pflicht-Passwörter ohne Standardwert (z. B. RCON- oder Admin-Passwort) beim Anlegen selbst
/// erzeugen, damit Server per API/Shop auch ohne diese Angabe angelegt werden können. Der Kunde
/// sieht und ändert sie unter „Startparameter“.
pub fn with_generated_passwords(t: &Template, input: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = input.clone();
    for v in t.variables.iter().filter(|v| !v.account_credential()) {
        let e = v.env.to_ascii_uppercase();
        let password = e.contains("PASS") || e.ends_with("_PW") || e == "PW" || e.contains("SECRET");
        let required = v.rules.iter().any(|r| r == "required");
        if password && required && v.default.is_empty() && out.get(&v.env).is_none_or(|x| x.is_empty()) {
            let max = v.rules.iter().find_map(|r| r.strip_prefix("max:")?.parse::<usize>().ok()).unwrap_or(16);
            out.insert(v.env.clone(), random_password(max.clamp(8, 16)));
        }
    }
    out
}

fn random_password(len: usize) -> String {
    use rand::Rng;
    // Ohne leicht verwechselbare Zeichen und ohne Shell-Sonderzeichen.
    const CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::rngs::OsRng;
    (0..len).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

fn check_rules(name: &str, value: &str, rules: &[String]) -> ApiResult<()> {
    if value.contains(['\n', '\r', '\0']) || value.len() > 4096 {
        return Err(bad(format!("{name}: ungültige Zeichen oder zu lang")));
    }
    if value.is_empty() {
        return if rules.iter().any(|r| r == "required") { Err(bad(format!("{name} ist Pflicht"))) } else { Ok(()) };
    }
    let numeric = rules.iter().any(|r| matches!(r.as_str(), "integer" | "numeric"));
    for rule in rules {
        let rule = rule.as_str();
        let (r, arg) = rule.split_once(':').unwrap_or((rule, ""));
        let ok = match r {
            "integer" => value.parse::<i64>().is_ok(),
            "numeric" => value.parse::<f64>().is_ok(),
            "boolean" => matches!(value, "0" | "1" | "true" | "false"),
            "max" | "min" => {
                let limit: f64 = arg.parse().unwrap_or(0.0);
                let actual = if numeric { value.parse::<f64>().unwrap_or(f64::NAN) } else { value.chars().count() as f64 };
                if r == "max" { actual <= limit } else { actual >= limit }
            }
            "between" => {
                let (a, b) = arg.split_once(',').unwrap_or(("0", "0"));
                let actual = if numeric { value.parse::<f64>().unwrap_or(f64::NAN) } else { value.chars().count() as f64 };
                actual >= a.parse().unwrap_or(0.0) && actual <= b.parse().unwrap_or(0.0)
            }
            "in" => arg.split(',').any(|o| o == value),
            "alpha_num" => value.chars().all(char::is_alphanumeric),
            "alpha_dash" => value.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'),
            "regex" => match php_regex(arg) {
                Some(re) => re.is_match(value),
                None => {
                    tracing::warn!("{name}: Regex {arg:?} wird nicht unterstützt und übersprungen");
                    true
                }
            },
            _ => true, // unbekannte Regeln werden nicht blockiert
        };
        if !ok {
            return Err(bad(format!("{name}: Regel „{rule}“ nicht erfüllt")));
        }
    }
    Ok(())
}

/// Wandelt eine PHP-Regex (`/muster/flags`) in eine Rust-Regex um.
fn php_regex(src: &str) -> Option<regex::Regex> {
    let delim = src.chars().next()?;
    let end = src.rfind(delim).filter(|&e| e > 0)?;
    let (pattern, flags) = (&src[delim.len_utf8()..end], &src[end + delim.len_utf8()..]);
    let inline: String = flags.chars().filter(|c| "imsx".contains(*c)).collect();
    let full = if inline.is_empty() { pattern.to_string() } else { format!("(?{inline}){pattern}") };
    regex::Regex::new(&full).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> Vec<String> {
        s.split('|').map(str::to_string).collect()
    }

    #[test]
    fn rules() {
        assert!(check_rules("v", "1.20.4", &r("required|string|max:20")).is_ok());
        assert!(check_rules("v", "", &r("required|string")).is_err());
        assert!(check_rules("v", "", &r("nullable|string")).is_ok());
        let gem: serde_json::Value = serde_json::from_str(include_str!("../../../../gems/palworld.json")).unwrap();
        let mut t: Template = serde_json::from_value(gem["gem"].clone()).unwrap();
        t.variables.push(nexo_common::template::Variable { env: "RCON_PASS".into(), name: "RCON".into(), description: String::new(), default: String::new(), user_viewable: true, user_editable: true, rules: vec!["required".into(), "string".into(), "max:12".into()], license: false, license_url: String::new(), license_install: false });
        let env = with_generated_passwords(&t, &BTreeMap::new());
        assert_eq!(env["RCON_PASS"].len(), 12);
        assert!(validate_variables(&t, &env, true).is_ok());
        let given: BTreeMap<String, String> = [("RCON_PASS".to_string(), "eigenes".to_string())].into();
        assert_eq!(with_generated_passwords(&t, &given)["RCON_PASS"], "eigenes");
        assert!(check_rules("v", "abc", &r("integer")).is_err());
        assert!(check_rules("v", "25", &r("integer|min:1|max:20")).is_err());
        assert!(check_rules("v", "b", &r("in:a,b")).is_ok());
        assert!(check_rules("v", "x\ny", &r("string")).is_err());
    }

    #[test]
    fn customers_cannot_inject_shell_commands() {
        let t: Template = serde_json::from_value(serde_json::json!({
            "format": "nexoforge/v1", "name": "t", "startup": "java -jar {{JAR}}", "images": [], "stop": { "type": "command", "value": "stop" },
            "variables": [{ "name": "Jar", "env": "JAR", "default": "server.jar", "user_viewable": true, "user_editable": true, "rules": ["required", "string"] }]
        }))
        .unwrap();
        let one = |v: &str| BTreeMap::from([("JAR".to_string(), v.to_string())]);
        assert!(validate_variables(&t, &one("paper-1.21.jar"), false).is_ok());
        assert!(validate_variables(&t, &one("Server (EU) #1"), false).is_ok());
        for evil in ["x.jar; ./miner", "x.jar && wget a", "$(curl x)", "`id`", "a | sh", "a > /tmp/x", "'", "\\"] {
            assert!(validate_variables(&t, &one(evil), false).is_err(), "{evil}");
        }
        // Admins (und Admin-API-Schlüssel) dürfen weiterhin alles setzen.
        assert!(validate_variables(&t, &one("x.jar --opt=$X"), true).is_ok());
    }

    #[test]
    fn unknown_stored_variables_are_skipped() {
        let t: Template = serde_json::from_value(serde_json::json!({
            "format": "nexoforge/v1", "name": "t", "startup": "java -jar {{JAR}}", "images": [], "stop": { "type": "command", "value": "stop" },
            "variables": [{ "name": "Jar", "env": "JAR", "default": "server.jar", "user_viewable": true, "user_editable": true, "rules": ["required", "string"] }]
        }))
        .unwrap();
        // Gespeicherter Stand mit Variablen, die das Gem nicht kennt (z. B. AUTO_UPDATE von früher):
        // werden beim Prüfen übersprungen und bleiben unverändert.
        let env = BTreeMap::from([("JAR".to_string(), "paper.jar".to_string()), ("AUTO_UPDATE".to_string(), "0".to_string()), ("ALT".to_string(), "x; y".to_string())]);
        let out = validate_stored(&t, &env).unwrap();
        assert_eq!((out["JAR"].as_str(), out["AUTO_UPDATE"].as_str(), out["ALT"].as_str()), ("paper.jar", "0", "x; y"));
        // Regeln der Gem-Variablen gelten weiter.
        assert!(validate_stored(&t, &BTreeMap::from([("JAR".to_string(), String::new())])).is_err());
        // Schickt der Aufrufer selbst eine unbekannte Variable, gibt es die Fehlermeldung – auch für AUTO_UPDATE.
        for k in ["AUTO_UPDATE", "FOO"] {
            let e = check_changes(&t, &BTreeMap::from([(k.to_string(), "1".to_string())]), true).unwrap_err();
            assert!(format!("{e:?}").contains("unbekannte Variable"), "{k}");
        }
    }

    #[test]
    fn regex_rules_from_eggs() {
        let jar = vec!["required".to_string(), r"regex:/^([\w\d._-]+)(\.jar)$/".to_string()];
        assert!(check_rules("jar", "server.jar", &jar).is_ok());
        assert!(check_rules("jar", "server.jar; rm -rf /", &jar).is_err());
        assert!(check_rules("jar", "x", &jar).is_err());
        // Regex mit | (nur als Liste möglich) und Flag i
        let alt = vec![r"regex:/^(vanilla|forge)$/i".to_string()];
        assert!(check_rules("t", "FORGE", &alt).is_ok());
        assert!(check_rules("t", "fabric", &alt).is_err());
    }
}
