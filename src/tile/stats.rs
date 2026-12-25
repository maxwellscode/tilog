//! `:stats`: how much log a tile's lines make, all of them or those of the last minutes.
//!
//! Answers "how much storage do these extra log lines cost?" without counting by hand: the
//! bytes of the lines as they are in the log file, and the time their timestamps span. The
//! time comes from the lines, not from when they arrived, so it works just as well on a file
//! read the next week as on a live stream.

use crate::lines::Lines;
use crate::severity::{self, Level};
use crate::timestamp;
use crate::when::When;

use super::TileRef;

/// Rows fetched per step, so a filter over a huge file is read in pieces.
pub(super) const CHUNK: usize = 4096;

/// Which lines `:stats` counts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Window {
    All,
    /// Those of the last that many milliseconds before the newest time in the tile.
    Last(i64),
    /// Those from a moment on (`:stats #deploy`), up to another if given, not including it
    /// (`:stats #deploy..#verify`). A time without a date is the most recent one before the
    /// tile's newest line, as for `:goto`.
    Between(When, Option<When>),
}

impl Window {
    /// Where it starts and stops, given the newest time in the log: `None` for no limit.
    pub fn bounds(self, newest: i64) -> (Option<i64>, Option<i64>) {
        match self {
            Self::All => (None, None),
            Self::Last(ms) => (Some(newest - ms), None),
            Self::Between(from, to) => {
                (Some(from.resolve(newest)), to.map(|to| to.resolve(newest)))
            }
        }
    }

    /// The window for a log whose clock needs `offset_ms` added: see `When::in_clock_of`.
    pub fn in_clock_of(self, offset_ms: i64) -> Self {
        match self {
            Self::Between(from, to) => Self::Between(
                from.in_clock_of(offset_ms),
                to.map(|to| to.in_clock_of(offset_ms)),
            ),
            other => other,
        }
    }
}

/// What `:stats` found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub lines: u64,
    /// Bytes as in the log file: each line and its newline.
    pub bytes: u64,
    /// Of those, the lines of error entries and of warning entries (a stack trace counts with
    /// the line it belongs to).
    pub errors: u64,
    pub warnings: u64,
    /// Milliseconds the counted lines span; 0 when fewer than two times were found.
    pub span_ms: i64,
    /// None of the lines has a time.
    pub untimed: bool,
    /// Whether the counted lines hold only part of what was asked for: older lines aren't
    /// loaded, or the filter stopped at its limit of matches.
    pub partial: bool,
    /// A filter over a file is still finding its matches: counting again later gives more.
    pub scanning: bool,
}

impl TileRef<'_> {
    /// Counts the tile's lines and bytes in `window`.
    pub fn stats(self, window: Window) -> Stats {
        let now = timestamp::now_ms();
        let Counted { mut stats, covered } = count(
            self.held(),
            window,
            |line| self.log.time_of(line, now),
            severity::level,
        );
        let limited = self.content.matches().is_some_and(|view| view.is_limited());
        stats.scanning = self
            .content
            .matches()
            .is_some_and(|view| view.is_scanning());
        // Older lines on disk matter only when the window asked for reaches back to them.
        stats.partial = limited || (!self.holds_whole_log() && !covered);
        stats
    }
}

/// The result of a count, and whether it went back far enough to cover the window asked for.
struct Counted {
    stats: Stats,
    /// A line older than the window was seen, so the window is covered entirely.
    covered: bool,
}

