// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wi-Fi radio and network management for Kindle (`lipc` + `wpa_cli`) and Kobo
//! (`wpa_cli`).
//!
//! All external commands are invoked with standard stdin/stderr detached so
//! they never block the UI loop when called from a worker thread, and fall back
//! cleanly when run off-device (e.g. in host tests or desktop previews).

use std::collections::HashMap;
use std::io;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use aristotle_screen::WifiBadge;

/// How long a cached [`WifiStatus`] is considered fresh before background
/// callers trigger an asynchronous refresh.
const STATUS_CACHE_TTL: Duration = Duration::from_secs(30);
const LAST_ASSOCIATION_TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
struct StatusCache {
    revision: u64,
    snapshot: Option<(Instant, WifiStatus)>,
}

impl StatusCache {
    fn begin_probe(&mut self) -> u64 {
        self.revision += 1;
        self.revision
    }

    fn store(&mut self, revision: u64, at: Instant, status: &WifiStatus) {
        if self.revision == revision {
            self.snapshot = Some((at, status.clone()));
        }
    }

    fn invalidate(&mut self) {
        self.revision += 1;
        self.snapshot = None;
    }
}

static STATUS_CACHE: OnceLock<Mutex<StatusCache>> = OnceLock::new();
static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn cache_slot() -> &'static Mutex<StatusCache> {
    STATUS_CACHE.get_or_init(Mutex::default)
}

/// Clear any cached [`WifiStatus`] after a radio or association change.
pub fn invalidate_status_cache() {
    if let Ok(mut guard) = cache_slot().lock() {
        guard.invalidate();
    }
}

/// Return the most recently observed [`WifiStatus`] without spawning external
/// commands, along with whether it is still within [`STATUS_CACHE_TTL`].
pub fn cached_status() -> Option<(WifiStatus, bool)> {
    let guard = cache_slot().lock().ok()?;
    let (at, st) = guard.snapshot.as_ref()?;
    Some((st.clone(), at.elapsed() < STATUS_CACHE_TTL))
}

/// Refresh [`WifiStatus`] on a background thread and invoke `on_done` once it
/// completes. Concurrent calls are coalesced so at most one probe runs at a
/// time, keeping the UI loop non-blocking.
pub fn refresh_status_async<F>(on_done: F)
where
    F: FnOnce(WifiStatus) + Send + 'static,
{
    if REFRESH_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("wifi-status".into())
        .spawn(move || {
            let st = status();
            REFRESH_IN_FLIGHT.store(false, Ordering::Release);
            on_done(st);
        });
    if spawned.is_err() {
        REFRESH_IN_FLIGHT.store(false, Ordering::Release);
    }
}

/// A scanned or saved wireless access point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub bssid: String,
    /// Signal level in dBm (e.g. `-55`).
    pub signal_dbm: i32,
    /// Normalized 0..=4 bar strength.
    pub signal_bars: u8,
    /// Whether the network requires a WPA/WEP passphrase.
    pub secured: bool,
    /// Currently associated network.
    pub connected: bool,
    /// Present in `wpa_supplicant` saved networks.
    pub saved: bool,
}

/// Snapshot of the device's wireless radio and association state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiStatus {
    /// True when airplane mode is on (Kindle `wirelessEnable == 0`).
    pub airplane_mode: bool,
    /// True when the wireless radio is enabled.
    pub enabled: bool,
    /// Associated SSID, if connected.
    pub connected_ssid: Option<String>,
    /// Assigned IPv4 address, if connected.
    pub ip: Option<String>,
    /// Normalized signal bars `0..=4`.
    pub signal_bars: u8,
}

impl WifiStatus {
    /// The associated SSID when the Wi-Fi radio is on.
    pub fn active_ssid(&self) -> Option<&str> {
        if self.enabled && !self.airplane_mode {
            self.connected_ssid
                .as_deref()
                .filter(|ssid| !ssid.is_empty())
        } else {
            None
        }
    }

    /// Convert into the compact [`WifiBadge`] shown in status bars and reader chrome.
    pub fn badge(&self) -> WifiBadge {
        if self.airplane_mode {
            WifiBadge::Airplane
        } else if !self.enabled {
            WifiBadge::Off
        } else if self.active_ssid().is_some() {
            WifiBadge::Connected {
                signal: self.signal_bars.min(4),
            }
        } else {
            WifiBadge::Disconnected
        }
    }
}

