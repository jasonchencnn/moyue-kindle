// SPDX-License-Identifier: AGPL-3.0-or-later
//! Moyue Cloud BookSource transport and streaming EPUB downloader.
//!
//! [`BookSourceTransport`] implements `inkread_core::sync::HttpTransport` over
//! [`crate::http::Client`], enforcing the device's host allowlist ([`Policy`]),
//! endpoint transport security ([`crate::endpoint::is_allowed`]), body limits,
//! and safe transient retries.
//!
//! [`download_epub`] streams a built EPUB from `GET /api/v1/book/epub/{task_id}`
//! directly into a hidden `.part` file, checks filesystem free space against
//! [`KEEP_FREE`] and caps the transfer at [`MAX_DOWNLOAD`], computes the
//! KOReader `partialMD5` hash, and renames it into place under a unique name.
//! Any error or cancellation removes the `.part` file.

use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use inkread_core::booksource::model::{is_epub_response, validate_device_id};
use inkread_core::booksource::{
    parse_retry_after, BookSourceConfig, BookSourceError, BuildEpubTask, USER_AGENT,
};
use inkread_core::hash::partial_md5;
use inkread_core::sync::{HttpRequest, HttpResponse, HttpTransport, TransportError};

use crate::download::{safe_name, unique_path};
use crate::http::{self, Client, Error as HttpError, Method, Request, Timeouts};
use crate::policy::Policy;
use crate::url::Url;

/// Body limit for Cloud BookSource JSON responses (8 MiB).
pub const MAX_BOOKSOURCE_BODY_BYTES: u64 = 8 * 1024 * 1024;

/// Connect/TLS handshake timeout: fail fast on stalled edges so retries recover quickly.
const CONNECT_TIMEOUT_SECS: u64 = 8;

/// Default response header timeout for Cloud BookSource API calls.
const RESPONSE_TIMEOUT_SECS: u64 = 30;

/// Default response body timeout for Cloud BookSource API calls.
const BODY_TIMEOUT_SECS: u64 = 60;

/// Body timeout for streaming a built EPUB file.
const DOWNLOAD_BODY_TIMEOUT_SECS: u64 = 300;

/// Maximum retries after an initial transient failure (3 attempts total).
const MAX_RETRIES: usize = 2;

/// Delay between retry attempts.
const RETRY_DELAY: Duration = Duration::from_millis(50);

/// Largest EPUB [`download_epub`] accepts ([`crate::download::MAX_BOOK`]).
pub const MAX_DOWNLOAD: u64 = crate::download::MAX_BOOK;

/// Minimum bytes left free on the target filesystem after a download
/// ([`crate::download::KEEP_FREE`]).
pub const KEEP_FREE: u64 = crate::download::KEEP_FREE;

// Make space checks and writes indivisible between BookSource download workers.
// This also protects final name selection and rename between those workers.
static DOWNLOAD_FS: Mutex<()> = Mutex::new(());

/// HTTP transport for `inkread_core::booksource::BookSourceClient`.
///
/// Shares a pooled [`Client`] per device policy so consecutive search, TOC,
/// and status polling requests reuse Keep-Alive connections and TLS sessions.
pub struct BookSourceTransport {
    client: Arc<Client>,
    max_body_bytes: u64,
}

impl BookSourceTransport {
    /// A transport with the channel's default timeouts and body limit.
    pub fn new(policy: Policy) -> Self {
        Self::with_timeout(policy, RESPONSE_TIMEOUT_SECS)
    }

    /// A transport with an explicit response timeout.
    pub fn with_timeout(policy: Policy, secs: u64) -> Self {
        Self::with_timeout_and_limit(policy, secs, MAX_BOOKSOURCE_BODY_BYTES)
    }

    /// A transport with an explicit timeout and response body size limit.
    pub fn with_timeout_and_limit(policy: Policy, secs: u64, max_body_bytes: u64) -> Self {
        let timeouts = Timeouts {
            connect: Duration::from_secs(secs.min(CONNECT_TIMEOUT_SECS)),
            response: Duration::from_secs(secs),
            body: Duration::from_secs(secs.max(BODY_TIMEOUT_SECS)),
        };
        Self {
            client: Client::shared(policy, timeouts),
            max_body_bytes,
        }
    }

    /// A transport wrapping a caller-owned [`Client`].
    pub fn with_client(client: Client) -> Self {
        Self {
            client: Arc::new(client),
            max_body_bytes: MAX_BOOKSOURCE_BODY_BYTES,
        }
    }

    /// The response body limit this transport enforces.
    pub fn max_body_bytes(&self) -> u64 {
        self.max_body_bytes
    }
}

impl fmt::Debug for BookSourceTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BookSourceTransport")
            .field("max_body_bytes", &self.max_body_bytes)
            .finish_non_exhaustive()
    }
}

/// Convert an [`HttpError`] into the platform-independent [`TransportError`].
pub fn map_http_error(error: HttpError) -> TransportError {
    match error {
        HttpError::Timeout => TransportError::Timeout,
        HttpError::Connect(detail) => TransportError::Network(detail),
        HttpError::NotAllowed(host) => {
            TransportError::Blocked(format!("{host} is not in the allowed hosts"))
        }
        HttpError::NoTls => TransportError::Blocked("HTTPS is not supported in this build".into()),
        HttpError::Tls { detail, .. } => TransportError::Network(format!("TLS error: {detail}")),
        HttpError::Status(status, body) => TransportError::HttpStatus(status, body),
        HttpError::TooLarge(limit) => TransportError::TooLarge(limit),
        HttpError::Io(io) => TransportError::Network(io.to_string()),
        HttpError::Cancelled => TransportError::Other("cancelled".into()),
        other => TransportError::Other(other.to_string()),
    }
}

impl HttpTransport for BookSourceTransport {
    fn send(&self, req: HttpRequest) -> Result<HttpResponse, TransportError> {
        let url = Url::parse(&req.url)
            .map_err(|e| TransportError::Network(format!("invalid URL: {e}")))?;
        if !crate::endpoint::is_allowed(&url) {
            return Err(TransportError::Blocked(format!(
                "{} is not an allowed BookSource endpoint",
                url.host_port()
            )));
        }
        let method = match req.method.to_ascii_uppercase().as_str() {
            "GET" => Method::Get,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "HEAD" => Method::Head,
            "DELETE" => Method::Delete,
            other => {
                return Err(TransportError::Other(format!(
                    "unsupported HTTP method {other}"
                )))
            }
        };
        let http_req = Request {
            method,
            url,
            headers: req.headers,
            body: if req.body.is_empty() {
                None
            } else {
                Some(req.body)
            },
            credentials: None,
        };

        let mut last_error = None;
        for attempt in 0..=MAX_RETRIES {
            match self.client.send_with_endpoint_policy(
                &http_req,
                self.max_body_bytes,
                crate::endpoint::is_allowed,
            ) {
                Ok(response) => {
                    return Ok(HttpResponse {
                        status: response.status,
                        headers: response.headers,
                        body: response.body,
                    });
                }
                Err(error) => {
                    let retryable = if method.is_idempotent_read() {
                        error.is_idempotent_retryable()
                    } else {
                        error.is_pre_send_retryable()
                    };
                    if retryable && attempt < MAX_RETRIES {
                        std::thread::sleep(RETRY_DELAY);
                        continue;
                    }
                    last_error = Some(error);
                    break;
                }
            }
        }
        Err(map_http_error(
            last_error.expect("retry loop exits with Ok or an error"),
        ))
    }
}

/// Metadata of an EPUB saved by [`download_epub`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedEpub {
    /// Final unique `.epub` path inside the destination folder.
    pub path: PathBuf,
    /// KOReader `partialMD5` hash of the downloaded EPUB bytes.
    pub book_hash: String,
    /// Number of bytes written.
    pub bytes: u64,
}

/// Failures returned by [`download_epub`].
#[derive(Debug)]
pub enum DownloadError {
    /// Configuration, auth token, task ID, or download URL is invalid.
    Config(BookSourceError),
    /// The server returned an API error or a malformed EPUB response.
    Api(BookSourceError),
    /// The endpoint is plain HTTP outside loopback and private IPv4 ranges.
    InsecureUrl,
    /// Free disk space is too low to keep [`KEEP_FREE`] bytes available.
    InsufficientSpace { available: u64, keep_free: u64 },
    /// HTTP status or network transport failure.
    Http(HttpError),
    /// Filesystem I/O error.
    Io(std::io::Error),
    /// The server returned a zero-byte body.
    Empty,
    /// Download was cancelled via the `AtomicBool` flag; any `.part` file was removed.
    Cancelled,
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DownloadError::Config(e) | DownloadError::Api(e) => e.fmt(f),
            DownloadError::InsecureUrl => f.write_str("the BookSource endpoint is not secure"),
            DownloadError::InsufficientSpace {
                available,
                keep_free,
            } => write!(
                f,
                "insufficient free space ({available} bytes available, need at least {keep_free} bytes free)"
            ),
            DownloadError::Http(e) => e.fmt(f),
            DownloadError::Io(e) => e.fmt(f),
            DownloadError::Empty => f.write_str("the server sent an empty EPUB"),
            DownloadError::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<BookSourceError> for DownloadError {
    fn from(e: BookSourceError) -> Self {
        DownloadError::Config(e)
    }
}

impl From<HttpError> for DownloadError {
    fn from(e: HttpError) -> Self {
        match e {
            HttpError::Cancelled => DownloadError::Cancelled,
            HttpError::Io(io) => {
                if let Some(DownloadError::InsufficientSpace {
                    available,
                    keep_free,
                }) = io.get_ref().and_then(|err| err.downcast_ref())
                {
                    return DownloadError::InsufficientSpace {
                        available: *available,
                        keep_free: *keep_free,
                    };
                }
                DownloadError::Http(HttpError::Io(io))
            }
            other => DownloadError::Http(other),
        }
    }
}

impl From<std::io::Error> for DownloadError {
    fn from(e: std::io::Error) -> Self {
        DownloadError::Io(e)
    }
}

/// Clamp `requested_limit` by [`MAX_DOWNLOAD`] and available disk space above `keep_free`.
fn effective_download_limit(
    requested_limit: u64,
    available_bytes: u64,
    keep_free: u64,
) -> Result<u64, DownloadError> {
    if available_bytes <= keep_free {
        return Err(DownloadError::InsufficientSpace {
            available: available_bytes,
            keep_free,
        });
    }
    let max_by_space = available_bytes.saturating_sub(keep_free);
    let capped = requested_limit.min(MAX_DOWNLOAD).min(max_by_space);
    if capped == 0 {
        return Err(DownloadError::InsufficientSpace {
            available: available_bytes,
            keep_free,
        });
    }
    Ok(capped)
}

/// Query free bytes available to unprivileged users on the filesystem holding `dir`.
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

struct SpaceCheckedFile<'a> {
    file: &'a mut File,
    dir: &'a Path,
}

