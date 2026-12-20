//! The bottom line: the prompt, or a message and the stats.

use super::text::{count, ellipsize_end, fit_parts, rate_text};
use crate::app::App;
use crate::source::Source;
use crate::tile::Tile;
use ratatui::Frame;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::text::Span;

impl App {
    /// The numbers for whatever the screen is showing.
    pub(super) fn stats_text(&self) -> String {
        let session = self
            .session_name
            .as_ref()
            .map_or(String::new(), |name| format!("session {name} · "));
        match self.current_source() {
            None => {
                let lines: u64 = self.sources.iter().map(|s| s.main().total_lines()).sum();
                let rate: f64 = self.sources.iter().map(Source::rate).sum();
                format!(
                    "{session}{} · {} · {}",
                    count(self.sources.len() as u64, "source", "sources"),
                    count(lines, "line", "lines"),
                    rate_text(rate)
                )
            }
            Some(source) => {
                let main = source.main();
                let mut text = format!(
                    "{session}{} · {} · {}",
                    count(main.total_lines(), "line", "lines"),
                    rate_text(source.rate()),
                    count(source.tiles().len() as u64 - 1, "filter", "filters"),
                );
                // If a filter tile is focused, its match count too.
                if let Some(matches) = source.tiles()[source.focus()].matches() {
                    text += &format!(" · {}", count(matches as u64, "match", "matches"));
                }
                text
            }
        }
    }

    /// What the status line says when nothing else does, all of it (for tests).
    #[cfg(test)]
    pub(in crate::app) fn hint(&self) -> String {
        fit_parts(&self.hint_parts(), usize::MAX)
    }

    /// The parts of the hint, each with how much it matters: 0 must stay, 1 goes when there is
    /// no room, 2 goes first. A narrow terminal drops parts rather than cutting one in two.
    fn hint_parts(&self) -> Vec<(String, u8)> {
        let parts = |list: &[(&str, u8)]| -> Vec<(String, u8)> {
            list.iter()
                .map(|&(text, rank)| (text.to_string(), rank))
                .collect()
        };
        if let Some(index) = self.asking_index() {
            let mut list = vec![(
                format!("{} asks: type the answer", self.sources[index].name()),
                0,
            )];
            list.extend(parts(&[
                ("Enter sends", 0),
                ("Esc gives up", 1),
                ("Tab next tile", 2),
            ]));
            return list;
        }
        if self.stats_box.is_some() {
            return parts(&[("r count again", 0), ("q close", 0)]);
        }
        if self.markers_box.is_some() {
            return parts(&[
                ("Enter jump", 0),
                ("s count from it", 1),
                ("d d remove", 1),
                ("D D remove all", 2),
                ("q close", 0),
            ]);
        }
        if self.sources_box.is_some() {
            return parts(&[
                ("Enter open", 0),
                ("a add", 1),
                ("e change path", 1),
                ("d d close", 1),
                ("J/K move", 2),
                ("q close", 0),
            ]);
        }
        if let Some(highlight) = &self.highlight {
            let mut list = vec![(format!("“{}”", highlight.label()), 0)];
            list.extend(parts(&[("n/N next/previous", 0)]));
            if self.current_rows(self.target_index()).is_some() {
                list.extend(parts(&[("c copy", 1)]));
            }
            list.extend(parts(&[("Esc clears", 1)]));
            return list;
        }
        let target = self.tile_ref(self.target_index());
        let in_filter = self.tab > 0 && target.is_some_and(Tile::is_filter);
        // Once n/N or a jump marked a line, it can be copied.
        let copy: &[(&str, u8)] = if self.current_rows(self.target_index()).is_some() {
            &[("c copy", 1)]
        } else {
            &[]
        };
        if in_filter {
            let mut list = parts(&[
                (": command", 0),
                ("/ search", 0),
                ("& filter", 0),
                ("n/N step from window", 0),
            ]);
            list.extend(parts(copy));
            list.extend(parts(&[("+/- size", 1), ("? help", 1)]));
            return list;
        }
        // `:` first: its menu shows every command, so it leads to everything else.
        let mut list = parts(&[(": command", 0), ("/ search", 0), ("& filter", 0)]);
        if self.current_source().is_none() {
            list.extend(parts(&[("Enter open", 0)]));
        }
        list.extend(parts(copy));
        list.extend(parts(&[("+/- size", 1), ("? help", 1)]));
        if self.current_source().is_none() {
            list.extend(parts(&[("q quit", 0)]));
        }
        list
    }

    /// One line, like the bottom line of `less`: the open prompt, or a message (left) and the
    /// stats (right).
    pub(super) fn render_status(&self, frame: &mut Frame, area: Rect) {
        if let Some(prompt) = self.prompt.open {
            // The text may be longer than the line: show the part around the cursor.
            let room = usize::from(area.width).saturating_sub(1).max(1);
            let cursor = self.prompt.input.cursor();
            let offset = (cursor + 1).saturating_sub(room);
            let text: String = self
                .prompt
                .input
                .text()
                .chars()
                .skip(offset)
                .take(room)
                .collect();

            let line = Line::from(vec![
                Span::from(prompt.prefix().to_string()).cyan().bold(),
                Span::raw(text),
            ]);
            frame.render_widget(line, area);
            // +1 for the prefix. Text is assumed to be one column per character.
            let x = area.x + 1 + u16::try_from(cursor - offset).unwrap_or(0);
            frame.set_cursor_position(Position::new(x, area.y));
            return;
        }

        let stats = self.stats_text();
        let width = usize::from(area.width);
        let stats_width = stats.chars().count();
        // On a narrow terminal the message matters more than the numbers.
        let show_stats = width >= stats_width + 24;
        let room = if show_stats {
            width - stats_width - 2
        } else {
            width
        };

        let left = match &self.notice {
            _ if self.save_question.is_some() => {
                let question = "save current session? (y/n, Esc cancels)";
                Span::from(ellipsize_end(question, room)).yellow().bold()
            }
            Some(notice) if notice.is_error => Span::from(ellipsize_end(&notice.text, room)).red(),
            Some(notice) => Span::from(ellipsize_end(&notice.text, room)).green(),
            None => {
                Span::from(ellipsize_end(&fit_parts(&self.hint_parts(), room), room)).dark_gray()
            }
        };
        frame.render_widget(Line::from(left), area);
        if show_stats {
            let stats = Span::styled(stats, Style::new().dark_gray());
            frame.render_widget(Line::from(stats).right_aligned(), area);
        }
    }

    // ---- popups ------------------------------------------------------------------------
}