/// Check whether Linux wireless interface `wlan0` is administratively UP via sysfs.
fn wlan0_is_up() -> Option<bool> {
    let raw = std::fs::read_to_string("/sys/class/net/wlan0/flags").ok()?;
    let hex = raw.trim().strip_prefix("0x").unwrap_or(raw.trim());
    let flags = u32::from_str_radix(hex, 16).ok()?;
    Some((flags & 0x1) != 0) // IFF_UP == 0x1
}

/// Query current Wi-Fi and airplane-mode status.
pub fn status() -> WifiStatus {
    let (revision, previous) = cache_slot().lock().map_or((0, None), |mut cache| {
        (cache.begin_probe(), cache.snapshot.clone())
    });
    // Check cheap sysfs interface state first so we skip `wpa_cli` forks
    // whenever `wlan0` is administratively down.
    let interface_up = wlan0_is_up();
    let wireless_enable = crate::powerd::get_prop("com.lab126.cmd", "wirelessEnable", true)
        .ok()
        .and_then(|v| match v.trim() {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        });
    let radio = radio_status(wireless_enable, interface_up);
    let mut wpa = if radio.enabled && interface_up != Some(false) {
        run_wpa(&["status"])
            .ok()
            .as_deref()
            .and_then(read_wpa_status)
    } else {
        None
    };
    if let Some(st) = wpa.as_mut().filter(|st| st.active_ssid().is_some()) {
        st.signal_bars = run_wpa(&["signal_poll"])
            .ok()
            .as_deref()
            .and_then(parse_signal_poll_rssi)
            .map_or(0, dbm_to_bars);
    }
    let previous = previous.filter(|_| interface_up != Some(false));
    let (at, st) = observed_status(Instant::now(), radio, wpa, previous);
    if let Ok(mut cache) = cache_slot().lock() {
        cache.store(revision, at, &st);
    }
    st
}

fn radio_status(wireless_enable: Option<bool>, interface_up: Option<bool>) -> WifiStatus {
    WifiStatus {
        airplane_mode: wireless_enable == Some(false),
        enabled: wireless_enable.or(interface_up).unwrap_or(true),
        ..WifiStatus::default()
    }
}

fn observed_status(
    now: Instant,
    radio: WifiStatus,
    wpa: Option<WifiStatus>,
    previous: Option<(Instant, WifiStatus)>,
) -> (Instant, WifiStatus) {
    // A failed query can race with wpa_supplicant restarting. Keep the
    // last association briefly, without renewing the observation time.
    if let Some(previous) = previous.filter(|(at, st)| {
        radio.enabled
            && wpa.is_none()
            && now.duration_since(*at) < LAST_ASSOCIATION_TTL
            && st.active_ssid().is_some()
    }) {
        return previous;
    }
    (now, wpa.unwrap_or(radio))
}

/// Enable or disable the wireless radio (`on = false` enables airplane mode on Kindle).
pub fn set_wireless_enabled(on: bool) -> io::Result<()> {
    let val = if on { "1" } else { "0" };
    if crate::powerd::set_prop("com.lab126.cmd", "wirelessEnable", val, true).is_ok() {
        // Also nudge wifid directly and drop active association when disabling,
        // so airplane mode disconnects immediately even under GUI takeover.
        let _ = crate::powerd::set_prop("com.lab126.wifid", "enable", val, true);
        if !on {
            let _ = run_wpa(&["disconnect"]);
        }
        invalidate_status_cache();
        return Ok(());
    }
    // Fallback for Kobo or non-lipc Linux environments.
    if !on {
        let _ = run_wpa(&["disconnect"]);
    }
    let result = Command::new("ifconfig")
        .args(["wlan0", if on { "up" } else { "down" }])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    invalidate_status_cache();
    let status = result?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("ifconfig wlan0: {status}")))
    }
}

/// Trigger a fresh Wi-Fi scan and return deduplicated, sorted networks.
pub fn scan() -> io::Result<Vec<WifiNetwork>> {
    let _ = run_wpa(&["scan"]);
    // Give the radio a brief moment to populate scan results without blocking long.
    std::thread::sleep(std::time::Duration::from_millis(600));
    let raw = run_wpa(&["scan_results"])?;
    let cur = status();
    let saved_out = run_wpa(&["list_networks"]).unwrap_or_default();
    let saved = parse_saved_ssids(&saved_out);
    Ok(parse_scan_results(
        &raw,
        cur.connected_ssid.as_deref(),
        &saved,
    ))
}

