//! Tests of a tile on real files and fake streams, by topic. The helpers here make the files
//! and feed the streams.

use super::title::{MAX_WHY, shorten};
use super::*;
use crate::highlight::Highlight;
use crate::timestamp;
use crate::when::When;
use std::time::{Duration, Instant};

mod finding;
mod scrolling;
mod streams;

fn wait_for_lines(tile: &mut Tile, count: u64) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while tile.total_lines() < count {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {count} lines"
        );
        tile.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn numbered_file(tag: &str, lines: u32) -> (String, Vec<u64>) {
    let path = std::env::temp_dir().join(format!("tilog-tile-{tag}-{}.log", std::process::id()));
    let mut content = String::new();
    let mut offsets = Vec::new();
    for i in 0..lines {
        offsets.push(content.len() as u64);
        content.push_str(&format!("line {i:05}\n"));
    }
    std::fs::write(&path, content).unwrap();
    (path.to_str().unwrap().to_string(), offsets)
}

fn timed_file(tag: &str, lines: i64) -> String {
    let path = std::env::temp_dir().join(format!("tilog-tile-{tag}-{}.log", std::process::id()));
    let content: String = (0..lines)
        .map(|i| {
            let (m, s) = (i / 60, i % 60);
            format!("2026-10-03 08:{m:02}:{s:02} INFO line {i}\n")
        })
        .collect();
    std::fs::write(&path, content).unwrap();
    path.to_str().unwrap().to_string()
}

/// A main tile fed by a channel of the test's own.
fn tile_fed_by(
    rx: std::sync::mpsc::Receiver<crate::tail::TailMsg>,
    status: Option<Status>,
) -> Tile {
    Tile::new(Content::Source(SourceContent {
        path: None,
        live_capacity: 100,
        lines: crate::buffer::RingBuffer::new(100),
        rx,
        status,
        _guard: None,
        window: None,
        asking: None,
    }))
}
