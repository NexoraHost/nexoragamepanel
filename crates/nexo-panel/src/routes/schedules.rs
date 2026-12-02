//! Zeitpläne: zu festen Zeiten Befehle senden, starten/stoppen/neu starten oder Backups anlegen –
//! z. B. „täglich 4 Uhr Neustart mit Ansage 5 Minuten vorher“.
//!
//! Zeiten als Cron-Ausdruck (Minute Stunde Tag Monat Wochentag) in der Zeitzone des Panel-Servers.

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    routes::servers::{access, ServerRow},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDateTime, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

const MAX_SCHEDULES: i64 = 20;
const MAX_TASKS: usize = 20;
const MAX_DELAY: u32 = 3600;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/servers/{id}/schedules", get(list).post(create))
        .route("/api/servers/{id}/schedules/{sid}", put(update).delete(remove))
        .route("/api/servers/{id}/schedules/{sid}/run", post(run_now))
        .route("/api/schedules/preview", post(preview))
}

// ---------------- Cron ----------------

/// Cron-Ausdruck mit 5 Feldern: `*`, Zahlen, Listen `1,15`, Bereiche `1-5`, Schritte `*/15`, `0-30/10`.
#[derive(Debug, Clone)]
pub struct Cron {
    min: Vec<bool>,
    hour: Vec<bool>,
    dom: Vec<bool>,
    mon: Vec<bool>,
    dow: Vec<bool>,
    dom_any: bool,
    dow_any: bool,
}

fn field(spec: &str, lo: u32, hi: u32, name: &str) -> Result<Vec<bool>, String> {
    let mut set = vec![false; hi as usize + 1];
    let err = || format!("{name}: „{spec}“ ungültig (erlaubt {lo}–{hi}, *, Listen, Bereiche, Schritte)");
    for part in spec.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().map_err(|_| err())?),
            None => (part, 1),
        };
        if step == 0 {
            return Err(err());
        }
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().map_err(|_| err())?, b.parse().map_err(|_| err())?)
        } else {
            let v: u32 = range.parse().map_err(|_| err())?;
            (v, if part.contains('/') { hi } else { v })
        };
        if a < lo || b > hi || a > b {
            return Err(err());
        }
        let mut v = a;
        while v <= b {
            set[v as usize] = true;
            v += step;
        }
    }
    Ok(set)
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Self, String> {
        let f: Vec<&str> = expr.split_whitespace().collect();
        if f.len() != 5 || expr.len() > 100 {
            return Err("Zeitangabe braucht 5 Felder: Minute Stunde Tag Monat Wochentag".into());
        }
        let mut dow = field(f[4], 0, 7, "Wochentag")?;
        if dow[7] {
            dow[0] = true; // 7 = Sonntag
        }
        dow.truncate(7);
        Ok(Self {
            min: field(f[0], 0, 59, "Minute")?,
            hour: field(f[1], 0, 23, "Stunde")?,
            dom: field(f[2], 1, 31, "Tag")?,
            mon: field(f[3], 1, 12, "Monat")?,
            dow,
            dom_any: f[2] == "*",
            dow_any: f[4] == "*",
        })
    }

    fn day_matches(&self, t: &NaiveDateTime) -> bool {
        let dom = self.dom[t.day() as usize];
        let dow = self.dow[t.weekday().num_days_from_sunday() as usize];
        // Wie klassisches cron: sind Tag UND Wochentag eingeschränkt, reicht eines von beiden.
        match (self.dom_any, self.dow_any) {
            (true, true) => true,
            (true, false) => dow,
            (false, true) => dom,
            (false, false) => dom || dow,
        }
    }

    /// Nächster Zeitpunkt nach `after` (Ortszeit des Panels).
    pub fn next_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let local = after.with_timezone(&Local).naive_local();
        let mut t = local.with_second(0)?.with_nanosecond(0)? + Duration::minutes(1);
        let end = t + Duration::days(370);
        while t < end {
            if !self.mon[t.month() as usize] || !self.day_matches(&t) {
                t = (t.date() + Duration::days(1)).and_hms_opt(0, 0, 0)?;
                continue;
            }
            if !self.hour[t.hour() as usize] {
                t = t.with_minute(0)? + Duration::hours(1);
                continue;
            }
            if self.min[t.minute() as usize] {
                // Zeitumstellung: nicht existierende Zeiten überspringen, doppelte einmal ausführen.
                if let Some(dt) = Local.from_local_datetime(&t).earliest() {
                    return Some(dt.with_timezone(&Utc));
                }
            }
            t += Duration::minutes(1);
        }
        None
    }
}