/// Connect to an SSID (with optional passphrase for secured networks).
pub fn connect(ssid: &str, password: Option<&str>) -> io::Result<()> {
    if ssid.trim().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty ssid"));
    }
    // Check if already saved; if so reuse its network id.
    let saved_out = run_wpa(&["list_networks"]).unwrap_or_default();
    let net_id = find_saved_network_id(&saved_out, ssid)
        .map(Ok)
        .unwrap_or_else(|| {
            let out = run_wpa(&["add_network"])?;
            out.lines()
                .last()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                .map(String::from)
                .ok_or_else(|| io::Error::other(format!("wpa_cli add_network failed: {out}")))
        })?;

    let quoted_ssid = format!("\"{}\"", escape_wpa_str(ssid));
    run_wpa(&["set_network", &net_id, "ssid", &quoted_ssid])?;
    match password {
        Some(pw) if !pw.is_empty() => {
            let quoted_pw = format!("\"{}\"", escape_wpa_str(pw));
            run_wpa(&["set_network", &net_id, "psk", &quoted_pw])?;
        }
        _ => {
            run_wpa(&["set_network", &net_id, "key_mgmt", "NONE"])?;
        }
    }
    run_wpa(&["enable_network", &net_id])?;
    run_wpa(&["select_network", &net_id])?;
    let _ = run_wpa(&["save_config"]);
    invalidate_status_cache();
    Ok(())
}

/// Disconnect from the currently associated access point.
pub fn disconnect() -> io::Result<()> {
    let _ = run_wpa(&["disconnect"])?;
    invalidate_status_cache();
    Ok(())
}

/// Remove a saved network profile by SSID.
pub fn forget(ssid: &str) -> io::Result<()> {
    let saved_out = run_wpa(&["list_networks"])?;
    if let Some(id) = find_saved_network_id(&saved_out, ssid) {
        let _ = run_wpa(&["remove_network", &id])?;
        let _ = run_wpa(&["save_config"]);
        invalidate_status_cache();
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_wpa(args: &[&str]) -> io::Result<String> {
    use std::io::Read;
    use std::os::fd::AsRawFd;

    let mut child = Command::new("wpa_cli")
        .arg("-i")
        .arg("wlan0")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let mut stdout_bytes = Vec::new();
    let mut stderr_bytes = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut buf = [0u8; 4096];

    while out_pipe.is_some() || err_pipe.is_some() {
        let now = Instant::now();
        if now >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("wpa_cli {:?}: timed out", args),
            ));
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .clamp(1, i32::MAX as u128) as libc::c_int;
        let mut pfds = [
            libc::pollfd {
                fd: out_pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: err_pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `pfds` is a valid 2-element `libc::pollfd` array whose
        // non-negative descriptors are owned by `out_pipe` / `err_pipe`.
        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, rem_ms) };
        if rc == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("wpa_cli {:?}: timed out", args),
            ));
        }
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        if pfds[0].revents != 0 {
            if let Some(pipe) = out_pipe.as_mut() {
                match pipe.read(&mut buf) {
                    Ok(0) => out_pipe = None,
                    Ok(n) => stdout_bytes.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => out_pipe = None,
                }
            }
        }
        if pfds[1].revents != 0 {
            if let Some(pipe) = err_pipe.as_mut() {
                match pipe.read(&mut buf) {
                    Ok(0) => err_pipe = None,
                    Ok(n) => stderr_bytes.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => err_pipe = None,
                }
            }
        }
    }

    let status = match child.try_wait()? {
        Some(status) => status,
        None => {
            let _ = child.kill();
            child.wait()?
        }
    };
    if status.success() {
        Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&stderr_bytes);
        Err(io::Error::other(format!(
            "wpa_cli {:?}: {}",
            args,
            stderr.trim()
        )))
    }
}

