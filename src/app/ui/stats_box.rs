//! Drawing the log volume box (`Ctrl+G`, `:stats`): per tile its lines, their bytes, the time
//! they span, and its share of the lines as a bar, like `git show --stat`. In a source tab the
//! share is of the main tile's lines (how much of the log a filter's lines are); on the overview,
//! of all sources together.

use super::style;
use super::text::{ellipsize_end, thousands};
use crate::app::stats::StatsRow;
use crate::app::{App, BORDER_ROWS};
use crate::tile::{bytes_text, span_text};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

/// The widest the box gets.
const MAX_WIDTH: u16 = 110;
/// Rows that are not tiles: the column names.
const HEADER_ROWS: u16 = 1;
/// Widths of the columns other than the tile, which gets what is left.
const LINES: usize = 11;
const SIZE: usize = 9;
const SPAN: usize = 8;
const SHARE: usize = 5;
const BAR: usize = 24;
const NOTE: usize = 12;
/// The spaces between the columns.
const GAPS: usize = 6;
/// A bar's last cell, by eighths filled.
const EIGHTHS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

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
        let height = (rows + HEADER_ROWS + BORDER_ROWS).min(room.height);
        let area = Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        );

        let inner_width = usize::from(area.width.saturating_sub(BORDER_ROWS));
        let fixed = LINES + SIZE + SPAN + SHARE + BAR + NOTE + GAPS;
        let tile_width = inner_width.saturating_sub(fixed).max(8);
        let row = |cells: [&str; 5]| {
            let [tile, lines, size, span, share] = cells;
            format!(
                "{:<tile_width$} {lines:>LINES$} {size:>SIZE$} {span:>SPAN$} {share:>SHARE$}",
                ellipsize_end(tile, tile_width),
            )
        };

        // What the shares are of: the main tile in a tab, all sources on the overview.
        let whole = match stats_box.scope {
            Some(_) => stats_box.rows.first().map_or(0, |row| row.stats.lines),
            None => stats_box.rows.iter().map(|row| row.stats.lines).sum(),
        };
        let header = row(["tile", "lines", "size", "time", "share"]);
        let mut text = vec![Line::from(header).dark_gray()];
        for (index, stats_row) in stats_box.rows.iter().enumerate() {
            let cells = cells(stats_row, whole);
            let [tile, lines, size, span, share, note] = cells.each_ref().map(String::as_str);
            let bar = bar(stats_row.stats.lines, whole);
            // In a tab the main tile is the whole the others are measured against: a gray bar.
            let bar_style = if stats_box.scope.is_some() && index == 0 {
                Style::new().dark_gray()
            } else {
                Style::new().cyan()
            };
            let mut line = Line::from(vec![
                Span::raw(row([tile, lines, size, span, share])),
                Span::raw(" "),
                Span::styled(format!("{bar:<BAR$}"), bar_style),
                Span::raw(format!(" {note}")),
            ]);
            if stats_row.selected {
                line = line.style(style::SELECTED_ROW);
            }
            text.push(line);
        }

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

/// A row's cells: `&CacheWarmup  61  5.1 KiB  10m  9%`, and the note.
fn cells(row: &StatsRow, whole: u64) -> [String; 6] {
    let stats = &row.stats;
    let span = if stats.span_ms > 0 {
        span_text(stats.span_ms)
    } else {
        String::new()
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
        share_text(stats.lines, whole),
        note.to_string(),
    ]
}

/// `9%`, `<1%` for a share too small to round to one, nothing without a whole.
fn share_text(part: u64, whole: u64) -> String {
    if whole == 0 {
        return String::new();
    }
    let percent = (part as f64 * 100.0 / whole as f64).min(100.0);
    if part > 0 && percent < 0.5 {
        "<1%".to_string()
    } else {
        format!("{percent:.0}%")
    }
}

/// `part` of `whole` as a bar `BAR` cells long at most, to an eighth of a cell.
fn bar(part: u64, whole: u64) -> String {
    if whole == 0 {
        return String::new();
    }
    let eighths = (part.min(whole) as f64 / whole as f64 * (BAR * 8) as f64).round() as usize;
    // Some lines, however few, show as a sliver, not as none.
    let eighths = if part > 0 { eighths.max(1) } else { 0 };
    let mut bar = "█".repeat(eighths / 8);
    if !eighths.is_multiple_of(8) {
        bar.push(EIGHTHS[eighths % 8]);
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_are_rounded_percentages_and_bars_to_an_eighth() {
        assert_eq!(share_text(50, 200), "25%");
        assert_eq!(share_text(1, 1000), "<1%");
        assert_eq!(share_text(0, 1000), "0%");
        assert_eq!(
            share_text(300, 200),
            "100%",
            "a filter over more than is loaded"
        );
        assert_eq!(share_text(5, 0), "");
        assert_eq!(bar(200, 200).chars().count(), BAR);
        assert_eq!(bar(50, 200), "██████");
        assert_eq!(bar(1, 96), "▎", "1/96 of 24 cells: two eighths of one");
        assert_eq!(bar(1, 100_000), "▏", "a few lines still show");
        assert_eq!(bar(0, 200), "");
    }
}
