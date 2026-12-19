//! Selecting text with the mouse and copying it.

use super::{App, Areas};
use crate::clipboard;
use crate::select::Point;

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

        match clipboard::copy(&text) {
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
