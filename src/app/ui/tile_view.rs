//! One tile: its border, text, scrollbars.

use super::marker_labels::{label_at, with_label};
use super::style;
use super::text::ellipsize_start;
use crate::app::{App, BORDER_ROWS};
use crate::log::Log;
use crate::source::Source;
use crate::theme::{self, Theme};
use crate::tile::TileRef;
use ratatui::Frame;
use ratatui::layout::Margin;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Block;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Scrollbar;
use ratatui::widgets::ScrollbarOrientation;
use ratatui::widgets::ScrollbarState;

impl App {
    /// A question `ssh` is asking is drawn at the bottom of the tile, as in a terminal: the
    /// question, and what has been typed after it on the same row. The log stays above it.
    fn with_question<'a>(
        &self,
        log: &Log,
        mut text: Vec<Line<'a>>,
        height: usize,
    ) -> Vec<Line<'a>> {
        let Some(question) = log.question() else {
            return text;
        };
        if height == 0 {
            return text;
        }
        // As many lines of the question as fit; the last one carries the answer.
        let lines: Vec<&str> = question.prompt.trim_end_matches('\n').lines().collect();
        let lines = &lines[lines.len().saturating_sub(height)..];
        let asked = if self.no_color {
            Style::new().bold()
        } else {
            Style::new().yellow().bold()
        };
        text.truncate(height - lines.len().min(height));
        let (last, earlier) = lines.split_last().unwrap_or((&"", &[]));
        for line in earlier {
            text.push(Line::from(Span::styled((*line).to_string(), asked)));
        }
        text.push(Line::from(vec![
            Span::styled((*last).to_string(), asked),
            Span::raw(question.shown),
            Span::styled(" ", Style::new().reversed()),
        ]));
        text
    }

    pub(super) fn render_tile(
        &self,
        frame: &mut Frame,
        index: usize,
        tile: TileRef,
        name: &str,
        area: Rect,
        selected: bool,
    ) {
        let height = usize::from(area.height.saturating_sub(BORDER_ROWS));
        let width = usize::from(area.width.saturating_sub(BORDER_ROWS));

        let layout = tile.layout();
        let clock = self.source_of(index).map_or(0, Source::clock_offset_ms);
        let markers = self.marker_rows(tile, clock);
        let text = self.styled_rows(index, tile, width, &markers);
        let text = self.with_question(tile.log(), text, height);
        let offset = self.source_of(index).and_then(|s| self.offset_label(s));
        let block = self.frame_of(tile, name, offset, area, selected);
        frame.render_widget(Paragraph::new(text).block(block), area);
        render_scrollbars(frame, tile, area, (height, width), (layout.x, layout.max_x));
        if !markers.is_empty() && tile.vertical_extent(height).is_some() {
            let style = if self.no_color {
                Style::new().reversed().not_dim()
            } else {
                style::MARKER_LABEL.not_dim()
            };
            // Over the thumb, which is there to be seen on either side of it.
            for row in markers
                .iter()
                .filter_map(|(_, row)| tile.bar_row(*row, height))
            {
                let at = (area.right() - 1, area.y + 1 + row as u16);
                frame.buffer_mut()[at].set_symbol("#").set_style(style);
            }
        }
    }

    /// The source of the tile drawn at `index`: on the overview a tile is a source, in a tab
    /// every tile is of the open one.
    fn source_of(&self, index: usize) -> Option<&Source> {
        self.sources.get(self.tab.checked_sub(1).unwrap_or(index))
    }

    /// The clock offset of a source for its title, `:offset -1h`; for a merged timeline those of
    /// the tabs it is made of, `tab 2 :offset -1h`.
    fn offset_label(&self, source: &Source) -> Option<String> {
        if !source.is_merged() {
            return source.offset_label();
        }
        let labels: Vec<String> = self
            .member_tabs(source)
            .into_iter()
            .filter_map(|tab| {
                Some(format!(
                    "tab {tab} {}",
                    self.sources[tab - 1].offset_label()?
                ))
            })
            .collect();
        (!labels.is_empty()).then(|| labels.join(" · "))
    }

    /// The rows of the tile as it is laid out, colored, each the piece of its line it shows (`width` columns),
    /// with the mouse selection, the marked entry and the names of the `markers` drawn on them.
    fn styled_rows(
        &self,
        index: usize,
        tile: TileRef,
        width: usize,
        markers: &[(&str, u64)],
    ) -> Vec<Line<'static>> {
        let highlight = self.active_highlight();
        // The text selected with the mouse in this tile, row by row.
        let selection = self.selection.in_tile(index);
        let current = tile.marked_rows();
        let layout = tile.layout();
        // A line wrapped over several rows has its label on its first row on screen.
        let mut labelled = std::collections::HashSet::new();
        layout
            .rows
            .iter()
            .map(|row| {
                let seq = row.seq;
                let marked = selection.and_then(|selection| selection.columns_in(seq));
                let line = theme::render_row(
                    &layout.shown[row.line],
                    &self.theme,
                    highlight,
                    tile.log().label_cols(),
                    row.from + layout.x,
                    width - row.indent,
                    marked,
                );
                let mut line = line;
                if row.indent > 0 {
                    line.spans.insert(0, Span::raw(" ".repeat(row.indent)));
                }
                // The entry `n` / `N` is at stands out from its surroundings: the stepped
                // entry of a filter, or else the match of the search that is on. The search
                // looks at the full line: what the short view leaves out can be the match.
                let searched = current.is_none()
                    && tile.match_row() == Some(seq)
                    && highlight
                        .is_some_and(|highlight| highlight.is_match(&layout.full[row.line]));
                let line = if searched || current.as_ref().is_some_and(|rows| rows.contains(&seq)) {
                    self.marked_row(line, width)
                } else {
                    line
                };
                match label_at(markers, seq) {
                    Some(label) if labelled.insert(seq) => {
                        with_label(line, &label, width, self.no_color)
                    }
                    _ => line,
                }
            })
            .collect()
    }

    /// `line` drawn as the marked row: its background runs to the edge, not just under the
    /// text, and colors that would vanish on it turn light.
    fn marked_row(&self, mut line: Line<'static>, width: usize) -> Line<'static> {
        let used: usize = line
            .spans
            .iter()
            .map(|span| span.content.chars().count())
            .sum();
        for span in &mut line.spans {
            span.style = Theme::on_marked(span.style);
        }
        line.spans
            .push(Span::raw(" ".repeat(width.saturating_sub(used))));
        line.style(self.theme.marked_style())
    }

    /// The border of a tile: its title on the left, whether it follows on the right, and a
    /// border that says whether it is the selected tile.
    fn frame_of(
        &self,
        tile: TileRef,
        name: &str,
        offset: Option<String>,
        area: Rect,
        selected: bool,
    ) -> Block<'static> {
        // A long name (a path) is cut at the start, where the end is the part that identifies
        // the file, to leave room for the rest of the title and the follow label on the right.
        // The clock offset is a label like `follow`: it changes what the times here mean.
        let offset = offset.map_or(String::new(), |offset| format!(" {offset} "));
        let gap = if offset.is_empty() { "" } else { " " };
        let extras = tile.title(&offset).chars().count() + gap.len();
        let name_room = usize::from(area.width)
            .saturating_sub(2 + 8 + extras)
            .max(8);
        let name = ellipsize_start(name, name_room);
        let title = tile.title(&format!("{name}{gap}{offset}"));
        let title = match title.split_once(&offset) {
            Some((name, rest)) if !offset.is_empty() => Line::from(vec![
                Span::raw(name.to_string()),
                Span::styled(offset, style::OFFSET.not_dim()),
                Span::raw(rest.to_string()),
            ]),
            _ => Line::from(title),
        };

        // Whether the view follows the newest line sits in the top right corner, where the eye
        // looks for it: bright when following, plain when paused.
        let mode = if tile.is_history_view() {
            Span::styled(" history ", style::HISTORY)
        } else if tile.is_following() {
            Span::styled(" follow ", style::FOLLOW)
        } else {
            // Without color, paused is reverse video like follow: both are as easy to spot.
            let paused = if self.no_color {
                Style::new().bold().reversed()
            } else {
                style::PAUSED
            };
            Span::styled(" paused ", paused)
        };
        // The label sits on the border, and the dim of an unselected tile's border would fade
        // it into its own reverse video; it stays as clear as on the selected tile.
        let mode = if self.no_color {
            mode.patch_style(Style::new().not_dim())
        } else {
            mode
        };
        // Which tile is selected is also shown without color: bold border against a dim one.
        let border = if selected {
            if self.no_color {
                Style::new().bold()
            } else {
                style::SELECTED_FRAME
            }
        } else if self.no_color {
            Style::new().dim()
        } else {
            Style::new().dark_gray()
        };
        Block::bordered()
            .title(title)
            .title_top(Line::from(mode).right_aligned())
            .border_style(border)
    }
}

