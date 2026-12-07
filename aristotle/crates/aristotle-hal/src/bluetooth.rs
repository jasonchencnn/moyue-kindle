// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bluetooth radio, device discovery, PIN/Passkey pairing, and HID connection
//! management for Kindle (`bluetoothctl` + `lipc` fallback) and Kobo (`bluetoothctl`).
//!
//! Commands have deadlines and fall back cleanly off-device (host tests and
//! desktop previews).

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const STATUS_TIMEOUT: Duration = Duration::from_millis(500);
const KINDLE_STATUS_TIMEOUT: Duration = Duration::from_millis(1500);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Which system backend is driving Bluetooth on this device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BluetoothBackend {
    /// Standard BlueZ CLI (`bluetoothctl`) with full scan, pairing, and HID support.
    BlueZ,
    /// Kindle stock `com.lab126.btfd` via `lipc` (radio toggle only; no BlueZ CLI).
    KindleLipc,
    /// No Bluetooth controller or CLI available (e.g. host tests or unsupported model).
    #[default]
    Unavailable,
}

/// A discovered, paired, or connected Bluetooth device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothDevice {
    /// Canonical uppercase MAC address (`AA:BB:CC:DD:EE:FF`).
    pub mac: String,
    /// Human-readable name (falls back to MAC when unnamed).
    pub name: String,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    /// Last known RSSI in dBm, if reported.
    pub rssi: Option<i32>,
}

/// Snapshot of the local Bluetooth adapter state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothStatus {
    pub backend: BluetoothBackend,
    pub available: bool,
    pub powered: bool,
    pub discovering: bool,
    pub connected_device: Option<BluetoothDevice>,
}

/// Result of attempting to pair and connect a Bluetooth device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairOutcome {
    /// Device is paired, trusted, and connected.
    PairedAndConnected,
    /// Pairing succeeded, but the subsequent connection attempt failed.
    PairedNotConnected(String),
    /// The remote device requested a PIN code or passkey (or rejected the previous one).
    PinRequired { mac: String, prompt: String },
    /// SSP numeric comparison requested user confirmation of a 6-digit passkey.
    ConfirmPasskey { mac: String, passkey: String },
    /// Pairing failed for a non-PIN reason.
    Failed(String),
}

/// Validate a canonical 6-octet Bluetooth MAC address (`XX:XX:XX:XX:XX:XX`).
pub fn is_valid_mac(mac: &str) -> bool {
    let parts: Vec<&str> = mac.split(':').collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Sanitize a user-entered PIN or passkey (1..=16 printable ASCII chars, no newlines).
pub fn sanitize_pin(pin: &str) -> Option<String> {
    let trimmed = pin.trim();
    if trimmed.is_empty() || trimmed.len() > 16 {
        return None;
    }
    if trimmed.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Query current Bluetooth adapter status and connected device.
pub fn status() -> BluetoothStatus {
    status_with_devices().0
}

/// Query controller availability, power, and discovery without listing devices.
pub fn status_fast() -> BluetoothStatus {
    if let Some((powered, discovering)) = query_bluez_controller() {
        return BluetoothStatus {
            backend: BluetoothBackend::BlueZ,
            available: true,
            powered,
            discovering,
            connected_device: None,
        };
    }

    match query_kindle_bt_powered() {
        Some(powered) => BluetoothStatus {
            backend: BluetoothBackend::KindleLipc,
            available: true,
            powered,
            discovering: false,
            connected_device: None,
        },
        None => BluetoothStatus::default(),
    }
}

/// Query adapter status and return the same device list used to identify its connection.
pub fn status_with_devices() -> (BluetoothStatus, Vec<BluetoothDevice>) {
    let mut status = status_fast();
    let devices = if status.powered && status.backend == BluetoothBackend::BlueZ {
        list_devices()
    } else {
        Vec::new()
    };
    status.connected_device = devices.iter().find(|d| d.connected).cloned();
    (status, devices)
}

/// Enable or disable the Bluetooth radio and verify the adapter's reported state.
pub fn set_powered(on: bool) -> io::Result<()> {
    let arg = if on { "on" } else { "off" };
    if on {
        // Best-effort unblock rfkill before powering on BlueZ.
        let mut command = Command::new("rfkill");
        command.args(["unblock", "bluetooth"]);
        let _ = run_command(command, COMMAND_TIMEOUT, false);
    }

    let bluez_error = match set_bluez_powered(on, arg) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };

    set_kindle_bt_powered(on).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("bluetooth power {arg} failed ({bluez_error}; {error})"),
        )
    })
}