fn require_free_space(available: u64, next_write: u64) -> Result<(), DownloadError> {
    if available < KEEP_FREE.saturating_add(next_write) {
        return Err(DownloadError::InsufficientSpace {
            available,
            keep_free: KEEP_FREE,
        });
    }
    Ok(())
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
        let path = dir.join(format!(".booksource-{}.part", crate::auth::random_hex()));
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

fn publish_epub(
    part: &Path,
    dir: &Path,
    stem: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf, DownloadError> {
    let _guard = DOWNLOAD_FS.lock().unwrap_or_else(|e| e.into_inner());
    require_free_space(free_space_bytes(dir)?, 0)?;
    let path = unique_path(dir, stem, "epub");
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }
    fs::rename(part, &path)?;
    Ok(path)
}

/// Stream the EPUB built for `task_id` into `dir`, compute its `partialMD5`, and rename it.
///
/// The download is capped by both `limit`, [`MAX_DOWNLOAD`], and free filesystem space minus
/// [`KEEP_FREE`]. `progress` receives `(bytes_downloaded, total_if_known)`. When `cancel`
/// becomes `true` or any error occurs, the temporary `.part` file is deleted.
#[allow(clippy::too_many_arguments)]
pub fn download_epub(
    policy: Policy,
    config: &BookSourceConfig,
    task_id: &str,
    book_name: &str,
    dir: &Path,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<DownloadedEpub, DownloadError> {
    let raw_url = config.epub_download_url(task_id)?;
    download_epub_at_url(
        policy, config, &raw_url, book_name, dir, limit, cancel, progress,
    )
}

/// Stream the EPUB described by a ready [`BuildEpubTask`] into `dir`.
///
/// Uses `task.download_url` resolved against `config`'s origin when present, falling back to
/// `GET /api/v1/book/epub/{task_id}`.
#[allow(clippy::too_many_arguments)]
pub fn download_epub_from_task(
    policy: Policy,
    config: &BookSourceConfig,
    task: &BuildEpubTask,
    book_name: &str,
    dir: &Path,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<DownloadedEpub, DownloadError> {
    let raw_url = match task
        .download_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(url) => config.resolve_download_url(url)?,
        None => config.epub_download_url(&task.task_id)?,
    };
    download_epub_at_url(
        policy, config, &raw_url, book_name, dir, limit, cancel, progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn download_epub_at_url(
    policy: Policy,
    config: &BookSourceConfig,
    raw_url: &str,
    book_name: &str,
    dir: &Path,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<DownloadedEpub, DownloadError> {
    let device_id = validate_device_id(&config.device_id)?;
    let token = config.token().ok_or_else(|| {
        DownloadError::Config(BookSourceError::Auth(
            "device_token is missing; register device first".to_string(),
        ))
    })?;

    let url = Url::parse(raw_url)
        .map_err(|e| DownloadError::Config(BookSourceError::Config(e.to_string())))?;
    if !crate::endpoint::is_allowed(&url) {
        return Err(DownloadError::InsecureUrl);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    fs::create_dir_all(dir)?;
    let available = free_space_bytes(dir)?;
    let effective_limit = effective_download_limit(limit, available, KEEP_FREE)?;

    let stem = safe_name(book_name, 120, "booksource-book");
    let client = Client::shared(
        policy,
        Timeouts {
            connect: Duration::from_secs(CONNECT_TIMEOUT_SECS),
            response: Duration::from_secs(RESPONSE_TIMEOUT_SECS),
            body: Duration::from_secs(DOWNLOAD_BODY_TIMEOUT_SECS),
        },
    );

    let request = Request::get(url)
        .header("X-Device-Id", device_id)
        .header("Authorization", &format!("Bearer {token}"))
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/epub+zip, */*")
        .header("Accept-Encoding", "identity");
    let (mut response, url) = client.exchange(&request, crate::endpoint::is_allowed)?;
    let status = response.status().as_u16();
    if status != 200 {
        let retry_after = http::header(&response, "retry-after")
            .as_deref()
            .and_then(parse_retry_after);
        let body = http::read_body(&mut response, MAX_BOOKSOURCE_BODY_BYTES)?;
        return Err(DownloadError::Api(BookSourceError::from_http_response(
            status,
            &body,
            retry_after,
        )));
    }
    // ureq represents an explicit zero-length body as NoBody.
    if !response.headers().contains_key("transfer-encoding")
        && http::header(&response, "content-length").and_then(|value| value.parse::<u64>().ok())
            == Some(0)
    {
        return Err(DownloadError::Empty);
    }
    let Some(length) = response.body().content_length() else {
        return Err(DownloadError::Api(BookSourceError::BuildFailed(
            "EPUB response requires a Content-Length".into(),
        )));
    };
    if length > effective_limit {
        return Err(HttpError::TooLarge(effective_limit).into());
    }

    let (part, mut file) = create_part(dir)?;
    let result = (|| -> Result<DownloadedEpub, DownloadError> {
        let info = Client::download_response(
            response,
            url,
            &mut SpaceCheckedFile {
                file: &mut file,
                dir,
            },
            effective_limit,
            cancel,
            progress,
        )?;
        file.rewind()?;
        let mut prefix = [0; 1024];
        let prefix = &mut prefix[..info.bytes.min(1024) as usize];
        file.read_exact(prefix)?;
        if !is_epub_response(info.content_type.as_deref(), prefix) {
            return Err(DownloadError::Api(BookSourceError::BuildFailed(
                "server returned an invalid EPUB stream".into(),
            )));
        }
        file.sync_all()?;
        let book_hash = partial_md5(&mut file)?;
        drop(file);
        let path = publish_epub(&part, dir, &stem, cancel)?;
        Ok(DownloadedEpub {
            path,
            book_hash,
            bytes: info.bytes,
        })
    })();

    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

// ---------------------------------------------------------------------------
// Local Legado BookSource parser, search, EPUB builder & LAN QR import server
// ---------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

/// Search rules in a Legado-compatible JSON book source.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LegadoSearchRule {
    pub book_list: String,
    pub name: String,
    pub author: String,
    pub book_url: String,
    pub cover_url: String,
    pub last_chapter: String,
}

/// Book detail rules in a Legado-compatible JSON book source.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LegadoBookInfoRule {
    pub name: String,
    pub author: String,
    pub toc_url: String,
}

/// Table-of-contents rules in a Legado-compatible JSON book source.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LegadoTocRule {
    pub chapter_list: String,
    pub chapter_name: String,
    pub chapter_url: String,
}

/// Chapter content rules in a Legado-compatible JSON book source.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LegadoContentRule {
    pub content: String,
}

/// A Legado-compatible book source stored locally on the device.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LocalBookSource {
    pub book_source_url: String,
    pub book_source_name: String,
    pub book_source_group: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub search_url: String,
    pub header: Option<String>,
    pub rule_search: LegadoSearchRule,
    pub rule_book_info: LegadoBookInfoRule,
    pub rule_toc: LegadoTocRule,
    pub rule_content: LegadoContentRule,
}

/// Maximum number of chapters downloaded in a single direct EPUB build.
pub const MAX_DIRECT_CHAPTERS: usize = 5000;

fn parse_custom_headers(raw: Option<&str>) -> Vec<(String, String)> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let key = k.trim().to_string();
            let val = match v {
                serde_json::Value::String(s) => s.trim().to_string(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Bool(b) => b.to_string(),
                _ => String::new(),
            };
            (!key.is_empty() && !val.is_empty()).then_some((key, val))
        })
        .collect()
}

/// Parse one or an array of Legado JSON book sources.
pub fn parse_legado_sources(raw: &str) -> Result<Vec<LocalBookSource>, String> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err("书源 JSON 内容为空".into());
    }
    let parsed: Vec<LocalBookSource> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).map_err(|e| format!("书源 JSON 解析失败: {e}"))?
    } else if trimmed.starts_with('{') {
        let single: LocalBookSource =
            serde_json::from_str(trimmed).map_err(|e| format!("书源 JSON 解析失败: {e}"))?;
        vec![single]
    } else {
        return Err("书源格式无效，请提供 JSON 对象或数组".into());
    };
    let valid: Vec<LocalBookSource> = parsed
        .into_iter()
        .filter(|s| {
            s.enabled
                && !s.book_source_url.trim().is_empty()
                && !s.book_source_name.trim().is_empty()
        })
        .map(|mut s| {
            s.book_source_url = s.book_source_url.trim().trim_end_matches('/').to_string();
            s.book_source_name = s.book_source_name.trim().to_string();
            s
        })
        .collect();
    if valid.is_empty() {
        return Err("未找到有效且启用的书源".into());
    }
    Ok(valid)
}

/// Built-in curated default Legado book sources bundled with the device binary.
///
/// These ensure the BookSource shelf always has ready-to-use sources immediately
/// on first launch, offline, or when the cloud gateway is temporarily unreachable.
pub fn builtin_default_sources() -> Vec<LocalBookSource> {
    const RAW: &str = include_str!("../assets/default-sources.json");
    parse_legado_sources(RAW).unwrap_or_default()
}

/// Fetch and parse Legado JSON book sources from an HTTP(S) URL.
pub fn fetch_legado_sources_from_url(
    raw_url: &str,
    policy: &Policy,
) -> Result<Vec<LocalBookSource>, String> {
    let trimmed = raw_url.trim();
    let url = Url::parse(trimmed).map_err(|e| format!("书源地址无效: {e}"))?;
    if !crate::endpoint::is_allowed(&url) {
        return Err("仅支持 HTTPS 或局域网 HTTP 书源地址".into());
    }
    let client = Client::shared(
        policy.clone(),
        Timeouts {
            connect: Duration::from_secs(CONNECT_TIMEOUT_SECS),
            response: Duration::from_secs(RESPONSE_TIMEOUT_SECS),
            body: Duration::from_secs(BODY_TIMEOUT_SECS),
        },
    );
    let req = Request::get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/json, text/plain, */*");
    let resp = client
        .send_with_endpoint_policy(&req, MAX_BOOKSOURCE_BODY_BYTES, crate::endpoint::is_allowed)
        .map_err(|e| format!("获取书源失败: {e}"))?;
    if resp.status != 200 {
        return Err(format!("获取书源失败: HTTP {}", resp.status));
    }
    let text =
        String::from_utf8(resp.body).map_err(|_| "书源响应不是有效的 UTF-8 文本".to_string())?;
    parse_legado_sources(&text)
}

fn resolve_source_url(base: &str, rel: &str) -> Result<Url, String> {
    let rel = rel.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return Url::parse(rel).map_err(|e| format!("无效 URL: {e}"));
    }
    let base_clean = base.split('#').next().unwrap_or(base).trim();
    let base_url = Url::parse(base_clean).map_err(|e| format!("无效书源基址: {e}"))?;
    let scheme = if base_url.https() { "https" } else { "http" };
    if rel.starts_with("//") {
        return Url::parse(&format!("{scheme}:{rel}")).map_err(|e| format!("无效 URL: {e}"));
    }
    if rel.starts_with('/') {
        let mut origin = format!("{scheme}://{}", base_url.host_port());
        origin.push_str(rel);
        return Url::parse(&origin).map_err(|e| format!("无效 URL: {e}"));
    }
    let base_trimmed = base_clean.trim_end_matches('/');
    Url::parse(&format!("{base_trimmed}/{rel}")).map_err(|e| format!("无效 URL: {e}"))
}

fn send_legado_request(
    base_url: &str,
    spec: &str,
    query: Option<&str>,
    page: u32,
    extra_headers: Option<&str>,
    policy: &Policy,
) -> Result<(String, Url), String> {
    let encoded_query = query
        .map(inkread_core::cloud::url_encode)
        .unwrap_or_default();
    let page_str = page.max(1).to_string();
    let substituted = spec
        .replace("{{key}}", &encoded_query)
        .replace("{{page}}", &page_str);

    let (url_part, opt_part) = if let Some(idx) = substituted.find(",{") {
        (&substituted[..idx], Some(&substituted[idx + 1..]))
    } else {
        (substituted.as_str(), None)
    };
    let url = resolve_source_url(base_url, url_part)?;

    let mut method = Method::Get;
    let mut body_bytes: Option<Vec<u8>> = None;
    let mut content_type = "application/x-www-form-urlencoded";
    let mut custom_headers = parse_custom_headers(extra_headers);
    if let Some(opt) = opt_part {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(opt) {
            if v.get("method")
                .and_then(|m| m.as_str())
                .is_some_and(|m| m.eq_ignore_ascii_case("POST"))
            {
                method = Method::Post;
            }
            if let Some(body) = v.get("body").and_then(|b| b.as_str()) {
                let body = body
                    .replace("{{key}}", &encoded_query)
                    .replace("{{page}}", &page_str);
                if body.trim_start().starts_with('{') {
                    content_type = "application/json";
                }
                body_bytes = Some(body.into_bytes());
            }
            if let Some(hdrs) = v.get("headers").and_then(|h| h.as_object()) {
                for (k, val) in hdrs {
                    let s = json_val_to_string(val);
                    if !k.trim().is_empty() && !s.is_empty() {
                        custom_headers.push((k.trim().to_string(), s));
                    }
                }
            }
        }
    }

    let client = Client::shared(
        policy.clone(),
        Timeouts {
            connect: Duration::from_secs(CONNECT_TIMEOUT_SECS),
            response: Duration::from_secs(RESPONSE_TIMEOUT_SECS),
            body: Duration::from_secs(BODY_TIMEOUT_SECS),
        },
    );
    let mut headers: Vec<(String, String)> = vec![
        ("User-Agent".into(), USER_AGENT.into()),
        ("Accept".into(), "text/html, application/json, */*".into()),
    ];
    for (k, v) in custom_headers {
        if let Some(existing) = headers
            .iter_mut()
            .find(|(ek, _)| ek.eq_ignore_ascii_case(&k))
        {
            existing.1 = v;
        } else {
            headers.push((k, v));
        }
    }
    if method == Method::Post
        && !headers
            .iter()
            .any(|(ek, _)| ek.eq_ignore_ascii_case("content-type"))
    {
        headers.push(("Content-Type".into(), content_type.into()));
    }
    let req = Request {
        method,
        url: url.clone(),
        headers,
        body: body_bytes,
        credentials: None,
    };
    let resp = client
        .send_with_endpoint_policy(&req, MAX_BOOKSOURCE_BODY_BYTES, |_| true)
        .map_err(|e| format!("网络请求失败: {e}"))?;
    if resp.status >= 400 {
        return Err(format!("服务器返回 HTTP {}", resp.status));
    }
    Ok((String::from_utf8_lossy(&resp.body).into_owned(), url))
}

fn send_legado_request_with_retry(
    base_url: &str,
    spec: &str,
    query: Option<&str>,
    page: u32,
    extra_headers: Option<&str>,
    policy: &Policy,
    cancel: Option<&AtomicBool>,
) -> Result<(String, Url), String> {
    let mut last_err = String::new();
    for attempt in 0..=2u32 {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("cancelled".into());
        }
        match send_legado_request(base_url, spec, query, page, extra_headers, policy) {
            Ok(ok) => return Ok(ok),
            Err(err) => {
                last_err = err;
                if attempt < 2 {
                    let delay_ms = 150u64 * (1u64 << attempt);
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
            }
        }
    }
    Err(last_err)
}

fn eval_json_path<'a>(root: &'a serde_json::Value, path: &str) -> Vec<&'a serde_json::Value> {
    let mut path = path.trim();
    if path.is_empty() {
        return vec![root];
    }
    if let Some(stripped) = path.strip_prefix("$.") {
        path = stripped;
    } else if let Some(stripped) = path.strip_prefix('$') {
        path = stripped.trim_start_matches('.');
    }
    let mut current = vec![root];
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        let (key, idx) = if let Some(bracket) = seg.find('[') {
            let k = &seg[..bracket];
            let inner = seg[bracket + 1..].trim_end_matches(']');
            let idx = if inner == "*" {
                Some(None)
            } else if let Ok(n) = inner.parse::<usize>() {
                Some(Some(n))
            } else {
                None
            };
            (k, idx)
        } else {
            (seg, None)
        };
        let mut next = Vec::new();
        for val in current {
            let target = if key.is_empty() {
                Some(val)
            } else {
                val.get(key)
            };
            if let Some(t) = target {
                match (t, idx) {
                    (serde_json::Value::Array(arr), Some(None)) => next.extend(arr.iter()),
                    (serde_json::Value::Array(arr), Some(Some(i))) => {
                        if let Some(item) = arr.get(i) {
                            next.push(item);
                        }
                    }
                    (serde_json::Value::Array(arr), None) => next.extend(arr.iter()),
                    (other, None) => next.push(other),
                    _ => {}
                }
            }
        }
        current = next;
    }
    current
}

fn json_val_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.trim().to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn strip_html_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut lower_buf = String::new();
    let mut skip_block: Option<&str> = None;
    let chars: Vec<char> = html.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '<' {
            in_tag = true;
            lower_buf.clear();
            i += 1;
            continue;
        }
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let tag = lower_buf.trim().to_ascii_lowercase();
                if skip_block.is_none() {
                    if tag.starts_with("script") {
                        skip_block = Some("/script");
                    } else if tag.starts_with("style") {
                        skip_block = Some("/style");
                    } else if (tag == "br"
                        || tag == "br/"
                        || tag == "br /"
                        || tag == "/p"
                        || tag == "/div"
                        || tag == "/li")
                        && !out.ends_with('\n')
                    {
                        out.push('\n');
                    }
                } else if let Some(end_tag) = skip_block {
                    if tag.starts_with(end_tag) {
                        skip_block = None;
                    }
                }
            } else if lower_buf.len() < 32 {
                lower_buf.push(ch);
            }
            i += 1;
            continue;
        }
        if skip_block.is_none() {
            out.push(ch);
        }
        i += 1;
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

