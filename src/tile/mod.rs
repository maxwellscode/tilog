//! One window on screen: what it shows of its source and where it is scrolled to. A tile holds
//! no log lines of its own; they are the source's (`crate::log`). So most of what a tile does
//! needs the two together, and that is what `TileRef` and `TileMut` are.
//!
//! The pieces live in submodules, each adding methods: `scroll` (moving the view), `search`
//! (finding text, stepping through filter matches), `window` (showing a stretch of the file that
//! is not its live end), `title`, and `content` (the kinds of tiles).

mod content;
mod entry;
mod errors;
mod frozen;
mod matches;
mod rows;
pub use rows::Drawn;
pub use stats::{Stats, Window, bytes_text, span_text};
mod scroll;
mod search;
mod stats;
#[cfg(test)]
mod tests;
mod time;
mod title;
mod window;
mod write;

use std::cell::{Cell, RefCell};
use std::ops::{Deref, DerefMut, Range};

use anyhow::Result;

use crate::filter::Filter;
use crate::filter_view::FilterView;
use crate::group::GroupRule;
use crate::lines::Lines;
use crate::log::Log;
use crate::short;
use crate::stream_filter::StreamFilterView;
use crate::viewport::Viewport;

pub use search::{Find, Link};

use content::Content;
use frozen::Bounded;

/// The height assumed for a tile that has not been drawn yet.
const DEFAULT_HEIGHT: usize = 20;

/// The most rows one selection copies, so dragging over a huge log can't stall the program.
const MAX_COPY_ROWS: usize = 200_000;

/// One window on screen: what it shows, and its own scroll state.
pub struct Tile {
    content: Content,
    view: Viewport,
    /// How many columns the text is scrolled to the left.
    hscroll: usize,
    /// The row the last search jumped to, so `n` knows where to continue from.
    match_row: Option<u64>,
    /// The same for `]` / `[`, so they and `n` / `N` each continue from their own last stop.
    error_row: Option<u64>,
    /// Rows to highlight in the main tile: the place a filter's `n` / `N` brought you to.
    marked: Option<Range<u64>>,
    /// How many rows the tile was last drawn with, so `pause` can freeze the view without
    /// being told the size of the screen.
    shown_height: Cell<usize>,
    /// Whether the tile was last drawn in the short view (`crate::short`), so that a mouse
    /// selection copies the text that was on screen.
    short: Cell<bool>,
    /// The same for wrapped lines (`rows`).
    wrap: Cell<bool>,
    /// What each row of the screen showed when the tile was last drawn: the line, and the
    /// column the row starts at (see `rows`).
    drawn: RefCell<Vec<(u64, usize, usize)>>,
    /// While wrapping: how many of the newest lines fit on the screen whole (`rows`).
    bottom_lines: Cell<usize>,
    /// While the view is not following: the end the lines had when it stopped (see `frozen`).
    frozen_end: Option<u64>,
}

/// A tile and the log it looks at, to read from. It derefs to the tile, for what can be said
/// without the log.
#[derive(Clone, Copy)]
pub struct TileRef<'a> {
    tile: &'a Tile,
    log: &'a Log,
}

/// A tile and the log it looks at, to move the view. (The log is not only read: scrolling up
/// has it load older lines.)
pub struct TileMut<'a> {
    tile: &'a mut Tile,
    log: &'a mut Log,
}

impl<'a> TileRef<'a> {
    pub fn new(tile: &'a Tile, log: &'a Log) -> Self {
        Self { tile, log }
    }

    /// The log the tile looks at.
    pub fn log(self) -> &'a Log {
        self.log
    }

    /// The lines of the tile, all of them.
    fn lines(self) -> &'a dyn Lines {
        self.tile.content.lines(self.log)
    }

    /// The lines of the tile as the view sees them (see `frozen`).
    fn bounded(self) -> Bounded<'a> {
        Bounded::of(&self.tile.content, self.log, self.tile.frozen_end)
    }
}

impl<'a> TileMut<'a> {
    pub fn new(tile: &'a mut Tile, log: &'a mut Log) -> Self {
        Self { tile, log }
    }

    /// The same tile, to read from.
    pub fn by_ref(&self) -> TileRef<'_> {
        TileRef::new(self.tile, self.log)
    }
}

impl Deref for TileRef<'_> {
    type Target = Tile;
    fn deref(&self) -> &Tile {
        self.tile
    }
}

impl Deref for TileMut<'_> {
    type Target = Tile;
    fn deref(&self) -> &Tile {
        self.tile
    }
}

impl DerefMut for TileMut<'_> {
    fn deref_mut(&mut self) -> &mut Tile {
        self.tile
    }
}