fn set_bluez_powered(on: bool, arg: &str) -> io::Result<()> {
    let (exit, out) = run_btctl_command(&["power", arg], COMMAND_TIMEOUT)?;
    if out.contains("No default controller available") {
        return Err(io::Error::other("no BlueZ default controller available"));
    }
    if let Some(message) = extract_bt_error(&out) {
        return Err(io::Error::other(message));
    }
    if !exit.success() {
        return Err(io::Error::other(format!("bluetoothctl: {exit}")));
    }
    if wait_for_power(on, || query_bluez_controller().map(|(powered, _)| powered)) {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "BlueZ did not report power {arg}"
        )))
    }
}

/// Scan for nearby Bluetooth devices for `timeout_secs` seconds and return the
/// deduplicated, sorted device list.
pub fn scan(timeout_secs: u64) -> io::Result<Vec<BluetoothDevice>> {
    let secs = timeout_secs.clamp(2, 15);
    // `bluetoothctl --timeout N scan on` exits automatically after N seconds.
    let _ = run_btctl_command(
        &["--timeout", &secs.to_string(), "scan", "on"],
        Duration::from_secs(secs) + COMMAND_TIMEOUT,
    );
    Ok(list_devices())
}

/// List known (discovered, paired, and connected) Bluetooth devices without
/// starting a new scan.
pub fn list_devices() -> Vec<BluetoothDevice> {
    let Ok(all_out) = run_btctl(&["devices"]) else {
        return Vec::new();
    };
    let paired_out = run_btctl(&["devices", "Paired"]).unwrap_or_default();
    let connected_out = run_btctl(&["devices", "Connected"]).unwrap_or_default();
    let trusted_out = run_btctl(&["devices", "Trusted"]).unwrap_or_default();

    let mut devices = parse_device_lists(&all_out, &paired_out, &connected_out, &trusted_out);

    // Enrich with `info <MAC>` when the BlueZ version does not support
    // `devices Paired` / `devices Connected` subcommands or for RSSI.
    for dev in &mut devices {
        if let Ok(info) = run_btctl(&["info", &dev.mac]) {
            apply_device_info(dev, &info);
        }
    }
    sort_devices(&mut devices);
    devices
}

/// Try paired or trusted BlueZ devices in known-device order until one connects.
/// Returns `None` if already connected or if there are no candidates, and the
/// last error if every candidate fails.
pub fn auto_connect_preferred() -> Option<io::Result<BluetoothDevice>> {
    if !query_bluez_controller().is_some_and(|(powered, _)| powered) {
        return None;
    }
    try_preferred_devices(list_devices(), connect)
}

fn try_preferred_devices(
    devices: Vec<BluetoothDevice>,
    mut connect: impl FnMut(&str) -> io::Result<()>,
) -> Option<io::Result<BluetoothDevice>> {
    if devices.iter().any(|device| device.connected) {
        return None;
    }
    let mut last_error = None;
    for mut device in devices.into_iter().filter(|d| d.paired || d.trusted) {
        match connect(&device.mac) {
            Ok(()) => {
                device.connected = true;
                return Some(Ok(device));
            }
            Err(error) => last_error = Some(error),
        }
    }
    last_error.map(Err)
}

