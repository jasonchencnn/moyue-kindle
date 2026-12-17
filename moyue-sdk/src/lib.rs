//! Local library, reading sessions, and Readest-compatible cloud APIs.

pub mod api;
mod cover;
mod db;
mod http;
#[cfg(test)]
mod tests;

pub use cover::extract_book_cover;

use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use inkread_core::sync::{format_iso8601, parse_iso8601, SyncConfig};
use rusqlite::Connection;
use thiserror::Error;

/// Opaque SDK instance for one local library profile.
pub struct Sdk {
    db: Mutex<Connection>,
    library: api::library::ManagedLibrary,
    readers: Mutex<api::reader::ReaderManager>,
    cloud: Mutex<()>,
    config: SyncConfig,
    http: http::HttpClient,
}

/// Errors exposed to host applications.
#[derive(Debug, Error)]
pub enum SdkError {
    /// Invalid host input or configuration.
    #[error("{0}")]
    Invalid(String),
    /// Unknown book, note or reader handle.
    #[error("{0}")]
    NotFound(String),
    /// Sign-in is required or the session is no longer valid.
    #[error("sign-in required")]
    NotAuthenticated,
    /// The profile already belongs to a different account or server.
    #[error("this library profile belongs to another account or server")]
    AccountMismatch,
    /// An API or object store returned a non-success status.
    #[error("HTTP {0}")]
    HttpStatus(u16),
    /// The requested upload would exceed the current account's storage quota.
    #[error("Insufficient storage quota")]
    InsufficientStorageQuota,
    /// The network request did not complete.
    #[error("{0}")]
    Network(String),
    /// Invalid data or protocol response.
    #[error("{0}")]
    Data(String),
    /// Local persistence failed.
    #[error("{0}")]
    Database(String),
    /// A local file operation failed.
    #[error("{0}")]
    Io(String),
    /// Layout, rendering or document location failed.
    #[error("{0}")]
    Engine(String),
}

/// Result returned by SDK entry points.
pub type SdkResult<T> = Result<T, SdkError>;

impl From<rusqlite::Error> for SdkError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<std::io::Error> for SdkError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<serde_json::Error> for SdkError {
    fn from(error: serde_json::Error) -> Self {
        Self::Data(error.to_string())
    }
}

impl From<inkread_engine::Error> for SdkError {
    fn from(error: inkread_engine::Error) -> Self {
        Self::Engine(error.to_string())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> SdkResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| SdkError::Data("SDK state lock is poisoned".into()))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

fn timestamp_ms(value: Option<&str>) -> Option<i64> {
    value.and_then(|value| parse_iso8601(value).ok())
}

fn next_timestamp(fields: &[Option<&str>]) -> String {
    let latest = fields.iter().filter_map(|field| timestamp_ms(*field)).max();
    format_iso8601(latest.map_or_else(now_ms, |time| now_ms().max(time.saturating_add(1))))
}