fn find_matching_tag_blocks<'a>(
    html: &'a str,
    tag: &str,
    attr_key: Option<&str>,
    attr_val: Option<&str>,
) -> Vec<&'a str> {
    let lower = html.to_ascii_lowercase();
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut blocks = Vec::new();
    let mut pos = 0;
    while let Some(rel_start) = lower[pos..].find(&open_pat) {
        let start = pos + rel_start;
        let after_tag = start + open_pat.len();
        let next_ch = lower.as_bytes().get(after_tag).copied();
        if !matches!(next_ch, Some(b' ' | b'>' | b'\t' | b'\n' | b'\r' | b'/')) {
            pos = after_tag;
            continue;
        }
        let Some(rel_gt) = lower[start..].find('>') else {
            break;
        };
        let open_end = start + rel_gt + 1;
        let open_slice = &html[start..open_end];
        let attr_match = match (attr_key, attr_val) {
            (Some(k), Some(v)) => {
                let open_l = open_slice.to_ascii_lowercase();
                let k_l = k.to_ascii_lowercase();
                let v_l = v.to_ascii_lowercase();
                open_l.contains(&format!("{k_l}=\"{v_l}\""))
                    || open_l.contains(&format!("{k_l}='{v_l}'"))
                    || (k_l == "class" && open_l.contains(&v_l))
            }
            _ => true,
        };
        if !attr_match {
            pos = open_end;
            continue;
        }
        if open_slice.ends_with("/>") || matches!(tag, "img" | "meta" | "link" | "input") {
            blocks.push(open_slice);
            pos = open_end;
            continue;
        }
        // Find matching close tag with nesting depth
        let mut depth = 1usize;
        let mut scan = open_end;
        let mut end = html.len();
        while scan < lower.len() {
            let next_open = lower[scan..].find(&open_pat).map(|o| scan + o);
            let next_close = lower[scan..].find(&close_pat).map(|c| scan + c);
            match (next_open, next_close) {
                (Some(o), Some(c)) if o < c => {
                    let after = o + open_pat.len();
                    if matches!(
                        lower.as_bytes().get(after).copied(),
                        Some(b' ' | b'>' | b'\t' | b'\n' | b'\r')
                    ) {
                        depth += 1;
                    }
                    scan = after;
                }
                (_, Some(c)) => {
                    depth -= 1;
                    if depth == 0 {
                        end = c + close_pat.len();
                        break;
                    }
                    scan = c + close_pat.len();
                }
                _ => break,
            }
        }
        blocks.push(&html[start..end]);
        // Advance past the opening tag (not `end`) so nested descendants of the
        // same tag (e.g. `class.neirong@div.4`) are visited in document order,
        // matching Legado/Jsoup `element.select(tag)` semantics.
        pos = open_end;
    }
    blocks
}

fn extract_attr(open_tag: &str, attr: &str) -> Option<String> {
    let lower = open_tag.to_ascii_lowercase();
    let pat_dq = format!("{attr}=\"");
    if let Some(i) = lower.find(&pat_dq) {
        let rest = &open_tag[i + pat_dq.len()..];
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].trim().to_string());
        }
    }
    let pat_sq = format!("{attr}='");
    if let Some(i) = lower.find(&pat_sq) {
        let rest = &open_tag[i + pat_sq.len()..];
        if let Some(end) = rest.find('\'') {
            return Some(rest[..end].trim().to_string());
        }
    }
    None
}

fn eval_html_elements<'a>(html: &'a str, rule: &str) -> Vec<&'a str> {
    let mut current = vec![html];
    let rule = rule.split("##").next().unwrap_or(rule).trim();
    for step in rule.split('@').map(str::trim).filter(|s| !s.is_empty()) {
        if matches!(step, "text" | "textNodes" | "ownText" | "html" | "all")
            || step.starts_with("href")
            || step.starts_with("src")
            || step.starts_with("data-")
        {
            continue;
        }
        let mut parts = step.split('.');
        let head = parts.next().unwrap_or("");
        let (tag, attr_k, attr_v, idx_str) = match head {
            "class" => ("div", Some("class"), parts.next(), parts.next()),
            "id" => ("div", Some("id"), parts.next(), parts.next()),
            "tag" => (parts.next().unwrap_or("div"), None, None, parts.next()),
            other => {
                // CSS shorthand like `div.book` or `div.book.0` or `a.0` or `li`
                let second = parts.next();
                let third = parts.next();
                match (second, third) {
                    (Some(s), t) if s.parse::<isize>().is_ok() => {
                        (other, None, None, Some(s).or(t))
                    }
                    (Some(cls), t) => (
                        if other.is_empty() { "div" } else { other },
                        Some("class"),
                        Some(cls),
                        t,
                    ),
                    (None, _) => (other, None, None, None),
                }
            }
        };
        let mut next = Vec::new();
        for block in current {
            let mut found = find_matching_tag_blocks(block, tag, attr_k, attr_v);
            if found.is_empty() && attr_k.is_some() && tag == "div" {
                // Legado `class.foo` can match any tag, fallback to common containers.
                for fallback_tag in [
                    "ul", "ol", "li", "tr", "p", "span", "a", "dd", "dt", "section", "article",
                    "table", "tbody",
                ] {
                    found = find_matching_tag_blocks(block, fallback_tag, attr_k, attr_v);
                    if !found.is_empty() {
                        break;
                    }
                }
            }
            if let Some(idx_s) = idx_str {
                if let Ok(idx) = idx_s.parse::<isize>() {
                    let resolved = if idx < 0 {
                        found.len().checked_sub(idx.unsigned_abs())
                    } else {
                        Some(idx as usize)
                    };
                    if let Some(item) = resolved.and_then(|i| found.get(i)) {
                        next.push(*item);
                    }
                } else {
                    next.extend(found);
                }
            } else {
                next.extend(found);
            }
        }
        current = next;
    }
    current
}

fn eval_html_value(html: &str, rule: &str) -> String {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let clean_rule = trimmed.split("##").next().unwrap_or(trimmed).trim();
    let last_step = clean_rule.rsplit('@').next().unwrap_or("text").trim();
    let elems = eval_html_elements(html, clean_rule);
    let Some(first) = elems.first() else {
        return String::new();
    };
    match last_step {
        "html" | "all" => (*first).to_string(),
        "href" | "src" | "content" => extract_attr(first, last_step).unwrap_or_default(),
        s if s.starts_with("data-") => extract_attr(first, s).unwrap_or_default(),
        _ => strip_html_tags(first),
    }
}

/// Search a local Legado book source with `query`.
pub fn search_legado_source(
    source: &LocalBookSource,
    query: &str,
    page: u32,
    policy: &Policy,
) -> Result<inkread_core::booksource::SearchResponse, String> {
    if source.search_url.trim().is_empty() {
        return Err(format!("书源「{}」未配置搜索地址", source.book_source_name));
    }
    let (body, _) = send_legado_request(
        &source.book_source_url,
        &source.search_url,
        Some(query),
        page,
        source.header.as_deref(),
        policy,
    )?;
    let trimmed = body.trim();
    let mut books = Vec::new();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        let root: serde_json::Value = serde_json::from_str(trimmed).map_err(|e| e.to_string())?;
        let items = eval_json_path(&root, &source.rule_search.book_list);
        for item in items {
            let name = eval_json_path(item, &source.rule_search.name)
                .first()
                .map(|v| json_val_to_string(v))
                .unwrap_or_default();
            let raw_url = eval_json_path(item, &source.rule_search.book_url)
                .first()
                .map(|v| json_val_to_string(v))
                .unwrap_or_default();
            if name.is_empty() || raw_url.is_empty() {
                continue;
            }
            let book_url = resolve_source_url(&source.book_source_url, &raw_url)
                .map(|u| u.to_string())
                .unwrap_or(raw_url);
            let author = eval_json_path(item, &source.rule_search.author)
                .first()
                .map(|v| json_val_to_string(v))
                .unwrap_or_default();
            let latest = eval_json_path(item, &source.rule_search.last_chapter)
                .first()
                .map(|v| json_val_to_string(v))
                .filter(|s| !s.is_empty());
            books.push(inkread_core::booksource::SearchBook {
                source_book_key: format!("{}|{}", source.book_source_url, book_url),
                source_url: source.book_source_url.clone(),
                source_name: source.book_source_name.clone(),
                book_url,
                name,
                author,
                cover_url: None,
                intro: None,
                latest_chapter: latest,
                kind: None,
                word_count: None,
            });
        }
    } else {
        let blocks = eval_html_elements(&body, &source.rule_search.book_list);
        for block in blocks {
            let name = eval_html_value(block, &source.rule_search.name);
            let raw_url = eval_html_value(block, &source.rule_search.book_url);
            if name.is_empty() || raw_url.is_empty() {
                continue;
            }
            let book_url = resolve_source_url(&source.book_source_url, &raw_url)
                .map(|u| u.to_string())
                .unwrap_or(raw_url);
            let author = eval_html_value(block, &source.rule_search.author);
            let latest = {
                let s = eval_html_value(block, &source.rule_search.last_chapter);
                (!s.is_empty()).then_some(s)
            };
            books.push(inkread_core::booksource::SearchBook {
                source_book_key: format!("{}|{}", source.book_source_url, book_url),
                source_url: source.book_source_url.clone(),
                source_name: source.book_source_name.clone(),
                book_url,
                name,
                author,
                cover_url: None,
                intro: None,
                latest_chapter: latest,
                kind: None,
                word_count: None,
            });
        }
    }
    Ok(inkread_core::booksource::SearchResponse {
        ok: true,
        query: Some(query.to_string()),
        page,
        has_more: false,
        books,
    })
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_stored_zip(entries: &[(&str, &[u8])], out: &mut File) -> std::io::Result<()> {
    let mut central = Vec::new();
    let mut offset = 0u32;
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let name_len = name_bytes.len() as u16;
        // Local file header
        let mut local = Vec::with_capacity(30 + name_bytes.len());
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes()); // version needed
        local.extend_from_slice(&0u16.to_le_bytes()); // flags
        local.extend_from_slice(&0u16.to_le_bytes()); // method 0 = stored
        local.extend_from_slice(&0u16.to_le_bytes()); // mod time
        local.extend_from_slice(&0u16.to_le_bytes()); // mod date
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&size.to_le_bytes());
        local.extend_from_slice(&size.to_le_bytes());
        local.extend_from_slice(&name_len.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes()); // extra len
        local.extend_from_slice(name_bytes);
        out.write_all(&local)?;
        out.write_all(data)?;

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method stored
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);

        offset = offset
            .saturating_add(local.len() as u32)
            .saturating_add(size);
    }
    let central_size = central.len() as u32;
    let count = entries.len() as u16;
    out.write_all(&central)?;
    // End of central directory
    let mut eocd = Vec::with_capacity(22);
    eocd.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&count.to_le_bytes());
    eocd.extend_from_slice(&count.to_le_bytes());
    eocd.extend_from_slice(&central_size.to_le_bytes());
    eocd.extend_from_slice(&offset.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    out.write_all(&eocd)?;
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const EPUB_STYLESHEET: &str = "\
body { line-height: 1.75; margin: 0; padding: 0; }\n\
h1 { font-size: 1.35em; line-height: 1.4; margin: 0.6em 0 1em 0; text-indent: 0; font-weight: bold; }\n\
p { text-indent: 2em; margin: 0.45em 0; }\n";

fn render_chapter_xhtml(title: &str, content_text: &str) -> String {
    let paragraphs: String = content_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| format!("<p>{}</p>", xml_escape(l)))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.1//EN\" \"http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd\">\n\
         <html xmlns=\"http://www.w3.org/1999/xhtml\">\n\
         <head><title>{}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\n\
         <body><h1>{}</h1>\n{}\n</body></html>",
        xml_escape(title),
        xml_escape(title),
        paragraphs
    )
}

