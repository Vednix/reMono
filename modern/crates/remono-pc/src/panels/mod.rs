//! Panels of ours over the picture (`docs/PC_RENDER.md`, "Panels"): how the game runs (F3, F9: [`overlay`]) and the player's settings (F1, or F10).
//!
//! A thread of its own has them. The settings are reMono's menu ([`f1`]). The thread hears the keys from the window, reads the pads, does what the
//! player wants, and paints a panel anew when something on it has changed. The renderer asks with every picture what lies over it: a look at one number as long as nothing does.
pub(crate) mod awards;
mod awards_glyphs;
pub(crate) mod boot;
pub(crate) mod building;
mod f1;
pub(crate) use f1::{benchmark_goes_on, menu_says, picture_settings, set_by_rows};
pub(crate) use f1::base::folders::home as remono_folder;
pub(crate) use f1::base::rig::{on_wine, windows_build};
mod figures;
mod limits;
mod load;
mod notice;
mod overlay;
pub(crate) mod remono_ui;
/// Has the log say what the card itself does (`overlay/temps.rs`).
pub(crate) use overlay::temps::for_the_log as card_in_the_log;
mod page;
mod paint;

/// The sizes of the driver's shader heap there are to choose from, in MiB (512: what the driver has where nothing is set).
pub(crate) const HEAP_SIZES: [u32; 4] = [512, 768, 1024, 2048];

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use remono_input::{Asked, mnk, pad};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_CONTROL, VK_SHIFT};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, HTCLIENT, IDC_ARROW, LoadCursorW, SetCursor, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::{bug_bundle, render, rows, screenshot, settings};
use crate::achievements::page::{self as awards_page, Go};
use figures::Figures;
use load::Load;
use notice::Notices;
pub(crate) use notice::{brief, lasting as lasting_notice, show as notice};
use page::Page;

/// Other programs hold so many GB of the card's memory.
pub(crate) fn others_hold(gigabytes: &str) {
    use f1::i18n;
    lasting_notice(i18n::text("card.others.head"), i18n::format("card.others.text", &[&gigabytes]));
}

/// A panel as it lies over a picture.
pub(crate) struct Pane {
    /// Its upper left corner in the picture.
    pub(crate) at: [u32; 2],
    pub(crate) size: [u32; 2],
    /// Row by row: blue in the lowest byte, green, red, and how much it covers. The colours are multiplied by that.
    pub(crate) texels: Vec<u32>,
}

/// The menu is open, or what closed it is still held.
static OPEN: AtomicBool = AtomicBool::new(false);
/// How much there is of the figures: none, how fast the game runs, all.
static FIGURES: AtomicU8 = AtomicU8::new(0);
/// The size of the pictures the panels lie over: width, height.
static PICTURE: AtomicU64 = AtomicU64::new(0);
/// Something lies over them.
static ANY: AtomicBool = AtomicBool::new(false);
static PANES: Mutex<Vec<Arc<Pane>>> = Mutex::new(Vec::new());
static THREAD: OnceLock<Sender<Event>> = OnceLock::new();

/// What the thread hears of.
enum Event {
    /// The menu was opened or closed, there are more or fewer figures, or the picture has another size.
    Changed,
    /// A key went down or up.
    Key { vk: u8, down: bool },
    /// The player's input method has finished these words.
    Text(String),
    /// A pad asks for the menu, or to have it closed.
    Menu,
    /// The window is no longer in front: no key is held any more as far as it hears.
    Away,
    /// The achievements' page is to be looked at again.
    Page,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell(event: Event) {
    if let Some(thread) = THREAD.get() {
        let _ = thread.send(event);
    }
}

/// Something that a panel shows was turned on or off elsewhere.
pub(crate) fn changed() {
    tell(Event::Changed);
}

/// Begins the thread that has the panels. Without it there are none, and the game runs as well.
pub fn install() {
    let (say, heard) = channel();
    match std::thread::Builder::new().name("pc-panels".into()).spawn(move || Panels::default().run(&heard)) {
        Ok(_) => _ = THREAD.set(say),
        Err(e) => tracing::warn!("panels: there are none: {e}"),
    }
    let figures = match std::env::var("LARP_PERF_OVERLAY") {
        Ok(raw) => overlay::size_named(&raw),
        Err(_) => overlay::MINI_LARP,
    };
    FIGURES.store(figures, Relaxed);
    if figures > 0 || rows::limits() || rows::fps_line() || notice::waits() {
        tell(Event::Changed);
    }
}

/// What this PC is, in a line for the log.
pub(crate) fn pc() -> String {
    let mut memory = windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: 64, ..Default::default() };
    // SAFETY: a structure of the size it says.
    unsafe { windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut memory) };
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    let windows = f1::base::rig::windows_build().map_or("?".into(), |build| build.to_string());
    let (all, free, kept) = (gib(memory.ullTotalPhys), gib(memory.ullAvailPhys), gib(memory.ullTotalPageFile));
    format!("{}; {all:.1} GiB of memory, {free:.1} free, {kept:.1} with the page file; Windows build {windows}", overlay::pc())
}