/// Pair (with optional PIN/passkey), trust, and connect to a Bluetooth device.
///
/// - Pass `pin = None` on the first attempt; if the remote device asks for a
///   PIN or passkey, this returns [`PairOutcome::PinRequired`] so the UI can
///   prompt the user with an on-screen keyboard.
/// - Pass `pin = Some("0000")` (or user-entered code) to answer a PIN/passkey
///   prompt.
/// - Pass `confirm_passkey = true` to auto-confirm SSP numeric comparison
///   prompts (`Confirm passkey XXXXXX (yes/no):`).
pub fn pair_and_connect(mac: &str, pin: Option<&str>, confirm_passkey: bool) -> PairOutcome {
    if !is_valid_mac(mac) {
        return PairOutcome::Failed(format!("invalid MAC address: {mac}"));
    }
    let clean_pin = match pin {
        Some(p) => match sanitize_pin(p) {
            Some(clean) => Some(clean),
            None => return PairOutcome::Failed("invalid PIN format".to_string()),
        },
        None => None,
    };

    // If already paired, skip straight to trust + connect.
    if let Ok(info) = run_btctl(&["info", mac]) {
        if info.contains("Paired: yes") {
            let _ = run_btctl(&["trust", mac]);
            return match connect(mac) {
                Ok(()) => PairOutcome::PairedAndConnected,
                Err(e) => PairOutcome::PairedNotConnected(e.to_string()),
            };
        }
    }

    let pair_res = run_interactive_pair(mac, clean_pin.as_deref(), confirm_passkey);
    match pair_res {
        PairOutcome::PairedAndConnected => {
            let _ = run_btctl(&["trust", mac]);
            match connect(mac) {
                Ok(()) => PairOutcome::PairedAndConnected,
                Err(e) => PairOutcome::PairedNotConnected(e.to_string()),
            }
        }
        other => other,
    }
}

/// Connect to an already-paired Bluetooth device.
pub fn connect(mac: &str) -> io::Result<()> {
    if !is_valid_mac(mac) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid MAC address",
        ));
    }
    let _ = run_btctl(&["trust", mac]);
    let (_, out) = run_btctl_command(&["connect", mac], CONNECT_TIMEOUT)?;
    if out.contains("Connection successful") || out.contains("AlreadyConnected") {
        Ok(())
    } else {
        let msg = extract_bt_error(&out).unwrap_or_else(|| "connection failed".to_string());
        Err(io::Error::other(msg))
    }
}

/// Disconnect a connected Bluetooth device.
pub fn disconnect(mac: &str) -> io::Result<()> {
    if !is_valid_mac(mac) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid MAC address",
        ));
    }
    let out = run_btctl(&["disconnect", mac])?;
    if out.contains("Successful disconnected")
        || out.contains("NotConnected")
        || !out.contains("Failed")
    {
        Ok(())
    } else {
        let msg = extract_bt_error(&out).unwrap_or_else(|| "disconnect failed".to_string());
        Err(io::Error::other(msg))
    }
}

/// Remove (unpair / forget) a Bluetooth device.
pub fn remove(mac: &str) -> io::Result<()> {
    if !is_valid_mac(mac) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid MAC address",
        ));
    }
    let out = run_btctl(&["remove", mac])?;
    if out.contains("Device has been removed") || !out.contains("Failed") {
        Ok(())
    } else {
        let msg = extract_bt_error(&out).unwrap_or_else(|| "remove failed".to_string());
        Err(io::Error::other(msg))
    }
}

