//! Resizing tiles, in a source tab and on the overview: dragging the line between two tiles
//! with the mouse (where two lines cross, both at once; a double click evens it out again), `+` / `-` on the selected tile and `=`,
//! and the highlight on the line under the mouse. The sizes themselves are kept in
//! `split::Split` for a source tab and in `grid::Grid` for the overview.

use crate::app::ui::style;
use crate::app::{App, Areas};
use crate::split::Border;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Frame;
use ratatui::layout::Position;
use ratatui::style::Style;
use std::time::{Duration, Instant};

/// Two presses on the same line within this time are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// What the mouse is doing with the lines between tiles. Where a line across and a line down
/// meet, the mouse holds both: one or two lines, never two that run the same way.
#[derive(Default)]
pub(super) struct Resize {
    /// The lines under the mouse, drawn highlighted.
    hover: Vec<Border>,
    /// The lines being dragged, and how far the mouse grabbed each from where it is (a drag
    /// keeps that distance, so a line does not jump to the pointer).
    drag: Vec<(Border, i32)>,
    /// The last press on lines, to notice a double click.
    last_press: Option<(Vec<Border>, Instant)>,
}

impl App {
    /// `+`, `-` and `=` in a source tab. Returns whether the key was one of them.
    pub(super) fn on_resize_key(&mut self, key: KeyEvent, areas: &Areas) -> bool {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return false;
        }
        let grow = match key.code {
            KeyCode::Char('+') => true,
            KeyCode::Char('-') => false,
            KeyCode::Char('=') => {
                match self.current_source_mut() {
                    Some(source) => source.split_mut().even(),
                    None => self.grid.even(),
                }
                self.info("tiles evened out");
                return true;
            }
            _ => return false,
        };
        let Some(source) = self.current_source_mut() else {
            let count = self.sources.len();
            if count < 2 {
                self.error("nothing to resize: the overview has one tile");
            } else if !self.grid.resize(self.selected, grow, areas.body, count) {
                self.error(if grow {
                    "this tile can't get bigger: make another one smaller first"
                } else {
                    "this tile can't get smaller"
                });
            }
            return true;
        };
        let (focus, count) = (source.focus(), source.tiles().len());
        if count < 2 {
            self.error("no filter tiles to resize: open one with & first");
        } else if !source.split_mut().resize(focus, grow, areas.body, count) {
            self.error(if grow {
                "this tile can't get bigger: make another one smaller first"
            } else {
                "this tile can't get smaller"
            });
        }
        true
    }

    /// The mouse on the lines between tiles. Returns `None` if the event is not theirs, so it
    /// goes on to the tiles; otherwise whether the screen needs drawing again. A mouse that
    /// merely moves only needs that when the highlighted line changes.
    pub(super) fn on_border_mouse(&mut self, mouse: MouseEvent, areas: &Areas) -> Option<bool> {
        let position = Position::new(mouse.column, mouse.row);
        let mut at: Vec<Border> = Vec::new();
        for &(border, rect) in &areas.borders {
            let same_way = |b: &Border| b.is_horizontal() == border.is_horizontal();
            if rect.contains(position) && !at.iter().any(same_way) {
                at.push(border);
            }
        }
        // Where the mouse is, along the axis a line moves on.
        let along = |border: Border| {
            if border.is_horizontal() {
                i32::from(mouse.row)
            } else {
                i32::from(mouse.column)
            }
        };

        match mouse.kind {
            MouseEventKind::Moved => {
                let changed = self.resize.hover != at;
                self.resize.hover = at;
                Some(changed)
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if at.is_empty() {
                    return None;
                }
                self.selection.clear();
                let now = Instant::now();
                let double = self.resize.last_press.as_ref().is_some_and(|(last, when)| {
                    *last == at && now.duration_since(*when) < DOUBLE_CLICK
                });
                if double {
                    for &border in &at {
                        self.even_border(border);
                    }
                    self.resize.last_press = None;
                    self.resize.drag.clear();
                } else {
                    self.resize.drag = at
                        .iter()
                        .map(|&border| {
                            let now_at = self.border_position(border, areas);
                            (border, i32::from(now_at) - along(border))
                        })
                        .collect();
                    self.resize.last_press = Some((at, now));
                }
                Some(true)
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.resize.drag.is_empty() {
                    return None;
                }
                for (border, offset) in self.resize.drag.clone() {
                    let to = u16::try_from((along(border) + offset).max(0)).unwrap_or(u16::MAX);
                    self.drag_border(border, areas, to);
                }
                Some(true)
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.resize.drag.is_empty() {
                    return None;
                }
                self.resize.drag.clear();
                self.resize.hover = at;
                Some(true)
            }
            _ => None,
        }
    }

    /// Where `border` is now, in the open tab (see `Split::position` and `Grid::position`).
    fn border_position(&self, border: Border, areas: &Areas) -> u16 {
        match self.current_source() {
            Some(source) => source
                .split()
                .position(border, areas.body, source.tiles().len()),
            None => self.grid.position(border, areas.body, self.sources.len()),
        }
    }

    /// Moves `border` of the open tab to `to`.
    fn drag_border(&mut self, border: Border, areas: &Areas, to: u16) {
        let count = self.sources.len();
        match self.current_source_mut() {
            Some(source) => {
                let tiles = source.tiles().len();
                source.split_mut().drag(border, areas.body, tiles, to);
            }
            None => self.grid.drag(border, areas.body, count, to),
        }
    }

    /// A double click on `border` of the open tab.
    fn even_border(&mut self, border: Border) {
        match self.current_source_mut() {
            Some(source) => source.split_mut().even_border(border),
            None => self.grid.even_border(border),
        }
    }

    /// The lines under the mouse, or being dragged.
    pub(super) fn resize_lines(&self) -> Vec<Border> {
        if self.resize.drag.is_empty() {
            self.resize.hover.clone()
        } else {
            self.resize.drag.iter().map(|&(border, _)| border).collect()
        }
    }

    /// Draws the lines under the mouse (or the ones being dragged) highlighted, so it is clear
    /// that it can be grabbed. Only the frame characters change, not the titles on them.
    pub(super) fn paint_border(&self, frame: &mut Frame, areas: &Areas) {
        let lines = self.resize_lines();
        // Without color: a bright line (bold, and not the dim of an unselected tile's border),
        // as the blue one is with color. Reverse video would turn the line into a bar.
        let style = if self.no_color {
            Style::new().bold().not_dim()
        } else {
            style::GRABBED_LINE
        };
        let buffer = frame.buffer_mut();
        let rects = areas
            .borders
            .iter()
            .filter(|(border, _)| lines.contains(border))
            .map(|&(_, rect)| rect);
        for rect in rects {
            for y in rect.top()..rect.bottom() {
                for x in rect.left()..rect.right() {
                    let Some(cell) = buffer.cell_mut((x, y)) else {
                        continue;
                    };
                    if cell.symbol().chars().next().is_some_and(is_frame_char) {
                        cell.set_style(style);
                    }
                }
            }
        }
    }
}

/// A character of a tile's frame: its thin lines and corners. Not the heavy `┃` `━` of a
/// scrollbar, which sits on the frame but belongs to the tile.
fn is_frame_char(c: char) -> bool {
    matches!(c, '─' | '│' | '┌' | '┐' | '└' | '┘')
}