/// The thumb of a scrollbar: white, and not the dim of an unselected tile's border it sits on,
/// which would hide it without color.
const THUMB: Style = Style::new().fg(Color::White).remove_modifier(Modifier::DIM);

/// Scrollbars sit on the border, so they cost no space. They only appear when the content
/// doesn't fit, and only the thumb is drawn, in plain white so it stands out from the border:
/// no arrows, no track. `(height, width)` is the inside of the tile, `(x, max_x)` how far it is
/// and can be scrolled sideways.
fn render_scrollbars(
    frame: &mut Frame,
    tile: TileRef,
    area: Rect,
    (height, width): (usize, usize),
    (x, max_x): (usize, usize),
) {
    if let Some((positions, position)) = tile.vertical_extent(height) {
        let mut state = ScrollbarState::new(positions)
            .position(position)
            .viewport_content_length(height);
        // Box-drawing glyphs fill the whole cell and join the border, so the thumb has no
        // gaps between rows, even where the terminal adds line spacing (a `█` column does).
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .track_symbol(None)
            .end_symbol(None)
            .thumb_symbol("┃")
            .thumb_style(THUMB);
        let inside = area.inner(Margin {
            vertical: 1,
            horizontal: 0,
        });
        frame.render_stateful_widget(bar, inside, &mut state);
    }
    if max_x > 0 {
        let mut state = ScrollbarState::new(max_x + 1)
            .position(x)
            .viewport_content_length(width);
        let bar = Scrollbar::new(ScrollbarOrientation::HorizontalBottom)
            .begin_symbol(None)
            .track_symbol(None)
            .end_symbol(None)
            .thumb_symbol("━")
            .thumb_style(THUMB);
        let inside = area.inner(Margin {
            vertical: 0,
            horizontal: 1,
        });
        frame.render_stateful_widget(bar, inside, &mut state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::askpass::{Ask, Kind};

    fn plain(line: &Line) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn the_question_sits_at_the_bottom_with_the_answer_after_it_and_the_log_above() {
        let app = App::new();
        let mut source = Source::fake_stdin();
        let log = source.log_mut();
        let (ask, _answers) = Ask::for_test("deploy@web1's password: ", Kind::Secret);
        log.ask_for_test(ask);
        for c in "abc".chars() {
            log.type_char(c);
        }

        let lines = vec![
            Line::from("first"),
            Line::from("second"),
            Line::from("third"),
        ];
        let shown = app.with_question(source.log(), lines, 4);
        let rows: Vec<String> = shown.iter().map(plain).collect();
        assert_eq!(
            rows,
            ["first", "second", "third", "deploy@web1's password: ••• "]
        );

        // In a tile only three rows tall the log gives way: the question always shows.
        let shown = app.with_question(
            source.log(),
            vec![Line::from("a"), Line::from("b"), Line::from("c")],
            2,
        );
        assert_eq!(shown.len(), 2);
        assert!(plain(&shown[1]).starts_with("deploy@web1's password: "));
    }

    #[test]
    fn a_long_question_shows_its_last_lines_and_keeps_the_answer_on_the_last() {
        let app = App::new();
        let mut source = Source::fake_stdin();
        let log = source.log_mut();
        let text = "The authenticity of host 'web1' can't be established.\nED25519 key fingerprint is SHA256:abc.\nContinue (yes/no)? ";
        let (ask, _answers) = Ask::for_test(text, Kind::Confirm);
        log.ask_for_test(ask);
        log.type_char('y');

        let shown = app.with_question(source.log(), Vec::new(), 10);
        let rows: Vec<String> = shown.iter().map(plain).collect();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].starts_with("The authenticity"));
        assert_eq!(rows[2], "Continue (yes/no)? y ", "typed in the open");

        // Not enough room for all of it: the end of the question is what is kept.
        let shown = app.with_question(source.log(), Vec::new(), 2);
        assert!(plain(&shown[0]).starts_with("ED25519"));
        assert!(plain(&shown[1]).starts_with("Continue"));
    }
}
