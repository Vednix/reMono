//! The modern reMono F10 Settings Overlay: toggled with F10, driven by a
//! controller, keyboard, or full interactive mouse (hover, click tabs, 1-click
//! `<` / `>` option stepping, click-to-open dropdown option picker, FOV slider
//! drag, scroll wheel, and right-click).
//! While open (and until inputs release after closing), game input is held back.
//! Drawn via `larp_gpu::overlay::menu_ui` with continuous 720p–4K scaling and
//! extensible multi-language support synced with the reMono Launcher.

mod fov;
mod i18n;

use std::time::{Duration, Instant};

use larp_game::settings::{Page, Target, When};
use larp_gpu::overlay::{
    self,
    menu_ui::{
        self, DROPDOWN_MAX_VISIBLE, DropdownView, MenuHit, MenuRow, MenuView, RowBadge, RowControl,
        SIMPLE_VISIBLE_ROWS, VISIBLE_ROWS,
    },
    perf as perf_hud,
    perf_ui::GraphStyle,
};

use crate::modules::gameinput::{
    haptics,
    mnk::{self, MenuMouseEvent},
    playstation, touchpad,
};
use crate::vehicle::AutoCenterMode;

use super::{Pick, QUEUED, RUN_OUTPUT, State, save_choice, state};
use i18n::Lang;

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
pub const TOGGLE: u32 = 0x100;
/// F7 switches the `first_person` option even when the menu is closed.
pub const FIRST_PERSON: u32 = 0x200;
/// Y / Triangle toggles Simple <-> Advanced mode while F10 is open.
pub const MODE_TOGGLE: u32 = 0x400;

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

const VISIBLE: usize = VISIBLE_ROWS;
const SIMPLE_VISIBLE: usize = SIMPLE_VISIBLE_ROWS;

const PAGE_COUNT: usize = 9;
const DUALSENSE_PAGE: usize = 7;
const CONTROLS_PAGE: usize = 8;

const SIMPLE_PAGE_COUNT: usize = 4;
const SIMPLE_CONTROLS_HUD_PAGE: usize = 3;

/// Curated most-used graphics & performance settings shown on Simple Tab 0 ("Quick").
const SIMPLE_QUICK_KEYS: &[&str] = &[
    "upscaler",
    "upscaler_mode",
    "ray_reconstruction",
    "frame_generation",
    "frame_generator",
    "reflex",
    "frame_rate",
    "hdr",
    "motion_blur",
    "reflection_quality",
    "global_illumination_quality",
];

/// Curated display, image & camera settings shown on Simple Tab 2 ("Display").
const SIMPLE_DISPLAY_KEYS: &[&str] = &[
    "display_mode",
    "hdr",
    "frame_rate",
    "sync_interval",
    "panel_scale",
    "scaling_mode",
    "taa",
    "gamma",
    "motion_blur",
    "depth_of_field",
    "lighting_quality",
    "reflection_quality",
    "global_illumination_quality",
    "directional_shadow_quality",
    "first_person",
    "first_person_fov",
];

/// Unified rows shown on Simple Tab 3 ("Controls & HUD"): live F9 HUD controls,
/// live DualSense / DualShock 4 controls (no restart), and quick mouse/keyboard controls.
#[derive(Clone, Copy, Debug)]
enum SimpleHudRow {
    PerfHudMode,
    PerfGraphStyle,
    DualSense(DualSenseRow),
    Control(ControlRow),
}

const SIMPLE_HUD_ROWS: &[SimpleHudRow] = &[
    SimpleHudRow::PerfHudMode,
    SimpleHudRow::PerfGraphStyle,
    SimpleHudRow::DualSense(DualSenseRow::ConnectionStatus),
    SimpleHudRow::DualSense(DualSenseRow::TriggerIntensity),
    SimpleHudRow::DualSense(DualSenseRow::LightBar),
    SimpleHudRow::DualSense(DualSenseRow::HapticsMode),
    SimpleHudRow::DualSense(DualSenseRow::HapticsGain),
    SimpleHudRow::DualSense(DualSenseRow::TouchpadMode),
    SimpleHudRow::Control(ControlRow::AimSensitivity),
    SimpleHudRow::Control(ControlRow::StickSensitivity),
    SimpleHudRow::Control(ControlRow::InvertY),
    SimpleHudRow::Control(ControlRow::SprintMode),
    SimpleHudRow::Control(ControlRow::PromptStyle),
];

const PERF_HUD_MODES: &[perf_hud::Size] = &[
    perf_hud::Size::Off,
    perf_hud::Size::MiniLarp,
    perf_hud::Size::MiniStrip,
    perf_hud::Size::Summary,
    perf_hud::Size::Full,
    perf_hud::Size::Advanced,
];

const PERF_GRAPH_STYLES: &[GraphStyle] = &[GraphStyle::Equalizer, GraphStyle::Sparkline];

/// Maps each `SETTINGS` key to one of the 7 settings categories (`0..DUALSENSE_PAGE`).
pub(super) fn page_of_key(key: &str) -> usize {
    match key {
        // 0: Display
        "display_mode"
        | "hdr"
        | "frame_rate"
        | "sync_interval"
        | "panel_scale"
        | "scaling_mode"
        | "taa"
        | "vrs_enabled"
        | "map_msaa" => 0,

        // 1: Upscaling & FG
        "upscaler"
        | "upscaler_mode"
        | "upscaler_sharpening"
        | "upscaler_sharpener"
        | "ray_reconstruction"
        | "neural_rendering"
        | "neural_rendering_scale"
        | "neural_rendering_color_tone"
        | "frame_generation"
        | "frame_generator"
        | "reflex"
        | "frame_warp"
        | "sharpen_intensity" => 1,

        // 2: Performance
        "draw_scale"
        | "crowd_density"
        | "traffic_density"
        | "desired_fps"
        | "graphics_quality_preset"
        | "lod_scale"
        | "grass_lod"
        | "small_cull_threshold"
        | "imposter_quality"
        | "vehicle_lod_bias"
        | "vehicle_hd_count"
        | "async_compute_enabled"
        | "transfer_queues_enabled" => 2,

        // 3: Image & Effects
        "gamma"
        | "motion_blur"
        | "motion_blur_limit"
        | "motion_blur_scale"
        | "depth_of_field"
        | "vignette"
        | "aim_vignette"
        | "dark_edges"
        | "heat_haze"
        | "lighting_quality"
        | "reflection_quality"
        | "mirror_quality"
        | "particle_quality"
        | "volumetrics_quality"
        | "volumetrics_lighting_quality"
        | "volumetrics_raymarch_resolution_unclamped"
        | "water_quality"
        | "water_lighting_quality"
        | "water_simulation_quality"
        | "water_surface_wave_sim_quality"
        | "water_tessellation_quality"
        | "water_reflection_res_x"
        | "water_reflection_res_y"
        | "water_reflection_ssr"
        | "timecycle_quality"
        | "lens_flares_screen_res_div_exponent"
        | "ssro_sample_count" => 3,

        // 4: Ray Tracing & Shadows
        "bvh_quality"
        | "global_illumination_quality"
        | "rt_directional_shadows"
        | "rt_local_shadows"
        | "rt_lod_light_shadows"
        | "rt_dynamic_shadows"
        | "directional_shadow_quality"
        | "local_shadow_quality"
        | "directional_screen_space_shadow_quality"
        | "shadow_soft_shadows"
        | "shadow_alpha_shadow_quality"
        | "shadow_alpha_tinted_shadows"
        | "shadow_grass_shadows"
        | "shadow_long_shadows"
        | "shadow_particle_shadows"
        | "world_height_shadow_quality" => 4,

        // 6: Camera & Game
        "first_person" | "first_person_fov" => 6,

        // 5: Textures & World (explicit + fallback for any future world/texture settings)
        _ => 5,
    }
}

const AIM_SENS_STEPS: &[f32] = &[
    0.0004, 0.0006, 0.0008, 0.0010, 0.0012, 0.0015, 0.0018, 0.0022, 0.0026, 0.0030, 0.0040, 0.0050,
    0.0060,
];

const STICK_SENS_STEPS: &[f32] = &[0.045, 0.075, 0.100, 0.135, 0.175, 0.220, 0.280, 0.350];

// --- DualSense & DualShock 4 live controls (no restart required) ---

const DS_TRIGGER_SPECS: &[&str] = &["off", "weak", "medium", "strong"];
const DS_LIGHTBAR_SPECS: &[&str] = &["dynamic", "off", "blue", "red", "amber", "magenta", "white"];
const DS_HAPTICS_SPECS: &[&str] = &["auto", "on", "off"];
const DS_HAPTICS_GAIN_DB: &[i32] = &[-12, -6, 0, 4, 8, 12, 16];
const DS_TOUCHPAD_SPECS: &[&str] = &["full", "map", "split", "off"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DualSenseRow {
    ConnectionStatus,
    TriggerIntensity,
    LightBar,
    HapticsMode,
    HapticsGain,
    TouchpadMode,
}

const DUALSENSE_ROWS: &[DualSenseRow] = &[
    DualSenseRow::ConnectionStatus,
    DualSenseRow::TriggerIntensity,
    DualSenseRow::LightBar,
    DualSenseRow::HapticsMode,
    DualSenseRow::HapticsGain,
    DualSenseRow::TouchpadMode,
];

#[derive(Clone, Copy, Debug)]
enum ControlRow {
    AimSensitivity,
    StickSensitivity,
    InvertY,
    SprintMode,
    KeyboardDriving,
    VehicleAutoCenter,
    NativeActions,
    WheelWeaponSwitch,
    PromptStyle,
    Bind(usize),
    ResetDefaults,
}

fn control_rows() -> Vec<ControlRow> {
    let mut rows = vec![
        ControlRow::AimSensitivity,
        ControlRow::StickSensitivity,
        ControlRow::InvertY,
        ControlRow::SprintMode,
        ControlRow::KeyboardDriving,
        ControlRow::VehicleAutoCenter,
        ControlRow::NativeActions,
        ControlRow::WheelWeaponSwitch,
        ControlRow::PromptStyle,
    ];
    for i in 0..mnk::CONTROLS.len() {
        rows.push(ControlRow::Bind(i));
    }
    rows.push(ControlRow::ResetDefaults);
    rows
}

fn nearest_idx(steps: &[f32], cur: f32) -> usize {
    steps
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - cur).abs().total_cmp(&(*b - cur).abs()))
        .map_or(0, |(i, _)| i)
}

fn nearest_i32_idx(steps: &[i32], cur: i32) -> usize {
    steps
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| (**v - cur).abs())
        .map_or(0, |(i, _)| i)
}

#[derive(Clone, Copy, Debug)]
struct Rebind {
    control_idx: usize,
    /// Wait for the Enter/A press that started rebinding to be released first.
    wait_release: bool,
}

#[derive(Clone, Debug)]
struct OpenDropdown {
    page: usize,
    row_idx: usize,
    anchor_slot: usize,
    /// Underlying choice indices (`0..n`), excluding hidden options.
    choice_indices: Vec<usize>,
    /// Formatted localized display labels matching `choice_indices`.
    items: Vec<String>,
    /// Index into `items` currently selected/highlighted.
    selected_idx: usize,
    /// Index into `items` currently hovered by the mouse cursor.
    hovered_idx: Option<usize>,
    /// First visible item in the dropdown viewport.
    scroll_top: usize,
}

impl OpenDropdown {
    fn keep_selected_visible(&mut self) {
        let total = self.items.len();
        if total <= DROPDOWN_MAX_VISIBLE {
            self.scroll_top = 0;
            return;
        }
        let max_top = total - DROPDOWN_MAX_VISIBLE;
        self.scroll_top = self.scroll_top.min(max_top);
        if self.selected_idx < self.scroll_top {
            self.scroll_top = self.selected_idx;
        } else if self.selected_idx >= self.scroll_top + DROPDOWN_MAX_VISIBLE {
            self.scroll_top = self.selected_idx + 1 - DROPDOWN_MAX_VISIBLE;
        }
    }

    fn to_view(&self) -> DropdownView {
        DropdownView {
            anchor_slot: self.anchor_slot,
            items: self.items.clone(),
            selected_idx: self.selected_idx,
            hovered_idx: self.hovered_idx,
            scroll_top: self.scroll_top,
        }
    }
}

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    /// False = sleek right-docked Simple drawer (default); True = full 9-tab Advanced panel.
    pub(super) advanced_mode: bool,
    page: usize,
    /// Per category: the option the cursor is on and the first one shown.
    cursor: [usize; PAGE_COUNT],
    top: [usize; PAGE_COUNT],
    /// Preserved page/cursor/scroll state of the inactive mode (`Simple` <-> `Advanced`).
    other_page: usize,
    other_cursor: [usize; PAGE_COUNT],
    other_top: [usize; PAGE_COUNT],
    /// Edge-detection for `M` (mode toggle) and `Tab` (next tab) while open.
    m_held: bool,
    tab_held: bool,
    /// While a value is being chosen via keyboard/gamepad: its index in the option's picks.
    edit: Option<usize>,
    /// Active mouse click-to-open dropdown option picker.
    dropdown: Option<OpenDropdown>,
    /// Present only while the FOV row is visible in the active category.
    slider: Option<fov::Slider>,
    /// Visible slot currently being dragged with the mouse on the FOV slider.
    slider_drag_slot: Option<usize>,
    /// Hover feedback from the mouse cursor.
    hovered_tab: Option<usize>,
    hovered_row: Option<usize>,
    hovered_close: bool,
    hovered_mode_toggle: Option<bool>,
    /// While listening for a key or Mouse1..Mouse5 click to rebind.
    rebind: Option<Rebind>,
    /// Swallow keys until all keys are released after a rebind finishes.
    rebind_swallow: bool,
    /// What was held at the last poll.
    held: u32,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Closed, and the title gets nothing until all is let go.
    swallow: bool,
    /// A line for the next panel (status / feedback note).
    note: Option<String>,
    /// Last input device rendered into footer hints (triggers instant refresh on switch).
    last_hint_device: Option<crate::modules::gameinput::LastInput>,
}

fn active_page_count(s: &State) -> usize {
    if s.menu.advanced_mode { PAGE_COUNT } else { SIMPLE_PAGE_COUNT }
}

fn active_visible(s: &State) -> usize {
    if s.menu.advanced_mode { VISIBLE } else { SIMPLE_VISIBLE }
}

