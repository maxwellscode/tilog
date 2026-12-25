use std::fs::File;
use std::io::BufReader;
use std::mem;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::Result;

mod earlier;

use self::earlier::{Earlier, EarlierEntry, Recent};

use crate::entry_index::{EntryIndex, partition};
use crate::filter::{EntryMatch, Filter};
use crate::group::GroupRule;
use crate::line::CappedLine;
use crate::lines::Lines;
use crate::link::Link;
use crate::tail::{self, LineSink};
use crate::wake::{self, ScreenSender};

/// How many matching entries the scanner collects before sending them to the UI in one message.
const BATCH: usize = 4096;

/// How many batches of matches may wait for the screen: 64 KiB each at most, so 256 KiB in all.
const SCAN_BOUND: usize = 4;

/// Per UI tick, handle at most this many messages, so a big backlog can't freeze the UI.
const MAX_MESSAGES_PER_PUMP: usize = 64;

/// How long the end of the file must stay quiet before the last entry counts as complete.
/// Measured in time, not in wake-ups: watching a busy directory wakes the scanner often.
const ENTRY_QUIET: Duration = Duration::from_millis(140);

/// The most matching entries a file filter keeps (about 10 bytes each: 40 MB). A filter that matches
/// nearly every line of a huge file would otherwise grow with the file. The ones found first
/// are kept; the title says when there were more.
const MAX_MATCHES: usize = 4_000_000;

/// What the scanner thread tells the UI.
pub enum ScanMsg {
    /// Matching entries, in file order: where each starts (byte offset) and how many lines it has.
    Matches(Vec<(u64, u32)>),
    /// The last entry was a line that was not finished, and now it is: what it really is follows.
    TakeBack,
    /// The file was truncated or replaced: a new scan starts. Of the entries so far only these,
    /// the newest, can still be shown.
    Reset(Vec<EarlierEntry>),
    /// The scanner has read to the end of the file (and keeps following it).
    CaughtUp,
    /// More entries match than are kept: the rest is dropped.
    Limit,
}

/// The entry being read right now. Its lines are not kept, only where it began and how long it is.
struct Pending {
    offset: u64,
    lines: u32,
}

/// What became of a last line without a line ending.
#[derive(Clone, Copy, PartialEq)]
enum Unfinished {
    /// It starts at this offset and is the last line of an entry that was reported. The entry
    /// is read back from the file, so it shows the whole line once it is written.
    InEntry(u64),
    /// It was reported as an entry of its own. That is taken back once it is finished, because
    /// the whole line may not match, or be the start of a longer entry.
    Alone,
}

/// Runs on the scanner thread: cuts the file into entries, tests each entry against the filter,
/// and reports the ones that match.
struct FilterSink {
    filter: Filter,
    rule: GroupRule,
    pending: Option<Pending>,
    /// Which conditions the pending entry has satisfied so far.
    state: EntryMatch,
    /// When an end of file was first reached while an entry was pending.
    held_since: Option<Instant>,
    /// The unfinished line at the end of the file, if it was looked at already.
    unfinished: Option<Unfinished>,
    /// Entries reported so far, and the most that are (see `MAX_MATCHES`).
    reported: usize,
    limit: usize,
    /// The UI was told that the limit was reached.
    limit_told: bool,
    batch: Vec<(u64, u32)>,
    /// The text of the newest matches, for when the file goes (see `earlier`).
    recent: Recent,
    tx: ScreenSender<ScanMsg>,
}

impl FilterSink {
    /// The pending entry is complete: report it if it matched.
    fn finish_entry(&mut self) -> bool {
        let Some(entry) = self.pending.take() else {
            return true;
        };
        if !self.take_back() {
            return false;
        }
        if !self.state.is_match() {
            self.recent.discard();
        } else {
            if self.reported >= self.limit {
                self.recent.discard();
                // Over the limit: say so once, keep nothing more.
                let first_time = !mem::replace(&mut self.limit_told, true);
                return !first_time || self.tx.send(ScanMsg::Limit).is_ok();
            }
            self.reported += 1;
            self.recent.keep(entry.offset);
            self.batch.push((entry.offset, entry.lines));
            if self.batch.len() >= BATCH {
                return self.flush();
            }
        }
        true
    }

