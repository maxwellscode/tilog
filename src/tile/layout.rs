//! The layout of a tile: which line each row of the screen shows, and from which column. A
//! long line is either cut at the edge of the tile (and scrolled sideways with `h` / `l`, as
//! `less -S` does) or wrapped onto the rows below (`w`).
//!
//! It is worked out before the tile is drawn (`TileMut::lay_out`) and kept: drawing only reads
//! it, and so does a click or a drag, to map a place on the screen back to a line and column of
//! the log, whatever was wrapped.

use super::frozen::Bounded;
use super::{Tile, TileMut, TileRef};
use crate::line::printable;
use crate::lines::Lines;
use crate::short;

/// The height assumed for a tile that has not been laid out yet.
const DEFAULT_HEIGHT: usize = 20;

/// How a tile is to look: its inside in rows and columns, and how lines are shown.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub height: usize,
    pub width: usize,
    /// In the short view (`crate::short`).
    pub short: bool,
    /// Long lines wrapped instead of cut.
    pub wrap: bool,
}

/// One row of the screen: a piece of line `line` (an index into `Layout::full`), from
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

/// What a tile shows.
pub struct Layout {
    look: Look,
    /// The lines on screen, as they are in the log (made safe to draw).
    pub full: Vec<String>,
    /// The same lines as they are drawn: in the short view, if it is on.
    pub shown: Vec<String>,
    /// The rows of the screen, top to bottom.
    pub rows: Vec<ScreenRow>,
    /// How far the cut lines are scrolled sideways, and can be (0 while wrapping).
    pub x: usize,
    pub max_x: usize,
    /// While wrapping: how many of the newest lines fit on the screen whole.
    bottom_lines: usize,
}

/// A tile that has not been laid out yet.
impl Default for Layout {
    fn default() -> Self {
        Self {
            look: Look {
                height: DEFAULT_HEIGHT,
                width: 0,
                short: false,
                wrap: false,
            },
            full: Vec::new(),
            shown: Vec::new(),
            rows: Vec::new(),
            x: 0,
            max_x: 0,
            bottom_lines: 1,
        }
    }
}

impl TileMut<'_> {
    /// Works out what the tile shows at the size and in the way of `look`. To be called before
    /// it is drawn.
    pub fn lay_out(&mut self, look: Look) {
        self.tile.layout = self.by_ref().laid_out(look);
    }
}

impl TileRef<'_> {
    fn laid_out(self, look: Look) -> Layout {
        let look = Look {
            width: look.width.max(1),
            ..look
        };
        let lines = self.bounded();
        if !look.wrap {
            return self.cut(&lines, look);
        }

        // The newest line at the bottom: as many lines as the rows can take, counted from the
        // end. A line never takes less than a row, so `height` lines are enough.
        let start = lines
            .end_seq()
            .saturating_sub(look.height as u64)
            .max(lines.first_seq());
        let bottom = self.wrapped(&lines, start, look, true);
        // The lines whose first row is on screen are there whole: the view can't start below
        // the first of them.
        let whole = bottom.rows.iter().filter(|row| row.from == 0).count();
        let bottom_lines = whole.max(1);

        let mut layout = if self.view.is_following() {
            bottom
        } else {
            let tall = bottom_lines.min(look.height.max(1));
            let start = self.view.top(&lines, tall);
            let layout = self.wrapped(&lines, start, look, false);
            // The marked entry must be on screen. Wrapped lines above it can push it below
            // the edge: then the view starts at it.
            match self.marked_off_screen(&layout) {
                Some(seq) => self.wrapped(&lines, seq, look, false),
                None => layout,
            }
        };
        layout.rows.truncate(look.height);
        layout.bottom_lines = bottom_lines;
        layout
    }

    /// One row per line, cut at the edge, scrolled sideways as far as asked and possible.
    fn cut(self, lines: &Bounded<'_>, look: Look) -> Layout {
        let start = self.view.top(lines, look.height);
        let full: Vec<String> = lines
            .range(start, look.height)
            .iter()
            .map(|l| printable(l))
            .collect();
        let shown = self.in_look(full.clone(), look);
        let longest = shown.iter().map(|row| row.chars().count()).max();
        let max_x = longest.unwrap_or(0).saturating_sub(look.width);
        let rows = (0..shown.len())
            .map(|line| ScreenRow {
                seq: start + line as u64,
                line,
                from: 0,
                indent: 0,
            })
            .collect();
        Layout {
            look,
            full,
            shown,
            rows,
            x: self.hscroll.min(max_x),
            max_x,
            ..Layout::default()
        }
    }

    /// The lines from `start` on, each over as many rows as it needs; the last `height` rows
    /// if `from_bottom`, else the first.
    fn wrapped(self, lines: &Bounded<'_>, start: u64, look: Look, from_bottom: bool) -> Layout {
        let (height, width) = (look.height, look.width);
        let full: Vec<String> = lines
            .range(start, height)
            .iter()
            .map(|l| printable(l))
            .collect();
        let shown = self.in_look(full.clone(), look);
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
        Layout {
            look,
            full,
            shown,
            rows,
            ..Layout::default()
        }
    }

    /// `rows` as `look` shows them: shortened, or as they are.
    fn in_look(self, rows: Vec<String>, look: Look) -> Vec<String> {
        if look.short {
            short::rows(rows, self.log.label_cols())
        } else {
            rows
        }
    }

    /// `rows` as the tile shows them now.
    pub(super) fn in_view(self, rows: Vec<String>) -> Vec<String> {
        self.in_look(rows, self.layout.look)
    }
}

impl Tile {
    /// What the tile shows, as it was last laid out.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The first line of the marked entry (or of the search match the view jumped to), if it
    /// was among the lines read but is not on the screen.
    fn marked_off_screen(&self, layout: &Layout) -> Option<u64> {
        let seq = self
            .marked_rows()
            .map(|rows| rows.start)
            .or(self.match_row)?;
        let first = layout.rows.first()?.seq;
        let read_end = first + layout.full.len() as u64;
        let height = layout.look.height.max(1);
        let on_screen = layout.rows.iter().take(height).any(|row| row.seq == seq);
        ((first..read_end).contains(&seq) && !on_screen).then_some(seq)
    }

    /// How many rows the tile has on the screen.
    pub fn height(&self) -> usize {
        self.layout.look.height.max(1)
    }

    /// Are long lines wrapped?
    pub(super) fn wraps(&self) -> bool {
        self.layout.look.wrap
    }

    /// How many lines tall the view of a tile `height` rows tall is, for scrolling: with
    /// wrapped lines, only as many as fit at the end.
    pub(super) fn lines_tall(&self, height: usize) -> usize {
        if self.wraps() {
            self.layout.bottom_lines.clamp(1, height.max(1))
        } else {
            height
        }
    }

    /// The line and column shown at `row` of the screen; past the last row, the last one.
    /// `column` is counted from the left edge of the text; the indent of a continued row is
    /// not part of the line.
    pub fn point_at(&self, row: usize, column: usize) -> Option<(u64, usize)> {
        let rows = &self.layout.rows;
        let row = rows.get(row).or(rows.last())?;
        let column = column.saturating_sub(row.indent);
        Some((row.seq, row.from + self.layout.x + column))
    }

    /// The line at the top of the screen, once the tile has been laid out.
    pub fn first_shown_seq(&self) -> Option<u64> {
        self.layout.rows.first().map(|row| row.seq)
    }
}
