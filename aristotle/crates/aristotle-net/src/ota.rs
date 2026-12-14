// SPDX-License-Identifier: AGPL-3.0-or-later
//! The OTA update protocol of 墨阅: the `MOYUE-OTA-1` manifest, the version
//! rules and the verified download of a release package.
//!
//! The rules are the ones of the device-side updater
//! (`device/extension/bin/ota-update.sh`) and of the manifest builder
//! (`tools/ota-manifest.py`): the same manifest format, the same refusal to
//! downgrade, the same size limit and the same SHA-256 check. The app does
//! what the script did, but inside the reader, so the reader can show how far
//! the download has come.
//!
//! The app never unpacks a package and never replaces its own files: it
//! downloads and verifies the package and leaves the swap to the updater that
//! runs after this process has stopped.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::http::{Client, Error as HttpError, Request};
use crate::url::Url;

/// The first line of a manifest.
pub const HEADER: &str = "MOYUE-OTA-1";

/// The product a manifest must name.
pub const PRODUCT: &str = "moyue-preview";

/// The largest manifest the app reads, in bytes.
pub const MAX_MANIFEST_BYTES: u64 = 4096;

/// The largest package the app downloads, in bytes.
pub const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;

/// Primary direct-connection OTA base URL (Oracle 8443, fast in China evenings).
pub const DIRECT_BASE_URL: &str = "https://ota-direct.chen-cn.top:8443/moyue/ota/chan";

/// Fallback OTA base URL via Cloudflare.
pub const FALLBACK_BASE_URL: &str = "https://me.chen-cn.top/moyue/ota/chan";

/// Default ordered OTA origins: direct first, Cloudflare fallback second.
pub const DEFAULT_BASE_URLS: [&str; 2] = [DIRECT_BASE_URL, FALLBACK_BASE_URL];

/// Low-speed melt-down threshold in bytes per second (20 KB/s).
pub const LOW_SPEED_LIMIT_BPS: u64 = 20 * 1024;

/// Low-speed melt-down sustained window (15 seconds).
pub const LOW_SPEED_WINDOW: Duration = Duration::from_secs(15);

/// Resolve ordered OTA base URLs from an explicit override, `OTA_BASE_URLS`
/// (comma-separated), `OTA_BASE_URL`, or the default direct->Cloudflare list.
pub fn resolve_origins(
    base_url: Option<&str>,
    base_urls_env: Option<&str>,
    base_url_env: Option<&str>,
) -> Vec<String> {
    if let Some(single) = base_url
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
    {
        return vec![single.to_string()];
    }
    if let Some(list) = base_urls_env {
        let parsed: Vec<String> = list
            .split(',')
            .map(|s| s.trim().trim_end_matches('/'))
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        if !parsed.is_empty() {
            return parsed;
        }
    }
    if let Some(single) = base_url_env
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
    {
        return vec![single.to_string()];
    }
    DEFAULT_BASE_URLS.iter().map(|s| (*s).to_string()).collect()
}

/// Default ordered OTA origins, honoring `OTA_BASE_URLS` and `OTA_BASE_URL`.
pub fn default_origins() -> Vec<String> {
    let urls_env = std::env::var("OTA_BASE_URLS").ok();
    let url_env = std::env::var("OTA_BASE_URL").ok();
    resolve_origins(None, urls_env.as_deref(), url_env.as_deref())
}

/// Derive ordered package download URLs across `origins`.
///
/// Manifests served by any mirror may still list the canonical Cloudflare
/// `package=` URL; when `package` starts with any known origin prefix, we
/// rewrite its relative path onto each configured origin in order.
pub fn package_urls_for_origins(package: &Url, origins: &[String]) -> Vec<Url> {
    let raw = package.to_string();
    let mut matched_rel: Option<&str> = None;

    for origin in origins
        .iter()
        .map(String::as_str)
        .chain(DEFAULT_BASE_URLS.iter().copied())
    {
        let norm = origin.trim_end_matches('/');
        if let Some(rest) = raw.strip_prefix(norm) {
            if let Some(rel) = rest.strip_prefix('/') {
                matched_rel = Some(rel);
                break;
            }
        }
    }

    let Some(rel) = matched_rel else {
        return vec![package.clone()];
    };

    let mut out = Vec::new();
    for origin in origins {
        let candidate = format!("{}/{}", origin.trim_end_matches('/'), rel);
        if let Ok(url) = Url::parse(&candidate) {
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    if out.is_empty() {
        out.push(package.clone());
    }
    out
}

/// The fields of a manifest, each of them exactly once.
const FIELDS: [&str; 11] = [
    "product",
    "channel",
    "version",
    "device",
    "firmware",
    "package",
    "sha256",
    "size",
    "source",
    "source-sha256",
    "source-size",
];

/// The bytes a field's value may hold, as the device-side parser accepts
/// them: letters, digits and `. _ : / @ % + , = & ? -`.
fn is_value_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'.' | b'_' | b':' | b'/' | b'@' | b'%' | b'+' | b',' | b'=' | b'&' | b'?' | b'-'
        )
}