/// Run an interactive `bluetoothctl` session to drive `agent KeyboardDisplay`
/// and handle PIN / Passkey / SSP confirmation prompts.
fn run_interactive_pair(mac: &str, pin: Option<&str>, confirm_passkey: bool) -> PairOutcome {
    let mut child = match Command::new("bluetoothctl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return PairOutcome::Failed(format!("bluetoothctl unavailable: {e}")),
    };

    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return PairOutcome::Failed("failed to open bluetoothctl stdin".to_string());
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return PairOutcome::Failed("failed to open bluetoothctl stdout".to_string());
    };

    // Send agent registration and pair command.
    let init_cmds = format!("agent KeyboardDisplay\ndefault-agent\npair {mac}\n");
    if stdin.write_all(init_cmds.as_bytes()).is_err() || stdin.flush().is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return PairOutcome::Failed("failed to send pair command".to_string());
    }

    // Read stdout chunks on a helper thread so we can enforce a hard timeout.
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 512];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            let chunk = strip_ansi(&String::from_utf8_lossy(&buf[..n]));
            if tx.send(chunk).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(18);
    let mut accumulated = String::new();
    let mut pin_sent = false;
    let mut confirm_sent = false;

    let outcome = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break PairOutcome::Failed("pairing timed out".to_string());
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(250))) {
            Ok(chunk) => {
                accumulated.push_str(&chunk);
                match classify_pair_transcript(&accumulated, mac) {
                    TranscriptEvent::Pending => {}
                    TranscriptEvent::Paired => break PairOutcome::PairedAndConnected,
                    TranscriptEvent::PinPrompt(prompt) => {
                        if let Some(code) = pin {
                            if !pin_sent {
                                pin_sent = true;
                                let _ = writeln!(stdin, "{code}");
                                let _ = stdin.flush();
                                accumulated.clear();
                            }
                        } else {
                            break PairOutcome::PinRequired {
                                mac: mac.to_string(),
                                prompt,
                            };
                        }
                    }
                    TranscriptEvent::ConfirmPasskey(passkey) => {
                        if confirm_passkey {
                            if !confirm_sent {
                                confirm_sent = true;
                                let _ = writeln!(stdin, "yes");
                                let _ = stdin.flush();
                                accumulated.clear();
                            }
                        } else {
                            break PairOutcome::ConfirmPasskey {
                                mac: mac.to_string(),
                                passkey,
                            };
                        }
                    }
                    TranscriptEvent::AuthFailed(msg) => {
                        break PairOutcome::PinRequired {
                            mac: mac.to_string(),
                            prompt: msg,
                        };
                    }
                    TranscriptEvent::Error(msg) => break PairOutcome::Failed(msg),
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break PairOutcome::Failed(
                    extract_bt_error(&accumulated)
                        .unwrap_or_else(|| "bluetoothctl exited unexpectedly".to_string()),
                );
            }
        }
    };

    let _ = writeln!(stdin, "quit");
    let _ = stdin.flush();
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    outcome
}

#[derive(Debug, PartialEq, Eq)]
enum TranscriptEvent {
    Pending,
    Paired,
    PinPrompt(String),
    ConfirmPasskey(String),
    AuthFailed(String),
    Error(String),
}

/// Classify accumulated `bluetoothctl` interactive output during pairing.
fn classify_pair_transcript(text: &str, _mac: &str) -> TranscriptEvent {
    let lower = text.to_ascii_lowercase();
    if lower.contains("pairing successful") || lower.contains("alreadyexists") {
        return TranscriptEvent::Paired;
    }
    if lower.contains("authenticationfailed")
        || lower.contains("authenticationrejected")
        || lower.contains("authenticationcanceled")
    {
        return TranscriptEvent::AuthFailed("PIN/Passkey authentication failed".to_string());
    }
    if let Some(passkey) = extract_confirm_passkey(text) {
        return TranscriptEvent::ConfirmPasskey(passkey);
    }
    if lower.contains("enter pin code")
        || lower.contains("enter passkey")
        || lower.contains("request pin code")
        || lower.contains("request passkey")
    {
        let prompt = text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("Enter PIN code")
            .trim()
            .to_string();
        return TranscriptEvent::PinPrompt(prompt);
    }
    if lower.contains("failed to pair") || lower.contains("not available") {
        let msg = extract_bt_error(text).unwrap_or_else(|| "pairing failed".to_string());
        return TranscriptEvent::Error(msg);
    }
    TranscriptEvent::Pending
}

/// Extract the 6-digit passkey from `Confirm passkey 123456 (yes/no):`.
fn extract_confirm_passkey(text: &str) -> Option<String> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(pos) = lower.find("confirm passkey") {
            let rest = &line[pos + "confirm passkey".len()..];
            for tok in rest.split_whitespace() {
                let digits: String = tok.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.len() >= 4 {
                    return Some(digits);
                }
            }
        }
    }
    None
}

fn run_btctl(args: &[&str]) -> io::Result<String> {
    let (exit, clean) = run_btctl_command(args, COMMAND_TIMEOUT)?;
    if exit.success() || !clean.trim().is_empty() {
        Ok(clean)
    } else {
        Err(io::Error::other(format!("bluetoothctl failed: {exit}")))
    }
}

fn run_btctl_command(args: &[&str], timeout: Duration) -> io::Result<(ExitStatus, String)> {
    let mut command = Command::new("bluetoothctl");
    command.args(args);
    let (status, output) = run_command(command, timeout, true)?;
    Ok((status, strip_ansi(&output)))
}

