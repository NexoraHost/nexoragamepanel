//! Steam Workshop: Mods per SteamCMD in den Serverordner laden.
//!
//! Läuft wie eine Installation im abgeschotteten Installer-Container (root nur im Container,
//! nur der Serverordner ist eingebunden). Alle Mods werden in einer SteamCMD-Sitzung geladen;
//! was fehlschlägt, wird bis zu dreimal erneut versucht. Danach wandert jeder Mod in seinen
//! Zielordner (z. B. `@cba_a3` oder `mods/123456`) – optional klein geschrieben (Arma/DayZ unter
//! Linux) und mit Kopie der Schlüsseldateien (`*.bikey`).

use crate::server::{Manager, ScriptKind, Server, State};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Installer-Image mit allem, was SteamCMD braucht (32-Bit-Bibliotheken, curl, tar).
const IMAGE: &str = "ghcr.io/parkervcp/installers:debian";
const MAX_ITEMS: usize = 200;
/// Ergebnisdatei im Arbeitsordner (vom Skript geschrieben, vom Node gelesen und gelöscht).
const RESULT: &str = ".nexo-workshop/result.txt";

#[derive(Deserialize)]
pub struct WorkshopJob {
    pub app_id: u32,
    /// Mit STEAM_USER/STEAM_PASS des Servers statt anonym
    #[serde(default)]
    pub login: bool,
    pub items: Vec<Item>,
    #[serde(default)]
    pub lowercase: bool,
    #[serde(default)]
    pub keys_dir: String,
    /// Erwartete Größe aller Mods (vom Panel aus der Steam-API) – wird vorab geprüft.
    #[serde(default)]
    pub bytes: u64,
}

#[derive(Deserialize)]
pub struct Item {
    pub id: u64,
    pub target: String,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct ItemResult {
    pub id: u64,
    pub ok: bool,
    pub bytes: u64,
}

const SCRIPT: &str = r#"#!/bin/bash
# NexoraGamePanel – Steam-Workshop-Mods laden
set -u
cd /mnt/server || exit 1
SC=/mnt/server/steamcmd
W=/mnt/server/.nexo-workshop
RES=$W/result.txt
mkdir -p "$W"
: > "$RES"
if [ ! -x "$SC/steamcmd.sh" ]; then
  echo "SteamCMD wird geladen …"
  mkdir -p "$SC"
  for t in 1 2 3; do
    curl -fsSL https://steamcdn-a.akamaihd.net/client/installer/steamcmd_linux.tar.gz | tar -xz -C "$SC" && break
    sleep 5
  done
fi
[ -x "$SC/steamcmd.sh" ] || { echo "SteamCMD konnte nicht geladen werden"; exit 1; }
if [ "${NEXO_WS_LOGIN:-0}" = 1 ]; then
  if [ -z "${STEAM_USER:-}" ] || [ "$STEAM_USER" = anonymous ]; then
    echo "Für dieses Spiel braucht der Workshop ein Steam-Konto: bitte STEAM_USER und STEAM_PASS in den Startparametern eintragen"
    exit 1
  fi
  LOGIN=(+login "$STEAM_USER" "${STEAM_PASS:-}")
else
  LOGIN=(+login anonymous)
fi
CONTENT="$W/steamapps/workshop/content/$NEXO_WS_APP"
# Jeder Lauf beginnt leer: Reste eines früheren Laufs lassen SteamCMD sonst mit
# „I/O Operation Failed“ scheitern (die Inhalte werden unten ohnehin verschoben).
rm -rf "$W/steamapps"
pending=""
while read -r id dst; do [ -n "${id:-}" ] && pending="$pending $id"; done <<< "$NEXO_WS_ITEMS"
for try in 1 2 3; do
  [ -z "${pending// /}" ] && break
  args=()
  for id in $pending; do args+=(+workshop_download_item "$NEXO_WS_APP" "$id" validate); done
  echo "Lade Workshop-Inhalte (Versuch $try):$pending"
  HOME=/tmp "$SC/steamcmd.sh" +force_install_dir "$W" "${LOGIN[@]}" "${args[@]}" +quit
  still=""
  for id in $pending; do
    if [ -d "$CONTENT/$id" ] && [ -n "$(ls -A "$CONTENT/$id" 2>/dev/null)" ]; then :; else still="$still $id"; fi
  done
  pending="$still"
  if [ -n "${pending// /}" ] && [ "$try" -lt 3 ]; then sleep 5; fi
done
while read -r id dst; do
  [ -z "${id:-}" ] && continue
  src="$CONTENT/$id"
  if [ -d "$src" ] && [ -n "$(ls -A "$src" 2>/dev/null)" ]; then
    rm -rf "/mnt/server/$dst"
    mkdir -p "$(dirname "/mnt/server/$dst")"
    mv "$src" "/mnt/server/$dst"
    if [ "${NEXO_WS_LOWER:-0}" = 1 ]; then
      find "/mnt/server/$dst" -depth -mindepth 1 | while IFS= read -r f; do
        b=${f##*/}; l=$(printf '%s' "$b" | tr '[:upper:]' '[:lower:]')
        [ "$b" != "$l" ] && mv -f "$f" "${f%/*}/$l"
      done
    fi
    if [ -n "${NEXO_WS_KEYS:-}" ]; then
      mkdir -p "/mnt/server/$NEXO_WS_KEYS"
      find "/mnt/server/$dst" -type f -iname '*.bikey' -exec cp -f {} "/mnt/server/$NEXO_WS_KEYS/" \;
    fi
    size=$(du -sb "/mnt/server/$dst" | cut -f1)
    echo "OK $id $size" >> "$RES"
    echo "✓ $id → $dst"
  else
    echo "FAIL $id 0" >> "$RES"
    echo "✗ $id konnte nicht geladen werden (Link prüfen – manche Spiele erlauben den Workshop nur mit Steam-Konto)"
  fi
done <<< "$NEXO_WS_ITEMS"
rm -rf "$W/steamapps"
exit 0
"#;

/// Relativer Pfad im Serverordner aus sicheren Zeichen (keine Leerzeichen, kein `..`).
pub fn rel_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 200
        && !p.starts_with('/')
        && p.split('/').all(|x| !x.is_empty() && x != "." && x != "..")
        && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.@/".contains(&b))
}

fn validate(job: &WorkshopJob) -> Result<()> {
    if job.app_id == 0 || job.items.is_empty() || job.items.len() > MAX_ITEMS {
        bail!("1–{MAX_ITEMS} Workshop-Inhalte je Auftrag");
    }
    let mut seen = std::collections::HashSet::new();
    for i in &job.items {
        if i.id == 0 || !rel_ok(&i.target) || !seen.insert(i.target.as_str()) {
            bail!("ungültiger Workshop-Auftrag ({} → {})", i.id, i.target);
        }
        // Nie Ordner überschreiben, die SteamCMD oder der Arbeitsordner selbst brauchen.
        let top = i.target.split('/').next().unwrap_or_default();
        if top == "steamcmd" || top == ".nexo-workshop" {
            bail!("Zielordner {} ist reserviert", i.target);
        }
    }
    if !job.keys_dir.is_empty() && !rel_ok(&job.keys_dir) {
        bail!("ungültiger Schlüssel-Ordner");
    }
    Ok(())
}

fn parse_result(text: &str) -> Vec<ItemResult> {
    text.lines()
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            let ok = match p.next()? {
                "OK" => true,
                "FAIL" => false,
                _ => return None,
            };
            let id = p.next()?.parse().ok()?;
            let bytes = p.next().and_then(|b| b.parse().ok()).unwrap_or(0);
            Some(ItemResult { id, ok, bytes })
        })
        .collect()
}

