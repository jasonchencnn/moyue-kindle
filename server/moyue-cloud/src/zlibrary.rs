//! Read-only list of Z-Library entry points with a cached TCP reachability probe.
//!
//! The service never proxies logins or downloads: it only publishes entry
//! metadata and the client connects to the entries directly.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::future::join_all;
use serde::Serialize;
use tokio::{net::TcpStream, sync::Mutex, time::timeout};
use url::{Host, Url};

use crate::App;

/// Fallback entries `(display name, url)` used when no entries are configured.
pub const DEFAULT_ENTRIES: [(&str, &str); 4] = [
    ("Z-Library", "https://z-library.sk"),
    ("Z-Lib GD", "https://z-lib.gd"),
    ("Z-Lib FM", "https://z-lib.fm"),
    ("Singlelogin", "https://singlelogin.re"),
];

/// Maximum number of distinct entries accepted from configuration.
pub const MAX_ENTRIES: usize = 16;

/// Configuration of the Z-Library entry list.
#[derive(Clone, Debug)]
pub struct ZLibraryConfig {
    /// Entries as `url` or `name=url`. `None` uses [`DEFAULT_ENTRIES`].
    pub entries: Option<Vec<String>>,
    /// How long a probe snapshot (and the HTTP response) stays fresh.
    pub ttl: Duration,
    /// Whether to probe entries with TCP connects. When off, all are `unknown`.
    pub probe: bool,
    /// Per-entry TCP connect timeout.
    pub probe_timeout: Duration,
}

