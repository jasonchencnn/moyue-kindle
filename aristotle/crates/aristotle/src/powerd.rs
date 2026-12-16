// SPDX-License-Identifier: AGPL-3.0-or-later
//! Follow stock powerd by default; ARISTOTLE_POWERD=0 selects the fallback.
//!
//! Successful takeover unloads blanket's screensaver and releases preventScreenSaver.
//! Firmware readiness checks still apply to the power button.
//! powerd's `goingToScreenSaver` (power button, cover, its idle timer, or
//! our own timer pressing the button through `powerButton`) makes the app
//! save and draw its screensaver card; powerd then suspends the CPU a minute
//! later with the card on the panel. `outOfScreenSaver` (the button again)
//! brings the screen back. Touch does not wake managed sleep.
//!
//! The app's "sleep after" setting can exceed powerd's own idle timer (T1,
//! 600 s on our unit [dev]), so the app restarts T1 after touches (at most
//! once a minute) and every five minutes while awake, and presses the
//! button itself when its own time is up. "Never" keeps restarting T1.
//!
//! When powerd does not react, the app falls back to its own screensaver without suspend.
//! A touch wakes that fallback; managed sleep supplies KAF readiness after takeover.
//! Firmware drive_mode_state=1 means off, not a USB-network suspend blocker.
//!
//! powerd only acts on the power button when something answers for the
//! framework (FIX-108). The stock framework answers until a takeover stops
//! it, a few seconds after the app starts; the KAF shim takes over then, and
//! the app looks for it at most once every two seconds.

use std::os::fd::RawFd;
use std::time::{Duration, Instant};

use aristotle_hal::powerd::{self as hal, Lipc, PowerEvent, PowerEvents};
use aristotle_hal::screensaver::Screensaver;

use crate::perf;

/// How long to wait for `goingToScreenSaver` after pressing the button for
/// our own timer.
const SLEEP_WAIT: Duration = Duration::from_secs(5);
/// T1 restarts: after a touch at most this often...
const PING_TOUCHED: Duration = Duration::from_secs(60);
/// ... and at least this often while awake (T1 is 600 s on our unit).
const PING_ALWAYS: Duration = Duration::from_secs(300);
/// How often the framework's KAF source is checked during startup takeover (FIX-108).
const KAF_CHECK_STARTUP: Duration = Duration::from_secs(2);
/// After the startup takeover window (or once the shim has taken over),
/// check at this steady interval while awake (aligned with `PING_ALWAYS`).
const KAF_CHECK_STEADY: Duration = Duration::from_secs(300);
/// Startup window during which the stock framework may still be shutting down.
const KAF_STARTUP_WINDOW: Duration = Duration::from_secs(30);
/// Backoff delays for retrying managed screensaver acquisition after a startup
/// race with `cvm` shutdown, so the session does not stay locked in
/// `preventScreenSaver=1` (no CPU suspend).
const MANAGED_RETRY_BACKOFF: &[Duration] = &[
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(30),
];
/// Backoff delays for re-prompting powerd when an idle sleep missed the initial
/// `goingToScreenSaver` window and fell into soft-sleep without suspend.
const SOFT_SLEEP_RETRY_BACKOFF: &[Duration] = &[
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// Bounded retry schedule backed by a static backoff table.
#[derive(Debug)]
struct RetrySchedule {
    delays: &'static [Duration],
    attempt: usize,
    at: Instant,
}

impl RetrySchedule {
    fn new(now: Instant, delays: &'static [Duration]) -> Self {
        Self {
            delays,
            attempt: 0,
            at: now + delays[0],
        }
    }

    /// Returns `true` when the next retry is due. Call [`advance`](Self::advance)
    /// afterwards to schedule the following attempt or exhaust the schedule.
    fn is_due(&self, now: Instant) -> bool {
        now >= self.at
    }

    /// Advance to the next backoff delay; returns `false` when exhausted.
    fn advance(&mut self, now: Instant) -> bool {
        self.attempt += 1;
        if let Some(&delay) = self.delays.get(self.attempt) {
            self.at = now + delay;
            true
        } else {
            false
        }
    }
}

/// The next check for the framework's KAF source.
///
/// powerd asks lipcd whether the framework is up before it acts on the power
/// button. The original framework answers that until it stops: a takeover
/// kills it ten to thirteen seconds after the app starts, and then nothing
/// answers any more, so powerd ignores the button (FIX-108). The check
/// starts the shim that takes the answer over.
///
/// To avoid waking the CPU every 2 seconds for the entire reading session,
/// the check backs off to [`KAF_CHECK_STEADY`] once the shim has taken over
/// or after [`KAF_STARTUP_WINDOW`] elapses.
#[derive(Debug)]
struct KafCheck {
    /// When the check was initialized.
    started_at: Instant,
    /// Whether the KAF shim has already taken over.
    taken_over: bool,
    /// When the next check is due.
    at: Instant,
}

impl KafCheck {
    /// The first check is due one startup interval from now.
    fn new(now: Instant) -> Self {
        Self {
            started_at: now,
            taken_over: false,
            at: now + KAF_CHECK_STARTUP,
        }
    }

    fn interval(&self, now: Instant) -> Duration {
        if self.taken_over || now.duration_since(self.started_at) >= KAF_STARTUP_WINDOW {
            KAF_CHECK_STEADY
        } else {
            KAF_CHECK_STARTUP
        }
    }

    /// Record that the KAF shim took over and switch to the steady interval.
    fn mark_taken_over(&mut self, now: Instant) {
        self.taken_over = true;
        self.at = now + KAF_CHECK_STEADY;
    }

    /// Whether the check is due now, and advance the next deadline.
    fn due(&mut self, now: Instant) -> bool {
        if now < self.at {
            return false;
        }
        self.at = now + self.interval(now);
        true
    }
}

/// What the loop should do after [`Sleep::tick`].
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// Show the screensaver without powerd (it did not react).
    Sleep,
}

