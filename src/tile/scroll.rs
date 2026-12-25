//! Moving the view of a tile: up, down, sideways, to a line.

use super::frozen::Bounded;
use super::{Content, Tile, TileMut, TileRef};
use crate::buffer::ORIGIN;
use crate::file_search::LineInFile;
use crate::lines::Lines;

impl TileRef<'_> {
    /// For a vertical scrollbar: how many positions the view can take (`total`), and which
    /// one it is at. `height` is the number of visible rows. `None` if everything fits.
    pub fn vertical_extent(self, height: usize) -> Option<(usize, usize)> {
        let lines = self.bounded();
        let total = usize::try_from(lines.end_seq() - lines.first_seq()).ok()?;
        if total <= height {
            return None;
        }
        let position = usize::try_from(
            self.view
                .top(&lines, self.lines_tall(height))
                .saturating_sub(lines.first_seq()),
        )
        .ok()?;
        Some((total - height + 1, position))
    }

    /// Which of the `height` rows of the scrollbar stands for row `seq` of the tile.
    pub fn bar_row(self, seq: u64, height: usize) -> Option<usize> {
        let lines = self.bounded();
        let (first, end) = (lines.first_seq(), lines.end_seq());
        if !(first..end).contains(&seq) {
            return None;
        }
        usize::try_from((seq - first) * height as u64 / (end - first)).ok()
    }

    /// The most the text can be scrolled sideways: the longest *visible* line, minus the width.
    /// (Lines that are scrolled off screen vertically can't be measured, for a filter tile
    /// they'd have to be read from disk first.)
    pub fn max_hscroll(self, height: usize, width: usize) -> usize {
        if self.wraps() {
            return 0;
        }
        let longest = self
            .in_view(self.visible(height))
            .iter()
            .map(|row| row.chars().count())
            .max();
        longest.unwrap_or(0).saturating_sub(width)
    }
}

/// What came of `:goto` a line.
#[derive(Debug, PartialEq)]
pub enum LineJump {
    Shown,
    /// Only a part of the file is loaded: its lines have to be counted.
    InFile(LineInFile),
    /// There are only this many.
    PastEnd {
        lines: u64,
    },
    /// It was there, but only the lines from this one on are still held.
    Dropped {
        first: u64,
    },
}

impl TileMut<'_> {
    pub fn scroll_up(&mut self, height: usize, n: u64) {
        self.forget_step();
        self.stop_where_shown();
        // About to scroll past the oldest loaded line: fetch older ones from disk first.
        let tall = self.lines_tall(height);
        let top = self.by_ref().top_seq(height);
        if top.saturating_sub(self.by_ref().bounded().first_seq()) < n {
            self.load_older();
        }
        self.tile.view.scroll_up(
            &Bounded::of(&self.tile.content, self.log, self.tile.frozen_end),
            tall,
            n,
        );
    }

    pub fn scroll_down(&mut self, height: usize, n: u64) {
        self.forget_step();
        self.extend_window(height, n);
        let tall = self.lines_tall(height);
        self.tile.view.scroll_down(
            &Bounded::of(&self.tile.content, self.log, self.tile.frozen_end),
            tall,
            n,
        );
        if self.view.is_following() {
            self.leave_window(); // scrolled down to the end of the file: back to the live view
        }
    }

    pub fn scroll_right(&mut self, height: usize, width: usize, n: usize) {
        self.hscroll = (self.hscroll + n).min(self.by_ref().max_hscroll(height, width));
    }

    /// `g`: the first line there is, of a file the first in it.
    pub fn jump_to_start(&mut self) {
        self.forget_step();
        if self.show_start_of_file() {
            return;
        }
        self.tile.view.jump_to_start(&Bounded::of(
            &self.tile.content,
            self.log,
            self.tile.frozen_end,
        ));
    }

    /// Stops following, with the view where it is now.
    pub fn pause(&mut self) {
        self.stop_where_shown();
        let tall = self.lines_tall(self.height());
        self.tile.view.scroll_up(
            &Bounded::of(&self.tile.content, self.log, self.tile.frozen_end),
            tall,
            0,
        );
    }

    pub fn jump_to_end(&mut self) {
        self.forget_step();
        self.leave_window();
        self.marked = None;
        self.view.jump_to_end();
    }

    /// Shows line `line`, counted from 1 as users do: of the log for the main tile (after
    /// `:clear`, from there on), of the matches for a filter tile. Of a file that isn't loaded
    /// whole, the caller has to count the lines (see `LineInFile`). The view stays where it is
    /// if there is no such line.
    pub fn jump_to_line(&mut self, line: u64) -> LineJump {
        let line = line.max(1);
        if let Some(there) = self.by_ref().line_in_file(line) {
            return LineJump::InFile(there);
        }
        let (first, end) = {
            let lines = self.by_ref().lines();
            (lines.first_seq(), lines.end_seq())
        };
        // Where line 1 is, or was: a command's oldest lines are dropped, a file's are all here.
        let origin = match &self.content {
            Content::Main { .. } if self.log.path().is_some() => first,
            Content::Main { .. } => ORIGIN,
            Content::Filter(_) | Content::StreamFilter(_) => 0,
        };
        let seq = origin.saturating_add(line - 1);
        if seq >= end {
            let lines = end.saturating_sub(origin);
            return LineJump::PastEnd { lines };
        }
        if seq < first {
            let first = first - origin + 1;
            return LineJump::Dropped { first };
        }
        self.forget_step();
        self.leave_window(); // the numbers are those of the lines at the end
        let height = self.height();
        self.show_row(seq, height);
        LineJump::Shown
    }
}

impl Tile {
    /// A filter's `n` / `N` continue from the entry they stopped at. Once the pane is scrolled
    /// that is no longer where you are: they start again from the top of the view, as `n` in
    /// `less` does. So to get near an entry in a long filter, scroll there, then step.
    fn forget_step(&mut self) {
        if let Some(view) = self.content.matches_mut() {
            view.forget_current();
        }
    }

    /// A followed view with wrapped lines starts lower than the view counts in lines: it fits
    /// fewer of them. Leaving it starts from the line that was at the top of the screen, so
    /// the text doesn't jump.
    fn stop_where_shown(&mut self) {
        if self.wraps()
            && self.view.is_following()
            && let Some(seq) = self.first_shown_seq()
        {
            self.view.jump_to(seq);
        }
    }

    pub fn scroll_left(&mut self, n: usize) {
        self.hscroll = self.hscroll.saturating_sub(n);
    }

    /// A frozen view (see `frozen`) is cut off at the end the lines had. Showing a line beyond
    /// that end lets go of the freeze: the line must be visible.
    pub(super) fn reveal(&mut self, seq: u64) {
        if self.frozen_end.is_some_and(|end| seq >= end) {
            self.frozen_end = None;
        }
    }

    /// Scrolls to `row`, a third of the way down so there is context above it (as a search
    /// does), and marks it.
    pub(super) fn show_row(&mut self, row: u64, height: usize) {
        self.reveal(row);
        self.marked = Some(row..row + 1);
        self.view.jump_to(row.saturating_sub(height as u64 / 3));
    }
}