impl Manager {
    /// Workshop-Mods laden (Server muss gestoppt sein). Liefert je Mod, ob er geladen wurde.
    pub async fn workshop(self: &Arc<Self>, server: Arc<Server>, job: WorkshopJob) -> Result<Vec<ItemResult>> {
        validate(&job)?;
        let id = server.spec().await.id;
        self.check_space(id, job.bytes).await?;
        let _lock = server.power.lock().await;
        if server.state() != State::Offline {
            bail!("Bitte den Server zuerst stoppen");
        }
        server.set_state(State::Installing);
        server.daemon_msg(format!("Steam Workshop: lade {} Inhalt(e) …", job.items.len()));
        let spec = server.spec().await;
        let script = nexo_common::template::InstallScript { image: IMAGE.into(), entrypoint: "bash".into(), script: SCRIPT.into() };
        let mut env = BTreeMap::new();
        env.insert("NEXO_WS_APP".into(), job.app_id.to_string());
        env.insert("NEXO_WS_ITEMS".into(), job.items.iter().map(|i| format!("{} {}\n", i.id, i.target)).collect::<String>());
        env.insert("NEXO_WS_LOWER".into(), if job.lowercase { "1" } else { "0" }.into());
        env.insert("NEXO_WS_KEYS".into(), job.keys_dir.clone());
        env.insert("NEXO_WS_LOGIN".into(), if job.login { "1" } else { "0" }.into());
        let run = self.run_script_kind(&server, &spec, &script, ScriptKind::Workshop, env).await;
        server.set_state(State::Offline);
        run?;
        let root = self.safe_root(&spec);
        let results = tokio::task::spawn_blocking(move || -> Result<Vec<ItemResult>> {
            let text = root.read_optional(RESULT, 64 * 1024)?.unwrap_or_default();
            let _ = root.remove_file(RESULT);
            Ok(parse_result(&String::from_utf8_lossy(&text)))
        })
        .await??;
        let ok = results.iter().filter(|r| r.ok).count();
        server.daemon_msg(format!("Steam Workshop: {ok} von {} geladen", job.items.len()));
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_targets() {
        assert!(rel_ok("@cba_a3") && rel_ok("mods/123") && rel_ok("garrysmod/addons/ws_1"));
        assert!(!rel_ok("../etc") && !rel_ok("/abs") && !rel_ok("a b") && !rel_ok("a//b") && !rel_ok("x/$(id)"));
        let job = |t: &str| WorkshopJob { app_id: 107410, login: false, items: vec![Item { id: 1, target: t.into() }], lowercase: false, keys_dir: String::new(), bytes: 0 };
        assert!(validate(&job("@mod")).is_ok());
        assert!(validate(&job("steamcmd/x")).is_err());
        assert!(validate(&job(".nexo-workshop")).is_err());
    }

    #[test]
    fn parses_results() {
        let r = parse_result("OK 450814997 1234\nFAIL 2 0\njunk\n");
        assert_eq!(r, vec![ItemResult { id: 450814997, ok: true, bytes: 1234 }, ItemResult { id: 2, ok: false, bytes: 0 }]);
    }
}
