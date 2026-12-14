// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small blocking HTTP client over `ureq`: timeouts, a body size limit,
//! the device's host allowlist on every hop, and Basic or Digest auth sent
//! only to the origin the credentials belong to.
//!
//! Redirects are followed here, not by `ureq`, so each target is checked
//! against the [`Policy`] before any connection: at most
//! [`MAX_REDIRECTS`], for `GET` only. No proxy is used, whatever the
//! environment says, because a proxy would carry traffic to hosts the
//! allowlist does not name.
//!
//! Every call blocks; the app runs them on worker threads.

use std::fmt;
use std::io::{Read, Write};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::auth::{self, Credentials, Scheme};
use crate::dial::{global_dns_cache, HappyEyeballsTcpConnector, SmartResolver};
use crate::policy::Policy;
use crate::url::{Url, UrlError};
use ureq::unversioned::transport::Connector as _;
use ureq::RequestExt as _;

pub const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str = concat!("Aristotle/", env!("CARGO_PKG_VERSION"));

#[derive(Debug)]
pub enum Error {
    Url(UrlError),
    /// The device's policy does not allow this `host:port`.
    NotAllowed(String),
    /// `https://` in a build without the `tls` feature.
    NoTls,
    /// The server could not be reached: DNS, refused, unreachable.
    Connect(String),
    Timeout,
    /// The body is larger than the caller allows.
    TooLarge(u64),
    TooManyRedirects,
    /// The server asked for credentials we don't have, or refused them.
    Unauthorized,
    /// A status the caller did not expect, with the start of the body.
    Status(u16, String),
    /// TLS failed; `clock` when the certificate is not valid at the
    /// device's time, which usually means a wrong clock.
    Tls {
        clock: bool,
        detail: String,
    },
    Cancelled,
    Io(std::io::Error),
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Url(e) => e.fmt(f),
            Error::NotAllowed(h) => write!(f, "{h} is not in the allowed hosts"),
            Error::NoTls => f.write_str("this build has no HTTPS"),
            Error::Connect(d) => write!(f, "can't connect: {d}"),
            Error::Timeout => f.write_str("the server did not answer in time"),
            Error::TooLarge(n) => write!(f, "larger than {n} bytes"),
            Error::TooManyRedirects => f.write_str("too many redirects"),
            Error::Unauthorized => f.write_str("the user name or password was refused"),
            Error::Status(s, body) if body.is_empty() => write!(f, "HTTP {s}"),
            Error::Status(s, body) => write!(f, "HTTP {s}: {body}"),
            Error::Tls { detail, .. } => write!(f, "TLS: {detail}"),
            Error::Cancelled => f.write_str("cancelled"),
            Error::Io(e) => e.fmt(f),
            Error::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Whether this failure happened before any HTTP request bytes reached the
    /// server (DNS, TCP connect/timeout, or non-clock TLS handshake failure),
    /// making it safe to retry even for non-idempotent methods like `POST`.
    pub fn is_pre_send_retryable(&self) -> bool {
        matches!(self, Error::Connect(_) | Error::Tls { clock: false, .. })
    }

    /// Whether this failure is transient and safe to retry for idempotent
    /// requests such as `GET` (adds post-send timeouts and abrupt peer
    /// disconnects such as `UnexpectedEof` / `BrokenPipe` / `ConnectionAborted`).
    pub fn is_idempotent_retryable(&self) -> bool {
        if self.is_pre_send_retryable() || matches!(self, Error::Timeout) {
            return true;
        }
        matches!(
            self,
            Error::Io(io)
                if matches!(
                    io.kind(),
                    std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::NotConnected
                        | std::io::ErrorKind::InvalidInput
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::WouldBlock
                )
        )
    }
}

impl From<UrlError> for Error {
    fn from(e: UrlError) -> Self {
        Error::Url(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

fn from_ureq(e: ureq::Error) -> Error {
    use ureq::Error as U;
    match e {
        U::Timeout(ureq::Timeout::Resolve) => Error::Connect("resolve timed out".into()),
        U::Timeout(ureq::Timeout::Connect) => Error::Connect("connect timed out".into()),
        U::Timeout(_) => Error::Timeout,
        U::HostNotFound => Error::Connect("host not found".into()),
        U::ConnectionFailed => Error::Connect("connection failed".into()),
        U::BodyExceedsLimit(n) => Error::TooLarge(n),
        U::TooManyRedirects => Error::TooManyRedirects,
        U::Io(io) => match io.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Error::Timeout,
            std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::HostUnreachable
            | std::io::ErrorKind::NetworkUnreachable
            | std::io::ErrorKind::AddrNotAvailable => Error::Connect(io.to_string()),
            _ => tls_or_io(io),
        },
        U::Tls(d) => Error::Tls {
            clock: false,
            detail: d.into(),
        },
        #[cfg(feature = "tls")]
        U::Rustls(r) => {
            let s = r.to_string();
            let lower = s.to_ascii_lowercase();
            let clock = lower.contains("expired") || lower.contains("notvalidyet");
            Error::Tls { clock, detail: s }
        }
        other => {
            let s = other.to_string();
            if s.contains("https") && s.to_ascii_lowercase().contains("tls") {
                Error::NoTls
            } else {
                Error::Other(s)
            }
        }
    }
}

/// rustls reports certificate problems as I/O errors wrapping its own;
/// an expired or not-yet-valid certificate on a device with a good
/// certificate store is nearly always a wrong clock.
fn tls_or_io(io: std::io::Error) -> Error {
    let s = io.to_string();
    let lower = s.to_ascii_lowercase();
    if lower.contains("certificate") || lower.contains("tls") {
        let clock = lower.contains("expired") || lower.contains("notvalidyet");
        Error::Tls { clock, detail: s }
    } else {
        Error::Io(io)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    /// `PROPFIND`, the WebDAV collection listing (RFC 4918 §9.1).
    Propfind,
    /// `MKCOL`, the WebDAV collection creation (RFC 4918 §9.3).
    Mkcol,
    /// `HEAD`, a `GET` whose body is not read.
    Head,
    /// `DELETE`, the WebDAV resource removal (RFC 9110 §9.3.5).
    Delete,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Propfind => "PROPFIND",
            Method::Mkcol => "MKCOL",
            Method::Head => "HEAD",
            Method::Delete => "DELETE",
        }
    }

    /// Whether repeating the request cannot change the server's state, so a
    /// transient failure after the request bytes were sent is safe to retry.
    ///
    /// `DELETE` and `MKCOL` are deliberately excluded: both are idempotent in
    /// RFC 7231 terms, but a lost response leaves the caller unable to tell
    /// whether the collection is gone or was just created by another device.
    pub fn is_idempotent_read(self) -> bool {
        matches!(self, Method::Get | Method::Head | Method::Propfind)
    }
}

/// One request. Build with [`Request::get`] and friends.
#[derive(Clone)]
pub struct Request {
    pub method: Method,
    pub url: Url,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Sent to `url`'s origin only, never across a redirect to another.
    pub credentials: Option<Credentials>,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers_for_debug(&self.headers))
            .field("body_bytes", &self.body.as_ref().map(Vec::len))
            .field(
                "credentials",
                &self.credentials.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Header names with the values hidden for the ones that carry a credential;
/// the rest are safe to show.
fn headers_for_debug(headers: &[(String, String)]) -> Vec<(&str, &str)> {
    headers
        .iter()
        .map(|(name, value)| {
            let shown = if is_secret_header(name) {
                "[REDACTED]"
            } else {
                value.as_str()
            };
            (name.as_str(), shown)
        })
        .collect()
}

fn is_secret_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "set-cookie"
            | "encryptkey"
            | "apikey"
            | "x-api-key"
            | "x-device-id"
    )
}

