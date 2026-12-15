//! Configuration, wire models, URL builders and typed errors for the Moyue Cloud BookSource API (v1).
//!
//! Nothing in this module touches the network: [`BookSourceConfig`] builds normalized URLs and
//! validates identifiers, and every wire record round-trips cleanly through `serde_json`.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

use crate::cloud::url_encode;
use crate::sync::transport::TransportError;

/// Default production base URL for Moyue Cloud BookSource service.
pub const DEFAULT_SERVER_URL: &str = "https://me.chen-cn.top:8443/moyue/sources";

/// `User-Agent` sent with every Moyue Cloud BookSource request.
pub const USER_AGENT: &str = "Moyue-Kindle/0.1 (+https://github.com/moyue-reader)";

fn default_page() -> u32 {
    1
}

/// Deserialize `null` or missing string fields as an empty `String`.
fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                decoded.push(hi * 16 + lo);
                i += 3;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn validate_path_segments(path: &str) -> Result<Vec<&str>, BookSourceError> {
    let mut segments = Vec::new();
    for segment in path.split('/') {
        let decoded = percent_decode(segment);
        if decoded.is_empty() || decoded == "." {
            continue;
        }
        if decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || segment.contains('\\')
            || decoded.contains('\0')
        {
            return Err(BookSourceError::Config(
                "URL path must not contain traversal segments".to_string(),
            ));
        }
        segments.push(segment);
    }
    Ok(segments)
}

/// Validate the exact device ID sent in registration and authenticated requests.
pub fn validate_device_id(id: &str) -> Result<&str, BookSourceError> {
    if id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')) {
        return Ok(id);
    }
    Err(BookSourceError::Config(
        "device_id must be 32 uppercase ASCII hex characters".into(),
    ))
}

/// Check the EPUB media type or ZIP signature using the start of the response body.
pub fn is_epub_response(content_type: Option<&str>, prefix: &[u8]) -> bool {
    if prefix.starts_with(b"PK\x03\x04") {
        return true;
    }
    let text = prefix.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(prefix);
    let first = text.iter().find(|byte| !byte.is_ascii_whitespace());
    first.is_some_and(|byte| !matches!(byte, b'<' | b'{' | b'['))
        && content_type
            .and_then(|value| value.split(';').next())
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/epub+zip"))
}

/// Validate an EPUB build `task_id` before placing it in a URL path segment.
pub fn validate_task_id(task_id: &str) -> Result<&str, BookSourceError> {
    let trimmed = task_id.trim();
    if trimmed.is_empty() {
        return Err(BookSourceError::BadRequest(
            "task_id must not be empty".to_string(),
        ));
    }
    let decoded = percent_decode(trimmed);
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ')
        || decoded == "."
        || decoded == ".."
        || decoded.contains('/')
        || decoded.contains('\\')
        || decoded.contains('\0')
    {
        return Err(BookSourceError::BadRequest(format!(
            "invalid task_id `{trimmed}`"
        )));
    }
    Ok(trimmed)
}

/// Connection and identity settings for the Moyue Cloud BookSource client.
#[derive(Clone, PartialEq, Eq)]
pub struct BookSourceConfig {
    /// Service base URL, e.g. [`DEFAULT_SERVER_URL`].
    pub server_url: String,
    /// 32-character uppercase hex device identifier (`X-Device-Id`).
    pub device_id: String,
    /// Opaque bearer token returned by `POST /api/v1/device/register`.
    pub device_token: Option<String>,
}