/// A release version: three numbers, each of them `0` or `1` to `999` without
/// a leading zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl Version {
    /// The version of a `X.Y.Z` string, or `None` when it is not one.
    pub fn parse(s: &str) -> Option<Version> {
        let mut parts = s.split('.');
        let major = parse_part(parts.next()?)?;
        let minor = parse_part(parts.next()?)?;
        let patch = parse_part(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Version {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One number of a version: `0`, or a number of one to three digits that does
/// not start with a zero.
fn parse_part(part: &str) -> Option<u16> {
    if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse().ok()
}

/// What the check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// A newer version is on the server.
    Available,
    /// The server has the version that is installed.
    UpToDate,
    /// The server has an older version: no downgrade.
    Downgrade,
}

/// A release manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub product: String,
    pub channel: String,
    pub version: String,
    pub device: String,
    pub firmware: String,
    /// Where the package is downloaded from.
    pub package: Url,
    /// The package's SHA-256, in lowercase hex.
    pub sha256: String,
    /// The package's size in bytes.
    pub size: u64,
    /// Where the matching source is published.
    pub source: Url,
    /// The source's SHA-256, in lowercase hex.
    pub source_sha256: String,
    /// The source's size in bytes.
    pub source_size: u64,
}

impl Manifest {
    /// Whether the manifest is meant for this device: its code, its channel
    /// and its firmware.
    ///
    /// The firmware of the device may be newer than the one the manifest
    /// names, as long as it starts with it ("5.13" covers "5.13.6"), the way
    /// the device-side updater accepts it.
    pub fn matches(&self, device: &str, channel: &str, firmware: &str) -> bool {
        self.device == device
            && self.channel == channel
            && (firmware == self.firmware
                || firmware
                    .strip_prefix(&self.firmware)
                    .is_some_and(|rest| rest.starts_with('.')))
    }

    /// What the manifest means for the version that is installed.
    pub fn compare(&self, installed: &str) -> Result<Check, ManifestError> {
        let Some(installed) = Version::parse(installed) else {
            return Err(ManifestError::BadValue {
                field: "version",
                detail: format!("the installed version {installed:?} is not X.Y.Z"),
            });
        };
        let Some(remote) = Version::parse(&self.version) else {
            return Err(ManifestError::BadValue {
                field: "version",
                detail: format!("the manifest version {:?} is not X.Y.Z", self.version),
            });
        };
        Ok(if remote > installed {
            Check::Available
        } else if remote == installed {
            Check::UpToDate
        } else {
            Check::Downgrade
        })
    }
}

/// Why a manifest was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// The manifest is empty.
    Empty,
    /// The first line is not the header.
    BadHeader,
    /// The manifest is larger than [`MAX_MANIFEST_BYTES`].
    TooLarge(usize),
    /// A line is not a `key=value` pair.
    BadLine(String),
    /// A field is not one of the manifest's.
    UnknownField(String),
    /// A field appears twice.
    DuplicateField(String),
    /// A field is missing.
    MissingField(&'static str),
    /// A field's value does not fit its rule.
    BadValue { field: &'static str, detail: String },
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::Empty => f.write_str("the manifest is empty"),
            ManifestError::BadHeader => f.write_str("the manifest is not a MOYUE OTA manifest"),
            ManifestError::TooLarge(n) => write!(f, "the manifest is too large ({n} bytes)"),
            ManifestError::BadLine(why) => write!(f, "the manifest has a bad line: {why}"),
            ManifestError::UnknownField(k) => write!(f, "the manifest has an unknown field: {k}"),
            ManifestError::DuplicateField(k) => write!(f, "the manifest repeats the field {k}"),
            ManifestError::MissingField(k) => write!(f, "the manifest is missing the field {k}"),
            ManifestError::BadValue { field, detail } => {
                write!(f, "the manifest's {field} is not valid: {detail}")
            }
        }
    }
}

impl std::error::Error for ManifestError {}

/// What the URLs of a manifest may look like.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// The prefix both URLs must start with, e.g.
    /// "https://me.chen-cn.top/moyue/ota/oasis2-5.16/". `None` accepts any
    /// host unless `prefixes` is non-empty.
    pub prefix: Option<String>,
    /// Optional list of allowed URL prefixes (used for multi-origin OTA).
    pub prefixes: Vec<String>,
    /// Whether plain `http://` is accepted. A device only ever speaks
    /// https; the tests' server does not.
    pub allow_http: bool,
}

impl Rules {
    /// The rules of a device: one prefix, https only.
    pub fn device(prefix: impl Into<String>) -> Rules {
        Rules {
            prefix: Some(prefix.into()),
            prefixes: Vec::new(),
            allow_http: false,
        }
    }

    /// The rules of a device with multiple allowed origin prefixes, https only.
    pub fn device_any(prefixes: Vec<String>) -> Rules {
        Rules {
            prefix: None,
            prefixes,
            allow_http: false,
        }
    }
}

/// Parse a manifest.
///
/// The manifest is a line-oriented text file, not JSON: the first line is the
/// header and every other line is one field, each of them exactly once, with
/// no unknown field and no blank line. Every rule is the one of the
/// device-side updater.
pub fn parse_manifest(text: &str, rules: &Rules) -> Result<Manifest, ManifestError> {
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge(text.len()));
    }
    if text.contains('\r') {
        return Err(ManifestError::BadLine("it holds a carriage return".into()));
    }
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Err(ManifestError::Empty);
    };
    if header != HEADER {
        return Err(ManifestError::BadHeader);
    }

    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for line in lines {
        if line.is_empty() {
            return Err(ManifestError::BadLine("it holds a blank line".into()));
        }
        if line.starts_with(' ') {
            return Err(ManifestError::BadLine("a line starts with a space".into()));
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(ManifestError::BadLine(format!("{line:?} is not a field")));
        };
        if key.is_empty() || value.is_empty() {
            return Err(ManifestError::BadLine(format!(
                "{line:?} has an empty part"
            )));
        }
        if !key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(ManifestError::BadLine(format!(
                "{key:?} is not a field name"
            )));
        }
        if !value.bytes().all(is_value_byte) {
            return Err(ManifestError::BadLine(format!(
                "the value of {key:?} holds a character that is not allowed"
            )));
        }
        if !FIELDS.contains(&key) {
            return Err(ManifestError::UnknownField(key.to_string()));
        }
        if seen.insert(key, value).is_some() {
            return Err(ManifestError::DuplicateField(key.to_string()));
        }
    }
    for field in FIELDS {
        if !seen.contains_key(field) {
            return Err(ManifestError::MissingField(field));
        }
    }
    let field = |name: &str| seen[name];

    if field("product") != PRODUCT {
        return Err(ManifestError::BadValue {
            field: "product",
            detail: format!("expected {PRODUCT}, found {:?}", field("product")),
        });
    }
    let channel = field("channel");
    if channel.is_empty()
        || !channel
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(ManifestError::BadValue {
            field: "channel",
            detail: format!("{channel:?} is not a channel name"),
        });
    }
    if Version::parse(field("version")).is_none() {
        return Err(ManifestError::BadValue {
            field: "version",
            detail: format!("{:?} is not X.Y.Z", field("version")),
        });
    }
    let sha256 = field("sha256");
    if !is_digest(sha256) {
        return Err(ManifestError::BadValue {
            field: "sha256",
            detail: format!("{sha256:?} is not a SHA-256 digest"),
        });
    }
    let source_sha256 = field("source-sha256");
    if !is_digest(source_sha256) {
        return Err(ManifestError::BadValue {
            field: "source-sha256",
            detail: format!("{source_sha256:?} is not a SHA-256 digest"),
        });
    }
    let size = parse_size(field("size")).ok_or_else(|| ManifestError::BadValue {
        field: "size",
        detail: format!("{:?} is not a size", field("size")),
    })?;
    if size == 0 || size > MAX_PACKAGE_BYTES {
        return Err(ManifestError::BadValue {
            field: "size",
            detail: format!("{size} is out of range"),
        });
    }
    let source_size = parse_size(field("source-size")).ok_or_else(|| ManifestError::BadValue {
        field: "source-size",
        detail: format!("{:?} is not a size", field("source-size")),
    })?;
    if source_size == 0 {
        return Err(ManifestError::BadValue {
            field: "source-size",
            detail: "the source must not be empty".into(),
        });
    }
    let package = check_url(field("package"), "package", rules)?;
    let source = check_url(field("source"), "source", rules)?;

    Ok(Manifest {
        product: field("product").to_string(),
        channel: channel.to_string(),
        version: field("version").to_string(),
        device: field("device").to_string(),
        firmware: field("firmware").to_string(),
        package,
        sha256: sha256.to_string(),
        size,
        source,
        source_sha256: source_sha256.to_string(),
        source_size,
    })
}