impl Request {
    pub fn get(url: Url) -> Request {
        Request {
            method: Method::Get,
            url,
            headers: Vec::new(),
            body: None,
            credentials: None,
        }
    }

    pub fn post(url: Url, body: Vec<u8>) -> Request {
        Request {
            method: Method::Post,
            body: Some(body),
            ..Request::get(url)
        }
    }

    pub fn put(url: Url, body: Vec<u8>) -> Request {
        Request {
            method: Method::Put,
            body: Some(body),
            ..Request::get(url)
        }
    }

    /// A `PROPFIND` with the WebDAV query body (RFC 4918 §9.1).
    pub fn propfind(url: Url, body: Vec<u8>) -> Request {
        Request {
            method: Method::Propfind,
            body: Some(body),
            ..Request::get(url)
        }
    }

    /// A `MKCOL` with no body (RFC 4918 §9.3).
    pub fn mkcol(url: Url) -> Request {
        Request {
            method: Method::Mkcol,
            ..Request::get(url)
        }
    }

    /// A `HEAD`; the response has no body (RFC 9110 §9.3.2).
    pub fn head(url: Url) -> Request {
        Request {
            method: Method::Head,
            ..Request::get(url)
        }
    }

    /// A `DELETE` with no body (RFC 9110 §9.3.5).
    pub fn delete(url: Url) -> Request {
        Request {
            method: Method::Delete,
            ..Request::get(url)
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Request {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn credentials(mut self, c: Option<Credentials>) -> Request {
        self.credentials = c;
        self
    }
}

pub struct Response {
    pub status: u16,
    /// Where the body came from, after redirects.
    pub url: Url,
    pub content_type: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("url", &self.url)
            .field("content_type", &self.content_type)
            .field("headers", &headers_for_debug(&self.headers))
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

impl Response {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Timeouts for one kind of work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// Connecting, including DNS.
    pub connect: Duration,
    /// From sending the request to the end of the response headers.
    pub response: Duration,
    /// Reading the whole body.
    pub body: Duration,
}

impl Timeouts {
    /// Small API calls: everything within a few seconds.
    pub fn quick(total: Duration) -> Timeouts {
        Timeouts {
            connect: total,
            response: total,
            body: total,
        }
    }
}

/// Which outbound requests should be routed through a configured proxy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyScope {
    /// Applies to external services (Z-Library, OPDS/external catalogs,
    /// cloud/external downloads).
    #[default]
    ExternalOnly,
    /// Applies to all outbound HTTP except LAN/loopback.
    All,
}

/// User-configured HTTP or SOCKS5 proxy settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProxyConfig {
    /// Whether the proxy is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Proxy URL (`http://`, `https://`, `socks5://`, `socks5h://`, with
    /// optional `user:pass@host:port`).
    #[serde(default)]
    pub url: String,
    /// Which requests use the proxy.
    #[serde(default)]
    pub scope: ProxyScope,
}

impl ProxyConfig {
    /// Validate the proxy configuration.
    ///
    /// When `enabled` is `false`, returns `Ok(())`. When `enabled` is `true`,
    /// verifies the scheme (`http`, `https`, `socks5`, `socks5h`), non-empty
    /// host, valid port (if specified), and that `ureq::Proxy::new` accepts it.
    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        validate_proxy_url(&self.url)
    }
}

fn validate_proxy_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("proxy URL cannot be empty".into());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(
            "proxy URL must include a scheme (http://, https://, socks5://, socks5h://)".into(),
        );
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if !matches!(
        scheme_lower.as_str(),
        "http" | "https" | "socks5" | "socks5h"
    ) {
        return Err(format!(
            "unsupported proxy scheme '{scheme}' (expected http, https, socks5, or socks5h)"
        ));
    }
    // Strip path/query if any.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // Strip optional userinfo@
    let host_port = match authority.rsplit_once('@') {
        Some((_, hp)) => hp,
        None => authority,
    };
    if host_port.is_empty() {
        return Err("proxy URL is missing a host".into());
    }
    let (host, port_str) = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let Some((ipv6, remainder)) = after_bracket.split_once(']') else {
            return Err("proxy URL has an unclosed IPv6 bracket".into());
        };
        let port = remainder.strip_prefix(':');
        if !remainder.is_empty() && port.is_none() {
            return Err("proxy URL has invalid characters after IPv6 host".into());
        }
        (ipv6, port)
    } else if let Some((h, p)) = host_port.rsplit_once(':') {
        (h, Some(p))
    } else {
        (host_port, None)
    };
    if host.trim().is_empty() {
        return Err("proxy URL is missing a host".into());
    }
    if let Some(p) = port_str {
        if p.is_empty() {
            return Err("proxy URL has an empty port".into());
        }
        let port: u16 = p.parse().map_err(|_| format!("invalid proxy port '{p}'"))?;
        if port == 0 {
            return Err("proxy port cannot be 0".into());
        }
    }
    ureq::Proxy::new(trimmed).map_err(|e| format!("invalid proxy URL: {e}"))?;
    Ok(())
}

