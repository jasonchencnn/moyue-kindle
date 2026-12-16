// SPDX-License-Identifier: AGPL-3.0-or-later
//! Gravity orientation of e-ink devices that have an accelerometer.
//!
//! The Kindle Oasis 1/2/3, the Scribe and the Kobo Libra 2 turn their kernel
//! framebuffer when the device is rotated. Aristotle draws with its own
//! software rotation and keeps the kernel rotation at the startup value so
//! the touchscreen transform never goes out of step (see
//! [`crate::framebuffer::Framebuffer::ensure_rotate`]), so it reads the
//! physical orientation here instead of following `fb0`.
//!
//! A sample comes from the cheapest source that answers:
//!
//! 1. a sysfs `orientation` node, when the kernel exposes one;
//! 2. the `fb0` `var.rotate` drift the caller read *before* forcing the
//!    startup rotation back ([`orientation_from_rotate`]): this is how the
//!    Oasis follows the accelerometer;
//! 3. `lipc-get-prop com.lab126.winmgr orientation` on Kindles.
//!
//! The mapping and the debounce are pure and tested on the host. Every file
//! and subprocess read is optional: on a device without a gravity sensor,
//! [`Sensors::read`] returns `None` and the caller keeps its current
//! rotation. Nothing here panics.
//!
//! The Kindle letters are the ones `winmgr` prints: `U` (portrait), `D`
//! (upside-down portrait), `L` (landscape left) and `R` (landscape right).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aristotle_screen::Orientation;

/// How long a new reading must hold before it is adopted. The device is
/// still while a sample is taken, so this only filters the turn itself.
pub const SETTLE: Duration = Duration::from_millis(500);

/// The most orientation nodes probed at startup.
const MAX_NODES: usize = 8;
/// How deep [`collect_nodes`] looks under a sysfs directory.
const MAX_DEPTH: usize = 3;
/// The longest wait for `lipc-get-prop`, which must not hold the UI loop.
#[cfg(target_os = "linux")]
const LIPC_TIMEOUT: Duration = Duration::from_millis(250);
/// More than this from `winmgr` is not an orientation.
#[cfg(target_os = "linux")]
const MAX_LIPC_OUTPUT: usize = 64;

/// Parse an orientation reported by a sysfs node or `winmgr`.
///
/// Accepts the Kindle letters (`U`, `D`, `L`, `R`), the words some drivers
/// use (`portrait`, `landscape-left`, …) and the quarter-turn index `0..=3`
/// in [`Orientation`] order (`0` portrait, `1` upside-down portrait, `2`
/// landscape left, `3` landscape right).
pub fn parse_orientation(text: &str) -> Option<Orientation> {
    let text = text.trim();
    match text.to_ascii_uppercase().as_str() {
        "U" | "UP" | "PORTRAIT" | "0" => Some(Orientation::Portrait),
        "D" | "DOWN" | "PORTRAIT_INVERTED" | "INVERTED" | "1" => {
            Some(Orientation::PortraitInverted)
        }
        "L" | "LEFT" | "LANDSCAPE_LEFT" | "LANDSCAPE-LEFT" | "LANDSCAPE_LEFT_UP" | "2" => {
            Some(Orientation::LandscapeLeft)
        }
        "R" | "RIGHT" | "LANDSCAPE_RIGHT" | "LANDSCAPE-RIGHT" | "LANDSCAPE" | "3" => {
            Some(Orientation::LandscapeRight)
        }
        _ => None,
    }
}

/// Map the drift of the kernel framebuffer rotation back to the physical
/// orientation.
///
/// `startup` is `var.rotate` captured when the app opened `fb0` (the
/// digitizer-aligned value); `current` is what the driver reports now, before
/// [`crate::framebuffer::Framebuffer::ensure_rotate`] forces it back. One
/// quarter turn clockwise in `var.rotate` is one quarter turn clockwise of
/// the device, which is [`Orientation::LandscapeRight`].
pub fn orientation_from_rotate(startup: u32, current: u32) -> Orientation {
    match current.wrapping_sub(startup) & 3 {
        0 => Orientation::Portrait,
        1 => Orientation::LandscapeRight,
        2 => Orientation::PortraitInverted,
        _ => Orientation::LandscapeLeft,
    }
}

/// Holds a reading until it has been stable for [`SETTLE`], so a wobble or a
/// single bad sample does not turn the screen.
///
/// The first sample is adopted at once: when the reader has just selected
/// `Orientation::Auto` (or woken up), waiting half a second would leave the
/// old rotation on the panel for no reason.
#[derive(Clone, Copy, Debug, Default)]
pub struct Debounce {
    settle: Duration,
    stable: Option<Orientation>,
    candidate: Option<Orientation>,
    since: Option<Instant>,
}

