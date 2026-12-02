//! Passt Konfigurationsdateien eines Servers vor dem Start an (Ports, IP, Speicher …).
//! Kompatibel zu den `config.files`-Parsern aus Pterodactyl-Eggs.

use crate::files::SafeRoot;
use anyhow::{bail, Result};
use nexo_common::template::{render_placeholders, ConfigFile};
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_CONFIG_BYTES: u64 = 8 * 1024 * 1024;

pub struct Context<'a> {
    pub ip: &'a str,
    pub port: u16,
    pub memory_mb: u64,
    pub env: &'a BTreeMap<String, String>,
}

impl Context<'_> {
    fn lookup(&self, key: &str) -> Option<String> {
        match key {
            "server.build.default.port" => Some(self.port.to_string()),
            "server.build.default.ip" => Some(self.ip.to_string()),
            "server.build.memory" => Some(self.memory_mb.to_string()),
            "config.docker.interface" | "config.docker.network.interface" => {
                Some("127.0.0.1".into())
            }
            k => {
                let var = k
                    .strip_prefix("server.build.env.")
                    .or_else(|| k.strip_prefix("env."))
                    .unwrap_or(k);
                self.env.get(var).cloned()
            }
        }
    }

    fn render(&self, v: &Value) -> Option<String> {
        match v {
            Value::String(s) => Some(render_placeholders(s, |k| self.lookup(k))),
            Value::Number(_) | Value::Bool(_) => Some(v.to_string()),
            _ => None,
        }
    }
}

/// Wendet alle Config-Dateien an. Fehler einzelner Dateien werden geloggt, nicht abgebrochen.
pub fn apply_all(root: &SafeRoot, files: &[ConfigFile], ctx: &Context) -> Vec<String> {
    let mut errors = Vec::new();
    for f in files {
        if let Err(e) = apply(root, f, ctx) {
            errors.push(format!("{}: {e:#}", f.path));
        }
    }
    errors
}

fn apply(root: &SafeRoot, file: &ConfigFile, ctx: &Context) -> Result<()> {
    let existing = root.read_optional(&file.path, MAX_CONFIG_BYTES)?;
    let content = String::from_utf8_lossy(existing.as_deref().unwrap_or_default()).into_owned();
    let updated = match file.parser.as_str() {
        "properties" => kv_lines(&content, file, ctx, "="),
        "ini" => ini(&content, file, ctx),
        "file" => {
            if existing.is_none() {
                return Ok(());
            }
            plain_file(&content, file, ctx)
        }
        "json" => {
            let mut doc: Value = if content.trim().is_empty() {
                Value::Object(Default::default())
            } else {
                serde_json::from_str(&content)?
            };
            set_paths(&mut doc, file, ctx);
            serde_json::to_string_pretty(&doc)?
        }
        "yaml" | "yml" => {
            let mut doc: Value = if content.trim().is_empty() {
                Value::Object(Default::default())
            } else {
                serde_yaml::from_str(&content)?
            };
            set_paths(&mut doc, file, ctx);
            serde_yaml::to_string(&doc)?
        }
        other => bail!("Parser {other:?} wird noch nicht unterstützt"),
    };
    if existing.as_deref() != Some(updated.as_bytes()) {
        root.write(&file.path, updated.as_bytes())?;
    }
    Ok(())
}