fn run_command(
    mut command: Command,
    timeout: Duration,
    capture_stderr: bool,
) -> io::Result<(ExitStatus, String)> {
    const MAX_OUTPUT: u64 = 1024 * 1024;
    let (reader, writer) = io::pipe()?;
    let stderr = if capture_stderr {
        writer.try_clone()?.into()
    } else {
        Stdio::null()
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(stderr)
        .spawn()?;
    drop(command);

    // Drain the pipe while the process is running, even if it fills the pipe.
    let (tx, rx) = mpsc::channel();
    let read = std::thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let result = reader
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + timeout;
    let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "Bluetooth command timed out");
    let result = (|| {
        read?;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if let Some(status) = child.try_wait()? {
                let bytes = rx.recv_timeout(remaining).map_err(|error| match error {
                    mpsc::RecvTimeoutError::Timeout => timed_out(),
                    mpsc::RecvTimeoutError::Disconnected => {
                        io::Error::other("Bluetooth output reader stopped")
                    }
                })??;
                if bytes.len() as u64 > MAX_OUTPUT {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Bluetooth command output exceeded its limit",
                    ));
                }
                return Ok((status, String::from_utf8_lossy(&bytes).into_owned()));
            }
            if remaining.is_zero() {
                return Err(timed_out());
            }
            std::thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn query_bluez_controller() -> Option<(bool, bool)> {
    let (exit, out) = run_btctl_command(&["show"], STATUS_TIMEOUT).ok()?;
    if exit.success() {
        parse_controller_show(&out)
    } else {
        None
    }
}

fn wait_for_power(on: bool, mut query: impl FnMut() -> Option<bool>) -> bool {
    wait_for_power_for(on, 15, Duration::from_millis(200), &mut query)
}

fn wait_for_power_for(
    on: bool,
    attempts: usize,
    interval: Duration,
    mut query: impl FnMut() -> Option<bool>,
) -> bool {
    for attempt in 0..attempts {
        if attempt > 0 {
            std::thread::sleep(interval);
        }
        if query() == Some(on) {
            return true;
        }
    }
    false
}

const KINDLE_BT_SERVICE: &str = "com.lab126.btfd";

fn query_kindle_bt_powered() -> Option<bool> {
    // Prefer the daemon's status over its enable setting when both exist.
    let deadline = Instant::now() + KINDLE_STATUS_TIMEOUT;
    for prop in ["BTstate", "BTstatus", "BTenable", "enable", "power"] {
        for value_type in ["-i", "-s"] {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let mut command = Command::new("lipc-get-prop");
            command.args([value_type, KINDLE_BT_SERVICE, prop]);
            let (status, value) = run_command(command, remaining, false).ok()?;
            if status.success() {
                match value.trim().to_ascii_lowercase().as_str() {
                    "1" | "true" | "yes" | "on" | "enabled" => return Some(true),
                    "0" | "false" | "no" | "off" | "disabled" => return Some(false),
                    _ => {}
                }
            }
        }
    }
    None
}

fn set_kindle_bt_powered(on: bool) -> io::Result<()> {
    let val = if on { "1" } else { "0" };
    // KO2 `com.lab126.btfd` `BTenable` is a string (`-s`, i.e. `int = false`) formatted
    // as `<enableBT>:<audiosrcMajor>` (e.g. `"1:1"` to enable, `"0:1"` to tear down the
    // active operating mode, falling back to `"0:0"` / `"1:0"`).
    let active_mode = crate::powerd::get_prop(KINDLE_BT_SERVICE, "currentBTOperatingMode", true)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&m| m > 0)
        .unwrap_or(1);
    let primary_pair = format!("{val}:{active_mode}");
    let fallback_pair = format!("{val}:0");
    let mut write_error = None;
    let mut accepted = false;
    for (prop, value, as_int) in [
        ("BTenable", primary_pair.as_str(), false),
        ("BTenable", fallback_pair.as_str(), false),
        ("BTenable", val, true),
        ("enable", val, true),
        ("power", val, true),
        ("BTstatus", val, true),
    ] {
        match crate::powerd::set_prop(KINDLE_BT_SERVICE, prop, value, as_int) {
            Ok(()) => {
                accepted = true;
                // Kindle btfd can take ~4–10s while btd starts/stops before BTstate updates.
                if wait_for_power_for(on, 60, Duration::from_millis(250), query_kindle_bt_powered) {
                    return Ok(());
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::NotFound
                ) =>
            {
                return Err(error);
            }
            Err(error) => write_error = Some(error),
        }
    }
    if accepted {
        Err(io::Error::other(
            "Kindle btfd did not report the requested power state",
        ))
    } else {
        Err(write_error.unwrap_or_else(|| io::Error::other("Kindle btfd power write failed")))
    }
}

/// Strip ANSI escape sequences emitted by interactive `bluetoothctl`.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                for nc in chars.by_ref() {
                    if nc.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Parse `bluetoothctl show` output into `(powered, discovering)`.
pub fn parse_controller_show(output: &str) -> Option<(bool, bool)> {
    if output.contains("No default controller available") {
        return None;
    }
    let mut saw_controller = false;
    let mut powered = None;
    let mut discovering = false;
    for line in output.lines() {
        let t = line.trim();
        if t.starts_with("Controller ") {
            saw_controller = true;
        } else if let Some(v) = t.strip_prefix("Powered:") {
            let value = v.trim();
            powered = if value.eq_ignore_ascii_case("yes") {
                Some(true)
            } else if value.eq_ignore_ascii_case("no") {
                Some(false)
            } else {
                None
            };
        } else if let Some(v) = t.strip_prefix("Discovering:") {
            discovering = v.trim().eq_ignore_ascii_case("yes");
        }
    }
    saw_controller.then_some((powered?, discovering))
}

/// Parse `Device AA:BB:CC:DD:EE:FF Name` lines from `bluetoothctl devices`.
fn parse_device_lines(output: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in output.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(mac) = parts.next() else {
            continue;
        };
        if !is_valid_mac(mac) {
            continue;
        }
        let mac_upper = mac.to_ascii_uppercase();
        let name = parts
            .next()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(&mac_upper)
            .to_string();
        out.push((mac_upper, name));
    }
    out
}