/// Returns `true` if `host` is a loopback or private LAN address that must
/// always bypass any configured proxy.
pub fn is_lan_or_loopback_host(host: &str) -> bool {
    let bare = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if bare.is_empty() {
        return false;
    }
    if bare == "localhost" || bare.ends_with(".localhost") || bare.ends_with(".local") {
        return true;
    }
    let Ok(ip) = bare.parse::<IpAddr>() else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified();
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || (seg0 & 0xfe00) == 0xfc00
                || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

static GLOBAL_PROXY: OnceLock<RwLock<ProxyConfig>> = OnceLock::new();

/// Set the process-wide proxy configuration and invalidate cached proxy agents.
pub fn set_global_proxy(cfg: ProxyConfig) {
    let lock = GLOBAL_PROXY.get_or_init(|| RwLock::new(ProxyConfig::default()));
    *lock.write().unwrap_or_else(|e| e.into_inner()) = cfg;
    if let Some(pool) = SHARED_PROXY_AGENTS.get() {
        pool.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    if let Some(pool) = SHARED_AGENTS.get() {
        pool.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Return a snapshot of the current process-wide proxy configuration.
pub fn global_proxy() -> ProxyConfig {
    let lock = GLOBAL_PROXY.get_or_init(|| RwLock::new(ProxyConfig::default()));
    lock.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Probe connectivity through `cfg` with a lightweight `GET` request (timeout <= 8s).
///
/// Returns elapsed milliseconds on an HTTP 2xx/3xx/4xx response from the target,
/// or a descriptive error string on validation, connection, auth, or timeout failure.
pub fn test_proxy_connectivity(cfg: &ProxyConfig, probe_url: Option<&str>) -> Result<u64, String> {
    validate_proxy_url(&cfg.url)?;
    let target = probe_url.unwrap_or("https://zlib-edge.chen-cn.top/health");
    let url = Url::parse(target).map_err(|e| format!("invalid probe URL: {e}"))?;
    let mut active_cfg = cfg.clone();
    active_cfg.enabled = true;
    active_cfg.scope = ProxyScope::All;
    let client = Client::new(Policy::open(), Timeouts::quick(Duration::from_secs(8)))
        .with_external(true)
        .with_proxy(active_cfg);
    let req = Request::get(url);
    let start = Instant::now();
    let resp = client.send(&req, 64 * 1024).map_err(|e| e.to_string())?;
    if (200..500).contains(&resp.status) {
        Ok(start.elapsed().as_millis().max(1) as u64)
    } else {
        Err(format!("HTTP {}", resp.status))
    }
}

/// Bounded LRU pool of shared [`Client`] instances keyed by `(Policy, Timeouts, external)`.
///
/// Separate `Timeouts` values for the same [`Policy`] share one underlying
/// `ureq::Agent` (via [`SHARED_AGENTS`]), so HTTP/1.1 Keep-Alive sockets,
/// the parsed `rustls` root CA store, the TLS session cache, and the fast-IP
/// DNS cache are preserved across `ReadestTransport::new`, `with_timeout(30)`,
/// and `with_timeout(5)` calls alike.
const SHARED_CLIENT_POOL_CAPACITY: usize = 8;

/// Keep idle Keep-Alive sockets alive for 90s (matching Cloudflare's ~100s
/// edge idle timeout instead of ureq's 15s default) so reading a page or two
/// between sync taps stays on a warm TLS socket.
const IDLE_CONNECTION_MAX_AGE: Duration = Duration::from_secs(90);

type SharedClientPool = Mutex<Vec<((Policy, Timeouts, bool), Arc<Client>)>>;
type SharedAgentPool = Mutex<Vec<(Policy, ureq::Agent)>>;
type SharedProxyAgentPool = Mutex<Vec<((Policy, String), ureq::Agent)>>;

static SHARED_CLIENTS: OnceLock<SharedClientPool> = OnceLock::new();
static SHARED_AGENTS: OnceLock<SharedAgentPool> = OnceLock::new();
static SHARED_PROXY_AGENTS: OnceLock<SharedProxyAgentPool> = OnceLock::new();

fn base_config_builder(t: Timeouts) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent(USER_AGENT)
        .no_delay(true)
        // WebDAV's `PROPFIND` and `MKCOL` are extension methods; without this
        // ureq-proto refuses them as "not valid for HTTP version HTTP/1.1".
        .allow_non_standard_methods(true)
        .max_idle_connections(16)
        .max_idle_connections_per_host(6)
        .max_idle_age(IDLE_CONNECTION_MAX_AGE)
        .timeout_resolve(Some(t.connect))
        .timeout_connect(Some(t.connect))
        .timeout_send_request(Some(t.response))
        .timeout_send_body(Some(t.response))
        .timeout_recv_response(Some(t.response))
        .timeout_recv_body(Some(t.body))
}

fn build_agent(t: Timeouts) -> ureq::Agent {
    let config = base_config_builder(t).proxy(None).build();
    let cache = global_dns_cache();
    let resolver = SmartResolver::new(Arc::clone(&cache));
    let tcp = ().chain(HappyEyeballsTcpConnector::new(cache));
    #[cfg(feature = "tls")]
    let connector = tcp.chain(ureq::unversioned::transport::RustlsConnector::default());
    #[cfg(not(feature = "tls"))]
    let connector = tcp;
    ureq::Agent::with_parts(config, connector, resolver)
}

fn build_proxy_agent(t: Timeouts, proxy_url: &str) -> Result<ureq::Agent, Error> {
    let proxy = ureq::Proxy::new(proxy_url.trim())
        .map_err(|e| Error::Connect(format!("invalid proxy URL: {e}")))?;
    let config = base_config_builder(t).proxy(Some(proxy)).build();
    Ok(ureq::Agent::new_with_config(config))
}

fn shared_agent(policy: &Policy, default_timeouts: Timeouts) -> ureq::Agent {
    let pool = SHARED_AGENTS.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = pool.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = guard.iter().position(|(p, _)| p == policy) {
        let entry = guard.remove(pos);
        let agent = entry.1.clone();
        guard.push(entry);
        return agent;
    }
    let agent = build_agent(default_timeouts);
    if guard.len() >= SHARED_CLIENT_POOL_CAPACITY {
        guard.remove(0);
    }
    guard.push((policy.clone(), agent.clone()));
    agent
}

fn shared_proxy_agent(
    policy: &Policy,
    default_timeouts: Timeouts,
    proxy_url: &str,
) -> Result<ureq::Agent, Error> {
    let pool = SHARED_PROXY_AGENTS.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = pool.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = guard
        .iter()
        .position(|((p, u), _)| p == policy && u == proxy_url)
    {
        let entry = guard.remove(pos);
        let agent = entry.1.clone();
        guard.push(entry);
        return Ok(agent);
    }
    let agent = build_proxy_agent(default_timeouts, proxy_url)?;
    if guard.len() >= SHARED_CLIENT_POOL_CAPACITY {
        guard.remove(0);
    }
    guard.push(((policy.clone(), proxy_url.to_string()), agent.clone()));
    Ok(agent)
}

pub struct Client {
    agent: ureq::Agent,
    policy: Policy,
    timeouts: Timeouts,
    /// Whether this client targets external services (Z-Library, OPDS, etc.)
    /// so it respects `ProxyScope::ExternalOnly` as well as `ProxyScope::All`.
    external: bool,
    /// Optional per-client proxy override (used by `test_proxy_connectivity` and tests).
    proxy_override: Option<ProxyConfig>,
    /// The scheme the last challenged origin asked for (Digest with its
    /// nonce count), so later requests authenticate without a 401 first.
    auth: Mutex<Option<(Url, AuthState)>>,
}

enum AuthState {
    Basic,
    Digest(auth::Challenge, u32),
}

/// What a download wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Downloaded {
    pub bytes: u64,
    pub url: Url,
    pub content_type: Option<String>,
    /// The file name the server suggests (`Content-Disposition`).
    pub filename: Option<String>,
}

impl Client {
    pub fn new(policy: Policy, t: Timeouts) -> Client {
        Client {
            agent: build_agent(t),
            policy,
            timeouts: t,
            external: false,
            proxy_override: None,
            auth: Mutex::new(None),
        }
    }

    /// Mark whether this client talks to external services (respects `ProxyScope::ExternalOnly`).
    pub fn with_external(mut self, external: bool) -> Self {
        self.external = external;
        self
    }

    /// Override the proxy configuration for this client only.
    pub fn with_proxy(mut self, proxy: ProxyConfig) -> Self {
        self.proxy_override = Some(proxy);
        self
    }

    /// Return a pooled [`Client`] for `(policy, t)`, creating one if needed.
    ///
    /// Repeated calls with identical policy and timeouts reuse the same
    /// [`Client`], and calls with identical policy but different timeouts
    /// share the same underlying `ureq::Agent` connection pool and TLS session
    /// cache while applying per-request timeouts on each call.
    pub fn shared(policy: Policy, t: Timeouts) -> Arc<Client> {
        Self::shared_with_external(policy, t, false)
    }

    /// Return a pooled [`Client`] marked as external (respects both
    /// `ProxyScope::ExternalOnly` and `ProxyScope::All`).
    pub fn shared_external(policy: Policy, t: Timeouts) -> Arc<Client> {
        Self::shared_with_external(policy, t, true)
    }

    fn shared_with_external(policy: Policy, t: Timeouts, external: bool) -> Arc<Client> {
        let pool = SHARED_CLIENTS.get_or_init(|| Mutex::new(Vec::new()));
        let mut guard = pool.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard
            .iter()
            .position(|((p, timeouts, ext), _)| *p == policy && *timeouts == t && *ext == external)
        {
            let entry = guard.remove(pos);
            let client = Arc::clone(&entry.1);
            guard.push(entry);
            return client;
        }
        let agent = shared_agent(&policy, t);
        let client = Arc::new(Client {
            agent,
            policy: policy.clone(),
            timeouts: t,
            external,
            proxy_override: None,
            auth: Mutex::new(None),
        });
        if guard.len() >= SHARED_CLIENT_POOL_CAPACITY {
            guard.remove(0);
        }
        guard.push(((policy, t, external), Arc::clone(&client)));
        client
    }

    fn agent_for(&self, url: &Url) -> Result<ureq::Agent, Error> {
        if is_lan_or_loopback_host(url.host()) {
            return Ok(self.agent.clone());
        }
        let cfg = match &self.proxy_override {
            Some(c) => c.clone(),
            None => global_proxy(),
        };
        if !cfg.enabled || cfg.url.trim().is_empty() {
            return Ok(self.agent.clone());
        }
        if cfg.scope == ProxyScope::ExternalOnly && !self.external {
            return Ok(self.agent.clone());
        }
        if self.proxy_override.is_some() {
            build_proxy_agent(self.timeouts, &cfg.url)
        } else {
            shared_proxy_agent(&self.policy, self.timeouts, &cfg.url)
        }
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// The timeout configuration this client was created with.
    pub fn timeouts(&self) -> Timeouts {
        self.timeouts
    }

    /// Send `req` and read the body, at most `limit` bytes. Any status
    /// comes back as a response except 401 with credentials refused, which
    /// is [`Error::Unauthorized`].
    pub fn send(&self, req: &Request, limit: u64) -> Result<Response, Error> {
        self.send_with_endpoint_policy(req, limit, |_| true)
    }

    /// Apply an additional endpoint restriction before sending each request.
    pub(crate) fn send_with_endpoint_policy(
        &self,
        req: &Request,
        limit: u64,
        allows_endpoint: fn(&Url) -> bool,
    ) -> Result<Response, Error> {
        let (mut resp, url) = self.exchange(req, allows_endpoint)?;
        let content_type = header(&resp, "content-type");
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|val| (name.as_str().to_string(), val.to_string()))
            })
            .collect();
        let status = resp.status().as_u16();
        let body = read_body(&mut resp, limit)?;
        Ok(Response {
            status,
            url,
            content_type,
            headers,
            body,
        })
    }

    /// Stream a fixed-length signed PUT without following redirects.
    pub(crate) fn put_file(&self, url: &Url, file: std::fs::File, size: u64) -> Result<(), Error> {
        if !self.policy.allows(url) {
            return Err(Error::NotAllowed(url.host_port()));
        }
        #[cfg(not(feature = "tls"))]
        if url.https() {
            return Err(Error::NoTls);
        }
        let agent = self.agent_for(url)?;
        let mut resp = agent
            .put(url.to_string())
            .header("content-length", size.to_string())
            .header("content-type", "application/octet-stream")
            .config()
            .timeout_resolve(Some(self.timeouts.connect))
            .timeout_connect(Some(self.timeouts.connect))
            .timeout_send_request(Some(self.timeouts.response))
            .timeout_send_body(Some(self.timeouts.response))
            .timeout_recv_response(Some(self.timeouts.response))
            .timeout_recv_body(Some(self.timeouts.body))
            .build()
            .send(ureq::SendBody::from_reader(&mut file.take(size)))
            .map_err(from_ureq)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(Error::Status(status, String::new()));
        }
        read_body(&mut resp, 8192)?;
        Ok(())
    }

    /// Stream a `GET` into `out`: at most `limit` bytes, checking `cancel`
    /// between reads and reporting `(bytes so far, total if known)`.
    pub fn download(
        &self,
        req: &Request,
        out: &mut dyn Write,
        limit: u64,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded, Error> {
        let (mut resp, url) = self.exchange(req, |_| true)?;
        let status = resp.status().as_u16();
        if status != 200 {
            let mut body = Vec::new();
            let _ = resp
                .body_mut()
                .with_config()
                .limit(4096)
                .reader()
                .read_to_end(&mut body);
            return Err(status_error(status, &body));
        }
        Self::download_response(resp, url, out, limit, cancel, progress)
    }

    /// Stream a response whose status has already been checked by the caller.
    pub(crate) fn download_response(
        mut resp: ureq::http::Response<ureq::Body>,
        url: Url,
        out: &mut dyn Write,
        limit: u64,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded, Error> {
        let total = resp.body().content_length();
        if total.is_some_and(|t| t > limit) {
            return Err(Error::TooLarge(limit));
        }
        let content_type = header(&resp, "content-type");
        let filename = header(&resp, "content-disposition").and_then(|d| disposition_name(&d));
        let mut reader = resp.body_mut().with_config().limit(limit).reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut bytes = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_from_body(e, limit)),
            };
            out.write_all(&buf[..n])?;
            bytes += n as u64;
            progress(bytes, total);
        }
        if total.is_some_and(|t| t != bytes) {
            return Err(Error::Other(format!(
                "the download stopped after {bytes} of {} bytes",
                total.unwrap_or(0)
            )));
        }
        Ok(Downloaded {
            bytes,
            url,
            content_type,
            filename,
        })
    }

    /// Send, following redirects and answering one auth challenge. The
    /// response's body is still unread.
    pub(crate) fn exchange(
        &self,
        req: &Request,
        allows_endpoint: fn(&Url) -> bool,
    ) -> Result<(ureq::http::Response<ureq::Body>, Url), Error> {
        let mut url = req.url.clone();
        let mut redirects = 0;
        let mut challenged = false;
        loop {
            if !allows_endpoint(&url) || !self.policy.allows(&url) {
                return Err(Error::NotAllowed(url.host_port()));
            }
            #[cfg(not(feature = "tls"))]
            if url.https() {
                return Err(Error::NoTls);
            }
            let creds = req
                .credentials
                .as_ref()
                .filter(|_| url.same_origin(&req.url));
            let authorization = creds.and_then(|c| self.authorization(c, req.method, &url));
            let resp = self.once(req, &url, authorization.as_deref())?;
            let status = resp.status().as_u16();
            if status == 401 {
                // Answer one challenge per exchange: the first one, or a
                // fresh nonce after a cached one went stale.
                if let (Some(_), false) = (creds, challenged) {
                    let values: Vec<String> = resp
                        .headers()
                        .get_all("www-authenticate")
                        .iter()
                        .filter_map(|v| v.to_str().ok().map(String::from))
                        .collect();
                    if let Some(scheme) = auth::parse_challenges(values.iter().map(String::as_str))
                    {
                        let state = match scheme {
                            Scheme::Digest(ch) => AuthState::Digest(ch, 0),
                            Scheme::Basic => AuthState::Basic,
                        };
                        *self.auth.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some((url.clone(), state));
                        challenged = true;
                        continue;
                    }
                }
                if creds.is_some() {
                    return Err(Error::Unauthorized);
                }
                return Ok((resp, url));
            }
            if matches!(status, 301 | 302 | 303 | 307 | 308) && req.method == Method::Get {
                let Some(location) = header(&resp, "location") else {
                    return Ok((resp, url));
                };
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err(Error::TooManyRedirects);
                }
                url = url.join(&location)?;
                continue;
            }
            return Ok((resp, url));
        }
    }

    /// The `Authorization` header for `url`, once its origin has asked
    /// for a scheme. Nothing goes out before the first 401: a password is
    /// never sent in the clear to a server that would have asked for
    /// Digest.
    fn authorization(&self, c: &Credentials, method: Method, url: &Url) -> Option<String> {
        let mut st = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        match st.as_mut() {
            Some((origin, AuthState::Digest(ch, nc))) if origin.same_origin(url) => {
                *nc += 1;
                Some(auth::digest(
                    c,
                    ch,
                    method.as_str(),
                    url.target(),
                    *nc,
                    &auth::random_hex(),
                ))
            }
            Some((origin, AuthState::Basic)) if origin.same_origin(url) => Some(auth::basic(c)),
            _ => None,
        }
    }

    fn once(
        &self,
        req: &Request,
        url: &Url,
        authorization: Option<&str>,
    ) -> Result<ureq::http::Response<ureq::Body>, Error> {
        let mut b = ureq::http::Request::builder()
            .method(req.method.as_str())
            .uri(url.to_string());
        // An explicit `Authorization` (or cookie, or API key) belongs to the
        // origin the caller addressed. After a redirect to another origin it
        // would hand the credential to a server that never asked for it, so
        // those headers are dropped for that hop. `credentials` is filtered
        // the same way in `exchange`.
        let same_origin = url.same_origin(&req.url);
        for (k, v) in &req.headers {
            if !same_origin && is_secret_header(k) {
                continue;
            }
            b = b.header(k.as_str(), v.as_str());
        }
        if let Some(a) = authorization {
            b = b.header("authorization", a);
        }
        let agent = self.agent_for(url)?;
        let t = self.timeouts;
        let result = match &req.body {
            Some(body) => {
                let r = b
                    .body(body.clone())
                    .map_err(|e| Error::Other(e.to_string()))?;
                r.with_agent(&agent)
                    .configure()
                    .timeout_resolve(Some(t.connect))
                    .timeout_connect(Some(t.connect))
                    .timeout_send_request(Some(t.response))
                    .timeout_send_body(Some(t.response))
                    .timeout_recv_response(Some(t.response))
                    .timeout_recv_body(Some(t.body))
                    .run()
            }
            None => {
                let r = b.body(()).map_err(|e| Error::Other(e.to_string()))?;
                r.with_agent(&agent)
                    .configure()
                    .timeout_resolve(Some(t.connect))
                    .timeout_connect(Some(t.connect))
                    .timeout_send_request(Some(t.response))
                    .timeout_send_body(Some(t.response))
                    .timeout_recv_response(Some(t.response))
                    .timeout_recv_body(Some(t.body))
                    .run()
            }
        };
        result.map_err(from_ureq)
    }
}