/// Whether `text` is a SHA-256 digest: 64 lowercase hex digits.
fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A size in bytes, written in digits only.
fn parse_size(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The URL of the package or of the source, checked against the rules.
fn check_url(raw: &str, field: &'static str, rules: &Rules) -> Result<Url, ManifestError> {
    if rules.prefix.is_some() || !rules.prefixes.is_empty() {
        let matches_single = rules
            .prefix
            .as_deref()
            .is_some_and(|prefix| raw.starts_with(prefix));
        let matches_any = rules
            .prefixes
            .iter()
            .any(|prefix| raw.starts_with(prefix.as_str()));
        if !matches_single && !matches_any {
            return Err(ManifestError::BadValue {
                field,
                detail: format!("{raw:?} is not under the allowed path"),
            });
        }
    }
    let url = Url::parse(raw).map_err(|e| ManifestError::BadValue {
        field,
        detail: format!("{raw:?} is not an address: {e}"),
    })?;
    if !url.https() && !rules.allow_http {
        return Err(ManifestError::BadValue {
            field,
            detail: format!("{raw:?} is not an https address"),
        });
    }
    // A path that walks up leaves the directory the manifest may publish in.
    if url.path().split('/').any(|part| part == "..") {
        return Err(ManifestError::BadValue {
            field,
            detail: format!("{raw:?} walks out of its directory"),
        });
    }
    Ok(url)
}

/// Where a package is written while it is fetched, and where the verified
/// package ends up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageTarget {
    /// The file being written.
    pub part: PathBuf,
    /// The file the verified package is renamed to.
    pub verified: PathBuf,
}

impl PackageTarget {
    /// The target of a package called `name` in `dir`.
    pub fn in_dir(dir: &Path, name: &str) -> PackageTarget {
        PackageTarget {
            part: dir.join(format!("{name}.part")),
            verified: dir.join(name),
        }
    }
}

/// Where the update stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtaStage {
    /// Nothing has been asked for yet.
    Idle,
    /// The manifest is being read.
    Checking,
    /// A newer version is on the server.
    Available,
    /// The installed version is the newest one.
    UpToDate,
    /// The server has an older version: no downgrade.
    Downgrade,
    /// The package is on its way.
    Downloading,
    /// The package's size and digest are being checked.
    Verifying,
    /// The verified package is being put in place.
    Staging,
    /// The package is ready; the reader can hand it over and stop.
    ReadyToApply,
    /// Something went wrong.
    Failed,
}

/// What the update is doing, for the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtaProgress {
    pub stage: OtaStage,
    /// How far the download has come, from 0 to 100.
    pub percent: u8,
    /// The bytes that have arrived.
    pub downloaded_bytes: u64,
    /// The size of the package, when it is known.
    pub total_bytes: Option<u64>,
    /// The version the update is for.
    pub target_version: Option<String>,
    /// What went wrong, when something did.
    pub error: Option<String>,
}

impl OtaProgress {
    /// A report of a stage, with nothing else.
    pub fn stage(stage: OtaStage) -> OtaProgress {
        OtaProgress {
            stage,
            percent: 0,
            downloaded_bytes: 0,
            total_bytes: None,
            target_version: None,
            error: None,
        }
    }

    /// The share of the package that has arrived, in percent.
    pub fn percent_of(bytes: u64, total: Option<u64>) -> u8 {
        let Some(total) = total.filter(|t| *t > 0) else {
            return 0;
        };
        let percent = (bytes as u128 * 100) / total as u128;
        percent.min(100) as u8
    }
}

/// Why the update failed.
#[derive(Debug)]
pub enum OtaError {
    /// The manifest was refused.
    Manifest(ManifestError),
    /// The request failed.
    Http(HttpError),
    /// The server answered with a status the reader did not expect.
    Status(u16),
    /// The manifest is not for this device.
    WrongDevice {
        device: String,
        channel: String,
    },
    /// The package's size is not the one the manifest names.
    SizeMismatch {
        expected: u64,
        actual: u64,
    },
    /// The package's digest is not the one the manifest names.
    DigestMismatch {
        expected: String,
        actual: String,
    },
    /// The manifest is not text.
    NotText,
    /// Download speed stayed below the minimum threshold for too long.
    LowSpeed {
        bytes_per_sec: u64,
        window_secs: u64,
    },
    Io(std::io::Error),
}

impl fmt::Display for OtaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OtaError::Manifest(e) => e.fmt(f),
            OtaError::Http(e) => e.fmt(f),
            OtaError::Status(s) => write!(f, "the server answered HTTP {s}"),
            OtaError::WrongDevice { device, channel } => {
                write!(f, "the update is not for the device {device} ({channel})")
            }
            OtaError::SizeMismatch { expected, actual } => {
                write!(f, "the package is {actual} bytes, expected {expected}")
            }
            OtaError::DigestMismatch { expected, actual } => {
                write!(f, "the package's SHA-256 is {actual}, expected {expected}")
            }
            OtaError::NotText => f.write_str("the manifest is not text"),
            OtaError::LowSpeed {
                bytes_per_sec,
                window_secs,
            } => write!(
                f,
                "the download was too slow ({bytes_per_sec} B/s over {window_secs}s)"
            ),
            OtaError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for OtaError {}

impl From<ManifestError> for OtaError {
    fn from(e: ManifestError) -> Self {
        OtaError::Manifest(e)
    }
}

impl From<HttpError> for OtaError {
    fn from(e: HttpError) -> Self {
        OtaError::Http(e)
    }
}

impl From<std::io::Error> for OtaError {
    fn from(e: std::io::Error) -> Self {
        OtaError::Io(e)
    }
}

/// Read the manifest of a release.
pub fn fetch_manifest(client: &Client, url: &Url, rules: &Rules) -> Result<Manifest, OtaError> {
    let response = client.send(&Request::get(url.clone()), MAX_MANIFEST_BYTES)?;
    if response.status != 200 {
        return Err(OtaError::Status(response.status));
    }
    let text = String::from_utf8(response.body).map_err(|_| OtaError::NotText)?;
    Ok(parse_manifest(&text, rules)?)
}

