//! Drawing the errors box (`E`, `:errors`): one row per kind of error, the most frequent first,
//! with how many there were and when the first and the last one happened.
//!
//! ```text
//! ┌ Errors · api · all lines · 15 errors ───────────────────────────────────┐
//! │count  first     last      kind                                         │
//! │   12  08:16:51  11:02:13  PaymentService: Payment failed for order # · │
//! │    3  09:40:00  09:41:12  db: timeout after #                          │
//! └ Enter filter · r re-evaluate · q close ────────────────────────────────┘
//! ```
//!
//! On the overview a column says which sources each kind is in, by tab number.

use super::style;
use super::text::{ellipsize_end, thousands};
use crate::app::{App, BORDER_ROWS};
use crate::command::StatsWindow;
use crate::kinds::{ErrorKind, Stamp};
use crate::tile::span_text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

/// Rows that are not kinds: the column names.
const HEADER_ROWS: u16 = 1;
/// The narrowest the kind column gets before the box is as wide as the screen allows.
const MIN_KIND: usize = 30;

/// The errors box as it is drawn on a screen: where, what, and which kinds are in view.
pub(in crate::app) struct ErrorsView {
    pub area: Rect,
    title: String,
    keys: &'static str,
    text: Vec<Line<'static>>,
    /// The screen row of the first kind listed.
    pub first_row: u16,
    /// The first kind in view, and how many fit.
    pub top: usize,
    pub visible: usize,
    /// How far the kinds are scrolled sideways, and the farthest they go.
    pub shift: usize,
    pub max_shift: usize,
}

impl App {
    pub(super) fn render_errors_box(&self, frame: &mut Frame) {
        let Some(view) = self.errors_view(frame.area()) else {
            return;
        };
        let block = Block::bordered()
            .title(view.title)
            .title_bottom(Line::from(view.keys).dark_gray())
            .border_style(Style::new().cyan());
        frame.render_widget(Clear, view.area);
        frame.render_widget(Paragraph::new(view.text).block(block), view.area);
    }

