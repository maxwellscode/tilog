//! `:errors` and `E`: the errors box, the error entries of the tab's source (every source on
//! the overview) by kind, the most frequent first. For the weekly look at what went wrong:
//! which errors, how often, since when. Enter opens a filter tile for the highlighted kind, to
//! read its entries in place.
//!
//! Like the log volume box, it reads the lines held, once when it opens and again on `r`.

use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

use super::{App, Areas, NO_SOURCE};
use crate::command::{Command, StatsWindow};
use crate::filter::FilterSpec;
use crate::kinds::{ErrorSummary, filter_text};

/// How many characters `h`/`l` scroll the kinds sideways.
const SIDEWAYS: usize = 8;

/// The errors box, while it is open.
pub(super) struct ErrorsBox {
    /// Which lines were read: `:errors`, `:errors 24h`, `:errors #deploy..`.
    pub window: StatsWindow,
    /// What was read: the source of the tab, or `None` for every source of the overview.
    pub scope: Option<String>,
    pub summary: ErrorSummary,
    /// The highlighted kind.
    pub selected: usize,
    /// The first kind in view: the list scrolls only to keep the highlighted one in view.
    pub top: usize,
    /// How many characters the kinds are scrolled sideways.
    pub shift: usize,
}

impl App {
    /// Reads the error entries of the tab's source (or of every source) and opens the box.
    pub(super) fn errors(&mut self, window: StatsWindow) {
        if self.sources.is_empty() {
            self.error(NO_SOURCE);
            return;
        }
        let Some(tile_window) = self.tile_window(&window) else {
            return;
        };
        let (scope, summary) = match self.current_source() {
            Some(source) => (
                Some(source.name().to_string()),
                source.main().errors(tile_window),
            ),
            None => {
                // A merged timeline holds its members' lines again: they are counted once, in
                // their own source, which each kind remembers so Enter filters only there.
                let mut summary = ErrorSummary::default();
                for source in self.sources.iter().filter(|source| !source.is_merged()) {
                    let mut own = source.main().errors(tile_window);
                    for kind in &mut own.kinds {
                        kind.sources = vec![source.id()];
                    }
                    summary.absorb(own);
                }
                (None, summary)
            }
        };
        // Counting again keeps the kind that was highlighted, if it is still there.
        let previous = self.errors_box.as_ref().and_then(|open| {
            (open.window == window)
                .then(|| open.summary.kinds.get(open.selected))
                .flatten()
                .map(|kind| kind.message.clone())
        });
        let selected = previous
            .and_then(|message| {
                summary
                    .kinds
                    .iter()
                    .position(|kind| kind.message == message)
            })
            .unwrap_or(0);
        self.errors_box = Some(ErrorsBox {
            window,
            scope,
            summary,
            selected,
            top: 0,
            shift: 0,
        });
    }

    /// Keys while the box is open: `j`/`k` and the arrows choose, Space and `b` (or the page
    /// keys) a page at a time, `d`/`u` half of one, `h`/`l` and the arrows sideways, Enter
    /// filters for the kind, `r` reads again, `q`, Esc and `E` close it. As in a tile.
    pub(super) fn on_errors_box_key(&mut self, key: KeyEvent, areas: &Areas) {
        let Some(open) = self.errors_box.as_ref() else {
            return;
        };
        let page = self
            .errors_view(areas.screen)
            .map_or(1, |view| view.visible.max(1));
        let (row, half) = (open.selected, (page / 2).max(1));
        match key.code {
            KeyCode::Char('q' | 'E') | KeyCode::Esc => self.errors_box = None,
            KeyCode::Char('j') | KeyCode::Down => self.highlight_kind(row + 1, areas),
            KeyCode::Char('k') | KeyCode::Up => self.highlight_kind(row.saturating_sub(1), areas),
            KeyCode::Char(' ' | 'f') | KeyCode::PageDown => self.highlight_kind(row + page, areas),
            KeyCode::Char('b') | KeyCode::PageUp => {
                self.highlight_kind(row.saturating_sub(page), areas);
            }
            KeyCode::Char('d') => self.highlight_kind(row + half, areas),
            KeyCode::Char('u') => self.highlight_kind(row.saturating_sub(half), areas),
            KeyCode::Char('h') | KeyCode::Left => self.shift_kinds(false, areas),
            KeyCode::Char('l') | KeyCode::Right => self.shift_kinds(true, areas),
            KeyCode::Char('g') | KeyCode::Home => self.highlight_kind(0, areas),
            KeyCode::Char('G') | KeyCode::End => self.highlight_kind(usize::MAX, areas),
            KeyCode::Char('r') => {
                let window = open.window.clone();
                self.errors(window);
            }
            KeyCode::Enter => self.filter_for_kind(),
            _ => {}
        }
    }

