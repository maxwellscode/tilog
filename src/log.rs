//! A log as tilog holds it: whatever reads it (a file, a command, standard input, or a merge of
//! other logs) and the newest lines, kept in a bounded buffer. A source owns one. Its tiles only
//! look at it, however many there are.

mod login;

use std::io::ErrorKind;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use anyhow::{Context, Result};

use crate::buffer::RingBuffer;
use crate::diag;
use crate::history;
use crate::merge::{self, MemberInit, Merger};
use crate::pipe;
use crate::spec::CommandSpec;
use crate::stream::{self, StreamGuard};
use crate::tail::{self, Status, TailMsg};
use crate::timestamp;

use login::Asking;

/// Rows kept by a merged timeline: more than one source's worth.
const MERGED_CAPACITY: usize = 20_000;

/// Per UI tick, take at most this many lines from a source, so a huge file being loaded can't
/// freeze the UI.
const MAX_LINES_PER_PUMP: usize = 4096;

/// How many older lines are read from disk each time the user scrolls above the oldest one.
const HISTORY_CHUNK: usize = 2_000;

/// Most older lines kept on top of the live ones. They are only kept while the main tile is
/// paused; following the file again releases them, so memory use falls back to the live size.
const HISTORY_MAX: usize = 50_000;

/// How much of a command's error message is shown. A long one (ssh explains at length) would
/// push the name of the source out of the title.
const MAX_WHY: usize = 44;

/// One log being read, and the newest lines of it.
pub struct Log {
    lines: RingBuffer,
    /// How many lines are kept, not counting older ones loaded by scrolling up.
    capacity: usize,
    feed: Feed,
    /// The command's state, if this is a command.
    status: Option<Status>,
    /// This reads something finite from its start (a pipe, a compressed file), of which only the
    /// newest lines are kept. When that left some out, the title says so.
    from_start: bool,
    /// A question `ssh` is waiting to have answered (see `login`).
    asking: Option<Asking>,
}

/// Where the lines come from.
enum Feed {
    /// A thread that reads a file, a command or standard input.
    Reader {
        /// The file, whose older lines can be read when asked for. `None` for a command: its
        /// past can't be read again.
        path: Option<String>,
        rx: Receiver<TailMsg>,
        /// Dropping it stops the command.
        _guard: Option<StreamGuard>,
    },
    /// Other logs, interleaved by timestamp. Each row starts with the source's label.
    Merge {
        merger: Merger,
        /// Characters in front of the text of each row: the label column and its bar.
        label_cols: usize,
    },
}

impl Log {
    fn new(capacity: usize, feed: Feed, status: Option<Status>) -> Self {
        Self {
            lines: RingBuffer::new(capacity),
            capacity,
            feed,
            status,
            from_start: false,
            asking: None,
        }
    }

    /// Follows the file `path`, keeping the newest `capacity` lines.
    ///
    /// Opens the file *at its end*: it finds where the last `capacity` lines begin by reading
    /// backwards, and starts there. A multi-gigabyte file opens as fast as a small one. A file
    /// that isn't there yet is waited for.
    pub fn file(path: &str, capacity: usize) -> Result<Self> {
        let (start, status) = match history::tail_start(path, capacity) {
            Err(e) if e.kind() == ErrorKind::NotFound && tail::may_appear(path) => {
                (0, Some(Status::Waiting))
            }
            found => (found.with_context(|| format!("cannot open {path}"))?, None),
        };
        let feed = Feed::Reader {
            path: Some(path.to_string()),
            rx: tail::spawn(path, start)?,
            _guard: None,
        };
        Ok(Self::new(capacity, feed, status))
    }

    /// Runs a command (ssh, docker, kubectl, ...), keeps its newest `capacity` lines, and
    /// restarts it when it drops.
    pub fn command(spec: CommandSpec, capacity: usize) -> Self {
        let from_start = spec.is_compressed();
        let (rx, guard) = stream::spawn(spec, capacity);
        let feed = Feed::Reader {
            path: None,
            rx,
            _guard: Some(guard),
        };
        Self {
            from_start,
            ..Self::new(capacity, feed, Some(Status::Connecting))
        }
    }

    /// Reads standard input, keeping the newest `capacity` lines. Fails if stdin is a terminal,
    /// or is already a source.
    pub fn stdin(capacity: usize) -> Result<Self> {
        Ok(Self::piped(pipe::spawn()?, capacity))
    }

