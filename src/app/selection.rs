//! Selecting text with the mouse and copying it. Holding the mouse past an edge of the tile
//! scrolls it, so a line wider than the tile, or more lines than fit, can be selected whole.

use super::{App, Areas, H_STEP};
use crate::clipboard;
use crate::select::{Point, Selection};
use std::time::Duration;

/// How often a tile scrolls while the mouse is held past its edge.
pub(super) const DRAG_SCROLL_EVERY: Duration = Duration::from_millis(50);
/// Held this many steps, the scrolling gets twice as fast, up to `FASTEST` times: a line of
/// thousands of characters takes seconds, not minutes.
const STEPS_TO_SPEED_UP: u32 = 6;
const FASTEST: u32 = 32;

impl App {
    /// The place in the text of tile `index` that screen position (`column`, `row`) is over.
    /// A position outside the tile counts as the nearest edge, so a drag may overshoot.
    pub(super) fn point_at(
        &self,
        index: usize,
        areas: &Areas,
        column: u16,
        row: u16,
    ) -> Option<Point> {
        let rect = areas.tiles.get(index)?;
        let (height, width) = (areas.tile_height(index), areas.tile_width(index));
        let tile = self.tile_ref(index)?;
        if height == 0 || width == 0 {
            return None;
        }
        // +1: the border is not text.
        let row_in_tile = usize::from(row.saturating_sub(rect.y + 1)).min(height - 1);
        let column_in_tile = usize::from(column.saturating_sub(rect.x + 1)).min(width - 1);
        // Where that row of the screen was when the tile was last drawn: a wrapped line
        // takes several rows, and each starts further into the line.
        let (seq, col) = tile.point_at(row_in_tile, column_in_tile)?;
        Some(Point { seq, col })
    }

    /// Moves the end of the selection being dragged to screen position (`column`, `row`).
    pub(super) fn drag_selection_to(&mut self, areas: &Areas, column: u16, row: u16) {
        let Some(selection) = self.selection.filter(|selection| !selection.whole) else {
            return;
        };
        let Some(head) = self.point_at(selection.tile, areas, column, row) else {
            return;
        };
        let dragged = selection.dragged || head != selection.anchor;
        self.selection = Some(Selection {
            head,
            dragged,
            ..selection
        });
    }

    /// While the mouse is held on or past an edge of the tile a selection is dragged in, scrolls
    /// that tile a step that way, and the selection's end goes along. Called on every turn of the
    /// main loop, so it goes on while the mouse stands still. Returns whether it scrolled.
    pub(super) fn drag_scroll(&mut self, areas: &Areas) -> bool {
        let (Some(selection), Some((column, row))) = (self.selection, self.drag_at) else {
            return false;
        };
        let index = selection.tile;
        let Some(&rect) = areas.tiles.get(index) else {
            return false;
        };
        // The end follows what the last drawing showed, before the next step moves the text.
        self.drag_selection_to(areas, column, row);
        let (left, right) = (column <= rect.x, column + 1 >= rect.right());
        let (up, down) = (row <= rect.y, row + 1 >= rect.bottom());
        if !(left || right || up || down) {
            self.drag_steps = 0;
            return false;
        }
        let speed = (1u32 << (self.drag_steps / STEPS_TO_SPEED_UP).min(5)).min(FASTEST);
        self.drag_steps += 1;
        let (columns, lines) = (H_STEP * speed as usize, u64::from(speed));
        let (height, width) = (areas.tile_height(index), areas.tile_width(index));
        let Some(tile) = self.tile_mut(index) else {
            return false;
        };
        if left {
            tile.scroll_left(columns);
        } else if right {
            tile.scroll_right(height, width, columns);
        }
        if up {
            tile.scroll_up(height, lines);
        } else if down {
            tile.scroll_down(height, lines);
        }
        true
    }

    /// Puts the selected text on the clipboard.
    pub(super) fn copy_selection(&mut self) {
        let Some(selection) = self.selection else {
            return;
        };
        let (first, last) = selection.ordered();
        let Some(tile) = self.tile_ref(selection.tile) else {
            return;
        };
        let text = selection.extract(&tile.text_between(first.seq, last.seq));
        self.copy_text(&text);
    }

    /// Puts `text` on the clipboard and says how many lines went there, or what to do instead.
    pub(super) fn copy_text(&mut self, text: &str) {
        match clipboard::copy(text) {
            Ok(via) => {
                let lines = text.lines().count().max(1);
                let noun = if lines == 1 { "line" } else { "lines" };
                let key = clipboard::terminal_selection_key();
                self.info(match via {
                    clipboard::Via::Program(program) => {
                        format!("copied {lines} {noun} to the clipboard ({program})")
                    }
                    // Nothing says whether the terminal did it: say what to do if not.
                    clipboard::Via::Terminal => format!(
                        "asked the terminal to copy {lines} {noun} (nothing there? {key}+drag selects with the terminal)"
                    ),
                });
            }
            Err(err) => {
                self.error(format!(
                    "not copied ({err:#}): {}+drag selects with the terminal",
                    clipboard::terminal_selection_key()
                ));
            }
        }
    }
}
