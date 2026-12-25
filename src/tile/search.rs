//! Looking for text in a tile, and stepping through a filter's matches.

use std::mem;
use std::ops::Range;

use crate::file_search::Beyond;
use crate::highlight::Highlight;
use crate::lines::Lines;
use crate::link::Link;
use crate::severity;

use super::{Tile, TileMut};

/// Where a search starts, relative to the view.
#[derive(Clone, Copy, PartialEq)]
pub enum Find {
    /// The first match at or below the top of the view.
    First,
    /// The match after the current one (or the first below the top).
    Next,
    /// The match before the current one (or before the top).
    Previous,
}

/// What came of a search.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// The view shows a match now; to find it, the search went round the end or the start.
    Here { wrapped: bool },
    /// There is no match in what is loaded, and this much more of the file to search.
    Beyond(Beyond),
    /// There is no match.
    Nothing,
}

/// Where `step_match` landed: the entry's place in the source.
pub struct MatchStep {
    pub at: Link,
    pub rows: usize,
    /// Position among the matches, and how many there are.
    pub index: usize,
    pub total: usize,
    pub wrapped: bool,
}

/// Rows read per step while searching.
const SEARCH_CHUNK: usize = 256;

/// A search gives up after looking at this many rows, so one key press can't hang the screen.
const SEARCH_LIMIT: u64 = 500_000;

impl TileMut<'_> {
    /// Moves the view to a row containing a match of `highlight`.
    ///
    /// The lines that are loaded are searched. Before it goes round the end or the start of
    /// them, the rest of the file comes first, which the caller has to search (see `Beyond`,
    /// and `show_hit`): that can take a while.
    ///
    /// While the view follows the end of a log, the first search finds the *newest* match,
    /// because that is what you are usually after; otherwise it looks down from the top row.
    pub fn find_match(&mut self, highlight: &Highlight, height: usize, direction: Find) -> Found {
        let bounded = self.by_ref().bounded();
        let lines: &dyn Lines = &bounded;
        let (first, end) = (lines.first_seq(), lines.end_seq());
        let top = self.view.top(lines, self.lines_tall(height));
        let following = self.view.is_following();
        // The match the last jump landed on, if it is still on screen.
        let current = self
            .match_row
            .filter(|row| (top..top + height as u64).contains(row));

        let forward = |from: u64| scan_forward(lines, highlight, from);
        let backward = |before: u64| scan_backward(lines, highlight, before);
        let (is_forward, found) = match direction {
            Find::First if following => (false, backward(end)),
            Find::First => (true, forward(top)),
            Find::Next => (true, forward(current.map_or(top, |row| row + 1))),
            Find::Previous => {
                let from = current.unwrap_or(if following { end } else { top });
                (false, backward(from))
            }
        };
        let (row, wrapped) = match found {
            Some(row) => (row, false),
            None => {
                if let Some(beyond) = self.by_ref().beyond_loaded(is_forward) {
                    return Found::Beyond(beyond);
                }
                let around = if is_forward {
                    forward(first)
                } else {
                    backward(end)
                };
                match around {
                    Some(row) => (row, true),
                    None => return Found::Nothing,
                }
            }
        };

        self.match_row = Some(row);
        self.marked = None; // the search's own marker takes over
        // A third of the way down, so there is context above the match.
        self.view.jump_to(row.saturating_sub(height as u64 / 3));
        Found::Here { wrapped }
    }

    /// Moves to the next (`forward`) or previous line that looks like an error and marks it.
    /// Same result as `find_match`.
    pub fn find_error(&mut self, forward: bool, height: usize) -> Found {
        let direction = if forward { Find::Next } else { Find::Previous };
        // `find_match` continues from `match_row`: lend it the error position, then give the
        // search its own back.
        let error_row = self.error_row;
        let search_row = mem::replace(&mut self.match_row, error_row);
        let found = self.find_match(severity::errors(), height, direction);
        self.error_row = mem::replace(&mut self.match_row, search_row);
        if matches!(found, Found::Here { .. }) {
            self.marked = self.error_row.map(|row| row..row + 1);
        }
        found
    }

    /// Moves to the first error line held (`forward`) or the last, and marks it; `false`, and
    /// the view stays where it is, if there is none.
    pub fn first_error(&mut self, forward: bool, height: usize) -> bool {
        let row = {
            let bounded = self.by_ref().bounded();
            let lines: &dyn Lines = &bounded;
            if forward {
                scan_forward(lines, severity::errors(), lines.first_seq())
            } else {
                scan_backward(lines, severity::errors(), lines.end_seq())
            }
        };
        let Some(row) = row else {
            return false;
        };
        self.error_row = Some(row);
        self.marked = Some(row..row + 1);
        self.view.jump_to(row.saturating_sub(height as u64 / 3));
        true
    }

    /// Filters: moves to the next (`forward`) or previous entry, shows it in the filter's own
    /// pane, and returns where it is in the source, so the main tile can show it too.
    pub fn step_match(&mut self, forward: bool, height: usize) -> Option<MatchStep> {
        let anchor = self
            .first_shown_seq()
            .unwrap_or_else(|| self.by_ref().top_seq(height));
        let view = self.content.matches_mut()?;
        let (index, wrapped) = view.step(forward, anchor)?;
        let (at, rows) = view.entry_link(index);
        let (first, total) = (view.first_row(index), view.kept());
        let last = first + rows as u64;
        let tall = self.lines_tall(height);
        let top = self.by_ref().top_seq(height);
        if first < top || last > top + tall as u64 {
            self.view.jump_to(first.saturating_sub(height as u64 / 3));
        }
        Some(MatchStep {
            at,
            rows,
            index,
            total,
            wrapped,
        })
    }
}

