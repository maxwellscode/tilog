//! Tests of a tile on real files and fake streams, by topic. The helpers here make the files
//! and feed the streams.

use super::*;
use crate::highlight::Highlight;
use crate::timestamp;
use crate::when::When;
use std::time::{Duration, Instant};

mod finding;
mod scrolling;
mod streams;

/// A log with one tile over it, as a source has them.
struct Alone {
    log: Log,
    tile: Tile,
}

impl Alone {
    fn over(log: Log) -> Self {
        let tile = Tile::main();
        Self { log, tile }
    }

    fn file(path: &str, capacity: usize) -> Result<Self> {
        Ok(Self::over(Log::file(path, capacity)?))
    }

    fn filtered(path: &str, filter: Filter, rule: GroupRule) -> Result<Self> {
        let tile = Tile::filtered(path, filter, rule)?;
        let log = Log::file(path, 100)?;
        Ok(Self { log, tile })
    }

    fn stream_filtered(filter: Filter, rule: GroupRule, held: &[&str]) -> Self {
        let log = Log::holding(held);
        let tile = Tile::stream_filtered(filter, rule, &log);
        Self { log, tile }
    }

    fn on(&self) -> TileRef<'_> {
        TileRef::new(&self.tile, &self.log)
    }

    fn on_mut(&mut self) -> TileMut<'_> {
        TileMut::new(&mut self.tile, &mut self.log)
    }

    /// Lays the tile out as for a screen on which it is `height` rows tall.
    fn lay_out(&mut self, height: usize) {
        self.on_mut().lay_out(Look {
            height,
            width: 80,
            short: false,
            wrap: false,
        });
    }

    /// Like `Source::pump`.
    fn pump(&mut self) -> bool {
        self.tile.hold_still(&self.log);
        let keep_older = !self.tile.is_following();
        let busy = self.log.pump(keep_older, |line| self.tile.feed(line));
        self.tile.pump() || busy
    }
}

impl Deref for Alone {
    type Target = Tile;
    fn deref(&self) -> &Tile {
        &self.tile
    }
}

fn wait_for_lines(tile: &mut Alone, count: u64) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while tile.log.lines().received() < count {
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
