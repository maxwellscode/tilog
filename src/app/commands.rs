//! What the commands of the `:` prompt do: `execute` sends each to its method. The ones about
//! time are in `time`, the ones that read or write files in `files`.

use super::ui::text::count;
use super::{Added, App, NO_SOURCE, Replace};
use crate::command;
use crate::command::Command;
use crate::filter::FilterSpec;
use crate::glob;
use crate::group::GroupRule;
use crate::highlight::Highlight;
use crate::source::Source;
use crate::tile::Find;

pub(super) mod files;
mod time;

#[cfg(test)]
pub(super) use files::reloaded;

impl App {
    /// Parse a command line, then run it. Parsing and running are deliberately separate steps.
    pub(super) fn run_command_line(&mut self, text: &str) {
        match command::parse(text) {
            Ok(cmd) => self.execute(cmd),
            Err(err) => self.error(err.to_string()),
        }
    }

    /// The one place where commands change the app. Because `match` must be exhaustive,
    /// adding a variant to `Command` will not compile until it is handled here.
    pub(super) fn execute(&mut self, cmd: Command) {
        if cmd.is_about_lines() {
            self.open_highlighted();
        }
        match cmd {
            Command::Help => self.open_help(),
            Command::Quit => self.quit = true,
            Command::Overview => self.tab = 0,
            Command::Sources => self.open_sources_box(),
            Command::Filters => self.open_filters_box(),
            Command::Rotated(older) => match self.set_rotated(older) {
                Ok(message) => self.info(message),
                Err(err) => self.error(format!("{err:#}")),
            },
            Command::Edit(path) => match self.edit_source(&path) {
                Ok(message) => self.info(message),
                Err(err) => self.error(format!("{err:#}")),
            },
            Command::Add(pattern) if glob::has_wildcards(&pattern) => self.add_matching(&pattern),
            Command::Add(path) => match self.add_path(&path) {
                Ok(Added::New) => {
                    self.info(format!("added {path} (Enter opens it)"));
                }
                Ok(Added::Existing(index)) => {
                    self.info(format!(
                        "selected tab {} (already open, not added again)",
                        index + 1
                    ));
                }
                // `{:#}` prints the whole chain: "cannot open x: No such file or directory".
                Err(err) => self.error(format!("{err:#}")),
            },
            Command::Follow { all: true } => {
                for source in &mut self.sources {
                    source.follow_all();
                }
                self.info("following everywhere");
            }
            Command::Follow { all: false } => match self.with_target(|tile| tile.jump_to_end()) {
                Some(()) => self.info("following"),
                None => self.error(NO_SOURCE),
            },
            Command::Pause { all: true } => {
                for source in &mut self.sources {
                    source.pause_all();
                }
                self.info("paused everywhere (:follow -a resumes)");
            }
            Command::Pause { all: false } => match self.with_target(|tile| tile.pause()) {
                Some(()) => self.info("paused (F or :follow resumes)"),
                None => self.error(NO_SOURCE),
            },
            Command::Goto(line) => self.goto_line(line),
            Command::Write {
                path,
                force,
                between,
            } => self.write(&path, force, between.as_ref()),
            Command::GotoTime(when) => self.goto_moment(&when),
            Command::GotoBy(ms) => self.goto_by(ms),
            Command::Clear => self.clear(),
            Command::Filter { spec, all: true } => self.filter_everywhere(&spec),
            // The overview shows the logs, not the tile that was focused in their tabs.
            Command::Filter { spec, all: false } if self.tab == 0 => {
                self.filter_here(|source| source.open_root_filter(&[spec]));
            }
            Command::Filter { spec, all: false } => {
                self.filter_here(|source| source.open_filter(&spec));
            }
            Command::Close(None) => self.close(),
            Command::Close(Some(word)) if word == "filters" => self.close_filters(),
            Command::Close(Some(word)) => match self.source_index(&word) {
                Some(index) => match self.close_source(index) {
                    Some(name) => self.info(format!("closed {name}")),
                    None => self.error(NO_SOURCE),
                },
                None => self.error(no_such_source(&word)),
            },
            Command::Search { pattern: None, .. } => {
                self.highlight = None;
                self.info("search cleared");
            }
            Command::Search {
                pattern: Some(pattern),
                regex,
                ignore_case,
            } => match Highlight::new(&pattern, regex, ignore_case) {
                Ok(highlight) => {
                    self.highlight = Some(highlight);
                    let height = self.with_target(|tile| tile.height()).unwrap_or(1);
                    self.next_match(Find::First, height);
                }
                Err(err) => self.error(format!("{err:#}")),
            },
            Command::Reload => self.reload_config(),
            Command::Group(rule) => self.group(rule),
            Command::Merge(words) => self.merge(&words),
            Command::Offset(ms) => self.offset(ms),
            Command::Sync => self.sync(),
            Command::Stats(window) => self.stats(window),
            Command::Errors(window) => self.errors(window),
            Command::Report { window, file } => self.start_report(window, file),
            Command::Marker { name, at } => self.set_marker(name, at),
            Command::ClearMarker(name) => self.clear_marker(name),
            Command::Markers => self.open_markers_box(),
            Command::Copy => self.copy_marked(),
            Command::GotoMarker(name) => self.goto_marker(&name),
            Command::Save(name) => {
                if self.save(name) {
                    self.saved_for_question();
                }
            }
            Command::Load(name) => self.replace_or_ask(Replace::Load(name)),
            Command::New(name) => self.replace_or_ask(Replace::New(name)),
        }
    }

