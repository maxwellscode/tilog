//! `:write`: saving what a tile holds to a file.

use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use super::content::SourceContent;
use super::{Content, Tile};
use crate::lines::Lines;
use crate::timestamp;
use crate::when::When;

/// Rows fetched per step, so a filter over a huge file is read in pieces.
const WRITE_CHUNK: usize = 4096;

impl Tile {
    /// Writes every line of the tile to `path`, one per line, as they are in the log (for a
    /// filter, every match, read from disk; for the main tile, the lines that are loaded).
    /// `replace` allows overwriting an existing file; otherwise it must not exist. With
    /// `between`, only the entries from that moment on, up to the second one if given (a marker's
    /// phase); a line without a time goes with the entry above it. Returns the number of lines
    /// written.
    pub fn write_to(
        &self,
        path: &Path,
        replace: bool,
        between: Option<(When, Option<When>)>,
    ) -> io::Result<u64> {
        let mut options = OpenOptions::new();
        options.write(true);
        if replace {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }
        let mut out = BufWriter::new(options.open(path)?);

        let lines = self.content.lines();
        let now = timestamp::now_ms();
        // The moments, read like `:goto` reads them: a time without a date on the day of the
        // newest line.
        let range = between.map(|(from, to)| {
            let newest = newest_time(lines, now).unwrap_or(now);
            (from.resolve(newest), to.map(|to| to.resolve(newest)))
        });
        let (mut seq, end) = (lines.first_seq(), lines.end_seq());
        let mut written = 0;
        // Whether the entry of the line at hand is in the range; before the first time, it
        // isn't known, and with a range those lines are left out.
        let mut inside = range.is_none();
        while seq < end {
            let rows = lines.range(seq, WRITE_CHUNK);
            if rows.is_empty() {
                break;
            }
            for row in &rows {
                if let Some((start, stop)) = range
                    && let Some(time) = timestamp::parse(row, now)
                {
                    inside = time >= start && stop.is_none_or(|stop| time < stop);
                }
                if inside {
                    out.write_all(row.as_bytes())?;
                    out.write_all(b"\n")?;
                    written += 1;
                }
            }
            seq += rows.len() as u64;
        }
        out.flush()?;
        Ok(written)
    }

    /// Does the tile hold the whole log, so that `write_to` saves all of it? A file's main tile
    /// holds only the end of it unless the whole file is small; a command's output is only
    /// what is in memory too, but there is nothing more to get.
    pub fn holds_whole_log(&self) -> bool {
        match &self.content {
            Content::Source(SourceContent { lines, window, .. }) => {
                window.is_none() && !lines.has_older()
            }
            _ => true,
        }
    }
}

/// The time of the newest line that has one, looking back one chunk.
fn newest_time(lines: &dyn Lines, now: i64) -> Option<i64> {
    let end = lines.end_seq();
    let from = end
        .saturating_sub(WRITE_CHUNK as u64)
        .max(lines.first_seq());
    lines
        .range(from, (end - from) as usize)
        .iter()
        .rev()
        .find_map(|row| timestamp::parse(row, now))
}
