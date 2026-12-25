//! A source: one log (a file, standard input or a command), which it reads once, and the tiles
//! that show it. `merged` is the timeline made of several sources.

mod filters;
mod merged;

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

use crate::filter::{Filter, FilterSpec};
use crate::group::GroupRule;
use crate::layout::rotate;
use crate::log::Log;
use crate::pipe;
use crate::session::{FilterTile, SourceState};
use crate::spec::SourceSpec;
use crate::split::Split;
use crate::tile::{Tile, TileMut, TileRef, Window};
use crate::timestamp::LONGEST_MS;

/// Maximum number of lines a source keeps in memory.
const MAX_LINES: usize = 10_000;

/// Most filter tiles per source (the main tile is not counted).
const MAX_FILTER_TILES: usize = 6;

/// Hands out `Source::id`s.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// One log (a file, or the output of a command) and everything shown for it: the main tile plus
/// any filter tiles forked from it.
///
/// This is the "one ingest per source" idea. The source reads its log once and holds the lines
/// (`log`); the tiles only look at them. The overview and the source's own tab both show the
/// main tile (`tiles[0]`), so a source costs the same no matter how many places display it.
pub struct Source {
    /// Never changes and is never reused, unlike the position in the list of sources, which
    /// shifts when one is closed. A merged timeline follows its members by this.
    id: u64,
    spec: SourceSpec,
    /// What makes two sources the same one, so the same log isn't opened twice: the resolved
    /// path of a file, the text of a command. See `Source::identity_of`.
    identity: String,
    /// Where it comes from, as text: the file path, or `ssh:host:/path`, `docker:name`, ...
    path: String,
    /// Short label for tabs and overview tiles: the file name, the container, or a name that
    /// was chosen in the configuration.
    name: String,
    custom_name: Option<String>,
    /// What is read, and the newest lines of it.
    log: Log,
    /// `tiles[0]` is always the main tile.
    tiles: Vec<Tile>,
    /// Index into `tiles` of the tile that receives scroll keys and commands.
    focus: usize,
    /// Which lines belong together as one entry, for the filter tiles.
    group: GroupRule,
    /// How the tab is divided between the main tile and the filter tiles.
    split: Split,
    /// Added to this source's timestamps when it is merged with others (clock skew, time zone).
    clock_offset_ms: i64,
    /// For a merged timeline: the ids of the sources it is made of.
    members: Vec<u64>,
    /// New lines since they were last taken, kept only on request (for a merged timeline).
    collect_fresh: bool,
    fresh: Vec<String>,
    /// Lines per second over the last sampling interval, and the line count at its start.
    rate: f64,
    last_total: u64,
    /// Has the rate been sampled once? (See `update_rate`.)
    rate_started: bool,
    /// The app knows about the question that is open (see `question_is_new`).
    question_noted: bool,
}

impl Source {
    /// Opens a file, or a command such as `ssh:host:/path`, `docker:name`, `kube:pod`.
    /// (The app goes through `open_with`, which also takes a name from the configuration.)
    #[cfg(test)]
    pub fn open(text: &str) -> Result<Self> {
        Self::open_with(text, None, 0)
    }

    /// Like `open`, with a chosen label for the tab (from a named source in the config), and
    /// `rotated` of the log's rotated files read first.
    pub fn open_with(text: &str, name: Option<&str>, rotated: u32) -> Result<Self> {
        let spec = match SourceSpec::parse(text)?.with_rotated(rotated)? {
            SourceSpec::File(path) if pipe::is_pipe(&path) => SourceSpec::Pipe(path),
            spec => spec,
        };
        let (log, derived_name) = match &spec {
            SourceSpec::File(path) => (Log::file(path, MAX_LINES)?, file_name(path)),
            SourceSpec::Pipe(path) if pipe::is_read_once(path) => {
                (Log::pipe(path, MAX_LINES)?, "pipe".to_string())
            }
            SourceSpec::Pipe(path) => (Log::pipe(path, MAX_LINES)?, file_name(path)),
            SourceSpec::Command(command) => {
                // A missing compressed file is reported now, like a missing plain one.
                if let Some(path) = command.local_path() {
                    fs::metadata(path).with_context(|| format!("cannot open {path}"))?;
                }
                (Log::command(command.clone(), MAX_LINES), command.name())
            }
            SourceSpec::Stdin => (Log::stdin(MAX_LINES)?, "stdin".to_string()),
            SourceSpec::Merged => bail!("a merged timeline is made with :merge"),
        };
        // Standard input has no path to show; the others are shown as they are typed.
        let shown = match spec {
            SourceSpec::Stdin => "stdin".to_string(),
            _ => spec.describe(),
        };
        Ok(Self::assemble(
            shown,
            name.map_or(derived_name, str::to_string),
            name,
            spec,
            log,
        ))
    }

