// SPDX-License-Identifier: AGPL-3.0-or-later
//! Z-Library gateway client and streaming book downloader.
//!
//! Talks to the Moyue source gateway's `/zlibrary/*` routes using the same
//! base URL (`BookSourceConfig::official`, default
//! `https://me.chen-cn.top:8443/moyue/sources`) and device credentials
//! (`X-Device-Id` + `Authorization: Bearer <device_token>`) as Cloud BookSource.

use std::fmt;
use std::fs::{self, File};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use inkread_core::booksource::model::validate_device_id;
use inkread_core::booksource::{BookSourceClient, BookSourceConfig, USER_AGENT};
use inkread_core::cloud::url_encode;
use inkread_core::hash::partial_md5;
use serde::{Deserialize, Deserializer, Serialize};

use crate::booksource::BookSourceTransport;
use crate::download::{safe_name, unique_path, KEEP_FREE, MAX_BOOK};
use crate::http::{self, Client, Error as HttpError, Request, Timeouts};
use crate::policy::Policy;
use crate::url::Url;

/// Body limit for Z-Library JSON API responses (4 MiB).
pub const MAX_API_BODY_BYTES: u64 = 4 * 1024 * 1024;

/// Maximum book size accepted by Z-Library downloads ([`MAX_BOOK`]).
pub const MAX_DOWNLOAD: u64 = MAX_BOOK;

/// Default page size for Z-Library search queries.
pub const DEFAULT_SEARCH_LIMIT: u32 = 20;

const CONNECT_TIMEOUT_SECS: u64 = 8;
const RESPONSE_TIMEOUT_SECS: u64 = 25;
const BODY_TIMEOUT_SECS: u64 = 45;
const DOWNLOAD_BODY_TIMEOUT_SECS: u64 = 300;
const MAX_RETRIES: usize = 2;
const RETRY_DELAY: Duration = Duration::from_millis(50);

static DOWNLOAD_FS: Mutex<()> = Mutex::new(());

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Authenticated Z-Library user identity returned by `/zlibrary/session` and `/zlibrary/login`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZLibraryUser {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub email: String,
}

/// Daily download quota returned by `GET /zlibrary/quota`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZLibraryQuota {
    #[serde(default)]
    pub daily_limit: u32,
    #[serde(default)]
    pub downloaded_today: u32,
    #[serde(default)]
    pub remaining: u32,
}

/// Current Z-Library session status for this device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ZLibrarySession {
    pub logged_in: bool,
    pub user: Option<ZLibraryUser>,
    pub expires_at: Option<i64>,
    pub quota: Option<ZLibraryQuota>,
}

/// One search result returned by `GET /zlibrary/search`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZLibraryBook {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub hash: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub author: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub year: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub publisher: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub language: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub extension: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub filesize: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub cover: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub isbn13: String,
}

impl ZLibraryBook {
    /// Stable key identifying this remote edition (`id:hash`).
    pub fn key(&self) -> String {
        format!("{}:{}", self.id, self.hash)
    }

    /// Lowercase sanitized file extension suitable for saving on Kindle storage.
    pub fn normalized_extension(&self) -> String {
        sanitize_extension(&self.extension).unwrap_or_else(|| "epub".to_string())
    }
}

/// Paginated search response returned by `GET /zlibrary/search`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ZLibrarySearchResponse {
    pub total: u32,
    pub page: u32,
    pub total_pages: u32,
    pub items: Vec<ZLibraryBook>,
}

/// Metadata of a downloaded Z-Library book saved into local storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZLibraryDownloaded {
    pub path: PathBuf,
    pub book_hash: String,
    pub bytes: u64,
    pub extension: String,
}

/// Errors produced by [`ZLibraryClient`].
#[derive(Debug)]
pub enum ZLibraryError {
    /// Invalid configuration, device ID, or URL.
    Config(String),
    /// Device or Z-Library session is not authenticated (HTTP 401 `UNAUTHORIZED`).
    Unauthorized(String),
    /// Z-Library credentials rejected (`EAPI_AUTH_FAILED`).
    AuthFailed(String),
    /// Daily Z-Library download limit exceeded (`EAPI_QUOTA_EXCEEDED`).
    QuotaExceeded(String),
    /// Gateway rate limit or login lockout (HTTP 429).
    RateLimited(String),
    /// Non-200 gateway or upstream error.
    Api {
        status: u16,
        code: String,
        message: String,
    },
    /// Underlying HTTP transport error.
    Http(HttpError),
    /// Target filesystem lacks free space above [`KEEP_FREE`].
    InsufficientSpace { available: u64, keep_free: u64 },
    /// Local filesystem I/O failure.
    Io(std::io::Error),
    /// Gateway or CDN returned a zero-byte download body.
    Empty,
    /// Download cancelled by caller; any temporary `.part` file was removed.
    Cancelled,
    /// Malformed response payload from gateway.
    InvalidResponse(String),
}