pub struct Sleep {
    events: Option<PowerEvents>,
    lipc: Lipc,
    /// Restores stock screensaver state on every exit path.
    screensaver: Option<Screensaver>,
    last_ping: Instant,
    touched: bool,
    /// The button pressed for our own timer, waiting for powerd.
    asked_at: Option<Instant>,
    /// Number of times `powerButton` was retried for the current sleep request.
    asked_retries: u8,
    /// The screensaver on the panel is powerd's (it will suspend).
    powerd_asleep: bool,
    /// After a wake powerd did not confirm: check its state then.
    check_at: Option<Instant>,
    resync_sent: bool,
    /// The next check for the framework's KAF source.
    kaf: KafCheck,
    /// Bounded retry schedule when managed screensaver acquisition failed at startup.
    managed_retry: Option<RetrySchedule>,
    /// Bounded retry schedule to hand off soft-sleep back to powerd for `mem` suspend.
    soft_sleep_retry: Option<RetrySchedule>,
}

impl Sleep {
    /// Follow powerd unless explicitly disabled; if managed sleep acquisition
    /// fails (for example on older firmware or while the stock framework is
    /// still shutting down), log and fall back gracefully instead of aborting
    /// startup.
    /// ARISTOTLE_POWERD=0 retains the non-suspending screensaver fallback.
    pub fn start() -> std::io::Result<Sleep> {
        let wanted = enabled(std::env::var_os("ARISTOTLE_POWERD").as_deref());
        let now = Instant::now();
        let (events, screensaver, managed_retry) = if wanted {
            match PowerEvents::listen() {
                Ok(events) => match Screensaver::acquire(true) {
                    Ok(screensaver) => {
                        perf!("sleep: following powerd's events");
                        (Some(events), Some(screensaver), None)
                    }
                    Err(error) => {
                        drop(events);
                        eprintln!(
                            "aristotle: managed screensaver acquire failed ({error}); scheduling retry and falling back temporarily"
                        );
                        let fallback = match Screensaver::acquire(false) {
                            Ok(screensaver) => Some(screensaver),
                            Err(fallback_err) => {
                                eprintln!(
                                    "aristotle: fallback screensaver acquire failed ({fallback_err}); continuing unmanaged"
                                );
                                None
                            }
                        };
                        (
                            None,
                            fallback,
                            Some(RetrySchedule::new(now, MANAGED_RETRY_BACKOFF)),
                        )
                    }
                },
                Err(error) => {
                    eprintln!(
                        "aristotle: powerd event listener unavailable ({error}); scheduling retry and falling back temporarily"
                    );
                    let fallback = match Screensaver::acquire(false) {
                        Ok(screensaver) => Some(screensaver),
                        Err(fallback_err) => {
                            eprintln!(
                                "aristotle: fallback screensaver acquire failed ({fallback_err}); continuing unmanaged"
                            );
                            None
                        }
                    };
                    (
                        None,
                        fallback,
                        Some(RetrySchedule::new(now, MANAGED_RETRY_BACKOFF)),
                    )
                }
            }
        } else {
            eprintln!(
                "aristotle: ARISTOTLE_POWERD=0 disables CPU suspend; touch wakes the fallback"
            );
            (None, Screensaver::acquire(false).ok(), None)
        };
        Ok(Sleep {
            events,
            lipc: Lipc::start(),
            screensaver,
            // Restart T1 on the first tick. (Early in a boot the monotonic
            // clock may be below PING_ALWAYS.)
            last_ping: now.checked_sub(PING_ALWAYS).unwrap_or(now),
            touched: false,
            asked_at: None,
            asked_retries: 0,
            powerd_asleep: false,
            check_at: None,
            resync_sent: false,
            kaf: KafCheck::new(now),
            managed_retry,
            soft_sleep_retry: None,
        })
    }

