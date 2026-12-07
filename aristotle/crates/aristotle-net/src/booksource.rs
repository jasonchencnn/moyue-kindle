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
}