/// Reads the manifest of a release and checks that it is for this device.
///
/// A manifest that names another model, another channel or another firmware
/// is refused: its package would not run here.
pub fn fetch_for_device(
    client: &Client,
    url: &Url,
    rules: &Rules,
    device: &str,
    channel: &str,
    firmware: &str,
) -> Result<Manifest, OtaError> {
    let manifest = fetch_manifest(client, url, rules)?;
    if !manifest.matches(device, channel, firmware) {
        return Err(OtaError::WrongDevice {
            device: device.to_string(),
            channel: channel.to_string(),
        });
    }
    Ok(manifest)
}

/// Try fetching a device manifest across `origins` in order, falling back on
/// network/TLS/timeout/HTTP errors and returning the first valid manifest.
pub fn fetch_for_device_with_fallback(
    client: &Client,
    origins: &[String],
    rules: &Rules,
    device: &str,
    channel: &str,
    firmware: &str,
) -> Result<Manifest, OtaError> {
    let mut last_err: Option<OtaError> = None;
    for origin in origins {
        let raw = format!("{}/{}/manifest.txt", origin.trim_end_matches('/'), channel);
        let url = match Url::parse(&raw) {
            Ok(url) => url,
            Err(e) => {
                last_err = Some(OtaError::Manifest(ManifestError::BadValue {
                    field: "channel",
                    detail: format!("{raw:?} is not a usable address: {e}"),
                }));
                continue;
            }
        };
        match fetch_for_device(client, &url, rules, device, channel, firmware) {
            Ok(manifest) => return Ok(manifest),
            Err(e) => {
                eprintln!("ota manifest check failed on {origin}: {e}");
                last_err = Some(e);
            }
        }
    }
    Err(last_err.unwrap_or(OtaError::Manifest(ManifestError::MissingField("channel"))))
}

/// Tracks sustained low download speed (`< min_bps` over `window`).
#[derive(Debug)]
struct LowSpeedMonitor {
    min_bps: u64,
    window: Duration,
    window_start: Instant,
    window_bytes: u64,
}

impl LowSpeedMonitor {
    fn new(min_bps: u64, window: Duration, now: Instant) -> Self {
        Self {
            min_bps,
            window,
            window_start: now,
            window_bytes: 0,
        }
    }

    fn record(&mut self, bytes: usize, now: Instant) -> Result<(), OtaError> {
        self.window_bytes += bytes as u64;
        let elapsed = now.saturating_duration_since(self.window_start);
        if elapsed < self.window {
            return Ok(());
        }
        let elapsed_ms = elapsed.as_millis().max(1);
        let actual_bps = ((self.window_bytes as u128 * 1000) / elapsed_ms) as u64;
        if actual_bps < self.min_bps {
            return Err(OtaError::LowSpeed {
                bytes_per_sec: actual_bps,
                window_secs: self.window.as_secs(),
            });
        }
        self.window_start = now;
        self.window_bytes = 0;
        Ok(())
    }
}

/// Compute the SHA-256 of an existing file on disk in lowercase hex.
fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// Download the package of `manifest`, check its size and its digest, and
/// leave it under its final name.
///
/// The bytes go into `target.part` and the digest is computed while they
/// arrive, so the file is never read a second time. Only a package whose size
/// and SHA-256 are exactly the manifest's is renamed to `target.verified`: a
/// package that fails is deleted, so a half-written file never looks like a
/// release.
pub fn download_package(
    client: &Client,
    manifest: &Manifest,
    target: &PackageTarget,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(OtaProgress),
) -> Result<PathBuf, OtaError> {
    download_package_with_origins(client, manifest, &[], target, cancel, progress)
}

