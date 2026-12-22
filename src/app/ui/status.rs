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
    pub(in crate::app) fn stats_text(&self) -> String {
        let session = match &self.session_name {
            Some(name) => format!("{name} · "),
            None => "unnamed session · ".to_string(),
        };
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
                // A filter's matches are in its own title, next to it.
                format!(
                    "{session}{} · {} · {}",
                    count(main.total_lines(), "line", "lines"),
                    rate_text(source.rate()),
                    count(source.tiles().len() as u64 - 1, "filter", "filters"),
                )
            }
        }
    }

    /// What the status line says when nothing else does, all of it (for tests).
    #[cfg(test)]
    pub(in crate::app) fn hint(&self) -> String {
        fit_parts(&self.hint_parts(), usize::MAX)
    }

    /// The parts of the hint, each with how much it matters: 0 must stay, 1 goes when there is
    /// no room, 2 before it, 3 first. A narrow terminal drops parts rather than cutting one in two.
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
        // A box has its keys in its own border.
        if self.stats_box.is_some()
            || self.errors_box.is_some()
            || self.markers_box.is_some()
            || self.sources_box.is_some()
        {
            return Vec::new();
        }

        // What is on, then its keys, then the same ending everywhere: `: command` leads to every
        // command, `? help` to every key. When the line is short, the ending goes first.
        let overview = self.current_source().is_none();
        let target = self.target_index();
        let in_filter = !overview && self.tile_ref(target).is_some_and(Tile::is_filter);
        let can_copy = self.current_rows(target).is_some();
        let mut list = Vec::new();
        if let Some(highlight) = &self.highlight {
            // Written as it was typed: `/` says it is a search.
            list.push((format!("/{} (Esc clears)", highlight.label()), 0));
            list.extend(parts(&[("n/N next", 0)]));
            if can_copy {
                list.extend(parts(&[("c copy", 1)]));
            }
            list.extend(parts(&[(": command", 1), ("? help", 2)]));
            return list;
        }
        if in_filter {
            list.extend(parts(&[("n/N matches", 0)]));
        }
        if can_copy {
            list.extend(parts(&[("c copy", 1)]));
        }
        list.extend(parts(&[(": command", 0), ("/ search", 0)]));
        if !in_filter {
            list.extend(parts(&[("& filter", 0)]));
        }
        // Nice to know when there is room, but less than `? help`.
        list.extend(parts(&[("E errors", 3)]));
        if overview {
            list.extend(parts(&[("Enter open", 1), ("? help", 2), ("q quit", 1)]));
        } else {
            list.extend(parts(&[("? help", 2), ("q back", 2)]));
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
            // Without color, bold is what tells an error from what happened.
            Some(notice) if notice.is_error && self.no_color => {
                Span::from(ellipsize_end(&notice.text, room)).bold()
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
