//! Drawing the filters box: one row per filter tile of a source, in the order of the tiles,
//! with what it looks for, how many matches it has and whether it is still reading.

use super::style;
use super::text::{ellipsize_end, thousands};
use crate::app::{App, BORDER_ROWS};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

/// The widest the box gets.
const MAX_WIDTH: u16 = 110;
/// Rows above the first filter: the column names.
const HEADER_ROWS: u16 = 1;
/// Widths of the columns other than the filter, which gets what is left.
const NUMBER: usize = 2;
const MATCHES: usize = 11;
const STATE: usize = 18;
/// The spaces between the columns.
const GAPS: usize = 3;

impl App {
    /// Where the box is: centered over the tiles, leaving the tab bar and the status line
    /// (which holds the prompt that `a` and `e` open) uncovered.
    pub(in crate::app) fn filters_box_area(&self, screen: Rect) -> Rect {
        let room = Rect::new(
            screen.x,
            screen.y + 1,
            screen.width,
            screen.height.saturating_sub(2),
        );
        let rows = u16::try_from(self.filters_in_box().max(1)).unwrap_or(u16::MAX);
        let width = room.width.saturating_sub(4).min(MAX_WIDTH);
        let height = (rows + HEADER_ROWS + BORDER_ROWS).min(room.height);
        Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        )
    }

    /// How many filters fit, and the first one shown: the list scrolls to keep the highlighted
    /// row visible.
    fn filters_box_window(&self, area: Rect) -> (usize, usize) {
        let visible = usize::from(area.height.saturating_sub(BORDER_ROWS + HEADER_ROWS)).max(1);
        let highlighted = self.filters_box.as_ref().map_or(0, |b| b.highlighted);
        (visible, (highlighted + 1).saturating_sub(visible))
    }

    /// The row (a filter tile, counted from 0) at `at`, if a filter's row is there.
    pub(in crate::app) fn filters_box_row_at(&self, screen: Rect, at: Position) -> Option<usize> {
        let area = self.filters_box_area(screen);
        let first = area.y + 1 + HEADER_ROWS;
        let inside = at.x > area.x && at.x + 1 < area.right();
        if !inside || at.y < first || at.y + 1 >= area.bottom() {
            return None;
        }
        let (_, offset) = self.filters_box_window(area);
        let index = offset + usize::from(at.y - first);
        (index < self.filters_in_box()).then_some(index)
    }

    pub(super) fn render_filters_box(&self, frame: &mut Frame) {
        let Some(filters_box) = &self.filters_box else {
            return;
        };
        let Some(source) = self.sources.get(filters_box.source) else {
            return;
        };
        let area = self.filters_box_area(frame.area());
        let inner_width = usize::from(area.width.saturating_sub(BORDER_ROWS));
        let fixed = NUMBER + MATCHES + STATE + GAPS;
        let filter_width = inner_width.saturating_sub(fixed).max(10);
        let row = |cells: [&str; 4]| {
            let [number, filter, matches, state] = cells;
            format!(
                "{number:>NUMBER$} {:<filter_width$} {matches:>MATCHES$} {}",
                ellipsize_end(filter, filter_width),
                ellipsize_end(state, STATE),
            )
        };

        let mut text = vec![Line::from(row(["#", "filter", "matches", "reads"])).dark_gray()];
        let filters = &source.tiles()[1..];
        if filters.is_empty() {
            text.push(Line::from("no filters yet · a adds one").dark_gray());
        }
        let (visible, offset) = self.filters_box_window(area);
        for (index, tile) in filters.iter().enumerate().skip(offset).take(visible) {
            let label = tile
                .filter()
                .map(|filter| filter.label())
                .unwrap_or_default();
            let matches = tile
                .matches()
                .map(|n| thousands(n as u64))
                .unwrap_or_default();
            let line = Line::from(row([
                &(index + 1).to_string(),
                &label,
                &matches,
                tile.filter_state().unwrap_or_default(),
            ]));
            let closing = filters_box.closing == Some(index);
            text.push(if index == filters_box.highlighted {
                line.style(if closing {
                    style::CLOSING_ROW
                } else {
                    style::SELECTED_ROW
                })
            } else {
                line
            });
        }

        let title = format!(" Filters · {} ", self.name_of(source));
        let keys = " ↑/↓ select · Enter focus · a add · e change · d d close · J/K move · q close ";
        let block = Block::bordered()
            .title(title)
            .title_bottom(Line::from(keys).dark_gray())
            .border_style(Style::new().cyan());
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(text).block(block), area);
    }
}
