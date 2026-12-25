//! The commands about time: `:goto` a time or a step in time (or a line), `:sync`, `:merge` and
//! `:offset`.

use super::no_such_source;
use crate::app::searching::Goal;
use crate::app::{App, NO_SOURCE};
use crate::merge::describe_offset;
use crate::number::count;
use crate::source::Source;
use crate::tile::{LineJump, Reach};
use crate::timestamp;
use crate::when::When;

impl App {
    /// `:goto 1200`: that line of the log, or of a filter tile's matches.
    pub(in crate::app) fn goto_line(&mut self, line: u64) {
        match self.with_target(|tile| tile.jump_to_line(line)) {
            Some(LineJump::Shown) => self.info(format!("jumped to line {line}")),
            Some(LineJump::InFile(there)) => {
                self.search_file(Goal::Line(line), move |stop| there.find(stop));
            }
            Some(LineJump::PastEnd { lines }) => self.error(format!(
                "no line {line}: there {} {}",
                if lines == 1 { "is" } else { "are" },
                count(lines, "line", "lines")
            )),
            Some(LineJump::Dropped { first }) => self.error(format!(
                "line {line} is no longer held: the first one is {first}"
            )),
            None => self.error(NO_SOURCE),
        }
    }

    /// `:goto -5m`: the moment that far from the first line shown, which needs a time.
    pub(in crate::app) fn goto_by(&mut self, ms: i64) {
        let from = self.target().map(|tile| tile.shown_time());
        match from {
            Some(Some(from)) => self.goto_time(&When::at(from + ms)),
            Some(None) => self.error("no time in the lines shown: scroll to a line that has one"),
            None => self.error(NO_SOURCE),
        }
    }

