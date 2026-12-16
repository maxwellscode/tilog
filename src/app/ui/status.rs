//! The bottom line: the prompt, or a message and the stats.

use super::text::{count, ellipsize_end, rate_text};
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

    /// What the status line says when nothing else does: the keys that matter here.
    pub(in crate::app) fn hint(&self) -> String {
        if let Some(index) = self.asking_index() {
            return format!(
                "{} asks: type the answer · Enter sends · Esc gives up · Tab next tile",
                self.sources[index].name()
            );
        }
        if self.sources_box.is_some() {
            return "Enter open · a add · e change path · d d close · J/K move · q close"
                .to_string();
        }
        if let Some(highlight) = &self.highlight {
            return format!("“{}” · n/N next/previous · Esc clears", highlight.label());
        }
        let in_filter = self.tab > 0
            && self
                .tile_ref(self.target_index())
                .is_some_and(Tile::is_filter);
        if in_filter {
            return "scroll, then n/N step from there · Tab, G: main tile back to live · +/- size · ? help · q back"
                .to_string();
        }
        if self.current_source().is_some() {
            "/ search · & filter · : command · ? help · q back".to_string()
        } else {
            "/ search · : command · Enter open · S sources · ? help · q quit".to_string()
        }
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
            None => Span::from(ellipsize_end(&self.hint(), room)).dark_gray(),
        };
        frame.render_widget(Line::from(left), area);
        if show_stats {
            let stats = Span::styled(stats, Style::new().dark_gray());
            frame.render_widget(Line::from(stats).right_aligned(), area);
        }
    }

    // ---- popups ------------------------------------------------------------------------
}