    /// A Sleep for the host preview: no powerd, nothing changed.
    pub fn none() -> Sleep {
        let now = Instant::now();
        Sleep {
            events: None,
            lipc: Lipc::start(),
            screensaver: None,
            last_ping: now,
            touched: false,
            asked_at: None,
            asked_retries: 0,
            powerd_asleep: false,
            check_at: None,
            resync_sent: false,
            kaf: KafCheck::new(now),
            managed_retry: None,
            soft_sleep_retry: None,
        }
    }

    /// Whether powerd owns sleep (and so the frontlight around it).
    pub fn managed(&self) -> bool {
        self.events.is_some()
    }

    /// powerd's frontlight intensity (`0..=24`) when it owns sleep: the
    /// light the reader starts with, on powerd's own scale.
    pub fn light(&self) -> Option<u32> {
        if !self.managed() {
            return None;
        }
        hal::light_intensity().ok()
    }

    /// Hand the reader's light step to powerd when it owns sleep. powerd
    /// ramps the light off and back on around its screensaver to its own
    /// intensity; one it does not know (we set the hardware directly) made
    /// it ramp to 0 on wake and fight the app's own off/on (H-008).
    pub fn set_light(&self, step: u32) {
        if self.managed() {
            self.lipc.set_light_intensity(step);
        }
    }

    /// The descriptor to poll with the touchscreen.
    pub fn fd(&self) -> Option<RawFd> {
        self.events.as_ref().map(|e| e.fd())
    }

    /// powerd's events since the last call.
    pub fn events(&self) -> Vec<PowerEvent> {
        self.events.as_ref().map(|e| e.drain()).unwrap_or_default()
    }

    /// Whether the button was pressed for our timer and powerd has not
    /// answered yet.
    pub fn sleep_pending(&self) -> bool {
        self.asked_at.is_some()
    }

    /// A touch while awake.
    pub fn touched(&mut self) {
        self.touched = true;
    }

