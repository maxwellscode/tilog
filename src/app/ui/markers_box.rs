//! Drawing the markers box (`:markers`): one row per marker with its name, its time and how
//! long ago it was set, in the order they were set (the phases of a rollout, one after another).

use super::style;
use super::text::ellipsize_end;
use crate::app::marker::Removing;
use crate::app::{App, BORDER_ROWS};
use crate::timestamp;
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

/// Rows above the first marker: the column names.
const HEADER_ROWS: u16 = 1;
/// The keys, in the bottom border.
const KEYS: &str = " Enter jump · s count from it · d d remove · D D remove all · q close ";
/// The widest a name is shown (a name has at most 20 characters).
const NAME: usize = 20;

impl App {
    /// The rows of the box, as text: the header first.
    fn markers_box_rows(&self) -> Vec<String> {
        let now = timestamp::now_ms();
        let cells: Vec<[String; 3]> = self
            .markers
            .iter()
            .map(|marker| {
                let age = Self::marker_age(marker, now);
                [
                    format!("#{}", ellipsize_end(&marker.name, NAME)),
                    self.marker_time(marker),
                    if age.is_empty() {
                        String::new()
                    } else {
                        format!("{age} ago")
                    },
                ]
            })
            .collect();
        let width = |column: usize, header: &str| {
            cells
                .iter()
                .map(|row| row[column].chars().count())
                .chain([header.len()])
                .max()
                .unwrap_or(0)
        };
        let (name, time) = (width(0, "marker"), width(1, "time"));
        let row = |cells: [&str; 3]| {
            let [n, t, a] = cells;
            format!("{n:<name$}  {t:<time$}  {a}")
                .trim_end()
                .to_string()
        };
        std::iter::once(row(["marker", "time", "set"]))
            .chain(cells.iter().map(|c| row([&c[0], &c[1], &c[2]])))
            .collect()
    }

    /// Where the box is: centered over the tiles, as wide as its rows and keys need.
    pub(in crate::app) fn markers_box_area(&self, screen: Rect) -> Rect {
        let room = Rect::new(
            screen.x,
            screen.y + 1,
            screen.width,
            screen.height.saturating_sub(2),
        );
        let widest = self
            .markers_box_rows()
            .iter()
            .map(|row| row.chars().count())
            .chain([KEYS.chars().count(), " Markers ".len()])
            .max()
            .unwrap_or(0);
        let width = u16::try_from(widest + 2)
            .unwrap_or(u16::MAX)
            .saturating_add(BORDER_ROWS)
            .min(room.width);
        let rows = u16::try_from(self.markers.len()).unwrap_or(u16::MAX);
        let height = (rows + HEADER_ROWS + BORDER_ROWS).min(room.height);
        Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        )
    }

    /// How many markers fit, and the first one shown: the list scrolls to keep the highlighted
    /// row visible.
    fn markers_box_window(&self, area: Rect) -> (usize, usize) {
        let visible = usize::from(area.height.saturating_sub(BORDER_ROWS + HEADER_ROWS)).max(1);
        let highlighted = self.markers_box.as_ref().map_or(0, |b| b.highlighted);
        (visible, (highlighted + 1).saturating_sub(visible))
    }

    /// The marker in the row at `at`, if a marker's row is there.
    pub(in crate::app) fn markers_box_row_at(&self, screen: Rect, at: Position) -> Option<usize> {
        let area = self.markers_box_area(screen);
        let first = area.y + 1 + HEADER_ROWS;
        let inside = at.x > area.x && at.x + 1 < area.right();
        if !inside || at.y < first || at.y + 1 >= area.bottom() {
            return None;
        }
        let (_, offset) = self.markers_box_window(area);
        let index = offset + usize::from(at.y - first);
        (index < self.markers.len()).then_some(index)
    }

    pub(super) fn render_markers_box(&self, frame: &mut Frame) {
        let Some(markers_box) = &self.markers_box else {
            return;
        };
        let area = self.markers_box_area(frame.area());
        let rows = self.markers_box_rows();
        let mut text = vec![Line::from(format!(" {}", rows[0])).dark_gray()];
        let (visible, offset) = self.markers_box_window(area);
        for (index, row) in rows.iter().enumerate().skip(1 + offset).take(visible) {
            let index = index - 1;
            let width = usize::from(area.width.saturating_sub(BORDER_ROWS));
            let line = Line::from(format!(" {row:<width$}", width = width - 1));
            let removing = match markers_box.removing {
                Some(Removing::All) => true,
                Some(Removing::One(row)) => row == index,
                None => false,
            };
            text.push(if removing {
                line.style(style::CLOSING_ROW)
            } else if index == markers_box.highlighted {
                line.style(style::SELECTED_ROW)
            } else {
                line
            });
        }
        let block = Block::bordered()
            .title(" Markers ")
            .title_bottom(Line::from(KEYS).dark_gray())
            .border_style(Style::new().cyan());
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(text).block(block), area);
    }
}