    /// `:add logs/*.log`: every file that matches, in order, until the sources are full.
    fn add_matching(&mut self, pattern: &str) {
        let files = match glob::expand(pattern) {
            Ok(files) => files,
            Err(err) => {
                self.error(format!("cannot add {pattern}: {err}"));
                return;
            }
        };
        if files.is_empty() {
            self.error(format!(
                "no files match {pattern}: check the folder with Tab"
            ));
            return;
        }
        let (mut added, mut open, mut problem) = (0, 0, None);
        for file in &files {
            match self.add_path(file) {
                Ok(Added::New) => added += 1,
                Ok(Added::Existing(_)) => open += 1,
                Err(err) => {
                    problem.get_or_insert(format!("{err:#}"));
                    if self.is_full() {
                        break;
                    }
                }
            }
        }
        let sources = count(added, "source", "sources");
        match problem {
            Some(problem) => self.error(format!(
                "added {sources} of {} files: {problem}",
                files.len()
            )),
            None if added == 0 => self.info(format!(
                "{} open already (not added again)",
                count(open, "matching file is", "matching files are")
            )),
            None if open > 0 => {
                self.info(format!(
                    "added {sources}, {open} open already (Enter opens one)"
                ));
            }
            None => self.info(format!("added {sources} (Enter opens one)")),
        }
    }

    /// `:filter -a`: the same new filter tile on every source, each from its whole log. The
    /// view stays where it is; the tiles are there when you open the sources.
    pub(super) fn filter_everywhere(&mut self, spec: &FilterSpec) {
        let indices: Vec<usize> = (0..self.sources.len())
            .filter(|&index| !self.sources[index].is_merged())
            .collect();
        self.filter_on(&indices, std::slice::from_ref(spec));
    }

    /// Opens a filter tile in the tab's source with `open`: `Source::open_filter` narrows down
    /// what the focused tile shows, `Source::open_root_filter` looks in the whole log.
    ///
    /// Filters live in a source's tab. From the overview, it goes to the selected source first.
    pub(super) fn filter_here(&mut self, open: impl FnOnce(&mut Source) -> anyhow::Result<()>) {
        if self.tab == 0 {
            if self.selected >= self.sources.len() {
                self.error(NO_SOURCE);
                return;
            }
            self.open_selected();
        }
        let Some(source) = self.current_source_mut() else {
            return;
        };
        match open(source) {
            Ok(()) => self.info("opened a filter tile (Tab switches tiles, :close closes it)"),
            Err(err) => self.error(format!("{err:#}")),
        }
    }