    /// Our own idle time is up. True: show the screensaver now (no powerd);
    /// false: wait for `goingToScreenSaver`.
    pub fn request_sleep(&mut self, now: Instant) -> bool {
        if !self.managed() {
            return true;
        }
        if self.asked_at.is_none() {
            perf!("sleep: idle time up, pressing powerd's button");
            self.lipc.power_button();
            self.asked_at = Some(now);
            self.asked_retries = 0;
        }
        false
    }

    /// The screensaver is on the panel; `by_powerd` when powerd put it
    /// there.
    pub fn asleep(&mut self, by_powerd: bool) {
        self.resync_sent = false;
        self.powerd_asleep = by_powerd;
        self.asked_at = None;
        self.asked_retries = 0;
        let now = Instant::now();
        self.soft_sleep_retry = if !by_powerd && self.managed() {
            Some(RetrySchedule::new(now, SOFT_SLEEP_RETRY_BACKOFF))
        } else {
            None
        };
        // Ensure the KAF shim is alive once before suspend so the power button
        // wakes the device cleanly without periodic timer wakeups while asleep.
        if self.managed() {
            self.ensure_kaf(now);
        }
    }

    /// powerd went to its screensaver over one of ours: it may suspend now.
    pub fn powerd_took_over(&mut self) {
        self.powerd_asleep = true;
        self.soft_sleep_retry = None;
    }

    /// Touch wakes only the non-suspending fallback.
    pub fn touch_asleep(&mut self, _now: Instant) -> bool {
        !self.powerd_asleep
    }

    /// The screen is back; `by_powerd` after `outOfScreenSaver`.
    pub fn awake(&mut self, by_powerd: bool, now: Instant) {
        if self.powerd_asleep && !by_powerd {
            // powerd may still be in its screensaver and suspend us.
            self.check_at = Some(now + Duration::from_millis(2500));
        }
        self.powerd_asleep = false;
        self.asked_at = None;
        self.asked_retries = 0;
        self.soft_sleep_retry = None;
        self.touched = true;
    }

    /// powerd is about to suspend while the app is awake: it missed a wake.
    pub fn resync(&mut self) {
        if self.resync_sent {
            return;
        }
        self.resync_sent = true;
        perf!("sleep: powerd wants to suspend while awake; pressing its button");
        self.lipc.power_button();
    }

    /// Set warm frontlight step (`0..=24`) via powerd on dual-tone models.
    pub fn set_warmth(&self, step: u32) {
        self.lipc.set_warmth_intensity(step);
    }

    /// Enable or disable ambient-light auto-brightness via powerd.
    pub fn set_auto_brightness(&self, on: bool) {
        self.lipc.set_auto_brightness(on);
    }

    /// Defer kernel suspend by `seconds` while powerd is in `readyToSuspend`,
    /// keeping both Bluetooth (`btfd`) and Wi-Fi (`wifid`) awake for online TTS.
    pub fn defer_suspend(&self, seconds: u32) {
        if self.managed() {
            self.lipc.defer_suspend(seconds);
        }
    }

