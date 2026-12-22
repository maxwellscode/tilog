//! "Press X again": the safety catch for a key that is easy to hit and does something that
//! can't be undone (`Ctrl+C` quits, `d d` closes a source or a filter tile, `d d` and `D D`
//! remove markers). The first press only asks, on the status line; the same key right after
//! does it; any other key or a click forgets the question.

use super::App;
use std::time::Instant;

/// What a first press asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Confirm {
    /// Ctrl+C, at this moment.
    Quit(Instant),
    /// `d` in the sources box, on this row.
    CloseSource(usize),
    /// `d` in the filters box, on this row.
    CloseFilter(usize),
    /// `d` in the markers box, on this row.
    RemoveMarker(usize),
    /// `D` in the markers box.
    RemoveAllMarkers,
}

impl App {
    /// Was `wanted` asked by the key just before this one? Then it is confirmed: true, do it.
    /// Else it is asked now, with `question` on the status line, and the next key answers.
    pub(super) fn press_again(&mut self, wanted: Confirm, question: impl Into<String>) -> bool {
        if self.asked == Some(wanted) {
            return true;
        }
        self.pending = Some(wanted);
        self.info(question);
        false
    }

    /// Is `what` asked, waiting for its second key? (The row it is about is drawn in red.)
    pub(super) fn is_pending(&self, what: Confirm) -> bool {
        self.pending == Some(what)
    }

    /// A new key: the question of the last one is answered by it, or forgotten. (Ctrl+C
    /// takes it itself.)
    pub(super) fn take_question(&mut self) {
        self.asked = self.pending.take();
    }

    /// When the Ctrl+C before this one was pressed, if that was the key just before.
    pub(super) fn quit_asked_at(&self) -> Option<Instant> {
        match self.asked {
            Some(Confirm::Quit(at)) => Some(at),
            _ => None,
        }
    }
}