    /// A source that counts as standard input but reads nothing: tests can't use the real one.
    #[cfg(test)]
    pub fn fake_stdin() -> Self {
        let SourceSpec::Command(command) = SourceSpec::parse("cmd:true").unwrap() else {
            unreachable!()
        };
        let log = Log::command(command, MAX_LINES);
        Self::assemble("stdin".into(), "stdin".into(), None, SourceSpec::Stdin, log)
    }

    fn assemble(
        path: String,
        name: String,
        custom_name: Option<&str>,
        spec: SourceSpec,
        log: Log,
    ) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            id,
            identity: identity_of_spec(&spec, id),
            spec,
            path,
            name,
            custom_name: custom_name.map(str::to_string),
            log,
            tiles: vec![Tile::main()],
            focus: 0,
            group: GroupRule::default(),
            split: Split::default(),
            clock_offset_ms: 0,
            members: Vec::new(),
            collect_fresh: false,
            fresh: Vec::new(),
            rate: 0.0,
            last_total: 0,
            rate_started: false,
            question_noted: false,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// The identity a source opened from `text` would have, without opening it. `a.log`,
    /// `./a.log`, its absolute path and a symlink to it are one file; `docker:api` is one
    /// container however often it is typed.
    pub fn identity_of(text: &str) -> Result<String> {
        Ok(identity_of_spec(&SourceSpec::parse(text)?, 0))
    }

    /// Where the source reads from.
    pub fn spec(&self) -> &SourceSpec {
        &self.spec
    }

    /// How many of the log's rotated files were read first (`:rotated`).
    pub fn rotated(&self) -> u32 {
        self.spec.rotated()
    }

    /// Is a question from `ssh` waiting for an answer in this source's tile?
    pub fn is_asking(&self) -> bool {
        self.log.is_asking()
    }

    /// `true` once for each new question, so the app can take notice of it.
    pub fn question_is_new(&mut self) -> bool {
        let asking = self.is_asking();
        let new = asking && !self.question_noted;
        self.question_noted = asking;
        new
    }

    /// Is this standard input, or the pipe of a `<(command)`? It can't be saved in a session or
    /// reopened: there is one pipe, and it is read once.
    pub fn is_stdin(&self) -> bool {
        match &self.spec {
            SourceSpec::Stdin => true,
            SourceSpec::Pipe(path) => pipe::is_read_once(path),
            _ => false,
        }
    }

    pub fn is_merged(&self) -> bool {
        matches!(self.spec, SourceSpec::Merged)
    }

    pub fn clock_offset_ms(&self) -> i64 {
        self.clock_offset_ms
    }

    /// `offset -1h`, for the tile's title and the sources box. `None` without an offset.
    pub fn offset_label(&self) -> Option<String> {
        (self.clock_offset_ms != 0).then(|| {
            format!(
                "offset {}",
                crate::merge::describe_offset(self.clock_offset_ms)
            )
        })
    }

    /// `window` as this source's lines write its times.
    pub fn in_own_clock(&self, window: Window) -> Window {
        window.in_clock_of(self.clock_offset_ms)
    }

    pub fn set_clock_offset_ms(&mut self, offset: i64) {
        self.clock_offset_ms = offset;
    }

    /// Rebuilds a source from a saved session: reopens the file and recreates its filter tiles.
    pub fn from_state(state: &SourceState) -> Result<Self> {
        let mut source = Self::open_with(&state.path, state.name.as_deref(), state.rotated)?;
        source.group = GroupRule::parse(&state.group)?;
        source.clock_offset_ms = state.offset_ms.clamp(-LONGEST_MS, LONGEST_MS);
        for tile in &state.filters {
            source.push_filter(Filter::from_specs(&tile.chain)?)?;
        }
        let weights: Vec<Option<u16>> = state.filters.iter().map(|tile| tile.weight).collect();
        source.split = Split::from_saved(state.main_width, &weights);
        source.set_focus(state.focus);
        Ok(source)
    }

