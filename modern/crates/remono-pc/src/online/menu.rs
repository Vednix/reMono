//! Decoupled F10 Online tab stub (Phase 1).

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Quiet,
    Note(String),
    Type(Field),
}

pub fn page() -> Page {
    Page::Main
}

pub fn set_page(_p: Page) {}

pub fn parent(_p: Page) -> Option<Page> {
    None
}

pub fn section(_p: Page) -> &'static str {
    "online.section.main"
}

pub fn clipboard() -> Option<String> {
    None
}

pub fn rows(_settings: &Path) -> Vec<Row> {
    vec![Row::Info]
}

pub fn label(_settings: &Path, _row: Row) -> String {
    "Multiplayer (Mods)".to_owned()
}

pub fn switch(_settings: &Path, _row: Row) -> Option<bool> {
    None
}

pub fn value(_settings: &Path, _row: Row) -> String {
    "Gerenciado pelo Launcher".to_owned()
}

pub fn about(_row: Row) -> (String, Vec<String>) {
    (
        "No reMono Modern, o multiplayer e gerenciado por mods externos no Launcher (ex.: FasterMP).".to_owned(),
        Vec::new(),
    )
}

pub fn field(_settings: &Path, _field: Field) -> (String, usize, bool) {
    (String::new(), 64, false)
}

pub fn field_title(_field: Field) -> &'static str {
    "online.section.main"
}

pub fn commit(_settings: &Path, _field: Field, _text: &str) -> String {
    String::new()
}

pub fn run(_settings: &Path, _row: Row, _step: i32) -> Done {
    Done::Quiet
}