impl Debounce {
    /// A debounce that settles after [`SETTLE`].
    pub fn new() -> Self {
        Self::with_settle(SETTLE)
    }

    /// A debounce with another hold, for tests and callers with other needs.
    pub const fn with_settle(settle: Duration) -> Self {
        Self {
            settle,
            stable: None,
            candidate: None,
            since: None,
        }
    }

    /// The last adopted orientation, if any.
    pub const fn stable(&self) -> Option<Orientation> {
        self.stable
    }

    /// Whether a new reading is currently being debounced (waiting to settle).
    pub const fn has_candidate(&self) -> bool {
        self.candidate.is_some()
    }

    /// Replace the stable reading. With `None` the next sample is adopted at
    /// once (the reader has just selected `Auto` or woken up); with `Some`
    /// that orientation stays current and a different reading waits for the
    /// hold like any other turn.
    pub fn reset(&mut self, stable: Option<Orientation>) {
        self.stable = stable;
        self.candidate = None;
        self.since = None;
    }

    /// Feed one sample. Returns the orientation to adopt now, and `None`
    /// while the reading has not settled. An unknown sample (`None`) leaves
    /// the last stable orientation alone.
    pub fn update(&mut self, sample: Option<Orientation>, now: Instant) -> Option<Orientation> {
        let sample = sample?;
        match self.stable {
            None => {
                self.stable = Some(sample);
                self.candidate = None;
                self.since = None;
                Some(sample)
            }
            Some(stable) if stable == sample => {
                self.candidate = None;
                self.since = None;
                None
            }
            Some(_) => {
                if self.candidate != Some(sample) {
                    self.candidate = Some(sample);
                    self.since = Some(now);
                } else if self
                    .since
                    .is_some_and(|since| now.saturating_duration_since(since) >= self.settle)
                {
                    self.stable = Some(sample);
                    self.candidate = None;
                    self.since = None;
                    return Some(sample);
                }
                None
            }
        }
    }
}

/// The gravity sources a device exposes, probed once.
///
/// [`Sensors::read`] is cheap: a sysfs read, or one bounded subprocess when
/// sysfs has nothing. It never blocks longer than [`LIPC_TIMEOUT`].
#[derive(Clone, Debug, Default)]
pub struct Sensors {
    /// sysfs `orientation` nodes, cheapest to read, nearest first.
    nodes: Vec<PathBuf>,
    /// Whether `fb0` has ever shown a rotate drift. From then on the kernel
    /// itself follows gravity, and a missing drift means the device has not
    /// turned: `lipc-get-prop` is not spawned.
    fb_rotate_seen: bool,
    /// Whether `lipc-get-prop` may be asked (Kindle firmware).
    lipc: bool,
}

impl Sensors {
    /// Probe the device once for its gravity sources.
    pub fn new() -> Self {
        Self {
            nodes: orientation_nodes(),
            fb_rotate_seen: false,
            lipc: cfg!(target_os = "linux"),
        }
    }

    /// Whether any gravity source was found or has produced a reading.
    pub fn available(&self) -> bool {
        self.lipc || self.fb_rotate_seen || !self.nodes.is_empty()
    }

    /// Read one sample.
    ///
    /// `fb_rotate` is `(startup, current)` when the caller found the kernel
    /// rotation away from its startup value. It must be read *before* the
    /// kernel rotation is forced back, so that the physical orientation is
    /// known without ever leaving the display and touch out of step.
    pub fn read(&mut self, fb_rotate: Option<(u32, u32)>) -> Option<Orientation> {
        for path in &self.nodes {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Some(orientation) = parse_orientation(&text) {
                    return Some(orientation);
                }
            }
        }
        if let Some((startup, current)) = fb_rotate {
            self.fb_rotate_seen = true;
            return Some(orientation_from_rotate(startup, current));
        }
        if self.fb_rotate_seen {
            // The kernel follows gravity: without a drift the device is
            // still where it was. Spawning `lipc-get-prop` every second
            // would be wasted work.
            return None;
        }
        if self.lipc {
            let sample = lipc_orientation();
            if sample.is_none() {
                // `com.lab126.winmgr` is stopped (e.g. under GUI takeover) or
                // `lipc-get-prop` is unavailable. Cache unavailability so we do
                // not fork/exec `lipc-get-prop` repeatedly on every poll.
                self.lipc = false;
            }
            return sample;
        }
        None
    }
}

/// Read the device's own sysfs/LIPC orientation now.
///
/// Callers that hold `fb0` should prefer [`Sensors::read`] with its rotate
/// drift: it also works where `winmgr` has no orientation property.
pub fn read_orientation() -> Option<Orientation> {
    Sensors::new().read(None)
}

