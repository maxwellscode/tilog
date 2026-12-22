//! `:errors` and `E`: the errors box, the error entries of the tab's source (every source on
//! the overview) by kind, the most frequent first. For the weekly look at what went wrong:
//! which errors, how often, since when. Enter opens a filter tile for the highlighted kind, to
//! read its entries in place.
//!
//! Like the log volume box, it reads the lines held, once when it opens and again on `r`.

use super::keys::list::ListKey;
use super::ui::list_box::ListMouse;
use crate::app::overlay::{BoxKind, Overlay};
use crossterm::event::{KeyCode, KeyEvent, MouseEvent};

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
                source.main().errors(source.in_own_clock(tile_window)),
            ),
            None => {
                // A merged timeline holds its members' lines again: they are counted once, in
                // their own source, which each kind remembers so Enter filters only there.
                let mut summary = ErrorSummary::default();
                for source in self.sources.iter().filter(|source| !source.is_merged()) {
                    let mut own = source.main().errors(source.in_own_clock(tile_window));
                    for kind in &mut own.kinds {
                        kind.sources = vec![source.id()];
                    }
                    summary.absorb(own);
                }
                (None, summary)
            }
        };
        // Counting again keeps the kind that was highlighted, if it is still there.
        let previous = self.overlays.errors_box().and_then(|open| {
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
        self.overlays.open(Overlay::Errors(ErrorsBox {
            window,
            scope,
            summary,
            selected,
            top: 0,
            shift: 0,
        }));
    }

    /// Keys while the box is open: `j`/`k` and the arrows choose, Space and `b` (or the page
    /// keys) a page at a time, `d`/`u` half of one, `h`/`l` and the arrows sideways, Enter
    /// filters for the kind, `r` reads again, `q`, Esc and `E` close it. As in a tile.
    pub(super) fn on_errors_box_key(&mut self, key: KeyEvent, areas: &Areas) {
        let Some(open) = self.overlays.errors_box() else {
            return;
        };
        let page = self
            .errors_view(areas.screen)
            .map_or(1, |view| view.list.visible);
        let (row, half) = (open.selected, (page / 2).max(1));
        let rows = open.summary.kinds.len();
        match ListKey::of(&key) {
            Some(ListKey::Move(step)) => {
                return self.highlight_kind(step.from(row, rows, page), areas);
            }
            Some(ListKey::Close) => return self.overlays.close(BoxKind::Errors),
            Some(ListKey::Help) => return self.open_help(),
            Some(ListKey::Choose) => return self.filter_for_kind(),
            None => {}
        }
        match key.code {
            // The key that opened the box closes it.
            KeyCode::Char('E') => self.overlays.close(BoxKind::Errors),
            // As in a tile: `f` a page too, `d`/`u` half of one, `h`/`l` sideways.
            KeyCode::Char('f') => self.highlight_kind(row + page, areas),
            KeyCode::Char('d') => self.highlight_kind(row + half, areas),
            KeyCode::Char('u') => self.highlight_kind(row.saturating_sub(half), areas),
            KeyCode::Char('h') | KeyCode::Left => self.shift_kinds(false, areas),
            KeyCode::Char('l') | KeyCode::Right => self.shift_kinds(true, areas),
            KeyCode::Char('r') => {
                let window = open.window.clone();
                self.errors(window);
            }
            _ => {}
        }
    }

    /// The wheel moves the highlight; a click highlights a kind, and a click on the highlighted
    /// one filters for it, as Enter does. A click outside the box closes it.
    pub(in crate::app) fn on_errors_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let (Some(open), Some(view)) = (self.overlays.errors_box(), self.errors_view(areas.screen))
        else {
            return;
        };
        let row = open.selected;
        match view.list.mouse(mouse) {
            ListMouse::Down => self.highlight_kind(row + 1, areas),
            ListMouse::Up => self.highlight_kind(row.saturating_sub(1), areas),
            ListMouse::Left => self.shift_kinds(false, areas),
            ListMouse::Right => self.shift_kinds(true, areas),
            ListMouse::Click(clicked) if clicked == row => self.filter_for_kind(),
            // Below the kinds, the lines about the others pick nothing.
            ListMouse::Click(clicked) if clicked < open.summary.kinds.len() => {
                self.highlight_kind(clicked, areas);
            }
            ListMouse::Outside => self.overlays.close(BoxKind::Errors),
            ListMouse::Click(_) | ListMouse::Nothing => {}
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
        if let Some(open) = self.overlays.errors_box_mut() {
            open.shift = shift;
        }
    }

    /// Highlights kind `row` (the last one if there are fewer) and scrolls it into view.
    fn highlight_kind(&mut self, row: usize, areas: &Areas) {
        let Some(open) = self.overlays.errors_box_mut() else {
            return;
        };
        open.selected = row.min(open.summary.kinds.len().saturating_sub(1));
        // The view works out what is in view now; the box keeps it, so the list stays put
        // until the highlight leaves it.
        if let Some(view) = self.errors_view(areas.screen)
            && let Some(open) = self.overlays.errors_box_mut()
        {
            open.top = view.list.top;
        }
    }

    /// Enter: a filter tile for the highlighted kind, on its source. From the overview, on the
    /// sources it was found in: in the tab of the one source, or on each of several. The box
    /// closes, so the entries can be read.
    fn filter_for_kind(&mut self) {
        let Some(open) = self.overlays.errors_box() else {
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
        self.overlays.close(BoxKind::Errors);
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
