//! Top-center Neon Sunset Glass pipeline pill while draws wait for the driver
//! to load or compile pipelines (`remono_ui::perf_ui::render_toast`).
//!
//! Uses a non-activating layered window (`WS_EX_LAYERED | WS_EX_TRANSPARENT`)
//! on its own thread so the animated circular spinner stays live even when the
//! game's main draw thread stalls waiting on hundreds of cold PSOs.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::paint::Canvas;
use super::remono_ui::{
    self,
    limiter::portuguese,
    perf_ui::{PipelineToast, PipelineToastKind, render_toast},
};

/// How often pipeline progress is polled and the spinner advances.
pub(crate) const LOOK: Duration = Duration::from_millis(125);
/// Consecutive waiting looks before showing, and quiet looks before hiding.
const COMES: u32 = 4;
const GOES: u32 = 6;

static TELLS: AtomicBool = AtomicBool::new(true);
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn tell(on: bool) {
    TELLS.store(on, Relaxed);
}

pub(crate) fn tells() -> bool {
    TELLS.load(Relaxed)
}

/// True while the top-center pipeline pill is visible (used so hotkey/info
/// notice toasts yield top-center priority to active pipeline compilation).
pub(crate) fn active() -> bool {
    ACTIVE.load(Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Counts {
    pub standing: u64,
    pub waited: u64,
    pub compiled: u64,
    pub loaded: u64,
    pub waiting: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Says {
    builds: bool,
    done: u64,
    total: u64,
}

#[derive(Default)]
struct Looks {
    last: Counts,
    began: Counts,
    waits: u32,
    quiet: u32,
    /// 2-second hysteresis (16 × 125 ms) matching Legacy `classify_toast_kind`
    /// so the pill never flickers between Amber (`Compiling`) and Cyan (`Loading`).
    recent_compile_ticks: u8,
    shown: Option<Says>,
}

/// Exact parity with Legacy `make.rs::classify_toast_kind`:
/// - Amber (`Compiling`) when fresh shader compilation happened within the last 2 s
///   or dominates the batch;
/// - Cyan (`Loading`) when calm disk-cache loading is happening with no recent cold compiles.
fn classify_builds(
    batch_compiled: u64,
    batch_loaded: u64,
    recent_compiled: bool,
    total_compiled: u64,
    total_loaded: u64,
) -> bool {
    if recent_compiled {
        return true;
    }
    if batch_loaded > 0 {
        return false;
    }
    if batch_compiled > 0 {
        return true;
    }
    total_loaded <= total_compiled
}

impl Looks {
    fn look(&mut self, now: Counts) -> Option<Says> {
        let waits = now.standing > 0
            || now.waiting > 0
            || now.waited.saturating_sub(self.last.waited) >= LOOK.as_micros() as u64 / 2;
        if waits {
            if self.waits == 0 && self.shown.is_none() {
                self.began = self.last;
                self.recent_compile_ticks = 0;
            }
            (self.waits, self.quiet) = (self.waits + 1, 0);
        } else {
            (self.waits, self.quiet) = (0, self.quiet + 1);
        }
        let compiled = now.compiled.saturating_sub(self.last.compiled);
        if compiled > 0 {
            self.recent_compile_ticks = 16; // 2 s hysteresis at 125 ms/tick
        } else {
            self.recent_compile_ticks = self.recent_compile_ticks.saturating_sub(1);
        }
        self.last = now;
        if self.waits >= COMES || (self.shown.is_some() && self.quiet < GOES) {
            let batch_compiled = now.compiled.saturating_sub(self.began.compiled);
            let batch_loaded = now.loaded.saturating_sub(self.began.loaded);
            let builds = classify_builds(
                batch_compiled,
                batch_loaded,
                self.recent_compile_ticks > 0,
                now.compiled,
                now.loaded,
            );
            let done = batch_compiled + batch_loaded;
            let total = (done + now.waiting).max(done).max(1);
            self.shown = Some(Says { builds, done, total });
        } else {
            self.shown = None;
            self.recent_compile_ticks = 0;
        }
        self.shown
    }
}

fn toast_for(says: Says, tick: u32) -> PipelineToast {
    let pt = portuguese();
    let (label, kind) = if says.builds {
        (
            if pt { "Compilando Pipelines" } else { "Compiling Pipelines" },
            PipelineToastKind::Compiling,
        )
    } else {
        (
            if pt { "Carregando Pipelines" } else { "Loading Pipelines" },
            PipelineToastKind::Loading,
        )
    };
    let count = if says.total > says.done {
        format!("{} / {}", says.done, says.total)
    } else {
        format!("{} / {}", says.done, says.done.max(1))
    };
    let fraction = (says.done as f32 / says.total.max(1) as f32).clamp(0.05, 1.0);
    PipelineToast {
        label: label.to_owned(),
        count,
        fraction,
        tick,
        kind,
    }
}

pub(crate) fn turns(each: &mut dyn FnMut() -> Counts) -> ! {
    let mut looks = Looks::default();
    let mut window: Option<HWND> = None;
    let mut painted: Option<Says> = None;
    let mut since = std::time::Instant::now();
    let mut tick: u32 = 0;
    loop {
        std::thread::sleep(LOOK);
        let counts = each();
        if super::boot::active() {
            let done = counts.compiled + counts.loaded;
            let total = done + counts.waiting;
            if total > 0 {
                super::boot::progress(done, total, counts.loaded >= counts.compiled);
            }
        }
        let says = looks.look(counts).filter(|_| tells() && in_front() && !super::boot::visible());
        if let (Some(says), None) = (says, window) {
            window = make();
            painted = None;
            since = std::time::Instant::now();
            ACTIVE.store(window.is_some(), Relaxed);
            tracing::info!("the picture waits for pipelines: the player is told so ({} so far)", says.done);
        }
        let Some(w) = window else {
            ACTIVE.store(false, Relaxed);
            continue;
        };
        match says {
            Some(says) => {
                painted = Some(says);
                tick = tick.wrapping_add(1);
                let (ow, oh, rect) = game_rect();
                let toast = toast_for(says, tick);
                let pic = render_toast(&toast, ow, oh);
                let texels = remono_ui::bgra_u32(&pic);
                let top_margin = ((oh as f32 * 18.0 / 1080.0).round() as i32).clamp(10, 36);
                let x = rect.left + (rect.right - rect.left - pic.width as i32) / 2;
                let y = rect.top + top_margin;
                // SAFETY: this thread's layered window.
                unsafe {
                    SetWindowPos(w, null_mut(), x, y, pic.width as i32, pic.height as i32, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                put_bgra(w, [pic.width, pic.height], &texels);
                // SAFETY: this thread's window.
                unsafe { ShowWindow(w, SW_SHOWNOACTIVATE) };
            }
            None => {
                ACTIVE.store(false, Relaxed);
                // SAFETY: as above.
                unsafe { DestroyWindow(w) };
                window = None;
                let (done, builds) = painted.map_or((0, false), |s| (s.done, s.builds));
                let what = if builds { "compiled" } else { "given back by the driver" };
                tracing::info!(
                    "the picture waits no longer: the player was told so for {:.1} s ({done} pipelines, the last ones {what})",
                    since.elapsed().as_secs_f32()
                );
            }
        }
        // SAFETY: messages for this thread's windows.
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
    }
}

fn game_rect() -> (u32, u32, RECT) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    let hwnd = crate::system::window::handle().map_or(null_mut(), |w| w as HWND);
    if !hwnd.is_null() {
        // SAFETY: plain window query.
        unsafe { GetWindowRect(hwnd, &mut r) };
    }
    let w = (r.right - r.left).max(1280) as u32;
    let h = (r.bottom - r.top).max(720) as u32;
    (w, h, r)
}

fn in_front() -> bool {
    unsafe {
        let Some(ours) = crate::system::window::handle() else {
            return false;
        };
        let hwnd = ours as HWND;
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let front = GetForegroundWindow();
        if front.is_null() || front as usize == ours {
            return true;
        }
        let mut class = [0u16; 32];
        let n = GetClassNameW(front, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let cls = String::from_utf16_lossy(&class[..n]);
        matches!(
            cls.as_str(),
            "Ghost" | "Shell_TrayWnd" | "TaskListThumbnailWnd" | "MultitaskingViewFrame" | "ForegroundStaging"
        )
    }
}

fn make() -> Option<HWND> {
    let class: Vec<u16> = "remono-building".encode_utf16().chain([0]).collect();
    unsafe {
        let module = GetModuleHandleW(null());
        let of = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&of);
        let (_, _, r) = game_rect();
        let more = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let window = CreateWindowExW(more, class.as_ptr(), class.as_ptr(), WS_POPUP, r.left, r.top, 1, 1, null_mut(), null_mut(), module, null());
        (!window.is_null()).then_some(window)
    }
}

extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Blits premultiplied BGRA `u32` texels directly into this thread's layered toast window.
fn put_bgra(window: HWND, size: [u32; 2], texels: &[u32]) {
    let Ok(mut canvas) = Canvas::new(size.map(|n| n as usize)) else { return };
    if canvas.texels().len() != texels.len() {
        return;
    }
    canvas.texels().copy_from_slice(texels);
    let sz = SIZE { cx: size[0] as i32, cy: size[1] as i32 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // SAFETY: this thread's layered window and a DIB matching `size`.
    unsafe { UpdateLayeredWindow(window, null_mut(), null(), &sz, canvas.dc(), &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_when_the_picture_stands_and_goes_when_that_is_over() {
        let mut l = Looks::default();
        let quiet = Counts { waited: 9_000_000, compiled: 10, loaded: 50, standing: 0, waiting: 0 };
        l.last = quiet;
        assert_eq!(l.look(quiet), None);
        let waits = Counts { standing: 1, waiting: 20, ..quiet };
        for _ in 0..COMES - 1 {
            assert_eq!(l.look(waits), None);
        }
        assert_eq!(l.look(Counts { compiled: 13, ..waits }), Some(Says { builds: true, done: 3, total: 23 }));
        // 2-second hysteresis keeps Amber (`Compiling`) steady so the pill never flickers on mixed batches.
        assert_eq!(l.look(Counts { compiled: 13, loaded: 90, ..waits }), Some(Says { builds: true, done: 43, total: 63 }));
        // Once 2 s pass without fresh compiles, it smoothly switches to Cyan (`Loading` from disk cache).
        for _ in 0..16 {
            let _ = l.look(Counts { compiled: 13, loaded: 90, ..waits });
        }
        assert_eq!(l.look(Counts { compiled: 13, loaded: 90, ..waits }), Some(Says { builds: false, done: 43, total: 63 }));
        let after = Counts { compiled: 13, loaded: 90, ..quiet };
        for _ in 0..GOES - 1 {
            assert!(l.look(after).is_some());
        }
        assert_eq!(l.look(after), None);
    }

    #[test]
    fn canonical_pipeline_pill_renders_loading_and_compiling_modes() {
        for builds in [false, true] {
            let toast = toast_for(Says { builds, done: 312, total: 500 }, 5);
            let pic = render_toast(&toast, 2560, 1440);
            assert!(pic.width > 200 && pic.height > 30);
        }
    }
}
