//! Standalone HTTP service for the 墨阅 sync contract.

mod auth;
mod db;
mod error;
mod pairing;
mod signing;
mod storage;
mod sync;
mod zlibrary;

use std::{path::PathBuf, sync::Arc};

use axum::{
    routing::{delete, get, post, put},
    Json, Router,
};
use serde_json::json;
use sqlx::AnyPool;

use signing::Signer;
pub use storage::{LocalSignedStorage, StorageBackend, TransferTicket, UploadTimeouts};
pub use zlibrary::ZLibraryConfig;

/// Default initial account quota in bytes (100 MiB).
pub const DEFAULT_QUOTA_BYTES: i64 = 100 * 1024 * 1024;

/// Runtime configuration. Keep the signing secrets outside the repository.
pub struct Config {
    /// SQLx SQLite or PostgreSQL connection URL.
    pub database_url: String,
    /// External HTTP(S) origin used to generate absolute transfer URLs.
    pub public_origin: String,
    /// Local directory for the contents of uploaded objects.
    pub object_root: PathBuf,
    /// Initial storage quota for newly registered accounts, in bytes.
    pub quota_bytes: i64,
    /// At least 32 bytes of secret key material for HS256 access tokens.
    pub jwt_secret: Vec<u8>,
    /// At least 32 bytes of secret key material for upload/download tickets.
    pub storage_secret: Vec<u8>,
    /// Time limits for receiving a direct upload request body.
    pub upload_timeouts: UploadTimeouts,
    /// Z-Library entry list served by `GET /api/zlibrary/entries`.
    pub zlibrary: ZLibraryConfig,
}

#[derive(Clone)]
struct App {
    db: AnyPool,
    jwt: Signer,
    passwords: Arc<auth::Passwords>,
    storage: Arc<LocalSignedStorage>,
    quota: i64,
    uploads: Arc<storage::UploadSlots>,
    upload_timeouts: UploadTimeouts,
    zlibrary: Arc<zlibrary::ZLibrary>,
}

/// Open and migrate the configured database, then build the HTTP router.
pub async fn router(config: Config) -> Result<Router, Box<dyn std::error::Error + Send + Sync>> {
    if config.jwt_secret.len() < 32 || config.storage_secret.len() < 32 || config.quota_bytes <= 0 {
        return Err("signing secrets must be at least 32 bytes and quota must be positive".into());
    }
    config.upload_timeouts.validate()?;
    let zlibrary = zlibrary::ZLibrary::new(config.zlibrary)?;
    let storage = LocalSignedStorage::new(
        config.object_root,
        &config.public_origin,
        config.storage_secret,
    )
    .await?;
    let app = App {
        db: db::connect(&config.database_url).await?,
        jwt: Signer::new(config.jwt_secret),
        passwords: Arc::new(auth::Passwords::new().await?),
        storage: Arc::new(storage),
        quota: config.quota_bytes,
        uploads: Arc::new(storage::UploadSlots::default()),
        upload_timeouts: config.upload_timeouts,
        zlibrary: Arc::new(zlibrary),
    };

    Ok(Router::new()
        .route("/health", get(|| async { Json(json!({ "status": "ok" })) }))
        .route("/auth/v1/signup", post(auth::signup))
        .route("/auth/v1/token", post(auth::token))
        .route("/auth/v1/logout", post(auth::logout))
        .route("/api/device/pair/start", post(pairing::start))
        .route("/api/device/pair/confirm", post(pairing::confirm))
        .route("/api/device/pair/poll", post(pairing::poll))
        .route("/api/sync", get(sync::pull).post(sync::push))
        .route("/api/storage/upload", post(storage::upload))
        .route(
            "/api/storage/download",
            get(storage::download).post(storage::download_batch),
        )
        .route("/api/zlibrary/entries", get(zlibrary::entries))
        .route("/api/storage/list", get(storage::list))
        .route("/api/storage/stats", get(storage::stats))
        .route("/api/storage/quota", get(storage::stats))
        .route("/api/storage/delete", delete(storage::delete))
        .route("/api/storage/direct/upload", put(storage::direct_upload))
        .route(
            "/api/storage/direct/download",
            get(storage::direct_download),
        )
        .with_state(app))
}
