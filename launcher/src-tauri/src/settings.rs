use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[allow(dead_code)]
#[path = "../../../crates/larp-game/src/settings.rs"]
mod title;
pub use title::{Page, SETTINGS};

pub type Values = BTreeMap<String, String>;
pub const DEFAULT: &str = "default";

struct ExtraChoice {
    text: &'static str,
    value: f64,
}

const fn ec(text: &'static str, value: f64) -> ExtraChoice {
    ExtraChoice { text, value }
}

const EXTRA_SWITCH: &[ExtraChoice] = &[ec("on", 1.0), ec("off", 0.0)];
const EXTRA_FOV: &[ExtraChoice] = &[
    ec("70", 70.0), ec("75", 75.0), ec("80", 80.0), ec("84", 84.0), ec("85", 85.0),
    ec("90", 90.0), ec("95", 95.0), ec("100", 100.0), ec("105", 105.0), ec("110", 110.0),
    ec("115", 115.0), ec("120", 120.0),
];
const EXTRA_FOV_OR_GAME: &[ExtraChoice] = &[
    ec("game", 0.0),
    ec("70", 70.0), ec("75", 75.0), ec("80", 80.0), ec("84", 84.0), ec("85", 85.0),
    ec("90", 90.0), ec("95", 95.0), ec("100", 100.0), ec("105", 105.0), ec("110", 110.0),
    ec("115", 115.0), ec("120", 120.0),
];

struct ExtraSetting {
    key: &'static str,
    page: Page,
    label: &'static str,
    about: &'static str,
    choices: &'static [ExtraChoice],
    default_detail: Option<&'static str>,
}

