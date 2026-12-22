//! Drawing the filters box: one row per filter tile of a source, in the order of the tiles,
//! with what it looks for, how many matches it has and whether it is still reading.

use super::list_box::{ListBox, row};
use super::text::{ellipsize_end, thousands};
use crate::app::confirm::Confirm;
use crate::app::{App, BORDER_ROWS};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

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
    /// The box laid out on `screen`: centered over the tiles, as tall as the filters need.
    pub(in crate::app) fn filters_list(&self, screen: Rect) -> ListBox {
        let highlighted = self.overlays.filters_box().map_or(0, |b| b.highlighted);
        let width = screen.width.saturating_sub(4).min(MAX_WIDTH);
        ListBox::place(
            screen,
            width,
            HEADER_ROWS,
            self.filters_in_box(),
            highlighted,
            0,
        )
    }

    pub(super) fn render_filters_box(&self, frame: &mut Frame) {
        let Some(filters_box) = self.overlays.filters_box() else {
            return;
        };
        let Some(source) = self.sources.get(filters_box.source) else {
            return;
        };
        let list = self.filters_list(frame.area());
        let inner_width = usize::from(list.area.width.saturating_sub(BORDER_ROWS));
        let fixed = NUMBER + MATCHES + STATE + GAPS;
        let filter_width = inner_width.saturating_sub(fixed).max(10);
        let columns = |cells: [&str; 4]| {
            let [number, filter, matches, state] = cells;
            format!(
                "{number:>NUMBER$} {:<filter_width$} {matches:>MATCHES$} {}",
                ellipsize_end(filter, filter_width),
                ellipsize_end(state, STATE),
            )
        };

        let header = vec![Line::from(columns(["#", "filter", "matches", "reads"])).dark_gray()];
        let mut lines = Vec::new();
        let filters = &source.tiles()[1..];
        if filters.is_empty() {
            lines.push(Line::from("no filters yet · a adds one").dark_gray());
        }
        for (index, tile) in filters.iter().enumerate() {
            let label = tile
                .filter()
                .map(|filter| filter.label())
                .unwrap_or_default();
            let matches = tile
                .matches()
                .map(|n| thousands(n as u64))
                .unwrap_or_default();
            let line = Line::from(columns([
                &(index + 1).to_string(),
                &label,
                &matches,
                tile.filter_state().unwrap_or_default(),
            ]));
            let highlighted = index == filters_box.highlighted;
            lines.push(row(
                line,
                highlighted,
                highlighted && self.is_pending(Confirm::CloseFilter(index)),
            ));
        }

        let title = format!(" Filters · {} ", self.name_of(source));
        let keys = " ↑/↓ select · Enter focus · a add · e change · d d close · J/K move · q close ";
        list.render(frame, title, keys, header, lines);
    }
}