#[cfg(not(target_os = "linux"))]
fn run_wpa(args: &[&str]) -> io::Result<String> {
    use std::io::Read;

    let mut child = Command::new("wpa_cli")
        .arg("-i")
        .arg("wlan0")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut stdout = String::new();
                let mut stderr = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut stdout);
                }
                if let Some(mut err) = child.stderr.take() {
                    let _ = err.read_to_string(&mut stderr);
                }
                if status.success() {
                    return Ok(stdout);
                }
                return Err(io::Error::other(format!(
                    "wpa_cli {:?}: {}",
                    args,
                    stderr.trim()
                )));
            }
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("wpa_cli {:?}: timed out", args),
                    ));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

fn escape_wpa_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Map RSSI dBm to `0..=4` signal bars.
pub fn dbm_to_bars(dbm: i32) -> u8 {
    match dbm {
        d if d >= -55 => 4,
        d if d >= -67 => 3,
        d if d >= -78 => 2,
        d if d >= -88 => 1,
        _ => 0,
    }
}

/// Parse `wpa_cli status` output into a [`WifiStatus`].
pub fn parse_wpa_status(raw: &str) -> WifiStatus {
    read_wpa_status(raw).unwrap_or_else(|| radio_status(Some(true), None))
}

fn read_wpa_status(raw: &str) -> Option<WifiStatus> {
    let mut state = None;
    let mut ssid = None;
    let mut ip = None;
    for line in raw.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "wpa_state" => state = Some(v.trim()),
            "ssid" if !v.trim().is_empty() => ssid = Some(v.trim().to_string()),
            "ip_address" if !v.trim().is_empty() => ip = Some(v.trim().to_string()),
            _ => {}
        }
    }
    match state? {
        "COMPLETED" => Some(WifiStatus {
            connected_ssid: Some(ssid?),
            ip,
            ..radio_status(Some(true), None)
        }),
        "DISCONNECTED" | "INTERFACE_DISABLED" | "INACTIVE" | "SCANNING" | "AUTHENTICATING"
        | "ASSOCIATING" | "ASSOCIATED" | "4WAY_HANDSHAKE" | "GROUP_HANDSHAKE" => {
            Some(radio_status(Some(true), None))
        }
        _ => None,
    }
}

fn parse_signal_poll_rssi(raw: &str) -> Option<i32> {
    for line in raw.lines() {
        if let Some(v) = line.strip_prefix("RSSI=") {
            if let Ok(dbm) = v.trim().parse::<i32>() {
                return Some(dbm);
            }
        }
    }
    None
}

fn parse_saved_ssids(raw: &str) -> Vec<String> {
    raw.lines()
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let _id = cols.next()?;
            let ssid = cols.next()?.trim();
            (!ssid.is_empty()).then(|| ssid.to_string())
        })
        .collect()
}

fn find_saved_network_id(raw: &str, target_ssid: &str) -> Option<String> {
    raw.lines().skip(1).find_map(|line| {
        let mut cols = line.split('\t');
        let id = cols.next()?.trim();
        let ssid = cols.next()?.trim();
        (ssid == target_ssid).then(|| id.to_string())
    })
}

