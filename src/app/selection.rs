//! Selecting text with the mouse and copying it. Holding the mouse past an edge of the tile
//! scrolls it, so a line wider than the tile, or more lines than fit, can be selected whole.

use super::{App, Areas, H_STEP};
use crate::clipboard;
use crate::select::{Point, Selection};
use std::time::{Duration, Instant};

/// How often a tile scrolls while the mouse is held past its edge.
pub(super) const DRAG_SCROLL_EVERY: Duration = Duration::from_millis(50);
/// Held this many steps, the scrolling gets twice as fast, up to `FASTEST` times: a line of
/// thousands of characters takes seconds, not minutes.
const STEPS_TO_SPEED_UP: u32 = 6;
const FASTEST: u32 = 32;

/// Two presses on the same line within this time are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// What the mouse is selecting, or has selected (until the next key or click).
#[derive(Default)]
pub(super) struct MouseSelection {
    selected: Option<Selection>,
    /// The last press on a line of text (tile, line, when), to tell a double click.
    last_press: Option<(usize, u64, Instant)>,
    /// Where the mouse is while it drags: held past a tile's edge, it scrolls.
    drag_at: Option<(u16, u16)>,
    /// How many steps the mouse has been held past the edge: the longer, the faster it scrolls.
    drag_steps: u32,
}

impl MouseSelection {
    pub(super) fn get(&self) -> Option<Selection> {
        self.selected
    }

    /// The text selected in tile `index`.
    pub(super) fn in_tile(&self, index: usize) -> Option<Selection> {
        self.selected.filter(|selection| selection.tile == index)
    }

    /// Nothing is selected any more: a key was pressed.
    pub(super) fn clear(&mut self) {
        self.selected = None;
    }

    /// The button went down somewhere: what was selected or dragged is over.
    pub(super) fn pressed(&mut self) {
        self.selected = None;
        self.drag_at = None;
    }

    /// A press on line `seq` of tile `index`: is it the second one there in a short time?
    pub(super) fn is_double_click(&mut self, index: usize, seq: u64, now: Instant) -> bool {
        let double = self.last_press.is_some_and(|(tile, line, when)| {
            tile == index && line == seq && now.duration_since(when) < DOUBLE_CLICK
        });
        self.last_press = (!double).then_some((index, seq, now));
        double
    }

    /// A selection starts at `point`: a drag from here selects.
    pub(super) fn start(&mut self, tile: usize, point: Point) {
        self.selected = Some(Selection {
            tile,
            anchor: point,
            head: point,
            dragged: false,
            whole: false,
        });
    }

    /// Shows `selection`, copied already, as selected.
    pub(super) fn show(&mut self, selection: Selection) {
        self.selected = Some(selection);
    }

    /// The selection whose end the mouse moves, if there is one: not a copied entry.
    fn dragged(&self) -> Option<Selection> {
        self.selected.filter(|selection| !selection.whole)
    }

    /// The end of the selection being dragged is at `head`.
    fn drag_to(&mut self, head: Point) {
        if let Some(selection) = self.selected.as_mut() {
            selection.dragged |= head != selection.anchor;
            selection.head = head;
        }
    }

    /// Is the mouse dragging, so that it may scroll the tile (see `App::drag_scroll`)?
    pub(super) fn is_dragging(&self) -> bool {
        self.drag_at.is_some()
    }

    /// How far to scroll this step, in lines: twice as far after every few steps.
    fn next_speed(&mut self) -> u32 {
        let speed = (1u32 << (self.drag_steps / STEPS_TO_SPEED_UP).min(5)).min(FASTEST);
        self.drag_steps += 1;
        speed
    }
}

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
        // What that row of the screen shows, as the tile was last laid out: a wrapped line
        // takes several rows, and each starts further into the line.
        let (seq, col) = tile.point_at(row_in_tile, column_in_tile)?;
        Some(Point { seq, col })
    }

    /// Moves the end of the selection being dragged to screen position (`column`, `row`).
    pub(super) fn drag_selection_to(&mut self, areas: &Areas, column: u16, row: u16) {
        let Some(selection) = self.selection.dragged() else {
            return;
        };
        if let Some(head) = self.point_at(selection.tile, areas, column, row) {
            self.selection.drag_to(head);
        }
    }

    /// The mouse moved to screen position (`column`, `row`) with the button held. Held past an
    /// edge, the main loop scrolls the tile on (see `drag_scroll`).
    pub(super) fn drag(&mut self, areas: &Areas, column: u16, row: u16) {
        if self.selection.get().is_some() {
            self.selection.drag_at = Some((column, row));
            self.drag_selection_to(areas, column, row);
        }
    }

    /// The button was let go at screen position (`column`, `row`): that copies what was
    /// selected. The highlight stays until the next key or click.
    pub(super) fn let_go(&mut self, areas: &Areas, column: u16, row: u16) {
        self.selection.drag_at = None;
        self.drag_selection_to(areas, column, row);
        match self.selection.get() {
            Some(selection) if selection.whole => {}
            Some(selection) if selection.dragged => self.copy_selection(),
            _ => self.selection.clear(),
        }
    }

    /// While the mouse is held on or past an edge of the tile a selection is dragged in, scrolls
    /// that tile a step that way, and the selection's end goes along. Called on every turn of the
    /// main loop, so it goes on while the mouse stands still. Returns whether it scrolled.
    pub(super) fn drag_scroll(&mut self, areas: &Areas) -> bool {
        let (Some(selection), Some((column, row))) = (self.selection.get(), self.selection.drag_at)
        else {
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
            self.selection.drag_steps = 0;
            return false;
        }
        let speed = self.selection.next_speed();
        let (columns, lines) = (H_STEP * speed as usize, u64::from(speed));
        let (height, width) = (areas.tile_height(index), areas.tile_width(index));
        let Some(mut tile) = self.tile_mut(index) else {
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
        let Some(selection) = self.selection.get() else {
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
                let lines =
                    crate::number::count(text.lines().count().max(1) as u64, "line", "lines");
                let key = clipboard::terminal_selection_key();
                self.info(match via {
                    clipboard::Via::Program(program) => {
                        format!("copied {lines} to the clipboard ({program})")
                    }
                    // Nothing says whether the terminal did it: say what to do if not.
                    clipboard::Via::Terminal => format!(
                        "asked the terminal to copy {lines} (nothing there? {key}+drag selects with the terminal)"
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
