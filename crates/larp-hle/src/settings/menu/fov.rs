//! First-person FOV live slider logic: previews changes live through the
//! camera value and persists to `settings.ini` on confirmation, Reset, or mouse release.

use super::{BACK, CONFIRM, DOWN, LEFT, RIGHT, State, UP, change, pick};
use crate::settings::ours;

pub(super) struct Slider {
    pub(super) row: usize,
    pub(super) option: usize,
    pub(super) dragging: bool,
}

impl Slider {
    pub(super) fn new(row: usize, option: usize) -> Self {
        Self {
            row,
            option,
            dragging: false,
        }
    }
}

pub(super) fn preview(s: &mut State, o: usize, index: usize) {
    let def = s.opts[o].def;
    s.menu.edit = Some(index);
    ours(def.target, pick(index).map(|i| def.choices[i].value));
}

pub(super) fn cancel(s: &mut State) {
    if let Some(slider) = &mut s.menu.slider
        && s.menu.edit.take().is_some()
    {
        slider.dragging = false;
        let opt = &s.opts[slider.option];
        ours(opt.def.target, opt.written());
    }
}

pub(super) fn adjust(s: &mut State, o: usize, index: usize, act: u32) {
    if act & BACK != 0 {
        cancel(s);
    } else if act & CONFIRM != 0 {
        s.menu.edit = None;
        if let Some(slider) = &mut s.menu.slider {
            slider.dragging = false;
        }
        change(s, o, pick(index));
    } else if act & DOWN != 0 {
        preview(s, o, 0);
    } else if act & LEFT != 0 {
        preview(s, o, index.saturating_sub(1));
    } else if act & (RIGHT | UP) != 0 {
        preview(s, o, (index + 1).min(s.opts[o].def.choices.len()));
    }
}

/// Applies a normalized `[0.0, 1.0]` mouse drag position along the FOV slider track.
/// Previews live while `down` is true; commits & saves on release (`down == false`).
pub(super) fn drag_fraction(s: &mut State, fraction: f32, down: bool) -> bool {
    let Some(slider) = &mut s.menu.slider else {
        return false;
    };
    let o = slider.option;
    let row = slider.row;
    let last = s.opts[o].def.choices.len();
    let index = (fraction.clamp(0.0, 1.0) * last as f32).round() as usize;
    let changed = s.menu.edit != Some(index) || !slider.dragging;
    slider.dragging = down;
    s.menu.cursor[s.menu.page] = row;
    s.menu.note = None;
    if changed {
        preview(s, o, index);
    }
    if !down {
        adjust(s, o, index, CONFIRM);
    }
    changed || !down
}

/// Immediately resets First-person FOV back to Game default (`None`) and saves.
pub(super) fn reset_now(s: &mut State) -> bool {
    let Some(slider) = &mut s.menu.slider else {
        return false;
    };
    let o = slider.option;
    let row = slider.row;
    slider.dragging = false;
    s.menu.cursor[s.menu.page] = row;
    s.menu.note = None;
    preview(s, o, 0);
    adjust(s, o, 0, CONFIRM);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::menu::{Menu, act_on, close, page_of_key, show};
    use crate::settings::{Opt, file, first_person_fov, parse};
    use larp_game::settings::{SETTINGS, Target};

    #[test]
    fn fov_previews_cancel_save_and_reset_without_changing_camera_mode() {
        let def = SETTINGS
            .iter()
            .find(|d| d.target == Target::FirstPersonFov)
            .unwrap();
        let path = std::env::temp_dir().join(format!("larp-fov-menu-{}.ini", std::process::id()));
        let text = "[picture]\nfirst_person = off\n; preserve this\nfirst_person_fov = 91\n";
        let saved = parse(def, "91").unwrap();
        let mut s = State {
            path: path.clone(),
            file: file::File::parse(text),
            opts: vec![Opt {
                def,
                wanted: saved,
                running: saved,
                queued: None,
                title: None,
                env: None,
            }],
            menu: Menu {
                open: true,
                advanced_mode: true,
                page: page_of_key("first_person_fov"),
                ..Menu::default()
            },
            manager: None,
            live: false,
            applied: false,
        };
        ours(def.target, s.opts[0].written());
        assert_eq!(first_person_fov(), Some(91.0));
        show(&mut s);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::write(&path, text).unwrap();
            let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
            act_on(&mut s, CONFIRM);
            act_on(&mut s, RIGHT);
            assert_eq!(first_person_fov(), Some(92.0));
            act_on(&mut s, CONFIRM);
            assert!(s.menu.note.as_deref().unwrap().contains("settings.ini"));
            assert_eq!(s.opts[0].wanted, saved);
            assert_eq!(s.opts[0].running, saved);
            assert_eq!(first_person_fov(), Some(91.0));
            assert_eq!(s.file.text(), text);
            drop(lock);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            act_on(&mut s, CONFIRM);
            act_on(&mut s, RIGHT);
            act_on(&mut s, CONFIRM);
            assert_eq!(first_person_fov(), Some(92.0));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text.replace("91", "92"));
            act_on(&mut s, CONFIRM);
            act_on(&mut s, LEFT);
            act_on(&mut s, CONFIRM);
            assert_eq!(first_person_fov(), Some(91.0));
        }
        act_on(&mut s, CONFIRM);
        act_on(&mut s, RIGHT);
        assert_eq!(first_person_fov(), Some(92.0));
        assert_eq!(s.file.text(), text);
        act_on(&mut s, BACK);
        assert_eq!(first_person_fov(), Some(91.0));
        act_on(&mut s, CONFIRM);
        act_on(&mut s, DOWN);
        assert_eq!(first_person_fov(), None);
        close(&mut s);
        assert_eq!(first_person_fov(), Some(91.0));
        assert!(!drag_fraction(&mut s, 0.5, true));
        assert_eq!(s.file.text(), text);

        s.menu.open = true;
        show(&mut s);
        assert!(drag_fraction(&mut s, 0.0, true));
        assert_eq!(first_person_fov(), None);
        for (i, choice) in def.choices.iter().enumerate() {
            let fraction = (i + 1) as f32 / def.choices.len() as f32;
            assert!(drag_fraction(&mut s, fraction, true));
            assert_eq!(first_person_fov(), Some(choice.value as f32));
        }
        assert_eq!(s.file.text(), text);
        assert!(drag_fraction(&mut s, 1.0, false));
        assert_eq!(first_person_fov(), Some(120.0));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text.replace("91", "120")
        );

        act_on(&mut s, CONFIRM);
        act_on(&mut s, RIGHT);
        assert_eq!(first_person_fov(), Some(120.0));
        act_on(&mut s, DOWN);
        act_on(&mut s, CONFIRM);
        assert_eq!(first_person_fov(), None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text.replace("91", "default")
        );
        act_on(&mut s, CONFIRM);
        act_on(&mut s, RIGHT);
        act_on(&mut s, CONFIRM);
        assert_eq!(first_person_fov(), Some(70.0));
        assert!(reset_now(&mut s));
        assert_eq!(first_person_fov(), None);
        assert_eq!(s.opts[0].running, None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text.replace("91", "default")
        );
        close(&mut s);
        std::fs::remove_file(path).unwrap();
    }
}
