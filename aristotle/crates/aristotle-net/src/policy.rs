// SPDX-License-Identifier: AGPL-3.0-or-later
//! The device's Wi-Fi policy as the app sees it (`device/README.md`,
//! "Network"): the mode in `net-mode` and the hosts in `net-allow`, both in
//! the agent's directory (`/var/local/aristotle`).
//!
//! In `scoped` mode the firewall drops traffic to every host not listed. The
//! client checks each request and each redirect against the same list
//! first, so a missing entry fails at once with "<host> is not in the
//! allowed hosts" instead of a connection timeout. In `off` mode, and when
//! the agent is not installed, the stock firewall applies and every host
//! may be reached.
//!
//! The entry grammar follows `parse()` in `device/extension/agent/net.sh`:
//! `host[:port][/udp|/tcp]`, port 443 by default, `#` starts a comment. Lines
//! net.sh rejects are skipped here too. UDP entries never allow HTTP.

use std::path::Path;

use crate::url::Url;

/// One TCP entry of `net-allow`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// `scoped` mode: only `allowed` may be reached.
    pub scoped: bool,
    pub allowed: Vec<Allowed>,
}

impl Policy {
    /// No restriction: the stock firewall, or tests.
    pub fn open() -> Policy {
        Policy::default()
    }

    /// The policy the agent applies, from its directory. Unreadable files
    /// count as missing: no `net-mode` is `off`, no `net-allow` is empty.
    pub fn load(agent_dir: &Path) -> Policy {
        let mode = std::fs::read_to_string(agent_dir.join("net-mode")).unwrap_or_default();
        let allow = std::fs::read_to_string(agent_dir.join("net-allow")).unwrap_or_default();
        Policy {
            scoped: mode.trim() == "scoped",
            allowed: parse_allow(&allow),
        }
    }

    pub fn allows(&self, url: &Url) -> bool {
        !self.scoped
            || self
                .allowed
                .iter()
                .any(|a| a.port == url.port() && a.host.eq_ignore_ascii_case(url.host()))
    }

    /// Allow `url` for this process only.
    ///
    /// Used for the signed storage URL a cloud account returns: its host is
    /// not known before the account answers, and the permission dies with
    /// this `Policy`, so it is never written to `net-allow`.
    pub fn allow(&mut self, url: &Url) {
        let allowed = Allowed {
            host: url.host().to_ascii_lowercase(),
            port: url.port(),
        };
        if !self.allowed.contains(&allowed) {
            self.allowed.push(allowed);
        }
    }

    /// Ensure that `url_str` is allowed even under `scoped` mode (for testing).
    #[cfg(test)]
    pub fn ensure_allowed(&mut self, url_str: &str) {
        if let Ok(u) = Url::parse(url_str) {
            self.allow(&u);
        }
    }
}

/// Fetches an immutable theme package from its configured origin. Redirects
/// stay on that host and port, and the device's scoped policy still applies.
pub fn fetch_theme_package(
    device: &Policy,
    url: Url,
    limit: u64,
) -> Result<Vec<u8>, crate::http::Error> {
    use crate::http::{Client, Error, Request, Timeouts};
    if !theme_transport(&url) || !device.allows(&url) {
        return Err(Error::NotAllowed(url.host_port()));
    }
    let mut origin = Policy {
        scoped: true,
        allowed: Vec::new(),
    };
    origin.allow(&url);
    let client = Client::shared(origin, Timeouts::quick(std::time::Duration::from_secs(15)));
    let request = Request::get(url).header("Accept", "application/zip, application/json");
    let response = client.send_with_endpoint_policy(&request, limit, theme_transport)?;
    if response.status != 200 {
        return Err(crate::http::status_error(response.status, &response.body));
    }
    Ok(response.body)
}

fn theme_transport(url: &Url) -> bool {
    // Loopback supports running the theme service and its fixtures locally.
    url.https() || matches!(url.host(), "127.0.0.1" | "[::1]")
}

/// The TCP entries of a `net-allow` file, as net.sh reads them.
pub fn parse_allow(text: &str) -> Vec<Allowed> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let Some(entry) = line.split_whitespace().next() else {
            continue;
        };
        if let Some(a) = parse_entry(entry) {
            out.push(a);
        }
    }
    out
}

