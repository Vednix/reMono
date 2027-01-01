//! UniversalToast v1 + Top-Center Stacked (up to 3) & Bottom-Wide Pinned
//! Neon Sunset Glass notifications with smooth Toastr-style fade/slide transitions.
//!
//! Any mod or external tool can discover and call the exported C ABI symbol
//! `universal_toast_v1` via `GetProcAddress` with zero link-time dependency.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::remono_ui::{
    self,
    limiter::portuguese,
    perf_ui::{NoticeToast, render_notice_toast},
};
use super::{Event, Pane, lock, tell};

const STAYS: Duration = Duration::from_secs(6);
const LASTS: Duration = Duration::from_secs(18);
const BRIEF: Duration = Duration::from_millis(3200);
const FADE_IN: Duration = Duration::from_millis(180);
const FADE_OUT: Duration = Duration::from_millis(240);
const MAX_TOP_STACK: usize = 3;
const MAX_PENDING: usize = 24;

/// UniversalToast ABI v1 constants.
pub const UNIVERSAL_TOAST_ABI_V1: u32 = 1;
pub const SLOT_TOP_QUICK: u8 = 0;
pub const SLOT_BOTTOM_WIDE: u8 = 1;
pub const FLAG_REPLACE_BY_TAG: u16 = 1 << 0;
pub const FLAG_CLEAR_TAG: u16 = 1 << 1;

/// C ABI request struct for `universal_toast_v1`.
/// Forward-compatible: future versions only append fields after checking `size`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UniversalToastV1 {
    pub abi_version: u32,
    pub size: u32,
    /// `0` = TopQuick (up to 3 stacked pills), `1` = BottomWide (wide bar, supports pinned).
    pub slot: u8,
    /// `0` = Info/Cyan, `1` = Ok/Active, `2` = Warn/Amber, `3` = Alert/Red, `4` = Muted.
    pub tone: u8,
    /// Bit 0 = `REPLACE_BY_TAG`, Bit 1 = `CLEAR_TAG`.
    pub flags: u16,
    /// Display duration in ms (`0` = pinned/sticky for `BottomWide` until `CLEAR_TAG`).
    pub duration_ms: u32,
    /// Optional deduplication/update tag (`0` = anonymous).
    pub tag_id: u64,
    pub keycap_ptr: *const u8,
    pub keycap_len: usize,
    pub label_ptr: *const u8,
    pub label_len: usize,
    pub status_ptr: *const u8,
    pub status_len: usize,
}

unsafe fn utf8_slice(ptr: *const u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    let clamped = len.min(512);
    // SAFETY: caller guarantees `ptr` is valid for `len` bytes during the call.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, clamped) };
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// Exported C ABI entry point (`universal_toast_v1`) for mods & external tools.
/// Returns `0` on success, `-1` on invalid pointer/ABI/size.
///
/// # Safety
/// `req` must be a valid pointer to a `UniversalToastV1` struct whose UTF-8 string
/// pointers remain valid for the duration of this call (copied synchronously).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn universal_toast_v1(req: *const UniversalToastV1) -> i32 {
    if req.is_null() {
        return -1;
    }
    // SAFETY: checked non-null; verify `abi_version` and `size`.
    let r = unsafe { *req };
    if r.abi_version != UNIVERSAL_TOAST_ABI_V1 || (r.size as usize) < std::mem::size_of::<UniversalToastV1>() {
        return -1;
    }
    if (r.flags & FLAG_CLEAR_TAG) != 0 {
        clear_by_tag(r.tag_id, r.slot);
        return 0;
    }
    // SAFETY: pointers validated for length inside `utf8_slice`.
    let keycap = unsafe { utf8_slice(r.keycap_ptr, r.keycap_len) };
    let label = unsafe { utf8_slice(r.label_ptr, r.label_len) };
    let status = unsafe { utf8_slice(r.status_ptr, r.status_len) };
    if label.is_empty() && keycap.is_empty() {
        return -1;
    }
    let slot = if r.slot == SLOT_BOTTOM_WIDE { Slot::BottomWide } else { Slot::TopQuick };
    let active_tone = matches!(r.tone, 0 | 1);
    let stays = if r.duration_ms == 0 && slot == Slot::BottomWide {
        None
    } else {
        Some(Duration::from_millis(u64::from(if r.duration_ms == 0 { 3200 } else { r.duration_ms.clamp(500, 60_000) })))
    };
    let replace = (r.flags & FLAG_REPLACE_BY_TAG) != 0 && r.tag_id != 0;
    push_command(Command::Push(Notice {
        slot,
        tag_id: r.tag_id,
        replace_by_tag: replace,
        keycap,
        label,
        status,
        active_tone,
        stays,
    }));
    0
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    TopQuick,
    BottomWide,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Notice {
    slot: Slot,
    tag_id: u64,
    replace_by_tag: bool,
    keycap: String,
    label: String,
    status: String,
    active_tone: bool,
    /// `None` = pinned/sticky (`BottomWide` only) until cleared.
    stays: Option<Duration>,
}

#[derive(Clone, Debug)]
enum Command {
    Push(Notice),
    Clear { tag_id: u64, slot: u8 },
}

static INBOX: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());