/// Download the package of `manifest` across `origins` in order, supporting
/// HTTP `Range` resume on `target.part`, low-speed melt-down (`< 20 KB/s` for
/// `15s`), and automatic fallback to the next origin.
pub fn download_package_with_origins(
    client: &Client,
    manifest: &Manifest,
    origins: &[String],
    target: &PackageTarget,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(OtaProgress),
) -> Result<PathBuf, OtaError> {
    download_package_inner(
        client,
        manifest,
        origins,
        target,
        cancel,
        LOW_SPEED_LIMIT_BPS,
        LOW_SPEED_WINDOW,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn download_package_inner(
    client: &Client,
    manifest: &Manifest,
    origins: &[String],
    target: &PackageTarget,
    cancel: &AtomicBool,
    low_speed_bps: u64,
    low_speed_window: Duration,
    progress: &mut dyn FnMut(OtaProgress),
) -> Result<PathBuf, OtaError> {
    if let Some(parent) = target.part.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let version = Some(manifest.version.clone());

    // If a complete .part file is already on disk, verify it before hitting the network.
    if let Ok(meta) = std::fs::metadata(&target.part) {
        let len = meta.len();
        if len == manifest.size {
            if let Ok(digest) = sha256_file(&target.part) {
                if digest == manifest.sha256 {
                    progress(OtaProgress {
                        stage: OtaStage::Staging,
                        percent: 100,
                        downloaded_bytes: len,
                        total_bytes: Some(manifest.size),
                        target_version: version.clone(),
                        error: None,
                    });
                    std::fs::rename(&target.part, &target.verified)?;
                    progress(OtaProgress {
                        stage: OtaStage::ReadyToApply,
                        percent: 100,
                        downloaded_bytes: len,
                        total_bytes: Some(manifest.size),
                        target_version: version,
                        error: None,
                    });
                    return Ok(target.verified.clone());
                }
            }
            let _ = std::fs::remove_file(&target.part);
        } else if len > manifest.size {
            let _ = std::fs::remove_file(&target.part);
        }
    }

    let urls = if origins.is_empty() {
        vec![manifest.package.clone()]
    } else {
        package_urls_for_origins(&manifest.package, origins)
    };

    let initial_offset = std::fs::metadata(&target.part)
        .map(|m| m.len())
        .unwrap_or(0);
    progress(OtaProgress {
        stage: OtaStage::Downloading,
        percent: OtaProgress::percent_of(initial_offset, Some(manifest.size)),
        downloaded_bytes: initial_offset,
        total_bytes: Some(manifest.size),
        target_version: version.clone(),
        error: None,
    });

    let mut last_err: Option<OtaError> = None;

    for url in &urls {
        if cancel.load(Ordering::Relaxed) {
            return Err(OtaError::Http(HttpError::Cancelled));
        }

        match download_from_url(
            client,
            url,
            manifest,
            target,
            cancel,
            low_speed_bps,
            low_speed_window,
            progress,
        ) {
            Ok(bytes) => {
                progress(OtaProgress {
                    stage: OtaStage::Verifying,
                    percent: 100,
                    downloaded_bytes: bytes,
                    total_bytes: Some(manifest.size),
                    target_version: version.clone(),
                    error: None,
                });
                if bytes != manifest.size {
                    let _ = std::fs::remove_file(&target.part);
                    last_err = Some(OtaError::SizeMismatch {
                        expected: manifest.size,
                        actual: bytes,
                    });
                    eprintln!(
                        "ota package size mismatch from {url}: got {bytes}, expected {}",
                        manifest.size
                    );
                    continue;
                }
                let digest = sha256_file(&target.part)?;
                if digest != manifest.sha256 {
                    let _ = std::fs::remove_file(&target.part);
                    last_err = Some(OtaError::DigestMismatch {
                        expected: manifest.sha256.clone(),
                        actual: digest,
                    });
                    eprintln!("ota package digest mismatch from {url}");
                    continue;
                }

                progress(OtaProgress {
                    stage: OtaStage::Staging,
                    percent: 100,
                    downloaded_bytes: bytes,
                    total_bytes: Some(manifest.size),
                    target_version: version.clone(),
                    error: None,
                });
                std::fs::rename(&target.part, &target.verified)?;
                progress(OtaProgress {
                    stage: OtaStage::ReadyToApply,
                    percent: 100,
                    downloaded_bytes: bytes,
                    total_bytes: Some(manifest.size),
                    target_version: version,
                    error: None,
                });
                return Ok(target.verified.clone());
            }
            Err(OtaError::Http(HttpError::Cancelled)) => {
                return Err(OtaError::Http(HttpError::Cancelled));
            }
            Err(e) => {
                eprintln!("ota package download failed on {url}: {e}");
                last_err = Some(e);
            }
        }
    }

    Err(last_err.unwrap_or(OtaError::Status(0)))
}

#[allow(clippy::too_many_arguments)]
fn download_from_url(
    client: &Client,
    url: &Url,
    manifest: &Manifest,
    target: &PackageTarget,
    cancel: &AtomicBool,
    low_speed_bps: u64,
    low_speed_window: Duration,
    progress: &mut dyn FnMut(OtaProgress),
) -> Result<u64, OtaError> {
    let version = Some(manifest.version.clone());
    let mut offset = std::fs::metadata(&target.part)
        .map(|m| m.len())
        .unwrap_or(0);
    if offset >= manifest.size {
        let _ = std::fs::remove_file(&target.part);
        offset = 0;
    }

    let mut req = Request::get(url.clone());
    if offset > 0 {
        req = req.header("Range", &format!("bytes={offset}-"));
    }

    let (mut resp, _) = client.exchange(&req, |_| true)?;
    let mut status = resp.status().as_u16();

    // If the server rejects our Range (416), discard the stale .part and retry from 0.
    if status == 416 && offset > 0 {
        let _ = std::fs::remove_file(&target.part);
        offset = 0;
        let fresh_req = Request::get(url.clone());
        let (fresh_resp, _) = client.exchange(&fresh_req, |_| true)?;
        resp = fresh_resp;
        status = resp.status().as_u16();
    }

    let mut sink = match status {
        206 if offset > 0 => DigestWriter::resume(&target.part, offset)?,
        200 => DigestWriter::new(&target.part)?,
        _ => return Err(OtaError::Status(status)),
    };

    let content_len = resp.body().content_length();
    if let Some(len) = content_len {
        if sink.bytes + len > MAX_PACKAGE_BYTES {
            return Err(OtaError::Http(HttpError::TooLarge(MAX_PACKAGE_BYTES)));
        }
    }

    let mut reader = resp
        .body_mut()
        .with_config()
        .limit(MAX_PACKAGE_BYTES)
        .reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut monitor = LowSpeedMonitor::new(low_speed_bps, low_speed_window, Instant::now());

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = sink.finish();
            return Err(OtaError::Http(HttpError::Cancelled));
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let _ = sink.finish();
                return Err(OtaError::Io(e));
            }
        };
        sink.write_all(&buf[..n])?;
        if let Err(e) = monitor.record(n, Instant::now()) {
            let _ = sink.finish();
            return Err(e);
        }
        progress(OtaProgress {
            stage: OtaStage::Downloading,
            percent: OtaProgress::percent_of(sink.bytes, Some(manifest.size)),
            downloaded_bytes: sink.bytes,
            total_bytes: Some(manifest.size),
            target_version: version.clone(),
            error: None,
        });
    }

    Ok(sink.finish()?)
}

/// A file that tracks bytes written to `.part`.
struct DigestWriter {
    file: File,
    bytes: u64,
}

impl DigestWriter {
    fn new(path: &Path) -> std::io::Result<DigestWriter> {
        Ok(DigestWriter {
            file: File::create(path)?,
            bytes: 0,
        })
    }

    fn resume(path: &Path, existing_bytes: u64) -> std::io::Result<DigestWriter> {
        let file = OpenOptions::new().append(true).open(path)?;
        Ok(DigestWriter {
            file,
            bytes: existing_bytes,
        })
    }

    /// The file is closed and its bytes are on the disk.
    fn finish(&mut self) -> std::io::Result<u64> {
        self.file.flush()?;
        self.file.sync_all()?;
        Ok(self.bytes)
    }
}

