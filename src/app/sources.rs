//! Opening, naming and restoring sources: `add_path`, the source limit, sessions, `:new`, the
//! config.

use super::marker::Marker;
use super::{Added, App, MAX_SOURCES};
use crate::app::overlay::BoxKind;
use crate::config;
use crate::session::{self, Session, SourceState};
use crate::source::Source;
use crate::theme::Theme;
use anyhow::Result;
use anyhow::bail;
use std::collections::HashMap;
use std::mem;
use std::path::Path;

impl App {
    /// Opens a source and selects it on the overview. `text` is a file, `ssh:host:/path`,
    /// `docker:name`, `kube:pod`, `cmd:...`, or the name of a source from the configuration.
    ///
    /// A log that is already open is not opened again: that one is selected instead.
    pub fn add_path(&mut self, text: &str) -> Result<Added> {
        self.add_path_with(text, None)
    }

    /// Like `add_path`, with `rotated` of the log's rotated files read first (`--rotated`);
    /// `None` takes the number from the configuration, if it names the source.
    pub fn add_path_with(&mut self, text: &str, rotated: Option<u32>) -> Result<Added> {
        let named = self.named_sources.iter().find(|source| source.name == text);
        let (spec, name) = match named {
            Some(named) => (named.spec.as_str(), Some(named.name.as_str())),
            None => (text, None),
        };
        let rotated = rotated.unwrap_or_else(|| named.map_or(0, |named| named.rotated));

        // Before the limit is checked: asking for something that is open is fine when full.
        let identity = Source::identity_of(spec)?;
        if let Some(index) = self
            .sources
            .iter()
            .position(|source| source.identity() == identity)
        {
            self.selected = index;
            return Ok(Added::Existing(index));
        }
        if self.is_full() {
            bail!(
                "at most {MAX_SOURCES} sources (the keys 1-{MAX_SOURCES}): close one first with :close"
            );
        }

        self.sources.push(Source::open_with(spec, name, rotated)?);
        self.selected = self.sources.len() - 1;
        Ok(Added::New)
    }

    /// Is there no room for another source? (The merged timeline takes no room.)
    pub fn is_full(&self) -> bool {
        self.sources
            .iter()
            .filter(|source| !source.is_merged())
            .count()
            >= MAX_SOURCES
    }

    /// `m`: the tab of the merged timeline, if there is one.
    pub(super) fn go_to_merged(&mut self) {
        match self.sources.iter().position(Source::is_merged) {
            Some(index) => self.tab = index + 1,
            None => self.error("no merged timeline yet: :merge builds one"),
        }
    }

    /// Replaces everything with a saved session. Files that can't be opened any more are
    /// skipped (and reported) rather than failing the whole load.
    pub fn load_session(&mut self, name: &str) -> Result<()> {
        let session = Session::load(name)?;
        let problems = self.restore(&session);
        let file = session::shown_file(name).unwrap_or_default();
        let name = &session::shown_name(name);
        self.session_name = Some(name.clone());
        self.mark_saved();
        match problems.first() {
            // A name says which file it was; a path already is one.
            None if file != *name => self.info(format!("loaded session {name} ({file})")),
            None => self.info(format!("loaded session {name}")),
            Some(first) => self.error(format!(
                "loaded {name}, skipped {}: {first}",
                problems.len()
            )),
        }
        Ok(())
    }

    /// `--continue`: everything as it was when tilog last quit. If a named session was loaded
    /// then, it is that session again, with whatever was changed and not saved.
    pub fn continue_last(&mut self) -> Result<()> {
        self.continue_from(&session::state_dir()?)
    }

    /// `continue_last`, with the state in `dir`.
    pub(super) fn continue_from(&mut self, dir: &Path) -> Result<()> {
        let session = match Session::load_from(dir, session::LAST) {
            Ok(session) => session,
            Err(_) => bail!("nothing to continue: tilog remembers what is open when it quits"),
        };
        let problems = self.restore(&session);
        self.session_name.clone_from(&session.name);
        // Whether the changes since then are saved: compare with the named session as it is.
        self.saved = session
            .name
            .as_deref()
            .and_then(|name| Session::load(name).ok())
            .map(comparable);
        match problems.first() {
            None => self.info("continued last session"),
            Some(first) => self.error(format!("continued, skipped {}: {first}", problems.len())),
        }
        Ok(())
    }

    /// On quit: what is open becomes the state `--continue` brings back. Nothing open, nothing
    /// written, so quitting an empty tilog keeps the state from before. Failing to write it is
    /// only noted in the log file: tilog is quitting, there is no screen left to say it on.
    pub(super) fn remember_last(&self) {
        let written = session::state_dir().and_then(|dir| self.remember_in(&dir));
        if let Err(err) = written {
            crate::diag::log(&format!("could not remember what was open: {err:#}"));
        }
    }

    /// `remember_last`, into `dir`.
    pub(super) fn remember_in(&self, dir: &Path) -> Result<()> {
        let mut session = self.snapshot();
        if !session.sources.is_empty() {
            session.name.clone_from(&self.session_name);
            session.save_in(dir, session::LAST)?;
        }
        Ok(())
    }

    /// After quitting, a line for the shell when what was open is in no session: `--continue`
    /// brings it back, and tilog says so rather than asking before it quits.
    pub(super) fn farewell(&self) -> Option<String> {
        if self.snapshot().sources.is_empty() || !self.has_unsaved_changes() {
            return None;
        }
        Some(match &self.session_name {
            Some(name) => {
                format!(
                    "tilog: changes not saved to session {name} (tilog --continue brings them back)"
                )
            }
            None => "tilog: not saved as a session (tilog --continue brings it back)".to_string(),
        })
    }

