//! The filters box (`:filters`, or `f` in the sources box): the filter tiles of one source,
//! what each looks for and how much it found. As in the sources box: Enter focuses one in its
//! tab, `a` adds one, `e` changes what it looks for, `d d` closes it and `J`/`K` move it.

use super::keys::list::ListKey;
use super::ui::list_box::ListMouse;
use crate::app::overlay::{BoxKind, Overlay};
use crossterm::event::{KeyCode, KeyEvent, MouseEvent};

use super::keys::Prompt;
use super::{App, Areas, NO_SOURCE};
use crate::command::{self, Command};

/// The filters box, while it is open.
pub(super) struct FiltersBox {
    /// Whose filters: a position in `App::sources`.
    pub(super) source: usize,
    /// The highlighted row: filter tile `highlighted + 1` (tile 0 is the main tile).
    pub(super) highlighted: usize,
    /// `d` was pressed once on this row: a second `d` closes it.
    pub(super) closing: Option<usize>,
    /// What the `&` prompt it opened is for: a new filter, or a new condition for a tile.
    pub(super) prompt_for: Option<PromptFor>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PromptFor {
    /// `a`: a new filter tile, over the whole log.
    Adding,
    /// `e`: filter tile `n` looks for something else.
    Changing(usize),
}

impl App {
    /// `:filters`: the filter tiles of the source of the open tab (on the overview, the
    /// selected one; in the sources box, the highlighted one).
    pub(super) fn open_filters_box(&mut self) {
        let source = self.here();
        if source >= self.sources.len() {
            self.error(NO_SOURCE);
            return;
        }
        self.overlays.close(BoxKind::Help);
        // The filter tile that has the focus starts out highlighted.
        let focus = self.sources[source].focus();
        self.overlays.open(Overlay::Filters(FiltersBox {
            source,
            highlighted: focus.saturating_sub(1),
            closing: None,
            prompt_for: None,
        }));
    }

    /// How many filter tiles the box lists.
    pub(super) fn filters_in_box(&self) -> usize {
        self.overlays
            .filters_box()
            .and_then(|open| self.sources.get(open.source))
            .map_or(0, |source| source.tiles().len() - 1)
    }

    fn highlight_filter(&mut self, row: usize) {
        let last = self.filters_in_box().saturating_sub(1);
        if let Some(open) = self.overlays.filters_box_mut() {
            open.highlighted = row.min(last);
        }
    }

    pub(super) fn on_filters_box_key(&mut self, key: KeyEvent, areas: &Areas) {
        let Some(open) = self.overlays.filters_box_mut() else {
            return;
        };
        let (source, row) = (open.source, open.highlighted);
        // A `d` waits for a second `d`; any other key forgets it.
        let closing = open.closing.take();
        let count = self.filters_in_box();
        let tile = row + 1;

        match ListKey::of(&key) {
            Some(ListKey::Move(step)) => {
                let page = self.filters_list(areas.screen).visible;
                return self.highlight_filter(step.from(row, count, page));
            }
            Some(ListKey::Close) => return self.overlays.close(BoxKind::Filters),
            Some(ListKey::Help) => return self.open_help(),
            Some(ListKey::Choose) if row < count => return self.open_filter_tile(source, tile),
            Some(ListKey::Choose) => return,
            None => {}
        }
        match key.code {
            // The key that opened the box (in the sources box) closes it.
            KeyCode::Char('f') => self.overlays.close(BoxKind::Filters),
            // The prompts keep the box open underneath: Enter or Esc comes back to it.
            KeyCode::Char('a') => self.prompt_from_filters_box(PromptFor::Adding, ""),
            KeyCode::Char('e') if row < count => {
                let typed = self.sources[source].tiles()[tile]
                    .filter()
                    .and_then(|filter| filter.specs().pop())
                    .map(|spec| spec.as_typed())
                    .unwrap_or_default();
                self.prompt_from_filters_box(PromptFor::Changing(tile), &typed);
            }
            KeyCode::Char('d') if closing == Some(row) && row < count => {
                let label = self.filter_label(source, tile);
                if self.sources[source].close_filter(tile) {
                    self.highlight_filter(row);
                    self.info(format!("closed the filter tile {label}"));
                }
            }
            KeyCode::Char('d') if row < count => {
                let label = self.filter_label(source, tile);
                if let Some(open) = self.overlays.filters_box_mut() {
                    open.closing = Some(row);
                }
                self.info(format!("press d again to close {label}"));
            }
            KeyCode::Char(c @ ('J' | 'K')) => {
                if let Some(to) = self.sources[source].move_filter(tile, c == 'J') {
                    self.highlight_filter(to - 1);
                }
            }
            _ => {}
        }
    }