fn push_command(cmd: Command) {
    let mut q = lock(&INBOX);
    if q.len() >= MAX_PENDING {
        q.pop_front();
    }
    q.push_back(cmd);
    drop(q);
    tell(Event::Changed);
}

fn clear_by_tag(tag_id: u64, slot: u8) {
    push_command(Command::Clear { tag_id, slot });
}

/// Queues a top-center Neon Sunset Glass informational notice.
pub(crate) fn show(head: impl Into<String>, text: impl Into<String>) {
    let head = head.into();
    let text = text.into();
    tracing::info!("notice: {head}: {text}");
    push_command(Command::Push(Notice {
        slot: Slot::TopQuick,
        tag_id: 0,
        replace_by_tag: false,
        keycap: head.to_uppercase(),
        label: text,
        status: String::new(),
        active_tone: true,
        stays: Some(STAYS),
    }));
}

/// Queues a longer top-center Neon Sunset Glass advisory notice.
pub(crate) fn lasting(head: impl Into<String>, text: impl Into<String>) {
    let head = head.into();
    let text = text.into();
    tracing::info!("notice: {head}: {text}");
    push_command(Command::Push(Notice {
        slot: Slot::TopQuick,
        tag_id: 0,
        replace_by_tag: false,
        keycap: head.to_uppercase(),
        label: text,
        status: String::new(),
        active_tone: false,
        stays: Some(LASTS),
    }));
}

fn tag_for_keycap(keycap: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in keycap.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h.max(1)
}

/// Shows an immediate canonical hotkey notice pill (e.g. `F7`, `F9`, `CTRL+F9`, `ALT+ENTER`).
/// Rapid presses of the same hotkey replace its pill in-place without stacking duplicates.
pub(crate) fn show_hotkey(keycap: &str, label: &str, status: &str, active_tone: bool) {
    tracing::info!("notice: [{keycap}] {label} -> {status}");
    push_command(Command::Push(Notice {
        slot: Slot::TopQuick,
        tag_id: tag_for_keycap(keycap),
        replace_by_tag: true,
        keycap: keycap.to_owned(),
        label: label.to_owned(),
        status: status.to_owned(),
        active_tone,
        stays: Some(BRIEF),
    }));
}

pub(super) fn waits() -> bool {
    !lock(&INBOX).is_empty()
}

