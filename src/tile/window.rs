//! The main tile of a file can show a stretch of the file that is not its live end: older
//! lines loaded by scrolling up, or the place a filter's `n` / `N` jumps to.

use std::fs::File;

use crate::buffer::RingBuffer;
use crate::history;
use crate::lines::Lines;
use crate::link::Link;

use super::{Content, Tile, TileMut};

/// Lines loaded before a place that is jumped to, and after it (including the place itself).
const CONTEXT_BEFORE: usize = 200;
const CONTEXT_AFTER: usize = 400;

/// Lines read more when scrolling reaches the edge of such a window, and the most it may hold.
const WINDOW_CHUNK: usize = 400;
const WINDOW_CAPACITY: usize = 20_000;

/// A stretch of a file that is not its live end: what the main tile shows after jumping to a
/// match far back in the file. The live end keeps filling in behind it; `G` drops the window.
pub(super) struct HistoryWindow {
    pub(super) lines: RingBuffer,
    /// Where reading continues when the window is scrolled past its last line.
    pub(super) next_offset: u64,
}

/// Reads the stretch of `path` around byte `offset` (the start of a line): some lines before it
/// and many after. `None` if the file can't be read.
fn load_window(path: &str, offset: u64, floor: u64) -> Option<HistoryWindow> {
    let mut file = File::open(path).ok()?;
    let start = history::start_of_last_lines(&mut file, offset, CONTEXT_BEFORE)
        .ok()?
        .max(floor);
    let (found, next_offset) =
        history::read_from(path, start, CONTEXT_BEFORE + CONTEXT_AFTER).ok()?;
    let mut lines = RingBuffer::new(WINDOW_CAPACITY);
    for (offset, text) in found {
        lines.push(offset, text);
    }
    Some(HistoryWindow { lines, next_offset })
}

impl TileMut<'_> {
    /// Reads a chunk of older lines from disk and puts it in front of the loaded ones.
    pub(super) fn load_older(&mut self) {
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
        let Some(path) = self.log.path() else {
            return false;
        };
        let Content::Main { window } = &mut self.tile.content else {
            return false;
        };
        let seq = match window {
            Some(window) => window.lines.seq_of_offset(offset),
            None => self.log.lines().seq_of_offset(offset),
        };
        let seq = match seq {
            Some(seq) => seq,
            None => {
                let floor = self.log.lines().floor();
                let Some(loaded) = load_window(path, offset, floor) else {
                    return false;
                };
                let seq = loaded.lines.seq_of_offset(offset);
                *window = Some(loaded);
                let Some(seq) = seq else { return false };
                seq
            }
        };
        self.reveal(seq);
        self.marked = Some(seq..seq + rows as u64);
        self.view.jump_to(seq.saturating_sub(height as u64 / 3));
        true
    }
}

impl Tile {
    /// Drops the history window (and what was marked in it): the tile shows the live end again.
    pub(super) fn leave_window(&mut self) {
        if let Content::Main { window } = &mut self.content
            && window.take().is_some()
        {
            self.marked = None;
        }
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