/// Bounded probes for a kernel that publishes the gravity orientation.
///
/// i.MX accelerometers on Kindle and Kobo boards live under
/// `/sys/devices/platform/imx-i2c*`; sensor drivers that expose the position
/// directly do so under `/sys/class/input` or `/sys/bus/i2c/devices`.
fn orientation_nodes() -> Vec<PathBuf> {
    const NAMES: &[&str] = &["orientation", "accel_orientation"];
    let mut nodes = Vec::new();
    for dir in ["/sys/class/input", "/sys/bus/i2c/devices"] {
        collect_nodes(Path::new(dir), 0, NAMES, &mut nodes);
        if nodes.len() >= MAX_NODES {
            return nodes;
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/devices/platform") {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("imx-i2c") {
                collect_nodes(&entry.path(), 0, NAMES, &mut nodes);
                if nodes.len() >= MAX_NODES {
                    break;
                }
            }
        }
    }
    nodes.truncate(MAX_NODES);
    nodes
}

/// Collect `orientation` files under `dir`, up to [`MAX_NODES`] and
/// [`MAX_DEPTH`]. Missing and unreadable directories are skipped.
fn collect_nodes(dir: &Path, depth: usize, names: &[&str], out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_NODES || depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // `metadata` follows the symlinks in `/sys/class` and `/sys/bus`.
        let Ok(kind) = std::fs::metadata(&path) else {
            continue;
        };
        if kind.is_dir() {
            collect_nodes(&path, depth + 1, names, out);
            if out.len() >= MAX_NODES {
                return;
            }
        } else if kind.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| names.contains(&name))
        {
            out.push(path);
        }
    }
}

