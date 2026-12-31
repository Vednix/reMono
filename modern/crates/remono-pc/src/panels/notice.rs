//! Top-center Neon Sunset Glass notifications (hotkeys, FasterMP `Shift+F9`,
//! `Alt+Enter`, `F7`, achievements, and system advisories), rendered with
//! canonical `remono_ui::perf_ui::render_notice_toast` — never bottom-center.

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
const LASTS: Duration = Duration::from_secs(20);
const BRIEF: Duration = Duration::from_millis(3500);
const MOST: usize = 16;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Notice {
    keycap: String,
    label: String,
    status: String,
    active_tone: bool,
    stays: Duration,
}

static WAITING: Mutex<VecDeque<Notice>> = Mutex::new(VecDeque::new());
static AT_ONCE: Mutex<Option<Notice>> = Mutex::new(None);

/// Queues a top-center Neon Sunset Glass informational notice.
pub(crate) fn show(head: impl Into<String>, text: impl Into<String>) {
    let head = head.into();
    let text = text.into();
    put(Notice {
        keycap: head.to_uppercase(),
        label: text,
        status: String::new(),
        active_tone: true,
        stays: STAYS,
    });
}

/// Queues a longer top-center Neon Sunset Glass advisory notice.
pub(crate) fn lasting(head: impl Into<String>, text: impl Into<String>) {
    let head = head.into();
    let text = text.into();
    put(Notice {
        keycap: head.to_uppercase(),
        label: text,
        status: String::new(),
        active_tone: false,
        stays: LASTS,
    });
}

/// Shows an immediate canonical hotkey notice pill (e.g. `F7`, `ALT+ENTER`, `SHIFT+F9`).
pub(crate) fn show_hotkey(keycap: &str, label: &str, status: &str, active_tone: bool) {
    tracing::info!("notice: [{keycap}] {label} -> {status}");
    *lock(&AT_ONCE) = Some(Notice {
        keycap: keycap.to_owned(),
        label: label.to_owned(),
        status: status.to_owned(),
        active_tone,
        stays: BRIEF,
    });
    tell(Event::Changed);
}

pub(super) fn waits() -> bool {
    !lock(&WAITING).is_empty() || lock(&AT_ONCE).is_some()
}

fn put(notice: Notice) {
    tracing::info!("notice: {}: {}", notice.keycap, notice.label);
    let mut waiting = lock(&WAITING);
    if waiting.len() < MOST {
        waiting.push_back(notice);
        drop(waiting);
        tell(Event::Changed);
    }
}

/// Shows a brief hotkey toast immediately (auto-formatting canonical `F7` First/Third person).
pub(crate) fn brief(text: &str) {
    let pt = portuguese();
    let lower = text.trim().to_ascii_lowercase();
    if lower == "first person" {
        show_hotkey(
            "F7",
            if pt { "Câmera 1ª Pessoa · F7 p/ sair" } else { "First-Person Camera · F7 to exit" },
            if pt { "ATIVADA" } else { "ON" },
            true,
        );
        return;
    }
    if lower == "third person" {
        show_hotkey(
            "F7",
            if pt { "Câmera 1ª Pessoa" } else { "First-Person Camera" },
            if pt { "DESATIVADA" } else { "OFF" },
            false,
        );
        return;
    }
    tracing::info!("notice: {text}");
    *lock(&AT_ONCE) = Some(Notice {
        keycap: "REMONO".into(),
        label: text.to_owned(),
        status: String::new(),
        active_tone: true,
        stays: BRIEF,
    });
    tell(Event::Changed);
}

#[derive(Default)]
pub(super) struct Notices {
    now: Option<(Notice, Instant, Instant)>,
}

impl Notices {
    pub(super) fn until(&self) -> Option<Instant> {
        self.now.as_ref().map(|&(_, _, until)| until)
    }

    pub(super) fn showing(&self) -> bool {
        self.now.is_some()
    }

    pub(super) fn turn(&mut self, now: Instant) -> bool {
        let at_once = lock(&AT_ONCE).take();
        let mut waiting = lock(&WAITING);
        if let Some(brief) = at_once {
            self.interrupt(brief, &mut waiting, now);
            return true;
        }
        self.turn_with(&mut waiting, now)
    }

    fn interrupt(&mut self, brief: Notice, waiting: &mut VecDeque<Notice>, now: Instant) {
        let stays = brief.stays;
        if let Some((seen, _, until)) = self.now.replace((brief, now, now + stays))
            && seen.status.is_empty()
            && now < until
        {
            waiting.push_front(seen);
        }
    }

    fn turn_with(&mut self, waiting: &mut VecDeque<Notice>, now: Instant) -> bool {
        if self.until().is_some_and(|until| now < until) {
            return false;
        }
        let before = self.now.take().is_some();
        self.now = waiting.pop_front().map(|notice| {
            let until = now + notice.stays;
            (notice, now, until)
        });
        before || self.now.is_some()
    }

    /// Renders the active notice as a canonical top-center Neon Sunset Glass pill.
    pub(super) fn pane(&self, picture: [u32; 2], now: Instant) -> Option<Arc<Pane>> {
        let (notice, started, until) = self.now.as_ref()?;
        let [w, h] = picture;
        if w == 0 || h == 0 {
            return None;
        }
        let total = until.saturating_duration_since(*started).as_secs_f32().max(0.001);
        let left = until.saturating_duration_since(now).as_secs_f32();
        let toast = NoticeToast {
            keycap: notice.keycap.clone(),
            label: notice.label.clone(),
            status: notice.status.clone(),
            active_tone: notice.active_tone,
            fraction: (left / total).clamp(0.0, 1.0),
        };
        let pic = render_notice_toast(&toast, w, h);
        let x = w.saturating_sub(pic.width) / 2;
        let y = ((h as f32 * 18.0 / 1080.0).round() as u32).clamp(10, 36);
        Some(Arc::new(remono_ui::to_pane([x, y], pic)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_after_the_other_and_top_center_placement() {
        let of = |text: &str| Notice {
            keycap: "INFO".into(),
            label: text.into(),
            status: String::new(),
            active_tone: true,
            stays: STAYS,
        };
        let mut waiting = VecDeque::from([of("first"), of("second")]);
        let (mut notices, t) = (Notices::default(), Instant::now());
        assert!(notices.pane([2560, 1440], t).is_none());
        assert!(notices.turn_with(&mut waiting, t));
        let p = notices.pane([2560, 1440], t).unwrap();
        assert!(p.at[1] <= 36, "notice must anchor top-center, got y={}", p.at[1]);
        assert!(!notices.turn_with(&mut waiting, t + STAYS / 2));
        assert!(notices.turn_with(&mut waiting, t + STAYS));
        assert!(notices.turn_with(&mut waiting, t + 2 * STAYS));
        assert!(notices.pane([2560, 1440], t + 2 * STAYS).is_none());
    }
}
