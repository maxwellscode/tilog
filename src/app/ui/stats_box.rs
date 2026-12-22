//! Drawing the log volume box (`Ctrl+G`, `:stats`): per tile its lines, how many of them are
//! errors and warnings, their bytes, the time they span, and its share of the lines as a bar,
//! like `git show --stat`, whose red and orange part are the errors and the warnings. In a
//! source tab the share is of the main tile's lines (how much of the log a filter's lines are);
//! on the overview, of all sources together.

use super::list_box::ListBox;
use super::style;
use super::text::{ellipsize_end, thousands};
use crate::app::stats::StatsRow;
use crate::app::{App, BORDER_ROWS};
use crate::command::{Between, Moment, StatsWindow};
use crate::tile::{bytes_text, span_text};
use crate::timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

/// The label of a following box, as on a tile.
const FOLLOW_LABEL: &str = " follow ";
/// Room in the title for the time since a marker, ` +59m 59s`.
const SINCE_ROOM: usize = 9;
/// Rows that are not tiles: the column names.
const HEADER_ROWS: u16 = 1;
/// Widths of the columns other than the tile and the note, which are as wide as their widest.
const LINES: usize = 11;
const ERRORS: usize = 7;
const WARNS: usize = 7;
const SIZE: usize = 9;
const SPAN: usize = 8;
const SHARE: usize = 5;
const BAR: usize = 24;
/// The spaces between the columns, up to the bar.
const GAPS: usize = 8;
/// The errors and warnings, in their counts and their part of a bar (fixed colors, see
/// `style`): red `#d70000` and orange `#ff8700`.
const ERROR_COLOR: Color = Color::Indexed(160);
const WARNING_COLOR: Color = Color::Indexed(208);
/// A bar's last cell, by eighths filled.
const EIGHTHS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

/// The log volume box as it is laid out on a screen.
pub(in crate::app) struct StatsView {
    pub list: ListBox,
    title: String,
    tile_width: usize,
    all_cells: Vec<[String; 8]>,
}

impl App {
    /// The log volume box laid out on `screen`, if it is open: centered over the tiles, as
    /// wide as its tile names need, its rows scrolled to `StatsBox::top`.
    pub(in crate::app) fn stats_view(&self, screen: Rect) -> Option<StatsView> {
        let stats_box = self.overlays.stats_box()?;
        let window = self.window_text(&stats_box.window);
        // Following since a marker set now: how long ago, as the tab bar says it. It ticks
        // with the clock while the counts are kept up to date; a box counted once has none,
        // as its numbers are of the moment it was counted.
        let since = match &stats_box.window {
            StatsWindow::Between(Between {
                from: Moment::Marker(name),
                to: None,
            }) if stats_box.following => self
                .markers
                .named(name)
                .map(|marker| App::marker_age(marker, timestamp::now_ms()))
                .filter(|age| !age.is_empty())
                .map(|age| format!(" +{age}")),
            _ => None,
        };
        let title = match &stats_box.scope {
            Some(source) => format!(" Log volume · {source} · {window}"),
            None => format!(" Log volume · every source · {window}"),
        };
        // The width leaves room for the time since, whether it shows or not, so the box
        // doesn't change size as it grows or with `f`.
        let title_room = title.chars().count() + SINCE_ROOM + 1;
        let title = format!("{title}{} ", since.unwrap_or_default());

        // As wide as the longest tile name and note need, if the screen has the room.
        let all_cells: Vec<[String; 8]> = stats_box
            .rows
            .iter()
            .map(|row| cells(row, whole_of(stats_box)))
            .collect();
        let widest = |column: usize| {
            all_cells
                .iter()
                .map(|cells| cells[column].chars().count())
                .max()
                .unwrap_or(0)
        };
        let note_width = widest(7);
        let fixed = LINES
            + ERRORS
            + WARNS
            + SIZE
            + SPAN
            + SHARE
            + BAR
            + GAPS
            + if note_width > 0 { note_width + 1 } else { 0 };
        let max_inner = usize::from(screen.width.saturating_sub(4 + BORDER_ROWS));
        let tile_width = widest(0)
            .max("tile".len())
            .min(max_inner.saturating_sub(fixed))
            .max(8);
        // Room for follow beside the title, kept whether it shows or not, so `f` doesn't
        // change the width of the box.
        let inner = (tile_width + fixed).max(title_room + 2 + FOLLOW_LABEL.len());
        let width = u16::try_from(inner)
            .unwrap_or(u16::MAX)
            .saturating_add(BORDER_ROWS);
        let list = ListBox::scrolled(
            screen,
            width,
            HEADER_ROWS,
            stats_box.rows.len(),
            stats_box.top,
        );
        Some(StatsView {
            list,
            title,
            tile_width,
            all_cells,
        })
    }

