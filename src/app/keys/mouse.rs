//! The mouse: clicking tabs and windows, the wheel, dragging to select text.

use crate::app::{App, Areas, H_STEP, WHEEL_LINES};
use crate::select::Selection;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

impl App {
    /// Returns whether the screen needs drawing again.
    pub(in crate::app) fn on_mouse(&mut self, mouse: MouseEvent, areas: &Areas) -> bool {
        self.select_open_tab();
        if self.show_help {
            let down = match mouse.kind {
                MouseEventKind::ScrollDown => true,
                MouseEventKind::ScrollUp => false,
                _ => return false,
            };
            self.scroll_help(down, WHEEL_LINES as usize, areas);
            return true;
        }
        if self.stats_box.is_some() {
            return false;
        }
        if self.errors_box.is_some() {
            if mouse.kind == MouseEventKind::Moved {
                return false;
            }
            self.on_errors_box_mouse(mouse, areas);
            return true;
        }
        if self.filters_box.is_some() {
            if mouse.kind == MouseEventKind::Moved {
                return false;
            }
            self.on_filters_box_mouse(mouse, areas);
            return true;
        }
        if self.sources_box.is_some() {
            // A mouse that only moves changes nothing in the box.
            if mouse.kind == MouseEventKind::Moved {
                return false;
            }
            self.on_sources_box_mouse(mouse, areas);
            return true;
        }
        if self.markers_box.is_some() {
            if mouse.kind == MouseEventKind::Moved {
                return false;
            }
            self.on_markers_box_mouse(mouse, areas);
            return true;
        }
        // The lines between tiles first: a press there resizes instead of selecting text.
        if let Some(redraw) = self.on_border_mouse(mouse, areas) {
            return redraw;
        }
        let position = Position::new(mouse.column, mouse.row);
        let tile_under_mouse = areas.tiles.iter().position(|rect| rect.contains(position));

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.selection = None;
                self.drag_at = None;
                if areas.tabbar.contains(position) {
                    let column = mouse.column - areas.tabbar.x;
                    if self
                        .marker_columns(areas.tabbar.width)
                        .is_some_and(|range| range.contains(&column))
                    {
                        // The time since the newest marker, or the time it is at.
                        self.marker_absolute = !self.marker_absolute;
                    } else if let Some(tab) = self.tab_at(mouse.column, areas.tabbar.width) {
                        self.go_to_tab(tab);
                    }
                } else if let Some(index) = tile_under_mouse {
                    self.select_tile(index);
                    // A double click on a line copies its entry; otherwise a drag from here
                    // selects text.
                    if let Some(point) = self.point_at(index, areas, mouse.column, mouse.row)
                        && !self.press_on_line(index, point.seq)
                    {
                        self.selection = Some(Selection {
                            tile: index,
                            anchor: point,
                            head: point,
                            dragged: false,
                            whole: false,
                        });
                    }
                }
            }
            // Held past an edge, the main loop scrolls the tile on (see `drag_scroll`).
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.selection.is_some() {
                    self.drag_at = Some((mouse.column, mouse.row));
                    self.drag_selection_to(areas, mouse.column, mouse.row);
                }
            }
            // Letting go copies what was selected. The highlight stays until the next key or click.
            MouseEventKind::Up(MouseButton::Left) => {
                self.drag_at = None;
                self.drag_selection_to(areas, mouse.column, mouse.row);
                match self.selection {
                    Some(selection) if selection.whole => {}
                    Some(selection) if selection.dragged => self.copy_selection(),
                    _ => self.selection = None,
                }
            }
            // The wheel scrolls the tile under the pointer, selected or not. Sideways wheels
            // scroll sideways, and so does Shift+wheel for mice without one.
            MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => {
                let Some(index) = tile_under_mouse else {
                    return false;
                };
                let (height, width) = (areas.tile_height(index), areas.tile_width(index));
                let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);

                if let Some(tile) = self.tile_mut(index) {
                    match (mouse.kind, shift) {
                        (MouseEventKind::ScrollUp, false) => tile.scroll_up(height, WHEEL_LINES),
                        (MouseEventKind::ScrollDown, false) => {
                            tile.scroll_down(height, WHEEL_LINES);
                        }
                        (MouseEventKind::ScrollLeft, _) | (MouseEventKind::ScrollUp, true) => {
                            tile.scroll_left(H_STEP);
                        }
                        (MouseEventKind::ScrollRight, _) | (MouseEventKind::ScrollDown, true) => {
                            tile.scroll_right(height, width, H_STEP);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        true
    }
}