/// Shows a brief hotkey toast immediately, mapping every canonical input hotkey
/// (`F5`, `F6`, `F7`, `F8`, `[ / ]`) to its real keycap and never queueing stale duplicates.
pub(crate) fn brief(text: &str) {
    let pt = portuguese();
    let prefix = super::hotkey_prefix();
    let key_with = |k: &str| if prefix.is_empty() { k.to_owned() } else { format!("{prefix}{k}") };
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower == "first person" {
        show_hotkey(
            &key_with("F7"),
            if pt { "Câmera 1ª Pessoa · F7 p/ sair" } else { "First-Person Camera · F7 to exit" },
            if pt { "ATIVADA" } else { "ON" },
            true,
        );
        return;
    }
    if lower == "third person" {
        show_hotkey(
            &key_with("F7"),
            if pt { "Câmera 1ª Pessoa" } else { "First-Person Camera" },
            if pt { "DESATIVADA" } else { "OFF" },
            false,
        );
        return;
    }
    if lower.starts_with("keyboard driving") {
        let on = lower == "keyboard driving on";
        show_hotkey(
            &key_with("F5"),
            if pt { "Direção no Teclado" } else { "Keyboard Driving" },
            if on { if pt { "ATIVADA" } else { "ON" } } else { if pt { "A PÉ" } else { "ON-FOOT" } },
            on,
        );
        return;
    }
    if lower == "mouse released" || lower == "mouse captured" {
        let released = lower == "mouse released";
        show_hotkey(
            &key_with("F6"),
            if pt { "Cursor do Mouse" } else { "Mouse Cursor" },
            if released { if pt { "LIVRE" } else { "FREE" } } else { if pt { "CAPTURADO" } else { "CAPTURED" } },
            !released,
        );
        return;
    }
    if let Some(mode) = lower.strip_prefix("vehicle camera auto-center:") {
        let m = mode.trim();
        let (status, active) = match m {
            "auto" => ("AUTO", true),
            "on" => (if pt { "LIGADA" } else { "ON" }, true),
            _ => (if pt { "DESLIGADA" } else { "OFF" }, false),
        };
        show_hotkey(
            &key_with("F8"),
            if pt { "Auto-Centro da Câmera" } else { "Vehicle Camera Auto-Center" },
            status,
            active,
        );
        return;
    }
    if let Some(val) = lower.strip_prefix("mouse sensitivity") {
        show_hotkey(
            "[ / ]",
            if pt { "Sensibilidade do Mouse" } else { "Mouse Sensitivity" },
            val.trim(),
            true,
        );
        return;
    }
    tracing::info!("notice: {text}");
    push_command(Command::Push(Notice {
        slot: Slot::TopQuick,
        tag_id: tag_for_keycap("REMONO_BRIEF"),
        replace_by_tag: true,
        keycap: "REMONO".into(),
        label: text.to_owned(),
        status: String::new(),
        active_tone: true,
        stays: Some(BRIEF),
    }));
}

#[derive(Clone, Debug)]
struct Active {
    notice: Notice,
    started: Instant,
    /// `None` when pinned (`BottomWide`).
    until: Option<Instant>,
}

impl Active {
    fn is_expired(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now >= u)
    }

    fn is_animating(&self, now: Instant) -> bool {
        if now.saturating_duration_since(self.started) < FADE_IN {
            return true;
        }
        if let Some(u) = self.until
            && u.saturating_duration_since(now) < FADE_OUT
        {
            return true;
        }
        false
    }

    /// Computes Toastr-style `(opacity, slide_px, bar_fraction)` at `now`.
    fn motion(&self, now: Instant) -> (f32, f32, f32) {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
        let fade_in_s = FADE_IN.as_secs_f32();
        let fade_out_s = FADE_OUT.as_secs_f32();

        let (in_op, in_slide) = if elapsed < fade_in_s {
            let t = (elapsed / fade_in_s).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - t).powi(3);
            (ease, (1.0 - ease) * 10.0)
        } else {
            (1.0, 0.0)
        };

        let Some(until) = self.until else {
            return (in_op, in_slide, -1.0);
        };
        let total = until.saturating_duration_since(self.started).as_secs_f32().max(0.001);
        let left = until.saturating_duration_since(now).as_secs_f32();
        let frac = (left / total).clamp(0.0, 1.0);

        if left < fade_out_s {
            let t = (1.0 - left / fade_out_s).clamp(0.0, 1.0);
            let ease = 1.0 - t.powi(3);
            ((in_op * ease).clamp(0.0, 1.0), in_slide + t.powi(2) * 8.0, frac)
        } else {
            (in_op, in_slide, frac)
        }
    }
}