/// Counts from the newest line back. A line without a time (a stack trace's `at ...`) belongs
/// to the nearest line above it that has one, so its bytes are kept aside until that line
/// decides whether the entry is inside the window, and takes on its level.
fn count(
    lines: &dyn Lines,
    window: Window,
    time_of: impl Fn(&str) -> Option<i64>,
    level_of: impl Fn(&str) -> Option<Level>,
) -> Counted {
    let (first, mut end) = (lines.first_seq(), lines.end_seq());
    let mut stats = Stats::default();
    let (mut newest, mut oldest) = (None::<i64>, None::<i64>);
    // The newest line counted: the newest of all, unless the window ends before it.
    let mut newest_counted = None::<i64>;
    let (mut waiting_lines, mut waiting_bytes) = (0u64, 0u64);
    // The levels of the waiting lines themselves, for lines above the first time, which have
    // no entry to take one from.
    let (mut waiting_errors, mut waiting_warnings) = (0u64, 0u64);
    while end > first {
        let from = end.saturating_sub(CHUNK as u64).max(first);
        let rows = lines.range(from, (end - from) as usize);
        if rows.is_empty() {
            break;
        }
        for row in rows.iter().rev() {
            let bytes = row.len() as u64 + 1;
            let Some(time) = time_of(row) else {
                waiting_lines += 1;
                waiting_bytes += bytes;
                match level_of(row) {
                    Some(Level::Error) => waiting_errors += 1,
                    Some(Level::Warning) => waiting_warnings += 1,
                    None => {}
                }
                continue;
            };
            let newest = *newest.get_or_insert(time);
            let (start, stop) = window.bounds(newest);
            // The newest time that counts: the end of the window, or the newest line.
            let top = stop.map_or(newest, |stop| stop.min(newest));
            if let Some(start) = start.filter(|&start| time < start) {
                stats.span_ms = (top - start).max(0);
                return Counted {
                    stats,
                    covered: true,
                };
            }
            // After the end of the window: this entry doesn't count, nor its untimed lines.
            if stop.is_some_and(|stop| time >= stop) {
                (waiting_lines, waiting_bytes) = (0, 0);
                (waiting_errors, waiting_warnings) = (0, 0);
                continue;
            }
            newest_counted.get_or_insert(time);
            match level_of(row) {
                Some(Level::Error) => stats.errors += waiting_lines + 1,
                Some(Level::Warning) => stats.warnings += waiting_lines + 1,
                None => {}
            }
            stats.lines += waiting_lines + 1;
            stats.bytes += waiting_bytes + bytes;
            (waiting_lines, waiting_bytes) = (0, 0);
            (waiting_errors, waiting_warnings) = (0, 0);
            oldest = Some(oldest.map_or(time, |oldest: i64| oldest.min(time)));
        }
        end = from;
    }
    // Lines above the first time belong to an entry whose start isn't loaded; count them.
    stats.lines += waiting_lines;
    stats.bytes += waiting_bytes;
    stats.errors += waiting_errors;
    stats.warnings += waiting_warnings;
    if let (Some(newest), Some(oldest)) = (newest_counted, oldest) {
        stats.span_ms = newest - oldest;
    }
    stats.untimed = newest.is_none() && stats.lines > 0;
    Counted {
        stats,
        covered: false,
    }
}

/// `1.5 KiB`, `26 MiB`: bytes, short.
pub fn bytes_text(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut amount = bytes;
    let mut unit = 0;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    if unit == 0 || amount >= 10.0 {
        format!("{amount:.0} {}", UNITS[unit])
    } else {
        format!("{amount:.1} {}", UNITS[unit])
    }
}