impl BookSourceConfig {
    /// Default production server base URL.
    pub fn default_server_url() -> &'static str {
        DEFAULT_SERVER_URL
    }

    /// Build a configuration from explicit parts; URL validation happens when building endpoints.
    pub fn new(
        server_url: impl Into<String>,
        device_id: impl Into<String>,
        device_token: Option<String>,
    ) -> Self {
        Self {
            server_url: server_url.into(),
            device_id: device_id.into(),
            device_token,
        }
    }

    /// Configuration targeting [`DEFAULT_SERVER_URL`] for `device_id`.
    pub fn official(device_id: impl Into<String>, device_token: Option<String>) -> Self {
        Self::new(DEFAULT_SERVER_URL, device_id, device_token)
    }

    /// Return a copy with an updated `device_token`.
    pub fn with_device_token(mut self, token: impl Into<String>) -> Self {
        let token = token.into();
        self.device_token = (!token.trim().is_empty()).then_some(token);
        self
    }

    /// Active non-empty bearer token, if configured.
    pub fn token(&self) -> Option<&str> {
        self.device_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    }

    /// Parse and normalize `server_url` without a trailing slash.
    ///
    /// Scheme and host are lowercased, redundant slashes are collapsed, and embedded credentials,
    /// query strings, fragments, non-HTTP schemes and path traversal segments are rejected.
    pub fn normalized_base_url(&self) -> Result<String, BookSourceError> {
        let (origin, segments) = self.parse_origin_and_segments()?;
        let mut out = origin;
        for segment in segments {
            out.push('/');
            out.push_str(segment);
        }
        Ok(out)
    }

    fn parse_origin_and_segments(&self) -> Result<(String, Vec<&str>), BookSourceError> {
        let raw = self.server_url.trim();
        let (scheme, rest) = raw.split_once("://").ok_or_else(|| {
            BookSourceError::Config("server_url must start with http:// or https://".to_string())
        })?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(BookSourceError::Config(format!(
                "unsupported scheme `{scheme}`"
            )));
        }
        if rest.contains('?') || rest.contains('#') {
            return Err(BookSourceError::Config(
                "server_url must not contain query or fragment".to_string(),
            ));
        }
        let (authority, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, ""),
        };
        let authority = authority.trim();
        if authority.is_empty() {
            return Err(BookSourceError::Config(
                "server_url has no host".to_string(),
            ));
        }
        if authority.contains('@') {
            return Err(BookSourceError::Config(
                "server_url must not embed credentials".to_string(),
            ));
        }
        if authority
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err(BookSourceError::Config(
                "server_url host contains invalid characters".to_string(),
            ));
        }
        let segments = validate_path_segments(path)?;
        let origin = format!("{scheme}://{}", authority.to_ascii_lowercase());
        Ok((origin, segments))
    }

    /// URL for `POST /api/v1/device/register`.
    pub fn register_url(&self) -> Result<String, BookSourceError> {
        Ok(format!(
            "{}/api/v1/device/register",
            self.normalized_base_url()?
        ))
    }

    /// URL for `GET /api/v1/sources`.
    pub fn sources_url(&self) -> Result<String, BookSourceError> {
        Ok(format!("{}/api/v1/sources", self.normalized_base_url()?))
    }

    /// URL for `GET /api/v1/source-rule?source_url=<encoded>`.
    pub fn source_rule_url(&self, source_url: &str) -> Result<String, BookSourceError> {
        let trimmed = source_url.trim();
        if trimmed.is_empty() {
            return Err(BookSourceError::BadRequest(
                "source_url must not be empty".to_string(),
            ));
        }
        Ok(format!(
            "{}/api/v1/source-rule?source_url={}",
            self.normalized_base_url()?,
            url_encode(trimmed)
        ))
    }

    /// URL for `GET /api/v1/search?q=<query>&source_url=<optional>&page=<1-based>`.
    pub fn search_url(
        &self,
        query: &str,
        source_url: Option<&str>,
        page: u32,
    ) -> Result<String, BookSourceError> {
        let base = self.normalized_base_url()?;
        let page = page.max(1);
        let mut url = format!("{base}/api/v1/search?q={}", url_encode(query));
        if let Some(src) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&source_url=");
            url.push_str(&url_encode(src));
        }
        url.push_str(&format!("&page={page}"));
        Ok(url)
    }

    /// URL for `GET /api/v1/search?q=<query>&source_url=<u1>&source_url=<u2>&page=<1-based>`.
    ///
    /// Empty entries in `source_urls` are ignored and duplicates are deduplicated in first-seen
    /// order. When no valid source URLs remain, `source_url` is omitted to match all enabled
    /// sources.
    pub fn search_urls_url(
        &self,
        query: &str,
        source_urls: &[String],
        page: u32,
    ) -> Result<String, BookSourceError> {
        let base = self.normalized_base_url()?;
        let page = page.max(1);
        let mut url = format!("{base}/api/v1/search?q={}", url_encode(query));
        let mut seen = HashSet::new();
        for raw in source_urls {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && seen.insert(trimmed) {
                url.push_str("&source_url=");
                url.push_str(&url_encode(trimmed));
            }
        }
        url.push_str(&format!("&page={page}"));
        Ok(url)
    }

    /// URL for `GET /api/v1/explore?source_url=<encoded>&explore_url=<encoded>&page=<1-based>`.
    pub fn explore_url(
        &self,
        source_url: &str,
        explore_url: &str,
        page: u32,
    ) -> Result<String, BookSourceError> {
        let base = self.normalized_base_url()?;
        let page = page.max(1);
        Ok(format!(
            "{base}/api/v1/explore?source_url={}&explore_url={}&page={page}",
            url_encode(source_url),
            url_encode(explore_url)
        ))
    }

    /// URL for `POST /api/v1/book/toc`.
    pub fn book_toc_url(&self) -> Result<String, BookSourceError> {
        Ok(format!("{}/api/v1/book/toc", self.normalized_base_url()?))
    }

    /// URL for `POST /api/v1/book/build-epub`.
    pub fn build_epub_url(&self) -> Result<String, BookSourceError> {
        Ok(format!(
            "{}/api/v1/book/build-epub",
            self.normalized_base_url()?
        ))
    }

    /// URL for `GET /api/v1/book/build-epub/{task_id}`.
    pub fn build_epub_status_url(&self, task_id: &str) -> Result<String, BookSourceError> {
        let task_id = validate_task_id(task_id)?;
        Ok(format!(
            "{}/api/v1/book/build-epub/{}",
            self.normalized_base_url()?,
            url_encode(task_id)
        ))
    }

    /// URL for `GET /api/v1/book/epub/{task_id}`.
    pub fn epub_download_url(&self, task_id: &str) -> Result<String, BookSourceError> {
        let task_id = validate_task_id(task_id)?;
        Ok(format!(
            "{}/api/v1/book/epub/{}",
            self.normalized_base_url()?,
            url_encode(task_id)
        ))
    }

    /// Resolve a `download_url` returned by `/api/v1/book/build-epub` against the configured
    /// origin, rejecting cross-origin or traversal paths so Bearer tokens never leak.
    pub fn resolve_download_url(&self, raw: &str) -> Result<String, BookSourceError> {
        let (origin, _) = self.parse_origin_and_segments()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains('\0') {
            return Err(BookSourceError::Config(
                "download_url is empty or contains invalid characters".to_string(),
            ));
        }
        if let Some((scheme, rest)) = trimmed.split_once("://") {
            let scheme = scheme.to_ascii_lowercase();
            if scheme != "http" && scheme != "https" {
                return Err(BookSourceError::Config(format!(
                    "unsupported download_url scheme `{scheme}`"
                )));
            }
            let (authority, path_and_query) = match rest.find('/') {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, "/"),
            };
            let candidate_origin = format!("{scheme}://{}", authority.to_ascii_lowercase());
            if candidate_origin != origin {
                return Err(BookSourceError::Config(
                    "download_url must share the configured server origin".to_string(),
                ));
            }
            let path_only = path_and_query.split(['?', '#']).next().unwrap_or("");
            validate_path_segments(path_only)?;
            return Ok(format!("{candidate_origin}{path_and_query}"));
        }
        if !trimmed.starts_with('/') || trimmed.starts_with("//") {
            return Err(BookSourceError::Config(
                "relative download_url must start with a single `/`".to_string(),
            ));
        }
        let path_only = trimmed.split(['?', '#']).next().unwrap_or("");
        validate_path_segments(path_only)?;
        Ok(format!("{origin}{trimmed}"))
    }

    /// URL for `POST /api/v1/book/check-updates`.
    pub fn check_updates_url(&self) -> Result<String, BookSourceError> {
        Ok(format!(
            "{}/api/v1/book/check-updates",
            self.normalized_base_url()?
        ))
    }

    /// URL for the mobile management Web UI: `<base_url>/manage` or `<base_url>/manage?code=...`.
    pub fn manage_url(&self, pair_code: Option<&str>) -> Result<String, BookSourceError> {
        let base = self.normalized_base_url()?;
        match pair_code.map(str::trim).filter(|c| !c.is_empty()) {
            Some(code) => Ok(format!("{base}/manage?code={}", url_encode(code))),
            None => Ok(format!("{base}/manage")),
        }
    }
}