    /// A filter tile on each of the sources at `indices`, staying on the overview.
    pub(super) fn filter_on(&mut self, indices: &[usize], specs: &[FilterSpec]) {
        let (mut opened, mut failed) = (0, None);
        for &index in indices {
            let Some(source) = self.sources.get_mut(index) else {
                continue;
            };
            match source.open_root_filter(specs) {
                Ok(()) => opened += 1,
                Err(err) => failed = failed.or(Some(format!("{err:#}"))),
            }
        }
        match (opened, failed) {
            (0, None) => self.error(NO_SOURCE),
            (0, Some(err)) => self.error(err),
            (n, None) => self.info(format!("opened a filter tile on {n} sources")),
            (n, Some(err)) => self.error(format!("filter opened on only {n} sources: {err}")),
        }
    }

    /// In a source tab: closes all filter tiles. On the overview: empties the selected view.
    /// `:clear`: empties the view of the source of the open tab (on the overview, the selected
    /// one), so that only the lines that come in from now on are shown: during a deploy, what
    /// this step brought. Its filter tiles stay.
    pub(super) fn clear(&mut self) {
        let index = self.here();
        let Some(source) = self.sources.get_mut(index) else {
            self.error(NO_SOURCE);
            return;
        };
        source.clear();
        let name = source.name().to_string();
        self.info(format!("cleared {name} (new lines show as they come)"));
    }

    /// `:close filters`: closes every filter tile of the source of the open tab (on the
    /// overview, the selected one).
    fn close_filters(&mut self) {
        let index = self.here();
        let Some(source) = self.sources.get_mut(index) else {
            self.error(NO_SOURCE);
            return;
        };
        match source.close_filters() {
            0 => self.error("no filter tiles to close: open one with &"),
            n => self.info(format!(
                "closed {}",
                count(n as u64, "filter tile", "filter tiles")
            )),
        }
    }

    /// In a tab: closes the focused filter tile, or the whole source if the main tile is
    /// focused. On the overview: closes the selected source.
    pub(super) fn close(&mut self) {
        // A focused filter tile just closes. (A guard like `if source.close_focused()` in a
        // `match` arm can't borrow mutably, hence the plain `if let`.)
        // In the sources box, it is the highlighted source that is meant, not a tile behind it.
        if self.overlays.sources_box().is_none()
            && let Some(source) = self.current_source_mut()
            && source.close_focused()
        {
            self.info("tile closed");
            return;
        }

        // Otherwise the source itself goes: the one whose tab is open, or the selected one.
        let index = self.here();
        match self.close_source(index) {
            Some(name) => self.info(format!("closed {name}")),
            None => self.error(NO_SOURCE),
        }
    }

    /// The source a word names: the number in front of its tab, or its name.
    fn source_index(&self, word: &str) -> Option<usize> {
        match word.parse::<usize>() {
            Ok(tab) => tab
                .checked_sub(1)
                .filter(|&index| index < self.sources.len()),
            Err(_) => self.sources.iter().position(|source| source.name() == word),
        }
    }

    /// Shows or changes how lines form entries, for the open source (on the overview: the
    /// selected one).
    pub(super) fn group(&mut self, rule: Option<String>) {
        let index = self.here();
        let Some(source) = self.sources.get_mut(index) else {
            self.error(NO_SOURCE);
            return;
        };

        let message = match rule {
            None => Ok(format!(
                "grouping for {}: {}",
                source.name(),
                source.group().describe()
            )),
            Some(text) => GroupRule::parse(&text)
                .and_then(|rule| source.set_group(rule))
                .map(|()| {
                    format!(
                        "grouping: {} (filter tiles rebuilt)",
                        source.group().describe()
                    )
                }),
        };
        match message {
            Ok(text) => self.info(text),
            Err(err) => self.error(format!("{err:#}")),
        }
    }

    /// `:save [name]`. Returns whether it was saved.
    pub(super) fn save(&mut self, name: Option<String>) -> bool {
        let Some(name) = name.or_else(|| self.session.name().map(str::to_string)) else {
            self.error("usage: :save <name>");
            return false;
        };
        match self.snapshot().save(&name) {
            Ok(path) => {
                self.session.rename(Some(&name));
                self.mark_saved();
                self.info(format!("saved {}", crate::completion::with_tilde(&path)));
                true
            }
            Err(err) => {
                self.error(format!("{err:#}"));
                false
            }
        }
    }
}

fn no_such_source(word: &str) -> String {
    format!("no source \"{word}\": use the number in front of a tab, or its name")
}