    /// What to write into a session file. The path is made absolute, so the session loads
    /// the same files no matter which directory tilog is started from.
    pub fn to_state(&self) -> SourceState {
        // Only a file has a path to make absolute; a command is stored as it is.
        let path = match &self.spec {
            SourceSpec::File(path) | SourceSpec::Pipe(path) => absolute(path),
            SourceSpec::Command(command) => command.describe(),
            SourceSpec::Stdin => "-".to_string(),
            SourceSpec::Merged => "merge:".to_string(), // filled in by the app, which knows positions
        };
        let filters = self
            .tiles
            .iter()
            .filter_map(Tile::filter)
            .enumerate()
            .map(|(index, filter)| FilterTile {
                chain: filter.specs(),
                weight: self.split.saved_weight(index),
            })
            .collect();
        SourceState {
            path,
            name: self.custom_name.clone(),
            rotated: self.spec.rotated(),
            offset_ms: self.clock_offset_ms,
            focus: self.focus,
            group: self.group.describe(),
            filters,
            main_width: self.split.saved_main(),
        }
    }

    /// A number that changes whenever something shown of this source changed without a key
    /// press: lines arrived, matches were found, a scan finished, a command changed state. The
    /// app redraws only when this (or the clock, or an input event) changed, so an idle screen
    /// costs no work.
    pub fn activity(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.total_lines().hash(&mut hasher);
        self.log.is_asking().hash(&mut hasher);
        self.log.status().hash(&mut hasher);
        self.log.lines().unfinished().hash(&mut hasher);
        for tile in &self.tiles {
            tile.matches().hash(&mut hasher);
            tile.filter_state().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Lines received since tilog started.
    pub fn total_lines(&self) -> u64 {
        self.log.lines().received()
    }

    /// Lines per second received during the last sampling interval.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Called about once a second with the seconds since the previous call.
    pub fn update_rate(&mut self, seconds: f64) {
        let total = self.total_lines();
        // The first sample would count the lines read when the source was opened (the backlog
        // of a file) as if they were written during that second, so it only sets the baseline.
        self.rate = if self.rate_started {
            total.saturating_sub(self.last_total) as f64 / seconds
        } else {
            0.0
        };
        self.rate_started = true;
        self.last_total = total;
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The log this source reads.
    pub fn log(&self) -> &Log {
        &self.log
    }

    pub fn log_mut(&mut self) -> &mut Log {
        &mut self.log
    }

    /// Every tile: the main one, then the filters.
    pub fn tiles(&self) -> impl ExactSizeIterator<Item = TileRef<'_>> {
        self.tiles.iter().map(|tile| TileRef::new(tile, &self.log))
    }

    pub fn tile(&self, index: usize) -> Option<TileRef<'_>> {
        let tile = self.tiles.get(index)?;
        Some(TileRef::new(tile, &self.log))
    }

    pub fn tile_mut(&mut self, index: usize) -> Option<TileMut<'_>> {
        let tile = self.tiles.get_mut(index)?;
        Some(TileMut::new(tile, &mut self.log))
    }

    pub fn focus(&self) -> usize {
        self.focus
    }

    pub fn split(&self) -> &Split {
        &self.split
    }

    pub fn split_mut(&mut self) -> &mut Split {
        &mut self.split
    }

    pub fn main(&self) -> TileRef<'_> {
        TileRef::new(&self.tiles[0], &self.log)
    }

    /// Every tile of this source stops following, where it is.
    pub fn pause_all(&mut self) {
        for tile in &mut self.tiles {
            TileMut::new(tile, &mut self.log).pause();
        }
    }

    /// Every tile of this source jumps to its newest line and follows.
    pub fn follow_all(&mut self) {
        for tile in &mut self.tiles {
            TileMut::new(tile, &mut self.log).jump_to_end();
        }
    }

    /// Empties the log: the main tile shows only what comes in from now on. The filter tiles
    /// keep what they found.
    pub fn clear(&mut self) {
        self.log.clear();
        self.tiles[0].log_cleared();
    }

    pub fn set_focus(&mut self, index: usize) {
        if index < self.tiles.len() {
            self.focus = index;
        }
    }

    pub fn cycle_focus(&mut self, delta: isize) {
        self.focus = rotate(self.focus, self.tiles.len(), delta);
    }

    /// Takes in what the background threads delivered. Returns `true` if more may be waiting.
    ///
    /// Filters on a command's output have no thread of their own: they are shown each new line
    /// as the log takes it in.
    pub fn pump(&mut self) -> bool {
        for tile in &mut self.tiles {
            tile.hold_still(&self.log);
        }
        let keep_older = !self.tiles[0].is_following();
        let mut busy = self.log.pump(keep_older, |line| {
            for tile in &mut self.tiles[1..] {
                tile.feed(line);
            }
            if self.collect_fresh {
                self.fresh.push(line.to_string());
            }
        });
        for tile in &mut self.tiles[1..] {
            busy |= tile.pump();
        }
        busy
    }

    pub fn group(&self) -> &GroupRule {
        &self.group
    }

    /// Changes which lines form an entry. Filter tiles are rebuilt, because what they have
    /// indexed so far was cut into entries by the old rule.
    pub fn set_group(&mut self, rule: GroupRule) -> Result<()> {
        let chains: Vec<Vec<FilterSpec>> = self
            .tiles
            .iter()
            .filter_map(Tile::filter)
            .map(Filter::specs)
            .collect();
        let (focus, split) = (self.focus, self.split.clone());

        self.tiles.truncate(1); // dropping the old tiles stops their scanner threads
        self.split.cleared();
        self.group = rule;
        for chain in chains {
            self.push_filter(Filter::from_specs(&chain)?)?;
        }
        self.split = split; // the same tiles again, so the same sizes
        self.set_focus(focus);
        Ok(())
    }
}