/// Ask Kindle's window manager for the screen orientation.
///
/// Bounded with `libc::poll` on the child's stdout pipe (zero busy-wait loops)
/// so a stuck LIPC daemon can never hold the UI loop; a missing command
/// (host, Kobo) or stopped `winmgr` answers `None` at once.
#[cfg(target_os = "linux")]
fn lipc_orientation() -> Option<Orientation> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::process::{Command, Stdio};

    let mut child = Command::new("lipc-get-prop")
        .args(["com.lab126.winmgr", "orientation"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let fd = stdout.as_raw_fd();
    let deadline = Instant::now() + LIPC_TIMEOUT;
    let mut output = Vec::new();
    let mut buf = [0u8; MAX_LIPC_OUTPUT + 1];
    loop {
        let now = Instant::now();
        if now >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .clamp(1, i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` points to a valid `libc::pollfd` of length 1 and `fd`
        // is an open pipe descriptor owned by `stdout` for the duration of this call.
        let rc = unsafe { libc::poll(&mut pfd, 1, rem_ms) };
        if rc == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                output.extend_from_slice(&buf[..n]);
                if output.len() > MAX_LIPC_OUTPUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let status = match child.try_wait() {
        Ok(Some(status)) => status,
        _ => {
            let _ = child.kill();
            child.wait().ok()?
        }
    };
    if !status.success() {
        return None;
    }
    let text = String::from_utf8(output).ok()?;
    parse_orientation(text.trim_matches(['"', '\'', '\n', '\r', ' ']))
}

#[cfg(not(target_os = "linux"))]
fn lipc_orientation() -> Option<Orientation> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    #[test]
    fn parses_the_kindle_letters_and_words() {
        assert_eq!(parse_orientation("U\n"), Some(Orientation::Portrait));
        assert_eq!(parse_orientation("D"), Some(Orientation::PortraitInverted));
        assert_eq!(parse_orientation("l"), Some(Orientation::LandscapeLeft));
        assert_eq!(
            parse_orientation("right"),
            Some(Orientation::LandscapeRight)
        );
        assert_eq!(
            parse_orientation("landscape-left"),
            Some(Orientation::LandscapeLeft)
        );
        assert_eq!(parse_orientation("0"), Some(Orientation::Portrait));
        assert_eq!(parse_orientation("1"), Some(Orientation::PortraitInverted));
        assert_eq!(parse_orientation("2"), Some(Orientation::LandscapeLeft));
        assert_eq!(parse_orientation("3"), Some(Orientation::LandscapeRight));
        assert_eq!(parse_orientation(""), None);
        assert_eq!(parse_orientation("sideways"), None);
    }

    #[test]
    fn rotate_drift_maps_every_quarter_turn() {
        for startup in 0..4 {
            assert_eq!(
                orientation_from_rotate(startup, startup),
                Orientation::Portrait
            );
            assert_eq!(
                orientation_from_rotate(startup, (startup + 1) % 4),
                Orientation::LandscapeRight
            );
            assert_eq!(
                orientation_from_rotate(startup, (startup + 2) % 4),
                Orientation::PortraitInverted
            );
            assert_eq!(
                orientation_from_rotate(startup, (startup + 3) % 4),
                Orientation::LandscapeLeft
            );
        }
        // Wrapping must not read as a negative drift.
        assert_eq!(orientation_from_rotate(3, 0), Orientation::LandscapeRight);
    }

    #[test]
    fn first_sample_is_adopted_at_once() {
        let mut debounce = Debounce::new();
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeRight), after(0)),
            Some(Orientation::LandscapeRight)
        );
        assert_eq!(debounce.stable(), Some(Orientation::LandscapeRight));
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeRight), after(1000)),
            None
        );
    }

    #[test]
    fn a_new_reading_waits_for_the_hold() {
        let mut debounce = Debounce::with_settle(Duration::from_millis(500));
        assert_eq!(
            debounce.update(Some(Orientation::Portrait), after(0)),
            Some(Orientation::Portrait)
        );
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeLeft), after(100)),
            None,
            "the first turned reading is not adopted yet"
        );
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeLeft), after(450)),
            None
        );
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeLeft), after(600)),
            Some(Orientation::LandscapeLeft),
            "held for 500 ms: adopt"
        );
        assert_eq!(debounce.stable(), Some(Orientation::LandscapeLeft));
    }

    #[test]
    fn a_wobble_does_not_turn_the_screen() {
        let mut debounce = Debounce::with_settle(Duration::from_millis(500));
        debounce.update(Some(Orientation::Portrait), after(0));
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeRight), after(100)),
            None
        );
        assert_eq!(
            debounce.update(Some(Orientation::Portrait), after(300)),
            None,
            "back to the stable reading: drop the candidate"
        );
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeRight), after(700)),
            None,
            "the hold starts again from this reading"
        );
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeRight), after(1300)),
            Some(Orientation::LandscapeRight)
        );
    }

    #[test]
    fn unknown_samples_leave_the_stable_reading_alone() {
        let mut debounce = Debounce::with_settle(Duration::from_millis(500));
        debounce.update(Some(Orientation::Portrait), after(0));
        assert_eq!(debounce.update(None, after(600)), None);
        assert_eq!(debounce.stable(), Some(Orientation::Portrait));
    }

    #[test]
    fn reset_can_seed_or_forget_the_stable_reading() {
        let mut debounce = Debounce::with_settle(Duration::from_millis(500));
        debounce.update(Some(Orientation::Portrait), after(0));
        // A turn after a wake (the caller already adopted it) waits its hold.
        debounce.reset(Some(Orientation::PortraitInverted));
        assert_eq!(debounce.stable(), Some(Orientation::PortraitInverted));
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeLeft), after(10)),
            None
        );
        assert_eq!(
            debounce.update(Some(Orientation::LandscapeLeft), after(600)),
            Some(Orientation::LandscapeLeft)
        );
        // With nothing stable, the next sample is adopted at once.
        debounce.reset(None);
        assert_eq!(
            debounce.update(Some(Orientation::Portrait), after(700)),
            Some(Orientation::Portrait)
        );
    }

    #[test]
    fn sensors_prefer_the_kernel_rotate_drift() {
        // No sysfs node and no LIPC on the host: the drift is the source.
        let mut sensors = Sensors {
            nodes: Vec::new(),
            fb_rotate_seen: false,
            lipc: false,
        };
        assert_eq!(sensors.read(Some((3, 2))), Some(Orientation::LandscapeLeft));
        assert!(sensors.fb_rotate_seen);
        assert_eq!(
            sensors.read(None),
            None,
            "once the kernel has shown a drift, no drift means no turn"
        );
    }

    #[test]
    fn sensors_without_a_source_never_panic() {
        let mut sensors = Sensors {
            nodes: vec![PathBuf::from("/nonexistent/aristotle/orientation")],
            fb_rotate_seen: false,
            lipc: false,
        };
        assert_eq!(sensors.read(None), None);
        assert_eq!(sensors.read(Some((0, 0))), Some(Orientation::Portrait));
    }

    #[test]
    fn sensors_cache_lipc_unavailability_after_first_miss() {
        let mut sensors = Sensors {
            nodes: Vec::new(),
            fb_rotate_seen: false,
            lipc: true,
        };
        assert!(sensors.available());
        // On host / when winmgr is stopped, lipc_orientation() returns None and
        // disables further lipc probes immediately.
        assert_eq!(sensors.read(None), None);
        assert!(!sensors.lipc);
        assert!(!sensors.available());
    }
}
