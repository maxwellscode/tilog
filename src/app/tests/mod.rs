//! Tests of the whole application: keys, mouse and commands on real files, by topic.
//! The helpers here make the logs they read.

use super::*;
use crate::app::ask::Replace;
use crate::timestamp;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

mod commands;
mod copy;
mod finding;
mod markers;
mod screen;
mod sessions;
mod sources;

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
    source.tile_mut(0).unwrap().push_for_test(lines);
    app.sources.push(source);
}