/// The last part of `path`.
fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// `path` as an absolute path without symlinks. A file that isn't there yet gets the path it
/// will have, as far as its folder exists.
fn absolute(path: &str) -> String {
    let found = fs::canonicalize(path).or_else(|e| {
        let file = Path::new(path);
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return Err(e);
        };
        let folder = if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        };
        fs::canonicalize(folder).map(|folder| folder.join(name))
    });
    found.map_or_else(
        |_| path.to_string(),
        |absolute| absolute.to_string_lossy().into_owned(),
    )
}

/// See `Source::identity_of`. `id` only matters for a merged timeline, which is never the same
/// as another source.
fn identity_of_spec(spec: &SourceSpec, id: u64) -> String {
    match spec {
        SourceSpec::File(path) | SourceSpec::Pipe(path) => absolute(path),
        // A rotated log here is the file it follows.
        SourceSpec::Command(command) => match command.local_path() {
            Some(path) => identity_of_spec(&SourceSpec::File(path.to_string()), id),
            None => command.describe(),
        },
        SourceSpec::Stdin => "stdin:".to_string(),
        SourceSpec::Merged => format!("merge:{id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(pattern: &str, regex: bool, ignore_case: bool) -> FilterSpec {
        FilterSpec {
            pattern: pattern.into(),
            regex,
            ignore_case,
            exclude: false,
            errors: false,
        }
    }

    /// Takes in what arrives until `done` holds.
    fn pump_until(source: &mut Source, done: impl Fn(&Source) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done(source) {
            assert!(std::time::Instant::now() < deadline, "timed out");
            source.pump();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn a_long_compressed_log_says_that_its_start_is_not_held() {
        let dir = std::env::temp_dir().join(format!("tilog-source-bz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = |name: &str, lines: usize| {
            let path = dir.join(name);
            std::fs::write(&path, "x\n".repeat(lines)).unwrap();
            let packed = std::process::Command::new("bzip2").arg(&path).status();
            assert!(packed.unwrap().success());
            let mut source = Source::open(&format!("{}.bz2", path.display())).unwrap();
            pump_until(&mut source, |s| {
                s.log().state().is_some_and(|s| s == "ended: finished")
            });
            assert_eq!(source.total_lines(), lines as u64);
            source.tile(0).unwrap().title("x", usize::MAX)
        };
        assert!(!open("short.log", MAX_LINES).contains("dropped"));
        assert!(open("long.log", MAX_LINES + 1).contains("older lines dropped"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_file_is_waited_for_with_its_filters() {
        let dir = std::env::temp_dir().join(format!("tilog-source-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.log");
        let text = path.to_str().unwrap();
        let mut source = Source::open(text).unwrap();
        source.open_filter(&spec("SEVERE", false, false)).unwrap();
        source.pump();
        assert_eq!(
            source.log().state().as_deref(),
            Some("waiting for the file")
        );
        let before = (source.identity().to_string(), source.to_state().path);

        std::fs::write(&path, "INFO a\nSEVERE b\n").unwrap();
        pump_until(&mut source, |s| {
            s.total_lines() == 2 && s.tile(1).unwrap().matches() == Some(1)
        });
        assert_eq!(source.log().state(), None);
        // The same file under the same name as when it was not there.
        assert_eq!(before.0, Source::identity_of(text).unwrap());
        assert_eq!(before.1, source.to_state().path);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forks_and_closes_filter_tiles() {
        let path =
            std::env::temp_dir().join(format!("tilog-source-test-{}.log", std::process::id()));
        std::fs::write(&path, "INFO a\nSEVERE b\n").unwrap();

        let mut source = Source::open(path.to_str().unwrap()).unwrap();
        assert_eq!(source.name(), path.file_name().unwrap().to_str().unwrap());
        assert!(
            !source.close_focused(),
            "the main tile can't be closed on its own"
        );

        source.open_filter(&spec("SEVERE", false, false)).unwrap();
        assert_eq!((source.tiles().len(), source.focus()), (2, 1));
        assert!(source.open_filter(&spec("(", true, false)).is_err());

        source.cycle_focus(1);
        assert_eq!(source.focus(), 0);
        source.cycle_focus(-1);
        assert!(source.close_focused());
        assert_eq!((source.tiles().len(), source.focus()), (1, 0));

        assert!(Source::open("/definitely/not/here.log").is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn close_filters_and_session_state_roundtrip() {
        let path =
            std::env::temp_dir().join(format!("tilog-state-test-{}.log", std::process::id()));
        std::fs::write(&path, "INFO a\nSEVERE b\n").unwrap();

        let mut source = Source::open(path.to_str().unwrap()).unwrap();
        source.open_filter(&spec("SEVERE", false, false)).unwrap();
        source.open_filter(&spec("b", false, true)).unwrap();

        // Save and restore: same filter chains, same focus.
        let state = source.to_state();
        assert_eq!(state.filters.len(), 2);
        assert_eq!(
            state.filters[1].chain.len(),
            2,
            "the second filter inherits the first"
        );
        let restored = Source::from_state(&state).unwrap();
        assert_eq!(restored.tiles().len(), 3);
        assert_eq!(restored.focus(), 2);
        assert_eq!(
            restored.tile(2).unwrap().filter().unwrap().label(),
            "SEVERE + b",
            "lowercase ignores case anyway: no (i)"
        );

        // An offset that no `:offset` would take, from a session edited by hand.
        let odd = SourceState {
            offset_ms: i64::MIN,
            ..state
        };
        let odd = Source::from_state(&odd).unwrap();
        assert_eq!(odd.clock_offset_ms(), -LONGEST_MS);

        assert_eq!(source.close_filters(), 2);
        assert_eq!((source.tiles().len(), source.focus()), (1, 0));
        assert_eq!(source.close_filters(), 0);
        std::fs::remove_file(&path).unwrap();
    }
    #[test]
    fn a_timeline_starts_from_the_live_lines_whatever_the_main_tile_shows() {
        let path =
            std::env::temp_dir().join(format!("tilog-source-live-{}.log", std::process::id()));
        let lines: String = (0..MAX_LINES + 2000)
            .map(|n| format!("2026-12-22 10:00:00 INFO line {n}\n"))
            .collect();
        std::fs::write(&path, lines).unwrap();
        let mut source = Source::open(path.to_str().unwrap()).unwrap();
        let start = std::time::Instant::now();
        while source.total_lines() < MAX_LINES as u64 {
            assert!(start.elapsed().as_secs() < 5, "the lines never arrived");
            source.pump();
        }

        // The main tile goes back to the start of the file, which is no longer held.
        let mut main = source.tile_mut(0).unwrap();
        assert!(main.show_offset(0, 1, 20));
        assert!(main.is_history_view());
        let merged = Source::merged(&[&source]);
        let last = merged.main().visible(1);
        assert!(last[0].ends_with("line 11999"), "{last:?}");
        assert_eq!(merged.log().snapshot().len(), MAX_LINES);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_filter_on_a_stream_sees_every_new_line_once() {
        let mut source = Source::fake_stdin();
        let (tx, rx) = std::sync::mpsc::channel();
        source.log = Log::for_test(rx, None); // holds 100 lines
        source.open_filter(&spec("hit", false, false)).unwrap();
        // More at once than the log holds: the filter must not miss what is dropped again.
        let line = |n: u64| (n, format!("2026-12-22 10:00:00 INFO hit {n}"));
        tx.send(crate::tail::TailMsg::Lines((0..500).map(line).collect()))
            .unwrap();
        source.pump();
        std::thread::sleep(std::time::Duration::from_millis(200));
        source.pump(); // the last entry is complete once nothing followed it
        assert_eq!(source.tile(1).unwrap().matches(), Some(500));
        assert_eq!(source.log().snapshot().len(), 100);
    }
}