/// The menu or the achievements' page is open: pads, keys and the mouse are its own.
pub fn open() -> bool {
    OPEN.load(Relaxed) || awards_page::is_open()
}

/// Whether there is anybody to paint panels and to close them again.
pub(crate) fn there_are_any() -> bool {
    THREAD.get().is_some()
}

/// Opens the menu.
pub(crate) fn open_menu() {
    if there_are_any() {
        // (The thread opens it, as for the pad's combination.)
        if !OPEN.load(Relaxed) {
            tell(Event::Menu);
        }
    }
}

/// The same, with closing the game chosen.
pub(crate) fn open_menu_to_quit() {
    if there_are_any() && !OPEN.load(Relaxed) {
        f1::asks_to_quit();
        tell(Event::Menu);
    }
}

/// The achievements' page was opened, or shows something else.
pub(crate) fn page_changed() {
    tell(Event::Page);
}

fn more_figures() {
    let next = overlay::next_size(FIGURES.load(Relaxed));
    FIGURES.store(next, Relaxed);
    if next == overlay::NOTHING && rows::fps_line() {
        rows::set("fps_line", "0");
    }
    let pt = remono_ui::limiter::portuguese();
    let prefix = hotkey_prefix();
    let keycap = if prefix.is_empty() { "F9".to_owned() } else { format!("{prefix}F9") };
    let (status, active) = match next {
        overlay::NOTHING => (if pt { "OCULTO" } else { "OFF" }, false),
        overlay::MINI_LARP => ("MINI", true),
        overlay::MINI_STRIP => (if pt { "COMPACTO" } else { "COMPACT" }, true),
        overlay::SUMMARY => (if pt { "RESUMO" } else { "SUMMARY" }, true),
        overlay::FULL => (if pt { "DETALHADO" } else { "DETAILED" }, true),
        _ => (if pt { "AVANÇADO" } else { "ADVANCED" }, true),
    };
    notice::show_hotkey(&keycap, if pt { "HUD de Desempenho" } else { "Performance HUD" }, status, active);
    tell(Event::Changed);
}

/// What an option of the trainer's did that a key or a pad's buttons asked for, over the picture.
pub(crate) fn trainer_ran(what: &str) {
    notice::brief(what);
}

/// Does what the player asked with a pad.
pub(crate) fn asked(what: Asked) {
    match what {
        // (Without the thread nobody would close it again.)
        Asked::Menu if THREAD.get().is_some() => tell(Event::Menu),
        Asked::Figures => more_figures(),
        Asked::FirstPerson => settings::change_first_person(),
        Asked::Screenshot => screenshot::take(),
        Asked::Trainer(name) if crate::trainer::action_index(name).is_some() => {
            crate::trainer::action_index(name).into_iter().for_each(|i| trainer_ran(&crate::trainer::rows::run(i)));
        }
        Asked::Menu | Asked::Trainer(_) => tracing::warn!("panels: {what:?} was asked for, which is not here"),
    }
}

/// What lies over a picture of this size.
pub(crate) fn over(size: [u32; 2]) -> Vec<Arc<Pane>> {
    let picture = u64::from(size[0]) << 32 | u64::from(size[1]);
    if PICTURE.load(Relaxed) != picture {
        PICTURE.store(picture, Relaxed);
        tell(Event::Changed);
    }
    if ANY.load(Acquire) { lock(&PANES).clone() } else { Vec::new() }
}

/// The menu reads what the player chose in it. (`settings`: the file they are in, which has been read.)
pub fn load(settings: std::path::PathBuf) {
    f1::load(settings);
}

/// Whether F1 to F4 are ours: default OFF so mods (Kerosene, VISE, ViceHook) own F1–F4 cleanly.
/// reMono uses F5–F10 (optionally gated by `LARP_HOTKEY_MODIFIER=none|shift|insert`) + `Ctrl+F9`.
static PANEL_KEYS: AtomicBool = AtomicBool::new(false);

