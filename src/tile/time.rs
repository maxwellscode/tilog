//! `:goto <time>` and `:goto -5m`: jumping to a moment in the log.

use std::{fs, io};

use anyhow::{Context, Result, bail};

use crate::history::{self, TimeFound};
use crate::lines::Lines;
use crate::timestamp;
use crate::when::When;

use super::{Content, Reach, TileMut, TileRef};

/// Rows read per step while scanning.
const SCAN_CHUNK: usize = 1024;

/// How many of the newest rows are looked at for one with a time, which tells what day the log
/// is on. Mostly it is the last one, but a thread dump has thousands of lines without.
pub(super) const NEWEST_ROWS: u64 = 50_000;

/// Lines of a file read per step, going back from its end.
const STEP_BACK: usize = 500;

/// Where `jump_to_time` landed.
#[derive(Debug, PartialEq)]
pub struct Landed {
    /// The time of the line that is shown.
    pub time: i64,
    /// The moment asked for is after every line: this is the last one with a time.
    pub past_end: bool,
}

/// What `rows_at` found out, kept from one drawing to the next. Lines are named by where they
/// start in the file as well as by their row: another line at the same row starts elsewhere.
#[derive(Default)]
pub(super) struct Moments {
    places: Vec<(i64, Place)>,
    /// The rows before this one (and where it starts) have no time, as far as was looked: a log
    /// without times is not searched for one again and again.
    untimed: Option<(u64, u64)>,
}

/// Where a moment is among the rows of a tile.
#[derive(Clone, Copy)]
enum Place {
    /// At this row, which starts there.
    Row(u64, u64),
    /// Before the first row, which starts there. It stays so while rows are only dropped there.
    Before(u64),
}

/// Reads the time of a row (`Log::time_of`).
type TimeOf<'a> = dyn Fn(&str) -> Option<i64> + 'a;

/// The first row from `from` on, and before `to`, that has a time. Mostly it is `from` itself,
/// so the rows are read one, two, four ... at a time.
fn first_timed(lines: &dyn Lines, from: u64, to: u64, time_of: &TimeOf) -> Option<(u64, i64)> {
    let (mut seq, mut count) = (from, 1);
    while seq < to {
        let rows = lines.range(seq, count.min((to - seq) as usize));
        let mut timed = (seq..)
            .zip(&rows)
            .filter_map(|(row, text)| Some((row, time_of(text)?)));
        if let Some(found) = timed.next() {
            return Some(found);
        }
        seq += count as u64;
        count = (count * 2).min(SCAN_CHUNK);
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
        count = (count * 2).min(SCAN_CHUNK as u64);
    }
    None
}

/// The time of the newest line of a file that has one, among its last `NEWEST_ROWS`.
pub(super) fn newest_in_file(
    path: &str,
    floor: u64,
    time_of: impl Fn(&str) -> Option<i64>,
) -> io::Result<Option<i64>> {
    let mut end = fs::metadata(path)?.len();
    for _ in 0..NEWEST_ROWS / STEP_BACK as u64 {
        let rows = history::read_before(path, end, floor, STEP_BACK)?;
        let time = rows.iter().rev().find_map(|(_, line)| time_of(line));
        match rows.first() {
            Some((start, _)) if time.is_none() => end = *start,
            _ => return Ok(time),
        }
    }
    Ok(None)
}

