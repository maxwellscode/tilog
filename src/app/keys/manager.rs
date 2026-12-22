//! Keys and mouse in the sources box: move the highlight, open, add, edit, close, reorder.

use super::Prompt;
use super::list::ListKey;
use crate::app::ui::list_box::ListMouse;
use crate::app::{App, Areas};
use crossterm::event::{KeyCode, KeyEvent, MouseEvent};

impl App {
    pub(in crate::app) fn on_sources_box_key(&mut self, key: KeyEvent, areas: &Areas) {
        let Some(sources_box) = self.overlays.sources_box_mut() else {
            return;
        };
        let row = sources_box.highlighted;
        // A `d` waits for a second `d`; any other key forgets it.
        let closing = sources_box.closing.take();
        let rows = self.sources.len();

        match ListKey::of(&key) {
            Some(ListKey::Move(step)) => {
                let page = self.sources_list(areas.screen).visible;
                self.highlight_row(step.from(row, rows, page));
                return;
            }
            Some(ListKey::Close) => return self.close_sources_box(),
            Some(ListKey::Help) => return self.open_help(),
            Some(ListKey::Choose) => {
                if row < rows {
                    self.close_sources_box();
                    self.tab = row + 1;
                }
                return;
            }
            None => {}
        }
        match key.code {
            // The key that opened the box closes it.
            KeyCode::Char('S') => self.close_sources_box(),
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
                    if let Some(sources_box) = self.overlays.sources_box_mut() {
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
        if let Some(sources_box) = self.overlays.sources_box_mut() {
            sources_box.highlighted = row;
        }
        self.clamp_highlight();
    }

    /// The mouse while the box is open: a click picks a row (a click on the highlighted row
    /// opens it), the wheel moves the highlight. Nothing reaches the tiles underneath.
    pub(in crate::app) fn on_sources_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let Some(sources_box) = self.overlays.sources_box() else {
            return;
        };
        let row = sources_box.highlighted;
        match self.sources_list(areas.screen).mouse(mouse) {
            ListMouse::Down => self.highlight_row(row + 1),
            ListMouse::Up => self.highlight_row(row.saturating_sub(1)),
            ListMouse::Click(clicked) if clicked == row => {
                self.close_sources_box();
                self.tab = row + 1;
            }
            ListMouse::Click(clicked) => self.highlight_row(clicked),
            ListMouse::Outside => self.close_sources_box(),
            ListMouse::Left | ListMouse::Right | ListMouse::Nothing => {}
        }
    }
}
