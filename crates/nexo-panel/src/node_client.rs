//! HTTP-Client für die API eines Node-Daemons.

use crate::{
    error::{ApiError, ApiResult},
    pinning,
};
use std::sync::Arc;
use reqwest::Method;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

#[derive(Clone)]
pub struct NodeClient {
    http: reqwest::Client,
    url: String,
    token: String,
    /// Gepinnte TLS-Konfiguration (für WebSockets).
    tls: Option<Arc<rustls::ClientConfig>>,
}

pub type NodeSocket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Baut einen HTTP-Client, der nur das Node-Zertifikat mit diesem Fingerprint akzeptiert.
pub fn pinned_http(fingerprint: Option<&str>) -> anyhow::Result<(reqwest::Client, Option<Arc<rustls::ClientConfig>>)> {
    let builder = reqwest::Client::builder()
        .user_agent(concat!("NexoraGamePanel/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(60));
    match fingerprint {
        Some(fp) => {
            let cfg = pinning::client_config(pinning::parse_fingerprint(fp)?)?;
            Ok((builder.use_preconfigured_tls(cfg.clone()).build()?, Some(Arc::new(cfg))))
        }
        None => Ok((builder.build()?, None)),
    }
}

impl NodeClient {
    pub fn new(url: String, token: String, fingerprint: Option<&str>) -> anyhow::Result<Self> {
        let url = url.trim_end_matches('/').to_string();
        if url.starts_with("https://") && fingerprint.is_none() {
            anyhow::bail!("Für https-Nodes ist der Zertifikats-Fingerprint Pflicht");
        }
        let (http, tls) = pinned_http(fingerprint)?;
        Ok(Self { http, url, token, tls })
    }

    /// Öffnet die Konsole eines Servers als WebSocket. Der Token steht im Header, nie in der URL.
    pub async fn connect_ws(&self, path: &str) -> anyhow::Result<NodeSocket> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let base = self.url.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
        let mut req = format!("{base}{path}").into_client_request()?;
        req.headers_mut().insert("authorization", format!("Bearer {}", self.token).parse()?);
        let connector = self.tls.clone().map(tokio_tungstenite::Connector::Rustls);
        let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(req, None, false, connector).await?;
        Ok(ws)
    }

    async fn send(&self, method: Method, path: &str, body: Option<reqwest::Body>, json: Option<&Value>) -> ApiResult<reqwest::Response> {
        let mut req = self.http.request(method, format!("{}{path}", self.url)).bearer_auth(&self.token);
        if let Some(j) = json {
            req = req.json(j);
        }
        if let Some(b) = body {
            req = req.body(b);
        }
        let resp = req.send().await.map_err(|e| ApiError::Node(describe(&e)))?;
        if resp.status().is_success() {
            return Ok(resp);
        }
        let status = resp.status();
        let msg = resp
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| status.to_string());
        Err(match status.as_u16() {
            400 => ApiError::BadRequest(msg),
            404 => ApiError::NotFound,
            _ => ApiError::Node(msg),
        })
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> ApiResult<T> {
        self.send(Method::GET, path, None, None).await?.json().await.map_err(|e| ApiError::Node(e.to_string()))
    }

    /// Große Downloads (Backups) als Datenstrom, ohne das 60-Sekunden-Limit.
    pub async fn get_stream(&self, path: &str) -> ApiResult<reqwest::Response> {
        let resp = self
            .http
            .get(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .timeout(std::time::Duration::from_secs(12 * 3600))
            .send()
            .await
            .map_err(|e| ApiError::Node(describe(&e)))?;
        match resp.status().as_u16() {
            200..=299 => Ok(resp),
            404 => Err(ApiError::NotFound),
            _ => {
                let status = resp.status();
                let msg = resp.json::<Value>().await.ok().and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| status.to_string());
                Err(ApiError::BadRequest(msg))
            }
        }
    }

    /// Großen Datenstrom an den Node schicken (z. B. Archiv beim Umzug), ohne 60-Sekunden-Limit.
    pub async fn put_stream(&self, path: &str, body: reqwest::Body) -> ApiResult<Value> {
        let resp = self
            .http
            .put(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .timeout(std::time::Duration::from_secs(12 * 3600))
            .body(body)
            .send()
            .await
            .map_err(|e| ApiError::Node(describe(&e)))?;
        let status = resp.status();
        if !status.is_success() {
            let msg = resp.json::<Value>().await.ok().and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| status.to_string());
            return Err(ApiError::Node(msg));
        }
        Ok(resp.json().await.unwrap_or(Value::Null))
    }

    pub async fn get_bytes(&self, path: &str) -> ApiResult<bytes_compat::Bytes> {
        self.send(Method::GET, path, None, None).await?.bytes().await.map_err(|e| ApiError::Node(e.to_string()))
    }

    pub async fn post<B: Serialize>(&self, path: &str, body: &B) -> ApiResult<Value> {
        let v = serde_json::to_value(body).map_err(|e| ApiError::Internal(e.into()))?;
        let resp = self.send(Method::POST, path, None, Some(&v)).await?;
        Ok(resp.json().await.unwrap_or(Value::Null))
    }

    /// POST für lange Vorgänge (Packen/Entpacken großer Archive), bis zu 30 Minuten.
    pub async fn post_long<B: Serialize>(&self, path: &str, body: &B) -> ApiResult<Value> {
        self.post_timeout(path, body, std::time::Duration::from_secs(30 * 60)).await
    }

    /// POST mit eigener Höchstdauer (z. B. Steam-Workshop-Downloads).
    pub async fn post_timeout<B: Serialize>(&self, path: &str, body: &B, timeout: std::time::Duration) -> ApiResult<Value> {
        let resp = self
            .http
            .post(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .timeout(timeout)
            .json(body)
            .send()
            .await
            .map_err(|e| ApiError::Node(describe(&e)))?;
        let status = resp.status();
        if !status.is_success() {
            let msg = resp.json::<Value>().await.ok().and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| status.to_string());
            return Err(match status.as_u16() {
                400 => ApiError::BadRequest(msg),
                404 => ApiError::NotFound,
                _ => ApiError::Node(msg),
            });
        }
        Ok(resp.json().await.unwrap_or(Value::Null))
    }

    pub async fn put_json<B: Serialize>(&self, path: &str, body: &B) -> ApiResult<()> {
        let v = serde_json::to_value(body).map_err(|e| ApiError::Internal(e.into()))?;
        self.send(Method::PUT, path, None, Some(&v)).await?;
        Ok(())
    }

    pub async fn patch<B: Serialize>(&self, path: &str, body: &B) -> ApiResult<()> {
        let v = serde_json::to_value(body).map_err(|e| ApiError::Internal(e.into()))?;
        self.send(Method::PATCH, path, None, Some(&v)).await?;
        Ok(())
    }

    pub async fn put_bytes(&self, path: &str, data: Vec<u8>) -> ApiResult<()> {
        self.send(Method::PUT, path, Some(data.into()), None).await?;
        Ok(())
    }

    pub async fn delete(&self, path: &str) -> ApiResult<()> {
        self.send(Method::DELETE, path, None, None).await?;
        Ok(())
    }

    /// Server löschen: Große Spielstände brauchen dafür oft länger als eine Minute (bis zu 30 Minuten).
    pub async fn delete_long(&self, path: &str) -> ApiResult<()> {
        let resp = self
            .http
            .delete(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .timeout(std::time::Duration::from_secs(30 * 60))
            .send()
            .await
            .map_err(|e| ApiError::Node(describe(&e)))?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let msg = resp.json::<Value>().await.ok().and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| status.to_string());
        Err(match status.as_u16() {
            400 => ApiError::BadRequest(msg),
            404 => ApiError::NotFound,
            _ => ApiError::Node(msg),
        })
    }
}

/// Verständliche Fehlermeldung inkl. Ursache (z. B. falscher Zertifikats-Fingerprint).
fn describe(e: &reqwest::Error) -> String {
    let mut root: &dyn std::error::Error = e;
    while let Some(next) = root.source() {
        root = next;
    }
    let cause = root.to_string();
    if cause.contains("Fingerprint") {
        "Zertifikat des Nodes passt nicht zum hinterlegten Fingerprint – möglicher Angriff oder Node neu installiert".into()
    } else if e.is_timeout() {
        "Zeitüberschreitung".into()
    } else if e.is_connect() {
        format!("nicht erreichbar ({cause})")
    } else {
        format!("Verbindungsfehler ({cause})")
    }
}

/// `reqwest` liefert `bytes::Bytes`; axum nutzt dieselbe Crate – Re-Export spart eine Abhängigkeit.
pub mod bytes_compat {
    pub use axum::body::Bytes;
}