/// One `host[:port][/tcp]` word; `None` for UDP and for what net.sh
/// rejects.
pub fn parse_entry(entry: &str) -> Option<Allowed> {
    if entry.ends_with("/udp") {
        return None;
    }
    let entry = entry.strip_suffix("/tcp").unwrap_or(entry);
    let (host, port) = match entry.split_once(':') {
        Some((h, p)) => (h, p),
        None => (entry, "443"),
    };
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok().filter(|&p| p >= 1)?;
    Some(Allowed {
        host: host.to_ascii_lowercase(),
        port,
    })
}

/// The `wanted` allowlist entries that `policy` does not allow yet.
///
/// `scoped` devices reach only the hosts written in `net-allow`, and the file
/// can lag behind the settings: it was written for the endpoints of an older
/// release, and nothing rewrites it on an ordinary start. Reconciling the two
/// before the first request of a session is what keeps a changed default
/// reachable without the user touching the settings screen.
///
/// Returns nothing in `off` mode (the stock firewall applies) and skips entries
/// `net.sh` cannot express.
pub fn missing_entries(
    policy: &Policy,
    wanted: &std::collections::BTreeSet<(String, &'static str)>,
) -> Vec<(String, &'static str)> {
    if !policy.scoped {
        return Vec::new();
    }
    wanted
        .iter()
        .filter(|(entry, _)| parse_entry(entry).is_some_and(|a| !policy.allowed.contains(&a)))
        .cloned()
        .collect()
}

/// The `net-allow` entry that lets the device reach `url`, if net.sh can
/// express it (an IPv6 literal cannot be).
pub fn entry_for(url: &Url) -> Option<String> {
    let e = url.host_port();
    parse_entry(&e).map(|_| e)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture of device/tests/net.sh: the same lines are accepted.
    #[test]
    fn reads_net_allow_like_net_sh() {
        let fixture = include_str!("../../../device/tests/net/net-allow");
        let got: Vec<String> = parse_allow(fixture)
            .iter()
            .map(|a| format!("{} {}", a.host, a.port))
            .collect();
        let want: Vec<String> = include_str!("../../../device/tests/net/expected-parse")
            .lines()
            .filter(|l| l.ends_with(" tcp"))
            .map(|l| l.trim_end_matches(" tcp").to_string())
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn scoped_mode_checks_host_and_port() {
        let p = Policy {
            scoped: true,
            allowed: parse_allow("Calibre.lan:8080 # aristotle:opds\nsync.example.org\n"),
        };
        let ok = |s: &str| p.allows(&Url::parse(s).unwrap());
        assert!(ok("http://calibre.lan:8080/opds"));
        assert!(!ok("http://calibre.lan/opds"));
        assert!(ok("https://sync.example.org/users/auth"));
        assert!(!ok("http://sync.example.org/users/auth"));
        assert!(!ok("https://elsewhere.example.org/"));
        assert!(Policy::open().allows(&Url::parse("http://anything/").unwrap()));
        assert_eq!(
            entry_for(&Url::parse("http://192.168.15.201:17200/").unwrap()).as_deref(),
            Some("192.168.15.201:17200")
        );
        assert_eq!(entry_for(&Url::parse("http://[::1]/").unwrap()), None);
    }

    #[test]
    fn missing_entries_reconciles_net_allow_with_the_settings() {
        use std::collections::BTreeSet;
        let wanted: BTreeSet<(String, &'static str)> = [
            ("web.readest.com:443".to_string(), "readest"),
            ("auth-cf.readest.com:443".to_string(), "readest"),
            ("172.16.0.5:8765".to_string(), "sync"),
        ]
        .into_iter()
        .collect();

        // Off mode: the stock firewall applies, nothing to write.
        assert!(missing_entries(&Policy::open(), &wanted).is_empty());

        // Scoped: the file written before the authentication default moved.
        let policy = Policy {
            scoped: true,
            allowed: parse_allow("web.readest.com:443 # aristotle:readest\n"),
        };
        let missing = missing_entries(&policy, &wanted);
        let names: Vec<&str> = missing.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(names, ["172.16.0.5:8765", "auth-cf.readest.com:443"]);

        // Nothing missing: no call for the agent.
        let complete = Policy {
            scoped: true,
            allowed: parse_allow("web.readest.com:443\nauth-cf.readest.com:443\n172.16.0.5:8765\n"),
        };
        assert!(missing_entries(&complete, &wanted).is_empty());
    }
}