#[derive(Default)]
pub(super) struct Notices {
    top_stack: Vec<Active>,
    bottom_wide: Option<Active>,
}

impl Notices {
    pub(super) fn showing(&self) -> bool {
        !self.top_stack.is_empty() || self.bottom_wide.is_some()
    }

    /// Next animation / expiration wake-up time (60 Hz during fade-in/out, 12 Hz during timed countdown, None when idle/pinned).
    pub(super) fn next_tick(&self, now: Instant) -> Option<Instant> {
        if !self.showing() {
            return None;
        }
        let any_anim = self.top_stack.iter().any(|a| a.is_animating(now))
            || self.bottom_wide.as_ref().is_some_and(|a| a.is_animating(now));
        if any_anim {
            return Some(now + Duration::from_millis(16));
        }
        let any_timed = self.top_stack.iter().any(|a| a.until.is_some())
            || self.bottom_wide.as_ref().is_some_and(|a| a.until.is_some());
        if any_timed {
            Some(now + Duration::from_millis(80))
        } else {
            None
        }
    }

    pub(super) fn turn(&mut self, now: Instant) -> bool {
        let mut changed = false;
        let drained: Vec<Command> = lock(&INBOX).drain(..).collect();
        for cmd in drained {
            changed = true;
            match cmd {
                Command::Clear { tag_id, slot } => {
                    if slot == SLOT_BOTTOM_WIDE || tag_id == 0 {
                        if self.bottom_wide.as_ref().is_some_and(|a| tag_id == 0 || a.notice.tag_id == tag_id) {
                            self.bottom_wide = None;
                        }
                    }
                    if slot == SLOT_TOP_QUICK {
                        self.top_stack.retain(|a| tag_id != 0 && a.notice.tag_id != tag_id);
                    }
                }
                Command::Push(notice) => {
                    let until = notice.stays.map(|d| now + d);
                    match notice.slot {
                        Slot::BottomWide => {
                            let keep_started = self
                                .bottom_wide
                                .as_ref()
                                .filter(|a| notice.replace_by_tag && a.notice.tag_id == notice.tag_id)
                                .map(|a| a.started)
                                .unwrap_or(now);
                            self.bottom_wide = Some(Active { notice, started: keep_started, until });
                        }
                        Slot::TopQuick => {
                            if notice.replace_by_tag
                                && notice.tag_id != 0
                                && let Some(existing) = self.top_stack.iter_mut().find(|a| a.notice.tag_id == notice.tag_id)
                            {
                                existing.notice = notice;
                                existing.until = until;
                                // Keep `started` if already visible so rapid updates don't flash fade-in again.
                                if now.saturating_duration_since(existing.started) >= FADE_IN {
                                    existing.started = now - FADE_IN;
                                }
                            } else {
                                if self.top_stack.len() >= MAX_TOP_STACK {
                                    // Replace the oldest toast once 3 are visible.
                                    self.top_stack.remove(0);
                                }
                                self.top_stack.push(Active { notice, started: now, until });
                            }
                        }
                    }
                }
            }
        }

        let before_top = self.top_stack.len();
        self.top_stack.retain(|a| !a.is_expired(now));
        if self.top_stack.len() != before_top {
            changed = true;
        }
        if self.bottom_wide.as_ref().is_some_and(|a| a.is_expired(now)) {
            self.bottom_wide = None;
            changed = true;
        }
        changed
    }

    /// Renders up to 3 stacked top-center pills + optional bottom-center wide bar with smooth Toastr animations.
    pub(super) fn panes(&self, picture: [u32; 2], now: Instant) -> Vec<Arc<Pane>> {
        let [w, h] = picture;
        if w == 0 || h == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.top_stack.len() + usize::from(self.bottom_wide.is_some()));
        let mut y_cursor = ((h as f32 * 18.0 / 1080.0).round() as u32).clamp(10, 32);
        let gap = ((h as f32 * 6.0 / 1080.0).round() as u32).clamp(4, 12);