impl Default for ZLibraryConfig {
    fn default() -> Self {
        Self {
            entries: None,
            ttl: Duration::from_secs(300),
            probe: true,
            probe_timeout: Duration::from_secs(3),
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    id: String,
    name: String,
    url: String,
    host: String,
    port: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Online,
    Offline,
    Unknown,
}

#[derive(Clone, Debug)]
struct Probe {
    status: Status,
    latency_ms: Option<u64>,
    checked_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug)]
struct Snapshot {
    updated_at: DateTime<Utc>,
    /// Probe results in the same order as the configured entries.
    probes: Vec<Probe>,
}

#[derive(Serialize)]
struct EntryView {
    id: String,
    name: String,
    url: String,
    status: Status,
    latency_ms: Option<u64>,
    checked_at: Option<String>,
}

#[derive(Serialize)]
struct Listing {
    updated_at: String,
    ttl_seconds: u64,
    source: &'static str,
    entries: Vec<EntryView>,
}

/// Validated entry catalog with its probe cache.
pub(crate) struct ZLibrary {
    entries: Vec<Entry>,
    source: &'static str,
    ttl: Duration,
    probe: bool,
    probe_timeout: Duration,
    cache: Mutex<Option<(Instant, Snapshot)>>,
}

fn rfc3339(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn slug(host: &str) -> String {
    let mut out = String::new();
    for c in host.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// Parse `url` or `name=url` into an entry whose URL is a bare origin.
fn parse_entry(raw: &str) -> Result<Entry, String> {
    let raw = raw.trim();
    let (name, url) = match raw.split_once('=') {
        Some((name, url)) if !name.contains("://") && !name.contains('/') => {
            let name = name.trim();
            if name.is_empty() {
                return Err(format!("zlibrary entry has an empty name: {raw}"));
            }
            (Some(name.to_string()), url.trim())
        }
        _ => (None, raw),
    };
    let parsed = Url::parse(url).map_err(|e| format!("invalid zlibrary entry {url:?}: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!("zlibrary entry must be http or https: {url}"));
    }
    let host = match parsed.host() {
        Some(Host::Domain(domain)) => domain.to_string(),
        Some(Host::Ipv4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) => ip.to_string(),
        None => return Err(format!("zlibrary entry has no host: {url}")),
    };
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| format!("zlibrary entry has no port: {url}"))?;
    let mut id = slug(&host);
    if let Some(explicit) = parsed.port() {
        id = format!("{id}-{explicit}");
    }
    let display_host = match parsed.port() {
        Some(explicit) => format!("{host}:{explicit}"),
        None => host.clone(),
    };
    Ok(Entry {
        id,
        name: name.unwrap_or(display_host),
        url: parsed.origin().ascii_serialization(),
        host,
        port,
    })
}

impl ZLibrary {
    /// Validate the configuration and build the catalog.
    pub(crate) fn new(config: ZLibraryConfig) -> Result<Self, String> {
        if config.ttl.is_zero() {
            return Err("zlibrary ttl must be positive".into());
        }
        if config.probe_timeout.is_zero() {
            return Err("zlibrary probe timeout must be positive".into());
        }
        let (source, raw): (&'static str, Vec<String>) = match config.entries {
            Some(list) => ("config", list),
            None => (
                "default",
                DEFAULT_ENTRIES
                    .iter()
                    .map(|(name, url)| format!("{name}={url}"))
                    .collect(),
            ),
        };
        let mut entries: Vec<Entry> = Vec::new();
        let mut origins = HashSet::new();
        for item in &raw {
            let mut entry = parse_entry(item)?;
            if !origins.insert(entry.url.clone()) {
                continue;
            }
            // http and https origins of one host would otherwise share an id.
            let base = entry.id.clone();
            let mut n = 1;
            while entries.iter().any(|e| e.id == entry.id) {
                n += 1;
                entry.id = format!("{base}-{n}");
            }
            entries.push(entry);
        }
        if entries.is_empty() {
            return Err("zlibrary entries must not be empty".into());
        }
        if entries.len() > MAX_ENTRIES {
            return Err(format!(
                "at most {MAX_ENTRIES} zlibrary entries are allowed"
            ));
        }
        Ok(Self {
            entries,
            source,
            ttl: config.ttl,
            probe: config.probe,
            probe_timeout: config.probe_timeout,
            cache: Mutex::new(None),
        })
    }

    async fn probe_one(entry: &Entry, limit: Duration) -> Probe {
        let started = Instant::now();
        let connected = matches!(
            timeout(limit, TcpStream::connect((entry.host.as_str(), entry.port))).await,
            Ok(Ok(_))
        );
        let latency = started.elapsed().as_millis() as u64;
        Probe {
            status: if connected {
                Status::Online
            } else {
                Status::Offline
            },
            latency_ms: connected.then_some(latency),
            checked_at: Some(Utc::now()),
        }
    }

    async fn refresh(&self) -> Snapshot {
        let probes = if self.probe {
            join_all(
                self.entries
                    .iter()
                    .map(|entry| Self::probe_one(entry, self.probe_timeout)),
            )
            .await
        } else {
            self.entries
                .iter()
                .map(|_| Probe {
                    status: Status::Unknown,
                    latency_ms: None,
                    checked_at: None,
                })
                .collect()
        };
        Snapshot {
            updated_at: Utc::now(),
            probes,
        }
    }

    /// Return the fresh cached snapshot, probing under the lock when expired.
    async fn snapshot(&self) -> Snapshot {
        if !self.probe {
            return self.refresh().await;
        }
        let mut cache = self.cache.lock().await;
        if let Some((at, snapshot)) = cache.as_ref() {
            if at.elapsed() < self.ttl {
                return snapshot.clone();
            }
        }
        let snapshot = self.refresh().await;
        *cache = Some((Instant::now(), snapshot.clone()));
        snapshot
    }

    async fn listing(&self) -> Listing {
        let snapshot = self.snapshot().await;
        let mut entries: Vec<EntryView> = self
            .entries
            .iter()
            .zip(snapshot.probes)
            .map(|(entry, probe)| EntryView {
                id: entry.id.clone(),
                name: entry.name.clone(),
                url: entry.url.clone(),
                status: probe.status,
                latency_ms: probe.latency_ms,
                checked_at: probe.checked_at.map(rfc3339),
            })
            .collect();
        let rank = |view: &EntryView| match view.status {
            Status::Online => 0,
            Status::Unknown => 1,
            Status::Offline => 2,
        };
        // Stable sort keeps configuration order within the same rank/latency.
        entries.sort_by_key(|view| (rank(view), view.latency_ms.unwrap_or(0)));
        Listing {
            updated_at: rfc3339(snapshot.updated_at),
            ttl_seconds: self.ttl.as_secs(),
            source: self.source,
            entries,
        }
    }
}

/// `GET /api/zlibrary/entries`
pub(crate) async fn entries(State(app): State<App>) -> Response {
    let listing = app.zlibrary.listing().await;
    let cache_control = format!("public, max-age={}", listing.ttl_seconds);
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, cache_control)],
        Json(listing),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn config(entries: &[&str]) -> ZLibraryConfig {
        ZLibraryConfig {
            entries: Some(entries.iter().map(|s| s.to_string()).collect()),
            ..ZLibraryConfig::default()
        }
    }

    fn build(entries: &[&str]) -> Result<ZLibrary, String> {
        ZLibrary::new(config(entries))
    }

    async fn closed_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    }

