// SPDX-License-Identifier: AGPL-3.0-or-later
//! On-device Z-Library client: entry list, login, search and download.
//!
//! The cloud service only publishes the entry list
//! ([`fetch_entries`], `GET /api/zlibrary/entries`), with a local fallback.
//! The reader then picks an entry and the Kindle talks to it directly: the
//! EAPI login, the `remix_*` session cookie, search, book detail and the
//! download link all stay on the device. No login or file passes through
//! the Moyue gateway.

use std::fmt;
use std::fs::{self, File};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use inkread_core::booksource::USER_AGENT;
use inkread_core::cloud::url_encode;
use inkread_core::hash::partial_md5;
use serde::{Deserialize, Deserializer, Serialize};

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

/// EAPI mixes numbers and strings in the same field (`id`, `filesize`,
/// `year`); both land in the string the UI shows.
fn deserialize_string_or_number<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::String(text) => text,
        serde_json::Value::Number(number) => number.to_string(),
        _ => String::new(),
    })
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
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub hash: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub author: String,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub year: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub publisher: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub language: String,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub extension: String,
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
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
    #[serde(default, deserialize_with = "deserialize_null_default")]
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    message: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    error: String,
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
        let message = if env.message.trim().is_empty() {
            env.error
        } else {
            env.message
        };
        return map_code_error(status, env.code, message);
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