fn set_advanced_mode(s: &mut State, advanced: bool) {
    if s.menu.advanced_mode == advanced {
        return;
    }
    fov::cancel(s);
    s.menu.slider = None;
    s.menu.slider_drag_slot = None;
    s.menu.edit = None;
    s.menu.dropdown = None;
    s.menu.note = None;
    s.menu.hovered_tab = None;
    s.menu.hovered_row = None;
    s.menu.hovered_mode_toggle = None;
    std::mem::swap(&mut s.menu.page, &mut s.menu.other_page);
    std::mem::swap(&mut s.menu.cursor, &mut s.menu.other_cursor);
    std::mem::swap(&mut s.menu.top, &mut s.menu.other_top);
    s.menu.advanced_mode = advanced;
    let count = active_page_count(s);
    s.menu.page %= count;
}

/// Curated option indices for Simple mode tabs `0..=2`.
fn on_simple_page(s: &State, page: usize) -> Vec<usize> {
    match page {
        0 => SIMPLE_QUICK_KEYS
            .iter()
            .filter_map(|&key| {
                s.opts
                    .iter()
                    .position(|o| !o.def.at_launch() && !o.def.ini_only() && o.def.key == key)
            })
            .collect(),
        1 => on_page(s, 1),
        2 => SIMPLE_DISPLAY_KEYS
            .iter()
            .filter_map(|&key| {
                s.opts
                    .iter()
                    .position(|o| !o.def.at_launch() && !o.def.ini_only() && o.def.key == key)
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn active_setting_list(s: &State, page: usize) -> Vec<usize> {
    if s.menu.advanced_mode {
        on_page(s, page)
    } else {
        on_simple_page(s, page)
    }
}

/// The options of settings category `page` (tested options first, then untested).
pub(super) fn on_page(s: &State, page: usize) -> Vec<usize> {
    if page >= DUALSENSE_PAGE {
        return Vec::new();
    }
    let mut tested = Vec::new();
    let mut untested = Vec::new();
    for i in 0..s.opts.len() {
        let def = s.opts[i].def;
        if def.at_launch() || def.ini_only() {
            continue;
        }
        if page_of_key(def.key) == page {
            if def.page == Page::Untested {
                untested.push(i);
            } else {
                tested.push(i);
            }
        }
    }
    tested.extend(untested);
    tested
}

fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

/// Hide choices the active profile, output or generator cannot use:
/// - Native (DLAA 100%) when the active profile/upscaler cannot run it;
/// - Frame Generation 3x/4x when the active generator caps at 2x (e.g. AMD FSR 3.1).
fn hidden(def: &larp_game::settings::Setting, index: usize) -> bool {
    if matches!(def.target, Target::UpscalerScale)
        && pick(index).is_some_and(|i| def.choices[i].value == 1.0)
        && !larp_gpu::dlss::native_available()
    {
        return true;
    }
    if matches!(def.target, Target::FrameGeneration)
        && let Some(i) = pick(index)
        && def.choices[i].value > 1.0
    {
        if let Ok((_gen, most)) = larp_gpu::dlssfg::offered()
            && def.choices[i].value > f64::from(most)
        {
            return true;
        }
    }
    false
}

/// The next choice from `from` by `step` (1 or `n - 1`) of `n`, past hidden choices.
fn step_choice(def: &larp_game::settings::Setting, from: usize, step: usize, n: usize) -> usize {
    let mut at = from;
    for _ in 0..n {
        at = (at + step) % n;
        if !hidden(def, at) {
            break;
        }
    }
    at
}

/// Opens the F10 overlay directly (e.g. from the native Pause Menu entry).
pub fn open_from_pause_menu() {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    if s.menu.open {
        return;
    }
    s.menu.open = true;
    s.menu.swallow = true;
    s.menu.dropdown = None;
    s.menu.hovered_tab = None;
    s.menu.hovered_row = None;
    s.menu.hovered_close = false;
    s.menu.hovered_mode_toggle = None;
    s.menu.last_hint_device = crate::modules::gameinput::last_input();
    mnk::clear_menu_mouse();
    show(s);
}

/// The menu's share of a poll of the input (without raw keyboard keys).
pub fn input(held: u32, anything: bool) -> bool {
    input_with_keys(held, anything, &[])
}

/// The menu's share of a poll of the input: `held` actions, `anything` pressed,
/// and `raw_vks` (currently held keyboard virtual keys for live key rebinding).
/// Returns true if the title is to get no input from this poll.
pub fn input_with_keys(held: u32, anything: bool, raw_vks: &[u8]) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };

    // While listening for a rebind, capture the next keyboard key or Mouse1..Mouse5 click.
    if s.menu.open
        && let Some(mut rb) = s.menu.rebind
    {
        if rb.wait_release {
            mnk::set_capturing_rebind(false);
            let _ = mnk::take_rebind_mouse_vk();
            mnk::clear_menu_mouse();
            if (held & CONFIRM) == 0 && raw_vks.is_empty() {
                rb.wait_release = false;
                s.menu.rebind = Some(rb);
                mnk::set_capturing_rebind(true);
            }
            s.menu.held = held;
            return true;
        }
        let is_modifier = |vk: u8| matches!(vk, 0x10..=0x12 | 0xA0..=0xA5);
        let key_vk = mnk::take_rebind_mouse_vk()
            .or_else(|| raw_vks.iter().copied().find(|&vk| vk != 0 && !is_modifier(vk)))
            .or_else(|| raw_vks.iter().copied().find(|&vk| vk != 0));
        if let Some(vk) = key_vk {
            let lang = Lang::current();
            mnk::set_capturing_rebind(false);
            mnk::clear_menu_mouse();
            if vk == 0x79 /* VK_F10 */ {
                close(s);
                s.menu.held = held;
                return true;
            }
            s.menu.rebind = None;
            s.menu.rebind_swallow = true;
            let meta = mnk::CONTROLS[rb.control_idx];
            if vk == 0x1B /* Esc */ {
                s.menu.note = Some(match lang {
                    Lang::En => "Rebind cancelled.".to_owned(),
                    Lang::PtBr => "Atribuição cancelada.".to_owned(),
                });
            } else if vk == 0x2E /* Delete */ {
                s.menu.note = Some(match mnk::set_binding(meta.key, None) {
                    Ok(path) => {
                        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("bindings.ini");
                        match lang {
                            Lang::En => format!("Cleared {} (saved {fname}).", meta.label),
                            Lang::PtBr => format!("Tecla removida de {} (salvo em {fname}).", meta.label),
                        }
                    }
                    Err(e) => match lang {
                        Lang::En => format!("Cleared {}, could not save ({e}).", meta.label),
                        Lang::PtBr => format!("Removido {}, falha ao salvar ({e}).", meta.label),
                    },
                });
            } else {
                let name = mnk::vk_name(vk);
                s.menu.note = Some(match mnk::set_binding(meta.key, Some(vk)) {
                    Ok(path) => {
                        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("bindings.ini");
                        match lang {
                            Lang::En => format!("Bound {} -> {name} ({fname}).", meta.label),
                            Lang::PtBr => format!("{} -> {name} ({fname}).", meta.label),
                        }
                    }
                    Err(e) => match lang {
                        Lang::En => format!("Could not bind {} -> {name} ({e}).", meta.label),
                        Lang::PtBr => format!("Falha ao atribuir {} -> {name} ({e}).", meta.label),
                    },
                });
            }
            show(s);
        }
        s.menu.held = held;
        return true;
    }

    if s.menu.open && s.menu.rebind_swallow {
        let _ = mnk::take_rebind_mouse_vk();
        mnk::clear_menu_mouse();
        if raw_vks.is_empty() && held == 0 {
            s.menu.rebind_swallow = false;
        }
        s.menu.held = held;
        return true;
    }

    let pressed = held & !s.menu.held;
    s.menu.held = held;
    if pressed & FIRST_PERSON != 0
        && let Some(o) = s.opts.iter().position(|o| o.def.target == Target::FirstPerson)
    {
        let next_on = !crate::firstperson::on();
        change(s, o, Some(usize::from(next_on)));
        let (label, status) = match (Lang::current(), next_on) {
            (Lang::PtBr, true) => ("Câmera 1ª Pessoa · F7 p/ sair", "ATIVADA"),
            (Lang::PtBr, false) => ("Câmera 3ª Pessoa · F7 alterna", "RESTAURADA"),
            (Lang::En, true) => ("First-Person Camera · F7 to exit", "ON"),
            (Lang::En, false) => ("Third-Person Camera · F7 toggles", "RESTORED"),
        };
        larp_gpu::overlay::show_hotkey_toast("F7", label, status, next_on);
        if s.menu.open {
            show(s);
        }
    }
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close(s);
        } else {
            s.menu.open = true;
            s.menu.swallow = false;
            s.menu.dropdown = None;
            s.menu.hovered_tab = None;
            s.menu.hovered_row = None;
            s.menu.hovered_close = false;
            s.menu.hovered_mode_toggle = None;
            s.menu.m_held = raw_vks.contains(&0x4D);
            s.menu.tab_held = raw_vks.contains(&0x09);
            mnk::clear_menu_mouse();
            show(s);
        }
        return true;
    }
    if !s.menu.open {
        mnk::clear_menu_mouse();
        if s.menu.swallow && anything {
            return true;
        }
        s.menu.swallow = false;
        return false;
    }

    let m_down = raw_vks.contains(&0x4D);
    let m_pressed = m_down && !s.menu.m_held;
    s.menu.m_held = m_down;

    let tab_down = raw_vks.contains(&0x09);
    let tab_pressed = tab_down && !s.menu.tab_held;
    s.menu.tab_held = tab_down;

    let now = Instant::now();
    let mut act = pressed;
    if tab_pressed && (act & (PREV_PAGE | NEXT_PAGE)) == 0 {
        let shift = raw_vks.iter().any(|&vk| matches!(vk, 0x10 | 0xA0 | 0xA1));
        act |= if shift { PREV_PAGE } else { NEXT_PAGE };
    }
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }

    let mut dirty = false;
    let cur_dev = crate::modules::gameinput::last_input();
    if cur_dev != s.menu.last_hint_device {
        s.menu.last_hint_device = cur_dev;
        dirty = true;
    }
    if m_pressed || (pressed & MODE_TOGGLE) != 0 {
        set_advanced_mode(s, !s.menu.advanced_mode);
        dirty = true;
    }
    if act != 0 {
        act_on(s, act);
        dirty = true;
    }
    if s.menu.open && process_mouse_events(s) {
        dirty = true;
    }
    if dirty && s.menu.open {
        show(s);
    }
    s.menu.open || s.menu.swallow
}

fn switch_page(s: &mut State, new_page: usize) {
    let count = active_page_count(s);
    let new_page = new_page % count;
    if s.menu.page == new_page {
        return;
    }
    fov::cancel(s);
    s.menu.slider = None;
    s.menu.slider_drag_slot = None;
    s.menu.edit = None;
    s.menu.dropdown = None;
    s.menu.note = None;
    s.menu.hovered_row = None;
    s.menu.page = new_page;
}

fn step_setting_immediate(s: &mut State, o: usize, forward: bool) {
    let lang = Lang::current();
    if let Some(var) = s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
        s.menu.note = Some(i18n::fixed_by_env_note(var, lang));
        return;
    }
    let def = s.opts[o].def;
    let cur = index(s.opts[o].wanted);
    let n = def.choices.len() + 1;
    let step = if forward { 1 } else { n - 1 };
    let next = step_choice(def, cur, step, n);
    s.menu.edit = None;
    s.menu.dropdown = None;
    s.menu.note = None;
    if !hidden(def, next) {
        change(s, o, pick(next));
    }
}

fn step_dualsense_immediate(s: &mut State, row: DualSenseRow, forward: bool) {
    let n = dualsense_choice_count(row);
    if n == 0 {
        return;
    }
    let cur = dualsense_current_idx(row);
    let next = if forward { (cur + 1) % n } else { (cur + n - 1) % n };
    s.menu.edit = None;
    s.menu.dropdown = None;
    apply_dualsense_choice(s, row, next);
}

fn step_control_immediate(s: &mut State, row: ControlRow, forward: bool) {
    let lang = Lang::current();
    if !mnk::enabled() {
        s.menu.note = Some(match lang {
            Lang::En => "Mouse & Keyboard inactive (check Enabled=1 or bindings.ini syntax).".to_owned(),
            Lang::PtBr => "Mouse e Teclado inativos (verifique Enabled=1 ou bindings.ini).".to_owned(),
        });
        return;
    }
    let n = control_choice_count(row);
    if n == 0 {
        return;
    }
    let cur = control_current_idx(row);
    let next = if forward { (cur + 1) % n } else { (cur + n - 1) % n };
    s.menu.edit = None;
    s.menu.dropdown = None;
    apply_control_choice(s, row, next);
}

fn keep_cursor_in_view(s: &mut State, total: usize) {
    let vis = active_visible(s);
    let page = s.menu.page;
    let at = s.menu.cursor[page].min(total.saturating_sub(1));
    s.menu.cursor[page] = at;
    let top = &mut s.menu.top[page];
    let max_top = total.saturating_sub(vis);
    *top = (*top).min(max_top);
    if at < *top {
        *top = at;
    } else if at >= *top + vis {
        *top = at + 1 - vis;
    }
}

fn simple_hud_choice_count(row: SimpleHudRow) -> usize {
    match row {
        SimpleHudRow::PerfHudMode => PERF_HUD_MODES.len(),
        SimpleHudRow::PerfGraphStyle => PERF_GRAPH_STYLES.len(),
        SimpleHudRow::DualSense(r) => dualsense_choice_count(r),
        SimpleHudRow::Control(r) => control_choice_count(r),
    }
}

fn simple_hud_current_idx(row: SimpleHudRow) -> usize {
    match row {
        SimpleHudRow::PerfHudMode => {
            let cur = perf_hud::current_mode();
            PERF_HUD_MODES.iter().position(|&m| m == cur).unwrap_or(0)
        }
        SimpleHudRow::PerfGraphStyle => match perf_hud::graph_style() {
            GraphStyle::Equalizer => 0,
            GraphStyle::Sparkline => 1,
        },
        SimpleHudRow::DualSense(r) => dualsense_current_idx(r),
        SimpleHudRow::Control(r) => control_current_idx(r),
    }
}

