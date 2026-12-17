use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Debug)]
pub(crate) struct Error(pub StatusCode, pub &'static str);

pub(crate) type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn bad(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }

    pub(crate) fn forbidden(message: &'static str) -> Self {
        Self(StatusCode::FORBIDDEN, message)
    }

    pub(crate) fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("moyue-cloud: {error}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        // Database details may contain user data and must stay out of logs.
        match error {
            sqlx::Error::Database(_) => Self::internal("database query failed"),
            _ => Self::internal("database operation failed"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::internal(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.1)
    }
}

impl std::error::Error for Error {}
