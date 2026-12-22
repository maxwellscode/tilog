//! Keys and mouse in the markers box: move the highlight, jump to a marker, add one, `:stats`
//! from one, remove one or all. Rows are in the box's order (`App::markers_in_box_order`).

use super::Prompt;
use super::list::ListKey;
use crate::app::marker::Removing;
use crate::app::overlay::BoxKind;
use crate::app::ui::list_box::ListMouse;
use crate::app::{App, Areas};
use crossterm::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind};

impl App {
    pub(in crate::app) fn on_markers_box_key(&mut self, key: KeyEvent, areas: &Areas) {
        let Some(markers_box) = self.overlays.markers_box_mut() else {
            return;
        };
        let row = markers_box.highlighted;
        // A `d` or `D` waits for a second one; any other key forgets it.
        let removing = markers_box.removing.take();
        let rows = self.markers.len();

        match ListKey::of(&key) {
            Some(ListKey::Move(step)) => {
                // A marker takes two lines of the box: its own and the time to the next one.
                let lines = self.markers_box_lines();
                let page = self.markers_list(areas.screen, &lines).visible / 2;
                return self.highlight_marker(step.from(row, rows, page));
            }
            Some(ListKey::Close) => return self.overlays.close(BoxKind::Markers),
            Some(ListKey::Help) => return self.open_help(),
            Some(ListKey::Choose) => return self.jump_to_marker(row),
            None => {}
        }
        match key.code {
            // The prompt opens over the box; after it, the box shows the new marker.
            KeyCode::Char('a') => {
                self.open_prompt(Prompt::Command);
                self.prompt.input.set("marker ");
            }
            // `:stats #deploy` to adapt: `..#verify` for a phase, or run as it is.
            KeyCode::Char('s') => {
                if let Some(index) = self.marker_at_row(row) {
                    let text = format!("stats #{}", self.markers[index].name);
                    self.open_prompt(Prompt::Command);
                    self.prompt.input.set(&text);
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
        if let Some(markers_box) = self.overlays.markers_box_mut() {
            markers_box.highlighted = row.min(last);
        }
    }

    /// Closes the box and jumps to where the marker at `row` is, as `:goto rollout` does.
    fn jump_to_marker(&mut self, row: usize) {
        if let Some(marker) = self.marker_at_row(row).map(|i| &self.markers[i]) {
            let name = marker.name.clone();
            self.overlays.close(BoxKind::Markers);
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
        if let Some(markers_box) = self.overlays.markers_box_mut() {
            markers_box.removing = Some(removing);
        }
        self.info(text);
    }

    /// The mouse while the box is open: a click picks a row (a click on the highlighted row
    /// jumps to it), the wheel moves the highlight. Nothing reaches the tiles underneath.
    pub(in crate::app) fn on_markers_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let Some(markers_box) = self.overlays.markers_box() else {
            return;
        };
        let row = markers_box.highlighted;
        // A pending `d` or `D` is forgotten, as with any key.
        if matches!(mouse.kind, MouseEventKind::Down(_))
            && let Some(markers_box) = self.overlays.markers_box_mut()
        {
            markers_box.removing = None;
        }
        let lines = self.markers_box_lines();
        match self.markers_list(areas.screen, &lines).mouse(mouse) {
            ListMouse::Down => self.highlight_marker(row + 1),
            ListMouse::Up => self.highlight_marker(row.saturating_sub(1)),
            // A click on a line between markers picks nothing.
            ListMouse::Click(line) => match lines[line].0 {
                Some(clicked) if clicked == row => self.jump_to_marker(row),
                Some(clicked) => self.highlight_marker(clicked),
                None => {}
            },
            ListMouse::Outside => self.overlays.close(BoxKind::Markers),
            ListMouse::Left | ListMouse::Right | ListMouse::Nothing => {}
        }
    }
}
