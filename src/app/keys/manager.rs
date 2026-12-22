//! Keys and mouse in the sources box: move the highlight, open, add, edit, close, reorder.

use super::Prompt;
use crate::app::{App, Areas};
use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

impl App {
    pub(in crate::app) fn on_sources_box_key(&mut self, key: KeyEvent) {
        let Some(sources_box) = &mut self.sources_box else {
            return;
        };
        let row = sources_box.highlighted;
        // A `d` waits for a second `d`; any other key forgets it.
        let closing = sources_box.closing.take();
        let last = self.sources.len().saturating_sub(1);

        match key.code {
            KeyCode::Char('q' | 'S') | KeyCode::Esc => self.close_sources_box(),
            KeyCode::Char('?') => {
                self.show_help = true;
                self.help_scroll = 0;
            }
            KeyCode::Char('j') | KeyCode::Down => self.highlight_row(row + 1),
            KeyCode::Char('k') | KeyCode::Up => self.highlight_row(row.saturating_sub(1)),
            KeyCode::Char('g') | KeyCode::Home => self.highlight_row(0),
            KeyCode::Char('G') | KeyCode::End => self.highlight_row(last),
            KeyCode::Enter if row < self.sources.len() => {
                self.close_sources_box();
                self.tab = row + 1;
            }
            // The prompts keep the box open underneath: Enter or Esc comes back to it.
            KeyCode::Char('a') => {
                self.open_prompt(Prompt::Command);
                self.prompt.input.set("add ");
            }
            KeyCode::Char('e') => match (self.sources.get(row), self.edit_text(row)) {
                (Some(_), Some(text)) => {
                    self.open_prompt(Prompt::Command);
                    self.prompt.input.set(&format!("edit {text}"));
                }
                (Some(source), None) => {
                    self.error(format!("{} has no path to change", source.name()));
                }
                (None, _) => {}
            },
            // Its filter tiles, in a box over this one.
            KeyCode::Char('f') if row < self.sources.len() => self.open_filters_box(),
            KeyCode::Char('d') if closing == Some(row) => {
                if let Some(name) = self.close_source(row) {
                    self.info(format!("closed {name}"));
                }
            }
            KeyCode::Char('d') => {
                if let Some(source) = self.sources.get(row) {
                    let name = source.name().to_string();
                    if let Some(sources_box) = &mut self.sources_box {
                        sources_box.closing = Some(row);
                    }
                    self.info(format!("press d again to close {name}"));
                }
            }
            KeyCode::Char(c @ ('J' | 'K')) => {
                if let Some(to) = self.move_source(row, c == 'J') {
                    self.highlight_row(to);
                }
            }
            _ => {}
        }
    }

    fn highlight_row(&mut self, row: usize) {
        if let Some(sources_box) = &mut self.sources_box {
            sources_box.highlighted = row;
        }
        self.clamp_highlight();
    }

    /// The mouse while the box is open: a click picks a row (a click on the highlighted row
    /// opens it), the wheel moves the highlight. Nothing reaches the tiles underneath.
    pub(in crate::app) fn on_sources_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let Some(sources_box) = &self.sources_box else {
            return;
        };
        let row = sources_box.highlighted;
        match mouse.kind {
            MouseEventKind::ScrollDown => self.highlight_row(row + 1),
            MouseEventKind::ScrollUp => self.highlight_row(row.saturating_sub(1)),
            MouseEventKind::Down(MouseButton::Left) => {
                let at = Position::new(mouse.column, mouse.row);
                match self.sources_box_row_at(areas.screen, at) {
                    Some(clicked) if clicked == row => {
                        self.close_sources_box();
                        self.tab = row + 1;
                    }
                    Some(clicked) => self.highlight_row(clicked),
                    // A click outside the box closes it.
                    None if !self.sources_box_area(areas.screen).contains(at) => {
                        self.close_sources_box();
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }
}