impl Default for BookSourceConfig {
    fn default() -> Self {
        Self::new(DEFAULT_SERVER_URL, "", None)
    }
}

impl fmt::Debug for BookSourceConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BookSourceConfig")
            .field("server_url", &self.server_url)
            .field("device_id", &self.device_id)
            .field("device_token", &self.token().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Standard error envelope returned on HTTP 4xx/5xx responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrorResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub message: String,
}

/// Request body for `POST /api/v1/device/register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterDeviceRequest {
    pub device_id: String,
    pub device_name: String,
}

/// Response body for `POST /api/v1/device/register`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterDeviceResponse {
    #[serde(default)]
    pub ok: bool,
    pub device_id: String,
    pub device_token: String,
    pub pair_code: String,
    pub pair_expires_at: i64,
    pub manage_url: String,
}

impl fmt::Debug for RegisterDeviceResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterDeviceResponse")
            .field("ok", &self.ok)
            .field("device_id", &self.device_id)
            .field("device_token", &"[REDACTED]")
            .field("pair_code", &self.pair_code)
            .field("pair_expires_at", &self.pair_expires_at)
            .field("manage_url", &self.manage_url)
            .finish()
    }
}

/// One explore category under a book source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExploreCategory {
    pub title: String,
    pub url: String,
}