    #[tokio::test]
    async fn defaults_keep_order_and_fields() {
        let z = ZLibrary::new(ZLibraryConfig {
            probe: false,
            ..ZLibraryConfig::default()
        })
        .unwrap();
        let listing = z.listing().await;
        assert_eq!(listing.source, "default");
        assert_eq!(listing.ttl_seconds, 300);
        let urls: Vec<_> = listing.entries.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://z-library.sk",
                "https://z-lib.gd",
                "https://z-lib.fm",
                "https://singlelogin.re"
            ]
        );
        let ids: Vec<_> = listing.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            ["z-library-sk", "z-lib-gd", "z-lib-fm", "singlelogin-re"]
        );
        assert_eq!(listing.entries[0].name, "Z-Library");
    }

    #[test]
    fn config_names_dedupe_and_origin_normalization() {
        let z = build(&[
            "Main=https://Example.COM/some/path?q=1#frag",
            "https://example.com:443/other",
            "http://example.com",
            "http://h.test:8080/x?a=b=c",
        ])
        .unwrap();
        let view: Vec<_> = z
            .entries
            .iter()
            .map(|e| (e.id.as_str(), e.name.as_str(), e.url.as_str()))
            .collect();
        assert_eq!(
            view,
            [
                ("example-com", "Main", "https://example.com"),
                ("example-com-2", "example.com", "http://example.com"),
                ("h-test-8080", "h.test:8080", "http://h.test:8080"),
            ]
        );
        assert_eq!(z.source, "config");
    }

    #[test]
    fn invalid_config_is_rejected() {
        for bad in [
            "not a url",
            "ftp://example.com",
            "https://",
            "=https://example.com",
            "mailto:a@b.c",
        ] {
            assert!(build(&[bad]).is_err(), "{bad} should be rejected");
        }
        assert!(build(&[]).is_err());
        let many: Vec<String> = (0..17).map(|i| format!("https://h{i}.test")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(build(&refs).is_err());
        assert!(build(&refs[..16]).is_ok());
        assert!(ZLibrary::new(ZLibraryConfig {
            ttl: Duration::ZERO,
            ..ZLibraryConfig::default()
        })
        .is_err());
    }

    #[tokio::test]
    async fn probe_disabled_is_all_unknown() {
        let z = ZLibrary::new(ZLibraryConfig {
            probe: false,
            ..config(&["http://127.0.0.1:1", "https://b.test"])
        })
        .unwrap();
        let listing = z.listing().await;
        assert!(listing.entries.iter().all(|e| e.status == Status::Unknown
            && e.latency_ms.is_none()
            && e.checked_at.is_none()));
        assert_eq!(listing.entries[0].url, "http://127.0.0.1:1");
    }

    #[tokio::test]
    async fn probe_orders_online_before_unknown_before_offline() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let online = listener.local_addr().unwrap().port();
        let offline = closed_port().await;
        let z = build(&[
            &format!("Dead=http://127.0.0.1:{offline}"),
            &format!("Live=http://127.0.0.1:{online}"),
        ])
        .unwrap();
        let listing = z.listing().await;
        let view: Vec<_> = listing
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.status))
            .collect();
        assert_eq!(view, [("Live", Status::Online), ("Dead", Status::Offline)]);
        assert!(listing.entries[0].latency_ms.is_some());
        assert!(listing.entries[1].latency_ms.is_none());
        assert!(listing.entries.iter().all(|e| e.checked_at.is_some()));
    }

    #[tokio::test]
    async fn snapshot_is_cached_within_ttl() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let z = build(&[&format!("http://127.0.0.1:{port}")]).unwrap();
        let first = z.listing().await;
        drop(listener);
        let second = z.listing().await;
        assert_eq!(second.entries[0].status, Status::Online);
        assert_eq!(first.entries[0].checked_at, second.entries[0].checked_at);
        assert_eq!(first.updated_at, second.updated_at);
    }

    #[tokio::test]
    async fn expired_snapshot_is_refreshed() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let z = ZLibrary::new(ZLibraryConfig {
            ttl: Duration::from_millis(100),
            ..config(&[&format!("http://127.0.0.1:{port}")])
        })
        .unwrap();
        assert_eq!(z.listing().await.entries[0].status, Status::Online);
        drop(listener);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(z.listing().await.entries[0].status, Status::Offline);
    }
}
