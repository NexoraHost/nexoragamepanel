//! Einheitliche API-Fehler (JSON `{ "error": "…" }`).

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),
    #[error("nicht angemeldet")]
    Unauthorized,
    #[error("keine Berechtigung")]
    Forbidden,
    #[error("{0}")]
    Denied(String),
    #[error("nicht gefunden")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("zu viele Versuche, bitte später erneut versuchen")]
    TooManyRequests,
    #[error("Node: {0}")]
    Node(String),
    #[error("interner Fehler")]
    Internal(#[from] anyhow::Error),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            if db.is_unique_violation() {
                return ApiError::Conflict("existiert bereits".into());
            }
            // Port-Sperre der Datenbank (Migration 0051): verständliche Meldung durchreichen.
            if db.code().as_deref() == Some("NXPRT") {
                return ApiError::Conflict(db.message().to_string());
            }
        }
        ApiError::Internal(e.into())
    }
}

pub fn bad(msg: impl Into<String>) -> ApiError {
    ApiError::BadRequest(msg.into())
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED,
            ApiError::Forbidden | ApiError::Denied(_) => StatusCode::FORBIDDEN,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
            ApiError::Node(_) => StatusCode::BAD_GATEWAY,
            ApiError::Internal(e) => {
                tracing::error!("interner Fehler: {e:#}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (status, Json(json!({ "error": self.to_string() }))).into_response()
    }
}