/// Modern-engine `[picture]` settings not present in legacy `crates/larp-game/src/settings.rs`.
/// Exposed to Launcher Settings UI, `Ctrl+F` Spotlight search, and `settings.ini` round-trip.
const MODERN_EXTRA: &[ExtraSetting] = &[
    ExtraSetting {
        key: "light_estimate",
        page: Page::Picture,
        label: "Light estimate (RT Off)",
        about: "Estimates indirect wall/floor light when Ray Tracing is off. Higher brightens shade; off leaves interiors dark.",
        choices: &[ec("0.8", 0.8), ec("1", 1.0), ec("0.5", 0.5), ec("off", 0.0)],
        default_detail: Some("0.8"),
    },
    ExtraSetting {
        key: "probe_light",
        page: Page::Picture,
        label: "Light estimate by probes (RT Off)",
        about: "On: the engine lights surfaces & glass temporally from remembered directional probes (cleaner windows/frames at distance). Off: screen-space overlay.",
        choices: EXTRA_SWITCH,
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "reflection_estimate",
        page: Page::Picture,
        label: "Reflection estimate (RT Off)",
        about: "On: fills missed glossy/glass reflections with an environment estimate instead of pure black patches. Only with Ray Tracing off.",
        choices: &[ec("off", 0.0), ec("on", 1.0)],
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "neutral_probe",
        page: Page::Picture,
        label: "Neutral probe light (RT Off)",
        about: "Uses uniform faint grey light instead of the screen-based light estimate. Only with Ray Tracing off.",
        choices: &[ec("off", 0.0), ec("on", 0.3)],
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "fog_cap",
        page: Page::Picture,
        label: "Fog brightness cap (RT Off)",
        about: "Caps fog/haze brightness relative to surrounding light. Lower reduces glow. Only with Ray Tracing off.",
        choices: &[ec("1", 1.0), ec("0.5", 0.5), ec("0.6", 0.6), ec("0.75", 0.75), ec("1.5", 1.5), ec("2", 2.0), ec("no cap", 0.0)],
        default_detail: Some("1"),
    },
    ExtraSetting {
        key: "mirror_light",
        page: Page::Picture,
        label: "Mirror light (RT Off)",
        about: "Lights rooms inside mirrors when Ray Tracing is off (otherwise black). Higher is brighter.",
        choices: &[ec("1", 1.0), ec("off", 0.0), ec("2", 2.0), ec("4", 4.0)],
        default_detail: Some("1"),
    },
    ExtraSetting {
        key: "shadow_lift",
        page: Page::Picture,
        label: "Gray shadow lift",
        about: "Lifts the darkest parts of the finished SDR picture while keeping highlights and HUD untouched.",
        choices: &[
            ec("off", 0.0), ec("10%", 0.03), ec("20%", 0.06), ec("30%", 0.09), ec("40%", 0.12),
            ec("50%", 0.15), ec("60%", 0.18), ec("70%", 0.21), ec("80%", 0.24), ec("90%", 0.27), ec("100%", 0.3),
        ],
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "distant_rt_shadows",
        page: Page::Picture,
        label: "Distant RT shadows",
        about: "Off: far lights cast no ray-traced shadows, saving GPU time when RT is on.",
        choices: EXTRA_SWITCH,
        default_detail: Some("on"),
    },
    ExtraSetting {
        key: "water_light",
        page: Page::Picture,
        label: "Water light",
        about: "Off: disables volumetric depth light in water (darker/bluer water, slightly faster).",
        choices: EXTRA_SWITCH,
        default_detail: Some("on"),
    },
    ExtraSetting {
        key: "sharper_textures",
        page: Page::Picture,
        label: "Sharper textures",
        about: "Streams textures for display resolution rather than upscaler render resolution (uses more VRAM).",
        choices: &[ec("off", 0.0), ec("on", 1.0)],
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "car_detail_distance",
        page: Page::Picture,
        label: "Car detail distance",
        about: "Scales how far vehicles keep full detail (12.5% to 150%). Lower helps CPU/GPU in dense traffic.",
        choices: &[
            ec("12.5%", 0.125), ec("25%", 0.25), ec("37.5%", 0.375), ec("50%", 0.5),
            ec("62.5%", 0.625), ec("75%", 0.75), ec("100%", 1.0), ec("125%", 1.25), ec("150%", 1.5),
        ],
        default_detail: Some("100%"),
    },
    ExtraSetting {
        key: "lens_flare",
        page: Page::Picture,
        label: "Lens flare",
        about: "Off: disables sun and lamp lens flares.",
        choices: EXTRA_SWITCH,
        default_detail: Some("on"),
    },
    ExtraSetting {
        key: "screen_overlay",
        page: Page::Picture,
        label: "Screen overlay",
        about: "Off: disables full-screen post-process overlay textures.",
        choices: EXTRA_SWITCH,
        default_detail: Some("on"),
    },
    ExtraSetting {
        key: "darkening_strength",
        page: Page::Picture,
        label: "Screen darkening strength",
        about: "Controls intensity of dark screen edges and overlay effects (custom uses individual toggles).",
        choices: &[ec("custom", -1.0), ec("0%", 0.0), ec("25%", 0.25), ec("50%", 0.5), ec("75%", 0.75), ec("100%", 1.0)],
        default_detail: Some("custom"),
    },
    ExtraSetting {
        key: "color_temperature",
        page: Page::Picture,
        label: "Color temperature",
        about: "Shifts finished picture cooler (negative) or warmer (positive) without affecting the HUD.",
        choices: &[
            ec("-100%", -1.0), ec("-80%", -0.8), ec("-60%", -0.6), ec("-50%", -0.5), ec("-40%", -0.4),
            ec("-30%", -0.3), ec("-20%", -0.2), ec("-10%", -0.1), ec("0%", 0.0),
            ec("+10%", 0.1), ec("+20%", 0.2), ec("+30%", 0.3), ec("+40%", 0.4), ec("+50%", 0.5),
            ec("+60%", 0.6), ec("+80%", 0.8), ec("+100%", 1.0),
        ],
        default_detail: Some("0%"),
    },
    ExtraSetting {
        key: "exposure",
        page: Page::Picture,
        label: "Exposure (EV)",
        about: "Adjusts finished picture brightness (-2.0 to +2.0 EV) without affecting the HUD.",
        choices: &[
            ec("-2.0", -2.0), ec("-1.5", -1.5), ec("-1.0", -1.0), ec("-0.75", -0.75), ec("-0.5", -0.5),
            ec("-0.25", -0.25), ec("0.0", 0.0), ec("+0.25", 0.25), ec("+0.5", 0.5), ec("+0.75", 0.75),
            ec("+1.0", 1.0), ec("+1.5", 1.5), ec("+2.0", 2.0),
        ],
        default_detail: Some("0.0"),
    },
    ExtraSetting {
        key: "hud_placement",
        page: Page::Picture,
        label: "HUD placement",
        about: "Places radar centered (16:9 safe zone) or at screen edges on ultrawide monitors.",
        choices: &[ec("centered", 0.0), ec("screen edges", 1.0)],
        default_detail: Some("centered"),
    },
    ExtraSetting {
        key: "hud_scale",
        page: Page::Picture,
        label: "HUD scale",
        about: "Scales the radar size in the lower-left corner (50% to 150%).",
        choices: &[ec("50%", 0.5), ec("75%", 0.75), ec("100%", 1.0), ec("125%", 1.25), ec("150%", 1.5)],
        default_detail: Some("100%"),
    },
    ExtraSetting {
        key: "third_person_fov",
        page: Page::Picture,
        label: "Third-person FOV on foot",
        about: "Base horizontal field of view at 16:9 behind the character on foot.",
        choices: EXTRA_FOV,
        default_detail: None,
    },
    ExtraSetting {
        key: "third_person_vehicle_fov",
        page: Page::Picture,
        label: "Third-person FOV in vehicles",
        about: "Base horizontal field of view at 16:9 behind a vehicle.",
        choices: EXTRA_FOV,
        default_detail: None,
    },
    ExtraSetting {
        key: "first_person_vehicle_fov",
        page: Page::Picture,
        label: "First-person FOV in vehicles",
        about: "Base horizontal field of view at 16:9 inside a vehicle.",
        choices: EXTRA_FOV_OR_GAME,
        default_detail: Some("game"),
    },
    ExtraSetting {
        key: "first_person_prompt",
        page: Page::Picture,
        label: "First-person button prompt",
        about: "Shows the in-game button prompt for first/third person toggle.",
        choices: EXTRA_SWITCH,
        default_detail: Some("on"),
    },
    ExtraSetting {
        key: "stay_under_screen",
        page: Page::Picture,
        label: "Stay under display refresh rate",
        about: "Keeps output frames (including Frame Generation) just under display refresh rate (VRR/G-Sync friendly).",
        choices: &[ec("off", 0.0), ec("on", 1.0)],
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "rr_preset",
        page: Page::Picture,
        label: "Ray Reconstruction preset",
        about: "Selects the NVIDIA Ray Reconstruction model preset (D or E).",
        choices: &[ec("d", 4.0), ec("e", 5.0)],
        default_detail: None,
    },
    ExtraSetting {
        key: "rr_raw",
        page: Page::Picture,
        label: "Raw reflections (RR Ultra)",
        about: "Feeds raw reflection rays into Ray Reconstruction for maximum detail (costs FPS; restart).",
        choices: EXTRA_SWITCH,
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "fsr4_int8",
        page: Page::Picture,
        label: "FSR 4 INT8 model",
        about: "Uses a custom FSR 4 INT8 amd_fidelityfx_upscaler_dx12.dll from fsr4-int8 folder (restart).",
        choices: EXTRA_SWITCH,
        default_detail: Some("off"),
    },
    ExtraSetting {
        key: "frame_warp_reach",
        page: Page::Picture,
        label: "Frame Warp reach",
        about: "Maximum turn angle compensated by NVIDIA Frame Warp (1.0° to 4.0°).",
        choices: &[ec("1.0°", 1.0), ec("1.5°", 1.5), ec("1.9°", 1.9), ec("2.5°", 2.5), ec("3.0°", 3.0), ec("4.0°", 4.0)],
        default_detail: Some("1.9°"),
    },
    ExtraSetting {
        key: "nvapi_cvv",
        page: Page::Picture,
        label: "NVAPI CPU-Visible VRAM (CVV)",
        about: "Enables NVIDIA NVAPI CPU-Visible VRAM on ReBAR-capable cards when Windows does not expose it (restart).",
        choices: &[ec("off", 0.0), ec("on", 1.0)],
        default_detail: Some("off"),
    },
];

