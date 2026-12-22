//! `:stats` and Ctrl+G: the log volume box, which says how much log the tiles' lines make.
//!
//! In a source tab it counts the main tile and every filter tile, so the share of one kind of
//! line is next to the whole log; on the overview, every source. The counting reads every line,
//! so it happens when the box opens and again on `r` (re-evaluate), never while drawing. With
//! `f` it follows the log: counted again every few seconds, but only when new lines came in (or
//! the window, as in `:stats 10m`, moves with the clock), so a quiet log costs nothing.

use crate::app::overlay::{BoxKind, Overlay};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};

use super::keys::list::{ListKey, Step};
use super::ui::list_box::ListMouse;
use super::{App, Areas, NO_SOURCE};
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
    /// `f`: counted again while open, at most every `FOLLOW_EVERY`.
    pub following: bool,
    /// The first row in view, when there are more than fit.
    pub top: usize,
    /// When it was counted, and the sources' activity then: no new lines, nothing to count.
    counted_at: Instant,
    activity: u64,
}

/// How often a following box counts again, at most. Counting reads every line held, so not
/// more often than a person needs to see a rollout's numbers move.
pub(super) const FOLLOW_EVERY: Duration = Duration::from_secs(3);

/// One counted tile.
pub(super) struct StatsRow {
    /// The source's name for a main tile, `&text` for a filter.
    pub label: String,
    pub stats: Stats,
}

impl App {
    /// Counts the tiles of the open tab (or every source on the overview) and opens the box.
    pub(super) fn stats(&mut self, window: StatsWindow) {
        if self.sources.is_empty() {
            self.error(NO_SOURCE);
            return;
        }
        let Some(tile_window) = self.tile_window(&window) else {
            return;
        };
        let (scope, rows) = match self.current_source() {
            Some(source) => {
                let rows = source
                    .tiles()
                    .map(|tile| StatsRow {
                        label: label(source, &tile),
                        stats: tile.stats(source.in_own_clock(tile_window)),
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
                        stats: source.main().stats(source.in_own_clock(tile_window)),
                    })
                    .collect();
                (None, rows)
            }
        };
        self.overlays.open(Overlay::Stats(StatsBox {
            top: 0,
            window,
            scope,
            rows,
            following: false,
            counted_at: Instant::now(),
            activity: self.activity(),
        }));
    }

    /// The lines a `:stats` or `:errors` window means. `None` (and an error said) when a marker
    /// in it is not there.
    pub(super) fn tile_window(&mut self, window: &StatsWindow) -> Option<Window> {
        Some(match window {
            StatsWindow::All => Window::All,
            StatsWindow::Last(ms) => Window::Last(*ms),
            StatsWindow::Between(between) => {
                let (from, to) = self.between_times(between)?;
                Window::Between(from, to)
            }
        })
    }

    /// Counts the open box again, the same lines, and keeps it following if it was.
    fn recount(&mut self) {
        let Some(open) = self.overlays.stats_box() else {
            return;
        };
        let (window, following) = (open.window.clone(), open.following);
        self.stats(window);
        if let Some(open) = self.overlays.stats_box_mut() {
            open.following = following;
        }
    }

    /// From the main loop: a following box counts again once `FOLLOW_EVERY` has passed and
    /// there is something new to count. Returns whether it did, so the screen is drawn again.
    pub(super) fn follow_stats(&mut self, now: Instant) -> bool {
        let due = self.overlays.stats_box().is_some_and(|open| {
            open.following
                && now.duration_since(open.counted_at) >= FOLLOW_EVERY
                && (open.activity != self.activity() || matches!(open.window, StatsWindow::Last(_)))
        });
        if due {
            self.recount();
        }
        due
    }

    /// Changes whenever any source takes in lines.
    pub(super) fn activity(&self) -> u64 {
        self.sources
            .iter()
            .fold(0u64, |sum, source| sum.rotate_left(11) ^ source.activity())
    }

    /// Keys while the box is open: `r` counts again, `f` follows the log or stops, `q`, Esc
    /// and Ctrl+G close it.
    pub(super) fn on_stats_box_key(&mut self, key: KeyEvent, areas: &Areas) {
        match ListKey::of(&key) {
            Some(ListKey::Move(step)) => return self.scroll_stats(step, areas),
            Some(ListKey::Close) => return self.overlays.close(BoxKind::Stats),
            Some(ListKey::Help) => return self.open_help(),
            Some(ListKey::Choose) | None => {}
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            // The key that opened the box closes it.
            KeyCode::Char('g') if ctrl => self.overlays.close(BoxKind::Stats),
            KeyCode::Char('r') => self.recount(),
            KeyCode::Char('f') => {
                let Some(open) = self.overlays.stats_box_mut() else {
                    return;
                };
                open.following = !open.following;
                if open.following {
                    self.info("log volume follows new lines (f toggles)");
                } else {
                    self.info("log volume stays as counted (f toggles)");
                }
            }
            _ => {}
        }
    }
}

impl App {
    /// The rows scroll when there are more than fit: `step` from the first one in view.
    fn scroll_stats(&mut self, step: Step, areas: &Areas) {
        let Some(list) = self.stats_view(areas.screen).map(|view| view.list) else {
            return;
        };
        // The first row in view goes from the first row to the one that shows the last.
        let positions = list.lines.saturating_sub(list.visible) + 1;
        if let Some(open) = self.overlays.stats_box_mut() {
            open.top = step.from(list.top, positions, list.visible);
        }
    }

    /// The wheel scrolls the rows; a click outside the box closes it.
    pub(in crate::app) fn on_stats_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let Some(list) = self.stats_view(areas.screen).map(|view| view.list) else {
            return;
        };
        match list.mouse(mouse) {
            ListMouse::Down => self.scroll_stats(Step::Down, areas),
            ListMouse::Up => self.scroll_stats(Step::Up, areas),
            ListMouse::Outside => self.overlays.close(BoxKind::Stats),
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