    /// Opens what `session` lists in place of everything open (except standard input).
    /// Returns what could not be opened.
    fn restore(&mut self, session: &Session) -> Vec<String> {
        // Standard input can't be reopened from a session: what was piped in stays open, first.
        let (mut sources, rest): (Vec<Source>, Vec<Source>) = mem::take(&mut self.sources)
            .into_iter()
            .partition(Source::is_stdin);
        drop(rest);
        let kept = sources.len();
        let mut problems = Vec::new();
        // Where each saved source ended up, for merged timelines to find their members. They
        // are built last, because their members must exist first.
        let mut new_position: HashMap<usize, usize> = HashMap::new();
        let mut merges: Vec<Vec<usize>> = Vec::new();

        for (saved, state) in session.sources.iter().enumerate() {
            if let Some(members) = state.path.strip_prefix("merge:") {
                merges.push(
                    members
                        .split(',')
                        .filter_map(|m| m.trim().parse().ok())
                        .collect(),
                );
                continue;
            }
            if sources.len() >= MAX_SOURCES {
                problems.push(format!(
                    "more than {MAX_SOURCES} sources, skipped {}",
                    state.path
                ));
                continue;
            }
            let duplicate = Source::identity_of(&state.path)
                .is_ok_and(|identity| sources.iter().any(|source| source.identity() == identity));
            if duplicate {
                problems.push(format!("{} is in the session twice, skipped", state.path));
                continue;
            }
            match Source::from_state(state) {
                Ok(source) => {
                    new_position.insert(saved, sources.len());
                    sources.push(source);
                }
                Err(err) => problems.push(format!("{err:#}")),
            }
        }
        for members in merges {
            let parts: Vec<&Source> = members
                .iter()
                .filter_map(|saved| new_position.get(saved))
                .map(|&position| &sources[position])
                .collect();
            if parts.len() < 2 {
                problems.push("a merged timeline lost its sources".to_string());
                continue;
            }
            let merged = Source::merged(&parts);
            sources.push(merged);
        }

        // Assigning drops the old sources; their threads stop by themselves.
        self.sources = sources;
        // The saved positions count the sources of the session; the kept ones come before them.
        self.tab = if session.tab == 0 {
            0
        } else {
            (session.tab + kept).min(self.sources.len())
        };
        self.selected = (session.selected + kept).min(self.sources.len().saturating_sub(1));
        self.markers = session
            .markers
            .iter()
            .filter_map(Marker::from_saved)
            .collect();
        self.short = session.short;
        problems
    }

    /// Closes every source and forgets the session. Standard input stays: a pipe can't be
    /// opened again.
    pub(super) fn start_fresh(&mut self, name: Option<String>) {
        self.sources.retain(Source::is_stdin);
        self.tab = 0;
        self.selected = 0;
        self.saved = None;
        self.highlight = None;
        self.overlays.close(BoxKind::Sources);
        self.markers.clear();
        match &name {
            Some(name) => self.info(format!(
                "new session {} (:save keeps it)",
                session::shown_name(name)
            )),
            None => self.info("new session"),
        }
        self.session_name = name.map(|name| session::shown_name(&name));
    }

    /// Remembers what is open as saved, after `:save` or `:load`.
    pub(super) fn mark_saved(&mut self) {
        self.saved = Some(comparable(self.snapshot()));
    }

    /// Whether what is open differs from the session last saved or loaded (or, with none,
    /// whether anything is open at all). Which tab or tile is showing doesn't count: looking
    /// around is not a change.
    pub(super) fn has_unsaved_changes(&self) -> bool {
        let now = comparable(self.snapshot());
        match &self.saved {
            Some(saved) => now != *saved,
            None => !now.is_empty(),
        }
    }

    /// Reads the configuration file: colors and named sources. A broken file changes nothing
    /// (the previous colors stay), so a typo never leaves you without a screen.
    pub fn apply_config(&mut self) -> Result<()> {
        let config = config::load()?;
        self.theme = Theme::from_config(&config)?;
        self.clock = config.clock;
        self.named_sources = config.sources;
        Ok(())
    }

    pub(super) fn snapshot(&self) -> Session {
        // Standard input is not saved: a session can't bring the pipe back.
        let saved: Vec<&Source> = self
            .sources
            .iter()
            .filter(|source| !source.is_stdin())
            .collect();
        let sources = saved
            .iter()
            .map(|source| {
                let mut state = source.to_state();
                if source.is_merged() {
                    // A merged timeline is stored as the positions of its members in this list
                    // (ids don't survive a restart).
                    let positions: Vec<String> = source
                        .members()
                        .iter()
                        .filter_map(|id| saved.iter().position(|s| s.id() == *id))
                        .map(|position| position.to_string())
                        .collect();
                    state.path = format!("merge:{}", positions.join(","));
                }
                state
            })
            .collect();
        // The tab and the selection are positions in the list: find them in the saved one.
        let position_of = |index: usize| {
            let id = self.sources.get(index)?.id();
            saved.iter().position(|source| source.id() == id)
        };
        Session {
            name: None,
            tab: self
                .tab
                .checked_sub(1)
                .and_then(position_of)
                .map_or(0, |p| p + 1),
            selected: position_of(self.selected).unwrap_or(0),
            sources,
            markers: self.markers.iter().map(Marker::saved).collect(),
            short: self.short,
        }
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