/// Combine `devices`, `devices Paired`, `devices Connected`, and `devices Trusted` outputs.
pub fn parse_device_lists(
    all_out: &str,
    paired_out: &str,
    connected_out: &str,
    trusted_out: &str,
) -> Vec<BluetoothDevice> {
    let paired: HashSet<String> = parse_device_lines(paired_out)
        .into_iter()
        .map(|(m, _)| m)
        .collect();
    let connected: HashSet<String> = parse_device_lines(connected_out)
        .into_iter()
        .map(|(m, _)| m)
        .collect();
    let trusted: HashSet<String> = parse_device_lines(trusted_out)
        .into_iter()
        .map(|(m, _)| m)
        .collect();

    let mut by_mac: HashMap<String, BluetoothDevice> = HashMap::new();
    for (mac, name) in parse_device_lines(all_out)
        .into_iter()
        .chain(parse_device_lines(paired_out))
        .chain(parse_device_lines(connected_out))
    {
        let entry = by_mac
            .entry(mac.clone())
            .or_insert_with(|| BluetoothDevice {
                mac: mac.clone(),
                name: name.clone(),
                paired: false,
                trusted: false,
                connected: false,
                rssi: None,
            });
        if entry.name == entry.mac && name != mac {
            entry.name = name;
        }
        entry.paired |= paired.contains(&mac);
        entry.connected |= connected.contains(&mac);
        entry.trusted |= trusted.contains(&mac);
    }

    let mut list: Vec<BluetoothDevice> = by_mac.into_values().collect();
    sort_devices(&mut list);
    list
}

