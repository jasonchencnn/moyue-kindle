//! Flat SDK entry points and bridge-friendly DTOs.

pub mod auth;
pub mod library;
pub mod reader;
pub mod storage;
pub mod sync;

use std::{path::Path, sync::Mutex};

use inkread_core::sync::SyncConfig;

use crate::{db, http, Sdk, SdkResult};

/// Endpoints for one library profile. The API base includes the final `/api`.
pub struct SdkOptions {
    /// Base URL for sync, pairing and storage.
    pub api_base: String,
    /// Base URL for GoTrue authentication, without the `/auth/v1` suffix.
    pub auth_base: String,
    /// Optional publicly configured Supabase API key.
    pub anon_key: Option<String>,
}

/// Optional directory overrides for a local SDK profile.
#[derive(Default)]
pub struct SdkDirectories {
    /// Managed and associated book folders.
    pub library: library::LibraryDirectories,
    /// Shared font directory. Defaults to `fonts/` next to the database.
    pub fonts_dir: Option<std::path::PathBuf>,
}

/// Open a local SQLite profile. Use one SDK instance per profile and a path inside the
/// application's private data directory. After sign-in, the profile stays bound to its
/// first account and service endpoints across logouts.
pub fn sdk_open(database_path: String, options: SdkOptions) -> SdkResult<Sdk> {
    sdk_open_with_directories(database_path, options, SdkDirectories::default())
}

/// Open a local profile with custom book or font folders.
pub fn sdk_open_with_directories(
    database_path: String,
    options: SdkOptions,
    directories: SdkDirectories,
) -> SdkResult<Sdk> {
    let config = SyncConfig {
        api_base: http::validate_base(&options.api_base)?,
        supabase_url: http::validate_base(&options.auth_base)?,
        supabase_anon_key: options.anon_key.unwrap_or_default(),
    };
    let database_path = Path::new(&database_path);
    let connection = db::open(database_path)?;
    db::identity::check_endpoints(&connection, &config)?;
    let sdk = Sdk {
        db: Mutex::new(connection),
        library: library::ManagedLibrary::open(database_path, directories.library)?,
        readers: Mutex::new(directories.fonts_dir.map_or_else(
            || reader::ReaderManager::new(database_path),
            reader::ReaderManager::with_fonts_directory,
        )),
        cloud: Mutex::new(()),
        config,
        http: http::HttpClient::new(),
    };
    library::library_reconcile(&sdk)?;
    Ok(sdk)
}
