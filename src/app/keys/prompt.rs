//! Prompt mode: the status line is a text box for a search, a filter or a command.

use super::Prompt;
use crate::app::{App, ArgKind, Candidates};
use crate::command;
use crate::command::{Spec, Takes};
use crate::completion;
use crate::highlight::Highlight;
use crate::session;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The most matches the box lists, so a huge directory can't make every key press slow.
const MAX_CANDIDATES: usize = 300;

impl App {
    pub(in crate::app) fn open_prompt(&mut self, prompt: Prompt) {
        self.prompt.open = Some(prompt);
        self.prompt.input.clear();
        self.prompt.menu_selected = 0;
        self.prompt.recall.stop();
    }

    pub(super) fn close_prompt(&mut self) {
        self.prompt.open = None;
        self.forget_filters_prompt();
        self.prompt.input.clear();
        // Esc at the `:save ` the question opened: nothing is saved, so nothing is replaced.
        self.after_save = None;
    }

    pub(super) fn on_prompt_key(&mut self, prompt: Prompt, key: KeyEvent) {
        // The items are `&'static`, so this Vec does not borrow `self`.
        let menu = self.menu_items();
        let menu_open = !menu.is_empty();
        let matches_open = !self.prompt.candidates.is_empty();
        let selected = self.prompt.menu_selected.min(menu.len().saturating_sub(1));
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        match key.code {
            KeyCode::Esc => self.close_prompt(),
            // What was typed before: Ctrl+P and Ctrl+N always, as in a shell.
            KeyCode::Char('p') if ctrl => self.recall_older(prompt),
            KeyCode::Char('n') if ctrl => self.recall_newer(prompt),
            // Backspace on an empty prompt leaves it, like in `vim` and `less`.
            KeyCode::Backspace if self.prompt.input.is_empty() => self.close_prompt(),

            // The box of matches after Tab on an argument: arrows choose, Tab or Enter insert.
            KeyCode::Up if matches_open => self.prompt.candidates.step(-1),
            KeyCode::Down if matches_open => self.prompt.candidates.step(1),
            KeyCode::Tab if matches_open => self.insert_candidate(),
            // Enter puts the highlighted match in; when it is in already (`:stats #deploy`
            // typed out), it runs the line.
            KeyCode::Enter if matches_open => {
                let chosen = self.prompt.candidates.chosen_text();
                if chosen.is_some_and(|chosen| chosen == self.prompt.input.text()) {
                    self.prompt.candidates.clear();
                    self.submit_prompt(prompt);
                } else {
                    self.insert_candidate();
                }
            }

            KeyCode::Up if menu_open => {
                self.prompt.menu_selected = (selected + menu.len() - 1) % menu.len();
            }
            KeyCode::Down if menu_open => self.prompt.menu_selected = (selected + 1) % menu.len(),
            KeyCode::Tab if menu_open => self.complete(menu[selected]),
            // Tab after `add ` or `load `: complete the path or session name.
            KeyCode::Tab if self.completion_context().is_some() => self.complete_argument(),
            KeyCode::Enter if menu_open => self.complete_and_run(menu[selected]),
            KeyCode::Enter => self.submit_prompt(prompt),
            // Up and Down too, when no menu or box of matches uses them.
            KeyCode::Up => self.recall_older(prompt),
            KeyCode::Down => self.recall_newer(prompt),

            // Everything else is text editing.
            _ => {
                self.prompt.recall.stop();
                self.prompt.input.handle_key(key);
                self.prompt.menu_selected = 0; // the list may have changed, start at the top again
            }
        }
    }

    /// Puts the entry before the one shown into the prompt.
    fn recall_older(&mut self, prompt: Prompt) {
        if let Some(text) = self.prompt.recall.older(prompt, &self.prompt.input.text()) {
            self.prompt.input.set(&text);
            self.prompt.menu_selected = 0;
        }
    }

    /// Puts the entry after the one shown (or what was typed) into the prompt.
    fn recall_newer(&mut self, prompt: Prompt) {
        if let Some(text) = self.prompt.recall.newer(prompt) {
            self.prompt.input.set(&text);
            self.prompt.menu_selected = 0;
        }
    }

    /// Enter: close the prompt and do what it was for.
    pub(super) fn submit_prompt(&mut self, prompt: Prompt) {
        let text = self.prompt.input.take();
        self.prompt.open = None;
        let text = text.trim();
        self.prompt.recall.remember(prompt, text);

        match prompt {
            Prompt::Search if text.is_empty() => {
                self.highlight = None;
                self.info("search cleared");
            }
            // `/` takes the same arguments as `:search`, so `/-r 5\d\d` works too.
            Prompt::Search => self.run_command_line(&format!("search {text}")),
            // `&` takes the same arguments as `:filter`, so `&-r err(or)?` works too.
            // From the filters box, what is entered goes to the box's source.
            Prompt::Filter if !text.is_empty() && self.submit_filter_from_box(text) => {}
            Prompt::Filter if !text.is_empty() => self.run_command_line(&format!("filter {text}")),
            Prompt::Command if !text.is_empty() => {
                self.run_command_line(text);
                // Waiting for a save only lasts for the one command (see `ask`).
                self.after_save = None;
            }
            Prompt::Filter | Prompt::Command => {}
        }
    }

