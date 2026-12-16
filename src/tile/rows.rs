//! The rows a tile draws: which line each row of the screen shows, and from which column. A
//! long line is either cut at the edge of the tile (and scrolled sideways with `h` / `l`, as
//! `less -S` does) or wrapped onto the rows below (`w`).
//!
//! The layout of the last drawing is kept, so that a click or a drag maps a place on the
//! screen back to a line and column of the log, whatever was wrapped.

use super::Tile;
use super::frozen::Bounded;
use super::printable;
use crate::lines::Lines;

/// One row of the screen: a piece of line `line` (an index into `Drawn::full`), from
/// character `from` on, after `indent` blank columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenRow {
    pub seq: u64,
    pub line: usize,
    pub from: usize,
    pub indent: usize,
}

/// How much further than its line the rows a wrapped line goes on to are indented, so that
/// they don't read as lines of their own.
const WRAP_INDENT: usize = 2;

/// What a tile draws.
pub struct Drawn {
    /// The lines on screen, as they are in the log (made safe to draw).
    pub full: Vec<String>,
    /// The same lines as they are drawn: in the short view, if it is on.
    pub shown: Vec<String>,
    /// The rows of the screen, top to bottom.
    pub rows: Vec<ScreenRow>,
    /// How far the cut lines are scrolled sideways, and can be (0 while wrapping).
    pub x: usize,
    pub max_x: usize,
}

impl Tile {
    /// The rows to draw in a tile `height` rows tall and `width` columns wide, in the short
    /// view if `short`, with long lines wrapped if `wrap`. Remembers the layout (see
    /// `point_at_row`).
    pub fn draw_rows(&self, height: usize, width: usize, short: bool, wrap: bool) -> Drawn {
        self.shown_height.set(height.max(1));
        self.short.set(short);
        self.wrap.set(wrap);
        let width = width.max(1);
        let lines = Bounded::of(&self.content, self.frozen_end);

        // The newest line at the bottom: as many lines as the rows can take, counted from the
        // end. A line never takes less than a row, so `height` lines are enough.
        let bottom = wrap.then(|| {
            let start = lines
                .end_seq()
                .saturating_sub(height as u64)
                .max(lines.first_seq());
            let bottom = self.wrapped(&lines, start, height, width, true);
            // The lines whose first row is on screen are there whole: the view can't start
            // below the first of them.
            let whole = bottom.rows.iter().filter(|row| row.from == 0).count();
            self.bottom_lines.set(whole.max(1));
            bottom
        });
        let mut drawn = if let Some(bottom) = bottom.filter(|_| self.view.is_following()) {
            bottom
        } else if wrap {
            let start = self.view.top(&lines, self.lines_tall(height));
            let drawn = self.wrapped(&lines, start, height, width, false);
            // The marked entry must be on screen. Wrapped lines above it can push it below
            // the edge: then the view starts at it.
            match self.marked_off_screen(&drawn) {
                Some(seq) => self.wrapped(&lines, seq, height, width, false),
                None => drawn,
            }
        } else {
            self.cut(&lines, height, width)
        };
        drawn.rows.truncate(height);
        self.drawn.replace(
            drawn
                .rows
                .iter()
                .map(|row| (row.seq, row.from + drawn.x, row.indent))
                .collect(),
        );
        drawn
    }

    /// One row per line, cut at the edge, scrolled sideways as far as asked and possible.
    fn cut(&self, lines: &Bounded<'_>, height: usize, width: usize) -> Drawn {
        let start = self.view.top(lines, height);
        let full: Vec<String> = lines
            .range(start, height)
            .iter()
            .map(|l| printable(l))
            .collect();
        let shown = self.in_view(full.clone());
        let longest = shown.iter().map(|row| row.chars().count()).max();
        let max_x = longest.unwrap_or(0).saturating_sub(width);
        let rows = (0..shown.len())
            .map(|line| ScreenRow {
                seq: start + line as u64,
                line,
                from: 0,
                indent: 0,
            })
            .collect();
        Drawn {
            full,
            shown,
            rows,
            x: self.hscroll.min(max_x),
            max_x,
        }
    }

    /// The lines from `start` on, each over as many rows as it needs; the last `height` rows
    /// if `from_bottom`, else the first.
    fn wrapped(
        &self,
        lines: &Bounded<'_>,
        start: u64,
        height: usize,
        width: usize,
        from_bottom: bool,
    ) -> Drawn {
        let full: Vec<String> = lines
            .range(start, height)
            .iter()
            .map(|l| printable(l))
            .collect();
        let shown = self.in_view(full.clone());
        let mut rows: Vec<ScreenRow> = shown
            .iter()
            .enumerate()
            .flat_map(|(line, text)| {
                // The first row takes `width` characters, the indented ones after it less:
                // they start a little further in than the line itself (a stack frame is
                // already indented), but never past half the width.
                let own = text.chars().take_while(|c| *c == ' ').count();
                let indent = (own + WRAP_INDENT).min(width / 2);
                let rest = text.chars().count().saturating_sub(width);
                let more = rest.div_ceil(width - indent);
                (0..=more).map(move |piece| ScreenRow {
                    seq: start + line as u64,
                    line,
                    from: if piece == 0 {
                        0
                    } else {
                        width + (piece - 1) * (width - indent)
                    },
                    indent: if piece == 0 { 0 } else { indent },
                })
            })
            .collect();
        if from_bottom {
            rows.drain(..rows.len().saturating_sub(height));
        }
        Drawn {
            full,
            shown,
            rows,
            x: 0,
            max_x: 0,
        }
    }

    /// The first line of the marked entry (or of the search match the view jumped to), if it
    /// was among the lines read but is not on the screen.
    fn marked_off_screen(&self, drawn: &Drawn) -> Option<u64> {
        let seq = self
            .marked_rows()
            .map(|rows| rows.start)
            .or(self.match_row)?;
        let first = drawn.rows.first()?.seq;
        let read_end = first + drawn.full.len() as u64;
        let height = self.shown_height.get();
        let on_screen = drawn.rows.iter().take(height).any(|row| row.seq == seq);
        ((first..read_end).contains(&seq) && !on_screen).then_some(seq)
    }

    /// How many lines tall the view of a tile `height` rows tall is, for scrolling: with
    /// wrapped lines, only as many as fit at the end.
    pub(super) fn lines_tall(&self, height: usize) -> usize {
        if self.wrap.get() {
            self.bottom_lines.get().clamp(1, height.max(1))
        } else {
            height
        }
    }

    /// The line and column shown at `row` of the screen when the tile was last drawn; past the
    /// last row, the last one.
    /// `column` is counted from the left edge of the text; the indent of a continued row is
    /// not part of the line.
    pub fn point_at(&self, row: usize, column: usize) -> Option<(u64, usize)> {
        let drawn = self.drawn.borrow();
        let &(seq, from, indent) = drawn.get(row).or(drawn.last())?;
        Some((seq, from + column.saturating_sub(indent)))
    }

    /// The line at the top of the screen when the tile was last drawn.
    pub fn first_drawn_seq(&self) -> Option<u64> {
        self.drawn.borrow().first().map(|&(seq, ..)| seq)
    }
}