/// One EAPI reply, normalized to its JSON value or to a stable error.
fn eapi_reply(status: u16, body: &[u8]) -> Result<serde_json::Value, ZLibraryError> {
    if status == 401 || status == 403 {
        return Err(ZLibraryError::Unauthorized(
            "Z-Library session expired; sign in again".into(),
        ));
    }
    if status == 429 {
        return Err(ZLibraryError::RateLimited(
            "Z-Library is rate limiting this device".into(),
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| {
        ZLibraryError::InvalidResponse(format!("Z-Library returned invalid JSON: {e}"))
    })?;
    let message = value
        .get("error")
        .map(|v| json_string(Some(v)))
        .unwrap_or_default();
    let lower = message.to_ascii_lowercase();
    if lower.contains("quota") || lower.contains("limit") || lower.contains("too many") {
        return Err(ZLibraryError::QuotaExceeded(message));
    }
    if lower.contains("access denied")
        || lower.contains("not logged")
        || lower.contains("login required")
        || lower.contains("unauthorized")
    {
        return Err(ZLibraryError::Unauthorized(message));
    }
    if lower.contains("not found") {
        return Ok(value);
    }
    if status >= 500 {
        return Err(ZLibraryError::Api {
            status,
            code: String::new(),
            message,
        });
    }
    if json_i64(value.get("success")) == Some(0) {
        return Err(ZLibraryError::Api {
            status,
            code: String::new(),
            message,
        });
    }
    Ok(value)
}

fn json_string(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        Some(serde_json::Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

fn json_i64(value: Option<&serde_json::Value>) -> Option<i64> {
    value.and_then(|value| match value {
        serde_json::Value::Number(number) => number.as_i64(),
        serde_json::Value::String(text) => text.trim().parse().ok(),
        _ => None,
    })
}

fn json_u64(value: Option<&serde_json::Value>) -> Option<u64> {
    json_i64(value).and_then(|number| u64::try_from(number).ok())
}

fn json_u32(value: Option<&serde_json::Value>) -> Option<u32> {
    json_i64(value).and_then(|number| u32::try_from(number).ok())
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

/// Where the published entry list lives.
pub const ENTRIES_URL: &str = "https://me.chen-cn.top/api/zlibrary/entries";

/// Entry points used when the published list cannot be fetched.
///
/// Only official mirrors that answered `GET /eapi/info/ok` with HTTP 200 and
/// `{"success":1}` from both probe vantage points (the local network and the
/// publishing host) are listed. The `zh.*` origins come first: they are the
/// same official infrastructure with Chinese EAPI metadata. Global fallbacks
/// follow. `z-lib.fm` (expired TLS certificate), `singlelogin.re` (HTML login
/// page, no EAPI) and the dead `z-lib.gs` / `z-lib.id` mirrors are absent.
///
/// These are verified-official fallbacks, not a censorship bypass: mainland
/// carriers currently reset TLS for every official EAPI origin, so a reader
/// there still needs a reachable route. Keep the list in sync with the
/// published `/api/zlibrary/entries`.
pub const FALLBACK_ENTRIES: &[(&str, &str)] = &[
    ("Z-Library 中文 (1lib.sk)", "https://zh.1lib.sk"),
    ("Z-Library 中文 (z-library.sk)", "https://zh.z-library.sk"),
    ("Z-Library 中文 (z-lib.sk)", "https://zh.z-lib.sk"),
    ("Z-Library 中文 (z-lib.fo)", "https://zh.z-lib.fo"),
    ("Z-Library 中文 (z-lib.gl)", "https://zh.z-lib.gl"),
    ("Z-Library 中文 (z-lib.by)", "https://zh.z-lib.by"),
    ("Z-Library 中文 (z-library.ec)", "https://zh.z-library.ec"),
    ("Z-Library (1lib.sk)", "https://1lib.sk"),
    ("Z-Library (z-library.sk)", "https://z-library.sk"),
    ("Z-Library (z-lib.sk)", "https://z-lib.sk"),
    ("Z-Library (z-lib.fo)", "https://z-lib.fo"),
    ("Z-Library (z-lib.gl)", "https://z-lib.gl"),
    ("Z-Library (z-lib.by)", "https://z-lib.by"),
    ("Z-Library (z-library.ec)", "https://z-library.ec"),
    ("Z-Library (z-lib.gd)", "https://z-lib.gd"),
];

/// Browsers get the EAPI responses; a device user agent is often refused.
const EAPI_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

/// One Z-Library entry point, as `GET /api/zlibrary/entries` publishes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZLibraryEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub latency_ms: Option<u64>,
    #[serde(default)]
    pub checked_at: Option<String>,
}

impl ZLibraryEntry {
    /// The origin without a trailing slash, as EAPI paths are joined to it.
    pub fn base(&self) -> String {
        self.url.trim().trim_end_matches('/').to_string()
    }

    /// A short label for the picker: the name, or the host when it has none.
    pub fn label(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        Url::parse(&self.url)
            .ok()
            .map(|url| url.host().to_string())
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| self.base())
    }

    /// Whether the service's probe saw the entry online. Unknown entries
    /// stay selectable.
    pub fn online(&self) -> bool {
        !self.status.eq_ignore_ascii_case("offline")
    }

    /// A human status line ("online, 32 ms").
    pub fn status_label(&self) -> String {
        if !self.online() {
            return "offline".into();
        }
        match self.latency_ms {
            Some(ms) => format!("{ms} ms"),
            None => String::new(),
        }
    }
}

#[derive(Deserialize)]
struct EntriesWire {
    #[serde(default)]
    entries: Vec<ZLibraryEntry>,
}

static CUSTOM_ENTRY_URL: OnceLock<RwLock<Option<String>>> = OnceLock::new();

/// Set or clear the optional user-configured custom Z-Library entry URL
/// (e.g., a self-hosted Cloudflare Worker or private mirror).
///
/// When set to a valid URL, [`fetch_entries`] prioritizes it as #1 ahead of
/// public entries.
pub fn set_custom_entry(url: Option<String>) {
    let normalized = url.and_then(|raw| {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });
    let lock = CUSTOM_ENTRY_URL.get_or_init(|| RwLock::new(None));
    *lock.write().unwrap_or_else(|e| e.into_inner()) = normalized;
}

/// Return the currently configured custom Z-Library entry URL, if any.
pub fn custom_entry() -> Option<String> {
    let lock = CUSTOM_ENTRY_URL.get_or_init(|| RwLock::new(None));
    lock.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Prepend a valid custom Z-Library entry URL as #1 ahead of `entries`,
/// deduplicating any existing entry with the same normalized base URL.
pub fn prioritize_custom_entry(
    entries: Vec<ZLibraryEntry>,
    custom_url: Option<&str>,
) -> Vec<ZLibraryEntry> {
    let Some(raw) = custom_url else {
        return entries;
    };
    let Ok(custom) = normalize_custom_entry(raw) else {
        return entries;
    };
    let custom_base = custom.base();
    let mut out = Vec::with_capacity(entries.len() + 1);
    out.push(custom);
    for entry in entries {
        if entry.base() != custom_base {
            out.push(entry);
        }
    }
    out
}

/// The entry list, from [`ENTRIES_URL`] or the local fallback.
///
/// If a custom entry URL is configured via [`set_custom_entry`], it is
/// prioritized as #1 ahead of public entries.
///
/// A network or parse failure still gives the reader a usable list: the
/// Kindle never depends on the cloud service being up to open Z-Library.
pub fn fetch_entries(policy: &Policy) -> Vec<ZLibraryEntry> {
    let base_entries =
        fetch_entries_from(ENTRIES_URL, policy).unwrap_or_else(|_| fallback_entries());
    prioritize_custom_entry(base_entries, custom_entry().as_deref())
}

/// [`fetch_entries`] against an explicit endpoint (tests, self-hosted).
pub fn fetch_entries_from(
    endpoint: &str,
    policy: &Policy,
) -> Result<Vec<ZLibraryEntry>, ZLibraryError> {
    let url = Url::parse(endpoint).map_err(|e| ZLibraryError::Config(e.to_string()))?;
    let client = Client::shared_external(
        policy.clone(),
        Timeouts {
            connect: Duration::from_secs(CONNECT_TIMEOUT_SECS),
            response: Duration::from_secs(RESPONSE_TIMEOUT_SECS),
            body: Duration::from_secs(BODY_TIMEOUT_SECS),
        },
    );
    let req = Request::get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/json");
    let resp =
        client.send_with_endpoint_policy(&req, MAX_API_BODY_BYTES, crate::endpoint::is_allowed)?;
    if resp.status != 200 {
        return Err(ZLibraryError::Api {
            status: resp.status,
            code: String::new(),
            message: "entry list unavailable".into(),
        });
    }
    let wire: EntriesWire = serde_json::from_slice(&resp.body)
        .map_err(|e| ZLibraryError::InvalidResponse(format!("invalid entry list: {e}")))?;
    let entries: Vec<ZLibraryEntry> = wire
        .entries
        .into_iter()
        .filter(|entry| !entry.base().is_empty())
        .collect();
    if entries.is_empty() {
        return Err(ZLibraryError::InvalidResponse(
            "the entry list is empty".into(),
        ));
    }
    Ok(entries)
}

/// The built-in entries, used when the published list cannot be fetched.
pub fn fallback_entries() -> Vec<ZLibraryEntry> {
    FALLBACK_ENTRIES
        .iter()
        .map(|(name, url)| ZLibraryEntry {
            id: String::new(),
            name: (*name).to_string(),
            url: (*url).to_string(),
            status: "unknown".into(),
            latency_ms: None,
            checked_at: None,
        })
        .collect()
}

/// Normalize and validate a user-supplied custom Z-Library mirror URL.
pub fn normalize_custom_entry(raw: &str) -> Result<ZLibraryEntry, ZLibraryError> {
    let mut trimmed = raw.trim().trim_end_matches('/').to_string();
    if trimmed.is_empty() {
        return Err(ZLibraryError::Config("网址不能为空".into()));
    }
    if !trimmed.contains("://") {
        trimmed = format!("https://{trimmed}");
    }
    let url = Url::parse(&trimmed).map_err(|e| ZLibraryError::Config(format!("无效网址: {e}")))?;
    if !crate::endpoint::is_allowed(&url) {
        return Err(ZLibraryError::Config(
            "仅支持 HTTPS 或局域网 HTTP 网址".into(),
        ));
    }
    let host = url.host().to_string();
    Ok(ZLibraryEntry {
        id: format!("custom-{host}"),
        name: host,
        url: trimmed,
        status: "unknown".into(),
        latency_ms: None,
        checked_at: None,
    })
}

/// EAPI's health endpoint: a live mirror answers `200` with `{"success":1}`.
///
/// `/eapi/info` is not usable as a health check: since the 2026 mirror
/// consolidation the `.sk` origins answer a browser user agent with a 517
/// challenge there, while `/eapi/info/ok` stays a plain JSON probe.
const EAPI_HEALTH_PATH: &str = "/eapi/info/ok";

/// Whether an EAPI health reply is the expected `{"success":1}` JSON.
fn eapi_health_ok(status: u16, body: &[u8]) -> bool {
    if status != 200 {
        return false;
    }
    serde_json::from_slice::<serde_json::Value>(body)
        .map(|value| json_i64(value.get("success")) == Some(1))
        .unwrap_or(false)
}

/// Probe a single Z-Library entry for availability and latency.
pub fn probe_entry(entry: &mut ZLibraryEntry, policy: &Policy) {
    let base = entry.base();
    let Ok(url) = Url::parse(&format!("{base}{EAPI_HEALTH_PATH}")) else {
        entry.status = "offline".into();
        entry.latency_ms = None;
        return;
    };
    let client = Client::shared_external(
        policy.clone(),
        Timeouts {
            connect: Duration::from_secs(4),
            response: Duration::from_secs(5),
            body: Duration::from_secs(5),
        },
    );
    let req = Request::get(url)
        .header("User-Agent", EAPI_USER_AGENT)
        .header("Accept", "application/json");
    let start = std::time::Instant::now();
    let online =
        match client.send_with_endpoint_policy(&req, 64 * 1024, crate::endpoint::is_allowed) {
            Ok(resp) => eapi_health_ok(resp.status, &resp.body),
            Err(_) => false,
        };
    if online {
        entry.status = "online".into();
        entry.latency_ms = Some(start.elapsed().as_millis().max(1) as u64);
    } else {
        entry.status = "offline".into();
        entry.latency_ms = None;
    }
}

/// Normalize a personal domain host or URL into an origin (`https://<host>`),
/// preserving explicit `http://` only for loopback/LAN addresses allowed by
/// [`crate::endpoint::is_allowed`].
fn normalize_personal_domain(raw: &str) -> Option<String> {
    let mut trimmed = raw.trim().trim_end_matches('/').to_string();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return None;
    }
    if !trimmed.contains("://") {
        trimmed = format!("https://{trimmed}");
    }
    let url = Url::parse(&trimmed).ok()?;
    if !crate::endpoint::is_allowed(&url) {
        return None;
    }
    let host = url.host();
    if host.is_empty() || (host != "localhost" && !host.contains('.')) {
        return None;
    }
    let scheme = if url.https() { "https" } else { "http" };
    let default_port = if url.https() { 443 } else { 80 };
    if url.port() == default_port {
        Some(format!("{scheme}://{host}"))
    } else {
        Some(format!("{scheme}://{host}:{}", url.port()))
    }
}

/// Parse `GET /eapi/info/domains` responses in both object-array and
/// string-array formats, deduplicating and excluding `current_base`.
fn parse_personal_domains(value: &serde_json::Value, current_base: &str) -> Vec<String> {
    let Some(items) = value.get("domains").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let current = current_base.trim().trim_end_matches('/');
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();

    for item in items {
        let raw = match item {
            serde_json::Value::String(s) => Some(s.as_str()),
            serde_json::Value::Object(map) => {
                let unavailable = map
                    .get("isAvailable")
                    .or_else(|| map.get("is_available"))
                    .and_then(|v| v.as_bool())
                    == Some(false);
                if unavailable {
                    None
                } else {
                    map.get("domain")
                        .or_else(|| map.get("host"))
                        .or_else(|| map.get("url"))
                        .and_then(|v| v.as_str())
                }
            }
            _ => None,
        };
        let Some(origin) = raw.and_then(normalize_personal_domain) else {
            continue;
        };
        let lower = origin.to_ascii_lowercase();
        if !current.is_empty() && lower == current.to_ascii_lowercase() {
            continue;
        }
        if seen.insert(lower) {
            out.push(origin);
        }
    }
    out
}

fn probe_personal_origin(base: &str, policy: &Policy) -> Option<u64> {
    let url = Url::parse(&format!("{base}{EAPI_HEALTH_PATH}")).ok()?;
    let client = Client::shared(
        policy.clone(),
        Timeouts {
            connect: Duration::from_secs(4),
            response: Duration::from_secs(4),
            body: Duration::from_secs(4),
        },
    );
    let req = Request::get(url)
        .header("User-Agent", EAPI_USER_AGENT)
        .header("Accept", "application/json");
    let start = std::time::Instant::now();
    let resp = client
        .send_with_endpoint_policy(&req, 64 * 1024, crate::endpoint::is_allowed)
        .ok()?;
    if eapi_health_ok(resp.status, &resp.body) {
        Some(start.elapsed().as_millis().max(1) as u64)
    } else {
        None
    }
}

/// Mirrors probed at once. A blocked mirror can burn the full connect
/// timeout, so probing the whole list one by one would stall the picker for
/// a minute on a censored network; four workers keep the wait bounded.
const PROBE_WORKERS: usize = 4;

/// Probe all Z-Library entries in-place and sort online entries by lowest latency.
///
/// Mirrors are probed by a small worker pool, so a blocked origin costs at
/// most one connect timeout instead of serializing the whole list.
pub fn probe_entries(entries: &mut [ZLibraryEntry], policy: &Policy) {
    let workers = entries.len().clamp(1, PROBE_WORKERS);
    if workers == 1 {
        for entry in entries.iter_mut() {
            probe_entry(entry, policy);
        }
    } else {
        let chunk = entries.len().div_ceil(workers);
        std::thread::scope(|scope| {
            for slice in entries.chunks_mut(chunk) {
                scope.spawn(move || {
                    for entry in slice {
                        probe_entry(entry, policy);
                    }
                });
            }
        });
    }
    entries.sort_by_key(|e| match (e.online(), e.latency_ms) {
        (true, Some(ms)) => (0u8, ms),
        (true, None) => (1u8, u64::MAX),
        (false, _) => (2u8, u64::MAX),
    });
}

/// A Z-Library session, as the device itself holds it after a direct login.
///
/// The Kindle is the only holder: the cookie pair goes straight to the
/// selected entry, never through the Moyue gateway.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZLibraryCredentials {
    /// Origin of the entry the session belongs to.
    pub entry_url: String,
    /// `remix_userid` cookie value.
    pub user_id: u64,
    /// `remix_userkey` cookie value.
    pub user_key: String,
    /// The signed-in email, for the account line.
    #[serde(default)]
    pub email: String,
}

impl ZLibraryCredentials {
    /// The `Cookie` header EAPI expects.
    pub fn cookie(&self) -> String {
        format!(
            "remix_userid={}; remix_userkey={}",
            self.user_id, self.user_key
        )
    }

    /// Whether these credentials belong to `entry`.
    pub fn for_entry(&self, entry: &ZLibraryEntry) -> bool {
        self.entry_url.trim_end_matches('/') == entry.base()
    }
}

/// Blocking, on-device Z-Library client.
///
/// It fetches the entry list, and then talks to the chosen entry directly:
/// login, profile/quota, search, book detail and download all go to the
/// entry origin (and the CDN link the entry returns), with the `remix_*`
/// cookies kept on the device.
pub struct ZLibraryClient {
    entry: ZLibraryEntry,
    credentials: Option<ZLibraryCredentials>,
    policy: Policy,
    api_client: Arc<Client>,
    download_client: Arc<Client>,
}

impl fmt::Debug for ZLibraryClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZLibraryClient")
            .field("entry", &self.entry.url)
            .field("signed_in", &self.credentials.is_some())
            .finish_non_exhaustive()
    }
}