    pub(super) fn render_stats_box(&self, frame: &mut Frame) {
        let (Some(stats_box), Some(view)) =
            (self.overlays.stats_box(), self.stats_view(frame.area()))
        else {
            return;
        };
        let StatsView {
            list,
            title,
            tile_width,
            all_cells,
        } = view;
        let area = list.area;
        // The cells before the bar, the errors and warnings in their colors.
        let counted = |cells: [&str; 7], colored: bool| -> Vec<Span<'static>> {
            let [tile, lines, errors, warns, size, span, share] = cells;
            // A count in its color; none is a gray `0`: counted, and nothing to look at.
            let color = |count: &str, fg| {
                if !colored {
                    Style::new()
                } else if count == "0" {
                    Style::new().dark_gray()
                } else {
                    Style::new().fg(fg)
                }
            };
            vec![
                Span::raw(format!(
                    "{:<tile_width$} {lines:>LINES$} ",
                    ellipsize_end(tile, tile_width)
                )),
                Span::styled(format!("{errors:>ERRORS$}"), color(errors, ERROR_COLOR)),
                Span::raw(" "),
                Span::styled(format!("{warns:>WARNS$}"), color(warns, WARNING_COLOR)),
                Span::raw(format!(" {size:>SIZE$} {span:>SPAN$} {share:>SHARE$}")),
            ]
        };

        let whole = whole_of(stats_box);
        let header = ["tile", "lines", "errors", "warns", "size", "span", "share"];
        let mut text = vec![Line::from(counted(header, false)).dark_gray()];
        let in_view = stats_box.rows.iter().zip(&all_cells).enumerate();
        for (index, (stats_row, cells)) in in_view.skip(list.top).take(list.visible) {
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
            if !note.is_empty() {
                spans.push(Span::raw(format!(" {note}")));
            }
            text.push(Line::from(spans));
        }

        let follow = if stats_box.following {
            "f stop following"
        } else {
            "f follow"
        };
        // Scrolling is only said when there are more rows than fit.
        let scroll = if list.lines > list.visible {
            "↑/↓ scroll · "
        } else {
            ""
        };
        let keys = format!(" {scroll}r re-evaluate · {follow} · q close ");
        let mut block = Block::bordered().title(title);
        // Following, it says so as a tile does: follow in the top right corner.
        if stats_box.following {
            block = block
                .title_top(Line::from(Span::styled(FOLLOW_LABEL, style::FOLLOW)).right_aligned());
        }
        let block = block
            .title_bottom(Line::from(keys).dark_gray())
            .border_style(Style::new().cyan());
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(text).block(block), area);
    }
}

/// What the shares are of: the main tile in a tab, all sources on the overview.
fn whole_of(stats_box: &crate::app::stats::StatsBox) -> u64 {
    match stats_box.scope {
        Some(_) => stats_box.rows.first().map_or(0, |row| row.stats.lines),
        None => stats_box.rows.iter().map(|row| row.stats.lines).sum(),
    }
}

/// A row's cells: `&CacheWarmup  61  2  5  5.1 KiB  10m  9%`, and the note.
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
    [
        row.label.clone(),
        thousands(stats.lines),
        thousands(stats.errors),
        thousands(stats.warnings),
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

/// Whole cells of a bar `BAR` cells long that `part` of `whole` fills, at least one for any.
fn cells_of(part: u64, whole: u64) -> usize {
    let cells = (part.min(whole) as f64 / whole as f64 * BAR as f64).round() as usize;
    if part > 0 { cells.max(1) } else { 0 }
}

/// A bar of `whole`, `BAR` cells long at most, made of `parts` one after the other: the
/// errors, the warnings, and then the rest of the lines (whose count includes the other two),
/// each in its color. The errors and warnings take whole cells, so no cell holds two colors;
/// only the end of the bar is drawn to an eighth of a cell.
fn bar(parts: [(u64, Color); 3], whole: u64) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    if whole > 0 {
        let [
            (errors, error_color),
            (warnings, warning_color),
            (lines, color),
        ] = parts;
        let error_cells = cells_of(errors, whole);
        let warning_cells = cells_of(warnings, whole).min(BAR - error_cells);
        let rest = eighths(lines, whole).saturating_sub((error_cells + warning_cells) * 8);
        let mut rest_text = "█".repeat(rest / 8);
        if !rest.is_multiple_of(8) {
            rest_text.push(EIGHTHS[rest % 8]);
        }
        for (text, color) in [
            ("█".repeat(error_cells), error_color),
            ("█".repeat(warning_cells), warning_color),
            (rest_text, color),
        ] {
            if !text.is_empty() {
                spans.push(Span::styled(text, Style::new().fg(color)));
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
                // One and a half cells of warnings take two whole ones.
                ("██".to_string(), Style::new().fg(Color::Yellow)),
                ("█".repeat(20), Style::new().fg(Color::Cyan)),
                (String::new(), Style::new()),
            ]
        );
        // No background anywhere: a cell split between two colors doesn't line up.
        assert!(spans.iter().all(|span| span.style.bg.is_none()));
    }
}