/// Configured modifier required alongside F5–F10 (`LARP_HOTKEY_MODIFIER`: `"none"` | `"shift"` | `"insert"`).
pub(crate) fn hotkey_modifier() -> &'static str {
    static MOD: OnceLock<&'static str> = OnceLock::new();
    *MOD.get_or_init(|| {
        match std::env::var("LARP_HOTKEY_MODIFIER")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "shift" => "shift",
            "insert" | "ins" => "insert",
            _ => "none",
        }
    })
}

/// Prefix for hotkey toast keycaps (e.g. `""`, `"SHIFT+"`, `"INS+"`).
pub(crate) fn hotkey_prefix() -> &'static str {
    match hotkey_modifier() {
        "shift" => "SHIFT+",
        "insert" => "INS+",
        _ => "",
    }
}

/// Returns `true` when the user's configured `LARP_HOTKEY_MODIFIER` key is currently held
/// (always `true` for `"none"`).
pub(crate) fn modifier_active() -> bool {
    const VK_INS: i32 = 0x2D;
    match hotkey_modifier() {
        "shift" => (unsafe { GetKeyState(VK_SHIFT.into()) }) < 0,
        "insert" => (unsafe { GetKeyState(VK_INS) }) < 0,
        _ => true,
    }
}

/// Last non-zero overlay mode remembered by `Ctrl+F9` instant overlay hide/show toggle.
static LAST_OVERLAY_MODE: AtomicU8 = AtomicU8::new(overlay::MINI_LARP);

fn toggle_overlay_all() {
    let cur = FIGURES.load(Relaxed);
    let pt = remono_ui::limiter::portuguese();
    if cur != overlay::NOTHING {
        LAST_OVERLAY_MODE.store(cur, Relaxed);
        FIGURES.store(overlay::NOTHING, Relaxed);
        if rows::fps_line() {
            rows::set("fps_line", "0");
        }
        notice::show_hotkey(
            "CTRL+F9",
            if pt { "Overlay de Desempenho" } else { "Performance Overlay" },
            if pt { "OCULTO" } else { "HIDDEN" },
            false,
        );
    } else {
        let prev = LAST_OVERLAY_MODE.load(Relaxed);
        let restored = if prev == overlay::NOTHING { overlay::MINI_LARP } else { prev };
        FIGURES.store(restored, Relaxed);
        notice::show_hotkey(
            "CTRL+F9",
            if pt { "Overlay de Desempenho" } else { "Performance Overlay" },
            if pt { "VISÍVEL" } else { "VISIBLE" },
            true,
        );
    }
    tell(Event::Changed);
}

pub(crate) fn let_panel_keys(on: bool) {
    PANEL_KEYS.store(on, Relaxed);
}

/// Whether F10 opens the menu as F1 does. A program beside the game may have it for something else.
static F10_OPENS: AtomicBool = AtomicBool::new(true);

pub(crate) fn let_f10(on: bool) {
    F10_OPENS.store(on, Relaxed);
}

/// Whether F10 does nothing now. It works whatever the player chose while F1 is left to mods: one key must open the menu.
fn f10_rests(key: usize, open: bool, panel_keys: bool, opens: bool) -> bool {
    key == 0x79 && !open && panel_keys && !opens
}

fn left_alone(key: usize, open: bool, ours: bool) -> bool {
    !ours && !open && (0x70..=0x73).contains(&key)
}

/// Canonical `Alt+Enter` display mode notification toast (top-center Neon Sunset Glass).
pub(crate) fn notify_display_mode(whole: bool) {
    let pt = remono_ui::limiter::portuguese();
    let label = if pt { "Modo de Tela" } else { "Display Mode" };
    let status = match (whole, pt) {
        (true, true) => "TELA CHEIA",
        (true, false) => "BORDERLESS",
        (false, true) => "JANELA",
        (false, false) => "WINDOWED",
    };
    notice::show_hotkey("ALT+ENTER", label, status, whole);
}