    /// Reads the pipe at `path`, keeping the newest `capacity` lines.
    pub fn pipe(path: &str, capacity: usize) -> Result<Self> {
        Ok(Self::piped(pipe::open(path)?, capacity))
    }

    fn piped(rx: Receiver<TailMsg>, capacity: usize) -> Self {
        let feed = Feed::Reader {
            path: None,
            rx,
            _guard: None,
        };
        Self {
            from_start: true,
            ..Self::new(capacity, feed, Some(Status::Connected))
        }
    }

    /// Interleaves several logs by timestamp. Starts with the lines they already have in
    /// memory, merged; new lines arrive through `merge_in`.
    pub fn merged(members: Vec<MemberInit>) -> Self {
        let (merger, rows) = Merger::start(members);
        let width = merger.label_width();
        let mut lines = RingBuffer::new(MERGED_CAPACITY);
        for (member, text) in rows {
            lines.push(0, merge::format_row(merger.label(member), width, &text));
        }
        let feed = Feed::Merge {
            label_cols: merge::row_prefix_len(width),
            merger,
        };
        Self {
            lines,
            ..Self::new(MERGED_CAPACITY, feed, None)
        }
    }

    /// A log fed by a channel of the test's own.
    #[cfg(test)]
    pub fn for_test(rx: Receiver<TailMsg>, status: Option<Status>) -> Self {
        let feed = Feed::Reader {
            path: None,
            rx,
            _guard: None,
        };
        Self::new(100, feed, status)
    }

    /// A log that has received `lines`, and nothing more to come.
    #[cfg(test)]
    pub fn holding(lines: &[&str]) -> Self {
        let mut log = Self::for_test(std::sync::mpsc::channel().1, None);
        for line in lines {
            log.lines.push(0, line.to_string());
        }
        log
    }

    /// Puts lines into the buffer as if they had arrived.
    #[cfg(test)]
    pub fn push_for_test(&mut self, lines: &[String]) {
        for line in lines {
            self.lines.push(0, line.clone());
        }
    }

    // ---- reading ------------------------------------------------------------------------

    /// Takes in what has arrived: lines, a rotation, a state, a question. Every new line is also
    /// shown to `fresh`. Returns `true` if more may be waiting, so the UI should come back right
    /// away instead of idling.
    ///
    /// Older lines loaded by scrolling up stay only with `keep_older`, that is while the main
    /// tile is paused; without it the buffer shrinks back to its live size.
    pub fn pump(&mut self, keep_older: bool, mut fresh: impl FnMut(&str)) -> bool {
        let rx = match &mut self.feed {
            Feed::Reader { rx, .. } => rx,
            Feed::Merge { merger, .. } => {
                // Lines whose turn has come, in time order.
                let width = merger.label_width();
                for (member, text) in merger.release(Instant::now()) {
                    let row = merge::format_row(merger.label(member), width, &text);
                    fresh(&row);
                    self.lines.push(0, row);
                }
                return false;
            }
        };
        self.lines.set_capacity(if keep_older {
            self.capacity + HISTORY_MAX
        } else {
            self.capacity
        });

        // Report "more may be waiting" whenever something was taken in, not only after a full
        // batch: the channel is smaller than a batch, and the UI must come straight back for
        // the next chunk instead of idling.
        let mut taken = 0;
        while taken < MAX_LINES_PER_PUMP {
            match rx.try_recv() {
                Ok(TailMsg::Lines(lines)) => {
                    taken += lines.len();
                    for (offset, text) in lines {
                        fresh(&text);
                        self.lines.push(offset, text);
                    }
                }
                Ok(TailMsg::Line { offset, text }) => {
                    taken += 1;
                    fresh(&text);
                    self.lines.push(offset, text);
                }
                // Only shown: filters and timelines get the line once it is whole.
                Ok(TailMsg::Unfinished { offset, text }) => {
                    taken += 1;
                    self.lines.push_unfinished(offset, text);
                }
                Ok(TailMsg::Rotated) => self.lines.rotated(),
                Ok(TailMsg::Status(status)) => self.status = Some(status),
                Ok(TailMsg::Ask(ask)) => {
                    taken += 1;
                    // Only one question is open at a time; a newer one replaces it.
                    if let Some(old) = self.asking.replace(Asking::new(ask)) {
                        old.cancel();
                    }
                }
                Err(TryRecvError::Empty) => return taken > 0,
                // The reader is gone without saying why: it panicked (see `diag`).
                Err(TryRecvError::Disconnected) => {
                    if !matches!(self.status, Some(Status::Ended { .. })) {
                        self.status = Some(Status::Ended {
                            why: format!("stopped by a bug: please report it at {}", diag::ISSUES),
                        });
                    }
                    return taken > 0;
                }
            }
        }
        true
    }