    /// Work due now: restarting powerd's idle timer while awake, retrying
    /// managed sleep acquisition after a startup race, and handing off
    /// soft-sleep back to powerd when a `goingToScreenSaver` window was missed.
    pub fn tick(&mut self, now: Instant, asleep: bool) -> Action {
        if !self.managed() {
            if !asleep && self.managed_retry.as_ref().is_some_and(|r| r.is_due(now)) {
                self.try_acquire_managed(now);
            }
            return Action::None;
        }
        // While asleep under powerd we do not wake on a timer; `asleep()`
        // ensures KAF once before suspend. If we fell into soft-sleep because
        // `goingToScreenSaver` missed the 5 s window, retry handing off to
        // powerd on a bounded backoff so the device still reaches `mem` suspend.
        if asleep {
            if !self.powerd_asleep
                && self
                    .soft_sleep_retry
                    .as_ref()
                    .is_some_and(|r| r.is_due(now))
            {
                self.ensure_kaf(now);
                perf!("sleep: retrying powerButton from soft-sleep to enter powerd suspend");
                self.lipc.power_button();
                if let Some(retry) = self.soft_sleep_retry.as_mut() {
                    if !retry.advance(now) {
                        self.soft_sleep_retry = None;
                    }
                }
            }
            return Action::None;
        }
        if self.kaf.due(now) {
            self.ensure_kaf(now);
        }
        if self
            .asked_at
            .is_some_and(|t| now.duration_since(t) >= SLEEP_WAIT)
        {
            if self.asked_retries == 0 {
                // Ensure the KAF shim is up and retry once before falling back
                // to non-suspending soft-sleep.
                self.asked_retries = 1;
                self.asked_at = Some(now);
                self.ensure_kaf(now);
                perf!("sleep: powerd missed 5s window; ensuring KAF and retrying powerButton");
                self.lipc.power_button();
                return Action::None;
            }
            self.asked_at = None;
            self.asked_retries = 0;
            perf!("sleep: powerd ignored the button; screensaver without suspend");
            return Action::Sleep;
        }
        if self.check_at.is_some_and(|t| now >= t) {
            self.check_at = None;
            match hal::state() {
                Ok(s) if s != "active" => {
                    perf!("sleep: powerd still in state {s}; pressing its button");
                    self.lipc.power_button();
                }
                _ => {}
            }
        }
        let since = now.duration_since(self.last_ping);
        if (self.touched && since >= PING_TOUCHED) || since >= PING_ALWAYS {
            self.lipc.touch_idle_timer();
            self.last_ping = now;
            self.touched = false;
        }
        Action::None
    }

    /// Retry upgrading from temporary `preventScreenSaver=1` fallback to
    /// powerd-managed sleep (which allows kernel `mem` suspend).
    fn try_acquire_managed(&mut self, now: Instant) {
        if let Some(mut fallback) = self.screensaver.take() {
            fallback.restore();
        }
        match PowerEvents::listen() {
            Ok(events) => match Screensaver::acquire(true) {
                Ok(screensaver) => {
                    self.events = Some(events);
                    self.screensaver = Some(screensaver);
                    self.managed_retry = None;
                    self.kaf = KafCheck::new(now);
                    self.last_ping = now;
                    eprintln!(
                        "aristotle: managed screensaver acquired on retry; CPU suspend enabled"
                    );
                    perf!("sleep: following powerd's events (acquired on retry)");
                    return;
                }
                Err(error) => {
                    drop(events);
                    eprintln!("aristotle: managed screensaver retry failed ({error})");
                }
            },
            Err(error) => {
                eprintln!("aristotle: powerd event listener retry failed ({error})");
            }
        }
        self.screensaver = Screensaver::acquire(false).ok();
        if let Some(retry) = self.managed_retry.as_mut() {
            if !retry.advance(now) {
                eprintln!(
                    "aristotle: managed screensaver retries exhausted; staying in fallback no-suspend mode"
                );
                self.managed_retry = None;
            }
        }
    }