impl Write for DigestWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.file.write(buf)?;
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Bytes as the lowercase hex a manifest writes.
fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from_digit((b >> 4) as u32, 16).unwrap_or('0'));
        out.push(char::from_digit((b & 0x0f) as u32, 16).unwrap_or('0'));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Timeouts;
    use crate::testserver::{Reply, Server};
    use std::time::Duration;

    /// The rules of a device that reads the releases of one channel.
    fn rules(prefix: &str) -> Rules {
        Rules::device(prefix)
    }

    /// A manifest of a release under `base`, with the given version.
    fn manifest_text(base: &str, version: &str, digest: &str, size: u64) -> String {
        format!(
            "{HEADER}\n\
             product={PRODUCT}\n\
             channel=ko2-5.16\n\
             version={version}\n\
             device=oasis2\n\
             firmware=5.16\n\
             package={base}package.tar.gz\n\
             sha256={digest}\n\
             size={size}\n\
             source={base}source.tar.gz\n\
             source-sha256={digest}\n\
             source-size={size}\n"
        )
    }

    const DIGEST: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    /// A manifest that is valid in every other respect.
    fn good(base: &str) -> String {
        manifest_text(base, "1.2.3", DIGEST, 1024)
    }

    // ------------------------------------------------------------ the manifest

    #[test]
    fn a_valid_manifest_is_read() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let m = parse_manifest(&good(base), &rules(base)).unwrap();
        assert_eq!(m.product, PRODUCT);
        assert_eq!(m.channel, "ko2-5.16");
        assert_eq!(m.version, "1.2.3");
        assert_eq!(m.device, "oasis2");
        assert_eq!(m.firmware, "5.16");
        assert_eq!(m.size, 1024);
        assert_eq!(m.sha256, DIGEST);
        assert_eq!(m.package.to_string(), format!("{base}package.tar.gz"));
        assert_eq!(m.source_size, 1024);
    }

    #[test]
    fn the_manifest_needs_its_header() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let text = good(base).replace(HEADER, "MOYUE-OTA-2");
        assert_eq!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadHeader)
        );
        assert_eq!(parse_manifest("", &rules(base)), Err(ManifestError::Empty));
    }

    #[test]
    fn every_field_is_needed_exactly_once() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        // A field missing.
        let text = good(base).replace("\nsize=1024\n", "\n");
        assert_eq!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::MissingField("size"))
        );
        // A field twice.
        let text = format!("{}{}\n", good(base), "size=1024\n");
        assert_eq!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::DuplicateField("size".into()))
        );
        // A field the format does not know.
        let text = format!("{}{}\n", good(base), "signature=abc\n");
        assert_eq!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::UnknownField("signature".into()))
        );
    }

    #[test]
    fn a_manifest_may_not_have_blank_lines_or_strange_bytes() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let text = good(base).replace("size=1024\n", "size=1024\n\n");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadLine(_))
        ));
        let text = good(base).replace('\n', "\r\n");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadLine(_))
        ));
        let text = good(base).replace("version=1.2.3", "version = 1.2.3");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadLine(_))
        ));
        let text = good(base).replace("version=1.2.3", "version=1.2.3 ");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadLine(_))
        ));
    }

    #[test]
    fn a_manifest_too_large_is_refused() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let text = format!("{}{}", good(base), "x".repeat(MAX_MANIFEST_BYTES as usize));
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::TooLarge(_))
        ));
    }

    #[test]
    fn the_values_are_checked() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        // Another product.
        let text = good(base).replace("product=moyue-preview", "product=moyue");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue {
                field: "product",
                ..
            })
        ));
        // A version that is not X.Y.Z.
        for bad in ["1.2", "1.2.3.4", "01.2.3", "1.2.3a", "1.2.1000"] {
            let text = good(base).replace("version=1.2.3", &format!("version={bad}"));
            assert!(
                matches!(
                    parse_manifest(&text, &rules(base)),
                    Err(ManifestError::BadValue {
                        field: "version",
                        ..
                    })
                ),
                "{bad} should be refused"
            );
        }
        // An empty value.
        let text = good(base).replace("version=1.2.3", "version=");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadLine(_))
        ));
        // A digest that is not one.
        let text = good(base).replace(DIGEST, &"z".repeat(64));
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue {
                field: "sha256",
                ..
            })
        ));
        // A size that is not one.
        let text = good(base).replace("size=1024", "size=lots");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue { field: "size", .. })
        ));
        // A size over the limit.
        let text = good(base).replace("size=1024", &format!("size={}", MAX_PACKAGE_BYTES + 1));
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue { field: "size", .. })
        ));
        // An empty size.
        let text = good(base).replace("size=1024", "size=0");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue { field: "size", .. })
        ));
    }

    #[test]
    fn the_addresses_must_be_https_and_under_the_allowed_path() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        // Another host.
        let text = good(base).replace(base, "https://elsewhere.example.org/");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue {
                field: "package",
                ..
            })
        ));
        // Plain http on a device.
        let text = good(base).replace("https://", "http://");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue {
                field: "package",
                ..
            })
        ));
        // A path that walks out of the directory.
        let text = good(base).replace("package.tar.gz", "../../etc/passwd");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue {
                field: "package",
                ..
            })
        ));
        // An address that is not one.
        let text = good(base).replace(&format!("{base}package.tar.gz"), "not-an-address");
        assert!(matches!(
            parse_manifest(&text, &rules(base)),
            Err(ManifestError::BadValue {
                field: "package",
                ..
            })
        ));
    }

    // ------------------------------------------------------------- the version

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(
            Version::parse("1.2.3").unwrap(),
            Version::parse("1.2.3").unwrap()
        );
        assert!(Version::parse("1.10.0").unwrap() > Version::parse("1.9.9").unwrap());
        assert!(Version::parse("2.0.0").unwrap() > Version::parse("1.999.999").unwrap());
        assert!(Version::parse("0.0.1").unwrap() > Version::parse("0.0.0").unwrap());
        assert_eq!(Version::parse("1.2.3").unwrap().to_string(), "1.2.3");
    }

    #[test]
    fn a_manifest_says_whether_there_is_an_update() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let m = parse_manifest(&good(base), &rules(base)).unwrap();
        // The server has a newer version.
        assert_eq!(m.compare("1.2.2").unwrap(), Check::Available);
        assert_eq!(m.compare("0.9.9").unwrap(), Check::Available);
        // The same version.
        assert_eq!(m.compare("1.2.3").unwrap(), Check::UpToDate);
        // The server has an older version: no downgrade.
        assert_eq!(m.compare("1.2.4").unwrap(), Check::Downgrade);
        assert_eq!(m.compare("2.0.0").unwrap(), Check::Downgrade);
        // An installed version that is not one.
        assert!(matches!(
            m.compare("1.2"),
            Err(ManifestError::BadValue {
                field: "version",
                ..
            })
        ));
    }

    #[test]
    fn a_manifest_is_for_one_device_and_one_firmware() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let m = parse_manifest(&good(base), &rules(base)).unwrap();
        assert!(m.matches("oasis2", "ko2-5.16", "5.16"));
        // A newer firmware of the same line is covered.
        assert!(m.matches("oasis2", "ko2-5.16", "5.16.2"));
        // Another device, another channel, another firmware.
        assert!(!m.matches("pw4", "ko2-5.16", "5.16"));
        assert!(!m.matches("oasis2", "ko2-5.13", "5.16"));
        assert!(!m.matches("oasis2", "ko2-5.16", "5.13"));
        assert!(!m.matches("oasis2", "ko2-5.16", "5.17"));
    }

    // ------------------------------------------------------------ the download

    /// A client that may talk to anything.
    fn client() -> Client {
        Client::new(Policy::open(), Timeouts::quick(Duration::from_secs(10)))
    }

    use crate::policy::Policy;

    /// The digest of `bytes`.
    fn digest_of(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex_lower(&hasher.finalize())
    }

    /// A manifest of a package the server holds.
    fn manifest_of(server: &Server, bytes: &[u8]) -> (Manifest, Rules) {
        let base = format!("http://127.0.0.1:{}/ota/ko2-5.16/", server.url("/").port());
        let text = manifest_text(&base, "1.2.3", &digest_of(bytes), bytes.len() as u64);
        let rules = Rules {
            prefix: Some(base),
            prefixes: Vec::new(),
            allow_http: true,
        };
        let m = parse_manifest(&text, &rules).unwrap();
        (m, rules)
    }

    #[test]
    fn the_manifest_is_read_over_http() {
        let server = Server::start(|_| Reply::text(200, "MOYUE-OTA-1\n"));
        let rules = Rules {
            prefix: Some(format!("http://127.0.0.1:{}/", server.url("/").port())),
            prefixes: Vec::new(),
            allow_http: true,
        };
        let url = server.url("/manifest.txt");
        // The server answers something that is not a manifest.
        let e = fetch_manifest(&client(), &url, &rules).unwrap_err();
        assert!(matches!(e, OtaError::Manifest(_)));
    }

    #[test]
    fn the_manifest_is_read_over_http_when_it_is_one() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let text = good(base);
        let server = Server::start(move |_| Reply::text(200, &text));
        let rules = Rules {
            prefix: Some(base.to_string()),
            prefixes: Vec::new(),
            allow_http: true,
        };
        let url = server.url("/manifest.txt");
        let m = fetch_manifest(&client(), &url, &rules).unwrap();
        assert_eq!(m.version, "1.2.3");
        assert_eq!(m.compare("1.2.2").unwrap(), Check::Available);
    }

    #[test]
    fn the_package_is_downloaded_and_verified() {
        let payload: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let served = payload.clone();
        let server = Server::start(move |_| Reply::typed(200, "application/gzip", &served));
        let (manifest, _) = manifest_of(&server, &payload);
        let dir = std::env::temp_dir().join("aristotle-ota-verified");
        let _ = std::fs::remove_dir_all(&dir);
        let target = PackageTarget::in_dir(&dir, "package.tar.gz");
        let cancel = AtomicBool::new(false);
        let mut seen: Vec<OtaProgress> = Vec::new();
        let path = download_package(&client(), &manifest, &target, &cancel, &mut |p| {
            seen.push(p)
        })
        .unwrap();

        // The verified package is under its final name.
        assert_eq!(path, target.verified);
        assert!(target.verified.exists());
        assert!(!target.part.exists());
        assert_eq!(std::fs::read(&path).unwrap(), payload);

        // The progress went from the start to the end, and never back.
        let percents: Vec<u8> = seen.iter().map(|p| p.percent).collect();
        assert!(percents.windows(2).all(|w| w[0] <= w[1]), "{percents:?}");
        assert_eq!(percents.first().copied(), Some(0));
        assert_eq!(percents.last().copied(), Some(100));
        // The stages are the ones the screen shows.
        let stages: Vec<OtaStage> = seen.iter().map(|p| p.stage).collect();
        assert!(stages.contains(&OtaStage::Downloading));
        assert!(stages.contains(&OtaStage::Verifying));
        assert!(stages.contains(&OtaStage::Staging));
        assert_eq!(stages.last(), Some(&OtaStage::ReadyToApply));
        // The bytes are counted.
        assert_eq!(seen.last().unwrap().downloaded_bytes, payload.len() as u64);
        assert_eq!(seen.last().unwrap().total_bytes, Some(payload.len() as u64));
    }

    #[test]
    fn a_package_with_the_wrong_digest_is_deleted() {
        let payload = b"the package that is not the one".to_vec();
        let served = payload.clone();
        let server = Server::start(move |_| Reply::typed(200, "application/gzip", &served));
        let (mut manifest, _) = manifest_of(&server, &payload);
        // The manifest names another digest.
        manifest.sha256 = digest_of(b"another package");
        let dir = std::env::temp_dir().join("aristotle-ota-baddigest");
        let _ = std::fs::remove_dir_all(&dir);
        let target = PackageTarget::in_dir(&dir, "package.tar.gz");
        let cancel = AtomicBool::new(false);
        let e = download_package(&client(), &manifest, &target, &cancel, &mut |_| {}).unwrap_err();
        assert!(matches!(e, OtaError::DigestMismatch { .. }));
        // Nothing is left behind.
        assert!(!target.part.exists());
        assert!(!target.verified.exists());
    }

    #[test]
    fn a_package_with_the_wrong_size_is_deleted() {
        let payload = b"the package that is too short".to_vec();
        let served = payload.clone();
        let server = Server::start(move |_| Reply::typed(200, "application/gzip", &served));
        let (mut manifest, _) = manifest_of(&server, &payload);
        manifest.size = payload.len() as u64 + 10;
        let dir = std::env::temp_dir().join("aristotle-ota-badsize");
        let _ = std::fs::remove_dir_all(&dir);
        let target = PackageTarget::in_dir(&dir, "package.tar.gz");
        let cancel = AtomicBool::new(false);
        let e = download_package(&client(), &manifest, &target, &cancel, &mut |_| {}).unwrap_err();
        assert!(matches!(e, OtaError::SizeMismatch { .. }));
        assert!(!target.part.exists());
        assert!(!target.verified.exists());
    }

    #[test]
    fn a_manifest_of_another_device_is_refused() {
        let base = "https://me.chen-cn.top/moyue/ota/ko2-5.16/";
        let text = good(base);
        let server = Server::start(move |_| Reply::text(200, &text));
        let rules = Rules {
            prefix: Some(base.to_string()),
            prefixes: Vec::new(),
            allow_http: true,
        };
        let url = server.url("/manifest.txt");
        // The device is the one the manifest names.
        let m = fetch_for_device(&client(), &url, &rules, "oasis2", "ko2-5.16", "5.16").unwrap();
        assert_eq!(m.device, "oasis2");
        // Another model: refused.
        let e = fetch_for_device(&client(), &url, &rules, "pw4", "ko2-5.16", "5.16").unwrap_err();
        assert!(matches!(e, OtaError::WrongDevice { .. }), "{e}");
        // Another channel: refused.
        let e =
            fetch_for_device(&client(), &url, &rules, "oasis2", "ko2-5.13", "5.16").unwrap_err();
        assert!(matches!(e, OtaError::WrongDevice { .. }), "{e}");
        // Another firmware: refused.
        let e =
            fetch_for_device(&client(), &url, &rules, "oasis2", "ko2-5.16", "5.13").unwrap_err();
        assert!(matches!(e, OtaError::WrongDevice { .. }), "{e}");
    }

    #[test]
    fn the_progress_grows_with_the_bytes() {
        assert_eq!(OtaProgress::percent_of(0, Some(100)), 0);
        assert_eq!(OtaProgress::percent_of(50, Some(100)), 50);
        assert_eq!(OtaProgress::percent_of(100, Some(100)), 100);
        // More bytes than the size are still a full bar.
        assert_eq!(OtaProgress::percent_of(200, Some(100)), 100);
        // Without a size there is no share to show.
        assert_eq!(OtaProgress::percent_of(200, None), 0);
    }

    #[test]
    fn origin_list_resolution_orders_direct_before_cloudflare_and_honors_overrides() {
        assert_eq!(
            resolve_origins(None, None, None),
            vec![DIRECT_BASE_URL.to_string(), FALLBACK_BASE_URL.to_string()]
        );
        assert_eq!(
            resolve_origins(None, None, Some("https://mirror.example.org/ota/chan/")),
            vec!["https://mirror.example.org/ota/chan".to_string()]
        );
        assert_eq!(
            resolve_origins(
                None,
                Some("https://a.example.org/ota/ , https://b.example.org/ota"),
                Some("https://ignored.example.org/ota")
            ),
            vec![
                "https://a.example.org/ota".to_string(),
                "https://b.example.org/ota".to_string()
            ]
        );
        assert_eq!(
            resolve_origins(
                Some("https://explicit.example.org/ota/"),
                Some("https://a.example.org/ota"),
                Some("https://b.example.org/ota")
            ),
            vec!["https://explicit.example.org/ota".to_string()]
        );
    }

    #[test]
    fn package_urls_rewrite_canonical_prefix_across_configured_origins() {
        let pkg =
            Url::parse("https://me.chen-cn.top/moyue/ota/chan/0DU-5.16.2.1.1/p.tar.gz").unwrap();
        let origins = vec![DIRECT_BASE_URL.to_string(), FALLBACK_BASE_URL.to_string()];
        let urls = package_urls_for_origins(&pkg, &origins);
        assert_eq!(
            urls.iter().map(ToString::to_string).collect::<Vec<_>>(),
            vec![
                "https://ota-direct.chen-cn.top:8443/moyue/ota/chan/0DU-5.16.2.1.1/p.tar.gz",
                "https://me.chen-cn.top/moyue/ota/chan/0DU-5.16.2.1.1/p.tar.gz",
            ]
        );
    }

    #[test]
    fn manifest_and_package_fall_back_when_primary_origin_fails() {
        let payload: Vec<u8> = (0..12_000u32).map(|i| (i % 251) as u8).collect();
        let digest = digest_of(&payload);

        let primary = Server::start(|_| Reply::text(503, "primary down"));
        let served = payload.clone();
        let secondary = Server::start(move |req| {
            if req.path.ends_with("/manifest.txt") {
                let base = "https://me.chen-cn.top/moyue/ota/chan/ko2-5.16/";
                Reply::text(
                    200,
                    &manifest_text(base, "1.2.3", &digest, served.len() as u64),
                )
            } else {
                Reply::typed(200, "application/gzip", &served)
            }
        });

        let origins = vec![
            format!(
                "http://127.0.0.1:{}/moyue/ota/chan",
                primary.url("/").port()
            ),
            format!(
                "http://127.0.0.1:{}/moyue/ota/chan",
                secondary.url("/").port()
            ),
        ];
        let rules = Rules {
            prefix: None,
            prefixes: vec![
                "https://me.chen-cn.top/moyue/ota/chan/ko2-5.16/".to_string(),
                format!(
                    "http://127.0.0.1:{}/moyue/ota/chan/ko2-5.16/",
                    secondary.url("/").port()
                ),
            ],
            allow_http: true,
        };
        let manifest = fetch_for_device_with_fallback(
            &client(),
            &origins,
            &rules,
            "oasis2",
            "ko2-5.16",
            "5.16",
        )
        .unwrap();
        assert_eq!(manifest.version, "1.2.3");

        let dir = std::env::temp_dir().join("aristotle-ota-fallback");
        let _ = std::fs::remove_dir_all(&dir);
        let target = PackageTarget::in_dir(&dir, "package.tar.gz");
        let cancel = AtomicBool::new(false);
        let path = download_package_with_origins(
            &client(),
            &manifest,
            &origins,
            &target,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        assert_eq!(primary.requests.lock().unwrap().len(), 2);
    }

    #[test]
    fn download_resumes_from_part_file_with_range_206_and_handles_200_restart() {
        let payload: Vec<u8> = (0..10_000u32).map(|i| (i % 199) as u8).collect();
        let split = 4096usize;
        let served = payload.clone();
        let server = Server::start(move |req| {
            if let Some(range) = req.header("range") {
                let start: usize = range
                    .strip_prefix("bytes=")
                    .and_then(|s| s.strip_suffix('-'))
                    .and_then(|s| s.parse().ok())
                    .unwrap();
                Reply::typed(206, "application/gzip", &served[start..]).with_header(
                    "Content-Range",
                    &format!("bytes {}-{}/{}", start, served.len() - 1, served.len()),
                )
            } else {
                Reply::typed(200, "application/gzip", &served)
            }
        });

        let (manifest, _) = manifest_of(&server, &payload);
        let dir = std::env::temp_dir().join("aristotle-ota-resume-206");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = PackageTarget::in_dir(&dir, "package.tar.gz");
        std::fs::write(&target.part, &payload[..split]).unwrap();

        let cancel = AtomicBool::new(false);
        let path = download_package(&client(), &manifest, &target, &cancel, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        let reqs = server.requests.lock().unwrap();
        assert_eq!(
            reqs[0].header("range"),
            Some(format!("bytes={split}-").as_str())
        );

        // Now test a server that ignores Range and replies 200 OK from byte 0.
        let served2 = payload.clone();
        let full_server = Server::start(move |_| Reply::typed(200, "application/gzip", &served2));
        let (manifest2, _) = manifest_of(&full_server, &payload);
        let dir2 = std::env::temp_dir().join("aristotle-ota-resume-200");
        let _ = std::fs::remove_dir_all(&dir2);
        std::fs::create_dir_all(&dir2).unwrap();
        let target2 = PackageTarget::in_dir(&dir2, "package.tar.gz");
        std::fs::write(&target2.part, &payload[..split]).unwrap();
        let path2 =
            download_package(&client(), &manifest2, &target2, &cancel, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&path2).unwrap(), payload);
    }

    #[test]
    fn low_speed_monitor_triggers_meltdown_when_sustained_below_threshold() {
        let t0 = Instant::now();
        let mut monitor = LowSpeedMonitor::new(LOW_SPEED_LIMIT_BPS, Duration::from_secs(15), t0);
        // Before 15s, even 1 KB does not trigger.
        assert!(monitor.record(1024, t0 + Duration::from_secs(10)).is_ok());
        // At 15s with only 2 KB total (~136 B/s < 20 KB/s), melt-down triggers.
        let err = monitor
            .record(1024, t0 + Duration::from_secs(15))
            .unwrap_err();
        assert!(matches!(err, OtaError::LowSpeed { .. }));
    }
}