fn simple_hud_choice_text(row: SimpleHudRow, idx: usize, lang: Lang) -> String {
    match row {
        SimpleHudRow::PerfHudMode => match (PERF_HUD_MODES.get(idx).copied().unwrap_or(perf_hud::Size::Off), lang) {
            (perf_hud::Size::Off, Lang::En) => "Off".into(),
            (perf_hud::Size::Off, Lang::PtBr) => "Desligado".into(),
            (perf_hud::Size::MiniLarp, _) => "Mini Strip".into(),
            (perf_hud::Size::MiniStrip, _) => "Mini reMono".into(),
            (perf_hud::Size::Summary, Lang::En) => "Summary".into(),
            (perf_hud::Size::Summary, Lang::PtBr) => "Resumido".into(),
            (perf_hud::Size::Full, Lang::En) => "Detailed".into(),
            (perf_hud::Size::Full, Lang::PtBr) => "Detalhado".into(),
            (perf_hud::Size::Advanced, Lang::En) => "Advanced".into(),
            (perf_hud::Size::Advanced, Lang::PtBr) => "Avançado".into(),
        },
        SimpleHudRow::PerfGraphStyle => match (PERF_GRAPH_STYLES.get(idx).copied().unwrap_or_default(), lang) {
            (GraphStyle::Equalizer, Lang::En) => "Equalizer (Default)".into(),
            (GraphStyle::Equalizer, Lang::PtBr) => "Equalizador (Padrão)".into(),
            (GraphStyle::Sparkline, Lang::En) => "Neon Sparkline".into(),
            (GraphStyle::Sparkline, Lang::PtBr) => "Linha Neon".into(),
        },
        SimpleHudRow::DualSense(r) => dualsense_choice_text(r, idx, lang),
        SimpleHudRow::Control(r) => control_choice_text(r, idx, lang),
    }
}

fn apply_simple_hud_choice(s: &mut State, row: SimpleHudRow, idx: usize) {
    let lang = Lang::current();
    match row {
        SimpleHudRow::PerfHudMode => {
            let mode = PERF_HUD_MODES.get(idx).copied().unwrap_or(perf_hud::Size::Off);
            perf_hud::set_mode(mode);
            let lbl = simple_hud_choice_text(row, idx, lang);
            s.menu.note = Some(match lang {
                Lang::En => format!("Perf HUD -> {lbl} (applied live; F9 cycles)."),
                Lang::PtBr => format!("HUD de Desempenho -> {lbl} (aplicado ao vivo; F9 alterna)."),
            });
        }
        SimpleHudRow::PerfGraphStyle => {
            let style = PERF_GRAPH_STYLES.get(idx).copied().unwrap_or_default();
            perf_hud::set_graph_style(style);
            let lbl = simple_hud_choice_text(row, idx, lang);
            s.menu.note = Some(match lang {
                Lang::En => format!("Frametime Graph -> {lbl} (applied live)."),
                Lang::PtBr => format!("Gráfico de Frametime -> {lbl} (aplicado ao vivo)."),
            });
        }
        SimpleHudRow::DualSense(r) => apply_dualsense_choice(s, r, idx),
        SimpleHudRow::Control(r) => apply_control_choice(s, r, idx),
    }
}

fn step_simple_hud_immediate(s: &mut State, row: SimpleHudRow, forward: bool) {
    let n = simple_hud_choice_count(row);
    if n == 0 {
        return;
    }
    let cur = simple_hud_current_idx(row);
    let next = if forward { (cur + 1) % n } else { (cur + n - 1) % n };
    s.menu.edit = None;
    s.menu.dropdown = None;
    apply_simple_hud_choice(s, row, next);
}

fn simple_hud_row_meta(row: SimpleHudRow, lang: Lang) -> (String, String, RowBadge, &'static str) {
    match row {
        SimpleHudRow::PerfHudMode => (
            match lang { Lang::En => "Perf HUD (F9)", Lang::PtBr => "HUD de Desempenho (F9)" }.into(),
            simple_hud_choice_text(row, simple_hud_current_idx(row), lang),
            RowBadge::Instant,
            match lang {
                Lang::En => "Live performance overlay mode (FPS, lows, frametime, VRAM & RAM). Press F9 anytime to cycle.",
                Lang::PtBr => "Modo do overlay de desempenho ao vivo (FPS, lows, frametime, VRAM e RAM). F9 alterna a qualquer momento.",
            },
        ),
        SimpleHudRow::PerfGraphStyle => (
            match lang { Lang::En => "F9 Frametime Graph", Lang::PtBr => "Gráfico do F9" }.into(),
            simple_hud_choice_text(row, simple_hud_current_idx(row), lang),
            RowBadge::Instant,
            match lang {
                Lang::En => "Switch between Soft Gradient Equalizer bars (default) and smooth Neon Glass Sparkline live.",
                Lang::PtBr => "Alterna ao vivo entre barras Equalizer suaves (padrão) e curva Neon Sparkline.",
            },
        ),
        SimpleHudRow::DualSense(r) => {
            let (lbl, badge, about) = dualsense_row_meta(r, lang);
            let val = dualsense_choice_text(r, dualsense_current_idx(r), lang);
            (lbl.to_owned(), val, badge, about)
        }
        SimpleHudRow::Control(r) => control_row_view(r, lang),
    }
}

/// Builds and toggles the mouse dropdown option picker for `(page, row_idx, slot)`.
fn toggle_dropdown_for_row(s: &mut State, slot: usize) -> bool {
    let lang = Lang::current();
    let page = s.menu.page;
    let row_idx = s.menu.top[page] + slot;

    if let Some(dd) = &s.menu.dropdown
        && dd.page == page
        && dd.row_idx == row_idx
    {
        s.menu.dropdown = None;
        return true;
    }

    s.menu.cursor[page] = row_idx;
    s.menu.edit = None;
    s.menu.note = None;

    let mut choice_indices = Vec::new();
    let mut items = Vec::new();
    let mut current_pos = 0usize;

    if !s.menu.advanced_mode && page == SIMPLE_CONTROLS_HUD_PAGE {
        let Some(&item) = SIMPLE_HUD_ROWS.get(row_idx) else {
            return false;
        };
        let n = simple_hud_choice_count(item);
        if n == 0 {
            s.menu.dropdown = None;
            return false;
        }
        let cur = simple_hud_current_idx(item);
        for i in 0..n {
            choice_indices.push(i);
            items.push(simple_hud_choice_text(item, i, lang));
        }
        current_pos = cur.min(items.len().saturating_sub(1));
    } else if s.menu.advanced_mode && page == CONTROLS_PAGE {
        if !mnk::enabled() {
            s.menu.note = Some(match lang {
                Lang::En => "Mouse & Keyboard inactive.".to_owned(),
                Lang::PtBr => "Mouse e Teclado inativos.".to_owned(),
            });
            s.menu.dropdown = None;
            return true;
        }
        let list = control_rows();
        let Some(&item) = list.get(row_idx) else {
            return false;
        };
        let n = control_choice_count(item);
        if n == 0 {
            s.menu.dropdown = None;
            return false;
        }
        let cur = control_current_idx(item);
        for i in 0..n {
            choice_indices.push(i);
            items.push(control_choice_text(item, i, lang));
        }
        current_pos = cur.min(items.len().saturating_sub(1));
    } else if s.menu.advanced_mode && page == DUALSENSE_PAGE {
        let Some(&item) = DUALSENSE_ROWS.get(row_idx) else {
            return false;
        };
        let n = dualsense_choice_count(item);
        if n == 0 {
            s.menu.dropdown = None;
            return false;
        }
        let cur = dualsense_current_idx(item);
        for i in 0..n {
            choice_indices.push(i);
            items.push(dualsense_choice_text(item, i, lang));
        }
        current_pos = cur.min(items.len().saturating_sub(1));
    } else {
        let list = active_setting_list(s, page);
        let Some(&o) = list.get(row_idx) else {
            return false;
        };
        if let Some(var) = s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
            s.menu.note = Some(i18n::fixed_by_env_note(var, lang));
            s.menu.dropdown = None;
            return true;
        }
        let opt = &s.opts[o];
        if opt.def.target == Target::FirstPersonFov {
            s.menu.dropdown = None;
            return false;
        }
        let n = opt.def.choices.len() + 1;
        let cur = index(opt.wanted);
        for i in 0..n {
            if hidden(opt.def, i) {
                continue;
            }
            if i == cur {
                current_pos = choice_indices.len();
            }
            choice_indices.push(i);
            items.push(i18n::format_value(&opt.text(pick(i)), lang));
        }
    }

    if items.is_empty() {
        s.menu.dropdown = None;
        return false;
    }

    let mut dd = OpenDropdown {
        page,
        row_idx,
        anchor_slot: slot,
        choice_indices,
        items,
        selected_idx: current_pos,
        hovered_idx: None,
        scroll_top: 0,
    };
    dd.keep_selected_visible();
    s.menu.dropdown = Some(dd);
    true
}

fn commit_dropdown_item(s: &mut State, item_idx: usize) {
    let Some(dd) = s.menu.dropdown.take() else {
        return;
    };
    let Some(&choice_idx) = dd.choice_indices.get(item_idx) else {
        return;
    };
    if !s.menu.advanced_mode && dd.page == SIMPLE_CONTROLS_HUD_PAGE {
        if let Some(&item) = SIMPLE_HUD_ROWS.get(dd.row_idx) {
            apply_simple_hud_choice(s, item, choice_idx);
        }
    } else if s.menu.advanced_mode && dd.page == CONTROLS_PAGE {
        let list = control_rows();
        if let Some(&item) = list.get(dd.row_idx) {
            apply_control_choice(s, item, choice_idx);
        }
    } else if s.menu.advanced_mode && dd.page == DUALSENSE_PAGE {
        if let Some(&item) = DUALSENSE_ROWS.get(dd.row_idx) {
            apply_dualsense_choice(s, item, choice_idx);
        }
    } else {
        let list = active_setting_list(s, dd.page);
        if let Some(&o) = list.get(dd.row_idx)
            && !hidden(s.opts[o].def, choice_idx)
        {
            change(s, o, pick(choice_idx));
        }
    }
}

