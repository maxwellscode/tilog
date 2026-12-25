//! Keys and mouse. tilog has two modes, like `less` and `vim`:
//!
//! * **Normal**: every key navigates. `j k Space b g G ...` scroll, `Tab` selects a window.
//! * **Prompt**: opened by `/` (search), `&` (filter) or `:` (command). The status line becomes
//!   a text box. `Enter` runs it, `Esc` cancels.

pub(in crate::app) mod list;
use list::{ListKey, Step};
mod manager;
mod markers;
mod mouse;
mod normal;
mod prompt;

use crate::app::confirm::Confirm;
use crate::app::overlay::{BoxKind, Overlay};
use crate::app::{App, Areas, INFO_SECONDS};
use crate::input::one_line;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::{Duration, Instant};

/// How soon the second Ctrl+C must follow the first to quit: as long as the notice saying so
/// stays on the status line.
pub(super) const QUIT_WINDOW: Duration = Duration::from_secs(INFO_SECONDS);

/// What the open prompt is for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Prompt {
    /// `/`: mark text, jump to the first match.
    Search,
    /// `&`: open a filter tile.
    Filter,
    /// `:`: run a command.
    Command,
}

impl Prompt {
    pub(super) fn prefix(self) -> char {
        match self {
            Self::Search => '/',
            Self::Filter => '&',
            Self::Command => ':',
        }
    }
}

impl App {
    /// While a source has its tab open, the overview selects it: back there, `:report`,
    /// `:close` and Enter act on the source just seen, not on one selected long before.
    pub(super) fn select_open_tab(&mut self) {
        if let Some(index) = self.tab.checked_sub(1) {
            self.selected = index.min(self.sources.len().saturating_sub(1));
        }
    }

