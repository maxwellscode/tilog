//! Resizing tiles, in a source tab and on the overview: dragging the line between two tiles
//! with the mouse (a double click evens it out again), `+` / `-` on the selected tile and `=`,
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

/// What the mouse is doing with the lines between tiles.
#[derive(Default)]
pub(super) struct Resize {
    /// The line under the mouse, drawn highlighted.
    hover: Option<Border>,
    /// The line being dragged, and how far the mouse grabbed it from where it is (a drag
    /// keeps that distance, so the line does not jump to the pointer).
    drag: Option<(Border, i32)>,
    /// The last press on a line, to notice a double click.
    last_press: Option<(Border, Instant)>,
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
        let at = areas
            .borders
            .iter()
            .find(|(_, rect)| rect.contains(Position::new(mouse.column, mouse.row)))
            .map(|&(border, _)| border);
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
                let border = at?;
                self.selection = None;
                let now = Instant::now();
                let double = self.resize.last_press.is_some_and(|(last, when)| {
                    last == border && now.duration_since(when) < DOUBLE_CLICK
                });
                if double {
                    self.even_border(border);
                    self.resize.last_press = None;
                    self.resize.drag = None;
                } else {
                    let now_at = self.border_position(border, areas);
                    self.resize.drag = Some((border, i32::from(now_at) - along(border)));
                    self.resize.last_press = Some((border, now));
                }
                Some(true)
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let (border, offset) = self.resize.drag?;
                let to = u16::try_from((along(border) + offset).max(0)).unwrap_or(u16::MAX);
                self.drag_border(border, areas, to);
                Some(true)
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.resize.drag.take()?;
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

    /// Draws the line under the mouse (or the one being dragged) highlighted, so it is clear
    /// that it can be grabbed. Only the frame characters change, not the titles on them.
    pub(super) fn paint_border(&self, frame: &mut Frame, areas: &Areas) {
        let Some(border) = self
            .resize
            .drag
            .map(|(border, _)| border)
            .or(self.resize.hover)
        else {
            return;
        };
        let Some(&(_, rect)) = areas.borders.iter().find(|(b, _)| *b == border) else {
            return;
        };
        // Without color, reverse video shows it as clearly.
        let style = if self.no_color {
            Style::new().reversed()
        } else {
            style::GRABBED_LINE
        };
        let buffer = frame.buffer_mut();
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                let Some(cell) = buffer.cell_mut((x, y)) else {
                    continue;
                };
                let Some(c) = cell.symbol().chars().next().filter(|&c| is_frame_char(c)) else {
                    continue;
                };
                // Dashed, so it reads as a line to grab rather than as a selected frame.
                if let Some(dashed) = dashed(c) {
                    cell.set_char(dashed);
                }
                cell.set_style(style);
            }
        }
    }
}

/// The dashed form of a frame's straight line; corners and the scrollbars' heavy lines stay.
fn dashed(c: char) -> Option<char> {
    match c {
        '─' => Some('╌'),
        '│' => Some('╎'),
        _ => None,
    }
}

/// A character of a tile's frame: its thin lines and corners. Not the heavy `┃` `━` of a
/// scrollbar, which sits on the frame but belongs to the tile.
fn is_frame_char(c: char) -> bool {
    matches!(c, '─' | '│' | '┌' | '┐' | '└' | '┘')
}