/// Processes all queued Win32 mouse events while F10 is open.
/// Returns true ONLY when menu state or hover target actually changed (zero needless redraws).
fn process_mouse_events(s: &mut State) -> bool {
    let events = mnk::drain_menu_mouse();
    if events.is_empty() {
        return false;
    }
    let mut dirty = false;
    for ev in events {
        if !s.menu.open {
            break;
        }
        match ev {
            MenuMouseEvent::Move(nx, ny) => {
                if let Some(drag_slot) = s.menu.slider_drag_slot {
                    if let Some(frac) = menu_ui::slider_drag_fraction(drag_slot, nx) {
                        if fov::drag_fraction(s, frac, true) {
                            dirty = true;
                        }
                    }
                    continue;
                }
                let hit = menu_ui::hit_test(nx, ny);
                if let Some(dd) = &mut s.menu.dropdown {
                    let next_hov = match hit {
                        MenuHit::DropdownItem(idx) => Some(idx),
                        _ => None,
                    };
                    if dd.hovered_idx != next_hov {
                        dd.hovered_idx = next_hov;
                        dirty = true;
                    }
                    continue;
                }
                let (ntab, nrow, nclose, nmode) = match hit {
                    MenuHit::Close => (None, None, true, None),
                    MenuHit::ModeSimple => (None, None, false, Some(true)),
                    MenuHit::ModeAdvanced => (None, None, false, Some(false)),
                    MenuHit::Tab(t) => (Some(t), None, false, None),
                    MenuHit::RowPrev(slot)
                    | MenuHit::RowNext(slot)
                    | MenuHit::RowValue(slot)
                    | MenuHit::RowSlider(slot, _)
                    | MenuHit::RowReset(slot)
                    | MenuHit::RowBody(slot) => (None, Some(slot), false, None),
                    MenuHit::Panel | MenuHit::Outside | MenuHit::DropdownItem(_) | MenuHit::DropdownBox => {
                        (None, None, false, None)
                    }
                };
                if s.menu.hovered_tab != ntab
                    || s.menu.hovered_row != nrow
                    || s.menu.hovered_close != nclose
                    || s.menu.hovered_mode_toggle != nmode
                {
                    s.menu.hovered_tab = ntab;
                    s.menu.hovered_row = nrow;
                    s.menu.hovered_close = nclose;
                    s.menu.hovered_mode_toggle = nmode;
                    dirty = true;
                }
            }
            MenuMouseEvent::LeftUp => {
                if let Some(_drag_slot) = s.menu.slider_drag_slot.take() {
                    if let Some(idx) = s.menu.edit {
                        if let Some(slider) = &s.menu.slider {
                            let o = slider.option;
                            fov::adjust(s, o, idx, CONFIRM);
                            dirty = true;
                        }
                    }
                }
            }
            MenuMouseEvent::RightDown => {
                if s.menu.dropdown.take().is_some() {
                    dirty = true;
                } else if s.menu.slider_drag_slot.take().is_some() || s.menu.edit.is_some() {
                    fov::cancel(s);
                    s.menu.edit = None;
                    dirty = true;
                } else {
                    close(s);
                    s.menu.swallow = false;
                    return false;
                }
            }
            MenuMouseEvent::Wheel(delta) => {
                if let Some(dd) = &mut s.menu.dropdown {
                    let total = dd.items.len();
                    if total > DROPDOWN_MAX_VISIBLE {
                        let max_top = total - DROPDOWN_MAX_VISIBLE;
                        let step = ((delta.abs() / 120).max(1) as usize) * 2;
                        let old_top = dd.scroll_top;
                        dd.scroll_top = if delta > 0 {
                            old_top.saturating_sub(step)
                        } else {
                            (old_top + step).min(max_top)
                        };
                        if dd.scroll_top != old_top {
                            dirty = true;
                        }
                    }
                    continue;
                }
                let page = s.menu.page;
                let total = page_row_count(s, page);
                let vis = active_visible(s);
                if total > vis {
                    let max_top = total - vis;
                    let step = ((delta.abs() / 120).max(1) as usize) * 2;
                    let old_top = s.menu.top[page];
                    let new_top = if delta > 0 {
                        old_top.saturating_sub(step)
                    } else {
                        (old_top + step).min(max_top)
                    };
                    if new_top != old_top {
                        s.menu.top[page] = new_top;
                        if s.menu.cursor[page] < new_top {
                            s.menu.cursor[page] = new_top;
                        } else if s.menu.cursor[page] >= new_top + vis {
                            s.menu.cursor[page] = new_top + vis - 1;
                        }
                        dirty = true;
                    }
                }
            }
            MenuMouseEvent::LeftDown(nx, ny) => {
                let hit = menu_ui::hit_test(nx, ny);
                // When a dropdown is open, clicking an item applies it; clicking outside closes it.
                if s.menu.dropdown.is_some() {
                    match hit {
                        MenuHit::DropdownItem(idx) => {
                            commit_dropdown_item(s, idx);
                            dirty = true;
                        }
                        MenuHit::DropdownBox => {}
                        _ => {
                            s.menu.dropdown = None;
                            dirty = true;
                        }
                    }
                    continue;
                }
                match hit {
                    MenuHit::Close | MenuHit::Outside => {
                        close(s);
                        s.menu.swallow = false;
                        return false;
                    }
                    MenuHit::ModeSimple => {
                        set_advanced_mode(s, false);
                        dirty = true;
                    }
                    MenuHit::ModeAdvanced => {
                        set_advanced_mode(s, true);
                        dirty = true;
                    }
                    MenuHit::Tab(t) => {
                        switch_page(s, t);
                        dirty = true;
                    }
                    MenuHit::RowReset(slot) => {
                        let idx_row = s.menu.top[s.menu.page] + slot;
                        s.menu.cursor[s.menu.page] = idx_row;
                        if fov::reset_now(s) {
                            dirty = true;
                        }
                    }
                    MenuHit::RowSlider(slot, frac) => {
                        let idx_row = s.menu.top[s.menu.page] + slot;
                        s.menu.cursor[s.menu.page] = idx_row;
                        s.menu.slider_drag_slot = Some(slot);
                        if fov::drag_fraction(s, frac, true) {
                            dirty = true;
                        }
                    }
                    MenuHit::RowPrev(slot) | MenuHit::RowNext(slot) => {
                        let forward = matches!(hit, MenuHit::RowNext(_));
                        let page = s.menu.page;
                        let row_idx = s.menu.top[page] + slot;
                        if !s.menu.advanced_mode && page == SIMPLE_CONTROLS_HUD_PAGE {
                            if let Some(&item) = SIMPLE_HUD_ROWS.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                step_simple_hud_immediate(s, item, forward);
                                dirty = true;
                            }
                        } else if s.menu.advanced_mode && page == CONTROLS_PAGE {
                            let list = control_rows();
                            if let Some(&item) = list.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                step_control_immediate(s, item, forward);
                                dirty = true;
                            }
                        } else if s.menu.advanced_mode && page == DUALSENSE_PAGE {
                            if let Some(&item) = DUALSENSE_ROWS.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                step_dualsense_immediate(s, item, forward);
                                dirty = true;
                            }
                        } else {
                            let list = active_setting_list(s, page);
                            if let Some(&o) = list.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                step_setting_immediate(s, o, forward);
                                dirty = true;
                            }
                        }
                    }
                    MenuHit::RowValue(slot) => {
                        if toggle_dropdown_for_row(s, slot) {
                            dirty = true;
                        }
                    }
                    MenuHit::RowBody(slot) => {
                        let page = s.menu.page;
                        let row_idx = s.menu.top[page] + slot;
                        let was_selected = s.menu.cursor[page] == row_idx;
                        if !s.menu.advanced_mode && page == SIMPLE_CONTROLS_HUD_PAGE {
                            if let Some(&item) = SIMPLE_HUD_ROWS.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                s.menu.edit = None;
                                if was_selected && simple_hud_choice_count(item) > 0 {
                                    let _ = toggle_dropdown_for_row(s, slot);
                                }
                                dirty = true;
                            }
                        } else if s.menu.advanced_mode && page == CONTROLS_PAGE {
                            let list = control_rows();
                            if let Some(&item) = list.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                s.menu.edit = None;
                                match item {
                                    ControlRow::Bind(i) => {
                                        if mnk::enabled() {
                                            s.menu.rebind = Some(Rebind {
                                                control_idx: i,
                                                wait_release: false,
                                            });
                                            mnk::set_capturing_rebind(true);
                                        } else {
                                            let lang = Lang::current();
                                            s.menu.note = Some(match lang {
                                                Lang::En => "Mouse & Keyboard inactive.".to_owned(),
                                                Lang::PtBr => "Mouse e Teclado inativos.".to_owned(),
                                            });
                                        }
                                    }
                                    ControlRow::ResetDefaults => {
                                        act_on_controls(s, CONFIRM);
                                    }
                                    _ => {
                                        if was_selected {
                                            let _ = toggle_dropdown_for_row(s, slot);
                                        }
                                    }
                                }
                                dirty = true;
                            }
                        } else if s.menu.advanced_mode && page == DUALSENSE_PAGE {
                            if let Some(&item) = DUALSENSE_ROWS.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                s.menu.edit = None;
                                if was_selected && dualsense_choice_count(item) > 0 {
                                    let _ = toggle_dropdown_for_row(s, slot);
                                }
                                dirty = true;
                            }
                        } else {
                            let list = active_setting_list(s, page);
                            if let Some(&o) = list.get(row_idx) {
                                s.menu.cursor[page] = row_idx;
                                s.menu.edit = None;
                                if was_selected && s.opts[o].def.target != Target::FirstPersonFov {
                                    let _ = toggle_dropdown_for_row(s, slot);
                                }
                                dirty = true;
                            }
                        }
                    }
                    MenuHit::Panel | MenuHit::DropdownItem(_) | MenuHit::DropdownBox => {}
                }
            }
        }
    }
    dirty
}

fn page_row_count(s: &State, page: usize) -> usize {
    if !s.menu.advanced_mode {
        if page == SIMPLE_CONTROLS_HUD_PAGE {
            SIMPLE_HUD_ROWS.len()
        } else {
            on_simple_page(s, page).len()
        }
    } else if page == CONTROLS_PAGE {
        control_rows().len()
    } else if page == DUALSENSE_PAGE {
        DUALSENSE_ROWS.len()
    } else {
        on_page(s, page).len()
    }
}

fn close(s: &mut State) {
    fov::cancel(s);
    s.menu.slider = None;
    s.menu.slider_drag_slot = None;
    s.menu.dropdown = None;
    s.menu.hovered_tab = None;
    s.menu.hovered_row = None;
    s.menu.hovered_close = false;
    s.menu.hovered_mode_toggle = None;
    mnk::set_capturing_rebind(false);
    mnk::clear_menu_mouse();
    s.menu.open = false;
    s.menu.edit = None;
    s.menu.rebind = None;
    s.menu.rebind_swallow = false;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.swallow = true;
    overlay::hide();
}

// --- DualSense live helpers ---

fn dualsense_choice_count(row: DualSenseRow) -> usize {
    match row {
        DualSenseRow::ConnectionStatus => 0,
        DualSenseRow::TriggerIntensity => DS_TRIGGER_SPECS.len(),
        DualSenseRow::LightBar => DS_LIGHTBAR_SPECS.len(),
        DualSenseRow::HapticsMode => DS_HAPTICS_SPECS.len(),
        DualSenseRow::HapticsGain => DS_HAPTICS_GAIN_DB.len(),
        DualSenseRow::TouchpadMode => DS_TOUCHPAD_SPECS.len(),
    }
}

fn dualsense_current_idx(row: DualSenseRow) -> usize {
    match row {
        DualSenseRow::ConnectionStatus => 0,
        DualSenseRow::TriggerIntensity => {
            let cur = playstation::current_trigger_intensity_spec();
            DS_TRIGGER_SPECS.iter().position(|&s| s == cur).unwrap_or(3)
        }
        DualSenseRow::LightBar => {
            let cur = playstation::current_lightbar_spec();
            DS_LIGHTBAR_SPECS
                .iter()
                .position(|&s| s.eq_ignore_ascii_case(&cur))
                .unwrap_or(0)
        }
        DualSenseRow::HapticsMode => {
            let cur = haptics::current_mode_spec();
            DS_HAPTICS_SPECS.iter().position(|&s| s == cur).unwrap_or(0)
        }
        DualSenseRow::HapticsGain => nearest_i32_idx(DS_HAPTICS_GAIN_DB, haptics::current_gain_db()),
        DualSenseRow::TouchpadMode => {
            let cur = touchpad::current_mode_spec();
            DS_TOUCHPAD_SPECS.iter().position(|&s| s == cur).unwrap_or(0)
        }
    }
}

fn dualsense_choice_text(row: DualSenseRow, idx: usize, lang: Lang) -> String {
    match row {
        DualSenseRow::ConnectionStatus => {
            if playstation::present() {
                match lang {
                    Lang::En => "Connected (PS4 / PS5 HID)".into(),
                    Lang::PtBr => "Conectado (HID PS4 / PS5)".into(),
                }
            } else {
                match lang {
                    Lang::En => "Not Detected (USB / Bluetooth)".into(),
                    Lang::PtBr => "Não Detectado (USB / Bluetooth)".into(),
                }
            }
        }
        DualSenseRow::TriggerIntensity => match (DS_TRIGGER_SPECS.get(idx).copied().unwrap_or("strong"), lang) {
            ("off", Lang::En) => "Off".into(),
            ("weak", Lang::En) => "Weak".into(),
            ("medium", Lang::En) => "Medium".into(),
            (_, Lang::En) => "Strong (Default)".into(),
            ("off", Lang::PtBr) => "Desligado".into(),
            ("weak", Lang::PtBr) => "Fraco".into(),
            ("medium", Lang::PtBr) => "Médio".into(),
            (_, Lang::PtBr) => "Forte (Padrão)".into(),
        },
        DualSenseRow::LightBar => match (DS_LIGHTBAR_SPECS.get(idx).copied().unwrap_or("dynamic"), lang) {
            ("dynamic", Lang::En) => "Dynamic (Game)".into(),
            ("off", Lang::En) => "Off".into(),
            ("blue", Lang::En) => "PlayStation Blue".into(),
            ("red", Lang::En) => "Red".into(),
            ("amber", Lang::En) => "Amber".into(),
            ("magenta", Lang::En) => "Neon Magenta".into(),
            (_, Lang::En) => "White".into(),
            ("dynamic", Lang::PtBr) => "Dinâmica (Jogo)".into(),
            ("off", Lang::PtBr) => "Desligada".into(),
            ("blue", Lang::PtBr) => "Azul PlayStation".into(),
            ("red", Lang::PtBr) => "Vermelho".into(),
            ("amber", Lang::PtBr) => "Âmbar".into(),
            ("magenta", Lang::PtBr) => "Magenta Neon".into(),
            (_, Lang::PtBr) => "Branco".into(),
        },
        DualSenseRow::HapticsMode => match (DS_HAPTICS_SPECS.get(idx).copied().unwrap_or("auto"), lang) {
            ("auto", Lang::En) => "Auto (When Connected)".into(),
            ("on", Lang::En) => "Always On".into(),
            (_, Lang::En) => "Off".into(),
            ("auto", Lang::PtBr) => "Auto (Quando Conectado)".into(),
            ("on", Lang::PtBr) => "Sempre Ligado".into(),
            (_, Lang::PtBr) => "Desligado".into(),
        },
        DualSenseRow::HapticsGain => {
            let db = DS_HAPTICS_GAIN_DB[idx.min(DS_HAPTICS_GAIN_DB.len() - 1)];
            if db == 8 {
                match lang {
                    Lang::En => "+8 dB (Default)".into(),
                    Lang::PtBr => "+8 dB (Padrão)".into(),
                }
            } else if db > 0 {
                format!("+{db} dB")
            } else {
                format!("{db} dB")
            }
        }
        DualSenseRow::TouchpadMode => match (DS_TOUCHPAD_SPECS.get(idx).copied().unwrap_or("full"), lang) {
            ("full", Lang::En) => "Full (Map + Swipes)".into(),
            ("map", Lang::En) => "Map Pan & Zoom Only".into(),
            ("split", Lang::En) => "Split (Left View / Right Menu)".into(),
            (_, Lang::En) => "Off (Click Only)".into(),
            ("full", Lang::PtBr) => "Completo (Mapa + Gestos)".into(),
            ("map", Lang::PtBr) => "Somente Mapa (Pan & Zoom)".into(),
            ("split", Lang::PtBr) => "Dividido (Esq. View / Dir. Menu)".into(),
            (_, Lang::PtBr) => "Desligado (Apenas Clique)".into(),
        },
    }
}

fn dualsense_row_meta(row: DualSenseRow, lang: Lang) -> (&'static str, RowBadge, &'static str) {
    match (row, lang) {
        (DualSenseRow::ConnectionStatus, Lang::En) => (
            "PlayStation Pad Status",
            RowBadge::Info,
            "Direct HID support for PS5 DualSense / Edge and PS4 DualShock 4 over USB or Bluetooth (no DS4Windows needed).",
        ),
        (DualSenseRow::ConnectionStatus, Lang::PtBr) => (
            "Status do Controle PlayStation",
            RowBadge::Info,
            "Suporte HID nativo para DualSense / Edge (PS5) e DualShock 4 (PS4) via USB ou Bluetooth (dispensa DS4Windows).",
        ),
        (DualSenseRow::TriggerIntensity, Lang::En) => (
            "Adaptive Trigger Strength",
            RowBadge::Instant,
            "Controls L2/R2 adaptive resistance curves (weapons, vehicle brake/throttle notches). Applies immediately.",
        ),
        (DualSenseRow::TriggerIntensity, Lang::PtBr) => (
            "Força dos Gatilhos Adaptativos",
            RowBadge::Instant,
            "Controla a resistência dos gatilhos L2/R2 (armas, freio e acelerador). Aplica ao vivo sem reiniciar.",
        ),
        (DualSenseRow::LightBar, Lang::En) => (
            "Controller Light Bar",
            RowBadge::Instant,
            "Dynamic follows the game's live PlayStation light bar effects, or lock a custom fixed LED color live.",
        ),
        (DualSenseRow::LightBar, Lang::PtBr) => (
            "Barra de Luz (Light Bar)",
            RowBadge::Instant,
            "Dinâmica acompanha os efeitos originais do jogo no PS5/PS4, ou fixa uma cor personalizada ao vivo.",
        ),
        (DualSenseRow::HapticsMode, Lang::En) => (
            "USB PadHaptics Audio",
            if haptics::is_hooked() { RowBadge::Instant } else { RowBadge::Restart },
            "Routes the game's PS5 PadHaptics audio submix to DualSense USB haptic actuators (requires wired USB connection).",
        ),
        (DualSenseRow::HapticsMode, Lang::PtBr) => (
            "Hápticos USB (PadHaptics)",
            if haptics::is_hooked() { RowBadge::Instant } else { RowBadge::Restart },
            "Envia a trilha háptica original do PS5 aos atuadores USB do DualSense (requer conexão via cabo USB).",
        ),
        (DualSenseRow::HapticsGain, Lang::En) => (
            "USB Haptics Gain",
            RowBadge::Instant,
            "Live volume gain for DualSense USB haptic actuators (-12 dB to +16 dB; +8 dB is tuned to avoid clipping).",
        ),
        (DualSenseRow::HapticsGain, Lang::PtBr) => (
            "Ganho dos Hápticos USB",
            RowBadge::Instant,
            "Intensidade ao vivo dos atuadores hápticos USB (-12 dB a +16 dB; +8 dB é o ponto calibrado sem distorção).",
        ),
        (DualSenseRow::TouchpadMode, Lang::En) => (
            "Capacitive Touchpad",
            RowBadge::Instant,
            "Map pan & 2-finger pinch zoom, 4-direction D-pad swipes, or Split Click (left half = View, right half = Menu).",
        ),
        (DualSenseRow::TouchpadMode, Lang::PtBr) => (
            "Touchpad Capacitivo",
            RowBadge::Instant,
            "Navegação/zoom com 2 dedos no mapa, gestos direcionais ou Clique Dividido (esq. View / dir. Menu).",
        ),
    }
}

