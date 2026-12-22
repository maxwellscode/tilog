//! What the boxes that list things to choose from have in common (the sources, filters,
//! markers and errors boxes): where the box goes, which lines of the list are in view, which
//! line the mouse is on, and the frame. Each box only says what its lines are.
//!
//! ```text
//! ┌ Title ────────────────────────┐
//! │ header (column names)         │  `header` rows, never scrolled
//! │ line                          │  the list: it scrolls to keep
//! │ highlighted line              │  the highlighted line in view
//! └ keys ─────────────────────────┘
//! ```

use crate::app::BORDER_ROWS;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

/// A list box laid out on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct ListBox {
    pub area: Rect,
    /// Rows above the list that don't scroll: the column names.
    header: u16,
    /// The first line of the list in view, and how many fit.
    pub top: usize,
    pub visible: usize,
    /// How many lines the list has.
    pub lines: usize,
}

/// What a mouse event in a list box asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum ListMouse {
    /// The wheel: the highlight one line down or up, the list sideways.
    Down,
    Up,
    Left,
    Right,
    /// A click on line `n` of the list.
    Click(usize),
    /// A click outside the box: it closes.
    Outside,
    /// Nothing for the box: a click on its border or header, a move.
    Nothing,
}

impl ListBox {
    /// A box `width` columns wide at most, for `lines` lines under `header` rows, centered over
    /// the tiles of `screen` (the tab bar and the status line, where a prompt the box opens
    /// goes, stay uncovered). It is as tall as its lines need, if there is room; else the list
    /// scrolls. It stays at line `top` while line `highlighted` is in view there.
    pub fn place(
        screen: Rect,
        width: u16,
        header: u16,
        lines: usize,
        highlighted: usize,
        top: usize,
    ) -> Self {
        let room = Rect::new(
            screen.x,
            screen.y + 1,
            screen.width,
            screen.height.saturating_sub(2),
        );
        let wanted = u16::try_from(lines.max(1)).unwrap_or(u16::MAX);
        let height = wanted.saturating_add(header + BORDER_ROWS).min(room.height);
        let width = width.min(room.width);
        let area = Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        );
        let visible = usize::from(height.saturating_sub(header + BORDER_ROWS)).max(1);
        let highlighted = highlighted.min(lines.saturating_sub(1));
        let top = top
            .min(highlighted)
            .max((highlighted + 1).saturating_sub(visible));
        Self {
            area,
            header,
            top,
            visible,
            lines,
        }
    }

    /// A box like `place`'s for a list without a highlight, that only scrolls: from line
    /// `top`, as far as its last line at the bottom of the box.
    pub fn scrolled(screen: Rect, width: u16, header: u16, lines: usize, top: usize) -> Self {
        let mut list = Self::place(screen, width, header, lines, 0, 0);
        list.top = top.min(lines.saturating_sub(list.visible));
        list
    }

    /// The line of the list at `at`, if one is there.
    pub fn line_at(&self, at: Position) -> Option<usize> {
        let first = self.area.y + 1 + self.header;
        let inside = at.x > self.area.x && at.x + 1 < self.area.right();
        if !inside || at.y < first || at.y + 1 >= self.area.bottom() {
            return None;
        }
        let line = self.top + usize::from(at.y - first);
        (line < self.lines).then_some(line)
    }

    /// What `mouse` asks of the box. The wheel with Shift goes sideways, as in a tile.
    pub fn mouse(&self, mouse: MouseEvent) -> ListMouse {
        let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);
        match mouse.kind {
            MouseEventKind::ScrollDown if shift => ListMouse::Right,
            MouseEventKind::ScrollUp if shift => ListMouse::Left,
            MouseEventKind::ScrollDown => ListMouse::Down,
            MouseEventKind::ScrollUp => ListMouse::Up,
            MouseEventKind::ScrollLeft => ListMouse::Left,
            MouseEventKind::ScrollRight => ListMouse::Right,
            MouseEventKind::Down(MouseButton::Left) => {
                let at = Position::new(mouse.column, mouse.row);
                match self.line_at(at) {
                    Some(line) => ListMouse::Click(line),
                    None if !self.area.contains(at) => ListMouse::Outside,
                    None => ListMouse::Nothing,
                }
            }
            _ => ListMouse::Nothing,
        }
    }

    /// Draws the box: `header` rows, then the lines of `lines` that are in view.
    pub fn render(
        &self,
        frame: &mut Frame,
        title: String,
        keys: &str,
        header: Vec<Line<'static>>,
        lines: Vec<Line<'static>>,
    ) {
        // Each line is as wide as the box, so a highlight reaches its right edge.
        let width = usize::from(self.area.width.saturating_sub(BORDER_ROWS));
        let padded = lines.into_iter().map(|mut line| {
            let room = width.saturating_sub(line.width());
            if room > 0 {
                line.push_span(" ".repeat(room));
            }
            line
        });
        let mut text = header;
        text.extend(padded.skip(self.top).take(self.visible));
        let block = Block::bordered()
            .title(title)
            .title_bottom(Line::from(keys.to_string()).dark_gray())
            .border_style(Style::new().cyan());
        frame.render_widget(Clear, self.area);
        frame.render_widget(Paragraph::new(text).block(block), self.area);
    }
}