    /// New lines of the source `id`, for a merged log. Others ignore them.
    pub fn merge_in(&mut self, id: u64, lines: &[String]) {
        if let Feed::Merge { merger, .. } = &mut self.feed {
            let now = Instant::now();
            merger.set_now(timestamp::now_ms());
            for line in lines {
                merger.feed(id, line, now);
            }
        }
    }

    /// Reads a chunk of older lines from the file and puts it in front of the ones held.
    pub fn load_older(&mut self) {
        let Feed::Reader {
            path: Some(path), ..
        } = &self.feed
        else {
            return; // a command: there is no older part of a file to read
        };
        let max = self.capacity + HISTORY_MAX;
        self.lines.set_capacity(max); // room first: the view is about to be paused
        let want = HISTORY_CHUNK.min(max.saturating_sub(self.lines.len()));
        let Some(front) = self.lines.front_offset() else {
            return;
        };
        if want == 0 || !self.lines.has_older() {
            return;
        }
        // A read error (the file vanished?) just means no older lines.
        if let Ok(older) = history::read_before(path, front, self.lines.floor(), want) {
            self.lines.prepend(older);
        }
    }

    /// Drops the lines held; only the ones that come in from now on are kept.
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    // ---- what it holds ------------------------------------------------------------------

    pub fn lines(&self) -> &RingBuffer {
        &self.lines
    }

    /// Every line held, oldest first (not an unfinished one: it is still to come).
    pub fn snapshot(&self) -> Vec<String> {
        self.lines.finished().map(str::to_string).collect()
    }

    /// Did the log begin with lines that are no longer held, and can't be read again?
    pub fn has_lost_its_start(&self) -> bool {
        self.from_start && self.lines.has_dropped()
    }

    /// The file being read, if it is one.
    pub fn path(&self) -> Option<&str> {
        match &self.feed {
            Feed::Reader { path, .. } => path.as_deref(),
            Feed::Merge { .. } => None,
        }
    }

    pub fn is_merged(&self) -> bool {
        matches!(self.feed, Feed::Merge { .. })
    }

    /// Characters at the start of every row that are a source label, not log text. 0 unless
    /// this is a merged log.
    pub fn label_cols(&self) -> usize {
        match &self.feed {
            Feed::Merge { label_cols, .. } => *label_cols,
            Feed::Reader { .. } => 0,
        }
    }

    /// When the line of `row` was written, as the log says. In a merged log the clock offsets of
    /// its sources are in it: its rows have one clock.
    pub fn time_of(&self, row: &str, now_ms: i64) -> Option<i64> {
        match &self.feed {
            Feed::Reader { .. } => timestamp::parse(row, now_ms),
            Feed::Merge { merger, .. } => merger.time_of(row, now_ms),
        }
    }

    /// As many older lines are held as may be: scrolling up loads no more.
    pub fn history_is_full(&self) -> bool {
        self.lines.len() >= self.capacity + HISTORY_MAX
    }

    /// The command's state, `None` for a file (unless it was waited for).
    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    /// What the command is doing, when that is worth saying: `None` while it runs, and for a
    /// file. Shown in the main tile's title and in the sources box.
    pub fn state(&self) -> Option<String> {
        match &self.status {
            _ if self.is_asking() => Some("waiting for your answer".to_string()),
            None | Some(Status::Connected) => None,
            Some(Status::Connecting) => Some("connecting…".to_string()),
            Some(Status::Waiting) => Some("waiting for the file".to_string()),
            Some(Status::Retrying { in_secs, why }) => {
                Some(format!("⟳ retry in {in_secs}s ({})", shorten(why, MAX_WHY)))
            }
            Some(Status::Ended { why }) => Some(format!("ended: {}", shorten(why, MAX_WHY))),
        }
    }
}

/// `text` cut to at most `max` characters, with `…` where it was cut.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_error_messages_are_cut_for_the_title() {
        assert_eq!(shorten("exit 1", 44), "exit 1");
        let long =
            "exit 255: ssh: Could not resolve hostname prod-1: nodename nor servname provided";
        let short = shorten(long, MAX_WHY);
        assert_eq!(short.chars().count(), MAX_WHY);
        assert!(short.starts_with("exit 255: ssh: Could not resolve") && short.ends_with('…'));
    }
}