/// The first row at or after `target`. Row `low` is before it.
fn bisect(lines: &dyn Lines, mut low: u64, target: i64, time_of: &TimeOf) -> Option<u64> {
    let end = lines.end_seq();
    // From `high` on, no row is before the moment.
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
    /// For each moment the first row at or after it, among the rows the tile holds. A moment
    /// before all of them (it may be further back) or after them (it is yet to come) has none.
    ///
    /// The rows are taken as sorted by time, as logs are, and bisected. This is asked each time
    /// the tile is drawn, and a filter reads its rows from disk, so what was found is kept: as
    /// long as it holds, which is known without reading a line, nothing is looked for.
    pub fn rows_at(self, moments: impl Iterator<Item = When>, now: i64) -> Vec<Option<u64>> {
        let lines = self.bounded();
        let (first, end) = (lines.first_seq(), lines.end_seq());
        let time_of = |row: &str| self.log.time_of(row, now);
        let offset_of = |row| self.content.offset_of(self.log, row);
        let mut kept = self.moments.borrow_mut();
        let Moments { places, untimed } = &mut *kept;
        // Only read when a moment needs it: one without a date, or one that has no place yet.
        let mut newest = None;
        let mut newest = || {
            *newest.get_or_insert_with(|| {
                let searched =
                    untimed.filter(|(row, at)| *row < end && offset_of(*row) == Some(*at));
                let from = searched.map_or(first, |(row, _)| row);
                let time = newest_time(&lines, NEWEST_ROWS.min(end - from), &time_of);
                // The last row is looked at again: it may be a line that is still being written.
                *untimed = match (time, end.checked_sub(1)) {
                    (None, Some(last)) => offset_of(last).map(|at| (last, at)),
                    _ => None,
                };
                time
            })
        };

        let mut still = Vec::new();
        let rows = moments
            .map(|when| {
                let target = match when.moment() {
                    Some(moment) => moment,
                    None => when.resolve(newest()?),
                };
                let known = places.iter().find(|(moment, _)| *moment == target);
                let holds = known.filter(|(_, place)| match *place {
                    Place::Row(row, at) => offset_of(row) == Some(at),
                    Place::Before(at) => offset_of(first).is_some_and(|first| first >= at),
                });
                let place = match holds {
                    Some((_, place)) => *place,
                    // Yet to come: looked for again with every line.
                    None if target > newest()? => return None,
                    None => {
                        let (row, time) = first_timed(&lines, first, end, &time_of)?;
                        if time >= target {
                            Place::Before(offset_of(first)?)
                        } else {
                            let row = bisect(&lines, row, target, &time_of)?;
                            Place::Row(row, offset_of(row)?)
                        }
                    }
                };
                still.push((target, place));
                match place {
                    Place::Row(row, _) => (first..end).contains(&row).then_some(row),
                    Place::Before(_) => None,
                }
            })
            .collect();
        *places = still;
        rows
    }

    /// The time of the newest line of the log, whatever the tile shows of it.
    pub fn newest_in_log(self) -> Option<i64> {
        let now = timestamp::now_ms();
        newest_time(self.log.lines(), NEWEST_ROWS, &|row| {
            self.log.time_of(row, now)
        })
    }

    /// Can `:goto` land on the moment? It has a line among the rows of the tile, or in the part
    /// of the file that is not loaded, with an earlier one before it.
    pub fn has_moment(self, when: When) -> bool {
        let now = timestamp::now_ms();
        if self.rows_at(std::iter::once(when), now) != [None] {
            return true;
        }
        let (Content::Main { .. }, Some(path)) = (&self.content, self.log.path()) else {
            return false;
        };
        let Some(newest) = self.newest_in_log() else {
            return false;
        };
        let target = when.resolve(newest);
        let time_of = |row: &str| self.log.time_of(row, now);
        let mut first = None;
        let all = self.log.lines().floor()..u64::MAX;
        let read = history::each_line(path, all, |_, row| {
            first = time_of(row);
            first.is_none()
        });
        read.is_ok() && first.is_some_and(|first| first < target) && target <= newest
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
        let newest = newest_in_file(path, floor, |line| timestamp::parse(line, now))
            .with_context(cannot_read)?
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
        let newest =
            newest_time(lines, NEWEST_ROWS, &time_of).context(match self.by_ref().reach() {
                Reach::Filter if first == end => {
                    "nothing in this filter to go to: Tab to the log first"
                }
                _ => "no timestamps in this tile",
            })?;
        let target = when.resolve(newest);

        let (mut seq, mut last) = (first, None);
        while seq < end {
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