impl fmt::Display for ZLibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(msg)
            | Self::Unauthorized(msg)
            | Self::AuthFailed(msg)
            | Self::QuotaExceeded(msg)
            | Self::RateLimited(msg)
            | Self::InvalidResponse(msg) => f.write_str(msg),
            Self::Api { message, code, .. } if !message.is_empty() => {
                if code.is_empty() {
                    f.write_str(message)
                } else {
                    write!(f, "{message} ({code})")
                }
            }
            Self::Api { status, code, .. } => {
                if code.is_empty() {
                    write!(f, "HTTP {status}")
                } else {
                    write!(f, "HTTP {status} ({code})")
                }
            }
            Self::Http(err) => err.fmt(f),
            Self::InsufficientSpace {
                available,
                keep_free,
            } => write!(
                f,
                "insufficient free space ({available} bytes available, need at least {keep_free} bytes free)"
            ),
            Self::Io(err) => err.fmt(f),
            Self::Empty => f.write_str("server returned an empty book file"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for ZLibraryError {}

impl From<HttpError> for ZLibraryError {
    fn from(err: HttpError) -> Self {
        match err {
            HttpError::Cancelled => Self::Cancelled,
            HttpError::Io(io) => {
                if let Some(ZLibraryError::InsufficientSpace {
                    available,
                    keep_free,
                }) = io.get_ref().and_then(|inner| inner.downcast_ref())
                {
                    return Self::InsufficientSpace {
                        available: *available,
                        keep_free: *keep_free,
                    };
                }
                Self::Http(HttpError::Io(io))
            }
            other => Self::Http(other),
        }
    }
}

impl From<std::io::Error> for ZLibraryError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    #[serde(default)]
    ok: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionWire {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    logged_in: bool,
    #[serde(default)]
    user: Option<ZLibraryUser>,
    #[serde(default)]
    expires_at: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginWire {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    user: Option<ZLibraryUser>,
    #[serde(default)]
    expires_at: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaWire {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    daily_limit: u32,
    #[serde(default)]
    downloaded_today: u32,
    #[serde(default)]
    remaining: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchWire {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    total: u32,
    #[serde(default)]
    page: u32,
    #[serde(default)]
    total_pages: u32,
    #[serde(default)]
    items: Vec<ZLibraryBook>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    message: String,
}

#[derive(Deserialize)]
struct DirectDownloadWire {
    #[serde(default)]
    ok: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    mode: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    url: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    filename: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    message: String,
}

#[derive(Serialize)]
struct LoginBody<'a> {
    email: &'a str,
    password: &'a str,
}

#[derive(Serialize)]
struct DownloadBody<'a> {
    id: &'a str,
    hash: &'a str,
    relay: bool,
}

fn sanitize_extension(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 12 {
        return None;
    }
    if !trimmed.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(trimmed)
}

fn extension_from_filename(filename: &str) -> Option<String> {
    let ext = Path::new(filename).extension()?.to_str()?;
    sanitize_extension(ext)
}

fn map_api_error(status: u16, body: &[u8]) -> ZLibraryError {
    if let Ok(env) = serde_json::from_slice::<ErrorEnvelope>(body) {
        return map_code_error(status, env.code, env.message);
    }
    let text = String::from_utf8_lossy(body);
    let snippet: String = text.trim().chars().take(200).collect();
    map_code_error(status, String::new(), snippet)
}

fn map_code_error(status: u16, code: String, message: String) -> ZLibraryError {
    let upper = code.to_ascii_uppercase();
    let msg = if message.trim().is_empty() {
        format!("HTTP {status}")
    } else {
        message.trim().chars().take(200).collect()
    };
    match upper.as_str() {
        "EAPI_AUTH_FAILED" => ZLibraryError::AuthFailed(msg),
        "EAPI_QUOTA_EXCEEDED" => ZLibraryError::QuotaExceeded(msg),
        "UNAUTHORIZED" => ZLibraryError::Unauthorized(msg),
        _ if status == 401 => ZLibraryError::Unauthorized(msg),
        _ if status == 429 => ZLibraryError::RateLimited(msg),
        _ => ZLibraryError::Api {
            status,
            code,
            message: msg,
        },
    }
}

fn free_space_bytes(dir: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    // SAFETY: `libc::statvfs` initializes the struct passed to it; all-zero is valid.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid NUL-terminated path and `st` lives for the call.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let block = st.f_frsize as u64;
    Ok((st.f_bavail as u64).saturating_mul(block))
}

fn effective_download_limit(
    requested_limit: u64,
    available_bytes: u64,
    keep_free: u64,
) -> Result<u64, ZLibraryError> {
    if available_bytes <= keep_free {
        return Err(ZLibraryError::InsufficientSpace {
            available: available_bytes,
            keep_free,
        });
    }
    let max_by_space = available_bytes.saturating_sub(keep_free);
    let capped = requested_limit.min(MAX_DOWNLOAD).min(max_by_space);
    if capped == 0 {
        return Err(ZLibraryError::InsufficientSpace {
            available: available_bytes,
            keep_free,
        });
    }
    Ok(capped)
}

fn require_free_space(available: u64, next_write: u64) -> Result<(), ZLibraryError> {
    if available < KEEP_FREE.saturating_add(next_write) {
        return Err(ZLibraryError::InsufficientSpace {
            available,
            keep_free: KEEP_FREE,
        });
    }
    Ok(())
}

struct SpaceCheckedFile<'a> {
    file: &'a mut File,
    dir: &'a Path,
}

impl Write for SpaceCheckedFile<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _guard = DOWNLOAD_FS.lock().unwrap_or_else(|e| e.into_inner());
        require_free_space(free_space_bytes(self.dir)?, buf.len() as u64)
            .map_err(std::io::Error::other)?;
        self.file.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

fn create_part(dir: &Path) -> std::io::Result<(PathBuf, File)> {
    loop {
        let path = dir.join(format!(".zlib-{}.part", crate::auth::random_hex()));
        match File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn publish_file(
    part: &Path,
    dir: &Path,
    stem: &str,
    ext: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf, ZLibraryError> {
    let _guard = DOWNLOAD_FS.lock().unwrap_or_else(|e| e.into_inner());
    require_free_space(free_space_bytes(dir)?, 0)?;
    let path = unique_path(dir, stem, ext);
    if cancel.load(Ordering::Relaxed) {
        return Err(ZLibraryError::Cancelled);
    }
    fs::rename(part, &path)?;
    Ok(path)
}

/// Blocking client for the Moyue gateway's `/zlibrary/*` endpoints.
pub struct ZLibraryClient {
    config: BookSourceConfig,
    policy: Policy,
    api_client: Arc<Client>,
    download_client: Arc<Client>,
}

impl fmt::Debug for ZLibraryClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZLibraryClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl ZLibraryClient {
    /// Construct a client targeting `config` (e.g. [`BookSourceConfig::official`]).
    pub fn new(config: BookSourceConfig, policy: Policy) -> Self {
        let api_timeouts = Timeouts {
            connect: Duration::from_secs(CONNECT_TIMEOUT_SECS),
            response: Duration::from_secs(RESPONSE_TIMEOUT_SECS),
            body: Duration::from_secs(BODY_TIMEOUT_SECS),
        };
        let dl_timeouts = Timeouts {
            connect: Duration::from_secs(CONNECT_TIMEOUT_SECS),
            response: Duration::from_secs(RESPONSE_TIMEOUT_SECS),
            body: Duration::from_secs(DOWNLOAD_BODY_TIMEOUT_SECS),
        };
        Self {
            config,
            api_client: Client::shared(policy.clone(), api_timeouts),
            download_client: Client::shared(policy.clone(), dl_timeouts),
            policy,
        }
    }

    /// Current gateway configuration.
    pub fn config(&self) -> &BookSourceConfig {
        &self.config
    }

    /// Update the cached device bearer token.
    pub fn set_device_token(&mut self, token: impl Into<String>) {
        let token = token.into();
        self.config.device_token = (!token.trim().is_empty()).then_some(token);
    }

    /// Register the device via `POST /api/v1/device/register` when no token is configured.
    ///
    /// Returns `Ok(Some(new_token))` when registration ran, or `Ok(None)` if a token was
    /// already present.
    pub fn ensure_registered(
        &mut self,
        device_name: &str,
    ) -> Result<Option<String>, ZLibraryError> {
        if self.config.token().is_some() {
            return Ok(None);
        }
        let token = self.reregister(device_name)?;
        Ok(Some(token))
    }

    /// Force a fresh device registration and store the returned bearer token.
    pub fn reregister(&mut self, device_name: &str) -> Result<String, ZLibraryError> {
        let mut cfg = self.config.clone();
        cfg.device_token = None;
        let bs = BookSourceClient::new(cfg, BookSourceTransport::new(self.policy.clone()));
        let reg = bs
            .register_device(device_name)
            .map_err(|e| ZLibraryError::Config(e.to_string()))?;
        let token = reg.device_token.trim().to_string();
        if token.is_empty() {
            return Err(ZLibraryError::InvalidResponse(
                "device registration returned an empty token".to_string(),
            ));
        }
        self.config.device_token = Some(token.clone());
        Ok(token)
    }

    fn endpoint(&self, suffix: &str) -> Result<Url, ZLibraryError> {
        let base = self
            .config
            .normalized_base_url()
            .map_err(|e| ZLibraryError::Config(e.to_string()))?;
        let full = format!("{base}{suffix}");
        let url = Url::parse(&full).map_err(|e| ZLibraryError::Config(e.to_string()))?;
        if !crate::endpoint::is_allowed(&url) {
            return Err(ZLibraryError::Config(format!(
                "{} is not an allowed gateway endpoint",
                url.host_port()
            )));
        }
        Ok(url)
    }

    fn auth_parts(&self) -> Result<(&str, &str), ZLibraryError> {
        let device_id = validate_device_id(&self.config.device_id)
            .map_err(|e| ZLibraryError::Config(e.to_string()))?;
        let token = self.config.token().ok_or_else(|| {
            ZLibraryError::Unauthorized("device_token is missing; register device first".into())
        })?;
        Ok((device_id, token))
    }

    fn send_json(&self, req: Request, idempotent: bool) -> Result<http::Response, ZLibraryError> {
        let mut last_error = None;
        for attempt in 0..=MAX_RETRIES {
            match self.api_client.send_with_endpoint_policy(
                &req,
                MAX_API_BODY_BYTES,
                crate::endpoint::is_allowed,
            ) {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    let retryable = if idempotent {
                        err.is_idempotent_retryable()
                    } else {
                        err.is_pre_send_retryable()
                    };
                    if retryable && attempt < MAX_RETRIES {
                        std::thread::sleep(RETRY_DELAY);
                        continue;
                    }
                    last_error = Some(err);
                    break;
                }
            }
        }
        Err(ZLibraryError::from(
            last_error.expect("retry loop exits with Ok or an error"),
        ))
    }

    /// `GET /zlibrary/session` — check whether this device has an active Z-Library session.
    pub fn session(&self) -> Result<ZLibrarySession, ZLibraryError> {
        let (device_id, token) = self.auth_parts()?;
        let url = self.endpoint("/zlibrary/session")?;
        let req = Request::get(url)
            .header("X-Device-Id", device_id)
            .header("Authorization", &format!("Bearer {token}"))
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json");
        let resp = self.send_json(req, true)?;
        if resp.status != 200 {
            return Err(map_api_error(resp.status, &resp.body));
        }
        let wire: SessionWire = serde_json::from_slice(&resp.body)
            .map_err(|e| ZLibraryError::InvalidResponse(format!("invalid session JSON: {e}")))?;
        if !wire.ok {
            return Err(map_code_error(resp.status, wire.code, wire.message));
        }
        Ok(ZLibrarySession {
            logged_in: wire.logged_in,
            user: wire.user,
            expires_at: wire.expires_at,
            quota: None,
        })
    }

    /// `GET /zlibrary/quota` — read the signed-in account's daily download quota.
    pub fn quota(&self) -> Result<ZLibraryQuota, ZLibraryError> {
        let (device_id, token) = self.auth_parts()?;
        let url = self.endpoint("/zlibrary/quota")?;
        let req = Request::get(url)
            .header("X-Device-Id", device_id)
            .header("Authorization", &format!("Bearer {token}"))
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json");
        let resp = self.send_json(req, true)?;
        if resp.status != 200 {
            return Err(map_api_error(resp.status, &resp.body));
        }
        let wire: QuotaWire = serde_json::from_slice(&resp.body)
            .map_err(|e| ZLibraryError::InvalidResponse(format!("invalid quota JSON: {e}")))?;
        if !wire.ok {
            return Err(map_code_error(resp.status, wire.code, wire.message));
        }
        Ok(ZLibraryQuota {
            daily_limit: wire.daily_limit,
            downloaded_today: wire.downloaded_today,
            remaining: wire.remaining,
        })
    }

    /// Query session status and, when logged in, attach today's quota (best-effort).
    pub fn session_with_quota(&self) -> Result<ZLibrarySession, ZLibraryError> {
        let mut sess = self.session()?;
        if sess.logged_in {
            sess.quota = self.quota().ok();
        }
        Ok(sess)
    }

    /// `POST /zlibrary/login` — sign in with Z-Library email & password.
    pub fn login(&self, email: &str, password: &str) -> Result<ZLibrarySession, ZLibraryError> {
        let email = email.trim();
        if email.is_empty() {
            return Err(ZLibraryError::Config("email is required".into()));
        }
        if password.is_empty() {
            return Err(ZLibraryError::Config("password is required".into()));
        }
        let (device_id, token) = self.auth_parts()?;
        let url = self.endpoint("/zlibrary/login")?;
        let payload = serde_json::to_vec(&LoginBody { email, password })
            .map_err(|e| ZLibraryError::Config(e.to_string()))?;
        let req = Request::post(url, payload)
            .header("X-Device-Id", device_id)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json");
        let resp = self.send_json(req, false)?;
        if resp.status != 200 {
            return Err(map_api_error(resp.status, &resp.body));
        }
        let wire: LoginWire = serde_json::from_slice(&resp.body)
            .map_err(|e| ZLibraryError::InvalidResponse(format!("invalid login JSON: {e}")))?;
        if !wire.ok {
            return Err(map_code_error(resp.status, wire.code, wire.message));
        }
        let quota = self.quota().ok();
        Ok(ZLibrarySession {
            logged_in: true,
            user: wire.user.or_else(|| {
                Some(ZLibraryUser {
                    id: String::new(),
                    email: email.to_string(),
                })
            }),
            expires_at: wire.expires_at,
            quota,
        })
    }

    /// `POST /zlibrary/logout` — clear this device's encrypted Z-Library session on the gateway.
    pub fn logout(&self) -> Result<(), ZLibraryError> {
        let (device_id, token) = self.auth_parts()?;
        let url = self.endpoint("/zlibrary/logout")?;
        let req = Request::post(url, b"{}".to_vec())
            .header("X-Device-Id", device_id)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json");
        let resp = self.send_json(req, false)?;
        if resp.status != 200 {
            return Err(map_api_error(resp.status, &resp.body));
        }
        if let Ok(env) = serde_json::from_slice::<ErrorEnvelope>(&resp.body) {
            if env.ok == Some(false) {
                return Err(map_code_error(resp.status, env.code, env.message));
            }
        }
        Ok(())
    }

    /// `GET /zlibrary/search?q=...&page=...&limit=...` — search Z-Library books.
    pub fn search(
        &self,
        query: &str,
        page: u32,
        limit: u32,
    ) -> Result<ZLibrarySearchResponse, ZLibraryError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(ZLibraryError::Config("search query is empty".into()));
        }
        let (device_id, token) = self.auth_parts()?;
        let page = page.clamp(1, 1000);
        let limit = limit.clamp(1, 50);
        let suffix = format!(
            "/zlibrary/search?q={}&page={page}&limit={limit}",
            url_encode(query)
        );
        let url = self.endpoint(&suffix)?;
        let req = Request::get(url)
            .header("X-Device-Id", device_id)
            .header("Authorization", &format!("Bearer {token}"))
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json");
        let resp = self.send_json(req, true)?;
        if resp.status != 200 {
            return Err(map_api_error(resp.status, &resp.body));
        }
        let wire: SearchWire = serde_json::from_slice(&resp.body)
            .map_err(|e| ZLibraryError::InvalidResponse(format!("invalid search JSON: {e}")))?;
        if !wire.ok {
            return Err(map_code_error(resp.status, wire.code, wire.message));
        }
        Ok(ZLibrarySearchResponse {
            total: wire.total,
            page: wire.page.max(1),
            total_pages: wire.total_pages.max(1),
            items: wire.items,
        })
    }

    /// `POST /zlibrary/download` — download `book` into `dir` (relay stream or direct CDN URL).
    ///
    /// Streams bytes through a hidden `.part` file, verifies free space against [`KEEP_FREE`],
    /// computes KOReader `partialMD5`, and renames atomically into place. Removes the `.part`
    /// file on any error or cancellation.
    #[allow(clippy::too_many_arguments)]
    pub fn download(
        &self,
        book: &ZLibraryBook,
        dir: &Path,
        relay: bool,
        limit: u64,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<ZLibraryDownloaded, ZLibraryError> {
        let id = book.id.trim();
        let hash = book.hash.trim();
        if id.is_empty() || hash.is_empty() {
            return Err(ZLibraryError::Config(
                "book id and hash are required".into(),
            ));
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(ZLibraryError::Cancelled);
        }
        let (device_id, token) = self.auth_parts()?;
        let url = self.endpoint("/zlibrary/download")?;

        fs::create_dir_all(dir)?;
        let available = free_space_bytes(dir)?;
        let effective_limit = effective_download_limit(limit, available, KEEP_FREE)?;

        let payload = serde_json::to_vec(&DownloadBody { id, hash, relay })
            .map_err(|e| ZLibraryError::Config(e.to_string()))?;
        let req = Request::post(url, payload)
            .header("X-Device-Id", device_id)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/octet-stream, application/json")
            .header("Accept-Encoding", "identity");

        let (mut response, final_url) = self
            .download_client
            .exchange(&req, crate::endpoint::is_allowed)?;
        let status = response.status().as_u16();
        if status != 200 {
            let body = http::read_body(&mut response, 64 * 1024)?;
            return Err(map_api_error(status, &body));
        }

        let is_json = http::header(&response, "content-type")
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"));
        if is_json {
            let body = http::read_body(&mut response, MAX_API_BODY_BYTES)?;
            let wire: DirectDownloadWire = serde_json::from_slice(&body).map_err(|e| {
                ZLibraryError::InvalidResponse(format!("invalid download JSON: {e}"))
            })?;
            if !wire.ok {
                return Err(map_code_error(status, wire.code, wire.message));
            }
            if !wire.mode.is_empty() && wire.mode != "direct" {
                return Err(ZLibraryError::InvalidResponse(format!(
                    "unsupported download mode `{}`",
                    wire.mode
                )));
            }
            if wire.url.trim().is_empty() {
                return Err(ZLibraryError::InvalidResponse(
                    "download response missing direct url".into(),
                ));
            }
            let direct_url =
                Url::parse(wire.url.trim()).map_err(|e| ZLibraryError::Config(e.to_string()))?;
            if !crate::endpoint::is_allowed(&direct_url) {
                return Err(ZLibraryError::Config(format!(
                    "{} is not an allowed download host",
                    direct_url.host_port()
                )));
            }
            let direct_req = Request::get(direct_url)
                .header("User-Agent", USER_AGENT)
                .header("Accept-Encoding", "identity");
            let (mut direct_resp, direct_final) = self
                .download_client
                .exchange(&direct_req, crate::endpoint::is_allowed)?;
            let direct_status = direct_resp.status().as_u16();
            if direct_status != 200 {
                let err_body = http::read_body(&mut direct_resp, 64 * 1024)?;
                return Err(map_api_error(direct_status, &err_body));
            }
            let ext_hint = extension_from_filename(&wire.filename)
                .unwrap_or_else(|| book.normalized_extension());
            return self.stream_to_disk(
                direct_resp,
                direct_final,
                book,
                &ext_hint,
                dir,
                effective_limit,
                cancel,
                progress,
            );
        }

        let ext_hint = book.normalized_extension();
        self.stream_to_disk(
            response,
            final_url,
            book,
            &ext_hint,
            dir,
            effective_limit,
            cancel,
            progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn stream_to_disk(
        &self,
        response: ureq::http::Response<ureq::Body>,
        final_url: Url,
        book: &ZLibraryBook,
        fallback_ext: &str,
        dir: &Path,
        effective_limit: u64,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<ZLibraryDownloaded, ZLibraryError> {
        if !response.headers().contains_key("transfer-encoding")
            && http::header(&response, "content-length").and_then(|value| value.parse::<u64>().ok())
                == Some(0)
        {
            return Err(ZLibraryError::Empty);
        }
        if let Some(len) = response.body().content_length() {
            if len > effective_limit {
                return Err(HttpError::TooLarge(effective_limit).into());
            }
        }

        let raw_stem = if !book.title.trim().is_empty() && !book.author.trim().is_empty() {
            format!("{} - {}", book.title.trim(), book.author.trim())
        } else if !book.title.trim().is_empty() {
            book.title.trim().to_string()
        } else {
            format!("zlib-{}", book.id.trim())
        };
        let fallback_name = format!("zlib-{}", book.id.trim());
        let stem = safe_name(&raw_stem, 120, &fallback_name);

        let (part, mut file) = create_part(dir)?;
        let result = (|| -> Result<ZLibraryDownloaded, ZLibraryError> {
            let info = Client::download_response(
                response,
                final_url,
                &mut SpaceCheckedFile {
                    file: &mut file,
                    dir,
                },
                effective_limit,
                cancel,
                progress,
            )?;
            if info.bytes == 0 {
                return Err(ZLibraryError::Empty);
            }
            file.flush()?;
            file.sync_all()?;
            file.rewind()?;
            let book_hash = partial_md5(&mut file)?;
            drop(file);

            let ext = info
                .filename
                .as_deref()
                .and_then(extension_from_filename)
                .unwrap_or_else(|| {
                    sanitize_extension(fallback_ext).unwrap_or_else(|| "epub".into())
                });
            let path = publish_file(&part, dir, &stem, &ext, cancel)?;
            Ok(ZLibraryDownloaded {
                path,
                book_hash,
                bytes: info.bytes,
                extension: ext,
            })
        })();

        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{Reply, Server};

    const DEVICE_ID: &str = "0123456789ABCDEF0123456789ABCDEF";
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn testdir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir()
            .join("aristotle-net-zlibrary-tests")
            .join(format!("{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_client(server: &Server, token: Option<&str>) -> ZLibraryClient {
        let base = server.url("/moyue/sources").to_string();
        let mut policy = Policy::open();
        policy.scoped = true;
        policy.ensure_allowed(&base);
        let cfg = BookSourceConfig::new(base, DEVICE_ID, token.map(str::to_string));
        ZLibraryClient::new(cfg, policy)
    }

    #[test]
    fn full_session_login_search_logout_and_relay_download_flow() {
        let server = Server::start(|req| {
            match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/moyue/sources/api/v1/device/register") => Reply::typed(
                200,
                "application/json",
                format!(
                    r#"{{"ok":true,"device_id":"{DEVICE_ID}","device_token":"{TOKEN}","pair_code":"AAA111","pair_expires_at":1999999999,"manage_url":"/moyue/sources/manage?code=AAA111"}}"#
                )
                .as_bytes(),
            ),
            ("GET", "/moyue/sources/zlibrary/session") => {
                assert_eq!(req.header("x-device-id"), Some(DEVICE_ID));
                assert_eq!(
                    req.header("authorization"),
                    Some(format!("Bearer {TOKEN}").as_str())
                );
                Reply::typed(200, "application/json", br#"{"ok":true,"loggedIn":false}"#)
            }
            ("POST", "/moyue/sources/zlibrary/login") => {
                let body = std::str::from_utf8(&req.body).unwrap();
                assert!(body.contains("reader@example.com"));
                assert!(body.contains("secret-pw"));
                Reply::typed(
                    200,
                    "application/json",
                    br#"{"ok":true,"user":{"id":"42","email":"reader@example.com"},"expiresAt":1899999999000}"#,
                )
            }
            ("GET", "/moyue/sources/zlibrary/quota") => Reply::typed(
                200,
                "application/json",
                br#"{"ok":true,"dailyLimit":10,"downloadedToday":3,"remaining":7}"#,
            ),
            ("GET", path) if path.starts_with("/moyue/sources/zlibrary/search?") => {
                assert!(path.contains("page=2"));
                assert!(path.contains("limit=20"));
                Reply::typed(
                    200,
                    "application/json",
                    r#"{"ok":true,"total":25,"page":2,"totalPages":2,"items":[{"id":"1001","hash":"abc123","title":"三体","author":"刘慈欣","year":"2008","publisher":"重庆出版社","language":"chinese","extension":"EPUB","filesize":"1.45 MB","cover":"","isbn13":""}]}"#.as_bytes(),
                )
            }
            ("POST", "/moyue/sources/zlibrary/download") => {
                let body = std::str::from_utf8(&req.body).unwrap();
                assert!(body.contains(r#""relay":true"#));
                Reply::typed(200, "application/epub+zip", b"PK\x03\x04fake-epub-content")
                    .with_header(
                        "Content-Disposition",
                        "attachment; filename=\"three-body.epub\"",
                    )
            }
            ("POST", "/moyue/sources/zlibrary/logout") => {
                Reply::typed(200, "application/json", br#"{"ok":true}"#)
            }
            _ => Reply::typed(
                404,
                "application/json",
                br#"{"ok":false,"code":"NOT_FOUND","message":"not found"}"#,
            ),
        }
        });

        let mut client = test_client(&server, None);
        let registered = client.ensure_registered("Moyue Kindle").unwrap();
        assert_eq!(registered.as_deref(), Some(TOKEN));
        assert_eq!(client.ensure_registered("Moyue Kindle").unwrap(), None);

        let sess = client.session_with_quota().unwrap();
        assert!(!sess.logged_in);

        let logged_in = client.login("reader@example.com", "secret-pw").unwrap();
        assert!(logged_in.logged_in);
        assert_eq!(
            logged_in.user.as_ref().map(|u| u.email.as_str()),
            Some("reader@example.com")
        );
        assert_eq!(
            logged_in.quota,
            Some(ZLibraryQuota {
                daily_limit: 10,
                downloaded_today: 3,
                remaining: 7,
            })
        );

        let search = client.search("三体", 2, DEFAULT_SEARCH_LIMIT).unwrap();
        assert_eq!(search.total, 25);
        assert_eq!(search.page, 2);
        assert_eq!(search.total_pages, 2);
        assert_eq!(search.items.len(), 1);
        assert_eq!(search.items[0].title, "三体");

        let dir = testdir("relay");
        let mut reported = 0u64;
        let saved = client
            .download(
                &search.items[0],
                &dir,
                true,
                MAX_DOWNLOAD,
                &AtomicBool::new(false),
                &mut |bytes, _| reported = bytes,
            )
            .unwrap();
        assert_eq!(saved.extension, "epub");
        assert_eq!(saved.bytes, b"PK\x03\x04fake-epub-content".len() as u64);
        assert_eq!(reported, saved.bytes);
        assert_eq!(
            fs::read(&saved.path).unwrap(),
            b"PK\x03\x04fake-epub-content"
        );
        assert!(!saved.book_hash.is_empty());

        client.logout().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn direct_download_mode_fetches_second_url() {
        let cdn = Server::start(|req| {
            assert_eq!(req.path, "/files/dune.pdf");
            Reply::typed(200, "application/pdf", b"%PDF-1.7 dune")
        });
        let direct_url = cdn.url("/files/dune.pdf").to_string();
        let gw = Server::start(move |req| {
            assert_eq!(req.path, "/moyue/sources/zlibrary/download");
            Reply::typed(
                200,
                "application/json",
                format!(
                    r#"{{"ok":true,"mode":"direct","url":"{direct_url}","filename":"Dune.pdf"}}"#
                )
                .as_bytes(),
            )
        });

        let base = gw.url("/moyue/sources").to_string();
        let mut policy = Policy::open();
        policy.scoped = true;
        policy.ensure_allowed(&base);
        policy.ensure_allowed(&cdn.url("/").to_string());
        let client = ZLibraryClient::new(
            BookSourceConfig::new(base, DEVICE_ID, Some(TOKEN.into())),
            policy,
        );
        let book = ZLibraryBook {
            id: "88".into(),
            hash: "f00d".into(),
            title: "Dune".into(),
            author: "Frank Herbert".into(),
            extension: "PDF".into(),
            ..Default::default()
        };
        let dir = testdir("direct");
        let saved = client
            .download(
                &book,
                &dir,
                false,
                MAX_DOWNLOAD,
                &AtomicBool::new(false),
                &mut |_, _| {},
            )
            .unwrap();
        assert_eq!(saved.extension, "pdf");
        assert_eq!(fs::read(&saved.path).unwrap(), b"%PDF-1.7 dune");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn maps_auth_quota_and_cancelled_errors_cleanly() {
        let server = Server::start(|req| {
            match req.path.as_str() {
            "/moyue/sources/zlibrary/login" => Reply::typed(
                401,
                "application/json",
                br#"{"ok":false,"code":"EAPI_AUTH_FAILED","message":"incorrect email or password"}"#,
            ),
            "/moyue/sources/zlibrary/download" => Reply::typed(
                429,
                "application/json",
                br#"{"ok":false,"code":"EAPI_QUOTA_EXCEEDED","message":"quota exceeded"}"#,
            ),
            "/moyue/sources/zlibrary/search?q=test&page=1&limit=20" => Reply::typed(
                401,
                "application/json",
                br#"{"ok":false,"code":"UNAUTHORIZED","message":"login required"}"#,
            ),
            _ => Reply::text(404, "not found"),
        }
        });

        let client = test_client(&server, Some(TOKEN));
        assert!(matches!(
            client.login("a@b.com", "wrong"),
            Err(ZLibraryError::AuthFailed(_))
        ));
        assert!(matches!(
            client.search("test", 1, DEFAULT_SEARCH_LIMIT),
            Err(ZLibraryError::Unauthorized(_))
        ));

        let book = ZLibraryBook {
            id: "1".into(),
            hash: "abcd".into(),
            title: "Book".into(),
            extension: "EPUB".into(),
            ..Default::default()
        };
        let dir = testdir("errors");
        assert!(matches!(
            client.download(
                &book,
                &dir,
                true,
                MAX_DOWNLOAD,
                &AtomicBool::new(false),
                &mut |_, _| {}
            ),
            Err(ZLibraryError::QuotaExceeded(_))
        ));
        assert!(matches!(
            client.download(
                &book,
                &dir,
                true,
                MAX_DOWNLOAD,
                &AtomicBool::new(true),
                &mut |_, _| {}
            ),
            Err(ZLibraryError::Cancelled)
        ));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