fn find_extra(key: &str) -> Option<&'static ExtraSetting> {
    MODERN_EXTRA.iter().find(|e| e.key == key)
}

fn parse_extra_value(def: &ExtraSetting, value: &str) -> Option<&'static str> {
    if value.eq_ignore_ascii_case(DEFAULT) {
        return Some(DEFAULT);
    }
    def.choices
        .iter()
        .find(|c| c.text.eq_ignore_ascii_case(value))
        .or_else(|| {
            let number = value.parse::<f64>().ok()?;
            def.choices.iter().find(|c| (c.value - number).abs() < 1e-4)
        })
        .map(|c| c.text)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    key: &'static str,
    label: &'static str,
    description: &'static str,
    choices: Vec<&'static str>,
    default_detail: Option<&'static str>,
    advanced: bool,
    launch_only: bool,
}

pub fn definitions() -> Vec<Definition> {
    let mut out: Vec<Definition> = SETTINGS
        .iter()
        .map(|def| Definition {
            key: def.key,
            label: def.label,
            description: def.about,
            choices: def.choices.iter().map(|choice| choice.text).collect(),
            default_detail: def.target.layer_default(),
            advanced: def.page == Page::Untested,
            launch_only: def.at_launch(),
        })
        .collect();
    for extra in MODERN_EXTRA {
        if out.iter().any(|d| d.key == extra.key) {
            continue;
        }
        out.push(Definition {
            key: extra.key,
            label: extra.label,
            description: extra.about,
            choices: extra.choices.iter().map(|c| c.text).collect(),
            default_detail: extra.default_detail,
            advanced: extra.page == Page::Untested,
            launch_only: false,
        });
    }
    out
}

fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with([';', '#', '[']) {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.split([';', '#']).next()?.trim()))
}

fn floor_percent_choice(def: &title::Setting, value: &str) -> Option<&'static str> {
    if !matches!(
        def.key,
        "draw_scale" | "crowd_density" | "traffic_density" | "panel_scale"
    ) {
        return None;
    }
    let t = value.trim();
    let factor = if let Some(pct) = t.strip_suffix('%') {
        pct.trim().parse::<f64>().ok()? / 100.0
    } else {
        let raw = t.parse::<f64>().ok()?;
        if !raw.is_finite() || raw < 0.0 {
            return None;
        }
        if raw > 2.5 { raw / 100.0 } else { raw }
    };
    if !factor.is_finite() || factor < 0.0 || def.choices.is_empty() {
        return None;
    }
    let mut best: Option<&'static str> = None;
    for choice in def.choices {
        if choice.value <= factor + 1e-4 {
            best = Some(choice.text);
        }
    }
    Some(best.unwrap_or(def.choices[0].text))
}

fn parse_value(def: &title::Setting, value: &str) -> Option<&'static str> {
    if value.eq_ignore_ascii_case(DEFAULT) {
        return Some(DEFAULT);
    }
    if def.key == "ray_reconstruction" && value.eq_ignore_ascii_case("raw") {
        return def
            .choices
            .iter()
            .find(|choice| choice.text.eq_ignore_ascii_case("ultra"))
            .map(|choice| choice.text);
    }
    def.choices
        .iter()
        .find(|choice| choice.text.eq_ignore_ascii_case(value))
        .or_else(|| {
            let number = value.parse::<f64>().ok()?;
            def.choices
                .iter()
                .find(|choice| (choice.value - number).abs() < 1e-4)
        })
        .map(|choice| choice.text)
        .or_else(|| floor_percent_choice(def, value))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingCheck {
    Default,
    Exact(&'static str),
    Adjusted(&'static str),
    Unknown,
    LaunchOnly,
    Invalid,
}

/// Validates a single `(key, raw_value)` pair from an imported/shared profile
/// without aborting the entire batch, distinguishing exact matches, normalized/
/// floored adjustments, unknown keys, launch-only keys, and invalid values.
pub fn check_setting_value(key: &str, raw_value: &str) -> SettingCheck {
    let trimmed = raw_value.trim();
    if let Some(def) = SETTINGS.iter().find(|d| d.key == key) {
        if def.at_launch() {
            return SettingCheck::LaunchOnly;
        }
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(DEFAULT) {
            return SettingCheck::Default;
        }
        if let Some(exact) = def
            .choices
            .iter()
            .find(|choice| choice.text.eq_ignore_ascii_case(trimmed))
        {
            return SettingCheck::Exact(exact.text);
        }
        if let Some(normalized) = parse_value(def, trimmed) {
            if normalized == DEFAULT {
                return SettingCheck::Default;
            }
            return SettingCheck::Adjusted(normalized);
        }
        return SettingCheck::Invalid;
    }
    let Some(extra) = find_extra(key) else {
        return SettingCheck::Unknown;
    };
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(DEFAULT) {
        return SettingCheck::Default;
    }
    if let Some(exact) = extra
        .choices
        .iter()
        .find(|choice| choice.text.eq_ignore_ascii_case(trimmed))
    {
        return SettingCheck::Exact(exact.text);
    }
    if let Some(normalized) = parse_extra_value(extra, trimmed) {
        if normalized == DEFAULT {
            return SettingCheck::Default;
        }
        return SettingCheck::Adjusted(normalized);
    }
    SettingCheck::Invalid
}

fn parse(text: &str) -> Values {
    let mut values = Values::new();
    for (key, value) in text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(entry)
    {
        if let Some(def) = SETTINGS
            .iter()
            .find(|def| !def.at_launch() && def.key == key)
            && let Some(value) = parse_value(def, value)
        {
            if value == DEFAULT {
                values.remove(key);
            } else {
                values.insert(key.into(), value.into());
            }
        } else if let Some(extra) = find_extra(key)
            && let Some(value) = parse_extra_value(extra, value)
        {
            if value == DEFAULT {
                values.remove(key);
            } else {
                values.insert(key.into(), value.into());
            }
        }
    }
    values
}

pub fn read_optional(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .context("Destination has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Creating {}", parent.display()))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("Replacing {}", path.display()))?;
    Ok(())
}