fn apply_dualsense_choice(s: &mut State, row: DualSenseRow, idx: usize) {
    let lang = Lang::current();
    let label = dualsense_choice_text(row, idx, lang);
    match row {
        DualSenseRow::ConnectionStatus => {}
        DualSenseRow::TriggerIntensity => {
            let spec = DS_TRIGGER_SPECS[idx.min(DS_TRIGGER_SPECS.len() - 1)];
            playstation::set_live_trigger_intensity(spec);
            s.menu.note = Some(match lang {
                Lang::En => format!("Adaptive Triggers -> {label} (live)."),
                Lang::PtBr => format!("Gatilhos Adaptativos -> {label} (ao vivo)."),
            });
        }
        DualSenseRow::LightBar => {
            let spec = DS_LIGHTBAR_SPECS[idx.min(DS_LIGHTBAR_SPECS.len() - 1)];
            playstation::set_live_lightbar(if spec == "dynamic" { None } else { Some(spec) });
            s.menu.note = Some(match lang {
                Lang::En => format!("Light Bar -> {label} (live)."),
                Lang::PtBr => format!("Barra de Luz -> {label} (ao vivo)."),
            });
        }
        DualSenseRow::HapticsMode => {
            let spec = DS_HAPTICS_SPECS[idx.min(DS_HAPTICS_SPECS.len() - 1)];
            let ok = haptics::set_live_mode(spec);
            s.menu.note = Some(if ok {
                match lang {
                    Lang::En => format!("USB PadHaptics -> {label} (live)."),
                    Lang::PtBr => format!("Hápticos USB -> {label} (ao vivo)."),
                }
            } else {
                match lang {
                    Lang::En => "USB PadHaptics was disabled at launch (enable in Launcher and restart).".into(),
                    Lang::PtBr => "Hápticos USB foram desativados ao iniciar (ative no Launcher e reinicie).".into(),
                }
            });
        }
        DualSenseRow::HapticsGain => {
            let db = DS_HAPTICS_GAIN_DB[idx.min(DS_HAPTICS_GAIN_DB.len() - 1)];
            haptics::set_gain_db(db as f32);
            s.menu.note = Some(match lang {
                Lang::En => format!("USB Haptics Gain -> {label} (live)."),
                Lang::PtBr => format!("Ganho Háptico USB -> {label} (ao vivo)."),
            });
        }
        DualSenseRow::TouchpadMode => {
            let spec = DS_TOUCHPAD_SPECS[idx.min(DS_TOUCHPAD_SPECS.len() - 1)];
            touchpad::set_live_mode(spec);
            s.menu.note = Some(match lang {
                Lang::En => format!("Touchpad -> {label} (live)."),
                Lang::PtBr => format!("Touchpad -> {label} (ao vivo)."),
            });
        }
    }
}

