//! The session that is open: what it is called, what it was when last saved, and the question
//! before `:new` or `:load` replaces it (see `ask`).

use super::ask::Replace;
use crate::session::{self, Session, SourceState};

#[derive(Default)]
pub(super) struct CurrentSession {
    /// What it was last loaded or saved as, so a bare `:save` knows where to write.
    name: Option<String>,
    /// What was open at the last `:save` or `:load`.
    saved: Option<Vec<SourceState>>,
    /// `:new` or `:load` asks whether to save first; the next key answers.
    question: Option<Replace>,
    /// `y` with no session to save into: what happens once `:save <name>` succeeded.
    after_save: Option<Replace>,
}

impl CurrentSession {
    pub(super) fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// From now on it is the one saved as `name`, a name or a file. `None`: it has no name.
    pub(super) fn rename(&mut self, name: Option<&str>) {
        self.name = name.map(session::shown_name);
    }

    /// `session` is what is saved. `None`: nothing is.
    pub(super) fn mark_saved(&mut self, session: Option<Session>) {
        self.saved = session.map(comparable);
    }

    /// Whether `now` differs from the session last saved or loaded (or, with none, whether
    /// anything is open at all). Which tab or tile is showing doesn't count: looking around is
    /// not a change.
    pub(super) fn differs_from(&self, now: Session) -> bool {
        let now = comparable(now);
        match &self.saved {
            Some(saved) => now != *saved,
            None => !now.is_empty(),
        }
    }

    /// Asks whether to save before `replace`.
    pub(super) fn ask(&mut self, replace: Replace) {
        self.question = Some(replace);
    }

    /// What is waiting for the answer.
    pub(super) fn question(&self) -> Option<&Replace> {
        self.question.as_ref()
    }

    /// The question is answered: what was waiting for it.
    pub(super) fn answered(&mut self) -> Option<Replace> {
        self.question.take()
    }

    /// `replace` goes on once `:save <name>` has succeeded.
    pub(super) fn wait_for_save(&mut self, replace: Replace) {
        self.after_save = Some(replace);
    }

    /// What is waiting for a `:save`.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> Option<&Replace> {
        self.after_save.as_ref()
    }

    /// Nothing waits for a `:save` any more. Returns what did.
    pub(super) fn stop_waiting(&mut self) -> Option<Replace> {
        self.after_save.take()
    }
}

/// A session's sources without what only says where you were looking (the focused tile).
fn comparable(session: Session) -> Vec<SourceState> {
    session
        .sources
        .into_iter()
        .map(|state| SourceState { focus: 0, ..state })
        .collect()
}