    /// The errors box laid out on `screen`, if it is open.
    pub(in crate::app) fn errors_view(&self, screen: Rect) -> Option<ErrorsView> {
        let errors_box = self.errors_box.as_ref()?;
        // Centered over the tiles; the tab bar and the status line stay uncovered.
        let room = Rect::new(
            screen.x,
            screen.y + 1,
            screen.width,
            screen.height.saturating_sub(2),
        );
        let summary = &errors_box.summary;
        let window = match &errors_box.window {
            StatsWindow::All => "all lines".to_string(),
            StatsWindow::Last(ms) => format!("last {}", span_text(*ms)),
            StatsWindow::Between(between) => self.range_text(between),
        };
        let scope = errors_box.scope.as_deref().unwrap_or("every source");
        let note = if summary.scanning {
            " · scanning: r"
        } else if summary.partial {
            " · loaded part"
        } else {
            ""
        };
        let count = match summary.entries() {
            1 => "1 error".to_string(),
            n => format!("{} errors", thousands(n)),
        };
        let title = format!(" Errors · {scope} · {window} · {count}{note} ");

        // With more than one day among the times, each says its day too.
        let days = summary
            .kinds
            .iter()
            .flat_map(|kind| [&kind.first.date, &kind.last.date])
            .collect::<std::collections::BTreeSet<_>>();
        let with_day = days.len() > 1;
        let when = |stamp: &Stamp| {
            if with_day && !stamp.date.is_empty() {
                format!("{} {}", stamp.date, stamp.clock)
            } else {
                stamp.clock.clone()
            }
        };
        // On the overview: the tab numbers of the sources a kind is in, `1 3`.
        let overview = errors_box.scope.is_none();
        let tabs = |kind: &ErrorKind| {
            let mut numbers: Vec<usize> = kind
                .sources
                .iter()
                .filter_map(|id| self.sources.iter().position(|source| source.id() == *id))
                .map(|index| index + 1)
                .collect();
            numbers.sort_unstable();
            numbers
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let rows: Vec<[String; 5]> = summary
            .kinds
            .iter()
            .map(|kind: &ErrorKind| {
                [
                    thousands(kind.count),
                    when(&kind.first),
                    when(&kind.last),
                    if overview { tabs(kind) } else { String::new() },
                    kind.message.clone(),
                ]
            })
            .collect();
        let widest = |column: usize, header: &str| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .max()
                .unwrap_or(0)
                .max(header.chars().count())
        };
        let (count_w, first_w, last_w) =
            (widest(0, "count"), widest(1, "first"), widest(2, "last"));
        // The source column, only on the overview: with its gap after it.
        let source_w = if overview { widest(3, "source") + 2 } else { 0 };
        let fixed = count_w + first_w + last_w + source_w + 6;
        let max_inner = usize::from(room.width.saturating_sub(4 + BORDER_ROWS));
        let kind_w = widest(4, "kind")
            .min(max_inner.saturating_sub(fixed))
            .max(MIN_KIND.min(max_inner.saturating_sub(fixed)));
        // A kind too long for its column scrolls sideways, as a line in a tile does.
        let max_shift = widest(4, "kind").saturating_sub(kind_w);
        let shift = errors_box.shift.min(max_shift);
        // With nothing listed, nothing to filter for and no columns to name.
        let keys = if rows.is_empty() {
            " r re-evaluate · q close "
        } else if max_shift > 0 {
            " ↑/↓ select · ←/→ sideways · Enter filter · r re-evaluate · q close "
        } else {
            " ↑/↓ select · Enter filter · r re-evaluate · q close "
        };
        let header_rows = if rows.is_empty() { 0 } else { HEADER_ROWS };
        let inner = (fixed + kind_w)
            .max(title.chars().count() + 2)
            .max(keys.chars().count() + 2);
        let width = u16::try_from(inner)
            .unwrap_or(u16::MAX)
            .saturating_add(BORDER_ROWS)
            .min(room.width);

        // The kinds, then a line for the ones beyond the limit; a line if there are none.
        let mut extra: Vec<String> = Vec::new();
        if summary.kinds.is_empty() {
            extra.push("no error entries in these lines".to_string());
        }
        if summary.others > 0 {
            extra.push(format!("{} more of other kinds", thousands(summary.others)));
        }
        let wanted = rows.len() + extra.len();
        let wanted = u16::try_from(wanted).unwrap_or(u16::MAX);
        let height = (wanted + header_rows + BORDER_ROWS).min(room.height);
        let area = Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        );

        // The list stays where it was scrolled to, and moves only to keep the highlighted kind
        // in view.
        let visible = usize::from(height.saturating_sub(header_rows + BORDER_ROWS));
        let selected = errors_box.selected.min(rows.len().saturating_sub(1));
        let top = errors_box
            .top
            .min(selected)
            .max((selected + 1).saturating_sub(visible));
        let cells = |row: [&str; 5], shift: usize| {
            let [count, first, last, source, kind] = row;
            // Scrolled sideways, a `…` at the start says there is more to the left.
            let kind = if shift == 0 {
                kind.to_string()
            } else {
                format!("…{}", kind.chars().skip(shift + 1).collect::<String>())
            };
            let source = if overview {
                format!("{source:<width$}", width = source_w)
            } else {
                String::new()
            };
            format!(
                "{count:>count_w$}  {first:<first_w$}  {last:<last_w$}  {source}{}",
                ellipsize_end(&kind, kind_w)
            )
        };
        let mut text = Vec::new();
        if !rows.is_empty() {
            let header = cells(["count", "first", "last", "source", "kind"], 0);
            text.push(Line::from(header).dark_gray());
        }
        for (index, row) in rows.iter().enumerate().skip(top).take(visible) {
            let line = Line::from(cells(row.each_ref().map(String::as_str), shift));
            text.push(if index == selected {
                line.style(style::SELECTED_ROW)
            } else {
                line
            });
        }
        for line in extra {
            text.push(Line::from(line).dark_gray());
        }
        Some(ErrorsView {
            area,
            title,
            keys,
            text,
            first_row: area.y + 1 + header_rows,
            top,
            visible,
            shift,
            max_shift,
        })
    }
}