    /// While a search or filter is being typed, its text is marked live in every window.
    pub(in crate::app) fn refresh_preview(&mut self) {
        let text = self.prompt.input.text();
        let live = matches!(self.prompt.open, Some(Prompt::Search | Prompt::Filter))
            && !text.is_empty()
            // A filter may start with flags (`-r`), which are not part of the text, and `&!text`
            // is what will be left out: nothing to mark.
            && !text.starts_with('-')
            && !text.starts_with('!');
        self.prompt.preview = live.then(|| Highlight::literal(&text));
    }

    /// Commands to offer in the menu: shown while a command prompt holds a partial name,
    /// and gone as soon as a space starts the arguments.
    pub(in crate::app) fn menu_items(&self) -> Vec<&'static Spec> {
        if self.prompt.open != Some(Prompt::Command) {
            return Vec::new();
        }
        let text = self.prompt.input.text();
        if text.contains(char::is_whitespace) {
            return Vec::new();
        }
        command::matching(&text)
    }

    /// Tab: write the command's name into the prompt (plus a space if it takes arguments).
    pub(super) fn complete(&mut self, spec: &Spec) {
        let space = if spec.takes_args() { " " } else { "" };
        // `edit` starts from the path it changes: a new path is usually a small change to it.
        // `write` starts from a name made of the source, the filter and the time. `save` from
        // the file of the session that is loaded, where it saves: changing the name or the
        // folder saves it elsewhere.
        let path = match spec.name() {
            "edit" => self.edit_text(self.managed_index()).unwrap_or_default(),
            "write" => self.suggested_file(),
            "save" => self
                .session_name
                .as_deref()
                .and_then(session::shown_file)
                .unwrap_or_default(),
            _ => String::new(),
        };
        self.prompt
            .input
            .set(&format!("{}{space}{path}", spec.name()));
    }

    /// Enter on a menu entry: run it, unless it can't run without arguments, then wait for them.
    pub(super) fn complete_and_run(&mut self, spec: &Spec) {
        self.complete(spec);
        // A command that takes arguments, even optional ones (`follow [all]`), waits for them:
        // Enter again runs it as it is.
        if !spec.takes_args() {
            self.submit_prompt(Prompt::Command);
        }
    }

    /// If the prompt holds `add <partial>` (or `load`, `save`, ...): what kind of argument it
    /// is, the text up to the argument (`add `), and the argument typed so far. What a command
    /// takes is in its `Spec`.
    pub(super) fn completion_context(&self) -> Option<(ArgKind, String, String)> {
        if self.prompt.open != Some(Prompt::Command) {
            return None;
        }
        let text = self.prompt.input.text();
        let split = text.find(char::is_whitespace)?;
        // A word that starts with `#` is a marker, in any command that takes one; after `..`,
        // the second one of a phase.
        let word_start = text.rfind(char::is_whitespace).map_or(0, |space| space + 1);
        let word = &text[word_start..];
        let spec = command::find(&text[..split])?;
        if spec.takes_markers() && word.starts_with('#') {
            let start = word_start + word.rfind("..#").map_or(0, |dots| dots + 2);
            return Some((
                ArgKind::Marker,
                text[..start].to_string(),
                text[start..].to_string(),
            ));
        }
        let partial = text[split..].trim_start();
        let kind = match spec.takes {
            Takes::NewSource => match partial.split_once(':') {
                // `ssh:host` completes the host; once the path part begins, nothing to complete.
                Some(("ssh", rest)) if !rest.contains(':') => ArgKind::Ssh,
                Some(("ssh" | "docker" | "kube" | "k8s" | "cmd", _)) => return None,
                _ => ArgKind::Path,
            },
            // The file is the last word, after a flag (`-f`) and a time (`7d`, `#deploy..`),
            // which are no files to complete.
            Takes::TimeThenFile => {
                if word.starts_with('-') || word.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                return Some((
                    ArgKind::Path,
                    text[..word_start].to_string(),
                    word.to_string(),
                ));
            }
            Takes::Session => ArgKind::Session,
            Takes::OpenSource => ArgKind::Source,
            Takes::Nothing | Takes::Time | Takes::Marker => return None,
        };
        let head = text[..text.len() - partial.len()].to_string();
        Some((kind, head, partial.to_string()))
    }

    /// Tab on an argument, like a shell: complete as far as it is unambiguous, and list the
    /// choices if several remain. Then the arrows choose one, and Tab or Enter put it in.
    pub(super) fn complete_argument(&mut self) {
        self.prompt.candidates.clear();
        let Some((kind, head, partial)) = self.completion_context() else {
            return;
        };
        // Tab after `write ` with nothing typed puts in the suggested name.
        let writes = head
            .split_whitespace()
            .next()
            .and_then(command::find)
            .is_some_and(|spec| spec.name() == "write");
        if writes && partial.is_empty() {
            let name = self.suggested_file();
            self.prompt.input.set(&format!("{head}{name}"));
            return;
        }

        let markers = matches!(kind, ArgKind::Marker);
        // What the completion is, what stands before and after a chosen match, and the folder
        // the matches are in.
        let (completion, base, suffix, folder) = match kind {
            ArgKind::Path => {
                // A match is a file name; the directory in front of it stays.
                let directory_end = partial.rfind('/').map_or(0, |slash| slash + 1);
                let base = format!("{head}{}", &partial[..directory_end]);
                let folder = completion::folder_of(&partial);
                (
                    completion::complete_path(&partial),
                    base,
                    String::new(),
                    Some(folder),
                )
            }
            // A path (`ops/`, `~/`) lists session files where it points; a name, the sessions
            // in their folder.
            ArgKind::Session if session::is_path(&partial) => {
                let directory_end = partial.rfind('/').map_or(0, |slash| slash + 1);
                (
                    completion::complete_session_file(&partial),
                    format!("{head}{}", &partial[..directory_end]),
                    String::new(),
                    Some(completion::folder_of(&partial)),
                )
            }
            ArgKind::Session => {
                let names = session::list().unwrap_or_default();
                (
                    completion::complete_from(&partial, &names),
                    head.clone(),
                    String::new(),
                    session::dir().ok().map(|dir| completion::with_tilde(&dir)),
                )
            }
            ArgKind::Source => {
                // On nothing typed, the source `:close` alone would close: Enter confirms it.
                // Else the open sources whose name starts with what is typed.
                let names: Vec<String> = if partial.is_empty() {
                    let index = self.tab.checked_sub(1).unwrap_or(self.selected);
                    self.sources
                        .get(index)
                        .map(|source| source.name().to_string())
                        .into_iter()
                        .collect()
                } else {
                    self.sources
                        .iter()
                        .map(|source| source.name().to_string())
                        .chain(["filters".to_string()])
                        .collect()
                };
                (
                    completion::complete_from(&partial, &names),
                    head.clone(),
                    String::new(),
                    None,
                )
            }
            ArgKind::Marker => {
                let names: Vec<String> = self
                    .markers
                    .iter()
                    .map(|marker| format!("#{}", marker.name))
                    .collect();
                (
                    completion::complete_from(&partial, &names),
                    head.clone(),
                    String::new(),
                    None,
                )
            }
            ArgKind::Ssh => {
                // `partial` is `ssh:` + `[user@]host`. A chosen host is followed by the colon
                // that starts the path.
                let rest = partial.strip_prefix("ssh:").unwrap_or(&partial);
                let user_end = rest.rfind('@').map_or(0, |at| at + 1);
                let base = format!("{head}ssh:{}", &rest[..user_end]);
                let hosts = completion::ssh_hosts();
                let completed = completion::complete_ssh(rest, &hosts).map(|mut done| {
                    done.text = format!("ssh:{}", done.text);
                    done
                });
                (completed, base, ":".to_string(), None)
            }
        };

        if let Some(done) = completion {
            self.prompt.input.set(&format!("{head}{}", done.text));
            if done.candidates.len() > 1 {
                let mut items = done.candidates;
                items.truncate(MAX_CANDIDATES);
                // A marker says when it is, so the right one can be told apart.
                let notes = if markers {
                    items
                        .iter()
                        .map(|item| self.marker_note(item.trim_start_matches('#')))
                        .collect()
                } else {
                    Vec::new()
                };
                self.prompt.candidates = Candidates {
                    items,
                    selected: 0,
                    base,
                    suffix,
                    folder,
                    notes,
                };
            }
        }
    }

    /// While a marker is typed after `#` (`:stats #de`), the markers it may be are listed
    /// without Tab, newest first: there are few, and their names are easy to forget. Not after
    /// `:marker`, which names a new one.
    pub(super) fn offer_markers(&mut self) {
        let Some((ArgKind::Marker, head, partial)) = self.completion_context() else {
            return;
        };
        let command = head.split_whitespace().next().unwrap_or_default();
        if matches!(command.to_lowercase().as_str(), "marker" | "mark") {
            return;
        }
        let typed = partial.trim_start_matches('#');
        let mut names: Vec<String> = self
            .markers_in_box_order()
            .into_iter()
            .map(|index| self.markers[index].name.clone())
            .filter(|name| name.starts_with(typed))
            .collect();
        // The one typed out in full comes first, so Enter runs the line with it.
        if let Some(exact) = names.iter().position(|name| name == typed) {
            if names.len() == 1 {
                return; // nothing left to choose
            }
            let name = names.remove(exact);
            names.insert(0, name);
        }
        if names.is_empty() {
            return;
        }
        let notes = names.iter().map(|name| self.marker_note(name)).collect();
        self.prompt.candidates = Candidates {
            items: names.iter().map(|name| format!("#{name}")).collect(),
            selected: 0,
            base: head,
            suffix: String::new(),
            folder: None,
            notes,
        };
    }

    /// Puts the highlighted match into the prompt and closes the box.
    pub(super) fn insert_candidate(&mut self) {
        if let Some(text) = self.prompt.candidates.chosen_text() {
            self.prompt.input.set(&text);
        }
        self.prompt.candidates.clear();
    }
}