impl Tile {
    /// The row the last search jumped to (it may be off screen, or from an older search).
    pub fn match_row(&self) -> Option<u64> {
        self.match_row
    }

    /// Is this a filter, whose entries `n` / `N` can walk through and the main tile can follow?
    pub fn is_filter(&self) -> bool {
        self.content.matches().is_some()
    }

    /// The line a jump marked (`:goto`, `]`, a marker), without a filter's own current entry.
    pub fn jump_mark(&self) -> Option<Range<u64>> {
        self.marked.clone()
    }

    /// Forgets the marked line if it still is `rows`, the one a jump to a marker marked.
    pub fn unmark(&mut self, rows: &Range<u64>) {
        if self.marked.as_ref() == Some(rows) {
            self.marked = None;
        }
    }

    /// Rows to draw highlighted: the entry `n` / `N` is at (in a filter, among its rows; in the
    /// main tile, the place the filter brought it to).
    pub fn marked_rows(&self) -> Option<Range<u64>> {
        self.content
            .matches()
            .and_then(|view| view.current_rows())
            .or_else(|| self.marked.clone())
    }

    /// Filters: where the entry that contains the row the last search jumped to lies in the
    /// source, and how many lines it has.
    pub fn link_of_match_row(&self) -> Option<(Link, usize)> {
        let row = self.match_row?;
        let view = self.content.matches()?;
        Some(view.entry_link(view.entry_of_row(row)?))
    }
}

/// The first row at or after `start` that contains a match.
fn scan_forward(lines: &dyn Lines, highlight: &Highlight, start: u64) -> Option<u64> {
    let end = lines.end_seq();
    let start = start.max(lines.first_seq());
    let mut seq = start;
    while seq < end && seq - start < SEARCH_LIMIT {
        let count = SEARCH_CHUNK.min(usize::try_from(end - seq).unwrap_or(SEARCH_CHUNK));
        let rows = lines.range(seq, count);
        if let Some(i) = rows.iter().position(|row| highlight.is_match(row)) {
            return Some(seq + i as u64);
        }
        seq += count as u64;
    }
    None
}

/// The last row *before* `before` that contains a match.
fn scan_backward(lines: &dyn Lines, highlight: &Highlight, before: u64) -> Option<u64> {
    let first = lines.first_seq();
    let mut to = before.min(lines.end_seq());
    let mut scanned = 0;
    while to > first && scanned < SEARCH_LIMIT {
        let from = to.saturating_sub(SEARCH_CHUNK as u64).max(first);
        let rows = lines.range(from, usize::try_from(to - from).unwrap_or(SEARCH_CHUNK));
        if let Some(i) = rows.iter().rposition(|row| highlight.is_match(row)) {
            return Some(from + i as u64);
        }
        scanned += to - from;
        to = from;
    }
    None
}