/// Whether F9 is left for FasterMP and Shift+F9 cycles our performance panel instead.
/// Controlled by `LARP_REMONO_FASTERMP_SHIFT_F9` (`=0` disables, `=1` forces) or automatic
/// detection of `FasterMP*.dll` inside `mods/`.
fn fastermp_shift_f9() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| {
        if let Ok(raw) = std::env::var("LARP_REMONO_FASTERMP_SHIFT_F9") {
            let trimmed = raw.trim();
            if matches!(trimmed, "0" | "off" | "false") {
                return false;
            }
            if matches!(trimmed, "1" | "on" | "true") {
                return true;
            }
        }
        let has_fastermp = |dir: &std::path::Path| -> bool {
            let mods = dir.join("mods");
            std::fs::read_dir(mods).ok().is_some_and(|entries| {
                entries.flatten().any(|e| {
                    let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                    name.contains("fastermp") && (name.ends_with(".dll") || name.ends_with(".asi"))
                })
            })
        };
        if let Ok(exe) = std::env::current_exe()
            && let Some(parent) = exe.parent()
            && (has_fastermp(parent) || parent.parent().and_then(|p| p.parent()).is_some_and(has_fastermp))
        {
            tracing::info!("panels: FasterMP detected in mods/; remapping HUD toggle from F9 to Shift+F9");
            return true;
        }
        if let Ok(cwd) = std::env::current_dir()
            && has_fastermp(&cwd)
        {
            tracing::info!("panels: FasterMP detected in mods/; remapping HUD toggle from F9 to Shift+F9");
            return true;
        }
        false
    })
}

fn f9_triggers_hud(shift_down: bool, fastermp_remap: bool) -> bool {
    if fastermp_remap { shift_down } else { true }
}

