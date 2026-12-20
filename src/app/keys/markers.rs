//! Keys and mouse in the markers box: move the highlight, jump to a marker, count from it, add
//! one, remove one or all. Rows are in the box's order (`App::markers_in_box_order`).

use super::Prompt;
use crate::app::marker::Removing;
use crate::app::{App, Areas};
use crate::command::{Between, Moment, StatsWindow};
use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

impl App {
    pub(in crate::app) fn on_markers_box_key(&mut self, key: KeyEvent) {
        let Some(markers_box) = &mut self.markers_box else {
            return;
        };
        let row = markers_box.highlighted;
        // A `d` or `D` waits for a second one; any other key forgets it.
        let removing = markers_box.removing.take();
        let last = self.markers.len().saturating_sub(1);

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.markers_box = None,
            KeyCode::Char('?') => {
                self.show_help = true;
                self.help_scroll = 0;
            }
            KeyCode::Char('j') | KeyCode::Down => self.highlight_marker(row + 1),
            KeyCode::Char('k') | KeyCode::Up => self.highlight_marker(row.saturating_sub(1)),
            KeyCode::Char('g') | KeyCode::Home => self.highlight_marker(0),
            KeyCode::Char('G') | KeyCode::End => self.highlight_marker(last),
            KeyCode::Enter => self.jump_to_marker(row),
            // The prompt opens over the box; after it, the box shows the new marker.
            KeyCode::Char('a') => {
                self.open_prompt(Prompt::Command);
                self.prompt.input.set("marker ");
            }
            KeyCode::Char('s') => {
                if let Some(marker) = self.marker_at_row(row).map(|i| &self.markers[i]) {
                    let name = marker.name.clone();
                    self.markers_box = None;
                    self.stats(StatsWindow::Between(Between {
                        from: Moment::Marker(name),
                        to: None,
                    }));
                }
            }
            KeyCode::Char('d') if removing == Some(Removing::One(row)) => {
                if let Some(index) = self.marker_at_row(row) {
                    self.remove_marker(index);
                }
            }
            KeyCode::Char('d') => self.ask_to_remove(Removing::One(row)),
            KeyCode::Char('D') if removing == Some(Removing::All) => self.remove_all_markers(),
            KeyCode::Char('D') => self.ask_to_remove(Removing::All),
            _ => {}
        }
    }

    fn highlight_marker(&mut self, row: usize) {
        let last = self.markers.len().saturating_sub(1);
        if let Some(markers_box) = &mut self.markers_box {
            markers_box.highlighted = row.min(last);
        }
    }

    /// Closes the box and jumps to where the marker at `row` is, as `:goto rollout` does.
    fn jump_to_marker(&mut self, row: usize) {
        if let Some(marker) = self.marker_at_row(row).map(|i| &self.markers[i]) {
            let name = marker.name.clone();
            self.markers_box = None;
            self.goto_marker(&name);
        }
    }

    /// The first `d` or `D`: says what a second one does.
    fn ask_to_remove(&mut self, removing: Removing) {
        let text = match removing {
            Removing::One(row) => match self.marker_at_row(row).map(|i| &self.markers[i]) {
                Some(marker) => format!("press d again to remove #{}", marker.name),
                None => return,
            },
            Removing::All if self.markers.len() == 1 => "press D again to remove the marker".into(),
            Removing::All => format!("press D again to remove all {} markers", self.markers.len()),
        };
        if let Some(markers_box) = &mut self.markers_box {
            markers_box.removing = Some(removing);
        }
        self.info(text);
    }

    /// The mouse while the box is open: a click picks a row (a click on the highlighted row
    /// jumps to it), the wheel moves the highlight. Nothing reaches the tiles underneath.
    pub(in crate::app) fn on_markers_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let Some(markers_box) = &self.markers_box else {
            return;
        };
        let row = markers_box.highlighted;
        // A pending `d` or `D` is forgotten, as with any key.
        if matches!(mouse.kind, MouseEventKind::Down(_))
            && let Some(markers_box) = &mut self.markers_box
        {
            markers_box.removing = None;
        }
        match mouse.kind {
            MouseEventKind::ScrollDown => self.highlight_marker(row + 1),
            MouseEventKind::ScrollUp => self.highlight_marker(row.saturating_sub(1)),
            MouseEventKind::Down(MouseButton::Left) => {
                let at = Position::new(mouse.column, mouse.row);
                match self.markers_box_row_at(areas.screen, at) {
                    Some(clicked) if clicked == row => self.jump_to_marker(row),
                    Some(clicked) => self.highlight_marker(clicked),
                    // A click outside the box closes it.
                    None if !self.markers_box_area(areas.screen).contains(at) => {
                        self.markers_box = None;
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }
}
