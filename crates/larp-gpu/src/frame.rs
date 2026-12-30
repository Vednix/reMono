//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);
/// Final spin-wait margin before a frame-wait deadline (`1.5 ms`), absorbing
/// Windows `sleep()` timer overshoot (~0.5–1.5 ms) for smooth 30/40/60 FPS cap
/// frame pacing.
const SPIN_MARGIN: Duration = Duration::from_micros(1500);
/// Loading screen / main menu frame cap (`8 ms` = 125 FPS) before gameplay
/// begins (`LARP_MENU_CAP_FPS=0` disables), preventing 600–970 FPS menu spins
/// and driver pipeline-creation race faults inside `Present`.
const LOADING_FRAME: Duration = Duration::from_millis(8);

/// Holds the presenting thread to [`LOADING_FRAME`] (125 FPS) while still in
/// the loading screen / main menu before gameplay begins. Zero cost once in
/// gameplay.
pub(crate) fn pace_loading() {
    if crate::overlay::perf::in_gameplay() {
        return;
    }
    static CAP_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*CAP_ON.get_or_init(|| {
        !std::env::var("LARP_MENU_CAP_FPS")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false"))
    }) {
        return;
    }
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(left) = last.and_then(|at| LOADING_FRAME.checked_sub(at.elapsed())).filter(|d| !d.is_zero()) {
        std::thread::sleep(left);
    }
    *last = Some(Instant::now());
}

/// Adaptive even-frame pacer for Intel XeSS FG (`LARP_XEFG_EVEN_PACE=0` opts
/// out): spaces title frames so the GPU stays just un-behind (max +4% interval
/// cap, 30-frame recovery), smoothing generated-picture cadence without adding
/// latency.
static XEFG_PRESENT_WAITED_US: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_xefg_present_wait(us: u64) {
    XEFG_PRESENT_WAITED_US.fetch_add(us, Ordering::Relaxed);
}

struct EvenPacer {
    due: Instant,
    let_go: Instant,
    held: Duration,
    full: Duration,
    waited_us: u64,
    behind: bool,
    alike: u32,
}

static EVEN_PACER: Mutex<Option<EvenPacer>> = Mutex::new(None);

fn xefg_even_pace_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::enabled_by_default("LARP_XEFG_EVEN_PACE"))
}

fn even_interval(held: Duration, behind: bool, alike: u32) -> Duration {
    held.mul_f64(match (behind, alike) {
        (true, 0..20) => 1.005,
        (true, _) => 1.015,
        (false, 0..30) => 0.9995,
        (false, _) => 0.996,
    })
}

fn pace_xefg_even(now: Instant, floor: Duration, waited_us: u64) -> Duration {
    const BEHIND_US: u64 = 1_000;
    const MOST: f64 = 1.04;
    let mut guard = EVEN_PACER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut even) = guard.take() else {
        *guard = Some(EvenPacer {
            due: now + floor,
            let_go: now,
            held: floor,
            full: floor,
            waited_us,
            behind: false,
            alike: 0,
        });
        return Duration::ZERO;
    };
    let delta_us = waited_us.saturating_sub(even.waited_us);
    let behind = delta_us >= BEHIND_US;
    let alike = if behind == even.behind { even.alike.saturating_add(1) } else { 1 };
    let actual = now.saturating_duration_since(even.let_go);
    if !actual.is_zero() && actual < Duration::from_millis(250) {
        even.full = even.full.mul_f64(0.95) + actual.mul_f64(0.05);
    }
    let next_held = even_interval(even.held.max(floor), behind, alike)
        .clamp(floor, even.full.mul_f64(MOST).max(floor));
    let target = (even.let_go + next_held).max(now);
    let wait = target.saturating_duration_since(now).min(Duration::from_millis(40));
    even.due = now + wait;
    even.let_go = even.due;
    even.held = next_held;
    even.waited_us = waited_us;
    even.behind = behind;
    even.alike = alike;
    *guard = Some(even);
    wait
}

