//! Searching the part of a file that is not loaded (`/`, `n`/`N`, `]`/`[`), while the screen goes
//! on. Most files answer within the key press; for a very big one the status line says that it
//! is being searched, and any key ends that, so the view never jumps away from what you do next.

use std::io;
use std::time::Duration;

use super::App;
use crate::background::{AT_ONCE, Background, Progress, Stop};
use crate::file_search::{Beyond, Hit};
use crate::highlight::Highlight;

const SEARCHING: &str = "searching the whole file (Esc stops)";

/// A search that is running.
pub(super) struct Searching {
    job: Background<io::Result<Option<Hit>>>,
    /// The source whose main tile will show what is found (`Source::id`).
    source: u64,
    goal: Goal,
}

/// What is looked for.
#[derive(Clone)]
pub(super) enum Goal {
    /// The search of `/`, by its text.
    Match(String),
    /// An error line.
    Error,
    /// A line by its number.
    Line(u64),
}

impl App {
    /// Searches `beyond` the loaded lines of the source at hand, and shows what is found.
    pub(super) fn search_beyond(&mut self, beyond: Beyond, highlight: Highlight, goal: Goal) {
        self.search_file(goal, move |stop| beyond.search(&highlight, stop));
    }

    /// Runs `search` over the file of the source at hand, and shows what it finds.
    pub(super) fn search_file(
        &mut self,
        goal: Goal,
        search: impl FnOnce(&Stop) -> io::Result<Option<Hit>> + Send + 'static,
    ) {
        let Some(source) = self.sources.get(self.here()) else {
            return;
        };
        self.searching = Some(Searching {
            job: Background::start(search),
            source: source.id(),
            goal,
        });
        if !self.look_at_search(AT_ONCE) {
            self.info(SEARCHING);
        }
    }

    /// A search that is running and doesn't end by itself.
    #[cfg(test)]
    pub(super) fn search_for_test(&mut self, beyond: Beyond) {
        let job = Background::start(move |stop| {
            while !stop.is_asked() {
                std::thread::sleep(Duration::from_millis(1));
            }
            beyond.search(&Highlight::literal("nowhere"), stop)
        });
        self.searching = Some(Searching {
            job,
            source: self.sources[self.here()].id(),
            goal: Goal::Error,
        });
        self.notice = None;
        assert!(self.check_search(), "it says that it is searching");
    }

    /// From the main loop: whether the screen has something new to say of a search.
    pub(super) fn check_search(&mut self) -> bool {
        if self.searching.is_none() {
            return false;
        }
        if self.look_at_search(Duration::ZERO) {
            return true;
        }
        // Messages fade; this one stays for as long as it is true.
        let faded = self.notice.is_none();
        if faded {
            self.info(SEARCHING);
        }
        faded
    }

    /// Ends a search that is running. Returns whether there was one.
    pub(super) fn stop_search(&mut self) -> bool {
        let running = self.searching.take().is_some();
        if running {
            self.notice = None;
        }
        running
    }

    /// If the search is done within `wait`, shows what it found. Returns whether it is done.
    fn look_at_search(&mut self, wait: Duration) -> bool {
        let Some(Searching { job, source, goal }) = &self.searching else {
            return true;
        };
        let found = match job.progress(wait) {
            Progress::Running => return false,
            Progress::Done(found) => found,
            Progress::Failed => Err(io::Error::other("the search stopped")),
        };
        let (source, goal) = (*source, goal.clone());
        self.searching = None;
        self.notice = None;
        self.selection.clear();
        let is_error = matches!(goal, Goal::Error);
        match found {
            Ok(Some(hit)) => {
                let shown = self
                    .sources
                    .iter_mut()
                    .find(|open| open.id() == source)
                    .and_then(|open| open.tile_mut(0))
                    .is_some_and(|mut main| match goal {
                        Goal::Line(_) => main.show_line(hit.offset),
                        _ => main.show_hit(hit.offset, is_error),
                    });
                if !shown {
                    self.error("cannot show the match: the file is not readable");
                } else if let Goal::Line(line) = goal {
                    self.info(format!("jumped to line {line}"));
                } else if hit.wrapped {
                    self.info(if is_error {
                        "error lines wrapped around"
                    } else {
                        "search wrapped around"
                    });
                }
            }
            Ok(None) => self.error(match goal {
                Goal::Match(text) => format!("pattern not found: {text}"),
                Goal::Error => "no error lines in this file".to_string(),
                Goal::Line(line) => format!("no line {line}: the log is shorter"),
            }),
            Err(err) => self.error(format!("cannot search the file: {err}")),
        }
        true
    }
}