    /// Takes back the unfinished line reported as an entry, if there is one.
    fn take_back(&mut self) -> bool {
        if self.unfinished != Some(Unfinished::Alone) {
            return true;
        }
        self.unfinished = None;
        self.recent.pop();
        self.reported -= 1;
        self.flush() && self.tx.send(ScanMsg::TakeBack).is_ok()
    }

    fn flush(&mut self) -> bool {
        if self.batch.is_empty() {
            return true;
        }
        // `mem::take` moves the Vec out and leaves an empty one behind: the batch is
        // handed over to the channel without copying, and we can keep filling a fresh one.
        self.tx
            .send(ScanMsg::Matches(mem::take(&mut self.batch)))
            .is_ok()
    }
}

impl LineSink for FilterSink {
    fn line(&mut self, offset: u64, line: &[u8]) -> bool {
        self.held_since = None;
        if self.unfinished == Some(Unfinished::InEntry(offset)) {
            self.unfinished = None;
            self.recent.complete_last(line);
            return true; // it is shown already
        }

        // A line either starts a new entry (completing the previous one) or continues it.
        // A continuation line with no entry before it (right after a flush, or at the start
        // of the file) starts one of its own.
        if self.pending.is_none() || self.rule.starts_entry(line) {
            if !self.finish_entry() {
                return false;
            }
            self.pending = Some(Pending { offset, lines: 0 });
            self.state.clear();
        }
        if let Some(entry) = &mut self.pending {
            entry.lines = entry.lines.saturating_add(1);
        }
        self.state.feed(&self.filter, line);
        self.recent.feed(line);
        true
    }

    fn unfinished(&mut self, offset: u64, line: &[u8]) -> bool {
        if self.unfinished == Some(Unfinished::InEntry(offset)) {
            return true;
        }
        // Nothing was written for a moment, so the entry before it is complete, with this line
        // if it belongs to it.
        if !self.rule.starts_entry(line)
            && let Some(entry) = &mut self.pending
        {
            entry.lines = entry.lines.saturating_add(1);
            self.state.feed(&self.filter, line);
            self.recent.feed(line);
            let before = self.reported;
            let sent = self.finish_entry() && self.flush();
            if self.reported > before {
                self.unfinished = Some(Unfinished::InEntry(offset));
            }
            return sent;
        }
        if !self.finish_entry() || !self.take_back() {
            return false;
        }
        self.pending = Some(Pending { offset, lines: 1 });
        self.state.clear();
        self.state.feed(&self.filter, line);
        self.recent.feed(line);
        let before = self.reported;
        let sent = self.finish_entry() && self.flush();
        if self.reported > before {
            self.unfinished = Some(Unfinished::Alone);
        }
        sent
    }

    fn reset(&mut self) -> bool {
        // The last entry can't grow any more: it counts, and stays with the others.
        if !self.finish_entry() || !self.flush() {
            return false;
        }
        self.unfinished = None;
        self.held_since = None;
        self.reported = 0;
        self.limit_told = false;
        self.tx.send(ScanMsg::Reset(self.recent.take())).is_ok()
    }

    fn caught_up(&mut self) -> bool {
        // An entry is complete when the next one starts. At the end of the file we can't know
        // that yet, so the last entry is held back for one short idle round. If no line
        // arrived meanwhile, it is complete (a stack trace is written in one burst).
        if self.pending.is_some() {
            match self.held_since {
                Some(since) if since.elapsed() >= ENTRY_QUIET => {
                    if !self.finish_entry() {
                        return false;
                    }
                    self.held_since = None;
                }
                Some(_) => {} // too soon: the entry may still grow
                None => self.held_since = Some(Instant::now()),
            }
        }
        if !self.flush() {
            return false;
        }
        if self.pending.is_some() {
            return true; // not fully caught up: the last entry might still grow
        }
        // Sent on every idle pass, even when nothing changed. That doubles as a heartbeat:
        // once the tile is closed, this `send` fails and the thread exits.
        self.tx.send(ScanMsg::CaughtUp).is_ok()
    }

    fn wants_quick_recheck(&self) -> bool {
        self.pending.is_some()
    }
}