/// Summary of one configured book source returned by `GET /api/v1/sources`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSummary {
    pub source_url: String,
    pub source_name: String,
    #[serde(default)]
    pub source_group: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub has_explore: bool,
    #[serde(default)]
    pub explore_categories: Vec<ExploreCategory>,
}

/// Response body for `GET /api/v1/sources`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcesResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub enabled_count: usize,
    #[serde(default)]
    pub sources: Vec<SourceSummary>,
}

/// Response body for `GET /api/v1/source-rule`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRuleResponse {
    #[serde(default)]
    pub ok: bool,
    pub source: serde_json::Value,
}

/// One book item returned by `GET /api/v1/search` or `GET /api/v1/explore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchBook {
    pub source_book_key: String,
    pub source_url: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub source_name: String,
    pub book_url: String,
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub author: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub intro: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub latest_chapter: Option<String>,
    #[serde(default)]
    pub word_count: Option<String>,
}

/// Response body for `GET /api/v1/search` and `GET /api/v1/explore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default = "default_page")]
    pub page: u32,
    #[serde(default)]
    pub has_more: bool,
    #[serde(default)]
    pub books: Vec<SearchBook>,
}

/// Alias for `GET /api/v1/explore`, which shares the [`SearchResponse`] schema.
pub type ExploreResponse = SearchResponse;

/// Request body for `POST /api/v1/book/toc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookTocRequest {
    pub source_url: String,
    pub book_url: String,
}

/// One chapter entry returned by `POST /api/v1/book/toc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterInfo {
    pub index: usize,
    pub title: String,
    pub url: String,
}

