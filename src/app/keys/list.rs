//! The keys every list box shares (the sources, filters, markers and errors boxes), as `less`
//! has them: `j`/`k` and the arrows a row, Space and `b` (or the page keys) a page, `g`/`G` (or
//! Home/End) the first and the last, Enter chooses, `q` and Esc close, `?` shows the help.
//! Each box adds its own letters (`a` add, `e` change, `d d` close, `J`/`K` move); a box also
//! closes with the key that opened it.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// What a key does in any list box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ListKey {
    Move(Step),
    Choose,
    Close,
    Help,
}

/// A move of the highlight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Step {
    Down,
    Up,
    PageDown,
    PageUp,
    First,
    Last,
}

impl ListKey {
    /// What `key` does in a list box, if it is one of the shared keys.
    pub(in crate::app) fn of(key: &KeyEvent) -> Option<Self> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return None;
        }
        Some(match key.code {
            KeyCode::Char('j') | KeyCode::Down => ListKey::Move(Step::Down),
            KeyCode::Char('k') | KeyCode::Up => ListKey::Move(Step::Up),
            KeyCode::Char(' ') | KeyCode::PageDown => ListKey::Move(Step::PageDown),
            KeyCode::Char('b') | KeyCode::PageUp => ListKey::Move(Step::PageUp),
            KeyCode::Char('g') | KeyCode::Home => ListKey::Move(Step::First),
            KeyCode::Char('G') | KeyCode::End => ListKey::Move(Step::Last),
            KeyCode::Enter => ListKey::Choose,
            KeyCode::Char('q') | KeyCode::Esc => ListKey::Close,
            KeyCode::Char('?') => ListKey::Help,
            _ => return None,
        })
    }
}

impl Step {
    /// The row highlighted after this step from `row`, in a list of `rows` rows of which `page`
    /// fit in the box.
    pub(in crate::app) fn from(self, row: usize, rows: usize, page: usize) -> usize {
        let last = rows.saturating_sub(1);
        let page = page.max(1);
        match self {
            Step::Down => row + 1,
            Step::Up => row.saturating_sub(1),
            Step::PageDown => row + page,
            Step::PageUp => row.saturating_sub(page),
            Step::First => 0,
            Step::Last => last,
        }
        .min(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> Option<ListKey> {
        ListKey::of(&KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn the_keys_of_less_move_through_a_list() {
        assert_eq!(key(KeyCode::Char('j')), Some(ListKey::Move(Step::Down)));
        assert_eq!(key(KeyCode::Char(' ')), Some(ListKey::Move(Step::PageDown)));
        assert_eq!(key(KeyCode::Esc), Some(ListKey::Close));
        assert_eq!(key(KeyCode::Char('a')), None, "a box's own letter");
        let ctrl_g = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
        assert_eq!(ListKey::of(&ctrl_g), None);
    }

    #[test]
    fn a_step_stays_in_the_list() {
        assert_eq!(Step::Down.from(9, 10, 4), 9);
        assert_eq!(Step::PageDown.from(2, 10, 4), 6);
        assert_eq!(Step::PageUp.from(2, 10, 4), 0);
        assert_eq!(Step::Last.from(0, 10, 4), 9);
        assert_eq!(Step::Last.from(0, 0, 4), 0, "an empty list");
    }
}