/// A message for the game's window. True: it was for a panel, and Windows has nothing more to do with it.
pub(crate) fn message(message: u32, wparam: usize, lparam: isize) -> bool {
    const F1: usize = 0x70;
    const F2: usize = 0x71;
    const F3: usize = 0x72;
    const F4: usize = 0x73;
    const F9: usize = 0x78;
    const F10: usize = 0x79;
    const STILL_DOWN: isize = 1 << 30;
    const IN_THE_MAKING: usize = 0xE5;
    let again = lparam & STILL_DOWN != 0;
    // Confirm Start on the `sunset.rgb` boot curtain BEFORE `left_alone` short-circuits
    // normal game keys (bound A key = Shift by default, plus Enter / Space / Escape).
    if message == WM_KEYDOWN && !again && boot::active() && boot::is_confirm_vk(wparam) {
        boot::confirm_key();
    }
    if THREAD.get().is_none() {
        return false;
    }
    // (The input method has the key: what comes of it is [`typed`]. When it goes up it is an ordinary one.)
    if message == WM_KEYDOWN && wparam == IN_THE_MAKING {
        return open();
    }
    let ctrl = || unsafe { GetKeyState(VK_CONTROL.into()) } < 0;
    let shift = || unsafe { GetKeyState(VK_SHIFT.into()) } < 0;
    let bundle = bundle_chord(wparam, ctrl, again);
    let key = |down| tell(Event::Key { vk: which(wparam, lparam), down });
    // (While the menu waits for a key, any may be it.)
    let ours = !mnk::capturing_rebind();
    if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP) && left_alone(wparam, open(), PANEL_KEYS.load(Relaxed)) {
        return false;
    }
    // (Windows is not to have it either: F10 opens a window's own menu there, and the game would stand still.)
    if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP) && f10_rests(wparam, open(), PANEL_KEYS.load(Relaxed), F10_OPENS.load(Relaxed)) {
        return true;
    }
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && wparam == F2 => {
            if !again {
                rows::turn_limits();
            }
            true
        }
        // (With Alt it closes the window, which is Windows' affair.)
        WM_KEYDOWN if ours && wparam == F4 => {
            if !again {
                rows::turn_fps_line();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && wparam == F9 => {
            if ctrl() {
                if !again {
                    toggle_overlay_all();
                }
                return true;
            }
            if !modifier_active() {
                return false;
            }
            if hotkey_modifier() == "none" && !f9_triggers_hud(shift(), fastermp_shift_f9()) {
                if !again {
                    static LAST_HINT: Mutex<Option<Instant>> = Mutex::new(None);
                    let mut last = lock(&LAST_HINT);
                    if last.is_none_or(|t| t.elapsed() >= Duration::from_secs(6)) {
                        *last = Some(Instant::now());
                        drop(last);
                        let pt = remono_ui::limiter::portuguese();
                        notice::show_hotkey(
                            "SHIFT+F9",
                            if pt { "FasterMP ativo · Use Shift+F9 para o HUD" } else { "FasterMP active · Use Shift+F9 for HUD" },
                            if pt { "ATIVO" } else { "ACTIVE" },
                            true,
                        );
                    }
                }
                return false;
            }
            if !again {
                more_figures();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && wparam == F3 => {
            if !again {
                let next = overlay::shown_or_not(FIGURES.load(Relaxed));
                FIGURES.store(next, Relaxed);
                if next == overlay::NOTHING && rows::fps_line() {
                    rows::set("fps_line", "0");
                }
                tell(Event::Changed);
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && bundle.is_some() => {
            if bundle == Some(Chord::Pressed) {
                bug_bundle::take();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && screenshot::is_key(wparam) => {
            if !again {
                screenshot::take();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if open() || matches!(wparam, F1 | F10) => {
            if !open() && wparam == F10 && !modifier_active() {
                return false;
            }
            if !again {
                f1::textbox::window_has_a_key();
                key(true);
            }
            true
        }
        WM_KEYUP if wparam == F4 => {
            key(false);
            true
        }
        WM_KEYUP | WM_SYSKEYUP if open() || matches!(wparam, F1 | F2 | F3 | F10) => {
            key(false);
            true
        }
        WM_KEYUP | WM_SYSKEYUP if wparam == F9 => {
            if !f9_triggers_hud(shift(), fastermp_shift_f9()) {
                return false;
            }
            key(false);
            true
        }
        WM_CHAR | WM_SYSCHAR => open(),
        // (The game has its cursor hidden. The low half says what part of the window the mouse is over.)
        WM_SETCURSOR if open() && lparam as u16 == HTCLIENT as u16 => {
            // SAFETY: Windows' own arrow, on the window's thread.
            unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW)) };
            true
        }
        WM_KILLFOCUS => {
            tell(Event::Away);
            false
        }
        _ => false,
    }
}

#[derive(Debug, PartialEq)]
enum Chord {
    Pressed,
    Held,
}

fn bundle_chord(vk: usize, ctrl: impl FnOnce() -> bool, again: bool) -> Option<Chord> {
    const F12: usize = 0x7B;
    (vk == F12 && ctrl()).then_some(if again { Chord::Held } else { Chord::Pressed })
}

/// Words the player's input method has finished, for the box that takes text.
pub(crate) fn typed(text: String) {
    if open() {
        tell(Event::Text(text));
    }
}

/// The mouse over the game's window: its clicks and its wheel are the menu's while that is open.
pub(crate) fn pointer(window: HWND, message: u32, wparam: usize, lparam: isize) {
    if matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) && boot::active() {
        boot::confirm_key();
    }
    if !open() {
        return;
    }
    use f1::base::mouse;
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let at = (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
            let mut inside = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // SAFETY: a plain question about the window whose message this is.
            if unsafe { GetClientRect(window, &mut inside) } != 0 {
                mouse::clicked((at, (inside.right, inside.bottom)));
            }
        }
        WM_MOUSEWHEEL => mouse::wheel(i32::from((wparam >> 16) as u16 as i16)),
        _ => {}
    }
}

/// The key that went down: of those there are two of, which one.
fn which(wparam: usize, lparam: isize) -> u8 {
    const EXTENDED: isize = 1 << 24;
    const SHIFT: usize = 0x10;
    const CONTROL: usize = 0x11;
    const ALT: usize = 0x12;
    let right = lparam & EXTENDED != 0;
    match wparam {
        // SAFETY: a plain question.
        SHIFT => match unsafe { MapVirtualKeyW((lparam >> 16 & 0xff) as u32, MAPVK_VSC_TO_VK_EX) } {
            0xa1 => 0xa1,
            _ => 0xa0,
        },
        CONTROL => 0xa2 + u8::from(right),
        ALT => 0xa4 + u8::from(right),
        other => other as u8,
    }
}

/// What the menu is asked by the keys that are held, as reMono has them.
fn wanted(keys: &[u8]) -> u32 {
    let of = |&vk: &u8| match vk {
        0x70 | 0x79 => f1::TOGGLE,
        0x26 => f1::UP,
        0x28 => f1::DOWN,
        0x25 => f1::LEFT,
        0x27 => f1::RIGHT,
        0x0d => f1::CONFIRM,
        0x1b => f1::BACK,
        0x21 | b'Q' => f1::PREV_PAGE,
        0x22 | 0x09 | b'E' => f1::NEXT_PAGE,
        b' ' => f1::RESET,
        b'F' => f1::RESET_ALL,
        _ => 0,
    };
    keys.iter().map(of).fold(0, |all, one| all | one)
}

/// ... and by a pad.
fn wanted_of_pad(now: &pad::PadState) -> u32 {
    let held = now.buttons;
    let far = |v: f32, less: u32, more: u32| match v {
        ..=-0.5 => less,
        0.5.. => more,
        _ => 0,
    };
    let of = [
        (pad::UP, f1::UP),
        (pad::DOWN, f1::DOWN),
        (pad::LEFT, f1::LEFT),
        (pad::RIGHT, f1::RIGHT),
        (pad::A, f1::CONFIRM),
        (pad::B, f1::BACK),
        (pad::X, f1::RESET),
        (pad::Y, f1::RESET_ALL),
        (pad::LEFT_SHOULDER, f1::PREV_PAGE),
        (pad::RIGHT_SHOULDER, f1::NEXT_PAGE),
    ];
    let buttons = of.iter().filter(|(button, _)| held & button != 0).fold(0, |all, (_, what)| all | what);
    buttons | far(now.left_y, f1::DOWN, f1::UP) | far(now.left_x, f1::LEFT, f1::RIGHT)
}

/// What a wish for the menu means on the achievements' page.
fn there(what: u32) -> Option<Go> {
    let of = [
        (f1::UP, Go::Up),
        (f1::DOWN, Go::Down),
        (f1::LEFT, Go::PageBefore),
        (f1::RIGHT, Go::PageAfter),
        (f1::CONFIRM, Go::Pin),
        (f1::BACK, Go::Back),
        (f1::PREV_PAGE, Go::TabBefore),
        (f1::NEXT_PAGE, Go::TabAfter),
        (f1::RESET, Go::Order),
    ];
    of.into_iter().find(|&(bit, _)| what & bit != 0).map(|(_, go)| go)
}

/// What the thread has.
#[derive(Default)]
struct Panels {
    /// The keys that are held, and the pad's buttons as they were.
    keys: Vec<u8>,
    pad: u32,
    /// A box in the menu takes text, and the window was told.
    typing: bool,
    /// What the menu was when it was painted last ([`f1::overlay::changed`]).
    menu: u64,
    /// The achievements' page as it was painted last.
    awards: Option<awards::HubView>,
    /// What the pad held there.
    held: u32,
    /// When a direction that is held on a pad counts again on that page.
    again: Option<Instant>,
    /// The figures: how much of them is painted, and when they are painted anew.
    figures: u8,
    load: Option<Load>,
    overlay: overlay::Overlay,
    next: Option<Instant>,
    notices: Notices,
    /// What limits the frames is painted.
    limits: bool,
    /// The frame rate is, while there are no figures.
    rate: Option<overlay::line::Line>,
    /// The panels as they were painted last: the menu, the figures, what limits the frames, the achievements' page or the frame rate.
    painted: [Option<Arc<Pane>>; 6],
    /// Active UniversalToast panes (up to 3 stacked TopQuick + optional BottomWide).
    notice_panes: Vec<Arc<Pane>>,
    /// The size of the picture they were painted for.
    picture: [u32; 2],
    failed: bool,
}

impl Panels {
    /// How often the menu looks at pads and the mouse while it is open, and at pads that might open it.
    const OPEN: Duration = Duration::from_millis(10);
    const CLOSED: Duration = Duration::from_millis(50);
    /// How often there are new figures.
    const FIGURES: Duration = overlay::EVERY;

    fn run(mut self, heard: &Receiver<Event>) {
        loop {
            let now = Instant::now();
            let look = if open() { Self::OPEN } else { Self::CLOSED };
            let next = self.next.into_iter().chain(self.notices.next_tick(now)).min();
            let wait = next.map_or(look, |next| next.saturating_duration_since(now).min(look));
            let event = heard.recv_timeout(wait);
            let event = match event {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            self.turn(event, Instant::now());
        }
    }

    fn turn(&mut self, event: Option<Event>, now: Instant) {
        let packed = PICTURE.load(Relaxed);
        let picture = [(packed >> 32) as u32, packed as u32];
        let another = std::mem::replace(&mut self.picture, picture) != picture;
        let figures = FIGURES.load(Relaxed);
        let asked = matches!(event, Some(Event::Menu));
        let of_page = matches!(event, Some(Event::Page));
        let event_key = match event {
            Some(Event::Key { vk, down: true }) => Some((vk, self.keys.contains(&vk))),
            _ => None,
        };
        match event {
            Some(Event::Key { vk, down }) => {
                self.keys.retain(|&held| held != vk);
                if down {
                    self.keys.push(vk);
                }
            }
            Some(Event::Away) => self.keys.clear(),
            Some(Event::Text(text)) => f1::typed(&text),
            _ => {}
        }
        let limits = rows::limits();
        let rate = figures == 0 && rows::fps_line();
        let another_kind = figures != self.figures || limits != self.limits || rate != self.rate.is_some();
        let figures_due = (figures > 0 || limits || rate) && (another || another_kind || self.next.is_none_or(|next| now >= next));
        if awards_page::is_open() && !OPEN.load(Relaxed) {
            self.ask_awards(event_key, now);
        } else {
            self.ask_menu(asked);
        }
        // (Its pictures come later than the page.)
        let awards = awards_page::shown();
        let awards_changed = awards != self.awards || (awards.is_some() && (another || of_page));
        self.awards = awards;
        let menu = f1::overlay::changed();
        let menu_changed = std::mem::replace(&mut self.menu, menu) != menu || another && open();
        // (Without a picture nobody would see it: it waits.)
        let notice_changed = picture[0] != 0 && (self.notices.turn(now) || self.notices.showing() || another);
        if !menu_changed && !awards_changed && !figures_due && !notice_changed && !another_kind {
            return;
        }
        (self.figures, self.limits) = (figures, limits);
        if rate != self.rate.is_some() {
            (self.rate, self.painted[5]) = (rate.then(Default::default), None);
        }
        if picture[0] == 0 {
            return;
        }
        if menu_changed {
            let began = Instant::now();
            self.painted[0] = f1::overlay::painted((picture[0], picture[1])).map(Arc::new);
            tracing::debug!("panels: the menu is painted in {:.1} ms", began.elapsed().as_secs_f32() * 1000.0);
        }
        if awards_changed {
            self.painted[4] = self.awards.as_ref().and_then(|view| awards::paint(view, picture)).map(Arc::new);
        }
        if notice_changed {
            self.notice_panes = if building::active() { Vec::new() } else { self.notices.panes(picture, now) };
        }
        if figures == 0 {
            (self.painted[1], self.overlay) = (None, Default::default());
        }
        if !limits {
            self.painted[3] = None;
        }
        if figures < overlay::MEDIUM && !limits {
            self.load = None;
        }
        if figures == 0 && !limits && !rate {
            self.next = None;
        } else if figures_due {
            self.next = Some(now + Self::FIGURES);
            let more = figures >= overlay::MEDIUM;
            let mut numbers = Figures::of_frames(&render::frames::last_minute_gameplay());
            numbers.shown = render::frames::with_generated();
            numbers.less = render::streamline::less();
            if more || limits {
                self.load.get_or_insert_with(Load::default).fill(&mut numbers, now);
            }
            if let Some(line) = &mut self.rate {
                self.painted[5] = line.pane(numbers.frame, numbers.shown, picture);
            }
            let other = if settings::panel_left() { Place::Right } else { Place::Left };
            if figures > 0 {
                // Pure reMono Neon Sunset Glass overlay (zero upstream text-table fallback).
                self.painted[1] = self.overlay.pane(&numbers, figures, picture, now);
            }
            if limits {
                self.painted[3] = self.paint(&limits::page(&numbers, &limits::Also::now()), settings::panel_scale(), other);
            }
        }
        let mut panes: Vec<_> = self.painted.iter().rev().flatten().cloned().collect();
        panes.extend(self.notice_panes.iter().cloned());
        let any = !panes.is_empty();
        *lock(&PANES) = panes;
        ANY.store(any, Release);
    }

    /// The menu gets what is held, and does what comes of it.
    fn ask_menu(&mut self, by_pad: bool) {
        let pads = remono_input::pads_now();
        // (The combination of buttons for it never comes here: `remono_input` hears it, and keeps it from everyone else.)
        let held = wanted(&self.keys) | wanted_of_pad(&pads) | if by_pad { f1::TOGGLE } else { 0 };
        let new = pads.buttons & !self.pad;
        self.pad = pads.buttons;
        if !self.keys.is_empty() || new != 0 || by_pad {
            f1::from_pad(self.keys.is_empty());
        }
        OPEN.store(f1::input_with_state(held, pads.buttons, &self.keys), Relaxed);
        let typing = f1::takes_text();
        if std::mem::replace(&mut self.typing, typing) != typing {
            crate::system::window::takes_text(typing);
        }
    }

    /// The keys and pads on the achievements' page. `key`: one that went down, and whether it was down already.
    fn ask_awards(&mut self, key: Option<(u8, bool)>, now: Instant) {
        const AROUND: u32 = f1::UP | f1::DOWN | f1::LEFT | f1::RIGHT;
        if let Some((vk, again)) = key
            && let Some(what) = there(if vk == 0x08 { f1::BACK } else { wanted(&[vk]) })
            && (!again || wanted(&[vk]) & AROUND != 0)
        {
            awards_page::go(what, false);
        }
        let pads = remono_input::pads_now();
        let held = wanted_of_pad(&pads);
        // (What was held while the page opened was meant for the game.)
        let before = if self.awards.is_none() { held } else { self.held };
        self.held = held;
        self.pad = pads.buttons;
        let mut what = held & !before;
        if what & AROUND != 0 {
            self.again = Some(now + Duration::from_millis(350));
        } else if held & AROUND == 0 {
            self.again = None;
        } else if self.again.is_some_and(|at| now >= at) {
            self.again = Some(now + Duration::from_millis(90));
            what |= held & AROUND;
        }
        if let Some(what) = there(what) {
            awards_page::go(what, true);
        }
    }

    /// A panel for the picture as it is; `scale`: of the usual size of its text.
    fn paint(&mut self, page: &Page, scale: f32, place: Place) -> Option<Arc<Pane>> {
        let [width, height] = self.picture.map(|n| n as f32);
        // Text is a little over a sixtieth of the picture high, and smaller where the panel would not fit.
        let em = (height / 64.0 * scale).min(0.94 * width / page.size[0]).min(0.94 * height / page.size[1]).max(6.0);
        match paint::paint(page, em) {
            Ok((size, texels)) => {
                let free = [0, 1].map(|i| self.picture[i].saturating_sub(size[i]));
                let margin = em.round() as u32;
                let at = match place {
                    Place::Left => free.map(|n| margin.min(n)),
                    Place::Right => [free[0].saturating_sub(margin), margin.min(free[1])],
                };
                Some(Arc::new(Pane { at, size, texels }))
            }
            Err(why) => {
                if !std::mem::replace(&mut self.failed, true) {
                    tracing::warn!("panels: {why}");
                }
                None
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Place {
    Left,
    Right,
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_first_four_keys_can_be_left_to_mods() {
        let free = |open, ours| (0x70..=0x7b).filter(|&key| super::left_alone(key, open, ours)).collect::<Vec<usize>>();
        assert_eq!(free(false, false), [0x70, 0x71, 0x72, 0x73], "F10 opens the menu still");
        assert!(free(false, true).is_empty() && free(true, false).is_empty() && free(true, true).is_empty());
    }

    #[test]
    fn f10_can_rest_as_long_as_f1_opens_the_menu() {
        let rests = |open, panel_keys, opens| (0x70..=0x7b).filter(|&key| super::f10_rests(key, open, panel_keys, opens)).collect::<Vec<usize>>();
        assert_eq!(rests(false, true, false), [0x79]);
        assert!(rests(false, false, false).is_empty(), "with F1 left to mods F10 is the only way in");
        assert!(rests(true, true, false).is_empty() && rests(false, true, true).is_empty());
    }

    use super::*;

    #[test]
    fn keys_and_pads_ask_the_menu() {
        assert_eq!((wanted(&[0x70]), wanted(&[0x26, 0x0d]), wanted(b"W")), (f1::TOGGLE, f1::UP | f1::CONFIRM, 0));
        const RIGHT: isize = 1 << 24;
        assert_eq!([which(0x11, 0), which(0x11, RIGHT), which(0x12, RIGHT), which(b'Q'.into(), RIGHT)], [0xa2, 0xa3, 0xa5, b'Q']);
        // (The left and the right one have places of their own on every keyboard.)
        assert_eq!([which(0x10, 0x2a << 16), which(0x10, 0x36 << 16)], [0xa0, 0xa1]);
        // Without the thread nobody would close it again.
        assert!([0x70, 0x79].iter().all(|&key| !message(WM_KEYDOWN, key, 0)) && !open());
        asked(Asked::Menu);
        assert!(!open());
    }

    #[test]
    fn ctrl_f12_makes_a_bundle_once_and_f12_alone_stays_the_screenshot() {
        const F12: usize = 0x7B;
        assert_eq!(bundle_chord(F12, || true, false), Some(Chord::Pressed));
        assert_eq!(bundle_chord(F12, || true, true), Some(Chord::Held), "held: still ours, and nothing more is made");
        assert_eq!(bundle_chord(F12, || false, false), None);
        assert!(screenshot::is_key(F12));
        assert_eq!(bundle_chord(0x70, || true, false), None);
    }

    #[test]
    fn fastermp_remap_keeps_bare_f9_free_and_uses_shift_f9() {
        assert!(f9_triggers_hud(false, false));
        assert!(f9_triggers_hud(true, false));
        assert!(!f9_triggers_hud(false, true));
        assert!(f9_triggers_hud(true, true));
    }

    #[test]
    fn a_pad_goes_through_the_menu() {
        let of = |buttons, left_x, left_y| wanted_of_pad(&pad::PadState { buttons, left_x, left_y, ..Default::default() });
        assert_eq!([of(pad::A, 0.0, 0.9), of(0, -0.7, 0.3)], [f1::CONFIRM | f1::UP, f1::LEFT]);
    }
}
