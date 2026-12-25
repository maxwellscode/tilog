//! The main tile of a file can show a stretch of the file that is not its live end: older
//! lines loaded by scrolling up, or the place a filter's `n` / `N` jumps to.

use std::fs::File;

use crate::buffer::RingBuffer;
use crate::file_search::{Beyond, LineInFile};
use crate::history;
use crate::lines::Lines;
use crate::link::Link;

use super::{Content, Tile, TileMut, TileRef};

/// Lines loaded before a place that is jumped to, and after it (including the place itself).
const CONTEXT_BEFORE: usize = 200;
const CONTEXT_AFTER: usize = 400;

/// Lines read more when scrolling reaches the edge of such a window, and the most it may hold.
const WINDOW_CHUNK: usize = 400;
const WINDOW_CAPACITY: usize = 20_000;

/// The sequence number of the line a new window is made for. High up, as there are lines before
/// it.
const WINDOW_ORIGIN: u64 = 1 << 40;

/// A stretch of a file that is not its live end: what the main tile shows after jumping to a
/// match far back in the file. The live end keeps filling in behind it; `G` drops the window.
pub(super) struct HistoryWindow {
    pub(super) lines: RingBuffer,
    /// Where reading continues when the window is scrolled past its last line.
    pub(super) next_offset: u64,
}

/// Reads the stretch of `path` around byte `offset` (the start of a line): some lines before it
/// and many after. The line at `offset` gets the sequence number `seq`, so that a window that
/// goes on from other lines numbers them as they were. `None` if the file can't be read.
fn load_window(path: &str, offset: u64, floor: u64, seq: u64) -> Option<HistoryWindow> {
    let mut file = File::open(path).ok()?;
    let start = history::start_of_last_lines(&mut file, offset, CONTEXT_BEFORE)
        .ok()?
        .max(floor);
    let (found, next_offset) =
        history::read_from(path, start, CONTEXT_BEFORE + CONTEXT_AFTER).ok()?;
    let before = found.iter().take_while(|(at, _)| *at < offset).count();
    let mut lines = RingBuffer::with_origin(WINDOW_CAPACITY, seq - before as u64);
    for (offset, text) in found {
        lines.push(offset, text);
    }
    Some(HistoryWindow { lines, next_offset })
}

impl TileMut<'_> {
    /// Reads a chunk of older lines from disk and puts it in front of the loaded ones. When no
    /// more fit there, the view goes on in a window around the oldest of them, so scrolling up
    /// gets to the start of any file.
    pub(super) fn load_older(&mut self) {
        let first = self.by_ref().lines().first_seq();
        self.prepend_older();
        if self.by_ref().lines().first_seq() < first {
            return;
        }
        let (Some(path), Content::Main { window }) = (self.log.path(), &mut self.tile.content)
        else {
            return;
        };
        let floor = self.log.lines().floor();
        let front = match window {
            Some(window) => window.lines.front_offset(),
            None => self.log.lines().front_offset(),
        };
        if self.log.lines().has_older()
            && let Some(front) = front.filter(|&front| front > floor)
            && let Some(loaded) = load_window(path, front, floor, first)
        {
            *window = Some(loaded);
        }
    }

    fn prepend_older(&mut self) {
        match &mut self.tile.content {
            Content::Main { window: None } => self.log.load_older(),
            Content::Main {
                window: Some(window),
            } => {
                let floor = self.log.lines().floor();
                let want = WINDOW_CHUNK.min(WINDOW_CAPACITY.saturating_sub(window.lines.len()));
                if let (Some(path), Some(front)) = (self.log.path(), window.lines.front_offset())
                    && want > 0
                    && front > floor
                    && let Ok(older) = history::read_before(path, front, floor, want)
                {
                    window.lines.prepend(older);
                }
            }
            // A filter holds everything it found.
            Content::Filter(_) | Content::StreamFilter(_) => {}
        }
    }

    /// In a history window: reads on from disk when the view is about to pass its last line.
    pub(super) fn extend_window(&mut self, height: usize, n: u64) {
        let needed = self.by_ref().top_seq(height) + height as u64 + n;
        let Content::Main {
            window: Some(window),
        } = &mut self.tile.content
        else {
            return;
        };
        if needed < window.lines.end_seq() {
            return;
        }
        if let Some(path) = self.log.path()
            && let Ok((more, next)) = history::read_from(path, window.next_offset, WINDOW_CHUNK)
        {
            for (offset, text) in more {
                window.lines.push(offset, text);
            }
            window.next_offset = next;
        }
    }

    /// Main tile: shows the entry of a filter that is at `at` in this source (`rows` lines).
    /// `false` if it can't be shown.
    pub fn show_link(&mut self, at: Link, rows: usize, height: usize) -> bool {
        match at {
            Link::Offset(offset) => self.show_offset(offset, rows, height),
            Link::Earlier(offset) => match self.log.lines().seq_before_rotation(offset) {
                Some(seq) => {
                    self.leave_window();
                    self.show_seq(seq, rows, height)
                }
                None => false,
            },
            Link::Seq(seq) => self.show_seq(seq, rows, height),
        }
    }

    /// Main tile of a command or a timeline: shows the lines that start at sequence number `seq`,
    /// marked. `false` if they are no longer held (the buffer is bounded).
    fn show_seq(&mut self, seq: u64, rows: usize, height: usize) -> bool {
        let lines = self.by_ref().lines();
        if !(lines.first_seq()..lines.end_seq()).contains(&seq) {
            return false;
        }
        self.show_row(seq, height);
        self.marked = Some(seq..seq + rows as u64);
        true
    }

    /// Main tile of a file: shows the entry starting at byte `offset` (`rows` lines), with
    /// context above it, and marks it. Uses the loaded lines when it is among them, otherwise
    /// reads that stretch of the file from disk into a window. `false` if there is no file.
    pub fn show_offset(&mut self, offset: u64, rows: usize, height: usize) -> bool {
        let Some(seq) = self.bring_in(offset) else {
            return false;
        };
        self.reveal(seq);
        self.marked = Some(seq..seq + rows as u64);
        self.view.jump_to(seq.saturating_sub(height as u64 / 3));
        true
    }

    /// Makes the line at byte `offset` one of the lines of the main tile, and returns its
    /// sequence number: at the live end if it is loaded there, else in the window there is, or
    /// in a new one.
    fn bring_in(&mut self, offset: u64) -> Option<u64> {
        let path = self.log.path()?;
        let Content::Main { window } = &mut self.tile.content else {
            return None;
        };
        if let Some(seq) = self.log.lines().seq_of_offset(offset) {
            self.tile.leave_window();
            return Some(seq);
        }
        if let Some(seq) = window
            .as_ref()
            .and_then(|window| window.lines.seq_of_offset(offset))
        {
            return Some(seq);
        }
        let loaded = load_window(path, offset, self.log.lines().floor(), WINDOW_ORIGIN)?;
        let seq = loaded.lines.seq_of_offset(offset)?;
        self.tile.content = Content::Main {
            window: Some(loaded),
        };
        self.tile.forget_rows();
        Some(seq)
    }

    /// `g` on the main tile of a file: its first line, which may not be loaded. `false` if there
    /// is no more of the file than what is loaded.
    pub(super) fn show_start_of_file(&mut self) -> bool {
        if !self.by_ref().has_more_on_disk() {
            return false;
        }
        let Some(first) = self.bring_in(self.log.lines().floor()) else {
            return false;
        };
        self.marked = None;
        self.view.jump_to(first);
        true
    }

    /// Shows and marks the line at byte `offset`. `false` if it can't be shown.
    pub fn show_line(&mut self, offset: u64) -> bool {
        self.show_offset(offset, 1, self.height())
    }

    /// Shows the line a search beyond the loaded lines found (see `Beyond`): an error line is
    /// marked, as `]` does, a match of the search is not. `false` if it can't be shown.
    pub fn show_hit(&mut self, offset: u64, is_error: bool) -> bool {
        if !self.show_offset(offset, 1, self.height()) {
            return false;
        }
        let row = self.marked.as_ref().map(|rows| rows.start);
        if is_error {
            self.error_row = row;
        } else {
            self.match_row = row;
            self.marked = None;
        }
        true
    }
}