/// `key=value`-Zeilen ersetzen bzw. anhängen (properties).
fn kv_lines(content: &str, file: &ConfigFile, ctx: &Context, sep: &str) -> String {
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    for (key, value) in &file.find {
        let Some(value) = ctx.render(value) else {
            continue;
        };
        let mut found = false;
        for line in lines.iter_mut() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') || trimmed.starts_with('!') {
                continue;
            }
            if let Some((k, _)) = trimmed.split_once(sep) {
                if k.trim() == key {
                    *line = format!("{key}{sep}{value}");
                    found = true;
                }
            }
        }
        if !found {
            lines.push(format!("{key}{sep}{value}"));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn ini(content: &str, file: &ConfigFile, ctx: &Context) -> String {
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    for (full_key, value) in &file.find {
        let Some(value) = ctx.render(value) else {
            continue;
        };
        let (section, key) = match full_key.split_once('.') {
            Some((s, k)) => (Some(s), k),
            None => (None, full_key.as_str()),
        };
        let mut current: Option<String> = None;
        let mut section_end = if section.is_none() {
            Some(
                lines
                    .iter()
                    .position(|l| l.trim_start().starts_with('['))
                    .unwrap_or(lines.len()),
            )
        } else {
            None
        };
        let mut found = false;
        for (i, line) in lines.iter_mut().enumerate() {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') {
                if current.as_deref() == section && section.is_some() {
                    section_end = Some(i);
                }
                current = Some(t[1..t.len() - 1].to_string());
                continue;
            }
            if current.as_deref() == section {
                if let Some((k, _)) = t.split_once('=') {
                    if k.trim() == key {
                        *line = format!("{key}={value}");
                        found = true;
                    }
                }
            }
        }
        if !found {
            match (section, section_end) {
                (_, Some(end)) => lines.insert(end, format!("{key}={value}")),
                (Some(s), None) if current.as_deref() == Some(s) => {
                    lines.push(format!("{key}={value}"))
                }
                (Some(s), None) => {
                    lines.push(format!("[{s}]"));
                    lines.push(format!("{key}={value}"));
                }
                (None, None) => lines.push(format!("{key}={value}")),
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Zeilen, die mit dem Suchbegriff beginnen, komplett ersetzen.
fn plain_file(content: &str, file: &ConfigFile, ctx: &Context) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in content.lines() {
        let mut replaced = None;
        for (key, value) in &file.find {
            if line.starts_with(key.as_str()) {
                replaced = ctx.render(value);
            }
        }
        out.push(replaced.unwrap_or_else(|| line.to_string()));
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// Setzt Werte über Punkt-Pfade (`a.b.c`); `*` passt auf alle Schlüssel bzw. Array-Elemente.
fn set_paths(doc: &mut Value, file: &ConfigFile, ctx: &Context) {
    for (path, value) in &file.find {
        let Some(rendered) = ctx.render(value) else {
            continue;
        };
        let typed = typed_value(&rendered);
        let parts: Vec<&str> = path.split('.').collect();
        set_path(doc, &parts, &typed);
    }
}

fn set_path(node: &mut Value, parts: &[&str], value: &Value) {
    let Some((head, rest)) = parts.split_first() else {
        *node = value.clone();
        return;
    };
    if *head == "*" {
        match node {
            Value::Object(map) => map.values_mut().for_each(|v| set_path(v, rest, value)),
            Value::Array(arr) => arr.iter_mut().for_each(|v| set_path(v, rest, value)),
            _ => {}
        }
        return;
    }
    if let (Value::Array(arr), Ok(idx)) = (&mut *node, head.parse::<usize>()) {
        if let Some(child) = arr.get_mut(idx) {
            set_path(child, rest, value);
        }
        return;
    }
    if !node.is_object() {
        *node = Value::Object(Default::default());
    }
    let child = node
        .as_object_mut()
        .unwrap()
        .entry(head.to_string())
        .or_insert(Value::Null);
    set_path(child, rest, value);
}

fn typed_value(s: &str) -> Value {
    if let Ok(i) = s.parse::<i64>() {
        return Value::from(i);
    }
    if let Ok(f) = s.parse::<f64>() {
        if s.contains('.') {
            return Value::from(f);
        }
    }
    match s {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => Value::String(s.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cf(parser: &str, find: Value) -> ConfigFile {
        ConfigFile {
            path: "x".into(),
            parser: parser.into(),
            find: find.as_object().unwrap().clone(),
        }
    }

    fn ctx(env: &BTreeMap<String, String>) -> Context<'_> {
        Context {
            ip: "0.0.0.0",
            port: 25565,
            memory_mb: 2048,
            env,
        }
    }

    #[test]
    fn properties_replace_and_append() {
        let env = BTreeMap::new();
        let f = cf(
            "properties",
            json!({"server-port": "{{server.build.default.port}}", "server-ip": "0.0.0.0", "motd": "hi"}),
        );
        let out = kv_lines("#c\nserver-port=1\nmotd=old\n", &f, &ctx(&env), "=");
        assert!(out.contains("server-port=25565"));
        assert!(out.contains("motd=hi"));
        assert!(out.contains("server-ip=0.0.0.0"));
        assert!(out.starts_with("#c\n"));
    }

    #[test]
    fn yaml_dot_paths_and_wildcards() {
        let env = BTreeMap::from([("QUERY".to_string(), "true".to_string())]);
        let f = cf(
            "yaml",
            json!({"listeners.*.host": "0.0.0.0:{{server.build.default.port}}", "query.enabled": "{{env.QUERY}}"}),
        );
        let mut doc: Value =
            serde_yaml::from_str("listeners:\n- host: 0.0.0.0:1\n- host: 0.0.0.0:2\n").unwrap();
        set_paths(&mut doc, &f, &ctx(&env));
        assert_eq!(doc["listeners"][1]["host"], "0.0.0.0:25565");
        assert_eq!(doc["query"]["enabled"], true);
    }

    #[test]
    fn ini_sections() {
        let env = BTreeMap::new();
        let f = cf(
            "ini",
            json!({"Server.Port": "{{server.build.default.port}}", "Other.Key": "v"}),
        );
        let out = ini("[Server]\nPort=1\nName=a\n", &f, &ctx(&env));
        assert_eq!(out, "[Server]\nPort=25565\nName=a\n[Other]\nKey=v\n");
    }
}