    /// The mouse while the box is open: a click picks a row (a click on the highlighted row
    /// focuses its tile), the wheel moves the highlight, a click outside closes the box.
    pub(super) fn on_filters_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let Some(open) = self.overlays.filters_box() else {
            return;
        };
        let (source, row) = (open.source, open.highlighted);
        match self.filters_list(areas.screen).mouse(mouse) {
            ListMouse::Down => self.highlight_filter(row + 1),
            ListMouse::Up => self.highlight_filter(row.saturating_sub(1)),
            ListMouse::Click(clicked) if clicked == row => self.open_filter_tile(source, row + 1),
            ListMouse::Click(clicked) => self.highlight_filter(clicked),
            ListMouse::Outside => self.overlays.close(BoxKind::Filters),
            ListMouse::Left | ListMouse::Right | ListMouse::Nothing => {}
        }
    }

    /// Enter: the tab of the source, with filter tile `tile` focused. The boxes close.
    fn open_filter_tile(&mut self, source: usize, tile: usize) {
        self.overlays.close(BoxKind::Filters);
        self.overlays.close(BoxKind::Sources);
        self.tab = source + 1;
        self.selected = source;
        self.sources[source].set_focus(tile);
    }

    /// `&` from the box: what is entered goes to the box's source, not to a tile in view.
    fn prompt_from_filters_box(&mut self, purpose: PromptFor, text: &str) {
        if let Some(open) = self.overlays.filters_box_mut() {
            open.prompt_for = Some(purpose);
        }
        self.open_prompt(Prompt::Filter);
        self.prompt.input.set(text);
    }

    /// The `&` prompt the box opened, entered: a new filter tile from the whole log, or the
    /// changed condition of a tile. Returns `false` if the prompt wasn't the box's.
    pub(super) fn submit_filter_from_box(&mut self, text: &str) -> bool {
        let Some(open) = self.overlays.filters_box_mut() else {
            return false;
        };
        let Some(purpose) = open.prompt_for.take() else {
            return false;
        };
        let source = open.source;
        let spec = match command::parse(&format!("filter {text}")) {
            Ok(Command::Filter { spec, .. }) => spec,
            Ok(_) => return true,
            Err(err) => {
                self.error(err.to_string());
                return true;
            }
        };
        let result = match purpose {
            PromptFor::Adding => self.sources[source].open_root_filter(&spec),
            PromptFor::Changing(tile) => self.sources[source].replace_filter(tile, &spec),
        };
        let tile = match purpose {
            PromptFor::Adding => self.sources[source].tiles().len() - 1,
            PromptFor::Changing(tile) => tile,
        };
        match result {
            Ok(()) => {
                self.highlight_filter(tile - 1);
                let label = self.filter_label(source, tile);
                match purpose {
                    PromptFor::Adding => self.info(format!("opened a filter tile for {label}")),
                    PromptFor::Changing(_) => {
                        self.info(format!("the filter tile looks for {label}"))
                    }
                }
            }
            Err(err) => self.error(format!("{err:#}")),
        }
        true
    }

    /// Esc in the prompt the box opened: back to the box as it was.
    pub(super) fn forget_filters_prompt(&mut self) {
        if let Some(open) = self.overlays.filters_box_mut() {
            open.prompt_for = None;
        }
    }

    /// What filter tile `tile` of source `source` looks for, as its title says it.
    fn filter_label(&self, source: usize, tile: usize) -> String {
        self.sources
            .get(source)
            .and_then(|source| source.tiles().get(tile))
            .and_then(|tile| tile.filter())
            .map(|filter| filter.label())
            .unwrap_or_default()
    }
}
