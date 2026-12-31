use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use cascade_chat::ChatError;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why something wasn't done, in words for the user.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} isn't there any more.")]
    Gone(&'static str),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Busy(&'static str),
    #[error("Sign in first.")]
    SignedOut,
    #[error("Mochis's own engine can't do this yet.")]
    NotYet,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<ChatError> for Error {
    fn from(e: ChatError) -> Self {
        match e {
            ChatError::Invalid(why) => Self::Invalid(why),
            ChatError::Internal(e) => Self::Internal(e),
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Gone(_) => StatusCode::NOT_FOUND,
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::Busy(_) => StatusCode::CONFLICT,
            Self::SignedOut => StatusCode::UNAUTHORIZED,
            Self::NotYet => StatusCode::NOT_IMPLEMENTED,
            Self::Internal(e) => {
                tracing::error!("{e:#}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (status, Json(serde_json::json!({"error": self.to_string()}))).into_response()
    }
}