/// A filtered view of a file: the whole file from the first byte on, then following it.
///
/// It stores about 10 bytes per matching entry (where it starts, and how many lines it has: see
/// `EntryIndex`) and no text. The text is read back from disk for the few rows on screen. So
/// memory use stays small however large the lines, the entries or the file are.
///
/// When the file is rotated or emptied, the newest matches stay (see `Earlier`), in front of
/// those of the file that is there now.
///
/// Rows are what scrolls: a one-line entry is one row, a stack trace is as many rows as it has
/// lines. `Lines` is expressed in rows, so the viewport needn't know about entries at all.
pub struct FilterView {
    path: String,
    filter: Filter,
    /// The matches of the files that were at the path before.
    earlier: Earlier,
    /// The matches of the file that is there now. Their rows begin at `earlier.end()`.
    entries: EntryIndex,
    /// The match `n` / `N` stopped at last, counted from the first of `earlier`.
    current: Option<usize>,
    scanning: bool,
    /// More entries matched than `MAX_MATCHES`: only the first ones are here.
    limited: bool,
    rx: Receiver<ScanMsg>,
}

impl FilterView {
    pub fn start(path: &str, filter: Filter, rule: GroupRule) -> Result<Self> {
        Self::start_limited(path, filter, rule, MAX_MATCHES)
    }

    fn start_limited(path: &str, filter: Filter, rule: GroupRule, limit: usize) -> Result<Self> {
        let (tx, rx) = wake::channel(SCAN_BOUND);
        let sink = FilterSink {
            state: filter.start_entry(),
            filter: filter.clone(),
            rule,
            pending: None,
            unfinished: None,
            held_since: None,
            batch: Vec::new(),
            recent: Recent::default(),
            reported: 0,
            limit,
            limit_told: false,
            tx,
        };
        tail::follow_file(path, sink)?;
        Ok(Self {
            path: path.to_string(),
            filter,
            earlier: Earlier::default(),
            entries: EntryIndex::default(),
            current: None,
            scanning: true,
            limited: false,
            rx,
        })
    }

    pub fn filter(&self) -> &Filter {
        &self.filter
    }

    /// Number of matching entries.
    pub fn len(&self) -> usize {
        self.earlier.len() + self.entries.len()
    }

    /// Where in its file the entry that row `row` is part of starts.
    pub fn offset_of_row(&self, row: u64) -> Option<u64> {
        let held = (self.first_seq()..self.end_seq()).contains(&row);
        held.then(|| self.entry(self.entry_of_row(row)?).0.offset())
            .flatten()
    }

    /// Did more entries match than are kept?
    pub fn is_limited(&self) -> bool {
        self.limited
    }

    /// True until the scanner has read the existing file to its end.
    pub fn is_scanning(&self) -> bool {
        self.scanning
    }

    /// Takes in what the scanner thread has sent. Returns `true` if more may be waiting.
    pub fn pump(&mut self) -> bool {
        let mut taken = 0;
        for _ in 0..MAX_MESSAGES_PER_PUMP {
            match self.rx.try_recv() {
                Ok(ScanMsg::Matches(found)) => {
                    taken += 1;
                    for (offset, lines) in found {
                        self.entries.push(offset, lines);
                    }
                }
                Ok(ScanMsg::TakeBack) => {
                    taken += 1;
                    self.entries.pop();
                    if self.current == Some(self.len()) {
                        self.current = None;
                    }
                }
                Ok(ScanMsg::Reset(kept)) => {
                    let (count, rows) = (self.entries.len(), self.entries.total_rows());
                    let gone = self.earlier.file_gone(count, rows, kept);
                    self.entries.clear();
                    self.current = self.current.and_then(|index| index.checked_sub(gone));
                    self.scanning = true;
                    self.limited = false;
                }
                Ok(ScanMsg::CaughtUp) => {
                    self.scanning = false;
                    self.entries.shrink();
                }
                Ok(ScanMsg::Limit) => self.limited = true,
                Err(_) => return taken > 0, // nothing left (or the thread has ended)
            }
        }
        true
    }

    /// Moves to the next (`forward`) or previous match and returns its index, and whether the
    /// search wrapped around the end. Without a current match it starts from `anchor_row`, the
    /// row at the top of the view: forward finds the first match at or below it, backward the
    /// last one above it.
    pub fn step(&mut self, forward: bool, anchor_row: u64) -> Option<(usize, bool)> {
        let stepped = step_index(self.len(), self.current, forward, anchor_row, |index| {
            self.first_row(index)
        })?;
        self.current = Some(stepped.0);
        Some(stepped)
    }