fn act_on_dualsense(s: &mut State, act: u32) {
    let list = DUALSENSE_ROWS;
    let at = s.menu.cursor[DUALSENSE_PAGE].min(list.len().saturating_sub(1));
    let Some(&row) = list.get(at) else { return };
    s.menu.note = None;

    if let Some(e) = s.menu.edit {
        let n = dualsense_choice_count(row).max(1);
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some((e + n - 1) % n);
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some((e + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            apply_dualsense_choice(s, row, e);
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }

    if act & UP != 0 {
        s.menu.cursor[DUALSENSE_PAGE] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[DUALSENSE_PAGE] = (at + 1) % list.len();
    } else if act & PREV_PAGE != 0 {
        switch_page(s, (s.menu.page + PAGE_COUNT - 1) % PAGE_COUNT);
        return;
    } else if act & NEXT_PAGE != 0 {
        switch_page(s, (s.menu.page + 1) % PAGE_COUNT);
        return;
    } else if act & LEFT != 0 {
        if dualsense_choice_count(row) > 0 {
            step_dualsense_immediate(s, row, false);
        } else {
            switch_page(s, (s.menu.page + PAGE_COUNT - 1) % PAGE_COUNT);
            return;
        }
    } else if act & RIGHT != 0 {
        if dualsense_choice_count(row) > 0 {
            step_dualsense_immediate(s, row, true);
        } else {
            switch_page(s, (s.menu.page + 1) % PAGE_COUNT);
            return;
        }
    } else if act & CONFIRM != 0 {
        if dualsense_choice_count(row) > 0 {
            s.menu.edit = Some(dualsense_current_idx(row));
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }

    keep_cursor_in_view(s, list.len());
}

// --- Mouse & Keyboard controls helpers ---

fn control_choice_count(row: ControlRow) -> usize {
    match row {
        ControlRow::AimSensitivity => AIM_SENS_STEPS.len(),
        ControlRow::StickSensitivity => STICK_SENS_STEPS.len(),
        ControlRow::InvertY
        | ControlRow::KeyboardDriving
        | ControlRow::NativeActions
        | ControlRow::WheelWeaponSwitch => 2,
        ControlRow::SprintMode => mnk::SprintMode::ALL.len(),
        ControlRow::VehicleAutoCenter => 3,
        ControlRow::PromptStyle => mnk::PromptMode::ALL.len(),
        ControlRow::Bind(_) | ControlRow::ResetDefaults => 0,
    }
}

fn control_current_idx(row: ControlRow) -> usize {
    match row {
        ControlRow::AimSensitivity => nearest_idx(AIM_SENS_STEPS, mnk::aim_sensitivity()),
        ControlRow::StickSensitivity => nearest_idx(STICK_SENS_STEPS, mnk::stick_sensitivity()),
        ControlRow::InvertY => usize::from(mnk::invert_y()),
        ControlRow::SprintMode => mnk::SprintMode::ALL
            .iter()
            .position(|&m| m == mnk::sprint_mode())
            .unwrap_or(0),
        ControlRow::KeyboardDriving => usize::from(mnk::keyboard_driving_setting()),
        ControlRow::VehicleAutoCenter => match mnk::vehicle_auto_center_mode() {
            AutoCenterMode::Off => 0,
            AutoCenterMode::Auto => 1,
            AutoCenterMode::On => 2,
        },
        ControlRow::NativeActions => usize::from(mnk::native_actions_enabled()),
        ControlRow::WheelWeaponSwitch => usize::from(mnk::wheel_weapon_switch_enabled()),
        ControlRow::PromptStyle => mnk::PromptMode::ALL
            .iter()
            .position(|&m| m == mnk::prompt_mode())
            .unwrap_or(0),
        ControlRow::Bind(_) | ControlRow::ResetDefaults => 0,
    }
}

fn control_choice_text(row: ControlRow, idx: usize, lang: Lang) -> String {
    match row {
        ControlRow::AimSensitivity => {
            format!("{:.4}", AIM_SENS_STEPS[idx.min(AIM_SENS_STEPS.len() - 1)])
        }
        ControlRow::StickSensitivity => {
            format!("{:.3}", STICK_SENS_STEPS[idx.min(STICK_SENS_STEPS.len() - 1)])
        }
        ControlRow::InvertY
        | ControlRow::KeyboardDriving
        | ControlRow::NativeActions
        | ControlRow::WheelWeaponSwitch => {
            i18n::format_value(if idx != 0 { "on" } else { "off" }, lang)
        }
        ControlRow::SprintMode => i18n::format_value(
            mnk::SprintMode::ALL
                .get(idx)
                .copied()
                .unwrap_or_default()
                .as_str(),
            lang,
        ),
        ControlRow::VehicleAutoCenter => i18n::format_value(
            match idx {
                0 => "off",
                1 => "auto (1.5s)",
                _ => "on",
            },
            lang,
        ),
        ControlRow::PromptStyle => i18n::format_value(
            mnk::PromptMode::ALL
                .get(idx)
                .copied()
                .unwrap_or_default()
                .as_str(),
            lang,
        ),
        ControlRow::Bind(_) | ControlRow::ResetDefaults => String::new(),
    }
}

fn apply_control_choice(s: &mut State, row: ControlRow, idx: usize) {
    let lang = Lang::current();
    let file_label = |p: &std::path::Path| {
        p.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("bindings.ini")
            .to_owned()
    };
    let on_off = |on: bool| i18n::format_value(if on { "on" } else { "off" }, lang);
    let res = match row {
        ControlRow::AimSensitivity => {
            let v = AIM_SENS_STEPS[idx.min(AIM_SENS_STEPS.len() - 1)];
            mnk::set_aim_sensitivity(v).map(|p| format!("Aim Sensitivity -> {v:.4} ({})", file_label(&p)))
        }
        ControlRow::StickSensitivity => {
            let v = STICK_SENS_STEPS[idx.min(STICK_SENS_STEPS.len() - 1)];
            mnk::set_stick_sensitivity(v).map(|p| format!("Stick Sensitivity -> {v:.3} ({})", file_label(&p)))
        }
        ControlRow::InvertY => {
            let on = idx != 0;
            mnk::set_invert_y(on).map(|p| format!("Invert Y -> {} ({})", on_off(on), file_label(&p)))
        }
        ControlRow::SprintMode => {
            let mode = mnk::SprintMode::ALL.get(idx).copied().unwrap_or_default();
            mnk::set_sprint_mode(mode)
                .map(|p| format!("Sprint Mode -> {} ({})", i18n::format_value(mode.as_str(), lang), file_label(&p)))
        }
        ControlRow::KeyboardDriving => {
            let on = idx != 0;
            mnk::set_keyboard_driving(on).map(|p| format!("Keyboard Driving -> {} ({})", on_off(on), file_label(&p)))
        }
        ControlRow::VehicleAutoCenter => {
            let mode = match idx {
                0 => AutoCenterMode::Off,
                1 => AutoCenterMode::Auto,
                _ => AutoCenterMode::On,
            };
            mnk::set_vehicle_auto_center_mode(mode)
                .map(|p| format!("Vehicle Auto-Center -> {} ({})", i18n::format_value(mode.as_str(), lang), file_label(&p)))
        }
        ControlRow::NativeActions => {
            let on = idx != 0;
            mnk::set_native_actions_enabled(on).map(|p| format!("Native PC Actions -> {} ({})", on_off(on), file_label(&p)))
        }
        ControlRow::WheelWeaponSwitch => {
            let on = idx != 0;
            mnk::set_wheel_weapon_switch_enabled(on)
                .map(|p| format!("Wheel Weapon Switch -> {} ({})", on_off(on), file_label(&p)))
        }
        ControlRow::PromptStyle => {
            let mode = mnk::PromptMode::ALL.get(idx).copied().unwrap_or_default();
            mnk::set_prompt_mode(mode).map(|p| {
                let val = i18n::format_value(mode.as_str(), lang);
                match lang {
                    Lang::En => format!("Button Prompts -> {val} (next start, {})", file_label(&p)),
                    Lang::PtBr => format!("Ícones de Botão -> {val} (ao reiniciar, {})", file_label(&p)),
                }
            })
        }
        ControlRow::Bind(_) | ControlRow::ResetDefaults => return,
    };
    s.menu.note = Some(match res {
        Ok(msg) => msg,
        Err(e) => match lang {
            Lang::En => format!("Could not save bindings.ini ({e})."),
            Lang::PtBr => format!("Não foi possível salvar bindings.ini ({e})."),
        },
    });
}

fn act_on_controls(s: &mut State, act: u32) {
    let lang = Lang::current();
    let list = control_rows();
    let at = s.menu.cursor[CONTROLS_PAGE].min(list.len().saturating_sub(1));
    let Some(&row) = list.get(at) else { return };
    s.menu.note = None;

    if let Some(e) = s.menu.edit {
        let n = control_choice_count(row).max(1);
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some((e + n - 1) % n);
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some((e + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            apply_control_choice(s, row, e);
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }

    if act & UP != 0 {
        s.menu.cursor[CONTROLS_PAGE] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[CONTROLS_PAGE] = (at + 1) % list.len();
    } else if act & PREV_PAGE != 0 {
        switch_page(s, (s.menu.page + PAGE_COUNT - 1) % PAGE_COUNT);
        return;
    } else if act & NEXT_PAGE != 0 {
        switch_page(s, (s.menu.page + 1) % PAGE_COUNT);
        return;
    } else if act & LEFT != 0 {
        if control_choice_count(row) > 0 {
            step_control_immediate(s, row, false);
        } else {
            switch_page(s, (s.menu.page + PAGE_COUNT - 1) % PAGE_COUNT);
            return;
        }
    } else if act & RIGHT != 0 {
        if control_choice_count(row) > 0 {
            step_control_immediate(s, row, true);
        } else {
            switch_page(s, (s.menu.page + 1) % PAGE_COUNT);
            return;
        }
    } else if act & CONFIRM != 0 {
        if !mnk::enabled() {
            s.menu.note = Some(match lang {
                Lang::En => "Mouse & Keyboard inactive (check Enabled=1 or bindings.ini syntax).".to_owned(),
                Lang::PtBr => "Mouse e Teclado inativos (verifique Enabled=1 ou bindings.ini).".to_owned(),
            });
            return;
        }
        match row {
            ControlRow::Bind(i) => {
                s.menu.rebind = Some(Rebind { control_idx: i, wait_release: true });
                return;
            }
            ControlRow::ResetDefaults => {
                s.menu.note = Some(match mnk::reset_defaults() {
                    Ok(p) => {
                        let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("bindings.ini");
                        match lang {
                            Lang::En => format!("Reset controls to defaults ({fname})."),
                            Lang::PtBr => format!("Controles restaurados para o padrão ({fname})."),
                        }
                    }
                    Err(e) => match lang {
                        Lang::En => format!("Could not reset bindings.ini ({e})."),
                        Lang::PtBr => format!("Falha ao restaurar bindings.ini ({e})."),
                    },
                });
            }
            _ => s.menu.edit = Some(control_current_idx(row)),
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }

    keep_cursor_in_view(s, list.len());
}

fn act_on_simple_hud(s: &mut State, act: u32) {
    let list = SIMPLE_HUD_ROWS;
    let at = s.menu.cursor[SIMPLE_CONTROLS_HUD_PAGE].min(list.len().saturating_sub(1));
    let Some(&row) = list.get(at) else { return };
    s.menu.note = None;

    if let Some(e) = s.menu.edit {
        let n = simple_hud_choice_count(row).max(1);
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some((e + n - 1) % n);
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some((e + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            apply_simple_hud_choice(s, row, e);
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }

    let count = active_page_count(s);
    if act & UP != 0 {
        s.menu.cursor[SIMPLE_CONTROLS_HUD_PAGE] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[SIMPLE_CONTROLS_HUD_PAGE] = (at + 1) % list.len();
    } else if act & PREV_PAGE != 0 {
        switch_page(s, (s.menu.page + count - 1) % count);
        return;
    } else if act & NEXT_PAGE != 0 {
        switch_page(s, (s.menu.page + 1) % count);
        return;
    } else if act & LEFT != 0 {
        if simple_hud_choice_count(row) > 0 {
            step_simple_hud_immediate(s, row, false);
        } else {
            switch_page(s, (s.menu.page + count - 1) % count);
            return;
        }
    } else if act & RIGHT != 0 {
        if simple_hud_choice_count(row) > 0 {
            step_simple_hud_immediate(s, row, true);
        } else {
            switch_page(s, (s.menu.page + 1) % count);
            return;
        }
    } else if act & CONFIRM != 0 {
        if simple_hud_choice_count(row) > 0 {
            s.menu.edit = Some(simple_hud_current_idx(row));
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }

    keep_cursor_in_view(s, list.len());
}

fn act_on(s: &mut State, act: u32) {
    // Handle keyboard/gamepad navigation while a mouse dropdown picker is open.
    if let Some(dd) = &mut s.menu.dropdown {
        let n = dd.items.len().max(1);
        if act & UP != 0 {
            dd.selected_idx = (dd.selected_idx + n - 1) % n;
            dd.hovered_idx = None;
            dd.keep_selected_visible();
        } else if act & DOWN != 0 {
            dd.selected_idx = (dd.selected_idx + 1) % n;
            dd.hovered_idx = None;
            dd.keep_selected_visible();
        } else if act & CONFIRM != 0 {
            let idx = dd.selected_idx;
            commit_dropdown_item(s, idx);
        } else if act & (BACK | LEFT | RIGHT | PREV_PAGE | NEXT_PAGE) != 0 {
            s.menu.dropdown = None;
        }
        return;
    }

    let page = s.menu.page;
    let count = active_page_count(s);
    if !s.menu.advanced_mode && page == SIMPLE_CONTROLS_HUD_PAGE {
        act_on_simple_hud(s, act);
        return;
    }
    if s.menu.advanced_mode && page == CONTROLS_PAGE {
        act_on_controls(s, act);
        return;
    }
    if s.menu.advanced_mode && page == DUALSENSE_PAGE {
        act_on_dualsense(s, act);
        return;
    }
    let list = active_setting_list(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let Some(&o) = list.get(at) else {
        if act & (LEFT | PREV_PAGE) != 0 {
            switch_page(s, (page + count - 1) % count);
        } else if act & (RIGHT | NEXT_PAGE) != 0 {
            switch_page(s, (page + 1) % count);
        } else if act & BACK != 0 {
            close(s);
        }
        return;
    };
    s.menu.note = None;
    if let Some(e) = s.menu.edit {
        let def = s.opts[o].def;
        if def.target == Target::FirstPersonFov {
            fov::adjust(s, o, e, act);
            return;
        }
        let n = def.choices.len() + 1;
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some(step_choice(def, e, n - 1, n));
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some(step_choice(def, e, 1, n));
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            if !hidden(def, e) {
                change(s, o, pick(e));
            }
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }
    if act & UP != 0 {
        s.menu.cursor[page] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[page] = (at + 1) % list.len();
    } else if act & PREV_PAGE != 0 {
        switch_page(s, (page + count - 1) % count);
        return;
    } else if act & NEXT_PAGE != 0 {
        switch_page(s, (page + 1) % count);
        return;
    } else if act & LEFT != 0 {
        if s.opts[o].def.target == Target::FirstPersonFov {
            let cur = index(s.opts[o].wanted);
            let next = cur.saturating_sub(1);
            change(s, o, pick(next));
        } else {
            step_setting_immediate(s, o, false);
        }
    } else if act & RIGHT != 0 {
        if s.opts[o].def.target == Target::FirstPersonFov {
            let cur = index(s.opts[o].wanted);
            let next = (cur + 1).min(s.opts[o].def.choices.len());
            change(s, o, pick(next));
        } else {
            step_setting_immediate(s, o, true);
        }
    } else if act & CONFIRM != 0 {
        let lang = Lang::current();
        match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
            Some(var) => {
                s.menu.note = Some(i18n::fixed_by_env_note(var, lang));
            }
            None => {
                let opt = &s.opts[o];
                let current = index(opt.wanted);
                s.menu.edit = Some(if hidden(opt.def, current) {
                    index(opt.def.choices.iter().position(|c| c.text == "quality"))
                } else {
                    current
                });
            }
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }
    keep_cursor_in_view(s, list.len());
}

/// Writes `to` to `settings.ini` and applies it immediately or on next start.
fn change(s: &mut State, o: usize, to: Pick) {
    let lang = Lang::current();
    let opt = &mut s.opts[o];
    if opt.wanted == to {
        return;
    }
    let (was, def) = (opt.text(opt.wanted), opt.def);
    let text = to.map_or("default", |i| def.choices[i].text);
    if let Err(e) = save_choice(&s.path, &mut s.file, def, text) {
        if def.target == Target::FirstPersonFov {
            super::ours(def.target, opt.written());
        }
        s.menu.note = Some(i18n::save_error_note(lang));
        tracing::warn!(path = %s.path.display(), %e, "settings: menu choice not saved");
        return;
    }
    opt.wanted = to;
    let saved = format!("written to {}", s.path.display());
    let when = match opt.when(s.live) {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def.target, to.map(|i| def.choices[i].value));
            if w == When::Now { "at once, by the layer" } else { "at the title's frame reset, which the layer asks for" }
                .to_owned()
        }
        w @ (When::Now | When::Reset) => {
            opt.queued = Some(to);
            QUEUED.store(true, std::sync::atomic::Ordering::Release);
            if w == When::Now { "at once" } else { "at once, by the title's frame reset" }.to_owned()
        }
        When::Start(why) => format!("at the next start ({why})"),
    };
    println!(
        "settings       menu: {} {} -> {}, {when}; {saved}",
        def.key,
        was,
        opt.text(to)
    );
    super::publish_overlay_summary(&s.opts);
}

fn when_badge(when: When) -> RowBadge {
    match when {
        When::Now => RowBadge::Instant,
        When::Reset => RowBadge::Reloads,
        When::Start(_) => RowBadge::Restart,
    }
}

fn header_meta(s: &State, lang: Lang) -> (String, Option<String>, Option<String>, Option<String>, usize) {
    let run = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
    let profile = i18n::profile_subtitle(crate::console::current().name(), lang);
    let (render, upscaler, output) = if let Some([rw, rh, ow, oh]) = larp_gpu::dlss::dispatch_sizes() {
        let up_label = s
            .opts
            .iter()
            .find(|o| o.def.target == Target::Upscaler)
            .map(|o| match o.text(o.running).to_ascii_lowercase().as_str() {
                v if v.contains("dlss") => "NVIDIA DLSS".to_owned(),
                v if v.contains("fsr") => "AMD FSR".to_owned(),
                v if v.contains("xess") => "Intel XeSS".to_owned(),
                _ => "Upscaler".to_owned(),
            })
            .unwrap_or_else(|| "Upscaler".to_owned());
        (Some(format!("{rw}x{rh}")), Some(up_label), Some(format!("{ow}x{oh}")))
    } else if run.size.0 > 0 && run.size.1 > 0 {
        (None, None, Some(format!("{}x{}", run.size.0, run.size.1)))
    } else {
        (None, None, None)
    };
    let restart_pending = s
        .opts
        .iter()
        .filter(|o| o.wanted != o.running && matches!(o.when(s.live), When::Start(_)))
        .count();
    (profile, render, upscaler, output, restart_pending)
}

fn control_row_view(r: ControlRow, lang: Lang) -> (String, String, RowBadge, &'static str) {
    let on_off = |on: bool| i18n::format_value(if on { "on" } else { "off" }, lang);
    match r {
        ControlRow::AimSensitivity => (
            match lang { Lang::En => "Aim Sensitivity", Lang::PtBr => "Sensibilidade de Mira" }.into(),
            format!("{:.4}", mnk::aim_sensitivity()),
            RowBadge::Instant,
            match lang {
                Lang::En => "1:1 native mouse sensitivity (rad/count). Hotkeys: [ / ] adjust live.",
                Lang::PtBr => "Sensibilidade 1:1 nativa do mouse (rad/count). Atalhos [ / ] ajustam ao vivo.",
            },
        ),
        ControlRow::StickSensitivity => (
            match lang { Lang::En => "Stick Sensitivity", Lang::PtBr => "Sensibilidade do Analógico" }.into(),
            format!("{:.3}", mnk::stick_sensitivity()),
            RowBadge::Instant,
            match lang {
                Lang::En => "Mouse-to-right-stick speed (used on weapon wheel and Alt RightStickMouse).",
                Lang::PtBr => "Velocidade do mouse simulando analógico direito (roda de armas e Alt).",
            },
        ),
        ControlRow::InvertY => (
            match lang { Lang::En => "Invert Y-Axis", Lang::PtBr => "Inverter Eixo Y" }.into(),
            on_off(mnk::invert_y()),
            RowBadge::Instant,
            match lang {
                Lang::En => "Invert vertical 1:1 mouse aiming.",
                Lang::PtBr => "Inverte o movimento vertical da mira com o mouse.",
            },
        ),
        ControlRow::SprintMode => (
            match lang { Lang::En => "Sprint Mode", Lang::PtBr => "Modo de Corrida" }.into(),
            i18n::format_value(mnk::sprint_mode().as_str(), lang),
            RowBadge::Instant,
            match lang {
                Lang::En => "Optional Auto-Sprint mode: Tap (auto-tap A), HoldA (hold A), Click/Hold (LS for Standard FPS).",
                Lang::PtBr => "Modo de corrida: Tap (toque automático), HoldA (segurar A) ou Click/Hold (LS padrão FPS).",
            },
        ),
        ControlRow::KeyboardDriving => (
            match lang { Lang::En => "Keyboard Driving", Lang::PtBr => "Direção no Teclado" }.into(),
            on_off(mnk::keyboard_driving_setting()),
            RowBadge::Instant,
            match lang {
                Lang::En => "W/S gas/brake or throttle, Shift/Ctrl lean or pitch, Space handbrake, Q/E yaw, G gear. F5 toggles.",
                Lang::PtBr => "W/S acelera/freia, Shift/Ctrl inclina, Espaço freio de mão, Q/E leme, G trem de pouso. F5 alterna.",
            },
        ),
        ControlRow::VehicleAutoCenter => (
            match lang { Lang::En => "Vehicle Auto-Center", Lang::PtBr => "Centralizar Câmera em Veículos" }.into(),
            i18n::format_value(
                match mnk::vehicle_auto_center_mode() {
                    AutoCenterMode::Off => "off",
                    AutoCenterMode::Auto => "auto (1.5s)",
                    AutoCenterMode::On => "on",
                },
                lang,
            ),
            if crate::vehicle::auto_center_hook_active() { RowBadge::Instant } else { RowBadge::Restart },
            match lang {
                Lang::En => "Vehicle follow camera: Auto (1.5s mouse hold), Off (never), or On (stock). F8 cycles live.",
                Lang::PtBr => "Câmera de veículos: Auto (espera 1.5s após mover mouse), Desligado ou Ligado. F8 alterna ao vivo.",
            },
        ),
        ControlRow::NativeActions => (
            match lang { Lang::En => "Native PC Actions", Lang::PtBr => "Ações Nativas de PC" }.into(),
            on_off(mnk::native_actions_enabled()),
            RowBadge::Instant,
            match lang {
                Lang::En => "PC-native shortcuts: wheel weapon switch, H headlights, G quick-throw, X shoulder, Ctrl dive, RMB car aim.",
                Lang::PtBr => "Atalhos de PC: scroll troca arma, H faróis, G granada rápida, X ombro, Ctrl mergulho, RMB mira no carro.",
            },
        ),
        ControlRow::WheelWeaponSwitch => (
            match lang { Lang::En => "Wheel Weapon Switch", Lang::PtBr => "Troca de Arma no Scroll" }.into(),
            on_off(mnk::wheel_weapon_switch_enabled()),
            RowBadge::Instant,
            match lang {
                Lang::En => "Scroll wheel cycles weapons on foot and items inside Weapon Wheel (Map zoom and Menus unaffected).",
                Lang::PtBr => "A rodinha do mouse troca armas a pé e itens na roda de armas (zoom do mapa não é afetado).",
            },
        ),
        ControlRow::PromptStyle => (
            match lang { Lang::En => "Button Prompts", Lang::PtBr => "Ícones de Botão na Tela" }.into(),
            i18n::format_value(mnk::prompt_mode().as_str(), lang),
            RowBadge::Restart,
            match lang {
                Lang::En => "On-screen icon style: Auto (PC key caps with bindings.ini), Keys, Xbox, or PlayStation.",
                Lang::PtBr => "Estilo dos ícones na HUD: Auto (teclas PC com bindings.ini), Teclas PC, Xbox ou PlayStation.",
            },
        ),
        ControlRow::Bind(i) => {
            let m = mnk::CONTROLS[i];
            (i18n::format_title_case(m.label), mnk::format_binding(m.key), RowBadge::Info, m.about)
        }
        ControlRow::ResetDefaults => (
            match lang { Lang::En => "Reset Controls to Defaults", Lang::PtBr => "Restaurar Controles Padrão" }.into(),
            match lang { Lang::En => "Click or Press Enter", Lang::PtBr => "Clique ou Pressione Enter" }.into(),
            RowBadge::Instant,
            match lang {
                Lang::En => "Restore all default Mouse & Keyboard settings and bindings in bindings.ini.",
                Lang::PtBr => "Restaura todas as configurações e teclas padrão em bindings.ini.",
            },
        ),
    }
}

fn live_telemetry_line(
    pipeline_render: Option<&str>,
    pipeline_output: Option<&str>,
) -> Option<String> {
    let mut parts = Vec::with_capacity(3);
    match (pipeline_render, pipeline_output) {
        (Some(r), Some(o)) if r != o => parts.push(format!("{r} > {o}")),
        (_, Some(o)) => parts.push(o.to_owned()),
        _ => {}
    }
    if let Some((fps, ms)) = perf_hud::live_fps_ms() {
        parts.push(format!("{fps:.0} FPS"));
        parts.push(format!("{ms:.1} ms"));
    }
    if parts.is_empty() { None } else { Some(parts.join(" · ")) }
}

fn show_simple_hud(s: &State, lang: Lang) {
    let cats = i18n::simple_categories(lang);
    let list = SIMPLE_HUD_ROWS;
    let at = s.menu.cursor[SIMPLE_CONTROLS_HUD_PAGE].min(list.len().saturating_sub(1));
    let top = s.menu.top[SIMPLE_CONTROLS_HUD_PAGE].min(list.len().saturating_sub(SIMPLE_VISIBLE));
    let (profile_label, pipeline_render, pipeline_upscaler, pipeline_output, restart_pending) =
        header_meta(s, lang);
    let live_telemetry = live_telemetry_line(pipeline_render.as_deref(), pipeline_output.as_deref());

    let mut rows = Vec::with_capacity(SIMPLE_VISIBLE);
    for slot in 0..SIMPLE_VISIBLE {
        let Some(&item) = list.get(top + slot) else {
            break;
        };
        let selected = top + slot == at;
        let is_editing = selected && s.menu.edit.is_some();
        let (label, value, badge, _) = simple_hud_row_meta(item, lang);
        let editable = simple_hud_choice_count(item) > 0;
        let display_val = s
            .menu
            .edit
            .filter(|_| selected && editable)
            .map(|e| simple_hud_choice_text(item, e, lang))
            .unwrap_or(value);
        rows.push(MenuRow {
            label,
            control: RowControl::Choice {
                value: display_val,
                editable,
            },
            badge,
            untested: false,
            selected,
            editing: is_editing,
            modified_restart: false,
        });
    }

    let (desc_title, desc_body) = list
        .get(at)
        .map(|&item| {
            let (lbl, _, _, about) = simple_hud_row_meta(item, lang);
            (lbl, about.to_owned())
        })
        .unwrap_or_default();

    let effect_text = match lang {
        Lang::En => "Applies live with no restart required.".to_owned(),
        Lang::PtBr => "Aplica ao vivo sem precisar reiniciar.".to_owned(),
    };
    let status_line = s.menu.note.clone().unwrap_or_else(|| {
        if playstation::present() {
            match lang {
                Lang::En => "PlayStation controller detected via native HID.".to_owned(),
                Lang::PtBr => "Controle PlayStation detectado via HID nativo.".to_owned(),
            }
        } else {
            String::new()
        }
    });
    let hint_dev = match crate::modules::gameinput::last_input() {
        Some(crate::modules::gameinput::LastInput::PlayStationPad) => i18n::HintDevice::PlayStation,
        Some(crate::modules::gameinput::LastInput::Pad) => i18n::HintDevice::Xbox,
        _ => i18n::HintDevice::KeyboardMouse,
    };
    let hints = if s.menu.dropdown.is_some() {
        i18n::hints_dropdown(hint_dev, lang)
    } else if s.menu.edit.is_some() {
        i18n::hints_edit(hint_dev, lang)
    } else {
        i18n::hints_simple(hint_dev, lang)
    };

    let cat = cats[SIMPLE_CONTROLS_HUD_PAGE];
    overlay::show_menu(MenuView {
        simple_mode: true,
        live_telemetry,
        hovered_mode_toggle: s.menu.hovered_mode_toggle,
        strings: i18n::ui_strings(lang),
        profile_label,
        pipeline_render,
        pipeline_upscaler,
        pipeline_output,
        restart_pending,
        tabs: cats.iter().map(|c| c.tab.to_owned()).collect(),
        active_tab: SIMPLE_CONTROLS_HUD_PAGE,
        hovered_tab: s.menu.hovered_tab,
        category_title: cat.title.to_owned(),
        category_subtitle: cat.subtitle.to_owned(),
        rows,
        hovered_row: s.menu.hovered_row,
        hovered_close: s.menu.hovered_close,
        scroll_top: top,
        cursor_index: at,
        total_rows: list.len(),
        desc_title,
        desc_untested: false,
        desc_body,
        effect_text,
        effect_is_now: true,
        effect_is_fixed: false,
        status_line,
        hints,
        dropdown: s.menu.dropdown.as_ref().map(OpenDropdown::to_view),
    });
}

fn show_dualsense(s: &State, lang: Lang) {
    let cats = i18n::categories(lang);
    let list = DUALSENSE_ROWS;
    let at = s.menu.cursor[DUALSENSE_PAGE].min(list.len().saturating_sub(1));
    let top = s.menu.top[DUALSENSE_PAGE].min(list.len().saturating_sub(VISIBLE));
    let (profile_label, pipeline_render, pipeline_upscaler, pipeline_output, restart_pending) =
        header_meta(s, lang);

    let mut rows = Vec::with_capacity(list.len().min(VISIBLE));
    for slot in 0..VISIBLE {
        let Some(&item) = list.get(top + slot) else {
            break;
        };
        let selected = top + slot == at;
        let is_editing = selected && s.menu.edit.is_some();
        let (label, badge, _) = dualsense_row_meta(item, lang);
        let editable = dualsense_choice_count(item) > 0;
        let cur_idx = s
            .menu
            .edit
            .filter(|_| selected && editable)
            .unwrap_or_else(|| dualsense_current_idx(item));
        let display_val = dualsense_choice_text(item, cur_idx, lang);
        rows.push(MenuRow {
            label: label.to_owned(),
            control: RowControl::Choice {
                value: display_val,
                editable,
            },
            badge,
            untested: false,
            selected,
            editing: is_editing,
            modified_restart: false,
        });
    }

    let (desc_title, desc_body) = list
        .get(at)
        .map(|&item| {
            let (lbl, _, about) = dualsense_row_meta(item, lang);
            (lbl.to_owned(), about.to_owned())
        })
        .unwrap_or_default();

    let effect_text = match lang {
        Lang::En => "Live DualSense / DualShock 4 controls — changes apply instantly without restarting.".into(),
        Lang::PtBr => "Controles ao vivo para DualSense / DualShock 4 — alterações aplicam na hora sem reiniciar.".into(),
    };
    let status_line = s.menu.note.clone().unwrap_or_else(|| {
        if playstation::present() {
            match lang {
                Lang::En => "PlayStation controller active via native HID.".into(),
                Lang::PtBr => "Controle PlayStation ativo via HID nativo.".into(),
            }
        } else {
            match lang {
                Lang::En => "Tip: Connect a DualSense or DualShock 4 via USB or Bluetooth to test effects live.".into(),
                Lang::PtBr => "Dica: Conecte um DualSense ou DualShock 4 via USB ou Bluetooth para testar ao vivo.".into(),
            }
        }
    });

    let hint_dev = match crate::modules::gameinput::last_input() {
        Some(crate::modules::gameinput::LastInput::PlayStationPad) => i18n::HintDevice::PlayStation,
        Some(crate::modules::gameinput::LastInput::Pad) => i18n::HintDevice::Xbox,
        _ => i18n::HintDevice::KeyboardMouse,
    };
    let hints = if s.menu.dropdown.is_some() {
        i18n::hints_dropdown(hint_dev, lang)
    } else if s.menu.edit.is_some() {
        i18n::hints_edit(hint_dev, lang)
    } else {
        i18n::hints_browse(hint_dev, lang)
    };

    let cat = cats[DUALSENSE_PAGE];
    overlay::show_menu(MenuView {
        simple_mode: false,
        live_telemetry: None,
        hovered_mode_toggle: s.menu.hovered_mode_toggle,
        strings: i18n::ui_strings(lang),
        profile_label,
        pipeline_render,
        pipeline_upscaler,
        pipeline_output,
        restart_pending,
        tabs: cats.iter().map(|c| c.tab.to_owned()).collect(),
        active_tab: DUALSENSE_PAGE,
        hovered_tab: s.menu.hovered_tab,
        category_title: cat.title.to_owned(),
        category_subtitle: cat.subtitle.to_owned(),
        rows,
        hovered_row: s.menu.hovered_row,
        hovered_close: s.menu.hovered_close,
        scroll_top: top,
        cursor_index: at,
        total_rows: list.len(),
        desc_title,
        desc_untested: false,
        desc_body,
        effect_text,
        effect_is_now: true,
        effect_is_fixed: false,
        status_line,
        hints,
        dropdown: s.menu.dropdown.as_ref().map(OpenDropdown::to_view),
    });
}

fn show_controls(s: &State, lang: Lang) {
    let cats = i18n::categories(lang);
    let list = control_rows();
    let at = s.menu.cursor[CONTROLS_PAGE].min(list.len().saturating_sub(1));
    let top = s.menu.top[CONTROLS_PAGE].min(list.len().saturating_sub(VISIBLE));
    let (profile_label, pipeline_render, pipeline_upscaler, pipeline_output, restart_pending) =
        header_meta(s, lang);

    let mut rows = Vec::with_capacity(VISIBLE);
    for slot in 0..VISIBLE {
        let Some(&item) = list.get(top + slot) else {
            break;
        };
        let selected = top + slot == at;
        let (label, value, badge, _) = control_row_view(item, lang);
        let is_listening = selected && s.menu.rebind.is_some();
        let is_editing = selected && s.menu.edit.is_some();
        let control = match item {
            ControlRow::Bind(_) => RowControl::Action {
                value: if is_listening {
                    match lang {
                        Lang::En => "[ Press Key or Mouse1-5... ]".to_owned(),
                        Lang::PtBr => "[ Pressione Tecla ou Mouse1-5... ]".to_owned(),
                    }
                } else {
                    value
                },
                listening: is_listening,
            },
            ControlRow::ResetDefaults => RowControl::Action {
                value,
                listening: false,
            },
            _ => {
                let display_val = s
                    .menu
                    .edit
                    .filter(|_| selected)
                    .map(|e| control_choice_text(item, e, lang))
                    .unwrap_or(value);
                RowControl::Choice {
                    value: display_val,
                    editable: true,
                }
            }
        };
        rows.push(MenuRow {
            label,
            control,
            badge: if is_listening { RowBadge::Listening } else { badge },
            untested: false,
            selected,
            editing: is_editing,
            modified_restart: false,
        });
    }

    let (desc_title, desc_body) = list
        .get(at)
        .map(|&item| {
            let (lbl, _, _, about) = control_row_view(item, lang);
            (lbl, about.to_owned())
        })
        .unwrap_or_default();

    let effect_text = if s.menu.rebind.is_some() {
        match lang {
            Lang::En => "Press any keyboard key or Mouse1..Mouse5 to bind. Esc cancels; Delete clears.".to_owned(),
            Lang::PtBr => "Pressione qualquer tecla ou Mouse1..Mouse5. Esc cancela; Delete limpa.".to_owned(),
        }
    } else if let Some(ControlRow::Bind(i)) = list.get(at).copied() {
        match lang {
            Lang::En => format!(
                "Default: {}. Applies immediately and saves to bindings.ini.",
                mnk::CONTROLS[i].default_text
            ),
            Lang::PtBr => format!(
                "Padrão: {}. Aplica ao vivo e salva em bindings.ini.",
                mnk::CONTROLS[i].default_text
            ),
        }
    } else {
        match lang {
            Lang::En => "Applies immediately and saves to bindings.ini. Hotkeys: F5 on-foot, F6 cursor, F8 auto-center, [/] sens.".to_owned(),
            Lang::PtBr => "Aplica ao vivo e salva em bindings.ini. Atalhos: F5 a pé, F6 cursor, F8 câmera, [/] sens.".to_owned(),
        }
    };

    let status_line = s.menu.note.clone().unwrap_or_else(|| match mnk::bindings_path() {
        Some(p) => match lang {
            Lang::En => format!("File: {}", p.display()),
            Lang::PtBr => format!("Arquivo: {}", p.display()),
        },
        None => match lang {
            Lang::En => "Inactive: Mouse & Keyboard disabled (check bindings.ini).".to_owned(),
            Lang::PtBr => "Inativo: Mouse e Teclado desativados (verifique bindings.ini).".to_owned(),
        },
    });

    let hint_dev = match crate::modules::gameinput::last_input() {
        Some(crate::modules::gameinput::LastInput::PlayStationPad) => i18n::HintDevice::PlayStation,
        Some(crate::modules::gameinput::LastInput::Pad) => i18n::HintDevice::Xbox,
        _ => i18n::HintDevice::KeyboardMouse,
    };
    let hints = if s.menu.rebind.is_some() {
        i18n::hints_rebind(lang)
    } else if s.menu.dropdown.is_some() {
        i18n::hints_dropdown(hint_dev, lang)
    } else if s.menu.edit.is_some() {
        i18n::hints_edit(hint_dev, lang)
    } else {
        i18n::hints_browse(hint_dev, lang)
    };

    let cat = cats[CONTROLS_PAGE];
    overlay::show_menu(MenuView {
        simple_mode: false,
        live_telemetry: None,
        hovered_mode_toggle: s.menu.hovered_mode_toggle,
        strings: i18n::ui_strings(lang),
        profile_label,
        pipeline_render,
        pipeline_upscaler,
        pipeline_output,
        restart_pending,
        tabs: cats.iter().map(|c| c.tab.to_owned()).collect(),
        active_tab: CONTROLS_PAGE,
        hovered_tab: s.menu.hovered_tab,
        category_title: cat.title.to_owned(),
        category_subtitle: cat.subtitle.to_owned(),
        rows,
        hovered_row: s.menu.hovered_row,
        hovered_close: s.menu.hovered_close,
        scroll_top: top,
        cursor_index: at,
        total_rows: list.len(),
        desc_title,
        desc_untested: false,
        desc_body,
        effect_text,
        effect_is_now: s.menu.rebind.is_none(),
        effect_is_fixed: false,
        status_line,
        hints,
        dropdown: s.menu.dropdown.as_ref().map(OpenDropdown::to_view),
    });
}

/// Builds and submits the current F10 `MenuView` to `larp_gpu::overlay::show_menu`.
fn show(s: &mut State) {
    let lang = Lang::current();
    let simple = !s.menu.advanced_mode;
    let page = s.menu.page % active_page_count(s);
    let mut previous = s.menu.slider.take();
    if simple && page == SIMPLE_CONTROLS_HUD_PAGE {
        show_simple_hud(s, lang);
        return;
    }
    if !simple && page == CONTROLS_PAGE {
        show_controls(s, lang);
        return;
    }
    if !simple && page == DUALSENSE_PAGE {
        show_dualsense(s, lang);
        return;
    }
    let vis = active_visible(s);
    let list = active_setting_list(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let top = s.menu.top[page].min(list.len().saturating_sub(vis));
    let (profile_label, pipeline_render, pipeline_upscaler, pipeline_output, restart_pending) =
        header_meta(s, lang);
    let live_telemetry = if simple {
        live_telemetry_line(pipeline_render.as_deref(), pipeline_output.as_deref())
    } else {
        None
    };

    let mut rows = Vec::with_capacity(vis);
    for slot in 0..vis {
        let Some(&o) = list.get(top + slot) else {
            break;
        };
        let opt = &s.opts[o];
        let selected = top + slot == at;
        let editing = selected && s.menu.edit.is_some();
        let untested = opt.def.page == Page::Untested;
        let when = opt.when(s.live);
        let modified_restart = opt.wanted != opt.running && matches!(when, When::Start(_));
        let label = i18n::setting_label(opt.def.key, opt.def.label, lang);

        if opt.def.target == Target::FirstPersonFov {
            let value_pick = s.menu.edit.filter(|_| selected).map_or(opt.wanted, pick);
            let frac = index(value_pick) as f32 / opt.def.choices.len().max(1) as f32;
            s.menu.slider = Some(previous.take().unwrap_or_else(|| fov::Slider::new(top + slot, o)));
            rows.push(MenuRow {
                label,
                control: RowControl::Slider {
                    value: i18n::format_value(&opt.text(value_pick), lang),
                    fraction: frac,
                    can_reset: value_pick.is_some(),
                },
                badge: RowBadge::Instant,
                untested,
                selected,
                editing,
                modified_restart,
            });
            continue;
        }

        let (control, badge) = match (&opt.env, s.menu.edit.filter(|_| selected)) {
            (Some((text, _)), _) => (
                RowControl::Choice {
                    value: i18n::format_value(text, lang),
                    editable: false,
                },
                RowBadge::Env,
            ),
            (None, Some(e)) => (
                RowControl::Choice {
                    value: i18n::format_value(&opt.text(pick(e)), lang),
                    editable: true,
                },
                when_badge(when),
            ),
            (None, None) => (
                RowControl::Choice {
                    value: i18n::format_value(&opt.text(opt.wanted), lang),
                    editable: true,
                },
                when_badge(when),
            ),
        };

        rows.push(MenuRow {
            label,
            control,
            badge,
            untested,
            selected,
            editing,
            modified_restart,
        });
    }

    let selected_opt = list.get(at).map(|&o| &s.opts[o]);
    let (desc_title, desc_untested, desc_body) = match selected_opt {
        Some(o) => {
            let mut body = o.def.about.to_owned();
            if o.def.key == "frame_generation" && larp_gpu::cardmem::ultra_tight_budget() {
                body.push_str(match lang {
                    Lang::PtBr => {
                        " [GPU 4 GB: FSR 2x aplica ao vivo, mas reiniciar o jogo após ativar libera ~250 MB extras de folga na VRAM.]"
                    }
                    Lang::En => {
                        " [4 GB GPU: FSR 2x applies live, but restarting after enabling frees ~250 MB extra VRAM headroom.]"
                    }
                });
            }
            (
                i18n::setting_label(o.def.key, o.def.label, lang),
                o.def.page == Page::Untested,
                body,
            )
        }
        None => (String::new(), false, String::new()),
    };

    let (effect_text, effect_is_now, effect_is_fixed, state_line) = match selected_opt {
        Some(o) => match (&o.env, o.def.env) {
            (Some((text, _)), Some(var)) => (
                i18n::fixed_by_env_desc(var, text, lang),
                false,
                true,
                if o.def.target == Target::UpscalerScale {
                    super::ours_status(o.def.target)
                } else {
                    String::new()
                },
            ),
            _ => {
                let when = o.when(s.live);
                let is_now = matches!(when, When::Now | When::Reset);
                let running = if o.wanted != o.running && !is_now {
                    i18n::this_run_text(&i18n::format_value(&o.text(o.running), lang), lang)
                } else {
                    super::ours_status(o.def.target)
                };
                (i18n::when_text(when, lang), is_now, false, running)
            }
        },
        None => (String::new(), false, false, String::new()),
    };

    let status_line = if s.menu.note.is_none()
        && s.manager.is_none()
        && selected_opt.is_some_and(|o| o.def.target.in_block())
    {
        i18n::no_hooks_note(lang)
    } else {
        s.menu.note.clone().unwrap_or(state_line)
    };

    let hint_dev = match crate::modules::gameinput::last_input() {
        Some(crate::modules::gameinput::LastInput::PlayStationPad) => i18n::HintDevice::PlayStation,
        Some(crate::modules::gameinput::LastInput::Pad) => i18n::HintDevice::Xbox,
        _ => i18n::HintDevice::KeyboardMouse,
    };
    let hints = if s.menu.dropdown.is_some() {
        i18n::hints_dropdown(hint_dev, lang)
    } else if s.menu.edit.is_some()
        && selected_opt.is_some_and(|o| o.def.target == Target::FirstPersonFov)
    {
        i18n::hints_fov(hint_dev, lang)
    } else if s.menu.edit.is_some() {
        i18n::hints_edit(hint_dev, lang)
    } else if simple {
        i18n::hints_simple(hint_dev, lang)
    } else {
        i18n::hints_browse(hint_dev, lang)
    };

    let (tabs, category_title, category_subtitle) = if simple {
        let scats = i18n::simple_categories(lang);
        let cat = scats[page];
        (
            scats.iter().map(|c| c.tab.to_owned()).collect(),
            cat.title.to_owned(),
            cat.subtitle.to_owned(),
        )
    } else {
        let cats = i18n::categories(lang);
        let cat = cats[page];
        (
            cats.iter().map(|c| c.tab.to_owned()).collect(),
            cat.title.to_owned(),
            cat.subtitle.to_owned(),
        )
    };
    overlay::show_menu(MenuView {
        simple_mode: simple,
        live_telemetry,
        hovered_mode_toggle: s.menu.hovered_mode_toggle,
        strings: i18n::ui_strings(lang),
        profile_label,
        pipeline_render,
        pipeline_upscaler,
        pipeline_output,
        restart_pending,
        tabs,
        active_tab: page,
        hovered_tab: s.menu.hovered_tab,
        category_title,
        category_subtitle,
        rows,
        hovered_row: s.menu.hovered_row,
        hovered_close: s.menu.hovered_close,
        scroll_top: top,
        cursor_index: at,
        total_rows: list.len(),
        desc_title,
        desc_untested,
        desc_body,
        effect_text,
        effect_is_now,
        effect_is_fixed,
        status_line,
        hints,
        dropdown: s.menu.dropdown.as_ref().map(OpenDropdown::to_view),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_setting_belongs_to_exactly_one_category_and_keeps_untested_flag() {
        let mut total = 0usize;
        let mut untested_count = 0usize;
        for def in larp_game::settings::SETTINGS {
            if def.at_launch() || def.ini_only() {
                continue;
            }
            let page = page_of_key(def.key);
            assert!(page < DUALSENSE_PAGE, "{} mapped to invalid page {page}", def.key);
            total += 1;
            if def.page == Page::Untested {
                untested_count += 1;
            }
        }
        assert!(total >= 100, "expected full settings catalog, got {total}");
        assert!(untested_count >= 70, "expected untested tags preserved, got {untested_count}");
    }

    #[test]
    fn dualsense_live_controls_update_state_immediately() {
        playstation::set_live_trigger_intensity("weak");
        assert_eq!(playstation::current_trigger_intensity_spec(), "weak");
        playstation::set_live_trigger_intensity("strong");
        assert_eq!(playstation::current_trigger_intensity_spec(), "strong");

        playstation::set_live_lightbar(Some("magenta"));
        assert_eq!(playstation::current_lightbar_spec(), "magenta");
        playstation::set_live_lightbar(None);
        assert_eq!(playstation::current_lightbar_spec(), "dynamic");

        touchpad::set_live_mode("split");
        assert_eq!(touchpad::current_mode_spec(), "split");
        touchpad::set_live_mode("full");
        assert_eq!(touchpad::current_mode_spec(), "full");

        haptics::set_gain_db(12.0);
        assert_eq!(haptics::current_gain_db(), 12);
        haptics::set_gain_db(8.0);
        assert_eq!(haptics::current_gain_db(), 8);
    }

    #[test]
    fn reflection_quality_waits_for_restart_in_both_directions() {
        use crate::settings::{BLOCK_SIZE, applying, load};
        use std::sync::atomic::Ordering;

        const CHILD: &str = "LARP_TEST_REFLECTION_RESTART";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let root = std::env::temp_dir().join(format!("larp-reflections-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("settings.ini");
        std::fs::write(&path, "[untested]\nreflection_quality = default\n").unwrap();
        let apply = |title: i32| {
            let mut block = [0u8; BLOCK_SIZE];
            block[0x4c4..0x4c8].copy_from_slice(&title.to_le_bytes());
            // SAFETY: this test owns a complete, writable settings block.
            unsafe { applying(block.as_mut_ptr()) };
            i32::from_le_bytes(block[0x4c4..0x4c8].try_into().unwrap())
        };
        load(path.clone());
        assert_eq!(apply(0), 0);
        let refl_page = page_of_key("reflection_quality");
        for (actions, saved, title, current, next) in [
            (&[LEFT][..], "ultra", 0, 0, 3),
            (&[RIGHT, RIGHT][..], "low", 1, 3, 0),
            (&[LEFT][..], "default", 1, 0, 1),
        ] {
            {
                let mut guard = state();
                let s = guard.as_mut().unwrap();
                s.live = true;
                s.menu.advanced_mode = true;
                s.menu.page = refl_page;
                let rows = on_page(s, refl_page);
                let row = rows
                    .iter()
                    .position(|&i| s.opts[i].def.key == "reflection_quality")
                    .unwrap();
                s.menu.cursor[refl_page] = row;
                act_on(s, CONFIRM);
                for &action in actions {
                    act_on(s, action);
                }
                act_on(s, CONFIRM);
                let opt = &s.opts[rows[row]];
                assert_eq!(when_badge(opt.when(s.live)), RowBadge::Restart);
                assert_ne!(opt.wanted, opt.running);
                assert_eq!(opt.queued, None);
                assert!(!QUEUED.load(Ordering::Acquire));
            }
            assert_eq!(apply(title), current);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                format!("[untested]\nreflection_quality = {saved}\n")
            );
            load(path.clone());
            assert_eq!(apply(1), next);
        }

        let mut guard = state();
        let s = guard.as_mut().unwrap();
        s.live = true;
        for (key, when) in [("mirror_quality", When::Reset), ("particle_quality", When::Now)] {
            let i = s.opts.iter().position(|o| o.def.key == key).unwrap();
            assert_eq!(s.opts[i].when(s.live), when);
            change(s, i, Some(1));
            assert_eq!(s.opts[i].queued, Some(Some(1)));
            assert!(QUEUED.swap(false, Ordering::AcqRel));
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn the_screen_effects_help_is_present_and_marked() {
        for key in ["depth_of_field", "vignette", "aim_vignette", "dark_edges", "heat_haze"] {
            let def = larp_game::settings::SETTINGS.iter().find(|s| s.key == key).expect(key);
            assert!(def.about.starts_with("Experimental"), "{key}");
            assert_eq!(page_of_key(key), 3, "{key} should be in Image & Effects");
        }
    }

    #[test]
    fn simple_mode_exposes_quick_and_controls_hud_with_live_graph_style() {
        let mut s = State {
            path: std::env::temp_dir().join("larp-simple-mode-test.ini"),
            file: super::super::file::File::parse(""),
            opts: Vec::new(),
            menu: Menu::default(),
            manager: None,
            live: true,
            applied: false,
        };
        assert!(!s.menu.advanced_mode);
        assert_eq!(active_page_count(&s), 4);
        // Switch to Controls & HUD (tab 3) and toggle F9 frametime graph style live.
        switch_page(&mut s, SIMPLE_CONTROLS_HUD_PAGE);
        assert_eq!(s.menu.page, SIMPLE_CONTROLS_HUD_PAGE);
        let initial = perf_hud::graph_style();
        step_simple_hud_immediate(&mut s, SimpleHudRow::PerfGraphStyle, true);
        let toggled = perf_hud::graph_style();
        assert_ne!(initial, toggled);
        perf_hud::set_graph_style(initial);
        // Toggle Simple -> Advanced -> Simple preserving independent tab state.
        set_advanced_mode(&mut s, true);
        assert!(s.menu.advanced_mode);
        assert_eq!(active_page_count(&s), PAGE_COUNT);
        switch_page(&mut s, DUALSENSE_PAGE);
        set_advanced_mode(&mut s, false);
        assert!(!s.menu.advanced_mode);
        assert_eq!(s.menu.page, SIMPLE_CONTROLS_HUD_PAGE);
    }
}