/// `line` as a row of a list: highlighted, about to be closed (the first `d` of `d d`), or
/// plain.
pub(in crate::app) fn row(line: Line<'static>, highlighted: bool, closing: bool) -> Line<'static> {
    if closing {
        line.style(super::style::CLOSING_ROW)
    } else if highlighted {
        line.style(super::style::SELECTED_ROW)
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0, 0, 100, 30);

    #[test]
    fn it_is_as_tall_as_its_lines_and_centered_over_the_tiles() {
        let list = ListBox::place(SCREEN, 60, 1, 5, 0, 0);
        // 5 lines, a header and the border; the tab bar and status line stay free.
        assert_eq!(list.area, Rect::new(20, 11, 60, 8));
        assert_eq!((list.top, list.visible), (0, 5));
        let wide = ListBox::place(SCREEN, 500, 0, 1, 0, 0);
        assert_eq!(wide.area.width, 100, "no wider than the screen");
    }

    #[test]
    fn the_list_scrolls_only_to_keep_the_highlight_in_view() {
        // 100 lines, 25 fit.
        let at = |highlighted, top| ListBox::place(SCREEN, 60, 1, 100, highlighted, top).top;
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(30, 0), 6, "down: the highlight at the bottom");
        assert_eq!(at(20, 6), 6, "in view: the list stays");
        assert_eq!(at(3, 6), 3, "up: the highlight at the top");
        assert_eq!(at(500, 0), 75, "past the end: the last line");
    }

    #[test]
    fn the_mouse_finds_the_line_under_it() {
        let list = ListBox::place(SCREEN, 60, 1, 100, 30, 0);
        let click = |column, row| {
            list.mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            })
        };
        let first = list.area.y + 2; // under the border and the header
        assert_eq!(click(40, first), ListMouse::Click(list.top));
        assert_eq!(click(40, first + 3), ListMouse::Click(list.top + 3));
        assert_eq!(click(40, list.area.y + 1), ListMouse::Nothing, "the header");
        assert_eq!(click(list.area.x, first), ListMouse::Nothing, "the border");
        assert_eq!(click(5, 5), ListMouse::Outside);
    }

    #[test]
    fn the_wheel_with_shift_goes_sideways() {
        let list = ListBox::place(SCREEN, 60, 1, 100, 0, 0);
        let wheel = |kind, modifiers| {
            list.mouse(MouseEvent {
                kind,
                column: 40,
                row: 15,
                modifiers,
            })
        };
        let (down, up) = (MouseEventKind::ScrollDown, MouseEventKind::ScrollUp);
        assert_eq!(wheel(down, KeyModifiers::NONE), ListMouse::Down);
        assert_eq!(wheel(down, KeyModifiers::SHIFT), ListMouse::Right);
        assert_eq!(wheel(up, KeyModifiers::SHIFT), ListMouse::Left);
    }
}