        for active in &self.top_stack {
            let (opacity, slide, frac) = active.motion(now);
            if opacity <= 0.01 {
                continue;
            }
            let toast = NoticeToast {
                keycap: active.notice.keycap.clone(),
                label: active.notice.label.clone(),
                status: active.notice.status.clone(),
                active_tone: active.notice.active_tone,
                fraction: frac,
                opacity,
                wide: false,
            };
            let pic = render_notice_toast(&toast, w, h);
            let x = w.saturating_sub(pic.width) / 2;
            let y = y_cursor.saturating_sub(slide.round() as u32);
            y_cursor = y_cursor.saturating_add(pic.height + gap);
            out.push(Arc::new(remono_ui::to_pane([x, y], pic)));
        }

        if let Some(active) = &self.bottom_wide {
            let (opacity, slide, frac) = active.motion(now);
            if opacity > 0.01 {
                let toast = NoticeToast {
                    keycap: active.notice.keycap.clone(),
                    label: active.notice.label.clone(),
                    status: active.notice.status.clone(),
                    active_tone: active.notice.active_tone,
                    fraction: frac,
                    opacity,
                    wide: true,
                };
                let pic = render_notice_toast(&toast, w, h);
                let x = w.saturating_sub(pic.width) / 2;
                let margin = ((h as f32 * 22.0 / 1080.0).round() as u32).clamp(12, 36);
                let y = h.saturating_sub(pic.height + margin).saturating_add(slide.round() as u32).min(h.saturating_sub(pic.height));
                out.push(Arc::new(remono_ui::to_pane([x, y], pic)));
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_up_to_three_top_toasts_and_replaces_oldest() {
        let mut notices = Notices::default();
        let t = Instant::now();
        for i in 1..=4 {
            push_command(Command::Push(Notice {
                slot: Slot::TopQuick,
                tag_id: 0,
                replace_by_tag: false,
                keycap: format!("K{i}"),
                label: format!("Toast {i}"),
                status: String::new(),
                active_tone: true,
                stays: Some(STAYS),
            }));
        }
        assert!(notices.turn(t));
        assert_eq!(notices.top_stack.len(), 3);
        assert_eq!(notices.top_stack[0].notice.keycap, "K2");
        assert_eq!(notices.top_stack[2].notice.keycap, "K4");
        let panes = notices.panes([2560, 1440], t + FADE_IN);
        assert_eq!(panes.len(), 3);
        assert!(panes[0].at[1] < panes[1].at[1] && panes[1].at[1] < panes[2].at[1]);
        assert!(notices.turn(t + STAYS + Duration::from_millis(10)));
        assert!(!notices.showing());
    }

    #[test]
    fn bottom_wide_pinned_bar_stays_until_cleared_via_c_abi() {
        let mut notices = Notices::default();
        let t = Instant::now();
        let k = b"FREECAM";
        let l = b"WASD move | Space/Ctrl up/down | Shift fast";
        let req = UniversalToastV1 {
            abi_version: UNIVERSAL_TOAST_ABI_V1,
            size: std::mem::size_of::<UniversalToastV1>() as u32,
            slot: SLOT_BOTTOM_WIDE,
            tone: 0,
            flags: FLAG_REPLACE_BY_TAG,
            duration_ms: 0,
            tag_id: 0x1234,
            keycap_ptr: k.as_ptr(),
            keycap_len: k.len(),
            label_ptr: l.as_ptr(),
            label_len: l.len(),
            status_ptr: std::ptr::null(),
            status_len: 0,
        };
        assert_eq!(unsafe { universal_toast_v1(&req) }, 0);
        assert!(notices.turn(t));
        assert!(notices.bottom_wide.is_some());
        let panes = notices.panes([1920, 1080], t + Duration::from_secs(60));
        assert_eq!(panes.len(), 1);
        assert!(panes[0].at[1] > 900, "BottomWide must anchor near bottom, got y={}", panes[0].at[1]);

        let clr = UniversalToastV1 { flags: FLAG_CLEAR_TAG, ..req };
        assert_eq!(unsafe { universal_toast_v1(&clr) }, 0);
        assert!(notices.turn(t + Duration::from_secs(61)));
        assert!(notices.bottom_wide.is_none());
    }
}
