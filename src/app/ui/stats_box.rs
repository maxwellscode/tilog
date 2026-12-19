//! Drawing the log volume box (`Ctrl+G`, `:stats`): per tile its lines and bytes, the time they
//! span, and how much that is per minute and per day.

use super::text::{ellipsize_end, thousands};
use crate::app::stats::StatsRow;
use crate::app::{App, BORDER_ROWS};
use crate::tile::{bytes_text, span_text};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

/// The widest the box gets.
const MAX_WIDTH: u16 = 110;
/// Rows that are not tiles: the column names.
const HEADER_ROWS: u16 = 1;
/// Lines under the rows: a blank one and what the numbers mean.
const FOOTER_ROWS: u16 = 2;
/// Widths of the columns other than the tile, which gets what is left.
const LINES: usize = 11;
const SIZE: usize = 9;
const SPAN: usize = 8;
const PER_MINUTE: usize = 10;
const PER_DAY: usize = 10;
const NOTE: usize = 12;
/// The spaces between the columns.
const GAPS: usize = 6;

const MINUTE_MS: f64 = 60_000.0;
const DAY_MS: f64 = 86_400_000.0;

impl App {
    pub(super) fn render_stats_box(&self, frame: &mut Frame) {
        let Some(stats_box) = &self.stats_box else {
            return;
        };
        let screen = frame.area();
        // Centered over the tiles; the tab bar and the status line stay uncovered.
        let room = Rect::new(
            screen.x,
            screen.y + 1,
            screen.width,
            screen.height.saturating_sub(2),
        );
        let rows = u16::try_from(stats_box.rows.len()).unwrap_or(u16::MAX);
        let width = room.width.saturating_sub(4).min(MAX_WIDTH);
        let height = (rows + HEADER_ROWS + FOOTER_ROWS + BORDER_ROWS).min(room.height);
        let area = Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        );

        let inner_width = usize::from(area.width.saturating_sub(BORDER_ROWS));
        let fixed = LINES + SIZE + SPAN + PER_MINUTE + PER_DAY + NOTE + GAPS;
        let tile_width = inner_width.saturating_sub(fixed).max(8);
        let row = |cells: [&str; 7]| {
            let [tile, lines, size, span, minute, day, note] = cells;
            format!(
                "{:<tile_width$} {lines:>LINES$} {size:>SIZE$} {span:>SPAN$} {minute:>PER_MINUTE$} {day:>PER_DAY$} {note}",
                ellipsize_end(tile, tile_width),
            )
        };

        let mut text = vec![
            Line::from(row([
                "tile", "lines", "size", "time", "per min", "per day", "",
            ]))
            .dark_gray(),
        ];
        for stats_row in &stats_box.rows {
            let cells = cells(stats_row);
            let line = Line::from(row(cells.each_ref().map(String::as_str)));
            text.push(if stats_row.selected {
                line.style(Style::new().bold())
            } else {
                line
            });
        }
        text.push(Line::default());
        text.push(
            Line::from(
                "bytes as in the log file, over the times in the lines; a line without one counts with the line above",
            )
            .dark_gray(),
        );

        let window = match stats_box.last_ms {
            Some(ms) => format!("last {}", span_text(ms)),
            None => "all lines".to_string(),
        };
        let title = match &stats_box.scope {
            Some(source) => format!(" Log volume · {source} · {window} "),
            None => format!(" Log volume · every source · {window} "),
        };
        let block = Block::bordered()
            .title(title)
            .title_bottom(Line::from(" r count again · q close ").dark_gray())
            .border_style(Style::new().cyan());
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(text).block(block), area);
    }
}

/// A row's cells: `&CacheWarmup  61  5.1 KiB  10m  525 B  738 KiB`.
fn cells(row: &StatsRow) -> [String; 7] {
    let stats = &row.stats;
    let (span, minute, day) = match stats.bytes_per_ms() {
        Some(rate) => (
            span_text(stats.span_ms),
            bytes_text(rate * MINUTE_MS),
            bytes_text(rate * DAY_MS),
        ),
        None => Default::default(),
    };
    let note = if stats.scanning {
        "scanning: r"
    } else if stats.partial {
        "loaded part"
    } else if stats.lines > 0 && stats.span_ms == 0 {
        "no times"
    } else {
        ""
    };
    [
        row.label.clone(),
        thousands(stats.lines),
        bytes_text(stats.bytes as f64),
        span,
        minute,
        day,
        note.to_string(),
    ]
}