/// Response body for `POST /api/v1/book/toc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookTocResponse {
    #[serde(default)]
    pub ok: bool,
    pub source_book_key: String,
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub author: String,
    #[serde(default)]
    pub intro: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub total_chapters: usize,
    #[serde(default)]
    pub chapters: Vec<ChapterInfo>,
}

/// Request body for `POST /api/v1/book/build-epub`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildEpubRequest {
    pub source_url: String,
    pub book_url: String,
    pub name: String,
    pub author: String,
    #[serde(default)]
    pub start_chapter: usize,
    #[serde(default)]
    pub end_chapter: Option<usize>,
}

/// Lifecycle state of an EPUB build task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BuildTaskStatus {
    Pending,
    Running,
    Ready,
    Failed,
}

impl BuildTaskStatus {
    /// Whether no further status transitions are expected.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Ready | Self::Failed)
    }
}

/// Response body for `POST /api/v1/book/build-epub` and `GET /api/v1/book/build-epub/{task_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildEpubTask {
    #[serde(default)]
    pub ok: bool,
    pub task_id: String,
    pub status: BuildTaskStatus,
    #[serde(default)]
    pub total_chapters: usize,
    #[serde(default)]
    pub done_chapters: usize,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub source_book_key: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// One locally cached serial book submitted to `POST /api/v1/book/check-updates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckUpdateBook {
    pub source_book_key: String,
    pub source_url: String,
    pub book_url: String,
    pub cached_chapters: usize,
}

/// Request body for `POST /api/v1/book/check-updates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckUpdatesRequest {
    pub books: Vec<CheckUpdateBook>,
}

/// Update summary for one book returned by `POST /api/v1/book/check-updates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookUpdateInfo {
    pub source_book_key: String,
    #[serde(default)]
    pub total_chapters: usize,
    #[serde(default)]
    pub new_chapters: usize,
    #[serde(default)]
    pub latest_chapter: Option<String>,
}

/// Response body for `POST /api/v1/book/check-updates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckUpdatesResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub updates: Vec<BookUpdateInfo>,
}

/// Typed errors for the Moyue Cloud BookSource protocol.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BookSourceError {
    /// Missing/invalid device token or `UNAUTHORIZED` (`401`/`403`).
    #[error("authentication failed: {0}")]
    Auth(String),
    /// Missing resource or `NOT_FOUND` (`404`).
    #[error("not found: {0}")]
    NotFound(String),
    /// Invalid request arguments or `BAD_REQUEST` (`400`/`422`).
    #[error("bad request: {0}")]
    BadRequest(String),
    /// Upstream book source or server failure (`UPSTREAM_ERROR` / `5xx`).
    #[error("upstream error: {0}")]
    Upstream(String),
    /// EPUB generation failed (`BUILD_FAILED`).
    #[error("epub build failed: {0}")]
    BuildFailed(String),
    /// Rate limited (`429` or `RATE_LIMITED`).
    #[error(
        "rate limited{}",
        match retry_after_secs {
            Some(seconds) => format!("; retry after {seconds}s"),
            None => String::new(),
        }
    )]
    RateLimited {
        /// Seconds parsed from `Retry-After`, if present.
        retry_after_secs: Option<u64>,
    },
    /// Transport, timeout, policy block, or unexpected HTTP status.
    #[error("network error: {0}")]
    Network(String),
    /// Failed to serialize request or deserialize response JSON.
    #[error("json parse error: {0}")]
    JsonParse(String),
    /// Invalid endpoint configuration or unsafe URL.
    #[error("config error: {0}")]
    Config(String),
}