impl TileRef<'_> {
    /// Is there a part of the file that the tile doesn't hold (but could read)?
    pub(super) fn has_more_on_disk(self) -> bool {
        matches!(self.content, Content::Main { .. })
            && self.log.path().is_some()
            && self.log.lines().has_older()
    }

    /// Line `line` of the file, to be found by counting, when what is loaded is not all of it.
    pub(super) fn line_in_file(self, line: u64) -> Option<LineInFile> {
        self.has_more_on_disk().then_some(LineInFile {
            path: self.log.path()?.to_string(),
            floor: self.log.lines().floor(),
            line,
        })
    }

    /// What there is to search of the file once the loaded lines, from the view on in the
    /// direction of the search, have been. `None` if they are all there is.
    pub(super) fn beyond_loaded(self, forward: bool) -> Option<Beyond> {
        if !self.has_more_on_disk() {
            return None;
        }
        let floor = self.log.lines().floor();
        // Where the loaded lines begin, and where they end.
        let (front, end) = match &self.content {
            Content::Main {
                window: Some(window),
            } => (window.lines.front_offset()?, window.next_offset),
            _ => (self.log.lines().front_offset()?, u64::MAX),
        };
        let (ahead, around) = if forward {
            (end..u64::MAX, floor..end)
        } else {
            (floor..front, front..u64::MAX)
        };
        Some(Beyond {
            path: self.log.path()?.to_string(),
            forward,
            ahead,
            around,
        })
    }
}

impl Tile {
    /// Drops the history window: the tile shows the live end again.
    pub(super) fn leave_window(&mut self) {
        if let Content::Main { window } = &mut self.content
            && window.take().is_some()
        {
            self.forget_rows();
        }
    }

    /// The tile holds other lines from now on, so what it knew by their rows means nothing.
    fn forget_rows(&mut self) {
        self.marked = None;
        self.match_row = None;
        self.error_row = None;
        self.frozen_end = None;
    }

    /// The log was emptied: what the main tile showed of its past is gone too.
    pub fn log_cleared(&mut self) {
        self.leave_window();
        self.marked = None;
    }

    /// Is the tile showing a stretch of the file loaded from disk instead of its live end?
    pub fn is_history_view(&self) -> bool {
        matches!(self.content, Content::Main { window: Some(_) })
    }
}