    /// The match that contains display row `row`.
    pub fn entry_of_row(&self, row: u64) -> Option<usize> {
        match row.checked_sub(self.earlier.end()) {
            None => self.earlier.index_of_row(row),
            Some(row) => (self.earlier.len() + self.entries.begun_by(row)).checked_sub(1),
        }
    }

    /// Where match `index` is in the source, and how many lines it has.
    pub fn entry(&self, index: usize) -> (Link, usize) {
        if let Some((_, entry)) = self.earlier.get(index) {
            return (Link::Earlier(entry.offset), entry.lines.len());
        }
        let index = index - self.earlier.len();
        (
            Link::Offset(self.entries.offset(index)),
            usize::try_from(self.entries.rows_of(index)).unwrap_or(usize::MAX),
        )
    }

    /// The first display row of match `index`.
    pub fn first_row(&self, index: usize) -> u64 {
        match self.earlier.get(index) {
            Some((row, _)) => row,
            None => self.earlier.end() + self.entries.first_row(index - self.earlier.len()),
        }
    }

    /// Forgets the match `n` / `N` stopped at: the next step starts from the view again.
    pub fn forget_current(&mut self) {
        self.current = None;
    }

    /// The match `n` / `N` is at, if any, as its position among all matches.
    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    /// The display rows of the current match.
    pub fn current_rows(&self) -> Option<std::ops::Range<u64>> {
        let index = self.current.filter(|&index| index < self.len())?;
        let first = self.first_row(index);
        Some(first..first + self.entry(index).1 as u64)
    }
}

/// The next (`forward`) or previous entry among `count` entries, and whether that wrapped around
/// the end. From entry `current`, or without one from the entry nearest `anchor_row` (the row
/// at the top of the view): forward finds the first entry at or below it, backward the last one
/// above it. `first_row` gives the first display row of an entry. Shared by the filters of
/// files and of streams.
pub fn step_index(
    count: usize,
    current: Option<usize>,
    forward: bool,
    anchor_row: u64,
    first_row: impl Fn(usize) -> u64,
) -> Option<(usize, bool)> {
    if count == 0 {
        return None;
    }
    Some(match (current, forward) {
        (Some(i), true) if i + 1 < count => (i + 1, false),
        (Some(_), true) => (0, true),
        (Some(i), false) if i > 0 => (i - 1, false),
        (Some(_), false) => (count - 1, true),
        // The first rows only grow, so the nearest entry is found by a binary search.
        (None, true) => match partition(count, |i| first_row(i) < anchor_row) {
            i if i < count => (i, false),
            _ => (0, true),
        },
        (None, false) => match partition(count, |i| first_row(i) < anchor_row) {
            0 => (count - 1, true),
            above => (above - 1, false),
        },
    })
}

impl Lines for FilterView {
    fn first_seq(&self) -> u64 {
        self.earlier.first()
    }

    fn end_seq(&self) -> u64 {
        self.earlier.end() + self.entries.total_rows()
    }

