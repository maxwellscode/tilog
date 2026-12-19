//! `:stats` and Ctrl+G: the log volume box, which says how much log the tiles' lines make.
//!
//! In a source tab it counts the main tile and every filter tile, so the share of one kind of
//! line is next to the whole log; on the overview, every source. The counting reads every line,
//! so it happens once when the box opens (and again on `r`), never while drawing.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{App, NO_SOURCE};
use crate::command::StatsWindow;
use crate::source::Source;
use crate::tile::{Stats, Tile, Window};

/// The log volume box, while it is open.
pub(super) struct StatsBox {
    /// Which lines were counted: `:stats`, `:stats 10m`, `:stats #deploy..#verify`.
    pub window: StatsWindow,
    /// What was counted: the source of the tab, or `None` for every source of the overview.
    pub scope: Option<String>,
    pub rows: Vec<StatsRow>,
}

/// One counted tile.
pub(super) struct StatsRow {
    /// The source's name for a main tile, `&text` for a filter.
    pub label: String,
    pub stats: Stats,
}

impl App {
    /// Counts the tiles of the open tab (or every source on the overview) and opens the box.
    pub(super) fn stats(&mut self, window: StatsWindow) {
        let window = match window {
            StatsWindow::Markers(between) => StatsWindow::Markers(self.in_time_order(&between)),
            window => window,
        };
        if self.sources.is_empty() {
            self.error(NO_SOURCE);
            return;
        }
        let tile_window = match window {
            StatsWindow::All => Window::All,
            StatsWindow::Last(ms) => Window::Last(ms),
            StatsWindow::Markers(ref between) => match self.between_times(between) {
                Some((from, to)) => Window::Between(from, to),
                None => return,
            },
        };
        let (scope, rows) = match self.current_source() {
            Some(source) => {
                let rows = source
                    .tiles()
                    .iter()
                    .map(|tile| StatsRow {
                        label: label(source, tile),
                        stats: tile.stats(tile_window),
                    })
                    .collect();
                (Some(source.name().to_string()), rows)
            }
            None => {
                let rows = self
                    .sources
                    .iter()
                    .map(|source| StatsRow {
                        label: source.name().to_string(),
                        stats: source.main().stats(tile_window),
                    })
                    .collect();
                (None, rows)
            }
        };
        self.stats_box = Some(StatsBox {
            window,
            scope,
            rows,
        });
    }

    /// Keys while the box is open: `r` counts again, `q`, Esc and Ctrl+G close it.
    pub(super) fn on_stats_box_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('g') if ctrl => self.stats_box = None,
            KeyCode::Char('q') | KeyCode::Esc => self.stats_box = None,
            KeyCode::Char('r') => {
                let window = self
                    .stats_box
                    .as_ref()
                    .map_or(StatsWindow::All, |b| b.window.clone());
                self.stats(window);
            }
            _ => {}
        }
    }
}

/// What a row calls its tile.
fn label(source: &Source, tile: &Tile) -> String {
    match tile.filter() {
        Some(filter) => format!("&{}", filter.label()),
        None => source.name().to_string(),
    }
}
