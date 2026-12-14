// SPDX-License-Identifier: AGPL-3.0-or-later
//! Real-network end-to-end test of the Z-Library CF Worker and of the
//! automatic personal-domain upgrade (QA-20261212-OTA-ZLIB-E2E-SIM).
//!
//! Unlike the unit tests in `zlibrary.rs`, nothing here is stubbed in Rust:
//!
//! * `server/cf-zlib-worker/e2e-harness.mjs` imports the **real**
//!   `server/cf-zlib-worker/src/index.js` fetch handler and serves it over a
//!   real loopback HTTP server, next to a mock Z-Library upstream and (for
//!   `flow_a`) a reachable personal-domain mirror.
//! * The test drives the **real** [`ZLibraryClient`] over that HTTP server:
//!   login, `/eapi/info/domains`, the `/eapi/info/ok` probe, search and the
//!   book download.
//! * The harness counts requests per path on the Worker, on the upstream and
//!   on the personal domain. The counters are what proves the routing: after
//!   the upgrade the Worker must see zero search/download requests.
//!
//! Run it with:
//!
//! ```text
//! cargo test -p aristotle-net --test qa_ota_zlib_e2e_sim
//! ```
//!
//! The live Oracle check needs the `tls` feature and an explicit opt-in:
//!
//! ```text
//! cargo test -p aristotle-net --features tls --test qa_ota_zlib_e2e_sim \
//!     live_oracle_entries -- --ignored
//! ```

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use aristotle_net::policy::Policy;
use aristotle_net::zlibrary::{
    fetch_entries_from, ZLibraryClient, ZLibraryEntry, DEFAULT_SEARCH_LIMIT, ENTRIES_URL,
    MAX_DOWNLOAD,
};
use serde_json::Value;

/// The real Worker fetch handler plus its HTTP harness, running in a child
/// Node process.
struct Harness {
    child: Child,
    ready: Value,
}