pub(crate) fn header(resp: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
}

/// Read the complete response body within the caller's size limit.
pub(crate) fn read_body(
    resp: &mut ureq::http::Response<ureq::Body>,
    limit: u64,
) -> Result<Vec<u8>, Error> {
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(from_ureq)
}

fn io_from_body(e: std::io::Error, limit: u64) -> Error {
    // ureq wraps its own errors in the reader's io::Error.
    match e.into_inner() {
        Some(inner) => match inner.downcast::<ureq::Error>() {
            Ok(u) => match *u {
                ureq::Error::BodyExceedsLimit(_) => Error::TooLarge(limit),
                u => from_ureq(u),
            },
            Err(other) => Error::Other(other.to_string()),
        },
        None => Error::Other("read failed".into()),
    }
}

/// An error for an unexpected status, with the start of a text body.
pub fn status_error(status: u16, body: &[u8]) -> Error {
    if status == 401 {
        return Error::Unauthorized;
    }
    let text: String = String::from_utf8_lossy(body)
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    Error::Status(status, text.trim().to_string())
}

/// `filename="..."` or `filename*=UTF-8''...` of a `Content-Disposition`.
fn disposition_name(d: &str) -> Option<String> {
    let mut plain = None;
    for part in d.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        match k.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let v = v.trim();
                let enc = v.split("''").nth(1)?;
                return Some(percent_decode(enc));
            }
            "filename" => plain = Some(v.trim().trim_matches('"').to_string()),
            _ => {}
        }
    }
    plain
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{Reply, Server};

    fn client(policy: Policy) -> Client {
        Client::new(policy, Timeouts::quick(Duration::from_secs(5)))
    }

    #[test]
    fn follows_redirects_only_to_allowed_hosts() {
        let s = Server::start(|r| match r.path.as_str() {
            "/a" => Reply::redirect("/b"),
            "/b" => Reply::text(200, "here"),
            "/away" => Reply::redirect("http://elsewhere.invalid:9/x"),
            "/loop" => Reply::redirect("/loop"),
            _ => Reply::text(404, "no"),
        });
        let c = client(Policy::open());
        let r = c.send(&Request::get(s.url("/a")), 1000).unwrap();
        assert_eq!((r.status, r.text().as_str()), (200, "here"));
        assert_eq!(r.url.path(), "/b");
        assert!(matches!(
            c.send(&Request::get(s.url("/loop")), 1000),
            Err(Error::TooManyRedirects)
        ));
        // Scoped: the test server is allowed, the redirect target is not.
        let scoped = Policy {
            scoped: true,
            allowed: crate::policy::parse_allow(&s.url("/").host_port()),
        };
        let c = client(scoped);
        let e = c.send(&Request::get(s.url("/away")), 1000).unwrap_err();
        assert_eq!(
            e.to_string(),
            "elsewhere.invalid:9 is not in the allowed hosts"
        );
        let e = c
            .send(
                &Request::get(Url::parse("http://other.invalid/").unwrap()),
                10,
            )
            .unwrap_err();
        assert!(matches!(e, Error::NotAllowed(ref h) if h == "other.invalid:80"));
        assert_eq!(s.hits("/away"), 1);
    }

    #[test]
    fn debug_hides_url_queries_and_credentials() {
        let req = Request::get(
            Url::parse("https://storage.example.org/a.epub?X-Amz-Signature=s3cret").unwrap(),
        )
        .header("Authorization", "Bearer t0ken")
        .credentials(Some(Credentials {
            username: "anna".into(),
            password: "pw".into(),
        }));
        let shown = format!("{req:?}");
        assert!(shown.contains("/a.epub"), "{shown}");
        assert!(!shown.contains("s3cret"), "{shown}");
        assert!(!shown.contains("t0ken"), "{shown}");
        assert!(!shown.contains("pw"), "{shown}");
    }

    #[test]
    fn limits_the_body() {
        let s = Server::start(|_| Reply::text(200, &"x".repeat(5000)));
        let c = client(Policy::open());
        assert!(matches!(
            c.send(&Request::get(s.url("/")), 100),
            Err(Error::TooLarge(_))
        ));
        let mut out = Vec::new();
        let e = c
            .download(
                &Request::get(s.url("/")),
                &mut out,
                1000,
                &AtomicBool::new(false),
                &mut |_, _| {},
            )
            .unwrap_err();
        assert!(matches!(e, Error::TooLarge(1000)), "{e}");
    }

    #[test]
    fn answers_digest_like_calibre() {
        let s = Server::digest_protected("calibre", "anna", "lalka 1890");
        let good = Credentials {
            username: "anna".into(),
            password: "lalka 1890".into(),
        };
        let c = client(Policy::open());
        let r = c
            .send(
                &Request::get(s.url("/opds")).credentials(Some(good.clone())),
                1000,
            )
            .unwrap();
        assert_eq!((r.status, r.text().as_str()), (200, "ok /opds"));
        // The next request reuses the challenge: no second 401.
        let r = c
            .send(
                &Request::get(s.url("/opds/2")).credentials(Some(good)),
                1000,
            )
            .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(s.hits("401"), 1);
        let bad = Credentials {
            username: "anna".into(),
            password: "wrong".into(),
        };
        let c = client(Policy::open());
        assert!(matches!(
            c.send(&Request::get(s.url("/opds")).credentials(Some(bad)), 1000),
            Err(Error::Unauthorized)
        ));
    }

    #[test]
    fn sends_basic_and_never_to_another_origin() {
        let other =
            Server::start(|r| Reply::text(200, r.header("authorization").unwrap_or("none")));
        let target = other.url("/file");
        let s = Server::start(move |r| match r.header("authorization") {
            Some("Basic YW5uYTpwdw==") => {
                if r.path == "/hop" {
                    Reply::redirect(&target.to_string())
                } else {
                    Reply::text(200, "basic ok")
                }
            }
            _ => Reply::basic_challenge("cw"),
        });
        let creds = Credentials {
            username: "anna".into(),
            password: "pw".into(),
        };
        let c = client(Policy::open());
        let r = c
            .send(
                &Request::get(s.url("/")).credentials(Some(creds.clone())),
                100,
            )
            .unwrap();
        assert_eq!(r.text(), "basic ok");
        let r = c
            .send(&Request::get(s.url("/hop")).credentials(Some(creds)), 100)
            .unwrap();
        assert_eq!(r.text(), "none", "credentials leaked to another origin");
        // Without credentials a 401 is just a response.
        let r = c.send(&Request::get(s.url("/")), 100).unwrap();
        assert_eq!(r.status, 401);
    }

    #[test]
    fn downloads_with_progress_and_cancel() {
        let s = Server::start(|_| {
            Reply::text(200, &"y".repeat(200_000)).with_header(
                "content-disposition",
                "attachment; filename*=UTF-8''Lalka%20-%20Prus.epub",
            )
        });
        let c = client(Policy::open());
        let mut out = Vec::new();
        let mut seen = 0;
        let d = c
            .download(
                &Request::get(s.url("/get/epub/1")),
                &mut out,
                1 << 20,
                &AtomicBool::new(false),
                &mut |n, total| {
                    seen = n;
                    assert_eq!(total, Some(200_000));
                },
            )
            .unwrap();
        assert_eq!((d.bytes, seen, out.len()), (200_000, 200_000, 200_000));
        assert_eq!(d.filename.as_deref(), Some("Lalka - Prus.epub"));
        let e = c
            .download(
                &Request::get(s.url("/")),
                &mut Vec::new(),
                1 << 20,
                &AtomicBool::new(true),
                &mut |_, _| {},
            )
            .unwrap_err();
        assert!(matches!(e, Error::Cancelled));
    }

    #[test]
    fn webdav_methods_reach_the_server() {
        let s = Server::start(|r| match r.method.as_str() {
            "HEAD" => Reply::text(200, ""),
            _ => Reply::text(200, &format!("{} {}", r.method, r.body.len())),
        });
        let c = client(Policy::open());
        let r = c
            .send(
                &Request::propfind(s.url("/dav/"), b"<propfind/>".to_vec()).header("Depth", "1"),
                1000,
            )
            .unwrap();
        assert_eq!((r.status, r.text().as_str()), (200, "PROPFIND 11"));
        let r = c
            .send(&Request::mkcol(s.url("/dav/.moyue/")), 1000)
            .unwrap();
        assert_eq!(r.text(), "MKCOL 0");
        let r = c
            .send(&Request::head(s.url("/dav/book.epub")), 1000)
            .unwrap();
        assert_eq!(r.text(), "");
        let r = c
            .send(&Request::delete(s.url("/dav/book.epub")), 1000)
            .unwrap();
        assert_eq!(r.text(), "DELETE 0");
        assert!(Method::Get.is_idempotent_read());
        assert!(Method::Head.is_idempotent_read());
        assert!(Method::Propfind.is_idempotent_read());
        assert!(!Method::Put.is_idempotent_read());
        assert!(!Method::Mkcol.is_idempotent_read());
        assert!(!Method::Delete.is_idempotent_read());
        assert!(!Method::Post.is_idempotent_read());
    }

    #[test]
    fn explicit_authorization_is_dropped_on_a_cross_origin_redirect() {
        // The second origin reports any Authorization header it sees.
        let other =
            Server::start(|r| Reply::text(200, r.header("authorization").unwrap_or("none")));
        let target = other.url("/file");
        let first = Server::start(move |r| match r.path.as_str() {
            "/hop" => Reply::redirect(&target.to_string()),
            _ => Reply::text(200, r.header("authorization").unwrap_or("none")),
        });
        let c = client(Policy::open());
        let req =
            || Request::get(first.url("/book.epub")).header("Authorization", "Basic c2VjcmV0OnB3");
        let r = c.send(&req(), 1000).unwrap();
        assert_eq!(r.text(), "Basic c2VjcmV0OnB3");
        let r = c
            .send(
                &Request::get(first.url("/hop")).header("Authorization", "Basic c2VjcmV0OnB3"),
                1000,
            )
            .unwrap();
        assert_eq!(r.text(), "none", "Authorization leaked to another origin");
    }

    #[test]
    fn refused_connections_and_https_without_tls() {
        let c = client(Policy::open());
        // A port nothing listens on (bound, then closed).
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        assert!(matches!(
            c.send(&Request::get(url), 10),
            Err(Error::Connect(_))
        ));
        #[cfg(not(feature = "tls"))]
        assert!(matches!(
            c.send(
                &Request::get(Url::parse("https://127.0.0.1:1/").unwrap()),
                10
            ),
            Err(Error::NoTls)
        ));
        assert_eq!(
            disposition_name(r#"attachment; filename="Pan Tadeusz.mobi""#).as_deref(),
            Some("Pan Tadeusz.mobi")
        );
    }

    #[test]
    fn shared_client_reuses_same_instance_for_matching_key() {
        let p = Policy {
            scoped: true,
            allowed: crate::policy::parse_allow("pool-test.example:443"),
        };
        let t = Timeouts {
            connect: Duration::from_secs(7),
            response: Duration::from_secs(21),
            body: Duration::from_secs(29),
        };
        let c1 = Client::shared(p.clone(), t);
        let c2 = Client::shared(p.clone(), t);
        assert!(Arc::ptr_eq(&c1, &c2));

        let other_t = Timeouts::quick(Duration::from_secs(3));
        let c3 = Client::shared(p, other_t);
        assert!(!Arc::ptr_eq(&c1, &c3));
        assert_eq!(c3.timeouts(), other_t);
    }

    #[test]
    fn from_ureq_distinguishes_pre_send_and_post_send_timeouts() {
        let resolve = from_ureq(ureq::Error::Timeout(ureq::Timeout::Resolve));
        assert!(matches!(resolve, Error::Connect(_)));
        assert!(resolve.is_pre_send_retryable());
        assert!(resolve.is_idempotent_retryable());

        let connect = from_ureq(ureq::Error::Timeout(ureq::Timeout::Connect));
        assert!(matches!(connect, Error::Connect(_)));
        assert!(connect.is_pre_send_retryable());
        assert!(connect.is_idempotent_retryable());

        let recv = from_ureq(ureq::Error::Timeout(ureq::Timeout::RecvResponse));
        assert!(matches!(recv, Error::Timeout));
        assert!(!recv.is_pre_send_retryable());
        assert!(recv.is_idempotent_retryable());

        let tls_transient = Error::Tls {
            clock: false,
            detail: "handshake".into(),
        };
        assert!(tls_transient.is_pre_send_retryable());
        assert!(tls_transient.is_idempotent_retryable());

        for non_retryable in [
            Error::NotAllowed("example.com:443".into()),
            Error::NoTls,
            Error::Tls {
                clock: true,
                detail: "certificate expired".into(),
            },
            Error::TooLarge(1024),
            Error::Status(500, "err".into()),
            Error::Unauthorized,
            Error::Cancelled,
        ] {
            assert!(!non_retryable.is_pre_send_retryable(), "{non_retryable:?}");
            assert!(
                !non_retryable.is_idempotent_retryable(),
                "{non_retryable:?}"
            );
        }
    }

    #[test]
    fn proxy_config_validation_covers_valid_and_invalid_urls() {
        // Disabled config always passes validation even with empty URL.
        assert!(ProxyConfig::default().validate().is_ok());

        for valid in [
            "http://127.0.0.1:7890",
            "https://proxy.example.com:8443",
            "socks5://127.0.0.1:1080",
            "socks5h://user:pass@127.0.0.1:1080",
            "http://alice:secret@proxy.example.org:8080",
            "socks5://[::1]:1080",
        ] {
            let cfg = ProxyConfig {
                enabled: true,
                url: valid.to_string(),
                scope: ProxyScope::ExternalOnly,
            };
            assert!(cfg.validate().is_ok(), "expected valid: {valid}");
        }

        for invalid in [
            "",
            "   ",
            "127.0.0.1:7890",
            "ftp://127.0.0.1:21",
            "socks4://127.0.0.1:1080",
            "http://",
            "http://:8080",
            "http://127.0.0.1:",
            "http://127.0.0.1:0",
            "http://127.0.0.1:notaport",
        ] {
            let cfg = ProxyConfig {
                enabled: true,
                url: invalid.to_string(),
                scope: ProxyScope::All,
            };
            assert!(cfg.validate().is_err(), "expected invalid: {invalid}");
        }
    }

    #[test]
    fn lan_and_loopback_hosts_bypass_proxy() {
        for bypass in [
            "localhost",
            "LOCALHOST",
            "printer.local",
            "127.0.0.1",
            "127.0.0.2",
            "::1",
            "[::1]",
            "10.0.0.1",
            "192.168.1.1",
            "172.16.0.5",
            "172.31.255.254",
        ] {
            assert!(
                is_lan_or_loopback_host(bypass),
                "expected LAN/loopback bypass for {bypass}"
            );
        }

        for external in [
            "example.com",
            "1.1.1.1",
            "8.8.8.8",
            "172.32.0.1",
            "11.0.0.1",
        ] {
            assert!(
                !is_lan_or_loopback_host(external),
                "expected external host for {external}"
            );
        }

        // Live test: even with ProxyScope::All pointing at an unreachable proxy,
        // a loopback target succeeds directly.
        let srv = Server::start(|_| Reply::text(200, "direct-ok"));
        let client = Client::new(Policy::open(), Timeouts::quick(Duration::from_secs(3)))
            .with_external(true)
            .with_proxy(ProxyConfig {
                enabled: true,
                url: "http://127.0.0.1:1".into(),
                scope: ProxyScope::All,
            });
        let resp = client.send(&Request::get(srv.url("/ok")), 1024).unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.text(), "direct-ok");
    }

    #[test]
    fn http_proxy_routes_external_request_and_connectivity_probe() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let saw_request_line = Arc::new(Mutex::new(String::new()));
        let saw_clone = Arc::clone(&saw_request_line);

        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first_line = String::new();
                reader.read_line(&mut first_line).unwrap();
                *saw_clone.lock().unwrap() = first_line.trim().to_string();
                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).unwrap();
                    if n == 0 || line == "\r\n" {
                        break;
                    }
                }
                if first_line.starts_with("CONNECT ") {
                    stream
                        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        .unwrap();
                    // Read the tunneled HTTP request.
                    let mut inner_line = String::new();
                    reader.read_line(&mut inner_line).unwrap();
                    loop {
                        let mut line = String::new();
                        let n = reader.read_line(&mut line).unwrap();
                        if n == 0 || line == "\r\n" {
                            break;
                        }
                    }
                }
                let resp =
                    "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nproxied-ok";
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let cfg = ProxyConfig {
            enabled: true,
            url: format!("http://{proxy_addr}"),
            scope: ProxyScope::ExternalOnly,
        };
        let client = Client::new(Policy::open(), Timeouts::quick(Duration::from_secs(5)))
            .with_external(true)
            .with_proxy(cfg.clone());
        let target = Url::parse("http://example.test/proxied").unwrap();
        let resp = client.send(&Request::get(target), 1024).unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.text(), "proxied-ok");
        {
            let line = saw_request_line.lock().unwrap();
            assert!(
                line.starts_with("GET http://example.test/proxied ")
                    || line.starts_with("CONNECT example.test:80 "),
                "unexpected proxy request line: {line}"
            );
        }

        // test_proxy_connectivity against the same mock HTTP proxy.
        let ms = test_proxy_connectivity(&cfg, Some("http://example.test/health")).unwrap();
        assert!(ms >= 1);

        handle.join().unwrap();

        // Unreachable proxy must fail connectivity check.
        let bad_cfg = ProxyConfig {
            enabled: true,
            url: "http://127.0.0.1:1".into(),
            scope: ProxyScope::All,
        };
        assert!(test_proxy_connectivity(&bad_cfg, Some("http://example.test/health")).is_err());
    }

    #[test]
    fn socks5_proxy_routes_external_request_to_target() {
        use std::net::{TcpListener, TcpStream};

        let target_srv = Server::start(|req| {
            assert_eq!(req.path, "/socks-ok");
            Reply::text(200, "via-socks5")
        });
        let target_addr = target_srv.url("/").host_port();

        let socks_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socks_addr = socks_listener.local_addr().unwrap();

        let handle = std::thread::spawn(move || {
            let (mut client_stream, _) = socks_listener.accept().unwrap();
            // 1. Greeting: VER(5), NMETHODS(>=1), METHODS...
            let mut hdr = [0u8; 2];
            client_stream.read_exact(&mut hdr).unwrap();
            assert_eq!(hdr[0], 0x05);
            let mut methods = vec![0u8; hdr[1] as usize];
            client_stream.read_exact(&mut methods).unwrap();
            assert!(methods.contains(&0x00));
            // Reply: VER(5), NO AUTH(0)
            client_stream.write_all(&[0x05, 0x00]).unwrap();

            // 2. CONNECT request: VER(5), CMD(1), RSV(0), ATYP
            let mut req_hdr = [0u8; 4];
            client_stream.read_exact(&mut req_hdr).unwrap();
            assert_eq!(req_hdr[0], 0x05);
            assert_eq!(req_hdr[1], 0x01);
            match req_hdr[3] {
                0x01 => {
                    let mut addr = [0u8; 4];
                    client_stream.read_exact(&mut addr).unwrap();
                }
                0x03 => {
                    let mut len = [0u8; 1];
                    client_stream.read_exact(&mut len).unwrap();
                    let mut domain = vec![0u8; len[0] as usize];
                    client_stream.read_exact(&mut domain).unwrap();
                }
                0x04 => {
                    let mut addr = [0u8; 16];
                    client_stream.read_exact(&mut addr).unwrap();
                }
                other => panic!("unexpected SOCKS5 ATYP {other}"),
            }
            let mut port = [0u8; 2];
            client_stream.read_exact(&mut port).unwrap();

            // Connect to the loopback HTTP target server.
            let mut upstream = TcpStream::connect(&target_addr).unwrap();
            // Reply: succeeded, bound 127.0.0.1:0
            client_stream
                .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                .unwrap();

            // Relay bidirectionally.
            let mut c_read = client_stream.try_clone().unwrap();
            let mut u_write = upstream.try_clone().unwrap();
            let t1 = std::thread::spawn(move || {
                let _ = std::io::copy(&mut c_read, &mut u_write);
                let _ = u_write.shutdown(std::net::Shutdown::Write);
            });
            let _ = std::io::copy(&mut upstream, &mut client_stream);
            let _ = client_stream.shutdown(std::net::Shutdown::Write);
            let _ = t1.join();
        });

        let cfg = ProxyConfig {
            enabled: true,
            url: format!("socks5h://{socks_addr}"),
            scope: ProxyScope::ExternalOnly,
        };
        let client = Client::new(Policy::open(), Timeouts::quick(Duration::from_secs(5)))
            .with_external(true)
            .with_proxy(cfg);
        let url = Url::parse("http://example.test/socks-ok").unwrap();
        let resp = client.send(&Request::get(url), 1024).unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.text(), "via-socks5");

        handle.join().unwrap();
    }
}