fn package_chapters_to_epub(
    book_name: &str,
    author: &str,
    rendered_chapters: Vec<(String, String)>,
    dir: &Path,
    cancel: &AtomicBool,
) -> Result<(DownloadedEpub, usize), String> {
    let total = rendered_chapters.len();
    let container_xml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
        <rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n\
        </container>";
    let mut manifest = String::new();
    let mut spine = String::new();
    let mut nav_points = String::new();
    for (i, (title, _)) in rendered_chapters.iter().enumerate() {
        let id = format!("ch{:04}", i + 1);
        let href = format!("{id}.xhtml");
        manifest.push_str(&format!(
            "<item id=\"{id}\" href=\"{href}\" media-type=\"application/xhtml+xml\"/>\n"
        ));
        spine.push_str(&format!("<itemref idref=\"{id}\"/>\n"));
        nav_points.push_str(&format!(
            "<navPoint id=\"nav-{}\" playOrder=\"{}\"><navLabel><text>{}</text></navLabel><content src=\"{href}\"/></navPoint>\n",
            i + 1,
            i + 1,
            xml_escape(title)
        ));
    }
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <package xmlns=\"http://www.idpf.org/2007/opf\" unique-identifier=\"bookid\" version=\"2.0\">\n\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n\
         <dc:title>{}</dc:title>\n\
         <dc:creator>{}</dc:creator>\n\
         <dc:language>zh</dc:language>\n\
         <dc:identifier id=\"bookid\">moyue-booksource</dc:identifier>\n\
         </metadata>\n\
         <manifest>\n\
         <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n\
         <item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n\
         {manifest}</manifest>\n\
         <spine toc=\"ncx\">\n{spine}</spine>\n</package>",
        xml_escape(book_name),
        xml_escape(author)
    );
    let ncx = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n\
         <head><meta name=\"dtb:uid\" content=\"moyue-booksource\"/></head>\n\
         <docTitle><text>{}</text></docTitle>\n\
         <navMap>\n{nav_points}</navMap>\n</ncx>",
        xml_escape(book_name)
    );

    let mut owned_entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(rendered_chapters.len() + 5);
    owned_entries.push(("mimetype".into(), b"application/epub+zip".to_vec()));
    owned_entries.push(("META-INF/container.xml".into(), container_xml.to_vec()));
    owned_entries.push(("OEBPS/content.opf".into(), opf.into_bytes()));
    owned_entries.push(("OEBPS/toc.ncx".into(), ncx.into_bytes()));
    owned_entries.push(("OEBPS/style.css".into(), EPUB_STYLESHEET.as_bytes().to_vec()));
    for (i, (_, xhtml)) in rendered_chapters.into_iter().enumerate() {
        owned_entries.push((format!("OEBPS/ch{:04}.xhtml", i + 1), xhtml.into_bytes()));
    }
    let refs: Vec<(&str, &[u8])> = owned_entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();

    let (part, mut file) = create_part(dir).map_err(|e| e.to_string())?;
    let res = (|| -> Result<DownloadedEpub, String> {
        write_stored_zip(&refs, &mut file).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        let bytes = file.metadata().map_err(|e| e.to_string())?.len();
        file.rewind().map_err(|e| e.to_string())?;
        let book_hash = partial_md5(&mut file).map_err(|e| e.to_string())?;
        drop(file);
        let stem = safe_name(book_name, 120, "booksource-book");
        let path = publish_epub(&part, dir, &stem, cancel).map_err(|e| e.to_string())?;
        Ok(DownloadedEpub {
            path,
            book_hash,
            bytes,
        })
    })();
    if res.is_err() {
        let _ = fs::remove_file(&part);
    }
    res.map(|ep| (ep, total))
}

/// Extract readable chapter paragraphs from an arbitrary HTML page by stripping
/// scripts, styles, navigation chrome, and boilerplate containers.
fn extract_readable_article_text(html: &str) -> String {
    for candidate_rule in [
        "id.txt",
        "id.content",
        "id.chaptercontent",
        "id.booktxt",
        "id.booktext",
        "id.nr1",
        "id.TextContent",
        "class.content",
        "class.read-content",
        "class.showtxt",
        "class.txtnav",
        "tag.article",
    ] {
        let blocks = eval_html_elements(html, candidate_rule);
        if let Some(first) = blocks.first() {
            let text = strip_html_tags(first);
            if text.chars().count() >= 20 {
                return text;
            }
        }
    }
    // Strip nav/header/footer/aside/form blocks before falling back to body text.
    let mut cleaned = html.to_string();
    for noise_tag in ["nav", "header", "footer", "aside", "form"] {
        for block in find_matching_tag_blocks(html, noise_tag, None, None) {
            cleaned = cleaned.replace(block, "");
        }
    }
    let body_blocks = eval_html_elements(&cleaned, "tag.body");
    let target = body_blocks.first().copied().unwrap_or(cleaned.as_str());
    strip_html_tags(target)
}

/// Resolve a 1-based inclusive chapter range `(start, end)` against `total_all`
/// chapters, returning `(start_idx, end_idx, is_partial)` as 0-based `[start_idx..end_idx)`.
fn resolve_chapter_slice(
    total_all: usize,
    chapter_range: Option<(usize, usize)>,
) -> (usize, usize, bool) {
    let capped_total = total_all.min(MAX_DIRECT_CHAPTERS);
    if capped_total == 0 {
        return (0, 0, false);
    }
    let Some((raw_start, raw_end)) = chapter_range else {
        return (0, capped_total, false);
    };
    let start_idx = raw_start.saturating_sub(1).min(total_all.saturating_sub(1));
    let mut end_idx = raw_end.max(start_idx + 1).min(total_all);
    if end_idx - start_idx > MAX_DIRECT_CHAPTERS {
        end_idx = start_idx + MAX_DIRECT_CHAPTERS;
    }
    let is_partial = start_idx > 0 || end_idx < total_all;
    (start_idx, end_idx, is_partial)
}

fn ranged_book_title(book_name: &str, start_idx: usize, end_idx: usize, is_partial: bool) -> String {
    if is_partial {
        format!("{book_name} (第{}-{}章)", start_idx + 1, end_idx)
    } else {
        book_name.to_string()
    }
}

