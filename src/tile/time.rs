//! `:goto <time>` and `:goto -5m`: jumping to a moment in the log.

use std::fs;

use anyhow::{Context, Result, bail};

use crate::history::{self, TimeFound};
use crate::lines::Lines;
use crate::timestamp;
use crate::when::When;

use super::content::SourceContent;
use super::frozen::Bounded;
use super::{Content, Tile};

/// Rows read per step while scanning, and the most rows a scan looks at.
const SCAN_CHUNK: usize = 512;
const SCAN_LIMIT: u64 = 1_000_000;

/// How many of the newest rows are looked at to find out what day the log is on.
const NEWEST_ROWS: usize = 500;

/// How many rows above the screen are looked at for the time of the line before it.
const BEFORE_ROWS: u64 = 200;

/// Where `jump_to_time` landed.
#[derive(Debug, PartialEq)]
pub struct Landed {
    /// The time of the line that is shown.
    pub time: i64,
    /// The moment asked for is after every line: this is the last one with a time.
    pub past_end: bool,
}

impl Tile {
    /// The time of the nearest line before row `seq` that has one, looking a little way up
    /// (`None` above the first line, or if none of those rows has a time).
    pub fn time_before(&self, seq: u64, now: i64) -> Option<i64> {
        let lines = Bounded::of(&self.content, self.frozen_end);
        let from = seq.saturating_sub(BEFORE_ROWS).max(lines.first_seq());
        if from >= seq {
            return None;
        }
        lines
            .range(from, (seq - from) as usize)
            .iter()
            .rev()
            .find_map(|row| timestamp::parse(row, now))
    }

    /// Shows the first line at or after `when`, marked, with context above it. The tile does not
    /// need a line at exactly that time. A file is searched on disk (so lines that are not
    /// loaded are found too); anything else is searched in the rows it holds.
    pub fn jump_to_time(&mut self, when: &When) -> Result<Landed> {
        let now = timestamp::now_ms();
        let height = self.shown_height.get();
        if let Content::Source(SourceContent {
            path: Some(path),
            lines,
            ..
        }) = &self.content
        {
            let (path, floor) = (path.clone(), lines.floor());
            return self.jump_to_time_in_file(&path, floor, when, now, height);
        }
        self.jump_to_time_in_rows(when, now, height)
    }

    /// Where `:goto -5m` counts from: the time of the marked line (where a jump, `]` or `n`
    /// landed) if it is on screen, else of the first line shown that has one.
    pub fn shown_time(&self) -> Option<i64> {
        let now = timestamp::now_ms();
        let skip = self.label_cols();
        let time_of =
            |row: &String| timestamp::parse(&row.chars().skip(skip).collect::<String>(), now);
        let height = self.shown_height.get();
        // The lines on screen when the tile was last drawn (with wrapped lines, fewer than its
        // rows); before it ever was, the lines the view starts with.
        let top = self
            .first_drawn_seq()
            .unwrap_or_else(|| self.top_seq(height));
        let rows = Bounded::of(&self.content, self.frozen_end).range(top, height);
        let marked = self
            .marked_rows()
            .and_then(|marked| marked.start.checked_sub(top))
            .and_then(|index| rows.get(usize::try_from(index).ok()?))
            .and_then(time_of);
        marked.or_else(|| rows.iter().find_map(time_of))
    }

    fn jump_to_time_in_file(
        &mut self,
        path: &str,
        floor: u64,
        when: &When,
        now: i64,
        height: usize,
    ) -> Result<Landed> {
        let cannot_read = || format!("cannot read {path}");
        let len = fs::metadata(path).with_context(cannot_read)?.len();
        let tail = history::read_before(path, len, floor, NEWEST_ROWS).with_context(cannot_read)?;
        let newest = tail
            .iter()
            .rev()
            .find_map(|(_, text)| timestamp::parse(text, now))
            .context("no timestamps in this log")?;
        let target = when.resolve(newest);

        let found = history::find_time(path, floor, target, |line| timestamp::parse(line, now))
            .with_context(cannot_read)?;
        let (offset, time, past_end) = match found {
            TimeFound::At { offset, time } => (offset, time, false),
            TimeFound::AfterEnd { offset, time } => (offset, time, true),
            TimeFound::None => bail!("no timestamps in this log"),
        };
        if !self.show_offset(offset, 1, height) {
            bail!("cannot show that line");
        }
        Ok(Landed { time, past_end })
    }

    fn jump_to_time_in_rows(&mut self, when: &When, now: i64, height: usize) -> Result<Landed> {
        let skip = self.label_cols();
        let lines = self.content.lines();
        let (first, end) = (lines.first_seq(), lines.end_seq());
        let time_of =
            |row: &str| timestamp::parse(&row.chars().skip(skip).collect::<String>(), now);

        // The newest time tells which day a bare `08:16` means.
        let newest_from = end.saturating_sub(NEWEST_ROWS as u64).max(first);
        let newest = lines
            .range(newest_from, NEWEST_ROWS)
            .iter()
            .rev()
            .find_map(|row| time_of(row))
            .context("no timestamps in this tile")?;
        let target = when.resolve(newest);

        let (mut seq, mut last) = (first, None);
        while seq < end && seq - first < SCAN_LIMIT {
            let rows = lines.range(seq, SCAN_CHUNK);
            for (i, row) in rows.iter().enumerate() {
                let Some(time) = time_of(row) else { continue };
                if time >= target {
                    return Ok(self.land_on(seq + i as u64, time, false, height));
                }
                last = Some((seq + i as u64, time));
            }
            seq += rows.len().max(1) as u64;
        }
        let (row, time) = last.context("no timestamps in this tile")?;
        Ok(self.land_on(row, time, true, height))
    }

    fn land_on(&mut self, row: u64, time: i64, past_end: bool, height: usize) -> Landed {
        self.show_row(row, height);
        Landed { time, past_end }
    }
}
