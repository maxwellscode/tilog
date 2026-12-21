//! `:errors` and `E`: the errors box, the error entries of the tab's source (every source on
//! the overview) by kind, the most frequent first. For the weekly look at what went wrong:
//! which errors, how often, since when. Enter opens a filter tile for the highlighted kind, to
//! read its entries in place.
//!
//! Like the log volume box, it reads the lines held, once when it opens and again on `r`.

use crossterm::event::{KeyCode, KeyEvent};

use super::{App, NO_SOURCE};
use crate::command::{Command, StatsWindow};
use crate::filter::FilterSpec;
use crate::kinds::{ErrorSummary, filter_text};

/// The errors box, while it is open.
pub(super) struct ErrorsBox {
    /// Which lines were read: `:errors`, `:errors 24h`, `:errors #deploy..`.
    pub window: StatsWindow,
    /// What was read: the source of the tab, or `None` for every source of the overview.
    pub scope: Option<String>,
    pub summary: ErrorSummary,
    /// The highlighted kind.
    pub selected: usize,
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
        });
    }

    /// Keys while the box is open: `j`/`k` and the arrows choose, Enter filters for the kind,
    /// `r` reads again, `q`, Esc and `E` close it.
    pub(super) fn on_errors_box_key(&mut self, key: KeyEvent) {
        let Some(open) = self.errors_box.as_mut() else {
            return;
        };
        let last = open.summary.kinds.len().saturating_sub(1);
        match key.code {
            KeyCode::Char('q' | 'E') | KeyCode::Esc => self.errors_box = None,
            KeyCode::Char('j') | KeyCode::Down => open.selected = (open.selected + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => open.selected = open.selected.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => open.selected = 0,
            KeyCode::Char('G') | KeyCode::End => open.selected = last,
            KeyCode::Char('r') => {
                let window = open.window.clone();
                self.errors(window);
            }
            KeyCode::Enter => self.filter_for_kind(),
            _ => {}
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