/// Download chapters directly from origin chapter URLs obtained via `/api/v1/book/toc`
/// and package them into an EPUB file on the device.
pub fn download_direct_from_toc_chapters(
    book: &inkread_core::booksource::SearchBook,
    chapters: &[inkread_core::booksource::ChapterInfo],
    dir: &Path,
    policy: &Policy,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(DownloadedEpub, usize), String> {
    download_direct_from_toc_chapters_range(book, chapters, None, dir, policy, cancel, progress)
}

/// Download an optional 1-based inclusive chapter range directly from origin chapter URLs
/// and package them into an EPUB file on the device.
pub fn download_direct_from_toc_chapters_range(
    book: &inkread_core::booksource::SearchBook,
    chapters: &[inkread_core::booksource::ChapterInfo],
    chapter_range: Option<(usize, usize)>,
    dir: &Path,
    policy: &Policy,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(DownloadedEpub, usize), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    if chapters.is_empty() {
        return Err("章节目录为空".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (start_idx, end_idx, is_partial) = resolve_chapter_slice(chapters.len(), chapter_range);
    let selected = &chapters[start_idx..end_idx];
    let total = selected.len();
    let mut rendered_chapters: Vec<(String, String)> = Vec::with_capacity(total);
    for (idx, chapter) in selected.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        progress(idx, total);
        let (ch_body, _) = send_legado_request_with_retry(
            &book.source_url,
            &chapter.url,
            None,
            1,
            None,
            policy,
            Some(cancel),
        )?;
        let content_text = extract_readable_article_text(&ch_body);
        let xhtml = render_chapter_xhtml(&chapter.title, &content_text);
        rendered_chapters.push((chapter.title.clone(), xhtml));
    }
    progress(total, total);
    let title = ranged_book_title(&book.name, start_idx, end_idx, is_partial);
    package_chapters_to_epub(&title, &book.author, rendered_chapters, dir, cancel)
}

/// Fetch and parse a book's chapter list `(title, url)` from a Legado book source.
pub fn fetch_legado_toc(
    source: &LocalBookSource,
    book: &inkread_core::booksource::SearchBook,
    policy: &Policy,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<(String, String)>, String> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("cancelled".into());
    }
    let extra_headers = source.header.as_deref();
    let (info_body, _) = send_legado_request_with_retry(
        &source.book_source_url,
        &book.book_url,
        None,
        1,
        extra_headers,
        policy,
        cancel,
    )?;
    let toc_body = if !source.rule_book_info.toc_url.trim().is_empty() {
        let toc_url = if info_body.trim_start().starts_with('{') {
            serde_json::from_str::<serde_json::Value>(&info_body)
                .ok()
                .and_then(|v| {
                    eval_json_path(&v, &source.rule_book_info.toc_url)
                        .first()
                        .map(|n| json_val_to_string(n))
                })
                .unwrap_or_default()
        } else {
            eval_html_value(&info_body, &source.rule_book_info.toc_url)
        };
        if !toc_url.is_empty() && toc_url != book.book_url {
            send_legado_request_with_retry(
                &source.book_source_url,
                &toc_url,
                None,
                1,
                extra_headers,
                policy,
                cancel,
            )?
            .0
        } else {
            info_body
        }
    } else {
        info_body
    };

    let mut chapters: Vec<(String, String)> = Vec::new();
    if toc_body.trim_start().starts_with('{') || toc_body.trim_start().starts_with('[') {
        if let Ok(root) = serde_json::from_str::<serde_json::Value>(&toc_body) {
            for item in eval_json_path(&root, &source.rule_toc.chapter_list) {
                let title = eval_json_path(item, &source.rule_toc.chapter_name)
                    .first()
                    .map(|v| json_val_to_string(v))
                    .unwrap_or_default();
                let url = eval_json_path(item, &source.rule_toc.chapter_url)
                    .first()
                    .map(|v| json_val_to_string(v))
                    .unwrap_or_default();
                if !title.is_empty() && !url.is_empty() {
                    chapters.push((title, url));
                }
            }
        }
    } else {
        for block in eval_html_elements(&toc_body, &source.rule_toc.chapter_list) {
            let title = eval_html_value(block, &source.rule_toc.chapter_name);
            let url = eval_html_value(block, &source.rule_toc.chapter_url);
            if !title.is_empty() && !url.is_empty() {
                chapters.push((title, url));
            }
        }
    }
    if chapters.is_empty() {
        return Err("未解析到章节目录".into());
    }
    Ok(chapters)
}

/// Download chapters from a local Legado book source and package them into an EPUB file.
pub fn download_legado_epub(
    source: &LocalBookSource,
    book: &inkread_core::booksource::SearchBook,
    dir: &Path,
    policy: &Policy,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(DownloadedEpub, usize), String> {
    download_legado_epub_range(source, book, None, None, dir, policy, cancel, progress)
}

/// Read existing `(title, xhtml)` chapters from a stored-ZIP EPUB produced by
/// [`package_chapters_to_epub`], preserving chapter order so incremental updates
/// can append newly published chapters without re-downloading existing ones.
pub fn read_stored_epub_chapters(epub_path: &Path) -> Result<Vec<(String, String)>, String> {
    let bytes = fs::read(epub_path).map_err(|e| format!("读取本地 EPUB 失败: {e}"))?;
    let mut pos = 0usize;
    let mut ncx_titles: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut chapter_entries: Vec<(String, String)> = Vec::new();

    while pos + 30 <= bytes.len() {
        let sig = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        if sig != 0x0403_4b50 {
            break;
        }
        let method = u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]);
        let comp_size = u32::from_le_bytes([
            bytes[pos + 18],
            bytes[pos + 19],
            bytes[pos + 20],
            bytes[pos + 21],
        ]) as usize;
        let name_len = u16::from_le_bytes([bytes[pos + 26], bytes[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        let data_end = data_start.saturating_add(comp_size);
        if data_end > bytes.len() {
            return Err("本地 EPUB 结构不完整".into());
        }
        if method != 0 {
            return Err("本地 EPUB 非未压缩格式，无法增量合并".into());
        }
        let name = std::str::from_utf8(&bytes[name_start..name_start + name_len])
            .unwrap_or_default()
            .to_string();
        let data = &bytes[data_start..data_end];
        if name == "OEBPS/toc.ncx" {
            if let Ok(xml) = std::str::from_utf8(data) {
                if let Ok(doc) = roxmltree::Document::parse(xml) {
                    for node in doc.descendants().filter(|n| n.has_tag_name("navPoint")) {
                        let title = node
                            .descendants()
                            .find(|n| n.has_tag_name("text"))
                            .and_then(|n| n.text())
                            .map(str::trim)
                            .unwrap_or_default();
                        let src = node
                            .descendants()
                            .find(|n| n.has_tag_name("content"))
                            .and_then(|n| n.attribute("src"))
                            .map(str::trim)
                            .unwrap_or_default();
                        if !title.is_empty() && !src.is_empty() {
                            ncx_titles.insert(format!("OEBPS/{src}"), title.to_string());
                        }
                    }
                }
            }
        } else if name.starts_with("OEBPS/ch") && name.ends_with(".xhtml") {
            let xhtml = String::from_utf8_lossy(data).into_owned();
            chapter_entries.push((name, xhtml));
        }
        pos = data_end;
    }

    if chapter_entries.is_empty() {
        return Err("本地 EPUB 中未找到可合并的章节".into());
    }
    chapter_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Vec::with_capacity(chapter_entries.len());
    for (idx, (entry_name, xhtml)) in chapter_entries.into_iter().enumerate() {
        let title = ncx_titles
            .remove(&entry_name)
            .or_else(|| {
                roxmltree::Document::parse(&xhtml).ok().and_then(|doc| {
                    doc.descendants()
                        .find(|n| n.has_tag_name("h1") || n.has_tag_name("title"))
                        .and_then(|n| n.text())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                })
            })
            .unwrap_or_else(|| format!("第 {} 章", idx + 1));
        out.push((title, xhtml));
    }
    Ok(out)
}

/// Download an optional 1-based inclusive chapter range from a Legado book source
/// (reusing `prefetched_chapters` when already fetched for the range picker).
pub fn download_legado_epub_range(
    source: &LocalBookSource,
    book: &inkread_core::booksource::SearchBook,
    chapter_range: Option<(usize, usize)>,
    prefetched_chapters: Option<Vec<(String, String)>>,
    dir: &Path,
    policy: &Policy,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(DownloadedEpub, usize), String> {
    download_legado_epub_internal(
        source,
        book,
        Vec::new(),
        None,
        chapter_range,
        prefetched_chapters,
        dir,
        policy,
        cancel,
        progress,
    )
}

/// Incrementally fetch chapters in `append_range` (1-based inclusive) from a Legado
/// book source, append them after `existing_chapters`, and package the merged EPUB.
/// `merged_start_chapter` is the 1-based start chapter of `existing_chapters` (usually 1).
#[allow(clippy::too_many_arguments)]
pub fn download_legado_epub_append(
    source: &LocalBookSource,
    book: &inkread_core::booksource::SearchBook,
    existing_chapters: Vec<(String, String)>,
    merged_start_chapter: usize,
    append_range: (usize, usize),
    prefetched_chapters: Option<Vec<(String, String)>>,
    dir: &Path,
    policy: &Policy,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(DownloadedEpub, usize), String> {
    download_legado_epub_internal(
        source,
        book,
        existing_chapters,
        Some(merged_start_chapter),
        Some(append_range),
        prefetched_chapters,
        dir,
        policy,
        cancel,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn download_legado_epub_internal(
    source: &LocalBookSource,
    book: &inkread_core::booksource::SearchBook,
    existing_chapters: Vec<(String, String)>,
    merged_start_chapter: Option<usize>,
    chapter_range: Option<(usize, usize)>,
    prefetched_chapters: Option<Vec<(String, String)>>,
    dir: &Path,
    policy: &Policy,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(DownloadedEpub, usize), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let extra_headers = source.header.as_deref();
    let chapters = match prefetched_chapters {
        Some(list) if !list.is_empty() => list,
        _ => fetch_legado_toc(source, book, policy, Some(cancel))?,
    };
    let (start_idx, end_idx, is_partial) = resolve_chapter_slice(chapters.len(), chapter_range);
    let selected = &chapters[start_idx..end_idx];
    let total = selected.len();
    let mut newly_rendered: Vec<(String, String)> = Vec::with_capacity(total);
    for (idx, (ch_title, ch_url)) in selected.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        progress(idx, total);
        let (ch_body, _) = send_legado_request_with_retry(
            &source.book_source_url,
            ch_url,
            None,
            1,
            extra_headers,
            policy,
            Some(cancel),
        )?;
        let mut content_text = if ch_body.trim_start().starts_with('{') {
            serde_json::from_str::<serde_json::Value>(&ch_body)
                .ok()
                .and_then(|v| {
                    eval_json_path(&v, &source.rule_content.content)
                        .first()
                        .map(|n| strip_html_tags(&json_val_to_string(n)))
                })
                .unwrap_or_default()
        } else {
            eval_html_value(&ch_body, &source.rule_content.content)
        };
        if content_text.trim().is_empty() && !ch_body.trim_start().starts_with('{') {
            content_text = extract_readable_article_text(&ch_body);
        }
        let xhtml = render_chapter_xhtml(ch_title, &content_text);
        newly_rendered.push((ch_title.clone(), xhtml));
        if idx == 2 && newly_rendered.iter().all(|(_, x)| !x.contains("<p>")) {
            return Err("未能提取章节正文（书源正文规则可能已失效）".into());
        }
    }
    progress(total, total);
    let (effective_start_idx, effective_is_partial) = match merged_start_chapter {
        Some(ms) => {
            let s_idx = ms.saturating_sub(1);
            (s_idx, s_idx > 0 || end_idx < chapters.len())
        }
        None => (start_idx, is_partial),
    };
    let mut all_rendered = existing_chapters;
    all_rendered.extend(newly_rendered);
    let title = ranged_book_title(&book.name, effective_start_idx, end_idx, effective_is_partial);
    package_chapters_to_epub(&title, &book.author, all_rendered, dir, cancel)
}

/// Incrementally fetch chapters in `append_range` (1-based inclusive) directly from
/// gateway TOC chapter URLs, append them after `existing_chapters`, and package the merged EPUB.
#[allow(clippy::too_many_arguments)]
pub fn download_direct_from_toc_chapters_append(
    book: &inkread_core::booksource::SearchBook,
    chapters: &[inkread_core::booksource::ChapterInfo],
    existing_chapters: Vec<(String, String)>,
    merged_start_chapter: usize,
    append_range: (usize, usize),
    dir: &Path,
    policy: &Policy,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(DownloadedEpub, usize), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    if chapters.is_empty() {
        return Err("章节目录为空".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (start_idx, end_idx, _) = resolve_chapter_slice(chapters.len(), Some(append_range));
    let selected = &chapters[start_idx..end_idx];
    let total = selected.len();
    let mut newly_rendered: Vec<(String, String)> = Vec::with_capacity(total);
    for (idx, chapter) in selected.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        progress(idx, total);
        let (ch_body, _) = send_legado_request_with_retry(
            &book.source_url,
            &chapter.url,
            None,
            1,
            None,
            policy,
            Some(cancel),
        )?;
        let content_text = extract_readable_article_text(&ch_body);
        let xhtml = render_chapter_xhtml(&chapter.title, &content_text);
        newly_rendered.push((chapter.title.clone(), xhtml));
    }
    progress(total, total);
    let s_idx = merged_start_chapter.saturating_sub(1);
    let is_partial = s_idx > 0 || end_idx < chapters.len();
    let mut all_rendered = existing_chapters;
    all_rendered.extend(newly_rendered);
    let title = ranged_book_title(&book.name, s_idx, end_idx, is_partial);
    package_chapters_to_epub(&title, &book.author, all_rendered, dir, cancel)
}

/// Payload delivered by the LAN QR BookSource import page.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
pub enum BookSourceImportPayload {
    Json(String),
    Url(String),
}

/// Ephemeral LAN HTTP server for scanning a QR code and dragging/dropping a book source JSON or URL.
pub struct BookSourceImportServer {
    url: String,
    rx: std::sync::mpsc::Receiver<BookSourceImportPayload>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    _firewall: crate::transfer::firewall::Firewall,
}

impl BookSourceImportServer {
    /// Start listening on the device's Wi-Fi interface (or loopback if unavailable).
    pub fn start() -> Result<Self, String> {
        use std::net::{Shutdown, TcpListener};
        let ip = crate::transfer::local::address_of(crate::transfer::local::WLAN)
            .unwrap_or(std::net::Ipv4Addr::LOCALHOST);
        let listener = TcpListener::bind((ip, 8089))
            .or_else(|_| TcpListener::bind((ip, 0)))
            .map_err(|e| format!("无法启动局域网导入服务: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("无法获取端口: {e}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("无法设置非阻塞模式: {e}"))?;
        let mut firewall =
            crate::transfer::firewall::Firewall::new(port, crate::transfer::local::WLAN);
        let _ = firewall.open();
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let addr_str = format!("http://{ip}:{port}");
        let handle = std::thread::Builder::new()
            .name("booksource-import".into())
            .spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                            handle_import_conn(&mut stream, &tx);
                            let _ = stream.shutdown(Shutdown::Both);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(80));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("无法启动导入线程: {e}"))?;
        Ok(Self {
            url: addr_str,
            rx,
            stop,
            handle: Some(handle),
            _firewall: firewall,
        })
    }

    /// URL encoded into the QR code on the Kindle screen.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Non-blocking poll for any submitted JSON or URL payload.
    pub fn try_recv(&self) -> Option<BookSourceImportPayload> {
        self.rx.try_recv().ok()
    }
}

impl Drop for BookSourceImportServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_import_conn(
    stream: &mut std::net::TcpStream,
    tx: &std::sync::mpsc::Sender<BookSourceImportPayload>,
) {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if buf.len() > 16 * 1024 {
                    return;
                }
            }
            Err(_) => return,
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let first_line = head.lines().next().unwrap_or("");
    let is_post = first_line.starts_with("POST ");
    if !is_post {
        let html = BOOKSOURCE_IMPORT_HTML;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            html.len(),
            html
        );
        let _ = stream.write_all(resp.as_bytes());
        return;
    }
    let content_len: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0)
        .min(4 * 1024 * 1024);
    while buf.len() - header_end < content_len {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body = &buf[header_end..buf.len().min(header_end + content_len)];
    let (status, msg) = match serde_json::from_slice::<BookSourceImportPayload>(body) {
        Ok(payload) => {
            let _ = tx.send(payload);
            ("200 OK", "已发送到墨阅 Kindle，请查看设备屏幕")
        }
        Err(_) => ("400 Bad Request", "无效的提交格式"),
    };
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        msg.len(),
        msg
    );
    let _ = stream.write_all(resp.as_bytes());
}

const BOOKSOURCE_IMPORT_HTML: &str = r#"<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>墨阅云书源导入</title>
<style>
body{font-family:system-ui,sans-serif;max-width:520px;margin:24px auto;padding:0 16px;color:#111}
h2{margin:0 0 12px}
#drop{border:2px dashed #444;border-radius:12px;padding:28px 16px;text-align:center;margin-bottom:16px;cursor:pointer}
textarea,input[type=url]{width:100%;box-sizing:border-box;padding:10px;border:1px solid #888;border-radius:8px;font-size:14px;margin:6px 0 12px}
button{width:100%;padding:12px;background:#111;color:#fff;border:0;border-radius:10px;font-size:16px;cursor:pointer}
#msg{margin-top:12px;font-weight:600}
</style></head><body>
<h2>墨阅云书源导入</h2>
<div id="drop">拖入书源 .json 文件，或点击选择文件<input id="file" type="file" accept=".json,application/json" style="display:none"></div>
<label>或粘贴书源 JSON：</label>
<textarea id="json" rows="6" placeholder='[{"bookSourceName":"...","bookSourceUrl":"https://..."}]'></textarea>
<button onclick="send('json',document.getElementById('json').value)">导入 JSON 书源</button>
<hr style="margin:18px 0">
<label>或填写在线书源地址 (URL)：</label>
<input id="url" type="url" placeholder="https://example.com/booksource.json">
<button onclick="send('url',document.getElementById('url').value)">导入在线书源</button>
<div id="msg"></div>
<script>
const d=document.getElementById('drop'),f=document.getElementById('file'),m=document.getElementById('msg');
d.onclick=()=>f.click();
d.ondragover=e=>{e.preventDefault();d.style.background='#eee'};
d.ondragleave=()=>{d.style.background=''};
d.ondrop=e=>{e.preventDefault();d.style.background='';if(e.dataTransfer.files[0])readFile(e.dataTransfer.files[0])};
f.onchange=()=>{if(f.files[0])readFile(f.files[0])};
function readFile(file){const r=new FileReader();r.onload=()=>{document.getElementById('json').value=r.result;send('json',r.result)};r.readAsText(file)}
async function send(kind,value){if(!value.trim()){m.textContent='内容不能为空';return}const res=await fetch('/import',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({kind,value})});m.textContent=await res.text()}
</script></body></html>"#;

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use inkread_core::booksource::{
        BookSourceClient, BuildEpubRequest, BuildTaskStatus, CheckUpdateBook,
    };

    use super::*;
    use crate::testserver::{Reply, Server};

    fn testdir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir()
            .join("aristotle-net-booksource-tests")
            .join(format!("{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn transport_drives_all_client_endpoints_against_local_server() {
        let server = Server::start(|req| {
            match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/moyue/sources/api/v1/device/register") => Reply::typed(
                200,
                "application/json",
                br#"{
                    "ok": true,
                    "device_id": "0123456789ABCDEF0123456789ABCDEF",
                    "device_token": "tok_local_1",
                    "pair_code": "XYZ789",
                    "pair_expires_at": 1796190000,
                    "manage_url": "http://127.0.0.1/moyue/sources/manage?code=XYZ789"
                }"#,
            ),
            ("GET", "/moyue/sources/api/v1/sources") => {
                if req.header("authorization") != Some("Bearer tok_local_1")
                    || req.header("x-device-id") != Some("0123456789ABCDEF0123456789ABCDEF")
                {
                    return Reply::typed(
                        401,
                        "application/json",
                        br#"{"ok":false,"code":"UNAUTHORIZED","message":"bad auth"}"#,
                    );
                }
                Reply::typed(
                    200,
                    "application/json",
                    r#"{"ok":true,"total":1,"enabled_count":1,"sources":[{"source_url":"https://s.example","source_name":"测试书源","enabled":true,"has_explore":true,"explore_categories":[{"title":"科幻","url":"https://s.example/scifi/{{page}}"}]}]}"#.as_bytes(),
                )
            }
            ("GET", path) if path.starts_with("/moyue/sources/api/v1/search?") => Reply::typed(
                200,
                "application/json",
                r#"{"ok":true,"query":"三体","page":1,"has_more":false,"books":[{"source_book_key":"k1","source_url":"https://s.example","source_name":"测试书源","book_url":"https://s.example/b/1","name":"三体","author":"刘慈欣"}]}"#.as_bytes(),
            ),
            ("POST", "/moyue/sources/api/v1/book/toc") => Reply::typed(
                200,
                "application/json",
                r#"{"ok":true,"source_book_key":"k1","name":"三体","author":"刘慈欣","total_chapters":1,"chapters":[{"index":0,"title":"第一章","url":"https://s.example/b/1/0"}]}"#.as_bytes(),
            ),
            ("POST", "/moyue/sources/api/v1/book/build-epub") => Reply::typed(
                202,
                "application/json",
                r#"{"ok":true,"task_id":"task_01","status":"ready","total_chapters":1,"done_chapters":1,"download_url":"/moyue/sources/api/v1/book/epub/task_01","source_book_key":"k1","error":null}"#.as_bytes(),
            ),
            ("POST", "/moyue/sources/api/v1/book/check-updates") => Reply::typed(
                200,
                "application/json",
                r#"{"ok":true,"updates":[{"source_book_key":"k1","total_chapters":2,"new_chapters":1,"latest_chapter":"第二章"}]}"#.as_bytes(),
            ),
            _ => Reply::typed(
                404,
                "application/json",
                br#"{"ok":false,"code":"NOT_FOUND","message":"not found"}"#,
            ),
        }
        });

        let base = server.url("/moyue/sources").to_string();
        let mut policy = Policy::open();
        policy.scoped = true;
        policy.ensure_allowed(&base);

        let transport = BookSourceTransport::new(policy);
        let cfg = BookSourceConfig::new(base, "0123456789ABCDEF0123456789ABCDEF", None);
        let mut client = BookSourceClient::new(cfg, transport);

        let reg = client.register_device("Kindle Oasis 2").unwrap();
        assert_eq!(reg.device_token, "tok_local_1");
        client.set_device_token(reg.device_token);

        let sources = client.list_sources().unwrap();
        assert_eq!(sources.enabled_count, 1);

        let search = client.search("三体", None, 1).unwrap();
        assert_eq!(search.books.len(), 1);

        let toc = client
            .get_book_toc("https://s.example", "https://s.example/b/1")
            .unwrap();
        assert_eq!(toc.chapters.len(), 1);

        let task = client
            .start_build_epub(&BuildEpubRequest {
                source_url: "https://s.example".into(),
                book_url: "https://s.example/b/1".into(),
                name: "三体".into(),
                author: "刘慈欣".into(),
                start_chapter: 0,
                end_chapter: None,
            })
            .unwrap();
        assert_eq!(task.status, BuildTaskStatus::Ready);

        let updates = client
            .check_updates(&[CheckUpdateBook {
                source_book_key: "k1".into(),
                source_url: "https://s.example".into(),
                book_url: "https://s.example/b/1".into(),
                cached_chapters: 1,
            }])
            .unwrap();
        assert_eq!(updates.updates[0].new_chapters, 1);
    }

    #[test]
    fn transport_blocks_public_http_and_unlisted_scoped_host() {
        let transport = BookSourceTransport::new(Policy::open());
        let err = transport
            .send(HttpRequest::new(
                "GET",
                "http://example.com/moyue/sources/api/v1/sources",
            ))
            .unwrap_err();
        assert!(matches!(err, TransportError::Blocked(_)), "{err:?}");

        let mut scoped = Policy::open();
        scoped.scoped = true;
        let scoped_transport = BookSourceTransport::new(scoped);
        let err = scoped_transport
            .send(HttpRequest::new(
                "GET",
                "http://127.0.0.1:9/moyue/sources/api/v1/sources",
            ))
            .unwrap_err();
        assert!(matches!(err, TransportError::Blocked(_)), "{err:?}");
    }

    fn local_config(server: &Server) -> BookSourceConfig {
        BookSourceConfig::new(
            server.url("/").to_string(),
            "0123456789ABCDEF0123456789ABCDEF",
            Some("test-token".into()),
        )
    }

    fn fetch(
        config: &BookSourceConfig,
        task: &str,
        dir: &Path,
    ) -> Result<DownloadedEpub, DownloadError> {
        download_epub(
            Policy::open(),
            config,
            task,
            "Book",
            dir,
            MAX_DOWNLOAD,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
    }

    #[test]
    fn stream_rejects_invalid_device_ids_before_any_request() {
        let server = Server::start(|_| Reply::text(200, "unexpected request"));
        let mut config = local_config(&server);
        let dir = testdir("invalid-device");
        for id in [
            "123",
            "0123456789abcdef0123456789abcdef",
            "0123456789ABCDEF0123456789ABCDE!",
            "0123456789ABCDEF0123456789ABCDé",
        ] {
            config.device_id = id.into();
            assert!(matches!(
                fetch(&config, "task", &dir),
                Err(DownloadError::Config(BookSourceError::Config(_)))
            ));
        }
        assert!(server.requests.lock().unwrap().is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn download_preserves_error_envelopes_and_rejects_non_epub_responses() {
        let long_error = format!(
            r#"{{"message":"{}","code":"BUILD_FAILED","ok":false}}"#,
            "x".repeat(5000)
        );
        let server = Server::start(move |req| match req.path.rsplit('/').next().unwrap() {
            "auth" => Reply::text(401, r#"{"code":"UNAUTHORIZED","message":"token expired"}"#),
            "bad" => Reply::text(422, r#"{"code":"NOT_FOUND","message":"missing task"}"#),
            "failed" => Reply::text(502, &long_error),
            "html" => Reply::typed(200, "text/html", b"<!doctype html>"),
            "json" => Reply::typed(200, "application/epub+zip", br#" {"ok":false}"#),
            "zip" => Reply::typed(200, "application/octet-stream", b"PK\x03\x04book"),
            _ => unreachable!(),
        });
        let config = local_config(&server);
        let client =
            BookSourceClient::new(config.clone(), BookSourceTransport::new(Policy::open()));
        let dir = testdir("download-contract");
        for (task, expected) in [
            ("auth", BookSourceError::Auth("token expired".into())),
            ("bad", BookSourceError::NotFound("missing task".into())),
            ("failed", BookSourceError::BuildFailed("x".repeat(200))),
        ] {
            assert_eq!(client.download_epub_bytes(task), Err(expected.clone()));
            assert!(matches!(
                fetch(&config, task, &dir),
                Err(DownloadError::Api(error)) if error == expected
            ));
        }
        for task in ["html", "json"] {
            assert!(matches!(
                fetch(&config, task, &dir),
                Err(DownloadError::Api(BookSourceError::BuildFailed(_)))
            ));
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let epub = fetch(&config, "zip", &dir).unwrap();
        assert_eq!(fs::read(epub.path).unwrap(), b"PK\x03\x04book");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn streaming_download_requires_content_length() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = BookSourceConfig::official(
            "0123456789ABCDEF0123456789ABCDEF",
            Some("test-token".into()),
        );
        config.server_url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = BufReader::new(&mut stream);
            let mut line = String::new();
            while req.read_line(&mut line).unwrap() != 0 && line != "\r\n" {
                line.clear();
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/epub+zip\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nPK\x03\x04\r\n0\r\n\r\n").unwrap();
        });
        let dir = testdir("download-without-length");
        assert!(matches!(
            fetch(&config, "task", &dir),
            Err(DownloadError::Api(BookSourceError::BuildFailed(message))) if message.contains("Content-Length")
        ));
        server.join().unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn redirects_block_disallowed_plaintext_and_strip_cross_origin_identity() {
        let destination =
            Server::start(|_| Reply::typed(200, "application/epub+zip", b"PK\x03\x04book"));
        let remote = destination.url("/final").to_string();
        let blocked = remote.replace("127.0.0.1", "127.0.0.2");
        let initial = Server::start(move |req| match req.path.rsplit('/').next().unwrap() {
            "blocked" => Reply::redirect(&blocked),
            "same" => Reply::redirect("/hop"),
            "hop" => Reply::typed(200, "application/epub+zip", b"PK\x03\x04book"),
            _ => Reply::redirect(&remote),
        });
        let config = local_config(&initial);
        let client =
            BookSourceClient::new(config.clone(), BookSourceTransport::new(Policy::open()));
        let dir = testdir("redirects");

        assert!(
            matches!(client.download_epub_bytes("blocked"), Err(BookSourceError::Network(message)) if message.contains("127.0.0.2") && message.contains("allowed"))
        );
        assert!(matches!(
            fetch(&config, "blocked", &dir),
            Err(DownloadError::Http(HttpError::NotAllowed(host))) if host.starts_with("127.0.0.2:")
        ));
        assert_eq!(
            client.download_epub_bytes("same").unwrap(),
            b"PK\x03\x04book"
        );
        let requests = initial.requests.lock().unwrap();
        let hop = requests.iter().find(|req| req.path == "/hop").unwrap();
        assert_eq!(hop.header("x-device-id"), Some(config.device_id.as_str()));
        drop(requests);

        client.download_epub_bytes("cross").unwrap();
        fetch(&config, "cross", &dir).unwrap();
        let requests = destination.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        for request in requests.iter() {
            assert_eq!(request.header("x-device-id"), None);
            assert_eq!(request.header("authorization"), None);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn concurrent_same_name_downloads_use_separate_parts_and_final_paths() {
        let server = Server::start(|req| {
            let task = req.path.rsplit('/').next().unwrap();
            let mut bytes = b"PK\x03\x04".to_vec();
            bytes.extend_from_slice(task.as_bytes());
            Reply::typed(200, "application/epub+zip", &bytes)
        });
        let config = local_config(&server);
        let dir = testdir("concurrent");
        let (first, second) = std::thread::scope(|scope| {
            let (paused, wait_for_pause) = std::sync::mpsc::channel();
            let (resume_first, first_resume) = std::sync::mpsc::channel();
            let (resume_second, second_resume) = std::sync::mpsc::channel();
            let worker = |task,
                          paused: std::sync::mpsc::Sender<()>,
                          resume: std::sync::mpsc::Receiver<()>| {
                let mut first_chunk = true;
                download_epub(
                    Policy::open(),
                    &config,
                    task,
                    "Book",
                    &dir,
                    MAX_DOWNLOAD,
                    &AtomicBool::new(false),
                    &mut |_, _| {
                        if first_chunk {
                            first_chunk = false;
                            paused.send(()).unwrap();
                            resume.recv().unwrap();
                        }
                    },
                )
                .unwrap()
            };
            let first_paused = paused.clone();
            let first = scope.spawn(move || worker("first", first_paused, first_resume));
            let second = scope.spawn(move || worker("second", paused, second_resume));
            for _ in 0..2 {
                wait_for_pause.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            let parts = fs::read_dir(&dir)
                .unwrap()
                .filter(|entry| {
                    entry
                        .as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|ext| ext == "part")
                })
                .count();
            resume_first.send(()).unwrap();
            resume_second.send(()).unwrap();
            assert_eq!(parts, 2);
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(first.path, second.path);
        assert_eq!(fs::read(first.path).unwrap(), b"PK\x03\x04first");
        assert_eq!(fs::read(second.path).unwrap(), b"PK\x03\x04second");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cancellation_at_publish_leaves_the_final_path_untouched() {
        let dir = testdir("cancel-at-publish");
        let (part, mut file) = create_part(&dir).unwrap();
        file.write_all(b"PK\x03\x04book").unwrap();
        file.sync_all().unwrap();
        partial_md5(&mut file).unwrap();
        drop(file);
        assert!(matches!(
            publish_epub(&part, &dir, "Book", &AtomicBool::new(true)),
            Err(DownloadError::Cancelled)
        ));
        assert!(part.exists());
        assert!(!dir.join("Book.epub").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn download_epub_streams_hashes_reports_progress_and_deduplicates_name() {
        let epub_payload = b"PK\x03\x04moyue-booksource-epub-content".repeat(512);
        let expected_hash = partial_md5(&mut Cursor::new(epub_payload.clone())).unwrap();
        let body_clone = epub_payload.clone();

        let server = Server::start(move |req| {
            if req.path == "/moyue/sources/api/v1/book/epub/task_abc123"
                && req.header("x-device-id") == Some("0123456789ABCDEF0123456789ABCDEF")
                && req.header("authorization") == Some("Bearer tok_stream")
            {
                Reply::typed(200, "application/epub+zip", &body_clone)
            } else {
                Reply::text(401, "unauthorized")
            }
        });

        let config = BookSourceConfig::new(
            server.url("/moyue/sources").to_string(),
            "0123456789ABCDEF0123456789ABCDEF",
            Some("tok_stream".to_string()),
        );
        let dir = testdir("download-ok");
        let cancel = AtomicBool::new(false);
        let mut last_progress = (0u64, None);

        let first = download_epub(
            Policy::open(),
            &config,
            "task_abc123",
            "三体 / 第一部",
            &dir,
            MAX_DOWNLOAD,
            &cancel,
            &mut |done, total| last_progress = (done, total),
        )
        .unwrap();

        assert_eq!(first.path, dir.join("三体 - 第一部.epub"));
        assert_eq!(first.bytes, epub_payload.len() as u64);
        assert_eq!(first.book_hash, expected_hash);
        assert_eq!(fs::read(&first.path).unwrap(), epub_payload);
        assert_eq!(
            last_progress,
            (epub_payload.len() as u64, Some(epub_payload.len() as u64))
        );

        // Downloading via BuildEpubTask.download_url produces a unique "(2)" file.
        let task = BuildEpubTask {
            ok: true,
            task_id: "task_abc123".into(),
            status: BuildTaskStatus::Ready,
            total_chapters: 10,
            done_chapters: 10,
            download_url: Some("/moyue/sources/api/v1/book/epub/task_abc123".into()),
            source_book_key: "stable_id".into(),
            error: None,
        };
        let second = download_epub_from_task(
            Policy::open(),
            &config,
            &task,
            "三体 / 第一部",
            &dir,
            MAX_DOWNLOAD,
            &cancel,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(second.path, dir.join("三体 - 第一部 (2).epub"));
        assert_eq!(second.book_hash, expected_hash);

        // No `.part` files remain.
        let mut entries: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        entries.sort();
        assert_eq!(entries, ["三体 - 第一部 (2).epub", "三体 - 第一部.epub"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_epub_cleans_up_on_cancel_empty_oversize_and_http_errors() {
        let big = vec![b'E'; 64 * 1024];
        let big_clone = big.clone();
        let server = Server::start(move |req| match req.path.as_str() {
            "/moyue/sources/api/v1/book/epub/task_big" => {
                Reply::typed(200, "application/epub+zip", &big_clone)
            }
            "/moyue/sources/api/v1/book/epub/task_empty" => {
                Reply::typed(200, "application/epub+zip", b"")
            }
            _ => Reply::text(404, "missing"),
        });

        let config = BookSourceConfig::new(
            server.url("/moyue/sources").to_string(),
            "0123456789ABCDEF0123456789ABCDEF",
            Some("tok_err".to_string()),
        );
        let dir = testdir("download-errors");

        // 1. Pre-cancelled avoids any request.
        let pre_cancel = AtomicBool::new(true);
        assert!(matches!(
            download_epub(
                Policy::open(),
                &config,
                "task_big",
                "Cancelled",
                &dir,
                MAX_DOWNLOAD,
                &pre_cancel,
                &mut |_, _| {},
            ),
            Err(DownloadError::Cancelled)
        ));
        assert_eq!(server.hits("/moyue/sources/api/v1/book/epub/task_big"), 0);

        // 2. Mid-stream cancel inside progress callback removes `.part`.
        let mid_cancel = AtomicBool::new(false);
        assert!(matches!(
            download_epub(
                Policy::open(),
                &config,
                "task_big",
                "MidCancel",
                &dir,
                MAX_DOWNLOAD,
                &mid_cancel,
                &mut |_, _| {
                    mid_cancel.store(true, Ordering::Relaxed);
                },
            ),
            Err(DownloadError::Cancelled)
        ));

        // 3. Body over limit fails with TooLarge and removes `.part`.
        let no_cancel = AtomicBool::new(false);
        assert!(matches!(
            download_epub(
                Policy::open(),
                &config,
                "task_big",
                "TooBig",
                &dir,
                1024,
                &no_cancel,
                &mut |_, _| {},
            ),
            Err(DownloadError::Http(HttpError::TooLarge(1024)))
        ));

        // 4. Empty body fails with Empty.
        assert!(matches!(
            download_epub(
                Policy::open(),
                &config,
                "task_empty",
                "EmptyBook",
                &dir,
                MAX_DOWNLOAD,
                &no_cancel,
                &mut |_, _| {},
            ),
            Err(DownloadError::Empty)
        ));

        // 5. 404 is mapped to the typed BookSource error.
        assert!(matches!(
            download_epub(
                Policy::open(),
                &config,
                "task_missing",
                "MissingBook",
                &dir,
                MAX_DOWNLOAD,
                &no_cancel,
                &mut |_, _| {},
            ),
            Err(DownloadError::Api(BookSourceError::NotFound(_)))
        ));

        // 6. Public plain-HTTP endpoint is refused before any network I/O.
        let insecure = BookSourceConfig::new(
            "http://example.com/moyue/sources",
            "0123456789ABCDEF0123456789ABCDEF",
            Some("tok_err".to_string()),
        );
        assert!(matches!(
            download_epub(
                Policy::open(),
                &insecure,
                "task_big",
                "Insecure",
                &dir,
                MAX_DOWNLOAD,
                &no_cancel,
                &mut |_, _| {},
            ),
            Err(DownloadError::InsecureUrl)
        ));

        // No files or `.part` leftovers exist.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn effective_download_limit_enforces_max_book_and_keep_free() {
        // Below or equal to KEEP_FREE fails with InsufficientSpace.
        assert!(matches!(
            effective_download_limit(MAX_DOWNLOAD, KEEP_FREE, KEEP_FREE),
            Err(DownloadError::InsufficientSpace { .. })
        ));
        assert!(matches!(
            effective_download_limit(MAX_DOWNLOAD, KEEP_FREE - 1, KEEP_FREE),
            Err(DownloadError::InsufficientSpace { .. })
        ));
        // Available space slightly above KEEP_FREE caps the limit.
        assert_eq!(
            effective_download_limit(MAX_DOWNLOAD, KEEP_FREE + 5_000, KEEP_FREE).unwrap(),
            5_000
        );
        // Huge disk still caps at MAX_DOWNLOAD even if caller passes u64::MAX.
        assert_eq!(
            effective_download_limit(u64::MAX, 10 * MAX_DOWNLOAD, KEEP_FREE).unwrap(),
            MAX_DOWNLOAD
        );
        // Smaller caller limit is preserved.
        assert_eq!(
            effective_download_limit(1024, 10 * MAX_DOWNLOAD, KEEP_FREE).unwrap(),
            1024
        );
        assert!(require_free_space(KEEP_FREE + 1, 1).is_ok());
        assert!(matches!(
            require_free_space(KEEP_FREE + 1, 2),
            Err(DownloadError::InsufficientSpace { .. })
        ));
    }

    #[test]
    fn every_http_error_keeps_its_class() {
        assert_eq!(map_http_error(HttpError::Timeout), TransportError::Timeout);
        assert_eq!(
            map_http_error(HttpError::Connect("refused".into())),
            TransportError::Network("refused".into())
        );
        assert_eq!(
            map_http_error(HttpError::NotAllowed("evil.example:443".into())),
            TransportError::Blocked("evil.example:443 is not in the allowed hosts".into())
        );
        assert_eq!(
            map_http_error(HttpError::NoTls),
            TransportError::Blocked("HTTPS is not supported in this build".into())
        );
        assert_eq!(
            map_http_error(HttpError::Status(429, "slow".into())),
            TransportError::HttpStatus(429, "slow".into())
        );
        assert_eq!(
            map_http_error(HttpError::TooLarge(10)),
            TransportError::TooLarge(10)
        );
        assert_eq!(
            map_http_error(HttpError::Cancelled),
            TransportError::Other("cancelled".into())
        );
    }

    #[test]
    fn legado_parse_search_and_epub_download_roundtrip() {
        let server = Server::start(|req| {
            match req.path.as_str() {
            "/search?q=%E4%B8%89%E4%BD%93&p=1" => Reply::typed(
                200,
                "text/html; charset=utf-8",
                r#"<html><body>
                    <div class="book">
                        <a class="name" href="/book/1">三体</a>
                        <span class="author">刘慈欣</span>
                        <span class="last">第一章</span>
                    </div>
                </body></html>"#
                    .as_bytes(),
            ),
            "/book/1" => Reply::typed(
                200,
                "text/html; charset=utf-8",
                r#"<html><body>
                    <ul id="toc">
                        <li><a href="/ch/1">第一章 科学边界</a></li>
                        <li><a href="/ch/2">第二章 台球</a></li>
                    </ul>
                </body></html>"#
                    .as_bytes(),
            ),
            "/ch/1" => Reply::typed(
                200,
                "text/html; charset=utf-8",
                r#"<html><body><div id="content"><p>第一段内容</p><p>第二段内容</p></div></body></html>"#
                    .as_bytes(),
            ),
            "/ch/2" => Reply::typed(
                200,
                "text/html; charset=utf-8",
                r#"<html><body><div id="content"><p>第二章正文</p></div></body></html>"#
                    .as_bytes(),
            ),
            _ => Reply::text(404, "not found"),
        }
        });

        let base = server
            .url("/")
            .to_string()
            .trim_end_matches('/')
            .to_string();
        let json = format!(
            r#"[{{
                "bookSourceName": "测试书源",
                "bookSourceUrl": "{base}",
                "bookSourceGroup": "小说",
                "enabled": true,
                "searchUrl": "/search?q={{{{key}}}}&p={{{{page}}}}",
                "ruleSearch": {{
                    "bookList": "div.book",
                    "name": "a.name@text",
                    "author": "span.author@text",
                    "bookUrl": "a.name@href",
                    "lastChapter": "span.last@text"
                }},
                "ruleToc": {{
                    "chapterList": "id.toc@tag.li",
                    "chapterName": "tag.a@text",
                    "chapterUrl": "tag.a@href"
                }},
                "ruleContent": {{
                    "content": "id.content@html"
                }}
            }}]"#
        );
        let sources = parse_legado_sources(&json).unwrap();
        assert_eq!(sources.len(), 1);
        let src = &sources[0];

        let res = search_legado_source(src, "三体", 1, &Policy::open()).unwrap();
        assert_eq!(res.books.len(), 1);
        assert_eq!(res.books[0].name, "三体");
        assert_eq!(res.books[0].author, "刘慈欣");
        assert_eq!(res.books[0].latest_chapter.as_deref(), Some("第一章"));

        let dir = testdir("legado-epub");
        let cancel = AtomicBool::new(false);
        let (ep, chapters) = download_legado_epub(
            src,
            &res.books[0],
            &dir,
            &Policy::open(),
            &cancel,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(chapters, 2);
        assert!(ep.path.is_file());
        assert!(ep.bytes > 100);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_server_receives_posted_json() {
        let srv = BookSourceImportServer::start().unwrap();
        let url = Url::parse(&format!("{}/import", srv.url())).unwrap();
        let client = Client::shared(
            Policy::open(),
            Timeouts {
                connect: Duration::from_secs(2),
                response: Duration::from_secs(2),
                body: Duration::from_secs(2),
            },
        );
        let payload = br#"{"kind":"url","value":"https://example.com/sources.json"}"#;
        let req = Request::post(url, payload.to_vec()).header("Content-Type", "application/json");
        let resp = client
            .send_with_endpoint_policy(&req, 4096, crate::endpoint::is_allowed)
            .unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(
            srv.try_recv(),
            Some(BookSourceImportPayload::Url(
                "https://example.com/sources.json".into()
            ))
        );
    }

    #[test]
    fn direct_download_supports_over_200_chapters_custom_headers_and_toc_fallback() {
        let total_chapters = 205usize;
        let mut toc_html = String::from("<html><body><ul id=\"toc\">");
        for i in 1..=total_chapters {
            toc_html.push_str(&format!("<li><a href=\"/ch/{i}\">第{i}章</a></li>"));
        }
        toc_html.push_str("</ul></body></html>");

        let server = Server::start(move |req| {
            if req.path == "/book/big" {
                Reply::typed(200, "text/html; charset=utf-8", toc_html.as_bytes())
            } else if req.path.starts_with("/ch/") {
                assert_eq!(req.header("user-agent"), Some("CustomUA/1.0"));
                assert_eq!(req.header("referer"), Some("https://ref.example"));
                Reply::typed(
                    200,
                    "text/html; charset=utf-8",
                    b"<html><body><nav>menu</nav><div id=\"content\"><p>chapter text line</p></div></body></html>",
                )
            } else if req.path == "/fallback/1" {
                Reply::typed(
                    200,
                    "text/html; charset=utf-8",
                    b"<html><body><nav>nav noise</nav><article><p>fallback body content paragraph</p></article></body></html>",
                )
            } else {
                Reply::text(404, "not found")
            }
        });

        let base = server
            .url("/")
            .to_string()
            .trim_end_matches('/')
            .to_string();
        let src = LocalBookSource {
            book_source_url: base.clone(),
            book_source_name: "大书源".into(),
            book_source_group: None,
            enabled: true,
            search_url: "/search?q={{key}}".into(),
            header: Some(r#"{"User-Agent":"CustomUA/1.0","Referer":"https://ref.example"}"#.into()),
            rule_search: LegadoSearchRule::default(),
            rule_book_info: LegadoBookInfoRule::default(),
            rule_toc: LegadoTocRule {
                chapter_list: "id.toc@tag.li".into(),
                chapter_name: "tag.a@text".into(),
                chapter_url: "tag.a@href".into(),
            },
            rule_content: LegadoContentRule {
                content: "id.content@html".into(),
            },
        };
        let book = inkread_core::booksource::SearchBook {
            source_book_key: "big_key".into(),
            source_url: base.clone(),
            source_name: "大书源".into(),
            book_url: format!("{base}/book/big"),
            name: "长篇测试".into(),
            author: "作者".into(),
            kind: None,
            intro: None,
            cover_url: None,
            latest_chapter: None,
            word_count: None,
        };
        let dir = testdir("direct-over-200");
        let cancel = AtomicBool::new(false);
        let mut last_progress = (0, 0);
        let (ep, count) = download_legado_epub(
            &src,
            &book,
            &dir,
            &Policy::open(),
            &cancel,
            &mut |done, total| last_progress = (done, total),
        )
        .unwrap();
        assert_eq!(count, total_chapters);
        assert_eq!(last_progress, (total_chapters, total_chapters));
        let epub_bytes = fs::read(&ep.path).unwrap();
        assert!(epub_bytes.windows(9).any(|w| w == b"style.css"));

        // Fallback direct download from TOC chapters
        let fallback_chapters = vec![inkread_core::booksource::ChapterInfo {
            index: 0,
            title: "第一章".into(),
            url: format!("{base}/fallback/1"),
        }];
        let (fb_ep, fb_count) = download_direct_from_toc_chapters(
            &book,
            &fallback_chapters,
            &dir,
            &Policy::open(),
            &cancel,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(fb_count, 1);
        assert!(fb_ep.path.is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_default_sources_parse_and_resolve_fragment_urls() {
        let sources = builtin_default_sources();
        assert_eq!(sources.len(), 18);
        assert!(sources.iter().all(|s| s.enabled && !s.book_source_name.is_empty()));
        assert_eq!(
            resolve_source_url("http://source.example##", "/s.php?q=test")
                .unwrap()
                .to_string(),
            "http://source.example/s.php?q=test"
        );
        assert_eq!(
            resolve_source_url("https://source.example#tag", "?s=test")
                .unwrap()
                .to_string(),
            "https://source.example/?s=test"
        );
    }

    #[test]
    fn eval_html_elements_matches_nested_div_index_like_dingdian() {
        let html = r#"
            <div class="neirong" id="neirong">
                <div class="dizhi"><a>首页</a></div>
                <div class="gongneng"><select></select></div>
                <div class="baocuo_style"><a>报错</a></div>
                <div id="txt">欢迎来到惊悚世界<br/>当前幸存者：36<br/>请找出伪人！</div>
            </div>
        "#;
        let text = eval_html_value(html, "class.neirong@div.4@textNodes");
        assert!(text.contains("欢迎来到惊悚世界"), "got: {text:?}");
        assert!(text.contains("请找出伪人"), "got: {text:?}");

        let fb = extract_readable_article_text(html);
        assert!(fb.contains("欢迎来到惊悚世界"), "fallback got: {fb:?}");
    }

    #[test]
    fn resolve_chapter_slice_and_ranged_title_handle_full_and_partial_ranges() {
        assert_eq!(resolve_chapter_slice(0, None), (0, 0, false));
        assert_eq!(resolve_chapter_slice(120, None), (0, 120, false));
        assert_eq!(resolve_chapter_slice(120, Some((1, 120))), (0, 120, false));
        assert_eq!(resolve_chapter_slice(120, Some((1, 50))), (0, 50, true));
        assert_eq!(resolve_chapter_slice(120, Some((51, 100))), (50, 100, true));
        // Inverted or out-of-bounds ranges clamp safely.
        assert_eq!(resolve_chapter_slice(120, Some((0, 0))), (0, 1, true));
        assert_eq!(resolve_chapter_slice(120, Some((80, 10))), (79, 80, true));
        assert_eq!(resolve_chapter_slice(120, Some((100, 999))), (99, 120, true));

        assert_eq!(ranged_book_title("测试书", 0, 120, false), "测试书");
        assert_eq!(
            ranged_book_title("测试书", 0, 50, true),
            "测试书 (第1-50章)"
        );
        assert_eq!(
            ranged_book_title("测试书", 50, 100, true),
            "测试书 (第51-100章)"
        );
    }

    #[test]
    fn read_stored_epub_chapters_and_append_update_preserves_existing_chapters() {
        let server = Server::start(|req| match req.path.as_str() {
            "/book/u" => Reply::typed(
                200,
                "text/html; charset=utf-8",
                r#"<html><body><ul id="toc">
                    <li><a href="/u/1">第一章 起点</a></li>
                    <li><a href="/u/2">第二章 发展</a></li>
                    <li><a href="/u/3">第三章 转折</a></li>
                    <li><a href="/u/4">第四章 结局</a></li>
                </ul></body></html>"#
                    .as_bytes(),
            ),
            "/u/1" => Reply::typed(
                200,
                "text/html",
                "<html><body><div id=\"content\"><p>第1章内容</p></div></body></html>".as_bytes(),
            ),
            "/u/2" => Reply::typed(
                200,
                "text/html",
                "<html><body><div id=\"content\"><p>第2章内容</p></div></body></html>".as_bytes(),
            ),
            "/u/3" => Reply::typed(
                200,
                "text/html",
                "<html><body><div id=\"content\"><p>第3章新增</p></div></body></html>".as_bytes(),
            ),
            "/u/4" => Reply::typed(
                200,
                "text/html",
                "<html><body><div id=\"content\"><p>第4章新增</p></div></body></html>".as_bytes(),
            ),
            _ => Reply::text(404, "not found"),
        });

        let base = server
            .url("/")
            .to_string()
            .trim_end_matches('/')
            .to_string();
        let src = LocalBookSource {
            book_source_url: base.clone(),
            book_source_name: "更新测试源".into(),
            book_source_group: None,
            enabled: true,
            search_url: "/s?q={{key}}".into(),
            header: None,
            rule_search: LegadoSearchRule::default(),
            rule_book_info: LegadoBookInfoRule::default(),
            rule_toc: LegadoTocRule {
                chapter_list: "id.toc@tag.li".into(),
                chapter_name: "tag.a@text".into(),
                chapter_url: "tag.a@href".into(),
            },
            rule_content: LegadoContentRule {
                content: "id.content@html".into(),
            },
        };
        let book = inkread_core::booksource::SearchBook {
            source_book_key: "u_key".into(),
            source_url: base.clone(),
            source_name: "更新测试源".into(),
            book_url: format!("{base}/book/u"),
            name: "追更小说".into(),
            author: "作者".into(),
            kind: None,
            intro: None,
            cover_url: None,
            latest_chapter: None,
            word_count: None,
        };
        let dir = testdir("append-update");
        let cancel = AtomicBool::new(false);

        let (ep1, count1) = download_legado_epub_range(
            &src,
            &book,
            Some((1, 2)),
            None,
            &dir,
            &Policy::open(),
            &cancel,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(count1, 2);
        assert_eq!(server.hits("/u/1"), 1);
        assert_eq!(server.hits("/u/2"), 1);
        assert_eq!(server.hits("/u/3"), 0);

        let existing = read_stored_epub_chapters(&ep1.path).unwrap();
        assert_eq!(existing.len(), 2);
        assert_eq!(existing[0].0, "第一章 起点");
        assert_eq!(existing[1].0, "第二章 发展");

        let (ep2, count2) = download_legado_epub_append(
            &src,
            &book,
            existing,
            1,
            (3, 4),
            None,
            &dir,
            &Policy::open(),
            &cancel,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(count2, 4);
        assert_eq!(server.hits("/u/1"), 1);
        assert_eq!(server.hits("/u/2"), 1);
        assert_eq!(server.hits("/u/3"), 1);
        assert_eq!(server.hits("/u/4"), 1);

        let merged = read_stored_epub_chapters(&ep2.path).unwrap();
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].0, "第一章 起点");
        assert_eq!(merged[2].0, "第三章 转折");
        assert_eq!(merged[3].0, "第四章 结局");
        assert!(merged[0].1.contains("第1章内容"));
        assert!(merged[3].1.contains("第4章新增"));
        let _ = fs::remove_dir_all(&dir);
    }
}