pub fn path(data_dir: &Path) -> std::path::PathBuf {
    crate::config::title_data_dir(data_dir).join("settings.ini")
}

pub fn load(data_dir: &Path) -> Result<Values> {
    Ok(parse(&read_optional(&path(data_dir))?))
}

/// Returns the modification timestamp (UNIX ms) of `settings.ini`, or 0 if absent.
/// Lightweight single `stat()` call used for live F10 -> Launcher auto-sync when idle.
pub fn modified_ms(data_dir: &Path) -> u64 {
    fs::metadata(path(data_dir))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn comment_only(line: &str) -> Option<String> {
    let (_, value) = line.split_once('=')?;
    let i = value.find([';', '#'])?;
    let leading = &line[..line.len() - line.trim_start().len()];
    Some(format!("{leading}{}", &value[i..]))
}

fn rewrite(text: &str, changes: &Values) -> Result<String> {
    let defs: HashMap<_, _> = SETTINGS.iter().map(|def| (def.key, def)).collect();
    let extras: HashMap<_, _> = MODERN_EXTRA.iter().map(|def| (def.key, def)).collect();
    let mut normalized = Values::new();
    for (key, value) in changes {
        if let Some(def) = defs.get(key.as_str()) {
            ensure!(!def.at_launch(), "{key} is a launch setting");
            if value == DEFAULT || def.choices.iter().any(|choice| choice.text == value) {
                normalized.insert(key.clone(), value.clone());
            } else if let Some(floored) = floor_percent_choice(def, value) {
                normalized.insert(key.clone(), floored.to_owned());
            } else {
                anyhow::bail!("Invalid value `{value}` for {}", def.label);
            }
        } else if let Some(extra) = extras.get(key.as_str()) {
            if value == DEFAULT || extra.choices.iter().any(|choice| choice.text == value) {
                normalized.insert(key.clone(), value.clone());
            } else if let Some(parsed) = parse_extra_value(extra, value) {
                normalized.insert(key.clone(), parsed.to_owned());
            } else {
                anyhow::bail!("Invalid value `{value}` for {}", extra.label);
            }
        } else {
            anyhow::bail!("Unknown setting {key}");
        }
    }
    let changes = &normalized;

    let (bom, source) = text
        .strip_prefix('\u{feff}')
        .map_or(("", text), |source| ("\u{feff}", source));
    let newline = if source.contains("\r\n") || source.is_empty() {
        "\r\n"
    } else {
        "\n"
    };
    let lines: Vec<_> = source.lines().collect();
    let last: HashMap<_, _> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| entry(line).map(|(key, _)| (key, i)))
        .collect();
    let mut explicit_defaults = HashSet::new();
    for (key, value) in lines.iter().filter_map(|line| entry(line)) {
        if let Some(def) = defs.get(key)
            && let Some(value) = parse_value(def, value)
        {
            if value == DEFAULT {
                explicit_defaults.insert(key);
            } else {
                explicit_defaults.remove(key);
            }
        } else if let Some(extra) = extras.get(key)
            && let Some(value) = parse_extra_value(extra, value)
        {
            if value == DEFAULT {
                explicit_defaults.insert(key);
            } else {
                explicit_defaults.remove(key);
            }
        }
    }
    let mut written = HashSet::new();
    let mut out = Vec::with_capacity(lines.len() + changes.len());
    for (i, line) in lines.into_iter().enumerate() {
        let Some((key, value)) = entry(line) else {
            out.push(line.to_owned());
            continue;
        };
        let is_launch = defs.get(key).is_some_and(|d| d.at_launch());
        if !defs.contains_key(key) && !extras.contains_key(key) {
            out.push(line.to_owned());
            continue;
        }

        if let Some(new) = changes.get(key) {
            if new != DEFAULT && last.get(key) == Some(&i) {
                let (prefix, value) = line.split_once('=').unwrap();
                let after_indent = value.trim_start();
                let whitespace = &value[..value.len() - after_indent.len()];
                let suffix = after_indent.find([';', '#']).map_or("", |pos| {
                    let start = after_indent[..pos].trim_end().len();
                    &after_indent[start..]
                });
                let suffix = if suffix.starts_with([';', '#']) {
                    format!(" {suffix}")
                } else {
                    suffix.to_owned()
                };
                out.push(format!("{prefix}={whitespace}{new}{suffix}"));
                written.insert(key);
            } else if let Some(comment) = comment_only(line) {
                out.push(comment);
            }
        } else if is_launch
            || explicit_defaults.contains(key)
            || value.eq_ignore_ascii_case(DEFAULT)
        {
            if let Some(comment) = comment_only(line) {
                out.push(comment);
            }
        } else {
            out.push(line.to_owned());
        }
    }

    for (page, section) in [(Page::Picture, "picture"), (Page::Untested, "untested")] {
        let mut additions: Vec<_> = SETTINGS
            .iter()
            .filter_map(|def| {
                let value = changes.get(def.key)?;
                (def.page == page && value != DEFAULT && !written.contains(def.key))
                    .then(|| format!("{} = {value}", def.key))
            })
            .collect();
        for extra in MODERN_EXTRA {
            if defs.contains_key(extra.key) {
                continue;
            }
            if let Some(value) = changes.get(extra.key)
                && extra.page == page
                && value != DEFAULT
                && !written.contains(extra.key)
            {
                additions.push(format!("{} = {value}", extra.key));
            }
        }
        if additions.is_empty() {
            continue;
        }
        let header = format!("[{section}]");
        if let Some(start) = out
            .iter()
            .rposition(|line| line.trim().eq_ignore_ascii_case(&header))
        {
            let end = out[start + 1..]
                .iter()
                .position(|line| line.trim_start().starts_with('['))
                .map_or(out.len(), |next| start + 1 + next);
            let after = (start + 1..end)
                .rev()
                .find(|i| entry(&out[*i]).is_some())
                .unwrap_or(start);
            out.splice(after + 1..after + 1, additions);
        } else {
            if out.last().is_some_and(|line| !line.is_empty()) {
                out.push(String::new());
            }
            out.push(header);
            out.extend(additions);
        }
    }

    if out.is_empty() {
        return Ok(bom.to_owned());
    }
    Ok(format!("{bom}{}{newline}", out.join(newline)))
}

