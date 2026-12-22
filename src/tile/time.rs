//! `:goto <time>` and `:goto -5m`: jumping to a moment in the log.

use std::fs;

use anyhow::{Context, Result, bail};

use crate::history::{self, TimeFound};
use crate::lines::Lines;
use crate::timestamp;
use crate::when::When;

use super::{Content, TileMut, TileRef};

/// Rows read per step while scanning, and the most rows a scan looks at.
const SCAN_CHUNK: usize = 512;
const SCAN_LIMIT: u64 = 1_000_000;

/// How many of the newest rows are looked at to find out what day the log is on.
const NEWEST_ROWS: usize = 500;

/// How many rows above the screen are looked at for the time of the line before it.
const BEFORE_ROWS: u64 = 200;

/// How many rows are looked at to find one with a time: a long stack trace has none.
const PROBE_LIMIT: u64 = 256;

/// Where `jump_to_time` landed.
#[derive(Debug, PartialEq)]
pub struct Landed {
    /// The time of the line that is shown.
    pub time: i64,
    /// The moment asked for is after every line: this is the last one with a time.
    pub past_end: bool,
}

/// The row of a moment, as `rows_at` found it.
pub(super) struct FoundMoment {
    target: i64,
    row: u64,
    /// Where that line starts in the file: another line at this row has another.
    offset: u64,
}

/// Reads the time of a row (`Log::time_of`).
type TimeOf<'a> = dyn Fn(&str) -> Option<i64> + 'a;

/// The first row from `from` on, and before `to`, that has a time. Mostly it is `from` itself,
/// so the rows are read one, two, four ... at a time.
fn first_timed(lines: &dyn Lines, from: u64, to: u64, time_of: &TimeOf) -> Option<(u64, i64)> {
    let (mut seq, mut count) = (from, 1);
    while seq < to.min(from + PROBE_LIMIT) {
        let rows = lines.range(seq, count.min((to - seq) as usize));
        let mut timed = (seq..)
            .zip(&rows)
            .filter_map(|(row, text)| Some((row, time_of(text)?)));
        if let Some(found) = timed.next() {
            return Some(found);
        }
        seq += count as u64;
        count *= 2;
    }
    None
}

/// The time of the newest row that has one, among the last `most`.
pub(super) fn newest_time(lines: &dyn Lines, most: u64, time_of: &TimeOf) -> Option<i64> {
    let (first, mut end, mut count) = (lines.first_seq(), lines.end_seq(), 1);
    let limit = end.saturating_sub(most).max(first);
    while end > limit {
        let from = end.saturating_sub(count).max(limit);
        let rows = lines.range(from, (end - from) as usize);
        let time = rows.iter().rev().find_map(|row| time_of(row));
        if time.is_some() {
            return time;
        }
        end = from;
        count *= 2;
    }
    None
}

/// The first row at or after `target`, if there is a row before it.
fn bisect(lines: &dyn Lines, target: i64, time_of: &TimeOf) -> Option<u64> {
    let end = lines.end_seq();
    // `low` is a row before the moment; from `high` on, none is.
    let (mut low, time) = first_timed(lines, lines.first_seq(), end, time_of)?;
    if time >= target {
        return None;
    }
    let mut high = end;
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        match first_timed(lines, middle, high, time_of) {
            Some((row, time)) if time < target => low = row,
            _ => high = middle,
        }
    }
    first_timed(lines, low + 1, end, time_of)
        .filter(|(_, time)| *time >= target)
        .map(|(row, _)| row)
}

impl TileRef<'_> {
    /// The time of the nearest line before row `seq` that has one, looking a little way up
    /// (`None` above the first line, or if none of those rows has a time).
    pub fn time_before(self, seq: u64, now: i64) -> Option<i64> {
        let lines = self.bounded();
        let from = seq.saturating_sub(BEFORE_ROWS).max(lines.first_seq());
        if from >= seq {
            return None;
        }
        lines
            .range(from, (seq - from) as usize)
            .iter()
            .rev()
            .find_map(|row| self.log.time_of(row, now))
    }

    /// For each moment the first row at or after it, among the rows the tile holds. A moment
    /// before all of them (it may be further back) or after them (it is yet to come) has none.
    ///
    /// The rows are taken as sorted by time, as logs are, and bisected. This is asked each time
    /// the tile is drawn, and a filter reads its rows from disk, so what was found is kept, and
    /// looked for again only when its row is no longer the same line.
    pub fn rows_at(self, moments: impl Iterator<Item = When>, now: i64) -> Vec<u64> {
        let lines = self.bounded();
        let (first, end) = (lines.first_seq(), lines.end_seq());
        let time_of = |row: &str| self.log.time_of(row, now);
        let Some(newest) = newest_time(&lines, PROBE_LIMIT, &time_of) else {
            return Vec::new();
        };
        let mut kept = self.moments.borrow_mut();
        kept.retain(|found| self.content.offset_of(self.log, found.row) == Some(found.offset));
        let rows = moments.filter_map(|when| {
            let target = when.resolve(newest);
            if target > newest {
                return None;
            }
            if let Some(found) = kept.iter().find(|found| found.target == target) {
                return Some(found.row);
            }
            let row = bisect(&lines, target, &time_of)?;
            if let Some(offset) = self.content.offset_of(self.log, row) {
                kept.push(FoundMoment {
                    target,
                    row,
                    offset,
                });
            }
            Some(row)
        });
        rows.filter(|row| (first..end).contains(row)).collect()
    }

    /// Where `:goto -5m` counts from: the time of the marked line (where a jump, `]` or `n`
    /// landed) if it is on screen, else of the first line shown that has one.
    pub fn shown_time(self) -> Option<i64> {
        let now = timestamp::now_ms();
        let time_of = |row: &String| self.log.time_of(row, now);
        let height = self.height();
        // The lines on screen when the tile was last laid out (with wrapped lines, fewer than its
        // rows); before it ever was, the lines the view starts with.
        let top = self
            .first_shown_seq()
            .unwrap_or_else(|| self.top_seq(height));
        let rows = self.bounded().range(top, height);
        let marked = self
            .marked_rows()
            .and_then(|marked| marked.start.checked_sub(top))
            .and_then(|index| rows.get(usize::try_from(index).ok()?))
            .and_then(time_of);
        marked.or_else(|| rows.iter().find_map(time_of))
    }
}

impl TileMut<'_> {
    /// Shows the first line at or after `when`, marked, with context above it. The tile does not
    /// need a line at exactly that time. A file is searched on disk (so lines that are not
    /// loaded are found too); anything else is searched in the rows it holds.
    pub fn jump_to_time(&mut self, when: &When) -> Result<Landed> {
        let now = timestamp::now_ms();
        let height = self.height();
        if let (Content::Main { .. }, Some(path)) = (&self.content, self.log.path()) {
            let path = path.to_string();
            return self.jump_to_time_in_file(&path, when, now, height);
        }
        self.jump_to_time_in_rows(when, now, height)
    }

    fn jump_to_time_in_file(
        &mut self,
        path: &str,
        when: &When,
        now: i64,
        height: usize,
    ) -> Result<Landed> {
        let cannot_read = || format!("cannot read {path}");
        let floor = self.log.lines().floor();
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
        let lines = self.by_ref().lines();
        let (first, end) = (lines.first_seq(), lines.end_seq());
        let time_of = |row: &str| self.log.time_of(row, now);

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