    /// `:sync`: every other source shows the moment this one shows (its marked line, or the
    /// first line on screen with a time), clock offsets taken into account: in an incident,
    /// what the other services did at the same time.
    pub(in crate::app) fn sync(&mut self) {
        let here = self.here();
        let time = match self.target().map(|tile| tile.shown_time()) {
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
        let (moved, without) = self.jump_sources(Some(here), |source| {
            When::at(moment - source.clock_offset_ms())
        });
        let clock = timestamp::utc_clock(time);
        match (moved, without) {
            (0, 0) => self.error("no other source to show it in: :add one first"),
            (0, _) => self.error("the other sources have no times to go to"),
            _ => self.say_jumped(moved, without, &clock),
        }
    }

    /// `:goto 08:16` and `:goto #deploy`: in a source tab the focused tile goes there; on the
    /// overview every source does, since a moment is the same for all of them (with their
    /// clock offsets, for a moment with a date).
    pub(in crate::app) fn goto_moment(&mut self, when: &When) {
        if self.tab > 0 {
            self.goto_time(&when.in_clock_of(self.here_offset_ms()));
            return;
        }
        let (moved, without) = self.jump_sources(None, |source| match when.moment() {
            Some(ms) => When::at(ms - source.clock_offset_ms()),
            None => *when,
        });
        match (moved, without) {
            (0, 0) => self.error(NO_SOURCE),
            (0, _) => self.error("the sources have no times to go to"),
            _ => self.say_jumped(moved, without, &when.clock_text()),
        }
    }

    /// The clock offset of the source that commands act on.
    pub(in crate::app) fn here_offset_ms(&self) -> i64 {
        self.sources
            .get(self.here())
            .map_or(0, Source::clock_offset_ms)
    }

    /// Every source but `skip` (and the merged timeline, which follows its sources) shows the
    /// moment `at` gives for it. How many went there, and how many have no times to go to.
    fn jump_sources(
        &mut self,
        skip: Option<usize>,
        at: impl Fn(&Source) -> When,
    ) -> (usize, usize) {
        let (mut moved, mut without) = (0, 0);
        for (index, source) in self.sources.iter_mut().enumerate() {
            if Some(index) == skip || source.is_merged() {
                continue;
            }
            let when = at(source);
            match source.tile_mut(0).map(|mut tile| tile.jump_to_time(&when)) {
                Some(Ok(_)) => moved += 1,
                _ => without += 1,
            }
        }
        (moved, without)
    }

    /// `2 sources at 08:16:50 (:follow -a goes back to live)`, and how many had no times.
    fn say_jumped(&mut self, moved: usize, without: usize, clock: &str) {
        let sources = |n: usize| count(n as u64, "source", "sources");
        let without = if without == 0 {
            String::new()
        } else {
            format!(", {} without times", sources(without))
        };
        self.info(format!(
            "{} at {clock}{without} (:follow -a goes back to live)",
            sources(moved)
        ));
    }

    /// `:goto <time>`: the focused tile shows the line at or after that moment.
    pub(in crate::app) fn goto_time(&mut self, when: &When) {
        match self.with_target(|tile| tile.jump_to_time(when)) {
            Some(Ok(landed)) if landed.past_end => {
                let last = match self.reach() {
                    Reach::Filter => "after the last line of this filter",
                    _ => "after the last line",
                };
                self.info(format!(
                    "{last}: showing the last one with a time, {}",
                    timestamp::utc_clock(landed.time)
                ));
            }
            Some(Ok(landed)) => {
                self.info(format!("jumped to {}", timestamp::utc_clock(landed.time)));
            }
            // `{:#}` prints the whole chain: "cannot read app.log: No such file or directory".
            Some(Err(err)) => self.error(format!("{err:#}")),
            None => self.error(NO_SOURCE),
        }
    }

    /// The sources `:merge` (or `:edit` on the timeline) names, as ids: tab numbers or names,
    /// every source if there are none. At least two, none of them a merged timeline.
    pub(in crate::app) fn merge_ids(&self, words: &[String]) -> Result<Vec<u64>, String> {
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
                _ => return Err(no_such_source(word)),
            }
        }
        if ids.len() < 2 {
            return Err(
                "merging needs at least two sources: :merge for all, or :merge 1 2 (tab numbers)"
                    .to_string(),
            );
        }
        Ok(ids)
    }

    /// `:merge`: one new tab with the chosen sources interleaved by timestamp. There is only
    /// ever one, so merging again replaces it (which is also how a changed `:offset` is applied).
    pub(in crate::app) fn merge(&mut self, words: &[String]) {
        // Resolve the words to source ids first: positions shift when the old timeline goes.
        let ids = match self.merge_ids(words) {
            Ok(ids) => ids,
            Err(problem) => {
                self.error(problem);
                return;
            }
        };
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

    /// `:offset`: what to add to the timestamps of the source in question: for markers, `:sync`
    /// and `:merge`.
    pub(in crate::app) fn offset(&mut self, ms: i64) {
        let index = self.here();
        let Some(source) = self.sources.get_mut(index) else {
            self.error(NO_SOURCE);
            return;
        };
        if source.is_merged() {
            self.error("a merged timeline has no clock of its own: set :offset on a source");
            return;
        }
        source.set_clock_offset_ms(ms);
        let (id, name) = (source.id(), source.name().to_string());
        let shift = describe_offset(ms);
        // A merged timeline with this source is built again at once, filters and sizes kept.
        let in_timeline = self
            .sources
            .iter()
            .any(|source| source.is_merged() && source.members().contains(&id));
        if !in_timeline {
            self.info(format!(
                "clock offset of {name}: {shift} (for markers, :sync, :merge)"
            ));
            return;
        }
        match self.remerge_after_edit(id, id) {
            None => self.info(format!(
                "clock offset of {name}: {shift} (the merged timeline is in step)"
            )),
            Some(problem) => self.error(format!(
                "clock offset of {name}: {shift}, but the merged timeline kept the old one: {problem}"
            )),
        }
    }
}