pub fn save(data_dir: &Path, changes: &Values) -> Result<Values> {
    let path = path(data_dir);
    let before = read_optional(&path)?;
    let after = rewrite(&before, changes)?;
    if before != after || !path.exists() {
        atomic_write(&path, after.as_bytes())?;
    }
    Ok(parse(&after))
}

/// Clears all known non-launch title overrides in `settings.ini` back to 1:1 console defaults,
/// preserving user comments and unknown keys.
pub fn reset_to_defaults(data_dir: &Path) -> Result<Values> {
    let mut defaults: Values = SETTINGS
        .iter()
        .filter(|def| !def.at_launch())
        .map(|def| (def.key.to_owned(), DEFAULT.to_owned()))
        .collect();
    for extra in MODERN_EXTRA {
        defaults
            .entry(extra.key.to_owned())
            .or_insert_with(|| DEFAULT.to_owned());
    }
    save(data_dir, &defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upscaler_mode_native_loads_by_text_and_number() {
        for line in ["upscaler_mode = native\r\n", "upscaler_mode = 1.0\r\n"] {
            let temp = tempfile::tempdir().unwrap();
            let text = format!("[picture]\r\n{line}");
            atomic_write(&path(temp.path()), text.as_bytes()).unwrap();
            assert_eq!(load(temp.path()).unwrap()["upscaler_mode"], "native", "{line}");
        }
    }

    #[test]
    fn round_trip_preserves_comments_sections_and_f10_edits() {
        let temp = tempfile::tempdir().unwrap();
        let original = concat!(
            "\u{feff}; header\r\n[picture]\r\n",
            "frame_rate = 40 ; cap\r\n",
            "frame_rate = 60 # active\r\n",
            "resolution = 1280x720 ; launch only\r\n",
            "taa = default ; existing note\r\n",
            "upscaler_mode = 0.5\r\n",
            "newer_key = setting\r\n",
            "[untested]\r\n",
            "water_quality = high\r\n",
        );
        atomic_write(&path(temp.path()), original.as_bytes()).unwrap();
        assert_eq!(load(temp.path()).unwrap()["upscaler_mode"], "performance");
        let edits = Values::from([
            ("frame_rate".into(), "30".into()),
            ("motion_blur".into(), "off".into()),
            ("vehicle_hd_count".into(), "4".into()),
        ]);
        let loaded = save(temp.path(), &edits).unwrap();
        let updated = fs::read_to_string(path(temp.path())).unwrap();
        assert!(updated.starts_with("\u{feff}; header\r\n[picture]"));
        for comment in ["; cap", "# active", "; launch only", "; existing note"] {
            assert!(updated.contains(comment));
        }
        assert!(updated.contains("newer_key = setting"));
        assert_eq!(loaded["water_quality"], "high");
        assert_eq!(loaded["frame_rate"], "30");
        assert_eq!(loaded, load(temp.path()).unwrap());
        assert!(!updated.contains("resolution ="));
        assert!(!updated.contains(" = default"));
        assert_eq!(rewrite(&updated, &edits).unwrap(), updated);
    }

    #[test]
    fn removing_a_default_override_does_not_reactivate_a_duplicate() {
        let text = "taa = 1\ntaa = default\n";
        let cleaned = rewrite(text, &Values::new()).unwrap();
        assert!(parse(&cleaned).is_empty());
    }

    #[test]
    fn screen_effect_toggles_round_trip_through_settings_ini() {
        let temp = tempfile::tempdir().unwrap();
        let edits = Values::from([
            ("depth_of_field".into(), "off".into()),
            ("vignette".into(), "off".into()),
            ("aim_vignette".into(), "off".into()),
            ("dark_edges".into(), "off".into()),
            ("heat_haze".into(), "off".into()),
        ]);
        let loaded = save(temp.path(), &edits).unwrap();
        for key in ["depth_of_field", "vignette", "aim_vignette", "dark_edges", "heat_haze"] {
            assert_eq!(loaded.get(key).map(String::as_str), Some("off"), "{key}");
        }
        assert!(rewrite("", &Values::from([("resolution".into(), "1920x1080".into())])).is_err());
    }

    #[test]
    fn reset_to_defaults_clears_known_overrides_and_preserves_comments() {
        let temp = tempfile::tempdir().unwrap();
        let original = concat!(
            "; user comment\r\n",
            "[picture]\r\n",
            "frame_rate = 60\r\n",
            "texture_detail = 2 levels down\r\n",
            "[untested]\r\n",
            "bvh_quality = low\r\n",
            "future_unknown_key = keep_me\r\n",
        );
        atomic_write(&path(temp.path()), original.as_bytes()).unwrap();
        let after = reset_to_defaults(temp.path()).unwrap();
        assert!(after.is_empty(), "expected all known overrides cleared, got {after:?}");
        let raw = fs::read_to_string(path(temp.path())).unwrap();
        assert!(raw.contains("; user comment"));
        assert!(raw.contains("future_unknown_key = keep_me"));
        assert!(!raw.contains("texture_detail"));
        assert!(!raw.contains("bvh_quality"));
    }

    #[test]
    fn views_ts_preset_tables_and_auto_hardware_keys_are_all_valid() {
        let views_src = include_str!("../../src/views.ts");
        for table_name in [
            "PS5_PRO_SETTINGS",
            "ENTRY_GPU_OPT_SETTINGS",
            "MESH_EMU_SHADOW_GI_OPT_SETTINGS",
        ] {
            let start = views_src
                .find(&format!("export const {table_name}"))
                .unwrap_or_else(|| panic!("missing {table_name} in views.ts"));
            let body_start = views_src[start..].find('{').unwrap() + start + 1;
            let body_end = views_src[body_start..].find("\n}").unwrap() + body_start;
            let body = &views_src[body_start..body_end];
            let mut batch = Values::new();
            for line in body.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with("//") {
                    continue;
                }
                if let Some((k, rest)) = line.split_once(':') {
                    let key = k.trim().trim_matches('\'').trim_matches('"');
                    let val = rest
                        .split("//")
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches(',')
                        .trim()
                        .trim_matches('\'')
                        .trim_matches('"');
                    if !key.is_empty() && !val.is_empty() {
                        batch.insert(key.to_owned(), val.to_owned());
                    }
                }
            }
            assert!(!batch.is_empty(), "{table_name} parsed empty");
            for (k, v) in &batch {
                let def = SETTINGS
                    .iter()
                    .find(|d| d.key == k)
                    .unwrap_or_else(|| panic!("{table_name} has unknown key {k}"));
                assert!(!def.at_launch(), "{table_name} contains launch-only key {k}");
                assert!(
                    v == DEFAULT || def.choices.iter().any(|c| c.text == v),
                    "{table_name} has non-exact value {k}={v}"
                );
            }
            rewrite("", &batch).unwrap_or_else(|e| {
                panic!("{table_name} contains invalid key/value for settings.ini: {e}")
            });
        }
        let rx5700_batch = Values::from([
            ("upscaler".into(), "fsr".into()),
            ("upscaler_mode".into(), "quality".into()),
            ("frame_generation".into(), "off".into()),
            ("frame_generator".into(), "fsr".into()),
            ("texture_detail".into(), "1 level down".into()),
            ("draw_scale".into(), "80%".into()),
            ("traffic_density".into(), "75%".into()),
            ("crowd_density".into(), "75%".into()),
            ("reflex".into(), "off".into()),
        ]);
        rewrite("", &rx5700_batch).expect("RX 5700 Auto-Hardware batch must be 100% valid");
        let floored = rewrite(
            "",
            &Values::from([
                ("draw_scale".into(), "75%".into()),
                ("traffic_density".into(), "60%".into()),
                ("crowd_density".into(), "45%".into()),
                ("panel_scale".into(), "110%".into()),
            ]),
        )
        .unwrap();
        let parsed = parse(&floored);
        assert_eq!(parsed.get("draw_scale").map(String::as_str), Some("70%"));
        assert_eq!(parsed.get("traffic_density").map(String::as_str), Some("50%"));
        assert_eq!(parsed.get("crowd_density").map(String::as_str), Some("40%"));
        assert_eq!(parsed.get("panel_scale").map(String::as_str), Some("100%"));
        assert_eq!(
            parse("[picture]\ndraw_scale = 15%\ndraw_scale = 140%\n").get("draw_scale").map(String::as_str),
            Some("125%")
        );
    }
}