/// Merge detailed fields from `bluetoothctl info <MAC>` into a [`BluetoothDevice`].
pub fn apply_device_info(dev: &mut BluetoothDevice, info: &str) {
    for line in info.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("Alias:").or_else(|| t.strip_prefix("Name:")) {
            let v = v.trim();
            if !v.is_empty() && (dev.name == dev.mac || t.starts_with("Alias:")) {
                dev.name = v.to_string();
            }
        } else if let Some(v) = t.strip_prefix("Paired:") {
            dev.paired = v.trim().eq_ignore_ascii_case("yes");
        } else if let Some(v) = t.strip_prefix("Trusted:") {
            dev.trusted = v.trim().eq_ignore_ascii_case("yes");
        } else if let Some(v) = t.strip_prefix("Connected:") {
            dev.connected = v.trim().eq_ignore_ascii_case("yes");
        } else if let Some(v) = t.strip_prefix("RSSI:") {
            // Format may be `-58` or `0xffffffc6 (-58)`.
            if let Some(paren_start) = v.find('(') {
                let inner = v[paren_start + 1..].trim_end_matches(')').trim();
                if let Ok(dbm) = inner.parse::<i32>() {
                    dev.rssi = Some(dbm);
                }
            } else if let Ok(dbm) = v.trim().parse::<i32>() {
                dev.rssi = Some(dbm);
            }
        }
    }
}