// ---------------- Aufgaben ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    /// command | power | backup
    pub action: String,
    #[serde(default)]
    pub payload: String,
    /// Wartezeit vor dieser Aufgabe (Sekunden)
    #[serde(default)]
    pub delay_secs: u32,
}

#[derive(Deserialize)]
struct ScheduleReq {
    name: String,
    cron: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    only_online: bool,
    tasks: Vec<Task>,
}

fn yes() -> bool {
    true
}

/// Prüft den Zeitplan. Wer Aufgaben anlegt, braucht auch deren Rechte (sonst könnte ein
/// Unterbenutzer mit „Zeitpläne“ z. B. Befehle senden, ohne das Konsolen-Recht zu haben).
fn validate(req: &ScheduleReq, can: impl Fn(&str) -> bool) -> ApiResult<Cron> {
    if req.name.trim().is_empty() || req.name.chars().count() > 100 {
        return Err(bad("Name: 1–100 Zeichen"));
    }
    let cron = Cron::parse(&req.cron).map_err(|e| bad(&e))?;
    if req.tasks.is_empty() || req.tasks.len() > MAX_TASKS {
        return Err(bad(format!("1 bis {MAX_TASKS} Aufgaben")));
    }
    for (i, t) in req.tasks.iter().enumerate() {
        let n = i + 1;
        if t.delay_secs > MAX_DELAY {
            return Err(bad(format!("Aufgabe {n}: höchstens 60 Minuten warten")));
        }
        match t.action.as_str() {
            "command" => {
                if t.payload.trim().is_empty() || t.payload.len() > 1000 || t.payload.contains(['\n', '\r', '\0']) {
                    return Err(bad(format!("Aufgabe {n}: Befehl 1–1000 Zeichen, eine Zeile")));
                }
                if !can("console") {
                    return Err(ApiError::Denied(format!("Aufgabe {n}: Befehle brauchen das Recht „Konsole“")));
                }
            }
            "power" => {
                if !matches!(t.payload.as_str(), "start" | "stop" | "restart" | "kill") {
                    return Err(bad(format!("Aufgabe {n}: start, stop, restart oder kill")));
                }
                if !can("power") {
                    return Err(ApiError::Denied(format!("Aufgabe {n}: braucht das Recht „Starten/Stoppen“")));
                }
            }
            "backup" => {
                if !can("backups") {
                    return Err(ApiError::Denied(format!("Aufgabe {n}: braucht das Recht „Backups“")));
                }
            }
            other => return Err(bad(format!("Aufgabe {n}: unbekannte Aktion „{other}“"))),
        }
    }
    // Backups höchstens stündlich (sonst würde der Node dauerhaft packen).
    if req.tasks.iter().any(|t| t.action == "backup") {
        let a = cron.next_after(Utc::now()).ok_or_else(|| bad("Diese Zeitangabe tritt nie ein"))?;
        let b = cron.next_after(a).ok_or_else(|| bad("Diese Zeitangabe tritt nie ein"))?;
        if b - a < Duration::minutes(59) {
            return Err(bad("Zeitpläne mit Backup dürfen höchstens stündlich laufen"));
        }
    }
    Ok(cron)
}

fn timezone() -> String {
    std::fs::read_to_string("/etc/timezone").map(|s| s.trim().to_string()).unwrap_or_else(|_| Local::now().format("%Z").to_string())
}

type Row = (Uuid, String, String, bool, bool, Value, Option<DateTime<Utc>>, Option<DateTime<Utc>>, Option<String>, bool);

fn to_json(r: Row) -> Value {
    let (id, name, cron, enabled, only_online, tasks, next_run, last_run, last_result, running) = r;
    json!({ "id": id, "name": name, "cron": cron, "enabled": enabled, "only_online": only_online, "tasks": tasks,
            "next_run": next_run, "last_run": last_run, "last_result": last_result, "running": running })
}

const COLS: &str = "id, name, cron, enabled, only_online, tasks, next_run, last_run, last_result, running";