    /// The wheel moves the highlight; a click highlights a kind, and a click on the highlighted
    /// one filters for it, as Enter does. A click outside the box closes it.
    pub(in crate::app) fn on_errors_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let (Some(open), Some(view)) = (&self.errors_box, self.errors_view(areas.screen)) else {
            return;
        };
        let row = open.selected;
        match mouse.kind {
            MouseEventKind::ScrollDown => self.highlight_kind(row + 1, areas),
            MouseEventKind::ScrollUp => self.highlight_kind(row.saturating_sub(1), areas),
            MouseEventKind::ScrollLeft => self.shift_kinds(false, areas),
            MouseEventKind::ScrollRight => self.shift_kinds(true, areas),
            MouseEventKind::Down(MouseButton::Left) => {
                let at = Position::new(mouse.column, mouse.row);
                let in_list = view.area.contains(at)
                    && at.y >= view.first_row
                    && usize::from(at.y - view.first_row) < view.visible;
                let clicked = view.top + usize::from(at.y.saturating_sub(view.first_row));
                if !view.area.contains(at) {
                    self.errors_box = None;
                } else if in_list && clicked < open.summary.kinds.len() {
                    if clicked == row {
                        self.filter_for_kind();
                    } else {
                        self.highlight_kind(clicked, areas);
                    }
                }
            }
            _ => {}
        }
    }

    /// Scrolls the kinds sideways by a few characters, as far as the longest one goes.
    fn shift_kinds(&mut self, right: bool, areas: &Areas) {
        let Some(view) = self.errors_view(areas.screen) else {
            return;
        };
        let shift = if right {
            (view.shift + SIDEWAYS).min(view.max_shift)
        } else {
            view.shift.saturating_sub(SIDEWAYS)
        };
        if let Some(open) = self.errors_box.as_mut() {
            open.shift = shift;
        }
    }

    /// Highlights kind `row` (the last one if there are fewer) and scrolls it into view.
    fn highlight_kind(&mut self, row: usize, areas: &Areas) {
        let Some(open) = self.errors_box.as_mut() else {
            return;
        };
        open.selected = row.min(open.summary.kinds.len().saturating_sub(1));
        // The view works out what is in view now; the box keeps it, so the list stays put
        // until the highlight leaves it.
        if let Some(view) = self.errors_view(areas.screen)
            && let Some(open) = self.errors_box.as_mut()
        {
            open.top = view.top;
        }
    }

    /// Enter: a filter tile for the highlighted kind, on its source. From the overview, on the
    /// sources it was found in: in the tab of the one source, or on each of several. The box
    /// closes, so the entries can be read.
    fn filter_for_kind(&mut self) {
        let Some(open) = self.errors_box.as_ref() else {
            return;
        };
        let Some(kind) = open.summary.kinds.get(open.selected) else {
            return;
        };
        let Some(pattern) = filter_text(&kind.example) else {
            self.error("too little text to filter for: this kind is mostly ids");
            return;
        };
        let found_in = kind.sources.clone();
        let overview = open.scope.is_none();
        self.errors_box = None;
        let spec = FilterSpec {
            ignore_case: false,
            pattern,
            regex: false,
            exclude: false,
        };
        let indices: Vec<usize> = found_in
            .iter()
            .filter_map(|id| self.sources.iter().position(|source| source.id() == *id))
            .collect();
        match indices[..] {
            _ if !overview => self.execute(Command::Filter { spec, all: false }),
            [] => self.error(NO_SOURCE),
            [index] => {
                self.selected = index;
                self.execute(Command::Filter { spec, all: false });
            }
            _ => self.filter_on(&indices, &spec),
        }
    }
}
