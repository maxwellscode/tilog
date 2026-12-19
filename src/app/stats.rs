//! `:stats` and Ctrl+G: the log volume box, which says how much log the tiles' lines make.
//!
//! In a source tab it counts the main tile and every filter tile, so the share of one kind of
//! line is next to the whole log; on the overview, every source. The counting reads every line,
//! so it happens once when the box opens (and again on `r`), never while drawing.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{App, NO_SOURCE};
use crate::source::Source;
use crate::tile::{Stats, Tile};

/// The log volume box, while it is open.
pub(super) struct StatsBox {
    /// `Some` for `:stats 10m`: only that much time before each tile's newest line counts.
    pub last_ms: Option<i64>,
    /// What was counted: the source of the tab, or `None` for every source of the overview.
    pub scope: Option<String>,
    pub rows: Vec<StatsRow>,
}

/// One counted tile.
pub(super) struct StatsRow {
    /// The source's name for a main tile, `&text` for a filter.
    pub label: String,
    pub stats: Stats,
    /// The selected tile, drawn highlighted.
    pub selected: bool,
}

impl App {
    /// Counts the tiles of the open tab (or every source on the overview) and opens the box.
    pub(super) fn stats(&mut self, last_ms: Option<i64>) {
        if self.sources.is_empty() {
            self.error(NO_SOURCE);
            return;
        }
        let (scope, rows) = match self.current_source() {
            Some(source) => {
                let rows = source
                    .tiles()
                    .iter()
                    .enumerate()
                    .map(|(index, tile)| StatsRow {
                        label: label(source, tile),
                        stats: tile.stats(last_ms),
                        selected: index == source.focus(),
                    })
                    .collect();
                (Some(source.name().to_string()), rows)
            }
            None => {
                let rows = self
                    .sources
                    .iter()
                    .enumerate()
                    .map(|(index, source)| StatsRow {
                        label: source.name().to_string(),
                        stats: source.main().stats(last_ms),
                        selected: index == self.selected,
                    })
                    .collect();
                (None, rows)
            }
        };
        self.stats_box = Some(StatsBox {
            last_ms,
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
                let last_ms = self.stats_box.as_ref().and_then(|b| b.last_ms);
                self.stats(last_ms);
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