/// Splits a wait duration into `(coarse_sleep, spin_tail)`: sleeps up to
/// [`SPIN_MARGIN`] before the deadline and spins the remaining tail.
fn sleep_spin_split(wait: Duration) -> (Duration, Duration) {
    if wait.is_zero() {
        return (Duration::ZERO, Duration::ZERO);
    }
    if wait > SPIN_MARGIN {
        (wait - SPIN_MARGIN, SPIN_MARGIN)
    } else {
        (Duration::ZERO, wait)
    }
}

/// Hybrid sleep + `SPIN_MARGIN` spin tail wait; returns immediately when
/// `wait` is zero.
fn sleep_then_spin(wait: Duration) {
    if wait.is_zero() {
        return;
    }
    let Some(deadline) = Instant::now().checked_add(wait) else {
        return;
    };
    let (coarse, _) = sleep_spin_split(wait);
    if !coarse.is_zero() {
        std::thread::sleep(coarse);
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

struct Clock {
    start: Instant,
    interval: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);
/// Live `frame_rate` override from F10 (`larp_hle::settings::asking`, issue #219):
/// `(interval_us, until_frame)`. When the title commits a live `frame_rate` change,
/// its `frame_settings_apply_display_q` reads the previous value and calls
/// `SetFrameIntervalX` with the stale interval right before committing the new
/// block. Applying the new interval immediately and correcting any stale
/// `SetFrameIntervalX` during that commit window eliminates the 1-change lag.
static LIVE_OVERRIDE_US: AtomicU64 = AtomicU64::new(0);
static LIVE_OVERRIDE_UNTIL: AtomicU64 = AtomicU64::new(0);
/// Player's configured frame cap above 30 FPS (`< 33_333 us`), used by
/// `LARP_MENU_FPS_UNLOCK` (default on) so opening the map/pause menu keeps
/// the player's target rate instead of dropping back to 30 FPS.
static USER_CAP_US: AtomicU64 = AtomicU64::new(0);

fn menu_fps_unlock_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        crate::remono_enabled_by_default("LARP_REMONO_MENU_FPS_UNLOCK", Some("LARP_MENU_FPS_UNLOCK"))
    })
}

/// Applies a live `frame_rate` cap from the layer's F10 settings menu immediately
/// and shields the clock against the title's stale `SetFrameIntervalX` calls
/// emitted during the same settings commit (#219).
pub fn apply_live_fps(fps: Option<u32>) {
    let Some(fps) = fps.filter(|&f| f > 0) else {
        LIVE_OVERRIDE_US.store(0, Ordering::Relaxed);
        LIVE_OVERRIDE_UNTIL.store(0, Ordering::Relaxed);
        USER_CAP_US.store(0, Ordering::Relaxed);
        return;
    };
    let us = (1_000_000u64 + u64::from(fps) / 2) / u64::from(fps);
    let until = FRAME.load(Ordering::Relaxed).saturating_add(4);
    LIVE_OVERRIDE_US.store(us, Ordering::Relaxed);
    LIVE_OVERRIDE_UNTIL.store(until, Ordering::Release);
    if us < 33_333 {
        USER_CAP_US.store(us, Ordering::Relaxed);
    } else {
        USER_CAP_US.store(0, Ordering::Relaxed);
    }
    let interval = Duration::from_micros(us);
    tracing::info!(fps, ?interval, "frame interval: applied live frame_rate setting");
    set_clock_interval(interval);
}

/// The frame cap in frames a second: the interval the title set (or the live
/// F10 override), for the F9 limiter reading.
pub(crate) fn cap_fps() -> Option<f32> {
    let live = LIVE_OVERRIDE_US.load(Ordering::Relaxed);
    let interval = if live != 0 {
        Duration::from_micros(live)
    } else {
        clock().as_ref()?.interval
    };
    (!interval.is_zero()).then(|| 1.0 / interval.as_secs_f32())
}