impl Tile {
    fn new(content: Content) -> Self {
        Self {
            content,
            view: Viewport::new(),
            hscroll: 0,
            match_row: None,
            error_row: None,
            marked: None,
            shown_height: Cell::new(DEFAULT_HEIGHT),
            short: Cell::new(false),
            wrap: Cell::new(false),
            drawn: RefCell::new(Vec::new()),
            bottom_lines: Cell::new(1),
            frozen_end: None,
        }
    }

    /// The main tile: the source's log itself.
    pub fn main() -> Self {
        Self::new(Content::Main { window: None })
    }

    /// A tile showing every entry of the file `path` that matches `filter`, from its start.
    /// `rule` says which lines belong together as one entry.
    pub fn filtered(path: &str, filter: Filter, rule: GroupRule) -> Result<Self> {
        let content = Content::Filter(FilterView::start(path, filter, rule)?);
        Ok(Self::new(content))
    }

    /// A filter tile for a log that is no file and can't be read again: it starts from the lines
    /// `log` holds now, and is shown every new one through `feed`.
    pub fn stream_filtered(filter: Filter, rule: GroupRule, log: &Log) -> Self {
        // Rows of a merged timeline start with a source label, which is shown but not searched.
        let first_seq = log.lines().first_seq();
        let mut view = StreamFilterView::new(filter, rule, log.label_cols(), first_seq);
        for line in log.lines().iter() {
            view.feed(line);
        }
        Self::new(Content::StreamFilter(view))
    }

    /// Shows a new line of the log to a stream filter. Other tiles don't need it.
    pub fn feed(&mut self, line: &str) {
        if let Content::StreamFilter(view) = &mut self.content {
            view.feed(line);
        }
    }

    /// Called before new lines are taken in: a view that stopped following keeps the lines it
    /// has, so they are frozen now, and let go once it follows again.
    pub fn hold_still(&mut self, log: &Log) {
        if self.view.is_following() {
            self.frozen_end = None;
        } else if self.frozen_end.is_none() {
            self.frozen_end = Some(self.content.lines(log).end_seq());
        }
    }

    /// A filter tile takes in the matches found since. Returns `true` if more may be waiting.
    pub fn pump(&mut self) -> bool {
        match &mut self.content {
            Content::Main { .. } => false,
            Content::Filter(view) => view.pump(),
            Content::StreamFilter(view) => {
                view.tick();
                false
            }
        }
    }

    /// The filter of a filtered tile, `None` for the main tile.
    pub fn filter(&self) -> Option<&Filter> {
        self.content.matches().map(|view| view.filter())
    }

    /// Number of matching entries, for filter tiles.
    pub fn matches(&self) -> Option<usize> {
        self.content.matches().map(|view| view.len())
    }

    /// Does the view stick to the newest line? (Shown next to the title, not in it.)
    pub fn is_following(&self) -> bool {
        self.view.is_following()
    }
}

impl TileRef<'_> {
    /// The text rows to draw in a tile `height` rows tall, made safe to draw.
    pub fn visible(self, height: usize) -> Vec<String> {
        self.shown_height.set(height.max(1));
        let lines = self.bounded();
        let rows = lines.range(self.view.top(&lines, self.lines_tall(height)), height);
        rows.iter().map(|row| printable(row)).collect()
    }

    /// `rows` as the view the tile was last drawn with shows them.
    fn in_view(self, rows: Vec<String>) -> Vec<String> {
        if self.short.get() {
            short::rows(rows, self.log.label_cols())
        } else {
            rows
        }
    }

    /// Sequence number of the first line on screen, for a tile `height` rows tall.
    pub fn top_seq(self, height: usize) -> u64 {
        self.view.top(&self.bounded(), self.lines_tall(height))
    }

    /// The text of lines `from_seq` to `to_seq` (inclusive), as it is shown.
    pub fn text_between(self, from_seq: u64, to_seq: u64) -> Vec<String> {
        let count = usize::try_from(to_seq.saturating_sub(from_seq) + 1).unwrap_or(usize::MAX);
        let rows = self.bounded().range(from_seq, count.min(MAX_COPY_ROWS));
        self.in_view(rows.iter().map(|row| printable(row)).collect())
    }
}

/// Makes a log line safe to draw. Tabs (stack traces) become spaces, and other control
/// characters, such as the ESC of color codes, would garble the terminal, so they are shown
/// as `·`.
fn printable(line: &str) -> String {
    line.chars()
        .map(|c| match c {
            '\t' => "    ".to_string(),
            c if c.is_control() => "·".to_string(),
            c => c.to_string(),
        })
        .collect()
}