    fn range(&self, from_seq: u64, count: usize) -> Vec<String> {
        let Some(from_seq) = from_seq.checked_sub(self.earlier.end()) else {
            let mut rows = self.earlier.range(from_seq, count);
            if rows.len() < count {
                rows.extend(self.range(self.earlier.end(), count - rows.len()));
            }
            return rows;
        };
        if from_seq >= self.entries.total_rows() || count == 0 {
            return Vec::new();
        }
        // The entry that contains row `from_seq`: the last one starting at or before it.
        let first_entry = self.entries.begun_by(from_seq) - 1;
        let mut skip = from_seq - self.entries.first_row(first_entry);

        // Opened per call: this only runs for the rows on screen, so it is cheap, and it
        // means the view holds no file handle while idle.
        let Ok(file) = File::open(&self.path) else {
            return vec!["<cannot open file>".to_string(); count.min(1)];
        };
        let mut reader = BufReader::new(file);
        let mut line = CappedLine::new();
        let mut rows = Vec::with_capacity(count);
        let mut at = 0; // where the reader is

        // Entries are not next to each other in the file (the ones in between didn't match),
        // so each entry is read from its own offset.
        'entries: for index in first_entry..self.entries.len() {
            // Relative, so that what is in the reader's buffer already is not read again.
            let offset = self.entries.offset(index);
            if let Err(e) = reader.seek_relative(offset.cast_signed() - at) {
                rows.push(format!("<read error: {e}>"));
                break;
            }
            at = offset.cast_signed();
            for row in 0..self.entries.rows_of(index) {
                line.clear();
                match line.read_from(&mut reader) {
                    Ok(0) => break, // the file got shorter underneath us
                    Ok(read) => {
                        at += read as i64;
                        if row >= skip {
                            rows.push(line.to_text());
                        }
                    }
                    Err(e) => {
                        rows.push(format!("<read error: {e}>"));
                        break 'entries;
                    }
                }
                if rows.len() == count {
                    break 'entries;
                }
            }
            skip = 0; // only the first entry is entered part-way
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::time::{Duration, Instant};

    /// Pump until `done` holds, or fail after a timeout.
    fn pump_until(view: &mut FilterView, done: impl Fn(&FilterView) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !done(view) {
            assert!(Instant::now() < deadline, "timed out");
            view.pump();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn temp_log(tag: &str, content: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("tilog-view-{tag}-{}.log", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    }

    fn start(path: &std::path::Path, pattern: &str, rule: GroupRule) -> FilterView {
        let filter = Filter::new(None, pattern, false, false).unwrap();
        FilterView::start(path.to_str().unwrap(), filter, rule).unwrap()
    }

    #[test]
    fn scans_from_the_start_then_follows_and_reads_lines_back() {
        let path = temp_log("lines", "INFO a\nSEVERE b\nINFO c\nSEVERE d\n");
        let mut view = start(&path, "SEVERE", GroupRule::Auto);

        // History: matches that were in the file before the view existed.
        pump_until(&mut view, |v| v.len() == 2 && !v.is_scanning());
        assert_eq!(view.range(0, 10), ["SEVERE b", "SEVERE d"]);

        // Follow: a match appended later shows up; a non-match does not.
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"INFO e\nSEVERE f\n").unwrap();
        pump_until(&mut view, |v| v.len() == 3);
        assert_eq!(view.range(1, 10), ["SEVERE d", "SEVERE f"]);
        assert_eq!(view.range(99, 10), Vec::<String>::new());

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn an_unfinished_last_line_is_matched_and_looked_at_again_when_it_is_whole() {
        let path = temp_log("unfinished", "INFO a\nSEVERE b\n\tat x.Foo\nSEVERE c");
        let append = |text: &str| {
            let mut f = OpenOptions::new().append(true).open(&path).unwrap();
            f.write_all(text.as_bytes()).unwrap();
        };
        let mut view = start(&path, "SEVERE", GroupRule::Auto);
        pump_until(&mut view, |v| v.len() == 2 && !v.is_scanning());
        assert_eq!(view.range(0, 9), ["SEVERE b", "\tat x.Foo", "SEVERE c"]);

        // Finished, and more follows: still one entry, now a longer one.
        append("rash\n\tat y.Bar\n");
        pump_until(&mut view, |v| v.end_seq() == 4);
        assert_eq!(view.len(), 2);
        assert_eq!(view.range(2, 9), ["SEVERE crash", "\tat y.Bar"]);

        // An entry can end in the unfinished line, which is then not counted twice.
        append("SEVERE d\n\tat z.S");
        pump_until(&mut view, |v| v.len() == 3);
        assert_eq!(view.range(4, 9), ["SEVERE d", "\tat z.S"]);
        append("EVERE\nINFO e\n");
        std::thread::sleep(Duration::from_millis(500));
        pump_until(&mut view, |v| !v.is_scanning());
        view.pump();
        assert_eq!(view.range(4, 9), ["SEVERE d", "\tat z.SEVERE"]);

        // What matched as a part, but not as a whole, is taken back.
        let excluding = Filter::from_specs(&[crate::filter::FilterSpec {
            pattern: "healthy".into(),
            regex: false,
            ignore_case: false,
            exclude: true,
            errors: false,
        }])
        .unwrap();
        std::fs::write(&path, "INFO a\nINFO he").unwrap();
        let mut view =
            FilterView::start(path.to_str().unwrap(), excluding, GroupRule::Off).unwrap();
        pump_until(&mut view, |v| v.len() == 2);
        append("althy\nINFO z\n");
        pump_until(&mut view, |v| {
            v.range(0, 9).last().is_some_and(|l| l == "INFO z")
        });
        assert_eq!(view.range(0, 9), ["INFO a", "INFO z"]);
        std::fs::remove_file(&path).unwrap();
    }

    const TRACE_LOG: &str = "INFO a\n\
        SEVERE b\n\tat x.Foo(Foo.java:1)\n\tat y.Bar(Bar.java:2)\n\
        INFO c\n\
        WARN d\n\tat z.Baz(Baz.java:3)\n\
        SEVERE e\nCaused by: boom\n\t... 3 more\n\
        INFO f\n";

    #[test]
    fn the_matches_stay_when_the_log_is_rotated_or_emptied() {
        let path = temp_log("rotated", "ERROR a\n\tat x\nINFO b\nERROR c\n");
        let mut view = start(&path, "ERROR", GroupRule::Auto);
        pump_until(&mut view, |v| v.len() == 2 && !v.is_scanning());
        view.step(false, 9); // `N`: on the last one
        assert_eq!(view.current_index(), Some(1));

        // Renamed away, and a new file in its place.
        let old = path.with_extension("log.1");
        std::fs::rename(&path, &old).unwrap();
        std::fs::write(&path, "INFO d\nERROR e\n").unwrap();
        pump_until(&mut view, |v| v.len() == 3 && !v.is_scanning());
        assert_eq!(
            view.range(0, 9),
            ["ERROR a", "\tat x", "ERROR c", "ERROR e"]
        );
        assert_eq!(view.range(2, 1), ["ERROR c"], "the rows keep their numbers");
        assert_eq!(
            view.current_index(),
            Some(1),
            "`n` goes on from where it was"
        );
        assert_eq!(view.entry(1), (Link::Earlier(21), 1));
        assert_eq!(view.step(true, 0), Some((2, false)));
        assert_eq!(view.entry(2), (Link::Offset(7), 1));
        assert_eq!(view.current_rows(), Some(3..4));

        // Emptied and written again, as `copytruncate` does.
        std::fs::write(&path, "").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(&path, "ERROR f\n").unwrap();
        pump_until(&mut view, |v| v.len() == 4 && !v.is_scanning());
        assert_eq!(view.range(2, 9), ["ERROR c", "ERROR e", "ERROR f"]);
        assert_eq!(
            (view.entry_of_row(1), view.entry_of_row(4)),
            (Some(0), Some(3))
        );

        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&old).unwrap();
    }

    #[test]
    fn a_match_shows_the_whole_multi_line_entry() {
        let path = temp_log("trace", TRACE_LOG);

        // "SEVERE" is on the first line of two entries (3 + 3 rows).
        let mut view = start(&path, "SEVERE", GroupRule::Auto);
        pump_until(&mut view, |v| v.len() == 2 && !v.is_scanning());
        assert_eq!(view.end_seq(), 6);
        assert_eq!(
            view.range(0, 10),
            [
                "SEVERE b",
                "\tat x.Foo(Foo.java:1)",
                "\tat y.Bar(Bar.java:2)",
                "SEVERE e",
                "Caused by: boom",
                "\t... 3 more"
            ]
        );

        // Reading from the middle of an entry, across the gap to the next one.
        assert_eq!(view.range(2, 2), ["\tat y.Bar(Bar.java:2)", "SEVERE e"]);
        assert_eq!(view.range(5, 5), ["\t... 3 more"]);

        // A line deep inside a trace matches its entry, header included.
        let mut view = start(&path, "Bar.java", GroupRule::Auto);
        pump_until(&mut view, |v| v.len() == 1 && !v.is_scanning());
        assert_eq!(view.range(0, 10)[0], "SEVERE b");

        // With grouping off, only the line itself matches.
        let mut view = start(&path, "Bar.java", GroupRule::Off);
        pump_until(&mut view, |v| v.len() == 1 && !v.is_scanning());
        assert_eq!(view.range(0, 10), ["\tat y.Bar(Bar.java:2)"]);

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn steps_through_the_matches_forward_and_backward_with_wrap_around() {
        // Matches at lines 2, 5 and 6 (0-based): "SEVERE b" has a 2-line trace under it.
        let text = "INFO a\nINFO b\nSEVERE c\n\tat x\nINFO d\nSEVERE e\nSEVERE f\n";
        let path = temp_log("step", text);
        let mut view = start(&path, "SEVERE", GroupRule::Auto);
        pump_until(&mut view, |v| v.len() == 3 && !v.is_scanning());

        // From the top, `n` finds the first, then the next ones, then wraps.
        assert_eq!(view.step(true, 0), Some((0, false)));
        assert_eq!(view.step(true, 0), Some((1, false)));
        assert_eq!(view.step(true, 0), Some((2, false)));
        assert_eq!(view.step(true, 0), Some((0, true)), "wrapped around");
        // `N` goes back, and wraps the other way.
        assert_eq!(view.step(false, 0), Some((2, true)));
        assert_eq!(view.step(false, 0), Some((1, false)));

        // Where a match is in the file, and how many lines it has.
        assert_eq!(
            view.entry(0),
            (Link::Offset(text.find("SEVERE c").unwrap() as u64), 2)
        );
        assert_eq!(
            view.entry(1),
            (Link::Offset(text.find("SEVERE e").unwrap() as u64), 1)
        );
        assert_eq!(
            view.current_rows(),
            Some(view.first_row(1)..view.first_row(1) + 1)
        );
        assert_eq!(view.current_index(), Some(1));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn without_a_current_match_stepping_starts_from_the_top_of_the_view() {
        let path = temp_log("anchor", "SEVERE a\nINFO\nSEVERE b\nINFO\nSEVERE c\n");
        let mut view = start(&path, "SEVERE", GroupRule::Off);
        pump_until(&mut view, |v| v.len() == 3 && !v.is_scanning());

        // The pane's rows are numbered over the matches only: the three matches are rows 0, 1
        // and 2. With the view starting at row 2, `n` finds the third match...
        assert_eq!(view.step(true, 2), Some((2, false)));
        // ...and `N`, from the same place without a current match, finds the one above.
        view.current = None;
        assert_eq!(view.step(false, 2), Some((1, false)));
        // Below every match, forward wraps to the first; above every match, backward to the last.
        view.current = None;
        assert_eq!(view.step(true, 99), Some((0, true)));
        view.current = None;
        assert_eq!(view.step(false, 0), Some((2, true)));

        // No matches at all.
        let mut none = start(&path, "ABSENT", GroupRule::Off);
        pump_until(&mut none, |v| !v.is_scanning());
        assert_eq!(none.step(true, 0), None);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_last_entry_is_released_after_a_short_idle_and_a_growing_entry_stays_whole() {
        let path = temp_log("live", "SEVERE a\n\tat one\n");
        let mut view = start(&path, "SEVERE", GroupRule::Auto);

        // Nothing follows the entry, so it is delivered once the file has been idle a moment.
        pump_until(&mut view, |v| v.len() == 1 && !v.is_scanning());
        assert_eq!(view.range(0, 10), ["SEVERE a", "\tat one"]);

        // A new entry arrives in two writes close together: it must not be cut in two.
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"SEVERE b\n").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        f.write_all(b"\tat two\n").unwrap();
        pump_until(&mut view, |v| v.len() == 2 && !v.is_scanning());
        assert_eq!(view.range(2, 10), ["SEVERE b", "\tat two"]);

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_filter_keeps_at_most_its_limit_of_matches_and_says_so() {
        let content: String = (0..50).map(|i| format!("hit {i}\nother {i}\n")).collect();
        let path = temp_log("limit", &content);
        let filter = Filter::new(None, "hit", false, false).unwrap();
        let mut view =
            FilterView::start_limited(path.to_str().unwrap(), filter, GroupRule::Off, 10).unwrap();

        pump_until(&mut view, |v| v.is_limited() && !v.is_scanning());
        assert_eq!(
            view.len(),
            10,
            "the first ten are kept, the other forty are not"
        );
        assert_eq!(view.range(0, 1), ["hit 0"]);
        assert_eq!(view.range(9, 1), ["hit 9"]);
        std::fs::remove_file(&path).unwrap();
    }
}