fn set_clock_interval(interval: Duration) {
    // A new interval starts from now, after the last tick handed out.
    let first = LAST
        .iter()
        .map(|t| t.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    *clock() = Some(Clock {
        start: Instant::now(),
        interval,
        first,
    });
}

fn effective_interval_us_for(
    asked_us: u32,
    override_us: u64,
    override_active: bool,
    user_cap_us: u64,
    in_gameplay: bool,
    menu_unlock: bool,
) -> (Duration, bool) {
    if override_us != 0 && override_active {
        return (Duration::from_micros(override_us), false);
    }
    let clear_override = override_us != 0;
    if menu_unlock && in_gameplay && asked_us == 33_333 && (1..33_333).contains(&user_cap_us) {
        return (Duration::from_micros(user_cap_us), clear_override);
    }
    let dur = match asked_us {
        0 => SIXTIETH,
        us => Duration::from_micros(u64::from(us)),
    };
    (dur, clear_override)
}

fn effective_interval_us(asked_us: u32) -> Duration {
    let override_us = LIVE_OVERRIDE_US.load(Ordering::Relaxed);
    let override_active = override_us != 0 && FRAME.load(Ordering::Relaxed) <= LIVE_OVERRIDE_UNTIL.load(Ordering::Acquire);
    let (dur, clear_override) = effective_interval_us_for(
        asked_us,
        override_us,
        override_active,
        USER_CAP_US.load(Ordering::Relaxed),
        crate::overlay::perf::in_gameplay(),
        menu_fps_unlock_enabled(),
    );
    if clear_override {
        LIVE_OVERRIDE_US.store(0, Ordering::Relaxed);
    }
    dur
}

fn clock() -> std::sync::MutexGuard<'static, Option<Clock>> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let interval = effective_interval_us(length);
    if interval.as_micros() < 33_333 && length != 33_333 && length != 0 {
        USER_CAP_US.store(interval.as_micros() as u64, Ordering::Relaxed);
    }
    tracing::info!(?interval, asked_us = length, "frame interval: asked by the title");
    set_clock_interval(interval);
    S_OK
}