async fn list(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    access(&s, &user, id).await?.require("schedules")?;
    let rows: Vec<Row> = sqlx::query_as(&format!("SELECT {COLS} FROM schedules WHERE server_id = $1 ORDER BY created_at")).bind(id).fetch_all(&s.db).await?;
    Ok(Json(json!({ "timezone": timezone(), "schedules": rows.into_iter().map(to_json).collect::<Vec<_>>() })))
}

async fn create(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>, Json(req): Json<ScheduleReq>) -> ApiResult<(StatusCode, Json<Value>)> {
    let acc = access(&s, &user, id).await?;
    let cron = validate(&req, |p| acc.can(p))?;
    acc.require("schedules")?;
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM schedules WHERE server_id = $1").bind(id).fetch_one(&s.db).await?;
    if count >= MAX_SCHEDULES {
        return Err(ApiError::Conflict(format!("Höchstens {MAX_SCHEDULES} Zeitpläne pro Server")));
    }
    let sid = Uuid::now_v7();
    sqlx::query("INSERT INTO schedules (id, server_id, name, cron, enabled, only_online, tasks, next_run) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(sid)
        .bind(id)
        .bind(req.name.trim())
        .bind(req.cron.split_whitespace().collect::<Vec<_>>().join(" "))
        .bind(req.enabled)
        .bind(req.only_online)
        .bind(json!(req.tasks))
        .bind(cron.next_after(Utc::now()))
        .execute(&s.db)
        .await?;
    s.audit(Some(user.id), Some(id), "schedule.create", json!({ "schedule": sid })).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": sid }))))
}

async fn update(user: CurrentUser, State(s): State<AppState>, Path((id, sid)): Path<(Uuid, Uuid)>, Json(req): Json<ScheduleReq>) -> ApiResult<StatusCode> {
    let acc = access(&s, &user, id).await?;
    let cron = validate(&req, |p| acc.can(p))?;
    acc.require("schedules")?;
    let r = sqlx::query("UPDATE schedules SET name = $3, cron = $4, enabled = $5, only_online = $6, tasks = $7, next_run = $8 WHERE id = $1 AND server_id = $2")
        .bind(sid)
        .bind(id)
        .bind(req.name.trim())
        .bind(req.cron.split_whitespace().collect::<Vec<_>>().join(" "))
        .bind(req.enabled)
        .bind(req.only_online)
        .bind(json!(req.tasks))
        .bind(cron.next_after(Utc::now()))
        .execute(&s.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(user: CurrentUser, State(s): State<AppState>, Path((id, sid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    access(&s, &user, id).await?.require("schedules")?;
    let r = sqlx::query("DELETE FROM schedules WHERE id = $1 AND server_id = $2").bind(sid).bind(id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn run_now(user: CurrentUser, State(s): State<AppState>, Path((id, sid)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let acc = access(&s, &user, id).await?;
    let tasks: Option<(Value,)> = sqlx::query_as("SELECT tasks FROM schedules WHERE id = $1 AND server_id = $2").bind(sid).bind(id).fetch_optional(&s.db).await?;
    let tasks: Vec<Task> = serde_json::from_value(tasks.ok_or(ApiError::NotFound)?.0).unwrap_or_default();
    // Auch beim Sofort-Ausführen gelten die Rechte des Auslösenden.
    let check = ScheduleReq { name: "x".into(), cron: "0 0 1 1 *".into(), enabled: true, only_online: false, tasks };
    validate(&check, |p| acc.can(p))?;
    let row = acc.require("schedules")?;
    if row.suspended {
        return Err(ApiError::Conflict("Server ist gesperrt".into()));
    }
    let r = sqlx::query("UPDATE schedules SET running = true WHERE id = $1 AND NOT running").bind(sid).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::Conflict("Dieser Zeitplan läuft gerade".into()));
    }
    let s2 = s.clone();
    tokio::spawn(async move { execute(&s2, sid, true).await });
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct PreviewReq {
    cron: String,
}

/// Die nächsten Ausführungszeiten (für die Eingabe im Panel).
async fn preview(_user: CurrentUser, Json(req): Json<PreviewReq>) -> ApiResult<Json<Value>> {
    let cron = Cron::parse(&req.cron).map_err(|e| bad(&e))?;
    let mut out = Vec::new();
    let mut t = Utc::now();
    for _ in 0..5 {
        match cron.next_after(t) {
            Some(n) => {
                out.push(n);
                t = n;
            }
            None => break,
        }
    }
    Ok(Json(json!({ "next": out, "timezone": timezone() })))
}

// ---------------- Ausführung ----------------

/// Prüft alle 20 Sekunden fällige Zeitpläne.
pub async fn worker(s: AppState) {
    // Nach einem Neustart: unterbrochene Abläufe bei der nächsten Aufgabe fortsetzen (Wartezeit läuft weiter).
    let resume: Vec<(Uuid, i32, Option<chrono::DateTime<Utc>>)> =
        sqlx::query_as("SELECT id, resume_task, resume_at FROM schedules WHERE running AND resume_task IS NOT NULL").fetch_all(&s.db).await.unwrap_or_default();
    let _ = sqlx::query("UPDATE schedules SET running = false WHERE running AND resume_task IS NULL").execute(&s.db).await;
    for (sid, from, at) in resume {
        let s2 = s.clone();
        tokio::spawn(async move {
            if let Some(at) = at {
                let wait = (at - Utc::now()).num_seconds().clamp(0, MAX_DELAY as i64);
                tokio::time::sleep(std::time::Duration::from_secs(wait as u64)).await;
            }
            execute_from(&s2, sid, true, from.max(0) as usize).await;
        });
    }
    loop {
        if let Err(e) = tick(&s).await {
            tracing::warn!("Zeitpläne: {e}");
        }
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    }
}

async fn tick(s: &AppState) -> anyhow::Result<()> {
    let due: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT c.id, c.cron FROM schedules c JOIN servers v ON v.id = c.server_id
         WHERE v.tenant_id = $1 AND c.enabled AND NOT c.running AND c.next_run <= now() ORDER BY c.next_run LIMIT 200",
    )
    .bind(s.tenant_id)
    .fetch_all(&s.db)
    .await?;
    for (sid, expr) in due {
        let next = Cron::parse(&expr).ok().and_then(|c| c.next_after(Utc::now()));
        let r = sqlx::query("UPDATE schedules SET running = true, next_run = $2 WHERE id = $1 AND NOT running").bind(sid).bind(next).execute(&s.db).await?;
        if r.rows_affected() == 1 {
            let s2 = s.clone();
            tokio::spawn(async move { execute(&s2, sid, false).await });
        }
    }
    Ok(())
}

async fn execute(s: &AppState, sid: Uuid, manual: bool) {
    execute_from(s, sid, manual, 0).await
}

async fn execute_from(s: &AppState, sid: Uuid, manual: bool, from: usize) {
    let result = match run_tasks(s, sid, manual, from).await {
        Ok(msg) => msg,
        Err(e) => format!("Fehler: {e}"),
    };
    let _ = sqlx::query("UPDATE schedules SET running = false, resume_task = NULL, resume_at = NULL, last_run = now(), last_result = $2 WHERE id = $1")
        .bind(sid)
        .bind(&result)
        .execute(&s.db)
        .await;
    if result != "erfolgreich" && !result.starts_with("übersprungen") {
        let server: Option<(Uuid, String)> = sqlx::query_as("SELECT server_id, name FROM schedules WHERE id = $1").bind(sid).fetch_optional(&s.db).await.ok().flatten();
        if let Some((server, name)) = server {
            crate::notify::server_event(s, server, crate::notify::Event::ScheduleFailed, &[("name", name.as_str()), ("error", result.as_str())]).await;
            crate::webhooks::emit_server(s, "schedule.failed", server, json!({ "schedule_id": sid, "name": name, "error": result })).await;
        }
    }
}

async fn run_tasks(s: &AppState, sid: Uuid, manual: bool, from: usize) -> ApiResult<String> {
    let (server_id, name, only_online, tasks): (Uuid, String, bool, Value) =
        sqlx::query_as("SELECT server_id, name, only_online, tasks FROM schedules WHERE id = $1").bind(sid).fetch_one(&s.db).await?;
    let tasks: Vec<Task> = serde_json::from_value(tasks).unwrap_or_default();
    let row: ServerRow = sqlx::query_as(&format!("SELECT {} FROM servers WHERE id = $1", crate::routes::servers::SERVER_COLS)).bind(server_id).fetch_one(&s.db).await?;
    if row.suspended {
        return Ok("übersprungen: Server gesperrt".into());
    }
    let node = s.node(row.node_id).await?;
    let path = format!("/api/servers/{server_id}");
    if only_online && !manual && from == 0 {
        let live: Value = node.get(&path).await?;
        if live.get("state").and_then(Value::as_str) != Some("running") {
            return Ok("übersprungen: Server war offline".into());
        }
    }
    let mut errors = Vec::new();
    for (i, t) in tasks.iter().enumerate().skip(from) {
        // Merken, wo es weitergeht – falls das Panel während der Wartezeit neu startet.
        let delay = if i == from && from > 0 { 0 } else { t.delay_secs.min(MAX_DELAY) };
        let _ = sqlx::query("UPDATE schedules SET resume_task = $2, resume_at = now() + make_interval(secs => $3) WHERE id = $1")
            .bind(sid)
            .bind(i as i32)
            .bind(delay as f64)
            .execute(&s.db)
            .await;
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(delay as u64)).await;
        }
        let res = match t.action.as_str() {
            "command" => node.post(&format!("{path}/command"), &json!({ "command": t.payload })).await.map(|_| ()),
            "power" => {
                if matches!(t.payload.as_str(), "start" | "restart") {
                    crate::routes::ports::assign_port_vars(s, server_id).await?;
                }
                node.post(&format!("{path}/power"), &json!({ "action": t.payload })).await.map(|_| ())
            }
            "backup" => crate::routes::backups::start(s, &row, &format!("Zeitplan: {name}"), true, None, &[]).await.map(|_| ()),
            _ => Ok(()),
        };
        if let Err(e) = res {
            errors.push(format!("Aufgabe {}: {e}", i + 1));
        }
    }
    s.audit(None, Some(server_id), "schedule.run", json!({ "schedule": sid, "errors": errors })).await;
    Ok(if errors.is_empty() { "erfolgreich".into() } else { errors.join("; ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_parse_and_next() {
        assert!(Cron::parse("* * * *").is_err());
        assert!(Cron::parse("60 * * * *").is_err());
        assert!(Cron::parse("*/0 * * * *").is_err());
        let c = Cron::parse("30 4 * * *").unwrap();
        let start = Local.with_ymd_and_hms(2026, 11, 13, 5, 0, 0).unwrap().with_timezone(&Utc);
        let n = c.next_after(start).unwrap().with_timezone(&Local);
        assert_eq!((n.day(), n.hour(), n.minute()), (14, 4, 30));
        let c = Cron::parse("*/15 * * * *").unwrap();
        let n = c.next_after(start).unwrap().with_timezone(&Local);
        assert_eq!((n.hour(), n.minute()), (5, 15));
        // Sonntag (0 und 7), 13.11.2026 ist ein Freitag → 15.11.
        for expr in ["0 3 * * 0", "0 3 * * 7"] {
            let n = Cron::parse(expr).unwrap().next_after(start).unwrap().with_timezone(&Local);
            assert_eq!((n.day(), n.hour()), (15, 3), "{expr}");
        }
        // Montag–Freitag 18 Uhr
        let n = Cron::parse("0 18 * * 1-5").unwrap().next_after(start).unwrap().with_timezone(&Local);
        assert_eq!((n.day(), n.hour()), (13, 18));
        // 31. Februar gibt es nie
        assert!(Cron::parse("0 0 31 2 *").unwrap().next_after(start).is_none());
    }

    #[test]
    fn tasks_need_rights() {
        let req = |action: &str, payload: &str| ScheduleReq { name: "t".into(), cron: "0 4 * * *".into(), enabled: true, only_online: false, tasks: vec![Task { action: action.into(), payload: payload.into(), delay_secs: 0 }] };
        assert!(validate(&req("command", "say hi"), |p| p == "schedules").is_err());
        assert!(validate(&req("command", "say hi"), |p| p == "console").is_ok());
        assert!(validate(&req("power", "restart"), |p| p == "console").is_err());
        assert!(validate(&req("power", "format"), |_| true).is_err());
        assert!(validate(&req("command", "a\nb"), |_| true).is_err());
        let mut minutely = req("backup", "");
        minutely.cron = "*/5 * * * *".into();
        assert!(validate(&minutely, |_| true).is_err(), "Backup alle 5 Minuten");
    }
}