/// `42s`, `10m`, `1h 5m`, `2d 3h`: a time span, short, to the two largest units.
pub fn span_text(ms: i64) -> String {
    let seconds = ms / 1000;
    let parts = [
        (seconds / 86_400, "d"),
        (seconds / 3600 % 24, "h"),
        (seconds / 60 % 60, "m"),
        (seconds % 60, "s"),
    ];
    let shown: Vec<String> = parts
        .iter()
        .skip_while(|(amount, _)| *amount == 0)
        .take(2)
        .filter(|(amount, _)| *amount > 0)
        .map(|(amount, unit)| format!("{amount}{unit}"))
        .collect();
    if shown.is_empty() {
        format!("{ms}ms")
    } else {
        shown.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rows(Vec<&'static str>);

    impl Lines for Rows {
        fn first_seq(&self) -> u64 {
            0
        }
        fn end_seq(&self) -> u64 {
            self.0.len() as u64
        }
        fn range(&self, from: u64, count: usize) -> Vec<String> {
            self.0
                .iter()
                .skip(from as usize)
                .take(count)
                .map(|row| (*row).to_string())
                .collect()
        }
    }

    /// Lines whose time is the number before the first space, in seconds.
    fn seconds(line: &str) -> Option<i64> {
        line.split(' ')
            .next()?
            .parse::<i64>()
            .ok()
            .map(|s| s * 1000)
    }

    #[test]
    fn counts_every_line_with_its_newline_over_the_span_of_its_times() {
        let rows = Rows(vec!["0 a", "60 bb", "  at x", "120 ccc"]);
        let counted = count(&rows, Window::All, seconds, severity::level);
        assert_eq!(counted.stats.lines, 4);
        assert_eq!(counted.stats.bytes, 4 + 6 + 7 + 8);
        assert_eq!(counted.stats.span_ms, 120_000);
        assert!(!counted.covered);
    }

    #[test]
    fn a_window_keeps_the_newest_entries_with_their_untimed_lines() {
        let rows = Rows(vec!["0 old", "  at old", "100 new", "  at new", "130 last"]);
        let counted = count(&rows, Window::Last(60_000), seconds, severity::level);
        assert_eq!(counted.stats.lines, 3, "100 new, its trace line, 130 last");
        assert_eq!(counted.stats.bytes, 8 + 9 + 9);
        assert_eq!(
            counted.stats.span_ms, 60_000,
            "the window, as the log covers it"
        );
        assert!(counted.covered);
    }

    #[test]
    fn a_window_longer_than_the_log_spans_only_the_log() {
        let rows = Rows(vec!["0 a", "30 b"]);
        let counted = count(&rows, Window::Last(3_600_000), seconds, severity::level);
        assert_eq!(counted.stats.span_ms, 30_000);
        assert!(!counted.covered);
    }

    #[test]
    fn without_times_there_is_no_span() {
        let stats = count(&Rows(vec!["a", "b"]), Window::All, seconds, severity::level).stats;
        assert_eq!((stats.lines, stats.bytes, stats.span_ms), (2, 4, 0));
        assert!(stats.untimed);
        // One time spans nothing either, but it is a time.
        let one = Rows(vec!["7 a", "  at a"]);
        let stats = count(&one, Window::All, seconds, severity::level).stats;
        assert_eq!((stats.span_ms, stats.untimed), (0, false));
    }

    #[test]
    fn errors_and_warnings_count_with_their_untimed_lines() {
        let rows = Rows(vec![
            "  WARN orphan",
            "0 INFO a",
            "10 ERROR b",
            "  at x",
            "  at y",
            "20 WARN c",
            "30 INFO d",
        ]);
        let stats = count(&rows, Window::All, seconds, severity::level).stats;
        assert_eq!((stats.lines, stats.errors, stats.warnings), (7, 3, 2));
        let last = count(&rows, Window::Last(15_000), seconds, severity::level).stats;
        assert_eq!((last.lines, last.errors, last.warnings), (2, 0, 1));
    }

    #[test]
    fn since_a_moment_counts_from_it_on() {
        let rows = Rows(vec!["0 a", "100 b", "  at x", "130 c"]);
        let counted = count(
            &rows,
            Window::Between(When::at(100_000), None),
            seconds,
            severity::level,
        );
        assert_eq!(counted.stats.lines, 3, "100 b, its trace line, 130 c");
        assert_eq!(counted.stats.span_ms, 30_000);
        assert!(counted.covered);
        let later = count(
            &rows,
            Window::Between(When::at(200_000), None),
            seconds,
            severity::level,
        );
        assert_eq!((later.stats.lines, later.stats.span_ms), (0, 0));
    }

    #[test]
    fn between_two_moments_counts_up_to_the_second() {
        let rows = Rows(vec!["0 a", "100 b", "  at x", "130 c", "  at y", "200 d"]);
        let window = Window::Between(When::at(100_000), Some(When::at(200_000)));
        let counted = count(&rows, window, seconds, severity::level);
        assert_eq!(
            counted.stats.lines, 4,
            "b, its trace line, c and its trace line"
        );
        assert_eq!(
            counted.stats.span_ms, 100_000,
            "the window, as the log covers it"
        );
        let window = Window::Between(When::at(100_000), Some(When::at(130_000)));
        let counted = count(&rows, window, seconds, severity::level);
        assert_eq!(counted.stats.lines, 2);
        // Not reaching back to the start: the span is that of the lines counted.
        let window = Window::Between(When::at(0), Some(When::at(130_000)));
        let counted = count(&rows, window, seconds, severity::level);
        assert_eq!((counted.stats.lines, counted.stats.span_ms), (3, 100_000));
    }

    #[test]
    fn reads_more_than_one_chunk() {
        let rows = Rows(vec!["5 x"; CHUNK * 2 + 3]);
        assert_eq!(
            count(&rows, Window::All, seconds, severity::level)
                .stats
                .lines,
            (CHUNK * 2 + 3) as u64
        );
    }

    #[test]
    fn sizes_and_spans_are_short() {
        assert_eq!(bytes_text(512.0), "512 B");
        assert_eq!(bytes_text(1536.0), "1.5 KiB");
        assert_eq!(bytes_text(26.0 * 1024.0 * 1024.0), "26 MiB");
        assert_eq!(span_text(42_000), "42s");
        assert_eq!(span_text(600_000), "10m");
        assert_eq!(span_text(3_900_000), "1h 5m");
        assert_eq!(span_text(3_600_000), "1h");
        assert_eq!(span_text(90_061_000), "1d 1h");
        assert_eq!(span_text(500), "500ms");
    }
}
