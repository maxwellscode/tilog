//! What the commands of the `:` prompt do.

use super::{Added, App, NO_SOURCE, Replace};
use crate::command;
use crate::command::Command;
use crate::completion;
use crate::config;
use crate::filter::FilterSpec;
use crate::group::GroupRule;
use crate::highlight::Highlight;
use crate::merge::describe_offset;
use crate::source::Source;
use crate::tile::Tile;
use crate::timestamp;
use crate::when::When;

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
        match cmd {
            Command::Help => {
                self.show_help = true;
                self.help_scroll = 0;
            }
            Command::Quit => self.quit = true,
            Command::Overview => self.tab = 0,
            Command::Sources => self.open_sources_box(),
            Command::Edit(path) => match self.edit_source(&path) {
                Ok(message) => self.info(message),
                Err(err) => self.error(format!("{err:#}")),
            },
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
            Command::Follow { all: false } => match self.with_target(Tile::jump_to_end) {
                Some(()) => self.info("following"),
                None => self.error(NO_SOURCE),
            },
            Command::Pause { all: true } => {
                for source in &mut self.sources {
                    source.pause_all();
                }
                self.info("paused everywhere (:follow all resumes)");
            }
            Command::Pause { all: false } => match self.with_target(Tile::pause) {
                Some(()) => self.info("paused (F or :follow resumes)"),
                None => self.error(NO_SOURCE),
            },
            Command::Top => match self.with_target(Tile::jump_to_start) {
                Some(()) => self.info("jumped to the first line"),
                None => self.error(NO_SOURCE),
            },
            Command::Goto(line) => match self.with_target(|tile| tile.jump_to_line(line)) {
                Some(()) => self.info(format!("jumped to line {line}")),
                None => self.error(NO_SOURCE),
            },
            Command::Write { path, force } => self.write(&path, force),
            Command::GotoTime(when) => self.goto_time(&when),
            Command::GotoBy(ms) => self.goto_by(ms),
            Command::Clear => self.clear(),
            Command::Filter { spec, all: true } => self.filter_everywhere(&spec),
            Command::Filter { spec, all: false } => {
                // Filters live in a source's tab. From the overview, go to the selected
                // source first, then filter there.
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
                let result = source.open_filter(&spec);
                match result {
                    Ok(()) => {
                        self.info("opened a filter tile (Tab switches tiles, :close closes it)")
                    }
                    Err(err) => self.error(format!("{err:#}")),
                }
            }
            Command::Close(None) => self.close(),
            Command::Close(Some(word)) => match self.source_index(&word) {
                Some(index) => match self.close_source(index) {
                    Some(name) => self.info(format!("closed {name}")),
                    None => self.error(NO_SOURCE),
                },
                None => self.error(no_such_source(&word)),
            },
            Command::Highlight { pattern: None, .. } => {
                self.highlight = None;
                self.info("highlight cleared");
            }
            Command::Highlight {
                pattern: Some(pattern),
                regex,
                ignore_case,
            } => match Highlight::new(&pattern, regex, ignore_case) {
                Ok(highlight) => {
                    self.info(format!("highlighting {} (Esc clears)", highlight.label()));
                    self.highlight = Some(highlight);
                }
                Err(err) => self.error(format!("{err:#}")),
            },
            Command::Reload => self.reload_config(),
            Command::Group(rule) => self.group(rule),
            Command::Merge(words) => self.merge(&words),
            Command::Offset(ms) => self.offset(ms),
            Command::Sync => self.sync(),
            Command::Save(name) => {
                if self.save(name) {
                    self.saved_for_question();
                }
            }
            Command::Load(name) => self.replace_or_ask(Replace::Load(name)),
            Command::New => self.replace_or_ask(Replace::New),
        }
    }

    /// `:write`: the focused tile's lines go to a file. An existing file is only replaced with
    /// `-f`.
    pub(super) fn write(&mut self, path: &str, force: bool) {
        let path = completion::expand_home(path);
        let result = self.with_target(|tile| {
            tile.write_to(&path, force)
                .map(|count| (count, tile.holds_whole_log()))
        });
        match result {
            Some(Ok((count, whole))) => {
                let note = if whole {
                    ""
                } else {
                    " (the loaded part: a filter writes all its matches)"
                };
                self.info(format!("wrote {count} lines to {}{note}", path.display()));
            }
            Some(Err(err)) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                self.error(format!("{} exists: :write -f replaces it", path.display()));
            }
            Some(Err(err)) => self.error(format!("cannot write {}: {err}", path.display())),
            None => self.error(NO_SOURCE),
        }
    }

    /// `:goto -5m`: the moment that far from the first line shown, which needs a time.
    pub(super) fn goto_by(&mut self, ms: i64) {
        let from = self.with_target(|tile| tile.shown_time());
        match from {
            Some(Some(from)) => self.goto_time(&When::at(from + ms)),
            Some(None) => self.error("no time in the lines shown: scroll to a line that has one"),
            None => self.error(NO_SOURCE),
        }
    }

    /// `:reload`: reads the config again, and says which file that is, or how to make one.
    fn reload_config(&mut self) {
        if let Err(err) = self.apply_config() {
            self.error(format!("config: {err:#}"));
            return;
        }
        match config::path() {
            Ok(path) => self.info(reloaded(&path)),
            Err(_) => self.info("config reloaded"),
        }
    }

    /// `:sync`: every other source shows the moment this one shows (its marked line, or the
    /// first line on screen with a time), clock offsets taken into account: in an incident,
    /// what the other services did at the same time.
    pub(super) fn sync(&mut self) {
        let here = self.tab.checked_sub(1).unwrap_or(self.selected);
        let time = match self.with_target(|tile| tile.shown_time()) {
            Some(Some(time)) => time,
            Some(None) => {
                self.error("no time in the lines shown: scroll to a line that has one");
                return;
            }
            None => {
                self.error(NO_SOURCE);
                return;
            }
        };
        let moment = time + self.sources[here].clock_offset_ms();
        let (mut moved, mut without) = (0, 0);
        for (index, source) in self.sources.iter_mut().enumerate() {
            if index == here || source.is_merged() {
                continue;
            }
            let when = When::at(moment - source.clock_offset_ms());
            match source.tile_mut(0).map(|tile| tile.jump_to_time(&when)) {
                Some(Ok(_)) => moved += 1,
                _ => without += 1,
            }
        }
        let clock = timestamp::utc_clock(time);
        let sources = |n: usize| format!("{n} {}", if n == 1 { "source" } else { "sources" });
        match (moved, without) {
            (0, 0) => self.error("no other source to show it in: :add one first"),
            (0, _) => self.error("the other sources have no times to go to"),
            (moved, 0) => self.info(format!(
                "{} at {clock} (:follow all goes back to live)",
                sources(moved)
            )),
            (moved, without) => self.info(format!(
                "{} at {clock}, {} without times (:follow all goes back to live)",
                sources(moved),
                sources(without)
            )),
        }
    }

    /// `:goto <time>`: the focused tile shows the line at or after that moment.
    pub(super) fn goto_time(&mut self, when: &When) {
        match self.with_target(|tile| tile.jump_to_time(when)) {
            Some(Ok(landed)) if landed.past_end => self.info(format!(
                "after the last line: showing the last one with a time, {}",
                timestamp::utc_clock(landed.time)
            )),
            Some(Ok(landed)) => {
                self.info(format!("jumped to {}", timestamp::utc_clock(landed.time)));
            }
            // `{:#}` prints the whole chain: "cannot read app.log: No such file or directory".
            Some(Err(err)) => self.error(format!("{err:#}")),
            None => self.error(NO_SOURCE),
        }
    }

    /// `:filter -a`: the same new filter tile on every source, each from its whole log. The
    /// view stays where it is; the tiles are there when you open the sources.
    pub(super) fn filter_everywhere(&mut self, spec: &FilterSpec) {
        let (mut opened, mut failed) = (0, None);
        for source in self.sources.iter_mut().filter(|source| !source.is_merged()) {
            match source.open_root_filter(spec) {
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
    pub(super) fn clear(&mut self) {
        if let Some(source) = self.current_source_mut() {
            let closed = source.close_filters();
            match closed {
                0 => self.error("no filter tiles to clear"),
                1 => self.info("closed 1 filter tile"),
                n => self.info(format!("closed {n} filter tiles")),
            }
            return;
        }
        match self.with_target(Tile::clear) {
            Some(_) => self.info("view cleared"),
            None => self.error(NO_SOURCE),
        }
    }

    /// In a tab: closes the focused filter tile, or the whole source if the main tile is
    /// focused. On the overview: closes the selected source.
    pub(super) fn close(&mut self) {
        // A focused filter tile just closes. (A guard like `if source.close_focused()` in a
        // `match` arm can't borrow mutably, hence the plain `if let`.)
        if let Some(source) = self.current_source_mut()
            && source.close_focused()
        {
            self.info("tile closed");
            return;
        }

        // Otherwise the source itself goes: the one whose tab is open, or the selected one.
        let index = self.tab.checked_sub(1).unwrap_or(self.selected);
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

    /// `:merge`: one new tab with the chosen sources interleaved by timestamp. There is only
    /// ever one, so merging again replaces it (which is also how a changed `:offset` is applied).
    pub(super) fn merge(&mut self, words: &[String]) {
        // Resolve the words to source ids first: positions shift when the old timeline goes.
        let mut ids = Vec::new();
        if words.is_empty() {
            ids.extend(
                self.sources
                    .iter()
                    .filter(|s| !s.is_merged())
                    .map(Source::id),
            );
        }
        for word in words {
            match self.source_index(word).map(|index| &self.sources[index]) {
                Some(source) if !source.is_merged() => {
                    if !ids.contains(&source.id()) {
                        ids.push(source.id());
                    }
                }
                _ => {
                    self.error(no_such_source(word));
                    return;
                }
            }
        }
        if ids.len() < 2 {
            self.error(
                "merging needs at least two sources: :merge for all, or :merge 1 2 (tab numbers)",
            );
            return;
        }
        self.sources.retain(|source| !source.is_merged());
        let members: Vec<&Source> = ids
            .iter()
            .filter_map(|id| self.sources.iter().find(|source| source.id() == *id))
            .collect();
        let merged = Source::merged(&members);
        self.info(format!("merged {} sources by timestamp", members.len()));

        self.sources.push(merged);
        self.tab = self.sources.len(); // open it
        self.selected = self.selected.min(self.sources.len() - 1);
    }

    /// `:offset`: shifts the timestamps of the source in question, for the next `:merge`.
    pub(super) fn offset(&mut self, ms: i64) {
        let index = self.tab.checked_sub(1).unwrap_or(self.selected);
        let Some(source) = self.sources.get_mut(index) else {
            self.error(NO_SOURCE);
            return;
        };
        if source.is_merged() {
            self.error("a merged timeline has no clock of its own: set :offset on a source");
            return;
        }
        source.set_clock_offset_ms(ms);
        let text = format!(
            "clock offset of {}: {} (applied by the next :merge)",
            source.name(),
            describe_offset(ms)
        );
        self.info(text);
    }

    /// Shows or changes how lines form entries, for the open source (on the overview: the
    /// selected one).
    pub(super) fn group(&mut self, rule: Option<String>) {
        let index = self.tab.checked_sub(1).unwrap_or(self.selected);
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
        let Some(name) = name.or_else(|| self.session_name.clone()) else {
            self.error("usage: :save <name>");
            return false;
        };
        match self.snapshot().save(&name) {
            Ok(path) => {
                self.session_name = Some(name);
                self.mark_saved();
                self.info(format!("saved {}", path.display()));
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

/// What `:reload` says after reading the config at `path`.
pub(super) fn reloaded(path: &std::path::Path) -> String {
    let shown = completion::with_tilde(path);
    if path.exists() {
        format!("config reloaded from {shown}")
    } else {
        format!("no config file, the defaults apply (tilog --print-config > {shown} makes one)")
    }
}
