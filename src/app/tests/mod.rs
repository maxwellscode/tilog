//! Tests of the whole application: keys, mouse and commands on real files, by topic.
//! The helpers here make the logs they read and press keys and the mouse as a person would,
//! on a screen of `SCREEN` (a test on another screen size has its own).

use super::*;
use crate::app::ask::Replace;
use crate::timestamp;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

mod agreeing;
mod commands;
mod copy;
mod finding;
mod markers;
mod screen;
mod sessions;
mod sources;
mod whole_file;

/// The screen the helpers below press keys and click on.
const SCREEN: Rect = Rect::new(0, 0, 120, 30);

/// The key `code`, with `modifiers`.
fn key_with(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    let areas = app.areas(SCREEN);
    app.on_key(KeyEvent::new(code, modifiers), &areas);
}

/// The key `code`.
fn key(app: &mut App, code: KeyCode) {
    key_with(app, code, KeyModifiers::NONE);
}

/// The character key `ch`.
fn press(app: &mut App, ch: char) {
    key(app, KeyCode::Char(ch));
}

/// Each character of `text`, as typed.
fn type_text(app: &mut App, text: &str) {
    for ch in text.chars() {
        press(app, ch);
    }
}

/// The mouse event `kind` at `column`, `row`. Whether the screen is drawn again.
fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) -> bool {
    let areas = app.areas(SCREEN);
    let event = MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.on_mouse(event, &areas)
}

/// `count` small log files in a fresh temp directory.
fn logs(tag: &str, count: usize) -> (std::path::PathBuf, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("tilog-app-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = (0..count)
        .map(|i| {
            let path = dir.join(format!("log{i}.log"));
            std::fs::write(&path, format!("2026-10-03 08:00:0{i} line from {i}\n")).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();
    (dir, paths)
}

/// Draws the screen, so that the tiles know their sizes.
fn lay_out(app: &mut App) {
    let backend = ratatui::backend::TestBackend::new(SCREEN.width, SCREEN.height);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
}

fn error_text(app: &App) -> String {
    match &app.notice {
        Some(notice) if notice.is_error => notice.text.clone(),
        _ => String::new(),
    }
}

fn info_text(app: &App) -> String {
    match &app.notice {
        Some(notice) if !notice.is_error => notice.text.clone(),
        _ => String::new(),
    }
}

/// A source that is a command whose output is `lines`, with its main tile filled.
fn stream_source(app: &mut App, lines: &[String]) {
    let mut source = Source::fake_stdin();
    source.log_mut().push_for_test(lines);
    app.sources.push(source);
}