    /// While a source of the overview (or the tab that is open) asks `ssh`'s question, typing
    /// answers it: Enter sends, Esc gives up. Tab and the Alt keys still work, so another tile can be
    /// chosen (Ctrl+C never gets here). Returns whether the key was used.
    fn answer_question(&mut self, key: KeyEvent) -> bool {
        let Some(index) = self.asking_index() else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if alt || matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            return false;
        }
        let Some(log) = self.sources.get_mut(index).map(|source| source.log_mut()) else {
            return false;
        };
        match key.code {
            KeyCode::Enter => log.submit_answer(),
            KeyCode::Esc => log.cancel_answer(),
            KeyCode::Backspace => log.erase_char(),
            KeyCode::Char(c) if !ctrl => log.type_char(c),
            _ => {}
        }
        true
    }

    pub(super) fn on_key(&mut self, key: KeyEvent, areas: &Areas) {
        self.select_open_tab();
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.on_ctrl_c(Instant::now());
            return;
        }
        self.take_question();
        // Any key ends a search that is still running; Esc does nothing else then.
        if self.stop_search() && key.code == KeyCode::Esc {
            self.info("search stopped");
            return;
        }
        if self.overlays.is_open(BoxKind::Help) {
            self.on_help_key(key, areas);
            return;
        }
        self.notice = None;
        self.selection.clear();
        if self.session.question().is_some() {
            self.on_save_question_key(key);
            return;
        }
        // The box on top gets the keys, unless a prompt it opened is in front of it.
        if self.prompt.open.is_none() {
            match self.overlays.top() {
                Some(BoxKind::Stats) => return self.on_stats_box_key(key, areas),
                Some(BoxKind::Errors) => return self.on_errors_box_key(key, areas),
                Some(BoxKind::Filters) => return self.on_filters_box_key(key, areas),
                Some(BoxKind::Sources) => return self.on_sources_box_key(key, areas),
                Some(BoxKind::Markers) => return self.on_markers_box_key(key, areas),
                Some(BoxKind::Help) | None => {}
            }
        }
        if self.prompt.open.is_none() && self.answer_question(key) {
            return;
        }
        if self.prompt.open.is_none() && self.on_resize_key(key, areas) {
            return;
        }

        let target = self.target_index();
        let (height, width) = (areas.tile_height(target), areas.tile_width(target));
        match self.prompt.open {
            Some(prompt) => self.on_prompt_key(prompt, key),
            None => self.on_normal_key(key, height, width, areas.tile_height(0)),
        }
        // The box of matches stays while you move through it (arrows) or press Tab again;
        // any other key closes it. Typing a marker after `#` lists the markers it may be.
        if !matches!(key.code, KeyCode::Tab | KeyCode::Up | KeyCode::Down) {
            self.prompt.candidates.clear();
            let typed = matches!(
                key.code,
                KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
            ) && !key.modifiers.contains(KeyModifiers::CONTROL);
            if typed {
                self.offer_markers();
            }
        }
        self.refresh_preview();
    }

    /// Pasted text is text, never keys: `:add ...` and a line break on the clipboard would
    /// otherwise run as a command. It goes into the open prompt or the answer to a question of
    /// `ssh`, and Enter is still up to the user. Anywhere else there is no place for it.
    pub(super) fn on_paste(&mut self, text: &str) {
        self.select_open_tab();
        self.selection.clear();
        self.stop_search();
        if self.prompt.open.is_some() {
            self.notice = None;
            self.prompt.recall.stop();
            self.prompt.input.insert(text);
            self.prompt.menu_selected = 0;
            self.prompt.candidates.clear();
            self.offer_markers();
            self.refresh_preview();
            return;
        }
        let nothing_in_front = self.overlays.top().is_none() && self.session.question().is_none();
        if nothing_in_front
            && let Some(index) = self.asking_index()
            && let Some(source) = self.sources.get_mut(index)
        {
            for c in one_line(text).chars() {
                source.log_mut().type_char(c);
            }
            return;
        }
        self.show_error("nothing to paste into: open a prompt first (: / &)");
    }

    /// Ctrl+C is easy to press by accident, so one alone does not quit: it backs out of what is
    /// open (a prompt, the help, the sources box) and says how to
    /// quit. A second one right after does.
    pub(super) fn on_ctrl_c(&mut self, now: Instant) {
        self.take_question();
        if self
            .quit_asked_at()
            .is_some_and(|first| now.duration_since(first) < QUIT_WINDOW)
        {
            self.quit = true;
            return;
        }
        self.selection.clear();
        self.stop_search();
        self.session.answered();
        self.session.stop_waiting();
        // A prompt opened from a box goes first; the boxes with the next Ctrl+C.
        if self.prompt.open.is_none() {
            self.overlays.clear();
        }
        if self.prompt.open.is_some() {
            self.close_prompt();
            self.prompt.candidates.clear();
        }
        self.press_again(Confirm::Quit(now), "press Ctrl+C again to quit");
    }

    /// `?`: the help, from its top, over whatever is open.
    pub(super) fn open_help(&mut self) {
        self.overlays.open(Overlay::Help);
        self.help_scroll = 0;
    }

    /// How many help lines fit on the screen, and how far the help can scroll.
    fn help_room(areas: &Areas) -> (usize, usize) {
        let total = super::ui::help_lines(super::ui::help_inner_width(areas.screen.width)).len();
        let visible = (total + 2)
            .min(usize::from(areas.screen.height))
            .saturating_sub(2);
        (visible, total.saturating_sub(visible))
    }

    /// The mouse wheel over the help scrolls it.
    pub(super) fn scroll_help(&mut self, down: bool, lines: usize, areas: &Areas) {
        let (_, max) = Self::help_room(areas);
        self.help_scroll = if down {
            (self.help_scroll + lines).min(max)
        } else {
            self.help_scroll.saturating_sub(lines)
        };
    }

    /// The help moves as every box does (see `list`), a line at a time; Enter goes down as in
    /// a tile, `f` a page as in `less`, and `?` closes it as it opened it.
    fn on_help_key(&mut self, key: KeyEvent, areas: &Areas) {
        let (visible, max) = Self::help_room(areas);
        let step = match (ListKey::of(&key), key.code) {
            (Some(ListKey::Close | ListKey::Help), _) => {
                return self.overlays.close(BoxKind::Help);
            }
            (Some(ListKey::Move(step)), _) => step,
            (Some(ListKey::Choose), _) => Step::Down,
            (None, KeyCode::Char('f')) => Step::PageDown,
            (None, _) => return,
        };
        // The first line in view goes from the first line to the one that shows the last.
        self.help_scroll = step.from(self.help_scroll, max + 1, visible);
    }
}