/// The clock's interval now (a sixtieth before the title set one).
fn clock_interval() -> Duration {
    clock().as_ref().map_or(SIXTIETH, |c| c.interval)
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Frames begun so far (frame waits that ended).
#[inline(always)]
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

/// The next tick after now and after the last one a wait for `kind` ended
/// on (an event happens once per tick: a wait woken a little early must not
/// let the next one end on the same tick), and how long until it.
fn next_tick(kind: u32) -> (u64, Duration) {
    let mut clock = clock();
    let c = clock.get_or_insert_with(|| Clock {
        start: Instant::now(),
        interval: SIXTIETH,
        first: 0,
    });
    let elapsed = c.start.elapsed().as_nanos();
    let interval = c.interval.as_nanos().max(1);
    let tick =
        (c.first + (elapsed / interval + 1) as u64).max(last(kind).load(Ordering::Relaxed) + 1);
    let at = u128::from(tick - c.first) * interval;
    (
        tick,
        Duration::from_nanos(at.saturating_sub(elapsed) as u64),
    )
}

/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    larp_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let (mut tick, mut wait) = next_tick(kind);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    // A poll: its time is up before the clock's next tick can come.
    let _timed = crate::framewaits::call(if limit < clock_interval() {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    // A blocking wait for an event that has happened since the last wait
    // for it ended (a frame took longer than a tick) ends at once, on the
    // tick that passed: sleeping on to the next one cost 17 ms of every
    // 730 ms frame (one run: "2.0 frame waits sleeping 16.8 ms"). Polls (a
    // time-out shorter than a tick) answer as before.
    if limit >= wait
        && tick > last(kind).load(Ordering::Relaxed) + 1
    {
        tick -= 1;
        wait = Duration::ZERO;
    }
    // Under Intel XeSS FG: enforce the shown-FPS cap (`clock_interval * shown_each`)
    // and apply `PacingMode::Even` (max +4% cap, 30-frame recovery) on the flip/origin
    // pace so generated pictures arrive evenly without GPU clock dips.
    let xefg_shown = crate::xefg::shown_each();
    if origin && xefg_shown > 1 {
        let base_interval = clock_interval();
        let cap_floor = if base_interval > Duration::from_millis(2) {
            base_interval.saturating_mul(xefg_shown)
        } else {
            Duration::ZERO
        };
        if xefg_even_pace_enabled() {
            let even_wait = pace_xefg_even(Instant::now(), cap_floor, XEFG_PRESENT_WAITED_US.load(Ordering::Relaxed));
            if even_wait > wait {
                wait = even_wait;
            }
        } else if cap_floor > wait {
            wait = cap_floor.saturating_sub(base_interval).min(limit);
        }
    }
    let wait_us = wait.min(limit).as_micros() as u64;
    crate::framewaits::slept(wait_us);
    crate::host::note_hitch_us(crate::host::HITCH_FRAME_WAIT, wait_us);
    let hr = if wait > limit {
        sleep_then_spin(limit);
        TIMEOUT
    } else {
        sleep_then_spin(wait);
        last(kind).fetch_max(tick, Ordering::Relaxed);
        S_OK
    };
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait.min(limit).as_micros() as u64);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        larp_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::cardmem::pressure_tick(frame);
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick,
        wait_us = wait.as_micros() as u64,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_spin_split_keeps_zero_overhead_and_caps_spin_tail_at_1500us() {
        assert_eq!(sleep_spin_split(Duration::ZERO), (Duration::ZERO, Duration::ZERO));
        assert_eq!(
            sleep_spin_split(Duration::from_micros(500)),
            (Duration::ZERO, Duration::from_micros(500))
        );
        assert_eq!(
            sleep_spin_split(Duration::from_micros(1500)),
            (Duration::ZERO, Duration::from_micros(1500))
        );
        assert_eq!(
            sleep_spin_split(Duration::from_micros(1501)),
            (Duration::from_micros(1), Duration::from_micros(1500))
        );
        assert_eq!(
            sleep_spin_split(SIXTIETH),
            (Duration::from_micros(16_667 - 1500), Duration::from_micros(1500))
        );

        let t0 = Instant::now();
        sleep_then_spin(Duration::ZERO);
        assert!(t0.elapsed() < Duration::from_millis(5));

        sleep_then_spin(Duration::MAX);
    }

    #[test]
    fn live_fps_override_absorbs_stale_title_set_interval_during_commit() {
        let saved_frame = FRAME.load(Ordering::Relaxed);
        FRAME.store(100, Ordering::Relaxed);

        // Live 30 -> 60 change: stale 33.333ms from the title during commit is overridden to 16.667ms.
        apply_live_fps(Some(60));
        assert_eq!(effective_interval_us(33_333), Duration::from_micros(16_667));
        // Live 60 -> 30 change: stale 16.667ms is overridden to 33.333ms.
        apply_live_fps(Some(30));
        assert_eq!(effective_interval_us(16_667), Duration::from_micros(33_333));
        // Once the commit window passes, the title's own SetFrameIntervalX takes effect normally.
        FRAME.store(105, Ordering::Relaxed);
        assert_eq!(effective_interval_us(25_000), Duration::from_micros(25_000));

        apply_live_fps(None);
        FRAME.store(saved_frame, Ordering::Relaxed);
    }

    #[test]
    fn menu_fps_unlock_preserves_player_cap_above_30_fps_only_in_gameplay() {
        // When in gameplay with a 60 FPS cap and menu unlock on, 30 FPS map/pause asks keep 60 FPS.
        let (dur, clear) = effective_interval_us_for(33_333, 0, false, 16_667, true, true);
        assert_eq!(dur, Duration::from_micros(16_667));
        assert!(!clear);

        // Opt-out disables unlocking.
        let (dur, _) = effective_interval_us_for(33_333, 0, false, 16_667, true, false);
        assert_eq!(dur, Duration::from_micros(33_333));

        // Outside gameplay (boot / cutscenes), title's 33_333 interval stays respected.
        let (dur, _) = effective_interval_us_for(33_333, 0, false, 16_667, false, true);
        assert_eq!(dur, Duration::from_micros(33_333));

        // Explicit 30 FPS user cap (user_cap_us == 0) keeps 30 FPS.
        let (dur, _) = effective_interval_us_for(33_333, 0, false, 0, true, true);
        assert_eq!(dur, Duration::from_micros(33_333));
    }
}