    /// The next time [`tick`](Self::tick) has work.
    pub fn deadline(&self, asleep: bool) -> Option<Instant> {
        if !self.managed() {
            return if asleep {
                None
            } else {
                self.managed_retry.as_ref().map(|r| r.at)
            };
        }
        if asleep {
            return if !self.powerd_asleep {
                self.soft_sleep_retry.as_ref().map(|r| r.at)
            } else {
                None
            };
        }
        let kaf = self.kaf.at;
        let ping = self.last_ping
            + if self.touched {
                PING_TOUCHED
            } else {
                PING_ALWAYS
            };
        [
            self.asked_at.map(|t| t + SLEEP_WAIT),
            self.check_at,
            Some(ping),
            Some(kaf),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Make sure the framework's KAF source is there.
    ///
    /// The original framework answers until it stops, a few seconds after a
    /// takeover; the shim takes the answer over then, and takes it back if
    /// it dies (FIX-108).
    fn ensure_kaf(&mut self, now: Instant) {
        let Some(screensaver) = self.screensaver.as_mut() else {
            return;
        };
        match screensaver.ensure_framework() {
            Ok(true) => {
                self.kaf.mark_taken_over(now);
                perf!("sleep: the KAF shim took over for the framework");
            }
            Ok(false) => {}
            Err(error) => eprintln!("aristotle: the KAF shim: {error}"),
        }
    }

    /// Give the screensaver back to the stock system: blanket's module, and
    /// `preventScreenSaver` as it was.
    pub fn restore(&mut self) {
        self.events.take();
        self.lipc.shutdown();
        if let Some(state) = &mut self.screensaver {
            state.restore();
        }
    }
}

impl Drop for Sleep {
    fn drop(&mut self) {
        self.restore();
    }
}

fn enabled(value: Option<&std::ffi::OsStr>) -> bool {
    value != Some(std::ffi::OsStr::new("0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_sleep_is_default_with_an_explicit_zero_opt_out() {
        assert!(enabled(None));
        assert!(enabled(Some(std::ffi::OsStr::new("1"))));
        assert!(!enabled(Some(std::ffi::OsStr::new("0"))));
    }

    #[test]
    fn the_kaf_check_waits_two_seconds_then_backs_off() {
        let start = Instant::now();
        let mut check = KafCheck::new(start);
        assert!(!check.due(start));
        assert!(!check.due(start + Duration::from_millis(1999)));
        assert!(check.due(start + Duration::from_secs(2)));
        // Not again right away: the loop does not wake up for it more often.
        assert!(!check.due(start + Duration::from_secs(2)));
        assert!(check.due(start + Duration::from_secs(4)));
        // Once the shim takes over, it backs off to the steady 5-minute interval.
        check.mark_taken_over(start + Duration::from_secs(4));
        assert!(!check.due(start + Duration::from_secs(60)));
        assert!(check.due(start + Duration::from_secs(304)));
    }

    #[test]
    fn kaf_check_backs_off_after_startup_window_even_without_takeover() {
        let start = Instant::now();
        let mut check = KafCheck::new(start);
        let after_window = start + KAF_STARTUP_WINDOW;
        assert!(check.due(after_window));
        // Next check should be KAF_CHECK_STEADY (300s) later, not 2s.
        assert!(!check.due(after_window + Duration::from_secs(60)));
        assert!(check.due(after_window + KAF_CHECK_STEADY));
    }

    #[test]
    fn retry_schedule_backs_off_and_exhausts() {
        let start = Instant::now();
        let mut sched = RetrySchedule::new(start, MANAGED_RETRY_BACKOFF);
        assert!(!sched.is_due(start + Duration::from_secs(1)));
        let mut t = start + Duration::from_secs(2);
        assert!(sched.is_due(t));
        for &delay in &MANAGED_RETRY_BACKOFF[1..] {
            assert!(sched.advance(t));
            assert!(!sched.is_due(t + delay - Duration::from_millis(1)));
            t += delay;
            assert!(sched.is_due(t));
        }
        assert!(!sched.advance(t));
    }

    #[test]
    fn soft_sleep_retry_schedule_is_bounded() {
        let start = Instant::now();
        let mut sched = RetrySchedule::new(start, SOFT_SLEEP_RETRY_BACKOFF);
        let mut t = start + Duration::from_secs(15);
        assert!(sched.is_due(t));
        assert!(sched.advance(t));
        t += Duration::from_secs(30);
        assert!(sched.is_due(t));
        assert!(sched.advance(t));
        t += Duration::from_secs(60);
        assert!(sched.is_due(t));
        assert!(!sched.advance(t));
    }
}
