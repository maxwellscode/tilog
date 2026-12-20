//! Drawing the markers box (`:markers`) as a line of time, like the graph of `git log`: one
//! `o` per marker, the latest moment at the top, and between two markers the time from one to
//! the next (how long that phase of the rollout took). Above a marker set live, `now` says how
//! long the phase that is on has been going.
//!
//! ```text
//!  ·  now      20:09:12 UTC
//!  │           31s
//!  o  #verify  20:08:41 UTC  set 31s ago
//!  │           6s
//!  o  #deploy  20:08:35 UTC  set 37s ago
//! ```

use super::style;
use super::text::ellipsize_end;
use crate::app::marker::Removing;
use crate::app::{App, BORDER_ROWS};
use crate::tile::span_text;
use crate::timestamp;
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

/// The keys, in the bottom border.
const KEYS: &str = " Enter jump · s count from it · a add · d d remove · D D remove all · q close ";
/// The widest a name is shown (a name has at most 20 characters).
const NAME: usize = 20;

impl App {
    /// The lines of the box: each marker's row (with its row number), and between two the line
    /// that joins them, with the time between them. `now` comes first when the latest marker
    /// was set live (one at a time of last week's log would be days from it).
    pub(in crate::app) fn markers_box_lines(&self) -> Vec<(Option<usize>, String)> {
        let now = timestamp::now_ms();
        let order = self.markers_in_box_order();
        let live = order
            .first()
            .map(|&index| &self.markers[index])
            .filter(|marker| marker.now.is_some());
        let now_cells = live.map(|_| ["now".to_string(), self.clock.show(now), String::new()]);
        let cells: Vec<[String; 3]> = order
            .iter()
            .map(|&index| {
                let marker = &self.markers[index];
                let age = Self::marker_age(marker, now);
                [
                    format!("#{}", ellipsize_end(&marker.name, NAME)),
                    self.marker_time(marker),
                    if age.is_empty() {
                        String::new()
                    } else {
                        format!("set {age} ago")
                    },
                ]
            })
            .collect();
        let width = |column: usize| {
            cells
                .iter()
                .chain(&now_cells)
                .map(|row| row[column].chars().count())
                .max()
                .unwrap_or(0)
        };
        let (name_width, time_width) = (width(0), width(1));
        let pad = " ".repeat(name_width);
        // Between whole seconds, as the times next to them are shown.
        let gap_line = |newer: i64, older: i64| {
            let gap = (newer.div_euclid(1000) - older.div_euclid(1000)) * 1000;
            let gap = if gap <= 0 {
                "0s".to_string()
            } else {
                span_text(gap)
            };
            format!("│  {pad}  {gap}")
        };
        let mut lines = Vec::new();
        if let (Some([name, time, _]), Some(latest)) = (&now_cells, live) {
            lines.push((None, format!("·  {name:<name_width$}  {time}")));
            lines.push((None, gap_line(now, latest.at.resolve(now))));
        }
        for (row, [name, time, age]) in cells.iter().enumerate() {
            let line = format!("o  {name:<name_width$}  {time:<time_width$}  {age}");
            lines.push((Some(row), line.trim_end().to_string()));
            // The time from the next older marker to this one.
            if let Some(&older) = order.get(row + 1) {
                let (newer, older) = (&self.markers[order[row]], &self.markers[older]);
                lines.push((None, gap_line(newer.at.resolve(now), older.at.resolve(now))));
            }
        }
        lines
    }

    /// Where the box is: centered over the tiles, as wide as its rows and keys need.
    pub(in crate::app) fn markers_box_area(&self, screen: Rect) -> Rect {
        let room = Rect::new(
            screen.x,
            screen.y + 1,
            screen.width,
            screen.height.saturating_sub(2),
        );
        let lines = self.markers_box_lines();
        let widest = lines
            .iter()
            .map(|(_, line)| line.chars().count())
            .chain([KEYS.chars().count(), " Markers ".len()])
            .max()
            .unwrap_or(0);
        let width = u16::try_from(widest + 2)
            .unwrap_or(u16::MAX)
            .saturating_add(BORDER_ROWS)
            .min(room.width);
        let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
        let height = (rows + BORDER_ROWS).min(room.height);
        Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        )
    }

    /// How many lines fit, and the first one shown: the list scrolls to keep the highlighted
    /// marker visible.
    fn markers_box_window(&self, area: Rect) -> (usize, usize) {
        let visible = usize::from(area.height.saturating_sub(BORDER_ROWS)).max(1);
        let highlighted = self.markers_box.as_ref().map_or(0, |b| b.highlighted);
        let line = self
            .markers_box_lines()
            .iter()
            .position(|(row, _)| *row == Some(highlighted))
            .unwrap_or(0);
        (visible, (line + 1).saturating_sub(visible))
    }

    /// The row of the marker at `at`, if a marker's line is there.
    pub(in crate::app) fn markers_box_row_at(&self, screen: Rect, at: Position) -> Option<usize> {
        let area = self.markers_box_area(screen);
        let first = area.y + 1;
        let inside = at.x > area.x && at.x + 1 < area.right();
        if !inside || at.y < first || at.y + 1 >= area.bottom() {
            return None;
        }
        let (_, offset) = self.markers_box_window(area);
        let line = offset + usize::from(at.y - first);
        self.markers_box_lines().get(line).and_then(|(row, _)| *row)
    }

    pub(super) fn render_markers_box(&self, frame: &mut Frame) {
        let Some(markers_box) = &self.markers_box else {
            return;
        };
        let area = self.markers_box_area(frame.area());
        let width = usize::from(area.width.saturating_sub(BORDER_ROWS));
        let (visible, offset) = self.markers_box_window(area);
        let mut text = Vec::new();
        for (row, line) in self
            .markers_box_lines()
            .into_iter()
            .skip(offset)
            .take(visible)
        {
            let Some(row) = row else {
                text.push(Line::from(format!(" {line}")).dark_gray());
                continue;
            };
            let line = Line::from(format!(" {line:<width$}", width = width - 1));
            let removing = match markers_box.removing {
                Some(Removing::All) => true,
                Some(Removing::One(removed)) => removed == row,
                None => false,
            };
            text.push(if removing {
                line.style(style::CLOSING_ROW)
            } else if row == markers_box.highlighted {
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
