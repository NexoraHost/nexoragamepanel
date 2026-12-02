//! Konsolen-Log per Link teilen (z. B. für den Support) – gespeichert im Panel, kein fremder Dienst.
//! IP- und E-Mail-Adressen werden vorher unkenntlich gemacht.

use crate::{
    auth::CurrentUser,
    crypto::{random_token, sha256_hex},
    error::{ApiError, ApiResult},
    routes::servers::access,
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/servers/{id}/logshare", post(share)).route("/api/logs/{token}", get(show))
}

static IPV4: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}\b").unwrap());
/// Kandidaten (auch mit „::“); ob es wirklich eine IPv6-Adresse ist, entscheidet der Parser –
/// so bleiben Uhrzeiten wie „12:34:56“ stehen.
static IPV6: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[0-9a-f]{0,4}(?::[0-9a-f]{0,4}){2,7}").unwrap());
static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w.+-]+@[\w-]+\.[\w.-]+").unwrap());
static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());

pub fn redact(text: &str) -> String {
    let t = ANSI.replace_all(text, "");
    let t = EMAIL.replace_all(&t, "[E-Mail]");
    let t = IPV4.replace_all(&t, |c: &regex::Captures| if c[0].parse::<std::net::Ipv4Addr>().is_ok() { "x.x.x.x".to_string() } else { c[0].to_string() });
    redact_ipv6(&t)
}

/// IPv6 nur ersetzen, wenn es allein steht (nicht „std::fmt“) und mindestens zwei Blöcke hat (nicht „::“).
fn redact_ipv6(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut last = 0;
    for m in IPV6.find_iter(t) {
        let before = t[..m.start()].chars().next_back();
        let after = t[m.end()..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '.' | ':')));
        // Satzende-Punkt ist erlaubt, „…::1.2“ (eingebettete IPv4) nicht.
        let rest = &t[m.end()..];
        let after_ok = edge(after) || (after == Some('.') && !rest[1..].starts_with(|c: char| c.is_ascii_alphanumeric()));
        let blocks = m.as_str().split(':').filter(|b| !b.is_empty()).count();
        if edge(before) && after_ok && blocks >= 2 && m.as_str().parse::<std::net::Ipv6Addr>().is_ok() {
            out.push_str(&t[last..m.start()]);
            out.push_str("x:x:x:x");
            last = m.end();
        }
    }
    out.push_str(&t[last..]);
    out
}

async fn share(user: CurrentUser, State(s): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<(StatusCode, Json<Value>)> {
    let row = access(&s, &user, id).await?.require("console")?;
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM log_shares WHERE server_id = $1 AND created_at > now() - interval '1 hour'").bind(id).fetch_one(&s.db).await?;
    if n >= 10 {
        return Err(ApiError::Conflict("Höchstens 10 geteilte Logs pro Stunde".into()));
    }
    let lines: Vec<String> = s.node(row.node_id).await?.get(&format!("/api/servers/{id}/logs")).await?;
    let start = lines.len().saturating_sub(2000);
    let content = redact(&lines[start..].join("\n"));
    let token = random_token(24);
    sqlx::query("INSERT INTO log_shares (id, server_id, created_by, content, expires_at) VALUES ($1, $2, $3, $4, now() + interval '7 days')")
        .bind(sha256_hex(&token))
        .bind(id)
        .bind(user.id)
        .bind(&content)
        .execute(&s.db)
        .await?;
    s.audit(Some(user.id), Some(id), "console.share", json!({ "lines": lines.len() - start })).await;
    Ok((StatusCode::CREATED, Json(json!({ "url": format!("{}/api/logs/{token}", s.public_url()), "lines": lines.len() - start }))))
}

async fn show(State(s): State<AppState>, Path(token): Path<String>) -> ApiResult<Response> {
    if token.len() > 100 {
        return Err(ApiError::NotFound);
    }
    let r: Option<(String, String)> = sqlx::query_as(
        "SELECT l.content, v.name FROM log_shares l JOIN servers v ON v.id = l.server_id WHERE l.id = $1 AND l.expires_at > now() AND v.tenant_id = $2",
    )
    .bind(sha256_hex(&token))
    .bind(s.tenant_id)
    .fetch_optional(&s.db)
    .await?;
    let (content, name) = r.ok_or(ApiError::NotFound)?;
    let body = format!("# {name} – {}\n\n{content}\n", crate::mail::brand(&s));
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts() {
        let out = redact("\x1b[32m[12:00] Steve[/203.0.113.7:51234] logged in, mail max@example.com, v6 2001:db8::1 und 2001:db8:0:0:1:2:3:4");
        assert!(!out.contains("203.0.113.7") && !out.contains("max@example.com") && !out.contains("2001:db8:0:0:1:2:3:4") && !out.contains('\x1b'), "{out}");
        assert!(out.contains("Steve") && out.contains("[12:00]"));
        let out = redact("[12:34:56 INFO]: Join fe80::1ff:fe23:4567:890a, local ::1, at std::fmt::Display and Class::method 2001:db8::1. Java 17.0.12+7");
        assert!(out.contains("[12:34:56 INFO]") && out.contains("std::fmt::Display") && out.contains("Class::method") && out.contains("17.0.12+7"), "{out}");
        assert!(!out.contains("fe80::1ff") && !out.contains("2001:db8::1"), "{out}");
    }
}
