//! Before `:new` or `:load` replace everything that is open: if it has changes no session
//! holds, `save current session? (y/n, Esc cancels)`. The only question tilog asks; everything
//! else happens at once, as in `less`.

use super::App;
use super::keys::Prompt;
use crate::session::Session;
use crossterm::event::{KeyCode, KeyEvent};

/// What is waiting for the answer: everything open makes way for it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Replace {
    /// `:new`: nothing.
    New,
    /// `:load <name>`: that session.
    Load(String),
}

impl App {
    /// `:new` and `:load`: right away, or after the question if something would be lost.
    pub(super) fn replace_or_ask(&mut self, replace: Replace) {
        // A session that isn't there is said at once, not after the question.
        if let Replace::Load(name) = &replace
            && let Err(err) = Session::load(name)
        {
            self.error(format!("{err:#}"));
            return;
        }
        if self.has_unsaved_changes() {
            self.save_question = Some(replace);
        } else {
            self.replace(replace);
        }
    }

    fn replace(&mut self, replace: Replace) {
        match replace {
            Replace::New => self.start_fresh(),
            Replace::Load(name) => {
                if let Err(err) = self.load_session(&name) {
                    self.error(format!("{err:#}"));
                }
            }
        }
    }

    /// The answer: `y` saves first, `n` goes ahead without saving, `Esc` keeps everything as
    /// it is. Other keys leave the question standing. With no session to save into, `y` opens
    /// `:save ` for a name, and the rest happens once that is saved.
    pub(super) fn on_save_question_key(&mut self, key: KeyEvent) {
        let Some(replace) = self.save_question.clone() else {
            return;
        };
        match key.code {
            KeyCode::Char('y') => {
                self.save_question = None;
                match self.session_name.clone() {
                    Some(name) => {
                        if self.save(Some(name)) {
                            self.replace(replace);
                        }
                    }
                    None => {
                        self.open_prompt(Prompt::Command);
                        self.prompt.input.set("save ");
                        self.after_save = Some(replace);
                    }
                }
            }
            KeyCode::Char('n') => {
                self.save_question = None;
                self.replace(replace);
            }
            KeyCode::Esc => {
                self.save_question = None;
                self.info("nothing closed");
            }
            _ => {}
        }
    }

    /// After a successful `:save`: what the question was waiting for, if it was.
    pub(super) fn saved_for_question(&mut self) {
        if let Some(replace) = self.after_save.take() {
            self.replace(replace);
        }
    }
}
