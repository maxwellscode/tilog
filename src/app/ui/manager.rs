//! Drawing the sources box: one row per open source with what it is, where it reads from,
//! how much came in, and whether it is running.

use super::style;
use super::text::{ellipsize_end, ellipsize_start, rate_text, thousands};
use crate::app::{App, BORDER_ROWS};
use crate::source::Source;
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

/// The widest the box gets.
const MAX_WIDTH: u16 = 140;
/// Rows above the first source: the column names.
const HEADER_ROWS: u16 = 1;
/// Widths of the columns other than the source, which gets what is left.
const NUMBER: usize = 2;
const LINES: usize = 11;
const RATE: usize = 8;
const FILTERS: usize = 7;
const STATE: usize = 26;
/// The spaces between the columns.
const GAPS: usize = 5;

impl App {
    /// Where the box is: centered over the tiles, leaving the tab bar and the status line
    /// (which holds the prompt that `a` and `e` open) uncovered.
    pub(in crate::app) fn sources_box_area(&self, screen: Rect) -> Rect {
        let room = Rect::new(
            screen.x,
            screen.y + 1,
            screen.width,
            screen.height.saturating_sub(2),
        );
        let rows = u16::try_from(self.sources.len().max(1)).unwrap_or(u16::MAX);
        let width = room.width.saturating_sub(4).min(MAX_WIDTH);
        let height = (rows + HEADER_ROWS + BORDER_ROWS).min(room.height);
        Rect::new(
            room.x + (room.width - width) / 2,
            room.y + (room.height - height) / 2,
            width,
            height,
        )
    }

    /// How many sources fit, and the first one shown: the list scrolls to keep the highlighted
    /// row visible.
    fn sources_box_window(&self, area: Rect) -> (usize, usize) {
        let visible = usize::from(area.height.saturating_sub(BORDER_ROWS + HEADER_ROWS)).max(1);
        let highlighted = self.sources_box.as_ref().map_or(0, |b| b.highlighted);
        (visible, (highlighted + 1).saturating_sub(visible))
    }

    /// The source in the row at `at`, if a source's row is there.
    pub(in crate::app) fn sources_box_row_at(&self, screen: Rect, at: Position) -> Option<usize> {
        let area = self.sources_box_area(screen);
        let first = area.y + 1 + HEADER_ROWS;
        let inside = at.x > area.x && at.x + 1 < area.right();
        if !inside || at.y < first || at.y + 1 >= area.bottom() {
            return None;
        }
        let (_, offset) = self.sources_box_window(area);
        let index = offset + usize::from(at.y - first);
        (index < self.sources.len()).then_some(index)
    }

    pub(super) fn render_sources_box(&self, frame: &mut Frame) {
        let Some(sources_box) = &self.sources_box else {
            return;
        };
        let area = self.sources_box_area(frame.area());
        let inner_width = usize::from(area.width.saturating_sub(BORDER_ROWS));
        let fixed = NUMBER + LINES + RATE + FILTERS + STATE + GAPS;
        let source_width = inner_width.saturating_sub(fixed).max(10);
        let row = |cells: [&str; 6]| {
            let [number, source, lines, rate, filters, state] = cells;
            format!(
                "{number:>NUMBER$} {source:<source_width$} {lines:>LINES$} {rate:>RATE$} {filters:>FILTERS$} {}",
                ellipsize_end(state, STATE),
            )
        };

        let mut text =
            vec![Line::from(row(["#", "source", "lines", "rate", "filters", "state"])).dark_gray()];
        if self.sources.is_empty() {
            text.push(Line::from("no sources yet · a adds one").dark_gray());
        }
        let (visible, offset) = self.sources_box_window(area);
        for (index, source) in self.sources.iter().enumerate().skip(offset).take(visible) {
            let main = source.main();
            let state = main.state().unwrap_or_else(|| {
                if main.is_following() {
                    "live"
                } else {
                    "paused"
                }
                .to_string()
            });
            let filters = source.tiles().len() - 1;
            let line = Line::from(row([
                &(index + 1).to_string(),
                &if source.is_merged() {
                    self.name_of(source)
                } else {
                    described(source, source_width)
                },
                &thousands(main.total_lines()),
                &rate_text(source.rate()),
                &if filters == 0 {
                    String::new()
                } else {
                    filters.to_string()
                },
                &state,
            ]));
            let marked = sources_box.closing == Some(index);
            text.push(if index == sources_box.highlighted {
                line.style(if marked {
                    style::CLOSING_ROW
                } else {
                    style::SELECTED_ROW
                })
            } else {
                line
            });
        }

        let title = match &self.session_name {
            Some(name) => format!(" Sources · session {name} "),
            None => " Sources · unnamed session ".to_string(),
        };
        let keys =
            " ↑/↓ select · Enter open · a add · e change path · d d close · J/K move · q close ";
        let block = Block::bordered()
            .title(title)
            .title_bottom(Line::from(keys).dark_gray())
            .border_style(Style::new().cyan());
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(text).block(block), area);
    }
}

/// What a source reads, in `width` columns: its path (`ssh:web1:/var/log/app.log`), which holds
/// the name of its tab. A name from the config is not in the path, so it comes first. A path
/// too long is cut at the start, where it is the same for many sources. (A merged timeline is
/// named with its tabs, `merged[1,2,4]`, by the app.)
fn described(source: &Source, width: usize) -> String {
    if source.is_stdin() {
        return "standard input".to_string();
    }
    let (name, path) = (source.name(), source.path());
    if path.contains(name) {
        return ellipsize_start(path, width);
    }
    let name = ellipsize_end(name, width / 3);
    let room = width.saturating_sub(name.chars().count() + 2);
    format!("{name}  {}", ellipsize_start(path, room))
}