/// Parse `wpa_cli scan_results` output, deduplicating by SSID (strongest signal
/// wins) and sorting connected first, then descending by signal strength.
pub fn parse_scan_results(
    raw: &str,
    connected_ssid: Option<&str>,
    saved_ssids: &[String],
) -> Vec<WifiNetwork> {
    let mut by_ssid: HashMap<String, WifiNetwork> = HashMap::new();
    for line in raw.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 5 {
            continue;
        }
        let bssid = cols[0].trim();
        let signal_dbm = cols[2].trim().parse::<i32>().unwrap_or(-90);
        let flags = cols[3].trim();
        let ssid = cols[4].trim();
        if ssid.is_empty() || ssid.starts_with("\\x00") {
            continue;
        }
        let secured = flags.contains("WPA") || flags.contains("WEP") || flags.contains("RSN");
        let connected = connected_ssid == Some(ssid);
        let saved = connected || saved_ssids.iter().any(|s| s == ssid);
        let entry = WifiNetwork {
            ssid: ssid.to_string(),
            bssid: bssid.to_string(),
            signal_dbm,
            signal_bars: dbm_to_bars(signal_dbm),
            secured,
            connected,
            saved,
        };
        match by_ssid.get(ssid) {
            Some(prev) if prev.signal_dbm >= entry.signal_dbm => {}
            _ => {
                by_ssid.insert(ssid.to_string(), entry);
            }
        }
    }
    let mut list: Vec<WifiNetwork> = by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.signal_dbm.cmp(&a.signal_dbm))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpa_status_and_badge() {
        let raw = "bssid=aa:bb:cc:dd:ee:ff\nssid=HomeWifi\nwpa_state=COMPLETED\nip_address=192.168.1.42\n";
        let mut st = parse_wpa_status(raw);
        st.signal_bars = dbm_to_bars(-52);
        assert_eq!(st.connected_ssid.as_deref(), Some("HomeWifi"));
        assert_eq!(st.ip.as_deref(), Some("192.168.1.42"));
        assert_eq!(st.badge(), WifiBadge::Connected { signal: 4 });

        let dis = parse_wpa_status("wpa_state=DISCONNECTED\n");
        assert_eq!(dis.connected_ssid, None);
        assert_eq!(dis.badge(), WifiBadge::Disconnected);
    }

    #[test]
    fn radio_state_distinguishes_airplane_from_interface_down() {
        assert_eq!(
            radio_status(Some(false), Some(true)).badge(),
            WifiBadge::Airplane
        );
        assert_eq!(radio_status(None, Some(false)).badge(), WifiBadge::Off);
        assert_eq!(
            radio_status(None, Some(true)).badge(),
            WifiBadge::Disconnected
        );
    }

    #[test]
    fn failed_probe_keeps_last_association_but_explicit_disconnect_clears_it() {
        let connected = parse_wpa_status("wpa_state=COMPLETED\nssid=HomeWifi");
        assert_eq!(connected.badge(), WifiBadge::Connected { signal: 0 });
        let radio = radio_status(Some(true), Some(true));
        let at = Instant::now();
        for raw in [None, Some("FAIL\n"), Some("ssid=HomeWifi\n")] {
            assert_eq!(
                observed_status(
                    at,
                    radio.clone(),
                    raw.and_then(read_wpa_status),
                    Some((at, connected.clone()))
                ),
                (at, connected.clone())
            );
        }
        assert_eq!(
            observed_status(
                at,
                radio.clone(),
                read_wpa_status("wpa_state=DISCONNECTED\n"),
                Some((at, connected.clone()))
            )
            .1
            .badge(),
            WifiBadge::Disconnected
        );
        assert_eq!(
            observed_status(
                at + LAST_ASSOCIATION_TTL,
                radio,
                None,
                Some((at, connected))
            )
            .1
            .badge(),
            WifiBadge::Disconnected
        );
    }

    #[test]
    fn cache_rejects_probes_older_than_a_new_snapshot_or_radio_change() {
        let mut cache = StatusCache::default();
        let older = cache.begin_probe();
        let newer = cache.begin_probe();
        let connected = parse_wpa_status("wpa_state=COMPLETED\nssid=HomeWifi");
        cache.store(newer, Instant::now(), &connected);
        cache.store(older, Instant::now(), &WifiStatus::default());
        assert_eq!(cache.snapshot.as_ref().map(|(_, st)| st), Some(&connected));

        let in_flight = cache.begin_probe();
        cache.invalidate();
        cache.store(in_flight, Instant::now(), &connected);
        assert!(cache.snapshot.is_none());
    }

    #[test]
    fn parses_and_deduplicates_scan_results() {
        let raw = "\
bssid / frequency / signal level / flags / ssid
11:22:33:44:55:66\t2412\t-70\t[WPA2-PSK-CCMP][ESS]\tOffice
aa:bb:cc:dd:ee:ff\t5180\t-48\t[WPA2-PSK-CCMP][ESS]\tOffice
22:33:44:55:66:77\t2437\t-60\t[ESS]\tCafeOpen
33:44:55:66:77:88\t2462\t-80\t[WPA2-PSK-CCMP][ESS]\tHomeWifi
";
        let nets = parse_scan_results(raw, Some("HomeWifi"), &["Office".into()]);
        assert_eq!(nets.len(), 3);
        assert_eq!(nets[0].ssid, "HomeWifi");
        assert!(nets[0].connected);
        assert_eq!(nets[1].ssid, "Office");
        assert_eq!(nets[1].signal_dbm, -48);
        assert!(nets[1].saved);
        assert!(nets[1].secured);
        assert_eq!(nets[2].ssid, "CafeOpen");
        assert!(!nets[2].secured);
    }
}
