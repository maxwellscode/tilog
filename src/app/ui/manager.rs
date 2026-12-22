//! Drawing the sources box: one row per open source with what it is, where it reads from,
//! how much came in, and whether it is running.

use super::list_box::{ListBox, row};
use super::text::{ellipsize_end, ellipsize_start, rate_text, thousands};
use crate::app::confirm::Confirm;
use crate::app::{App, BORDER_ROWS};
use crate::source::Source;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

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
    /// The box laid out on `screen`: centered over the tiles, as tall as the sources need.
    pub(in crate::app) fn sources_list(&self, screen: Rect) -> ListBox {
        let highlighted = self.overlays.sources_box().map_or(0, |b| b.highlighted);
        let width = screen.width.saturating_sub(4).min(MAX_WIDTH);
        ListBox::place(
            screen,
            width,
            HEADER_ROWS,
            self.sources.len(),
            highlighted,
            0,
        )
    }

    pub(super) fn render_sources_box(&self, frame: &mut Frame) {
        let Some(sources_box) = self.overlays.sources_box() else {
            return;
        };
        let list = self.sources_list(frame.area());
        let inner_width = usize::from(list.area.width.saturating_sub(BORDER_ROWS));
        let fixed = NUMBER + LINES + RATE + FILTERS + STATE + GAPS;
        let source_width = inner_width.saturating_sub(fixed).max(10);
        let columns = |cells: [&str; 6]| {
            let [number, source, lines, rate, filters, state] = cells;
            format!(
                "{number:>NUMBER$} {source:<source_width$} {lines:>LINES$} {rate:>RATE$} {filters:>FILTERS$} {}",
                ellipsize_end(state, STATE),
            )
        };

        let header = vec![
            Line::from(columns([
                "#", "source", "lines", "rate", "filters", "state",
            ]))
            .dark_gray(),
        ];
        let mut lines = Vec::new();
        if self.sources.is_empty() {
            lines.push(Line::from("no sources yet · a adds one").dark_gray());
        }
        for (index, source) in self.sources.iter().enumerate() {
            let main = source.main();
            let state = source.log().state().unwrap_or_else(|| {
                if main.is_following() {
                    "live"
                } else {
                    "paused"
                }
                .to_string()
            }) + &source
                .offset_label()
                .map_or(String::new(), |label| format!(" [{label}]"));
            let filters = source.tiles().len() - 1;
            let line = Line::from(columns([
                &(index + 1).to_string(),
                &if source.is_merged() {
                    format!("{} {}", self.name_of(source), self.member_list(source))
                } else {
                    described(source, source_width)
                },
                &thousands(source.total_lines()),
                &rate_text(source.rate()),
                &if filters == 0 {
                    String::new()
                } else {
                    filters.to_string()
                },
                &state,
            ]));
            let highlighted = index == sources_box.highlighted;
            lines.push(row(
                line,
                highlighted,
                highlighted && self.is_pending(Confirm::CloseSource(index)),
            ));
        }

        let title = match self.session.name() {
            Some(name) => format!(" Sources · {name} "),
            None => " Sources · unnamed session ".to_string(),
        };
        let keys = " ↑/↓ select · Enter open · f filters · a add · e change path · d d close · J/K move · q close ";
        list.render(frame, title, keys, header, lines);
    }
}

/// What a source reads, in `width` columns: its path (`ssh:web1:/var/log/app.log`), which holds
/// the name of its tab. A name from the config is not in the path, so it comes first. A path
/// too long is cut at the start, where it is the same for many sources. (A merged timeline is
/// said with its tabs, `<merged> 1, 2, 4`, by the box.)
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
