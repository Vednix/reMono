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
    SETTINGS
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
        .collect()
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
    let raw = value.trim().strip_suffix('%')?.trim();
    let pct = raw.parse::<f64>().ok()?;
    if !pct.is_finite() {
        return None;
    }
    let mut percent_choices: Vec<(f64, &'static str)> = def
        .choices
        .iter()
        .filter_map(|c| {
            let p = c.text.trim().strip_suffix('%')?.trim().parse::<f64>().ok()?;
            Some((p, c.text))
        })
        .collect();
    if percent_choices.is_empty() {
        return None;
    }
    percent_choices.sort_by(|a, b| a.0.total_cmp(&b.0));
    percent_choices
        .iter()
        .rev()
        .find(|(p, _)| *p <= pct + 1e-6)
        .or_else(|| percent_choices.first())
        .map(|(_, text)| *text)
}

fn parse_value(def: &title::Setting, value: &str) -> Option<&'static str> {
    if value.eq_ignore_ascii_case(DEFAULT) {
        return Some(DEFAULT);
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
    let mut normalized: Values = Values::new();
    for (key, value) in changes {
        let def = defs
            .get(key.as_str())
            .with_context(|| format!("Unknown setting {key}"))?;
        ensure!(!def.at_launch(), "{key} is a launch setting");
        let resolved = if value == DEFAULT {
            DEFAULT
        } else if let Some(exact) = def.choices.iter().find(|choice| choice.text == value) {
            exact.text
        } else if let Some(floored) = floor_percent_choice(def, value) {
            floored
        } else {
            anyhow::bail!("Invalid value `{value}` for {}", def.label);
        };
        normalized.insert(key.clone(), resolved.to_owned());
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
        }
    }
    let mut written = HashSet::new();
    let mut out = Vec::with_capacity(lines.len() + changes.len());
    for (i, line) in lines.into_iter().enumerate() {
        let Some((key, value)) = entry(line) else {
            out.push(line.to_owned());
            continue;
        };
        let Some(def) = defs.get(key) else {
            out.push(line.to_owned());
            continue;
        };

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
        } else if def.at_launch()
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
        let additions: Vec<_> = SETTINGS
            .iter()
            .filter_map(|def| {
                let value = changes.get(def.key)?;
                (def.page == page && value != DEFAULT && !written.contains(def.key))
                    .then(|| format!("{} = {value}", def.key))
            })
            .collect();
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
    let defaults: Values = SETTINGS
        .iter()
        .filter(|def| !def.at_launch())
        .map(|def| (def.key.to_owned(), DEFAULT.to_owned()))
        .collect();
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
    fn floor_percent_choice_rounds_down_safely() {
        let draw = SETTINGS.iter().find(|d| d.key == "draw_scale").unwrap();
        assert_eq!(parse_value(draw, "72%"), Some("70%"));
        assert_eq!(parse_value(draw, "15%"), Some("20%"));
        assert_eq!(parse_value(draw, "140%"), Some("125%"));
        let traffic = SETTINGS.iter().find(|d| d.key == "traffic_density").unwrap();
        assert_eq!(parse_value(traffic, "62%"), Some("60%"));
        assert_eq!(parse_value(traffic, "95%"), Some("85%"));
        let panel = SETTINGS.iter().find(|d| d.key == "panel_scale").unwrap();
        assert_eq!(parse_value(panel, "90%"), Some("75%"));
        assert_eq!(parse_value(panel, "110%"), Some("100%"));
        let out = rewrite("", &Values::from([("draw_scale".into(), "72%".into())])).unwrap();
        assert!(out.contains("draw_scale = 70%"), "got: {out}");
    }

    #[test]
    fn views_ts_preset_tables_and_auto_hardware_keys_are_all_valid() {
        let views_src = include_str!("../../src/views.ts");
        let defs: HashMap<_, _> = SETTINGS.iter().map(|d| (d.key, d)).collect();
        for table_name in ["ENTRY_GPU_OPT_SETTINGS", "PS5_PRO_SETTINGS"] {
            let marker = format!("export const {table_name}");
            let start = views_src
                .find(&marker)
                .unwrap_or_else(|| panic!("missing {marker} in views.ts"));
            let open = views_src[start..].find('{').unwrap() + start + 1;
            let close = views_src[open..].find('}').unwrap() + open;
            let body = &views_src[open..close];
            let mut checked = 0usize;
            for line in body.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with("//") {
                    continue;
                }
                let Some((k, rest)) = line.split_once(':') else { continue };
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
                let def = defs
                    .get(key)
                    .unwrap_or_else(|| panic!("{table_name}: unknown setting key `{key}`"));
                assert!(
                    !def.at_launch(),
                    "{table_name}: `{key}` is a launch setting and cannot be written to settings.ini"
                );
                assert!(
                    val == DEFAULT || def.choices.iter().any(|c| c.text == val),
                    "{table_name}: `{key}` has invalid exact value `{val}` (valid: {:?})",
                    def.choices.iter().map(|c| c.text).collect::<Vec<_>>()
                );
                checked += 1;
            }
            assert!(checked >= 20, "{table_name}: expected >= 20 entries, found {checked}");
        }
    }
}