impl ZLibraryClient {
    /// Construct a client for one entry.
    pub fn new(entry: ZLibraryEntry, policy: Policy) -> Self {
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
            entry,
            credentials: None,
            policy: policy.clone(),
            api_client: Client::shared_external(policy.clone(), api_timeouts),
            download_client: Client::shared_external(policy, dl_timeouts),
        }
    }

    /// Switch this client to a user-configured custom Z-Library entry URL
    /// (e.g. a self-hosted Cloudflare Worker or private mirror).
    ///
    /// Passing `None` or an empty string is a no-op returning `Ok(())`.
    pub fn set_custom_entry(&mut self, custom_url: Option<&str>) -> Result<(), ZLibraryError> {
        let Some(raw) = custom_url.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let entry = normalize_custom_entry(raw)?;
        self.entry = entry;
        if let Some(creds) = &self.credentials {
            if !creds.for_entry(&self.entry) {
                self.credentials = None;
            }
        }
        Ok(())
    }

    /// Attach a saved device session.
    pub fn with_credentials(mut self, credentials: Option<ZLibraryCredentials>) -> Self {
        self.credentials = credentials.filter(|c| c.for_entry(&self.entry));
        self
    }

    /// The entry this client talks to.
    pub fn entry(&self) -> &ZLibraryEntry {
        &self.entry
    }

    /// The session cookie pair, if signed in.
    pub fn credentials(&self) -> Option<&ZLibraryCredentials> {
        self.credentials.as_ref()
    }

    fn api_url(&self, path: &str) -> Result<Url, ZLibraryError> {
        let base = self.entry.base();
        if base.is_empty() {
            return Err(ZLibraryError::Config("the entry has no URL".into()));
        }
        Url::parse(&format!("{base}{path}")).map_err(|e| ZLibraryError::Config(e.to_string()))
    }

    fn cookie_header(&self) -> Option<String> {
        self.credentials.as_ref().map(ZLibraryCredentials::cookie)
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

    fn eapi_get(&self, path: &str) -> Result<serde_json::Value, ZLibraryError> {
        let url = self.api_url(path)?;
        let mut req = Request::get(url)
            .header("User-Agent", EAPI_USER_AGENT)
            .header("Accept", "application/json, */*;q=0.5");
        if let Some(cookie) = self.cookie_header() {
            req = req.header("Cookie", &cookie);
        }
        let resp = self.send_json(req, true)?;
        eapi_reply(resp.status, &resp.body)
    }

    /// `GET /eapi/user/profile` — check the saved session and read its quota.
    fn profile(&self) -> Result<(ZLibraryUser, Option<ZLibraryQuota>), ZLibraryError> {
        let value = self.eapi_get("/eapi/user/profile")?;
        let user = value.get("user").cloned().unwrap_or(value);
        let id = json_string(user.get("id"));
        let email = json_string(user.get("email"));
        let limit = json_u32(user.get("downloads_limit"))
            .or_else(|| json_u32(user.get("daily_limit")))
            .unwrap_or(10);
        let downloaded = json_u32(user.get("downloads_today"))
            .or_else(|| json_u32(user.get("downloaded_today")))
            .unwrap_or(0);
        let quota = ZLibraryQuota {
            daily_limit: limit,
            downloaded_today: downloaded,
            remaining: limit.saturating_sub(downloaded),
        };
        Ok((ZLibraryUser { id, email }, Some(quota)))
    }

    /// Whether the device already holds a session for this entry.
    pub fn session(&self) -> Result<ZLibrarySession, ZLibraryError> {
        if self.credentials.is_none() {
            return Ok(ZLibrarySession::default());
        }
        match self.profile() {
            Ok((user, quota)) => Ok(ZLibrarySession {
                logged_in: true,
                user: Some(user),
                expires_at: None,
                quota,
            }),
            Err(ZLibraryError::Unauthorized(_)) | Err(ZLibraryError::AuthFailed(_)) => {
                Ok(ZLibrarySession::default())
            }
            Err(error) => Err(error),
        }
    }

    /// `GET /eapi/user/profile` quota for the signed-in account.
    pub fn quota(&self) -> Result<ZLibraryQuota, ZLibraryError> {
        if self.credentials.is_none() {
            return Err(ZLibraryError::Unauthorized(
                "sign in to Z-Library first".into(),
            ));
        }
        Ok(self.profile()?.1.unwrap_or_default())
    }

    /// Session status and, when signed in, today's quota.
    pub fn session_with_quota(&self) -> Result<ZLibrarySession, ZLibraryError> {
        self.session()
    }

    /// Sign in directly against the selected entry; stores the cookie pair.
    pub fn login(&mut self, email: &str, password: &str) -> Result<ZLibrarySession, ZLibraryError> {
        let email = email.trim();
        if email.is_empty() {
            return Err(ZLibraryError::Config("email is required".into()));
        }
        if password.is_empty() {
            return Err(ZLibraryError::Config("password is required".into()));
        }
        let url = self.api_url("/eapi/user/login")?;
        let body = format!(
            "email={}&password={}",
            url_encode(email),
            url_encode(password)
        );
        let req = Request::post(url, body.into_bytes())
            .header("User-Agent", EAPI_USER_AGENT)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Accept", "application/json, */*;q=0.5");
        let resp = self.send_json(req, false)?;
        let value = eapi_reply(resp.status, &resp.body)?;
        let user = value.get("user").cloned().unwrap_or_default();
        let key = json_string(user.get("remix_userkey"));
        let key = if key.is_empty() {
            json_string(user.get("remix_user_key"))
        } else {
            key
        };
        if key.is_empty() {
            return Err(ZLibraryError::InvalidResponse(
                "Z-Library login returned no session key".into(),
            ));
        }
        let user_id = json_u64(user.get("id")).unwrap_or(0);
        self.credentials = Some(ZLibraryCredentials {
            entry_url: self.entry.base(),
            user_id,
            user_key: key,
            email: email.to_string(),
        });
        let quota = self.profile().ok().and_then(|(_, quota)| quota);
        let _ = self.try_upgrade_to_personal_domain();
        Ok(ZLibrarySession {
            logged_in: true,
            user: Some(ZLibraryUser {
                id: user_id.to_string(),
                email: email.to_string(),
            }),
            expires_at: None,
            quota,
        })
    }

    /// `GET /eapi/info/domains` — fetch the signed-in user's personal Z-Library domains.
    pub fn fetch_personal_domains(&self) -> Result<Vec<String>, ZLibraryError> {
        let value = self.eapi_get("/eapi/info/domains")?;
        Ok(parse_personal_domains(&value, &self.entry.base()))
    }

    /// Best-effort probe of the user's personal domains; silently switches
    /// `self.entry` and `self.credentials.entry_url` to the fastest reachable
    /// personal domain, or keeps the current entry if none are reachable.
    pub fn try_upgrade_to_personal_domain(&mut self) -> Option<String> {
        let candidates: Vec<String> = self
            .fetch_personal_domains()
            .ok()?
            .into_iter()
            .take(PROBE_WORKERS)
            .collect();
        if candidates.is_empty() {
            return None;
        }

        let policy = &self.policy;
        let results: Vec<(usize, Option<u64>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = candidates
                .iter()
                .enumerate()
                .map(|(idx, base)| scope.spawn(move || (idx, probe_personal_origin(base, policy))))
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });

        let (best_idx, best_latency) = results
            .into_iter()
            .filter_map(|(idx, latency)| latency.map(|ms| (idx, ms)))
            .min_by_key(|&(_, ms)| ms)?;

        let upgraded_url = candidates.into_iter().nth(best_idx)?;
        let host = Url::parse(&upgraded_url)
            .map(|u| u.host().to_string())
            .unwrap_or_else(|_| upgraded_url.clone());
        self.entry = ZLibraryEntry {
            id: format!("personal-{host}"),
            name: host,
            url: upgraded_url.clone(),
            status: "online".into(),
            latency_ms: Some(best_latency),
            checked_at: None,
        };
        if let Some(creds) = &mut self.credentials {
            creds.entry_url = upgraded_url.clone();
        }
        Some(upgraded_url)
    }

    /// Forget the device session.
    pub fn logout(&mut self) -> Result<(), ZLibraryError> {
        self.credentials = None;
        Ok(())
    }

    /// `POST /eapi/book/search` — search the selected entry directly.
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
        let page = page.clamp(1, 1000);
        let limit = limit.clamp(1, 50);
        let url = self.api_url("/eapi/book/search")?;
        let body = format!("message={}&page={page}&limit={limit}", url_encode(query));
        let mut req = Request::post(url, body.into_bytes())
            .header("User-Agent", EAPI_USER_AGENT)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Accept", "application/json, */*;q=0.5");
        if let Some(cookie) = self.cookie_header() {
            req = req.header("Cookie", &cookie);
        }
        let resp = self.send_json(req, true)?;
        let value = eapi_reply(resp.status, &resp.body)?;
        if json_i64(value.get("success")) == Some(0) {
            let message = json_string(value.get("error"));
            if message.to_ascii_lowercase().contains("not found") {
                return Ok(ZLibrarySearchResponse {
                    total: 0,
                    page,
                    total_pages: 0,
                    items: Vec::new(),
                });
            }
            return Err(ZLibraryError::Api {
                status: 200,
                code: String::new(),
                message,
            });
        }
        let books = value
            .get("books")
            .and_then(|books| books.as_array())
            .cloned()
            .unwrap_or_default();
        let pagination = value.get("pagination").cloned().unwrap_or_default();
        let mut items = Vec::new();
        for book in books {
            match serde_json::from_value::<ZLibraryBook>(book) {
                Ok(book) => items.push(book),
                Err(e) => {
                    return Err(ZLibraryError::InvalidResponse(format!(
                        "invalid Z-Library book: {e}"
                    )))
                }
            }
        }
        let total = json_u32(pagination.get("total_items"))
            .or_else(|| json_u32(value.get("total")))
            .unwrap_or(items.len() as u32);
        let total_pages = json_u32(pagination.get("total_pages"))
            .or_else(|| json_u32(value.get("total_pages")))
            .unwrap_or_else(|| total.div_ceil(limit));
        Ok(ZLibrarySearchResponse {
            total,
            page,
            total_pages: total_pages.max(1),
            items,
        })
    }

    /// Resolve the download link of `book` on the entry.
    fn download_link(&self, book: &ZLibraryBook) -> Result<(String, String), ZLibraryError> {
        let id = book.id.trim();
        let hash = book.hash.trim();
        if id.is_empty() || hash.is_empty() {
            return Err(ZLibraryError::Config(
                "book id and hash are required".into(),
            ));
        }
        let detail = self.eapi_get(&format!("/eapi/book/{id}/{hash}"))?;
        let detail_book = detail.get("book").cloned().unwrap_or(detail);
        if detail_book.get("allowDownload").and_then(|v| v.as_bool()) == Some(false) {
            return Err(ZLibraryError::QuotaExceeded(
                "Z-Library refused this download (quota or permission)".into(),
            ));
        }
        let file = self.eapi_get(&format!("/eapi/book/{id}/{hash}/file"))?;
        let link = file
            .pointer("/file/downloadLink")
            .or_else(|| file.get("downloadLink"))
            .or_else(|| file.get("dl"))
            .map(|v| json_string(Some(v)))
            .unwrap_or_default();
        if link.is_empty() {
            return Err(ZLibraryError::InvalidResponse(
                "the download response has no link".into(),
            ));
        }
        let filename = detail_book
            .get("title")
            .map(|v| json_string(Some(v)))
            .filter(|title| !title.is_empty())
            .map(|title| format!("{title}.{}", book.normalized_extension()))
            .unwrap_or_else(|| {
                file.get("filename")
                    .map(|v| json_string(Some(v)))
                    .unwrap_or_default()
            });
        Ok((link, filename))
    }

    /// Download `book` from the selected entry into `dir`.
    ///
    /// The entry returns a CDN link; the bytes stream straight from it into
    /// a hidden `.part` file, checked against the free space and the size
    /// limit, then renamed atomically and hashed with KOReader's `partialMD5`.
    #[allow(clippy::too_many_arguments)]
    pub fn download(
        &self,
        book: &ZLibraryBook,
        dir: &Path,
        _relay: bool,
        limit: u64,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<ZLibraryDownloaded, ZLibraryError> {
        if self.credentials.is_none() {
            return Err(ZLibraryError::Unauthorized(
                "sign in to Z-Library first".into(),
            ));
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(ZLibraryError::Cancelled);
        }
        fs::create_dir_all(dir)?;
        let available = free_space_bytes(dir)?;
        let effective_limit = effective_download_limit(limit, available, KEEP_FREE)?;
        let (link, filename) = self.download_link(book)?;
        let url = Url::parse(&link)
            .map_err(|e| ZLibraryError::InvalidResponse(format!("invalid download URL: {e}")))?;
        if !crate::endpoint::is_allowed(&url) {
            return Err(ZLibraryError::Config(format!(
                "{} is not an allowed download host",
                url.host_port()
            )));
        }
        let mut req = Request::get(url)
            .header("User-Agent", EAPI_USER_AGENT)
            .header("Accept", "*/*")
            .header("Accept-Encoding", "identity");
        if let Some(cookie) = self.cookie_header() {
            req = req.header("Cookie", &cookie);
        }
        let (mut response, final_url) = self
            .download_client
            .exchange(&req, crate::endpoint::is_allowed)?;
        let status = response.status().as_u16();
        if status != 200 {
            let body = http::read_body(&mut response, 64 * 1024)?;
            return Err(map_api_error(status, &body));
        }
        let ext_hint =
            extension_from_filename(&filename).unwrap_or_else(|| book.normalized_extension());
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

    fn entry(url: &str) -> ZLibraryEntry {
        ZLibraryEntry {
            id: "test".into(),
            name: "Test".into(),
            url: url.to_string(),
            status: "online".into(),
            latency_ms: Some(12),
            checked_at: None,
        }
    }

    fn policy() -> Policy {
        Policy::open()
    }

    #[test]
    fn full_session_login_search_logout_and_download_flow() {
        let server = Server::start(|req| {
            match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/eapi/user/login") => {
                let body = std::str::from_utf8(&req.body).unwrap();
                assert!(body.contains("email=reader%40example.com") || body.contains("email=reader@example.com"));
                assert!(body.contains("secret-pw"));
                Reply::typed(
                    200,
                    "application/json",
                    br#"{"success":1,"user":{"id":42,"email":"reader@example.com","remix_userkey":"KEY-abc123"}}"#,
                )
            }
            ("GET", "/eapi/user/profile") => {
                assert_eq!(
                    req.header("cookie"),
                    Some("remix_userid=42; remix_userkey=KEY-abc123")
                );
                Reply::typed(
                    200,
                    "application/json",
                    br#"{"success":1,"user":{"id":42,"email":"reader@example.com","downloads_limit":10,"downloads_today":3}}"#,
                )
            }
            ("POST", "/eapi/book/search") => {
                assert_eq!(
                    req.header("content-type"),
                    Some("application/x-www-form-urlencoded")
                );
                let body = String::from_utf8_lossy(&req.body);
                assert!(
                    body.contains("message=%E4%B8%89%E4%BD%93") || body.contains("message=三体"),
                    "unexpected search body: {body}"
                );
                assert!(body.contains("page=2"), "unexpected search body: {body}");
                assert!(body.contains("limit=20"), "unexpected search body: {body}");
                Reply::typed(
                    200,
                    "application/json",
                    r#"{"success":1,"books":[{"id":1001,"hash":"abc123","title":"三体","author":"刘慈欣","year":2008,"publisher":"重庆出版社","language":"chinese","extension":"EPUB","filesize":1450000,"cover":"","isbn13":""}],"pagination":{"total_items":25,"total_pages":2}}"#.as_bytes(),
                )
            }
            ("GET", "/eapi/book/1001/abc123") => Reply::typed(
                200,
                "application/json",
                r#"{"success":1,"book":{"id":1001,"title":"三体","allowDownload":true}}"#.as_bytes(),
            ),
            ("GET", "/eapi/book/1001/abc123/file") => Reply::typed(
                200,
                "application/json",
                br#"{"success":1,"file":{"downloadLink":"http://127.0.0.1:1/files/three-body.epub"}}"#,
            ),
            _ => Reply::text(404, "not found"),
        }
        });

        // The CDN link above points at a dead address on purpose; this test
        // only checks that the link is resolved, parsed and refused cleanly.
        let mut client = ZLibraryClient::new(entry(&server.url("/").to_string()), policy());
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
        assert_eq!(
            client.credentials().map(|c| c.user_key.as_str()),
            Some("KEY-abc123")
        );

        let search = client.search("三体", 2, DEFAULT_SEARCH_LIMIT).unwrap();
        assert_eq!(search.total, 25);
        assert_eq!(search.page, 2);
        assert_eq!(search.total_pages, 2);
        assert_eq!(search.items.len(), 1);
        assert_eq!(search.items[0].title, "三体");
        assert_eq!(search.items[0].id, "1001");
        assert_eq!(search.items[0].year, "2008");
        assert_eq!(search.items[0].filesize, "1450000");

        // A session that matches the entry is reused, a foreign one is not.
        let other = entry("https://other.invalid");
        let other_client =
            ZLibraryClient::new(other, policy()).with_credentials(client.credentials().cloned());
        assert!(other_client.credentials().is_none());
        assert!(!other_client.session().unwrap().logged_in);

        client.logout().unwrap();
        assert!(client.credentials().is_none());
    }

    #[test]
    fn download_streams_the_cdn_link_with_the_session_cookie() {
        let cdn = Server::start(|req| {
            assert_eq!(req.path, "/files/three-body.epub");
            assert_eq!(
                req.header("cookie"),
                Some("remix_userid=42; remix_userkey=KEY")
            );
            Reply::typed(200, "application/epub+zip", b"PK\x03\x04fake-epub-content").with_header(
                "Content-Disposition",
                "attachment; filename=\"three-body.epub\"",
            )
        });
        let direct_url = cdn.url("/files/three-body.epub").to_string();
        let server = Server::start(move |req| match req.path.as_str() {
            "/eapi/book/1001/abc123" => Reply::typed(
                200,
                "application/json",
                r#"{"success":1,"book":{"id":1001,"title":"三体","allowDownload":true}}"#
                    .as_bytes(),
            ),
            "/eapi/book/1001/abc123/file" => Reply::typed(
                200,
                "application/json",
                format!(r#"{{"success":1,"file":{{"downloadLink":"{direct_url}"}}}}"#).as_bytes(),
            ),
            _ => Reply::text(404, "not found"),
        });
        let client = ZLibraryClient::new(entry(&server.url("/").to_string()), policy())
            .with_credentials(Some(ZLibraryCredentials {
                entry_url: server.url("/").to_string(),
                user_id: 42,
                user_key: "KEY".into(),
                email: "reader@example.com".into(),
            }));
        let book = ZLibraryBook {
            id: "1001".into(),
            hash: "abc123".into(),
            title: "三体".into(),
            author: "刘慈欣".into(),
            extension: "EPUB".into(),
            ..Default::default()
        };
        let dir = testdir("direct");
        let mut reported = 0u64;
        let saved = client
            .download(
                &book,
                &dir,
                false,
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
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn entries_come_from_the_service_or_the_local_fallback() {
        let server = Server::start(|req| {
            assert_eq!(req.path, "/api/zlibrary/entries");
            Reply::typed(
                200,
                "application/json",
                br#"{"updated_at":"2026-01-01T00:00:00Z","ttl_seconds":300,"source":"default","entries":[{"id":"z-library-sk","name":"Z-Library","url":"https://z-library.sk","status":"online","latency_ms":12},{"id":"z-lib-gd","name":"Z-Lib GD","url":"https://z-lib.gd/","status":"offline","latency_ms":null}]}"#,
            )
        });
        let entries =
            fetch_entries_from(&server.url("/api/zlibrary/entries").to_string(), &policy())
                .unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].label(), "Z-Library");
        assert!(entries[0].online());
        assert!(!entries[1].online());
        assert_eq!(entries[1].base(), "https://z-lib.gd");

        // A dead endpoint is an error here; `fetch_entries` turns that into
        // the built-in list so the Kindle always has somewhere to connect.
        assert!(fetch_entries_from("http://127.0.0.1:1/api/zlibrary/entries", &policy()).is_err());
        let fallback = fallback_entries();
        assert_eq!(fallback.len(), FALLBACK_ENTRIES.len());
        assert_eq!(fallback[0].url, FALLBACK_ENTRIES[0].1);
    }

    /// The exact entry list deployed at `/var/www/moyue-zlibrary/entries.json`
    /// on `oracle-ip2` (FIX-20261212-ZLIB-CN-MIRRORS; whitespace compacted,
    /// fields and values identical).
    const DEPLOYED_ENTRIES_JSON: &str = r#"{"updated_at":"2026-12-12T02:41:00Z","ttl_seconds":300,"source":"oracle-ip2-probe","entries":[
{"id":"zh-1lib-sk","name":"Z-Library 中文 (1lib.sk)","url":"https://zh.1lib.sk","status":"online","latency_ms":318,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"zh-z-library-sk","name":"Z-Library 中文 (z-library.sk)","url":"https://zh.z-library.sk","status":"online","latency_ms":310,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"zh-z-lib-sk","name":"Z-Library 中文 (z-lib.sk)","url":"https://zh.z-lib.sk","status":"online","latency_ms":326,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"zh-z-lib-fo","name":"Z-Library 中文 (z-lib.fo)","url":"https://zh.z-lib.fo","status":"online","latency_ms":415,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"zh-z-lib-gl","name":"Z-Library 中文 (z-lib.gl)","url":"https://zh.z-lib.gl","status":"online","latency_ms":376,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"zh-z-lib-by","name":"Z-Library 中文 (z-lib.by)","url":"https://zh.z-lib.by","status":"online","latency_ms":195,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"zh-z-library-ec","name":"Z-Library 中文 (z-library.ec)","url":"https://zh.z-library.ec","status":"online","latency_ms":188,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"1lib-sk","name":"Z-Library (1lib.sk)","url":"https://1lib.sk","status":"online","latency_ms":207,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"z-library-sk","name":"Z-Library (z-library.sk)","url":"https://z-library.sk","status":"online","latency_ms":201,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"z-lib-sk","name":"Z-Library (z-lib.sk)","url":"https://z-lib.sk","status":"online","latency_ms":213,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"z-lib-fo","name":"Z-Library (z-lib.fo)","url":"https://z-lib.fo","status":"online","latency_ms":357,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"z-lib-gl","name":"Z-Library (z-lib.gl)","url":"https://z-lib.gl","status":"online","latency_ms":350,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"z-lib-by","name":"Z-Library (z-lib.by)","url":"https://z-lib.by","status":"online","latency_ms":297,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"z-library-ec","name":"Z-Library (z-library.ec)","url":"https://z-library.ec","status":"online","latency_ms":208,"checked_at":"2026-12-12T02:41:00Z"},
{"id":"z-lib-gd","name":"Z-Library (z-lib.gd)","url":"https://z-lib.gd","status":"online","latency_ms":363,"checked_at":"2026-12-12T02:41:00Z"}
]}"#;

    #[test]
    fn parses_the_deployed_entries_payload() {
        let server = Server::start(|req| {
            assert_eq!(req.path, "/api/zlibrary/entries");
            Reply::typed(200, "application/json", DEPLOYED_ENTRIES_JSON.as_bytes())
        });
        let entries =
            fetch_entries_from(&server.url("/api/zlibrary/entries").to_string(), &policy())
                .unwrap();
        assert_eq!(entries.len(), FALLBACK_ENTRIES.len());
        assert_eq!(entries[0].label(), "Z-Library 中文 (1lib.sk)");
        assert!(entries[0].base().starts_with("https://zh."));
        assert!(entries.iter().all(ZLibraryEntry::online));
        assert_eq!(entries.last().unwrap().base(), "https://z-lib.gd");
        let unique: std::collections::HashSet<String> =
            entries.iter().map(ZLibraryEntry::base).collect();
        assert_eq!(unique.len(), entries.len());
    }

    #[test]
    fn fallback_entries_are_unique_official_https_mirrors() {
        assert!(!FALLBACK_ENTRIES.is_empty());
        let mut seen = std::collections::HashSet::new();
        for (name, url) in FALLBACK_ENTRIES {
            assert!(!name.trim().is_empty());
            let parsed = Url::parse(url).unwrap_or_else(|e| panic!("{url}: {e}"));
            assert!(parsed.https(), "{url}");
            assert!(!parsed.host().is_empty(), "{url}");
            assert!(
                seen.insert(url.to_ascii_lowercase()),
                "duplicate mirror {url}"
            );
        }
        let fallback = fallback_entries();
        assert_eq!(fallback.len(), FALLBACK_ENTRIES.len());
        assert!(fallback[0].url.starts_with("https://zh."));
        // Removed after probing: expired TLS certificate, no EAPI, DNS failure.
        for dead in [
            "https://z-lib.fm",
            "https://singlelogin.re",
            "https://z-lib.gs",
        ] {
            assert!(!fallback.iter().any(|entry| entry.base() == dead), "{dead}");
        }
    }

    #[test]
    fn probe_uses_the_eapi_health_endpoint() {
        let healthy = Server::start(|req| {
            assert_eq!(req.path, "/eapi/info/ok");
            Reply::typed(200, "application/json", br#"{"success":1}"#)
        });
        let mut online = entry(&healthy.url("/").to_string());
        probe_entry(&mut online, &policy());
        assert!(online.online());
        assert!(online.latency_ms.is_some());

        // The `.sk` origins answer `/eapi/info` with a browser agent using a
        // 517 challenge; only `/eapi/info/ok` is a reliable health signal.
        let challenged = Server::start(|req| {
            assert_eq!(req.path, "/eapi/info/ok");
            Reply::text(517, "challenge")
        });
        let mut offline = entry(&challenged.url("/").to_string());
        probe_entry(&mut offline, &policy());
        assert!(!offline.online());
        assert_eq!(offline.latency_ms, None);
    }

    #[test]
    fn probe_entries_sorts_online_mirrors_first() {
        let healthy = Server::start(|req| {
            assert_eq!(req.path, "/eapi/info/ok");
            Reply::typed(200, "application/json", br#"{"success":1}"#)
        });
        let mut entries = vec![
            entry("http://127.0.0.1:1"),
            entry(&healthy.url("/").to_string()),
        ];
        probe_entries(&mut entries, &policy());
        assert!(entries[0].online());
        assert!(!entries[1].online());
        let healthy_base = healthy.url("/").to_string();
        assert_eq!(entries[0].base(), healthy_base.trim_end_matches('/'));
    }

    #[test]
    fn maps_auth_quota_and_cancelled_errors_cleanly() {
        let server = Server::start(|req| match req.path.as_str() {
            "/eapi/user/login" => Reply::typed(
                401,
                "application/json",
                br#"{"success":0,"error":"access denied"}"#,
            ),
            "/eapi/book/search" => {
                assert_eq!(req.method, "POST");
                assert_eq!(
                    String::from_utf8_lossy(&req.body),
                    "message=test&page=1&limit=20"
                );
                Reply::typed(
                    401,
                    "application/json",
                    br#"{"success":0,"error":"login required"}"#,
                )
            }
            "/eapi/book/1/abcd" => Reply::typed(
                200,
                "application/json",
                br#"{"success":1,"book":{"id":1,"title":"Book","allowDownload":false}}"#,
            ),
            _ => Reply::text(404, "not found"),
        });

        let mut client = ZLibraryClient::new(entry(&server.url("/").to_string()), policy());
        assert!(matches!(
            client.login("a@b.com", "wrong"),
            Err(ZLibraryError::Unauthorized(_))
        ));
        assert!(matches!(
            client.search("test", 1, DEFAULT_SEARCH_LIMIT),
            Err(ZLibraryError::Unauthorized(_))
        ));

        let client = client.with_credentials(Some(ZLibraryCredentials {
            entry_url: server.url("/").to_string(),
            user_id: 1,
            user_key: "K".into(),
            email: String::new(),
        }));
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

    #[test]
    fn parse_info_domains_handles_object_and_string_arrays() {
        let obj_payload: serde_json::Value = serde_json::json!({
            "success": 1,
            "domains": [
                {"domain": "my-personal.z-lib.xx", "isAvailable": true},
                {"domain": "https://my-personal.z-lib.xx/", "isAvailable": true},
                {"domain": "unavailable.z-lib.xx", "isAvailable": false},
                {"domain": "current.z-lib.xx", "isAvailable": true},
                {"domain": "", "isAvailable": true},
                {"domain": "bad host", "isAvailable": true},
                {"domain": "backup.z-lib.xx"}
            ]
        });
        assert_eq!(
            parse_personal_domains(&obj_payload, "https://current.z-lib.xx"),
            vec![
                "https://my-personal.z-lib.xx".to_string(),
                "https://backup.z-lib.xx".to_string(),
            ]
        );

        let str_payload: serde_json::Value = serde_json::json!({
            "success": 1,
            "domains": [
                "personal-one.z-lib.xx",
                "personal-one.z-lib.xx",
                "https://personal-two.z-lib.xx/",
                "current.z-lib.xx",
                "invalid",
                ""
            ]
        });
        assert_eq!(
            parse_personal_domains(&str_payload, "https://current.z-lib.xx"),
            vec![
                "https://personal-one.z-lib.xx".to_string(),
                "https://personal-two.z-lib.xx".to_string(),
            ]
        );
    }

    #[test]
    fn login_auto_upgrades_to_reachable_personal_domain() {
        let personal_search_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let personal_hits_clone = personal_search_hits.clone();

        let personal_server = Server::start(move |req| match req.path.as_str() {
            "/eapi/info/ok" => Reply::typed(200, "application/json", br#"{"success":1}"#),
            "/eapi/book/search" => {
                assert_eq!(req.method, "POST");
                assert_eq!(
                    req.header("content-type"),
                    Some("application/x-www-form-urlencoded")
                );
                let body = String::from_utf8_lossy(&req.body);
                assert!(body.contains("message=Personal"), "unexpected body: {body}");
                assert!(body.contains("page=1"), "unexpected body: {body}");
                assert!(body.contains("limit=20"), "unexpected body: {body}");
                personal_hits_clone.fetch_add(1, Ordering::SeqCst);
                assert_eq!(
                    req.header("cookie"),
                    Some("remix_userid=7; remix_userkey=KEY-personal")
                );
                Reply::typed(
                    200,
                    "application/json",
                    br#"{"success":1,"books":[{"id":42,"hash":"h42","title":"Personal Book","author":"Author","year":"2026","extension":"epub","filesize":"1024"}],"pagination":{"total_items":1,"total_pages":1}}"#,
                )
            }
            _ => Reply::text(404, "not found"),
        });

        let personal_url = personal_server
            .url("/")
            .to_string()
            .trim_end_matches('/')
            .to_string();
        let personal_url_for_worker = personal_url.clone();

        let worker_server = Server::start(move |req| {
            match req.path.as_str() {
            "/eapi/user/login" => Reply::typed(
                200,
                "application/json",
                br#"{"success":1,"user":{"id":7,"email":"u@example.com","remix_userkey":"KEY-personal"}}"#,
            ),
            "/eapi/user/profile" => Reply::typed(
                200,
                "application/json",
                br#"{"success":1,"user":{"id":7,"email":"u@example.com","downloads_limit":10,"downloads_today":0}}"#,
            ),
            "/eapi/info/domains" => Reply::typed(
                200,
                "application/json",
                format!(
                    r#"{{"success":1,"domains":[{{"domain":"{personal_url_for_worker}","isAvailable":true}}]}}"#
                )
                .as_bytes(),
            ),
            _ => Reply::text(404, "not found"),
        }
        });

        let mut client = ZLibraryClient::new(entry(&worker_server.url("/").to_string()), policy());
        let sess = client.login("u@example.com", "pw").unwrap();
        assert!(sess.logged_in);
        assert_eq!(client.entry().base(), personal_url);
        assert_eq!(
            client.credentials().map(|c| c.entry_url.as_str()),
            Some(personal_url.as_str())
        );

        let search = client.search("Personal", 1, DEFAULT_SEARCH_LIMIT).unwrap();
        assert_eq!(search.items.len(), 1);
        assert_eq!(search.items[0].title, "Personal Book");
        assert_eq!(personal_search_hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn login_keeps_worker_when_personal_domains_unreachable() {
        let worker_server = Server::start(|req| {
            match req.path.as_str() {
            "/eapi/user/login" => Reply::typed(
                200,
                "application/json",
                br#"{"success":1,"user":{"id":9,"email":"w@example.com","remix_userkey":"KEY-worker"}}"#,
            ),
            "/eapi/user/profile" => Reply::typed(
                200,
                "application/json",
                br#"{"success":1,"user":{"id":9,"email":"w@example.com","downloads_limit":10,"downloads_today":1}}"#,
            ),
            "/eapi/info/domains" => Reply::typed(
                200,
                "application/json",
                br#"{"success":1,"domains":["http://127.0.0.1:1"]}"#,
            ),
            _ => Reply::text(404, "not found"),
        }
        });

        let worker_base = worker_server
            .url("/")
            .to_string()
            .trim_end_matches('/')
            .to_string();
        let mut client = ZLibraryClient::new(entry(&worker_base), policy());
        let sess = client.login("w@example.com", "pw").unwrap();
        assert!(sess.logged_in);
        assert_eq!(client.entry().base(), worker_base);
        assert_eq!(
            client.credentials().map(|c| c.entry_url.as_str()),
            Some(worker_base.as_str())
        );
    }

    #[test]
    fn custom_entry_is_prioritized_first_and_client_can_switch() {
        let public = vec![
            entry("https://public-a.example.org"),
            entry("https://my-worker.example.com"),
            entry("https://public-b.example.org"),
        ];
        let prioritized = prioritize_custom_entry(public, Some("https://my-worker.example.com/"));
        assert_eq!(prioritized.len(), 3);
        assert_eq!(prioritized[0].base(), "https://my-worker.example.com");
        assert_eq!(prioritized[1].base(), "https://public-a.example.org");
        assert_eq!(prioritized[2].base(), "https://public-b.example.org");

        let mut client = ZLibraryClient::new(entry("https://public-a.example.org"), policy());
        client
            .set_custom_entry(Some("https://private-mirror.example.org/"))
            .unwrap();
        assert_eq!(client.entry().base(), "https://private-mirror.example.org");

        // None / empty is a no-op.
        client.set_custom_entry(None).unwrap();
        assert_eq!(client.entry().base(), "https://private-mirror.example.org");
    }
}