fn sort_devices(devices: &mut [BluetoothDevice]) {
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.paired.cmp(&a.paired))
            .then_with(|| {
                let a_named = a.name != a.mac;
                let b_named = b.name != b.mac;
                b_named.cmp(&a_named)
            })
            .then_with(|| b.rssi.unwrap_or(-120).cmp(&a.rssi.unwrap_or(-120)))
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn extract_bt_error(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .rev()
        .find(|l| l.contains("Failed") || l.contains("Error") || l.contains("not available"))
        .map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_late_power_readback() {
        let mut reads = 0;
        assert!(wait_for_power(true, || {
            reads += 1;
            match reads {
                1 => None,
                2..=14 => Some(false),
                _ => Some(true),
            }
        }));
        assert_eq!(reads, 15);
    }

    #[test]
    fn validates_mac_and_pin_strictly() {
        assert!(is_valid_mac("AA:BB:CC:DD:EE:FF"));
        assert!(is_valid_mac("01:23:45:67:89:ab"));
        assert!(!is_valid_mac("AA:BB:CC:DD:EE"));
        assert!(!is_valid_mac("AA:BB:CC:DD:EE:GG"));
        assert!(!is_valid_mac("AA:BB:CC:DD:EE:FF; rm -rf /"));

        assert_eq!(sanitize_pin("0000"), Some("0000".to_string()));
        assert_eq!(sanitize_pin(" 123456 "), Some("123456".to_string()));
        assert_eq!(sanitize_pin(""), None);
        assert_eq!(sanitize_pin("1234\nquit"), None);
        assert_eq!(sanitize_pin("12345678901234567"), None);
    }

    #[test]
    fn parses_controller_show_output() {
        let sample = "\
Controller 11:22:33:44:55:66 (public)
\tName: Kindle
\tPowered: yes
\tDiscoverable: no
\tDiscovering: yes
";
        assert_eq!(parse_controller_show(sample), Some((true, true)));
        assert_eq!(
            parse_controller_show("No default controller available\n"),
            None
        );
        assert_eq!(
            parse_controller_show("Controller 11:22:33:44:55:66 (public)\n"),
            None
        );
        assert_eq!(
            parse_controller_show("Controller 11:22:33:44:55:66\nPowered: unknown\n"),
            None
        );
    }

    #[test]
    fn parses_and_sorts_device_lists_and_info() {
        let all = "\
Device 11:22:33:44:55:66 8BitDo Micro
Device AA:BB:CC:DD:EE:FF Page Turner
Device 99:88:77:66:55:44 99:88:77:66:55:44
";
        let paired = "Device AA:BB:CC:DD:EE:FF Page Turner\n";
        let connected = "Device AA:BB:CC:DD:EE:FF Page Turner\n";
        let trusted = "Device AA:BB:CC:DD:EE:FF Page Turner\n";

        let mut list = parse_device_lists(all, paired, connected, trusted);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].mac, "AA:BB:CC:DD:EE:FF");
        assert!(list[0].connected && list[0].paired && list[0].trusted);
        assert_eq!(list[1].mac, "11:22:33:44:55:66");
        assert_eq!(list[2].mac, "99:88:77:66:55:44");

        let info = "\
Device 11:22:33:44:55:66 (public)
\tName: 8BitDo Micro
\tAlias: 8BitDo Micro Gamepad
\tPaired: yes
\tTrusted: yes
\tConnected: no
\tRSSI: 0xffffffc6 (-58)
";
        apply_device_info(&mut list[1], info);
        assert_eq!(list[1].name, "8BitDo Micro Gamepad");
        assert!(list[1].paired);
        assert_eq!(list[1].rssi, Some(-58));
    }

    #[test]
    fn auto_connect_falls_back_until_a_candidate_connects() {
        let devices = reconnect_devices();
        let mut attempted = Vec::new();
        let connected = try_preferred_devices(devices.clone(), |mac| {
            attempted.push(mac.to_string());
            if mac == devices[1].mac {
                Ok(())
            } else {
                Err(io::Error::other("device unavailable"))
            }
        })
        .unwrap()
        .unwrap();
        assert_eq!(
            attempted,
            [devices[0].mac.as_str(), devices[1].mac.as_str()]
        );
        assert_eq!(connected.mac, devices[1].mac);
        assert!(connected.connected);
    }

    #[test]
    fn auto_connect_returns_the_last_error() {
        let devices = reconnect_devices();
        let error = try_preferred_devices(devices.clone(), |mac| {
            Err(io::Error::other(mac.to_string()))
        })
        .unwrap()
        .unwrap_err();
        assert_eq!(error.to_string(), devices[2].mac);
    }

    #[test]
    fn auto_connect_skips_if_connected_or_no_devices_are_preferred() {
        let mut devices = reconnect_devices();
        devices[0].connected = true;
        assert!(try_preferred_devices(devices.clone(), |_| panic!("already connected")).is_none());
        assert!(try_preferred_devices(devices.split_off(3), |_| panic!("not preferred")).is_none());
    }

    fn reconnect_devices() -> Vec<BluetoothDevice> {
        let paired = "Device 11:22:33:44:55:66 First\n";
        let trusted = "Device AA:BB:CC:DD:EE:FF Second\nDevice AA:BB:CC:DD:EE:00 Third\n";
        let all = format!("{paired}{trusted}Device 99:88:77:66:55:44 Unpaired\n");
        parse_device_lists(&all, paired, "", trusted)
    }

    #[test]
    fn bluetooth_command_times_out_and_collects_both_output_streams() {
        let mut command = Command::new("sh");
        command.args(["-c", "printf stdout; printf stderr >&2; exit 7"]);
        let (status, output) = run_command(command, Duration::from_secs(2), true).unwrap();
        assert_eq!(status.code(), Some(7));
        assert_eq!(output, "stdoutstderr");

        let mut command = Command::new("sleep");
        command.arg("60");
        let error = run_command(command, Duration::from_millis(20), false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn classifies_interactive_pairing_prompts() {
        assert_eq!(
            classify_pair_transcript(
                "Request PIN code\n[agent] Enter PIN code:",
                "AA:BB:CC:DD:EE:FF"
            ),
            TranscriptEvent::PinPrompt("[agent] Enter PIN code:".to_string())
        );
        assert_eq!(
            classify_pair_transcript(
                "[agent] Confirm passkey 482910 (yes/no):",
                "AA:BB:CC:DD:EE:FF"
            ),
            TranscriptEvent::ConfirmPasskey("482910".to_string())
        );
        assert_eq!(
            classify_pair_transcript("Pairing successful\n", "AA:BB:CC:DD:EE:FF"),
            TranscriptEvent::Paired
        );
        assert_eq!(
            classify_pair_transcript(
                "Failed to pair: org.bluez.Error.AuthenticationFailed",
                "AA:BB:CC:DD:EE:FF"
            ),
            TranscriptEvent::AuthFailed("PIN/Passkey authentication failed".to_string())
        );
    }

    #[test]
    fn strips_ansi_escape_codes() {
        let raw = "\x1b[0;94m[bluetooth]#\x1b[0m Device AA:BB:CC:DD:EE:FF Turner\r\n";
        assert_eq!(
            strip_ansi(raw),
            "[bluetooth]# Device AA:BB:CC:DD:EE:FF Turner\n"
        );
    }
}