impl BookSourceError {
    /// Map an API error envelope (`code` + `message`) together with its HTTP status.
    pub fn from_api_error(
        status: u16,
        err: &ApiErrorResponse,
        retry_after_secs: Option<u64>,
    ) -> Self {
        let msg = if err.message.trim().is_empty() {
            if err.code.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                err.code.trim().to_string()
            }
        } else {
            truncate_message(&err.message)
        };
        match err.code.trim().to_ascii_uppercase().as_str() {
            "UNAUTHORIZED" => Self::Auth(msg),
            "NOT_FOUND" => Self::NotFound(msg),
            "BAD_REQUEST" => Self::BadRequest(msg),
            "UPSTREAM_ERROR" => Self::Upstream(msg),
            "BUILD_FAILED" => Self::BuildFailed(msg),
            "RATE_LIMITED" => Self::RateLimited { retry_after_secs },
            _ => Self::from_status_message(status, msg, retry_after_secs),
        }
    }

    /// Map a non-success HTTP response body and status into a [`BookSourceError`].
    pub fn from_http_response(status: u16, body: &[u8], retry_after_secs: Option<u64>) -> Self {
        if let Ok(api_err) = serde_json::from_slice::<ApiErrorResponse>(body) {
            if !api_err.code.is_empty() || !api_err.message.is_empty() {
                return Self::from_api_error(status, &api_err, retry_after_secs);
            }
        }
        let text = String::from_utf8_lossy(body);
        let msg = truncate_message(&text);
        let msg = if msg.is_empty() {
            format!("HTTP {status}")
        } else {
            msg
        };
        Self::from_status_message(status, msg, retry_after_secs)
    }

    fn from_status_message(status: u16, msg: String, retry_after_secs: Option<u64>) -> Self {
        match status {
            401 | 403 => Self::Auth(msg),
            404 => Self::NotFound(msg),
            400 | 422 => Self::BadRequest(msg),
            429 => Self::RateLimited { retry_after_secs },
            500..=599 => Self::Upstream(msg),
            _ => Self::Network(format!("HTTP {status}: {msg}")),
        }
    }
}

fn truncate_message(input: &str) -> String {
    input.trim().chars().take(200).collect()
}

impl From<TransportError> for BookSourceError {
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::HttpStatus(status, body) => {
                Self::from_http_response(status, body.as_bytes(), None)
            }
            TransportError::Network(detail) => Self::Network(detail),
            TransportError::Timeout => Self::Network("request timed out".to_string()),
            TransportError::Blocked(detail) => Self::Network(detail),
            TransportError::TooLarge(limit) => {
                Self::Network(format!("response exceeded the {limit}-byte limit"))
            }
            TransportError::Other(detail) => Self::Network(detail),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config() -> BookSourceConfig {
        BookSourceConfig::official(
            "0123456789ABCDEF0123456789ABCDEF",
            Some("secret-device-token".to_string()),
        )
    }

    #[test]
    fn default_server_url_matches_contract() {
        assert_eq!(
            BookSourceConfig::default_server_url(),
            "https://me.chen-cn.top:8443/moyue/sources"
        );
        let cfg = BookSourceConfig::default();
        assert_eq!(
            cfg.normalized_base_url().unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources"
        );
    }

    #[test]
    fn config_normalizes_and_validates_urls() {
        let mut cfg = sample_config();
        cfg.server_url = "  HTTPS://ME.Chen-Cn.Top:8443//moyue//sources///  ".to_string();
        assert_eq!(
            cfg.normalized_base_url().unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources"
        );

        cfg.server_url = "http://127.0.0.1:8080/".to_string();
        assert_eq!(cfg.normalized_base_url().unwrap(), "http://127.0.0.1:8080");

        for bad in [
            "",
            "me.chen-cn.top:8443/moyue/sources",
            "ftp://me.chen-cn.top/moyue/sources",
            "https:///moyue/sources",
            "https://user:pass@me.chen-cn.top/moyue/sources",
            "https://me.chen-cn.top/moyue/sources?x=1",
            "https://me.chen-cn.top/moyue/sources#frag",
            "https://me.chen-cn.top/moyue/../etc",
            "https://me.chen-cn.top/moyue/%2e%2e/etc",
            "https://me.chen-cn.top/moyue\\sources",
        ] {
            cfg.server_url = bad.to_string();
            assert!(
                matches!(cfg.normalized_base_url(), Err(BookSourceError::Config(_))),
                "`{bad}` should be rejected"
            );
        }
    }

