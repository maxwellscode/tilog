//! Drawing the markers box (`:markers`) as a line of time, like the graph of `git log`: one
//! `o` per marker, the latest moment at the top, and between two markers the time from one to
//! the next (how long that phase of the rollout took). Above a marker set live, `now` says how
//! long the phase that is on has been going.
//!
//! ```text
//!  ●  now      20:09:12 UTC
//!  │           31s
//!  o  #verify  20:08:41 UTC
//!  │           6s
//!  o  #deploy  20:08:35 UTC
//!  │
//!  ○
//! ```

use super::list_box::{self, ListBox};
use super::text::ellipsize_end;
use crate::app::confirm::Confirm;
use crate::app::{App, BORDER_ROWS};
use crate::tile::span_text;
use crate::timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

/// The keys, in the bottom border.
const KEYS: &str = " Enter jump · a add · s stats · d d remove · D D remove all · q close ";
/// The widest a name is shown (a name has at most 20 characters).
const NAME: usize = 20;

impl App {
    /// The lines of the box: each marker's row (with its row number), and between two the line
    /// that joins them, with the time between them. `now` comes first when the latest marker
    /// was set live (one at a time of last week's log would be days from it).
    pub(in crate::app) fn markers_box_lines(&self) -> Vec<(Option<usize>, String)> {
        let now = timestamp::now_ms();
        let order = self.markers.in_box_order();
        let live = order
            .first()
            .map(|&index| &self.markers[index])
            .filter(|marker| marker.now.is_some());
        // How long ago each was set needs no column: the joining lines from `now` add up to it.
        let now_cells = live.map(|_| ["now".to_string(), self.clock.show(now)]);
        let cells: Vec<[String; 2]> = order
            .iter()
            .map(|&index| {
                let marker = &self.markers[index];
                [
                    format!("#{}", ellipsize_end(&marker.name, NAME)),
                    match self.marker_here(marker) {
                        Some(here) => format!("{}  {here}", self.marker_time(marker)),
                        None => self.marker_time(marker),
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
        let name_width = width(0);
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
        if let (Some([name, time]), Some(latest)) = (&now_cells, live) {
            lines.push((None, format!("●  {name:<name_width$}  {time}")));
            lines.push((None, gap_line(now, latest.at.resolve(now))));
        }
        for (row, [name, time]) in cells.iter().enumerate() {
            let line = format!("o  {name:<name_width$}  {time}");
            lines.push((Some(row), line.trim_end().to_string()));
            // The time from the next older marker to this one.
            if let Some(&older) = order.get(row + 1) {
                let (newer, older) = (&self.markers[order[row]], &self.markers[older]);
                lines.push((None, gap_line(newer.at.resolve(now), older.at.resolve(now))));
            }
        }
        // The line of time goes on into the past: an open circle closes it, as `now` opens it.
        lines.push((None, "│".to_string()));
        lines.push((None, "○".to_string()));
        lines
    }

    /// The box laid out on `screen` for `lines` (from [`App::markers_box_lines`]): centered over
    /// the tiles, as wide as its lines and keys need, scrolled to the highlighted marker.
    pub(in crate::app) fn markers_list(
        &self,
        screen: Rect,
        lines: &[(Option<usize>, String)],
    ) -> ListBox {
        let widest = lines
            .iter()
            .map(|(_, line)| line.chars().count())
            .chain([KEYS.chars().count(), " Markers ".len()])
            .max()
            .unwrap_or(0);
        let width = u16::try_from(widest + 2)
            .unwrap_or(u16::MAX)
            .saturating_add(BORDER_ROWS);
        let highlighted = self.overlays.markers_box().map_or(0, |b| b.highlighted);
        let line = lines
            .iter()
            .position(|(row, _)| *row == Some(highlighted))
            .unwrap_or(0);
        ListBox::place(screen, width, 0, lines.len(), line, 0)
    }

    pub(super) fn render_markers_box(&self, frame: &mut Frame) {
        let Some(markers_box) = self.overlays.markers_box() else {
            return;
        };
        let lines = self.markers_box_lines();
        let list = self.markers_list(frame.area(), &lines);
        let mut text = Vec::new();
        for (row, line) in lines {
            let Some(row) = row else {
                text.push(Line::from(format!(" {line}")).dark_gray());
                continue;
            };
            let line = Line::from(format!(" {line}"));
            let removing = self.is_pending(Confirm::RemoveAllMarkers)
                || self.is_pending(Confirm::RemoveMarker(row));
            text.push(list_box::row(
                line,
                row == markers_box.highlighted,
                removing,
            ));
        }
        list.render(frame, " Markers ".to_string(), KEYS, Vec::new(), text);
    }
}
