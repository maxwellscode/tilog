//! Drawing the log volume box (`Ctrl+G`, `:stats`): per tile its lines, how many of them are
//! errors and warnings, their bytes, the time they span, and its share of the lines as a bar,
//! like `git show --stat`, whose red and orange part are the errors and the warnings. In a source tab the
//! share is of the main tile's lines (how much of the log a filter's lines are); on the overview,
//! of all sources together.

use super::style;
use super::text::{ellipsize_end, thousands};
use crate::app::stats::StatsRow;
use crate::app::{App, BORDER_ROWS};
use crate::tile::{bytes_text, span_text};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

/// The widest the box gets.
const MAX_WIDTH: u16 = 110;
/// Rows that are not tiles: the column names.
const HEADER_ROWS: u16 = 1;
/// Widths of the columns other than the tile, which gets what is left.
const LINES: usize = 11;
const ERRORS: usize = 7;
const WARNS: usize = 7;
const SIZE: usize = 9;
const SPAN: usize = 8;
const SHARE: usize = 5;
const BAR: usize = 24;
const NOTE: usize = 12;
/// The spaces between the columns.
const GAPS: usize = 8;
/// The errors and warnings, in their counts and their part of a bar (fixed colors, see
/// `style`): red `#d70000` and orange `#ff8700`.
const ERROR_COLOR: Color = Color::Indexed(160);
const WARNING_COLOR: Color = Color::Indexed(208);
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
        let fixed = LINES + ERRORS + WARNS + SIZE + SPAN + SHARE + BAR + NOTE + GAPS;
        let tile_width = inner_width.saturating_sub(fixed).max(8);
        // The cells before the bar, the errors and warnings in their colors.
        let counted = |cells: [&str; 7], colored: bool| -> Vec<Span<'static>> {
            let [tile, lines, errors, warns, size, span, share] = cells;
            let color = |fg| {
                if colored {
                    Style::new().fg(fg)
                } else {
                    Style::new()
                }
            };
            vec![
                Span::raw(format!(
                    "{:<tile_width$} {lines:>LINES$} ",
                    ellipsize_end(tile, tile_width)
                )),
                Span::styled(format!("{errors:>ERRORS$}"), color(ERROR_COLOR)),
                Span::raw(" "),
                Span::styled(format!("{warns:>WARNS$}"), color(WARNING_COLOR)),
                Span::raw(format!(" {size:>SIZE$} {span:>SPAN$} {share:>SHARE$}")),
            ]
        };

        // What the shares are of: the main tile in a tab, all sources on the overview.
        let whole = match stats_box.scope {
            Some(_) => stats_box.rows.first().map_or(0, |row| row.stats.lines),
            None => stats_box.rows.iter().map(|row| row.stats.lines).sum(),
        };
        let header = ["tile", "lines", "errors", "warns", "size", "time", "share"];
        let mut text = vec![Line::from(counted(header, false)).dark_gray()];
        for (index, stats_row) in stats_box.rows.iter().enumerate() {
            let cells = cells(stats_row, whole);
            let [tile, lines, errors, warns, size, span, share, note] =
                cells.each_ref().map(String::as_str);
            // In a tab the main tile is the whole the others are measured against: a gray bar.
            let bar_color = if stats_box.scope.is_some() && index == 0 {
                Color::DarkGray
            } else {
                Color::Cyan
            };
            let stats = &stats_row.stats;
            let parts = if self.no_color {
                [(stats.lines, bar_color), (0, bar_color), (0, bar_color)]
            } else {
                [
                    (stats.errors, ERROR_COLOR),
                    (stats.warnings, WARNING_COLOR),
                    (stats.lines, bar_color),
                ]
            };
            let mut spans = counted([tile, lines, errors, warns, size, span, share], true);
            spans.push(Span::raw(" "));
            spans.extend(bar(parts, whole));
            spans.push(Span::raw(format!(" {note}")));
            let mut line = Line::from(spans);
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

/// A row's cells: `&CacheWarmup  61  2  5  5.1 KiB  10m  9%`, and the note. No errors or
/// warnings leave their cell empty, so the ones there are stand out.
fn cells(row: &StatsRow, whole: u64) -> [String; 8] {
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
    let some = |count: u64| {
        if count > 0 {
            thousands(count)
        } else {
            String::new()
        }
    };
    [
        row.label.clone(),
        thousands(stats.lines),
        some(stats.errors),
        some(stats.warnings),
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

/// Eighths of a bar `BAR` cells long that `part` of `whole` fills. Some lines, however few,
/// show as a sliver, not as none.
fn eighths(part: u64, whole: u64) -> usize {
    let eighths = (part.min(whole) as f64 / whole as f64 * (BAR * 8) as f64).round() as usize;
    if part > 0 { eighths.max(1) } else { 0 }
}

/// A bar of `whole`, `BAR` cells long at most, to an eighth of a cell, made of `parts` one
/// after the other: the errors, the warnings, and then the rest of the lines (whose count
/// includes the other two), each in its color. Where a part ends inside a cell, the cell is
/// split between the two colors, with the next part as its background.
fn bar(parts: [(u64, Color); 3], whole: u64) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    if whole > 0 {
        // Where each part ends, in eighths from the start.
        let [
            (errors, error_color),
            (warnings, warning_color),
            (lines, color),
        ] = parts;
        let errors_end = eighths(errors, whole);
        let warnings_end = (errors_end + eighths(warnings, whole)).min(BAR * 8);
        let end = eighths(lines, whole).max(warnings_end);
        let ends = [
            (errors_end, error_color),
            (warnings_end, warning_color),
            (end, color),
        ];
        let color_at = |at: usize| {
            ends.iter()
                .find(|(part_end, _)| *part_end > at)
                .map_or(color, |&(_, color)| color)
        };
        for cell in 0..end.div_ceil(8) {
            let (from, to) = (cell * 8, cell * 8 + 8);
            let fg = color_at(from);
            let split = ends
                .iter()
                .map(|&(part_end, _)| part_end)
                .find(|&part_end| part_end > from && part_end < to);
            let (symbol, style) = match split {
                None => ('█', Style::new().fg(fg)),
                Some(at) if at < end => (
                    EIGHTHS[at - from],
                    Style::new().fg(fg).bg(color_at((to - 1).min(end - 1))),
                ),
                Some(at) => (EIGHTHS[at - from], Style::new().fg(fg)),
            };
            match spans.last_mut() {
                Some(last) if last.style == style => last.content.to_mut().push(symbol),
                _ => spans.push(Span::styled(symbol.to_string(), style)),
            }
        }
    }
    let used: usize = spans.iter().map(|span| span.content.chars().count()).sum();
    spans.push(Span::raw(" ".repeat(BAR.saturating_sub(used))));
    spans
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
        assert_eq!(plain(200, 200), "█".repeat(BAR));
        assert_eq!(plain(50, 200), "██████");
        assert_eq!(plain(1, 96), "▎", "1/96 of 24 cells: two eighths of one");
        assert_eq!(plain(1, 100_000), "▏", "a few lines still show");
        assert_eq!(plain(0, 200), "");
    }

    /// A bar without errors or warnings, as text without its padding.
    fn plain(part: u64, whole: u64) -> String {
        let parts = [(0, Color::Red), (0, Color::Yellow), (part, Color::Cyan)];
        let text: String = bar(parts, whole)
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        text.trim_end().to_string()
    }

    #[test]
    fn errors_and_warnings_are_the_red_and_orange_start_of_a_bar() {
        // 96 lines in 24 cells: 4 lines a cell. 8 errors, 6 warnings, 82 others.
        let parts = [(8, Color::Red), (6, Color::Yellow), (96, Color::Cyan)];
        let spans = bar(parts, 96);
        let runs: Vec<(String, Style)> = spans
            .iter()
            .map(|span| (span.content.to_string(), span.style))
            .collect();
        assert_eq!(
            runs,
            [
                ("██".to_string(), Style::new().fg(Color::Red)),
                ("█".to_string(), Style::new().fg(Color::Yellow)),
                // The warnings end half way into the fourth cell.
                (
                    "▌".to_string(),
                    Style::new().fg(Color::Yellow).bg(Color::Cyan)
                ),
                ("█".repeat(20), Style::new().fg(Color::Cyan)),
                (String::new(), Style::new()),
            ]
        );
    }
}