    #[test]
    fn url_builders_encode_queries_and_paths() {
        let cfg = sample_config();
        assert_eq!(
            cfg.register_url().unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/device/register"
        );
        assert_eq!(
            cfg.sources_url().unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/sources"
        );
        assert_eq!(
            cfg.search_url("三体", None, 0).unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&page=1"
        );
        assert_eq!(
            cfg.search_url("三体", Some("https://example.com"), 2)
                .unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fexample.com&page=2"
        );
        assert_eq!(
            cfg.explore_url(
                "https://example.com",
                "https://example.com/xuanhuan/{{page}}",
                3
            )
            .unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/explore?source_url=https%3A%2F%2Fexample.com&explore_url=https%3A%2F%2Fexample.com%2Fxuanhuan%2F%7B%7Bpage%7D%7D&page=3"
        );
        assert_eq!(
            cfg.book_toc_url().unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/toc"
        );
        assert_eq!(
            cfg.build_epub_url().unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/build-epub"
        );
        assert_eq!(
            cfg.build_epub_status_url("task_abc123").unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/build-epub/task_abc123"
        );
        assert_eq!(
            cfg.epub_download_url("task_abc123").unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/epub/task_abc123"
        );
        assert_eq!(
            cfg.check_updates_url().unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/check-updates"
        );
        assert_eq!(
            cfg.manage_url(None).unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/manage"
        );
        assert_eq!(
            cfg.manage_url(Some("AB12CD")).unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/manage?code=AB12CD"
        );
    }

    #[test]
    fn search_urls_url_handles_empty_single_multi_and_deduplication() {
        let cfg = sample_config();
        assert_eq!(
            cfg.search_urls_url("三体", &[], 0).unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&page=1"
        );
        assert_eq!(
            cfg.search_urls_url("三体", &["  ".into(), "".into()], 2)
                .unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&page=2"
        );
        assert_eq!(
            cfg.search_urls_url("三体", &["https://a.example".into()], 1)
                .unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fa.example&page=1"
        );
        assert_eq!(
            cfg.search_urls_url(
                "三体",
                &[
                    " https://a.example ".into(),
                    "https://b.example/path?k=1".into(),
                    "https://a.example".into(),
                    "".into(),
                    "https://b.example/path?k=1".into(),
                    "https://c.example".into(),
                ],
                3
            )
            .unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fa.example&source_url=https%3A%2F%2Fb.example%2Fpath%3Fk%3D1&source_url=https%3A%2F%2Fc.example&page=3"
        );
    }

    #[test]
    fn resolve_download_url_handles_relative_and_rejects_cross_origin() {
        let cfg = sample_config();
        assert_eq!(
            cfg.resolve_download_url("/moyue/sources/api/v1/book/epub/task_abc123")
                .unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/epub/task_abc123"
        );
        assert_eq!(
            cfg.resolve_download_url(
                "https://ME.Chen-Cn.Top:8443/moyue/sources/api/v1/book/epub/task_abc123"
            )
            .unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/epub/task_abc123"
        );
        for bad in [
            "",
            "//evil.example/book.epub",
            "https://evil.example/book.epub",
            "relative/path.epub",
            "/moyue/sources/../secret",
            "/moyue\\secret",
        ] {
            assert!(
                matches!(
                    cfg.resolve_download_url(bad),
                    Err(BookSourceError::Config(_))
                ),
                "`{bad}` should be rejected"
            );
        }
    }

    #[test]
    fn debug_redacts_device_token() {
        let cfg = sample_config();
        let cfg_debug = format!("{cfg:?}");
        assert!(cfg_debug.contains("[REDACTED]"));
        assert!(!cfg_debug.contains("secret-device-token"));

        let resp = RegisterDeviceResponse {
            ok: true,
            device_id: "0123456789ABCDEF0123456789ABCDEF".into(),
            device_token: "super-secret-token".into(),
            pair_code: "ABC123".into(),
            pair_expires_at: 1_796_190_000,
            manage_url: "https://me.chen-cn.top:8443/moyue/sources/manage?code=ABC123".into(),
        };
        let resp_debug = format!("{resp:?}");
        assert!(resp_debug.contains("[REDACTED]"));
        assert!(!resp_debug.contains("super-secret-token"));
        assert!(resp_debug.contains("ABC123"));
    }