impl Harness {
    /// Spawns `node server/cf-zlib-worker/e2e-harness.mjs <mode>` and waits
    /// for its one `READY {...}` line. The child is killed and reaped by
    /// [`Harness`]'s `Drop`, not here, so clippy's same-scope `wait` check
    /// cannot see it.
    #[allow(clippy::zombie_processes)]
    fn start(mode: &str) -> Harness {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../server/cf-zlib-worker/e2e-harness.mjs");
        assert!(
            script.is_file(),
            "the loopback harness is missing: {}",
            script.display()
        );
        let mut child = Command::new("node")
            .arg(&script)
            .arg(mode)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the Node harness (node must be on PATH)");
        let stdout = child.stdout.take().expect("harness stdout");
        let mut reader = BufReader::new(stdout);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => panic!("the Node harness exited before READY ({mode})"),
                Ok(_) => {}
                Err(error) => panic!("reading the Node harness output: {error}"),
            }
            if let Some(payload) = line.trim_end().strip_prefix("READY ") {
                let ready: Value = serde_json::from_str(payload).expect("the READY line is JSON");
                return Harness { child, ready };
            }
            assert!(
                Instant::now() < deadline,
                "the Node harness did not print READY in time ({mode})"
            );
        }
    }

    fn url(&self, key: &str) -> String {
        self.ready[key]
            .as_str()
            .unwrap_or_else(|| panic!("READY has no {key}"))
            .to_string()
    }

    /// `GET <control>/stats` over a real TCP connection.
    fn stats(&self) -> Value {
        let control = self.url("control");
        let port: u16 = control
            .rsplit(':')
            .next()
            .and_then(|port| port.parse().ok())
            .expect("control port");
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("control connection");
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .expect("control timeout");
        write!(
            stream,
            "GET /stats HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .expect("control request");
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .expect("control response");
        let body = response
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .expect("HTTP body");
        serde_json::from_str(body).expect("the counters are JSON")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn count(stats: &Value, side: &str, bucket: &str) -> u64 {
    stats[side][bucket]
        .as_u64()
        .unwrap_or_else(|| panic!("no counter {side}.{bucket} in {stats}"))
}

fn client_for(worker: &str) -> ZLibraryClient {
    ZLibraryClient::new(
        ZLibraryEntry {
            id: "moyue-cf-edge".into(),
            name: "墨阅 CF 边缘".into(),
            url: worker.to_string(),
            status: "online".into(),
            latency_ms: Some(12),
            checked_at: None,
        },
        Policy::open(),
    )
}

fn download_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir()
        .join("aristotle-qa-zlib-e2e")
        .join(format!("{name}-{}-{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("download directory");
    dir
}

/// The harness writes `PK\x03\x04` followed by a deterministic body; this is
/// the same computation the test uses to check the bytes on disk.
fn assert_payload(path: &Path, expected_len: u64) {
    let bytes = fs::read(path).expect("downloaded file");
    assert_eq!(
        bytes.len() as u64,
        expected_len,
        "downloaded byte count for {}",
        path.display()
    );
    assert_eq!(&bytes[..4], b"PK\x03\x04", "the EPUB magic is preserved");
    for (i, byte) in bytes[4..].iter().enumerate() {
        assert_eq!(
            *byte,
            ((i * 31 + 7) & 0xff) as u8,
            "payload byte {i} differs at {}",
            path.display()
        );
    }
}

#[test]
fn flow_a_reachable_personal_domain_upgrades_and_bypasses_the_worker() {
    let harness = Harness::start("flow_a");
    let worker = harness.url("worker");
    let personal = harness.url("personal");
    let payload_len = harness.ready["bytes"].as_u64().expect("payload size");

    let mut client = client_for(&worker);
    let session = client
        .login("reader@example.com", "secret-pw")
        .expect("login through the real Worker HTTP server");
    assert!(session.logged_in);
    assert_eq!(
        session.user.as_ref().map(|user| user.email.as_str()),
        Some("reader@example.com")
    );
    assert_eq!(
        session
            .quota
            .map(|quota| (quota.daily_limit, quota.downloaded_today)),
        Some((10, 2)),
        "quota comes from the proxied /eapi/user/profile"
    );

    // The login flow fetched the personal domains through the Worker and then
    // probed them directly; the reachable one wins and the client moves to it
    // without any user action.
    assert_eq!(
        client.entry().base(),
        personal,
        "flow A: the client must silently upgrade to the personal domain"
    );
    assert_eq!(
        client.credentials().map(|creds| creds.entry_url.as_str()),
        Some(personal.as_str()),
        "the saved session moves with the client"
    );

    let before = harness.stats();
    assert_eq!(count(&before, "worker", "login"), 1);
    assert_eq!(count(&before, "worker", "profile"), 1);
    assert_eq!(count(&before, "worker", "domains"), 1);
    assert_eq!(
        count(&before, "upstream", "login"),
        1,
        "the Worker proxied the login to the upstream"
    );
    assert_eq!(count(&before, "upstream", "domains"), 1);
    assert!(
        count(&before, "personal", "info_ok") >= 1,
        "the personal domain was probed at /eapi/info/ok"
    );
    assert_eq!(
        count(&before, "worker", "search"),
        0,
        "no search may reach the Worker before the upgrade"
    );

    // Search goes to the personal domain directly.
    let search = client
        .search("三体", 1, DEFAULT_SEARCH_LIMIT)
        .expect("search on the personal domain");
    assert_eq!(search.total, 2);
    assert_eq!(search.items.len(), 2);
    assert_eq!(search.items[0].title, "三体");
    assert_eq!(search.items[0].author, "刘慈欣");
    assert_eq!(search.items[0].normalized_extension(), "epub");
    assert_eq!(search.items[1].title, "Dune");
    assert_eq!(search.items[1].author, "Frank Herbert");

    let after_search = harness.stats();
    assert_eq!(
        count(&after_search, "worker", "search"),
        0,
        "flow A: search must bypass the Worker after the upgrade"
    );
    assert_eq!(count(&after_search, "personal", "search"), 1);

    // Download (book detail, /file link and the bytes) goes to the personal
    // domain as well; the Worker must not see any of it.
    let dir = download_dir("flow-a");
    let cancel = AtomicBool::new(false);
    let downloaded = client
        .download(
            &search.items[0],
            &dir,
            false,
            MAX_DOWNLOAD,
            &cancel,
            &mut |_, _| {},
        )
        .expect("download from the personal domain");
    assert_eq!(downloaded.extension, "epub");
    assert_eq!(downloaded.bytes, payload_len);
    assert_payload(&downloaded.path, payload_len);

    let after_download = harness.stats();
    assert_eq!(count(&after_download, "worker", "detail"), 0);
    assert_eq!(count(&after_download, "worker", "file"), 0);
    assert_eq!(count(&after_download, "worker", "dl"), 0);
    assert_eq!(
        count(&after_download, "personal", "detail"),
        1,
        "book detail must hit the personal domain"
    );
    assert_eq!(count(&after_download, "personal", "file"), 1);
    assert_eq!(count(&after_download, "personal", "dl"), 1);
    assert_eq!(
        count(&after_download, "worker", "total"),
        count(&before, "worker", "total"),
        "flow A: the Worker sees no request at all after the upgrade"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn flow_b_blocked_personal_domain_falls_back_to_the_worker() {
    let harness = Harness::start("flow_b");
    let worker = harness.url("worker");
    let payload_len = harness.ready["bytes"].as_u64().expect("payload size");

    let mut client = client_for(&worker);
    let session = client
        .login("reader@example.com", "secret-pw")
        .expect("login through the real Worker HTTP server");
    assert!(session.logged_in);

    // The advertised personal domain is 127.0.0.1:1, which nothing listens
    // on: the probe fails and the client silently keeps the Worker.
    assert_eq!(
        client.entry().base(),
        worker,
        "flow B: an unreachable personal domain must keep the Worker"
    );
    assert_eq!(
        client.credentials().map(|creds| creds.entry_url.as_str()),
        Some(worker.as_str())
    );

    let after_login = harness.stats();
    assert_eq!(count(&after_login, "worker", "login"), 1);
    assert_eq!(count(&after_login, "worker", "profile"), 1);
    assert_eq!(count(&after_login, "worker", "domains"), 1);
    assert_eq!(count(&after_login, "upstream", "login"), 1);
    assert_eq!(count(&after_login, "upstream", "domains"), 1);
    assert_eq!(count(&after_login, "personal", "total"), 0);
    assert_eq!(count(&after_login, "upstream", "search"), 0);

    // Search still works, through the Worker to the upstream.
    let search = client
        .search("Dune", 1, DEFAULT_SEARCH_LIMIT)
        .expect("search through the Worker fallback");
    assert_eq!(search.items.len(), 2);
    assert_eq!(search.items[1].title, "Dune");

    let after_search = harness.stats();
    assert_eq!(count(&after_search, "worker", "search"), 1);
    assert_eq!(
        count(&after_search, "upstream", "search"),
        1,
        "the Worker proxied the search to the upstream"
    );

    // Download works the same way: detail and /file through the Worker, then
    // the Worker's own /dl/ link proxies the bytes from the upstream.
    let dir = download_dir("flow-b");
    let cancel = AtomicBool::new(false);
    let downloaded = client
        .download(
            &search.items[1],
            &dir,
            false,
            MAX_DOWNLOAD,
            &cancel,
            &mut |_, _| {},
        )
        .expect("download through the Worker fallback");
    assert_eq!(downloaded.extension, "epub");
    assert_eq!(downloaded.bytes, payload_len);
    assert_payload(&downloaded.path, payload_len);

    let after_download = harness.stats();
    assert_eq!(count(&after_download, "worker", "detail"), 1);
    assert_eq!(count(&after_download, "worker", "file"), 1);
    assert_eq!(count(&after_download, "worker", "dl"), 1);
    assert_eq!(count(&after_download, "upstream", "detail"), 1);
    assert_eq!(count(&after_download, "upstream", "file"), 1);
    assert_eq!(count(&after_download, "upstream", "dl"), 1);
    assert_eq!(count(&after_download, "personal", "total"), 0);

    let _ = fs::remove_dir_all(&dir);
}

/// Live check of `https://me.chen-cn.top/api/zlibrary/entries` through
/// `aristotle-net`'s own parser and HTTP stack. Opt in explicitly:
///
/// ```text
/// cargo test -p aristotle-net --features tls \
///     --test qa_ota_zlib_e2e_sim live_oracle_entries -- --ignored
/// ```
#[test]
#[ignore = "live network: needs the tls feature and network access"]
fn live_oracle_entries_parse_via_aristotle_net() {
    let entries = fetch_entries_from(ENTRIES_URL, &Policy::open())
        .expect("me.chen-cn.top must answer with a valid entry list");
    assert!(!entries.is_empty(), "the entry list is empty");
    assert!(
        entries.iter().any(|entry| entry.online()),
        "no entry is online"
    );
    for entry in &entries {
        assert!(
            entry.base().starts_with("https://"),
            "entry {} is not HTTPS: {}",
            entry.id,
            entry.url
        );
        assert!(!entry.label().is_empty());
    }
}