    #[test]
    fn error_mapping_handles_contract_codes_and_http_statuses() {
        let cases = [
            (
                401,
                br#"{"ok":false,"code":"UNAUTHORIZED","message":"bad token"}"#.as_slice(),
                None,
                BookSourceError::Auth("bad token".into()),
            ),
            (
                404,
                br#"{"ok":false,"code":"NOT_FOUND","message":"task missing"}"#.as_slice(),
                None,
                BookSourceError::NotFound("task missing".into()),
            ),
            (
                400,
                br#"{"ok":false,"code":"BAD_REQUEST","message":"missing q"}"#.as_slice(),
                None,
                BookSourceError::BadRequest("missing q".into()),
            ),
            (
                502,
                br#"{"ok":false,"code":"UPSTREAM_ERROR","message":"source timeout"}"#.as_slice(),
                None,
                BookSourceError::Upstream("source timeout".into()),
            ),
            (
                500,
                br#"{"ok":false,"code":"BUILD_FAILED","message":"empty chapter"}"#.as_slice(),
                None,
                BookSourceError::BuildFailed("empty chapter".into()),
            ),
            (
                429,
                br#"{"ok":false,"code":"RATE_LIMITED","message":"slow down"}"#.as_slice(),
                Some(30),
                BookSourceError::RateLimited {
                    retry_after_secs: Some(30),
                },
            ),
        ];
        for (status, body, retry, expected) in cases {
            assert_eq!(
                BookSourceError::from_http_response(status, body, retry),
                expected
            );
        }
        assert_eq!(
            BookSourceError::from_http_response(429, b"too many requests", Some(15)),
            BookSourceError::RateLimited {
                retry_after_secs: Some(15)
            }
        );
        assert!(matches!(
            BookSourceError::from(TransportError::Timeout),
            BookSourceError::Network(_)
        ));
    }

    #[test]
    fn models_deserialize_contract_examples_and_nulls() {
        let search: SearchResponse = serde_json::from_str(
            r#"{
                "ok": true,
                "page": 1,
                "has_more": true,
                "books": [{
                    "source_book_key": "k1",
                    "source_url": "https://example.com",
                    "source_name": null,
                    "book_url": "https://example.com/b/1",
                    "name": "三体",
                    "author": null,
                    "kind": null,
                    "intro": null,
                    "cover_url": null,
                    "latest_chapter": null,
                    "word_count": null
                }]
            }"#,
        )
        .unwrap();
        assert!(search.ok);
        assert!(search.query.is_none());
        assert_eq!(search.books.len(), 1);
        assert_eq!(search.books[0].author, "");
        assert_eq!(search.books[0].source_name, "");

        let task: BuildEpubTask = serde_json::from_str(
            r#"{
                "ok": true,
                "task_id": "task_1",
                "status": "ready",
                "total_chapters": 10,
                "done_chapters": 10,
                "download_url": "/moyue/sources/api/v1/book/epub/task_1",
                "source_book_key": "k1",
                "error": null
            }"#,
        )
        .unwrap();
        assert!(task.status.is_terminal());
        assert_eq!(task.status, BuildTaskStatus::Ready);
    }

    #[test]
    fn source_rule_url_encodes_and_rejects_empty() {
        let cfg = sample_config();
        assert!(matches!(
            cfg.source_rule_url("   "),
            Err(BookSourceError::BadRequest(_))
        ));
        assert_eq!(
            cfg.source_rule_url("https://example.com/src?a=1").unwrap(),
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/source-rule?source_url=https%3A%2F%2Fexample.com%2Fsrc%3Fa%3D1"
        );
    }
}
