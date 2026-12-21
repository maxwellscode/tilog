//! The commands about time: `:goto` a time or a step in time, `:sync`, `:merge` and `:offset`.

use super::no_such_source;
use crate::app::{App, NO_SOURCE};
use crate::merge::describe_offset;
use crate::source::Source;
use crate::timestamp;
use crate::when::When;

impl App {
    /// `:goto -5m`: the moment that far from the first line shown, which needs a time.
    pub(in crate::app) fn goto_by(&mut self, ms: i64) {
        let from = self.with_target(|tile| tile.shown_time());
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

    /// `:goto 08:16` and `:goto #deploy`: in a source tab the focused tile goes there; on the
    /// overview every source does, since a moment is the same for all of them (with their
    /// clock offsets, for a moment with a date).
    pub(in crate::app) fn goto_moment(&mut self, when: &When) {
        if self.tab > 0 {
            self.goto_time(when);
            return;
        }
        let (mut moved, mut without) = (0, 0);
        for source in &mut self.sources {
            if source.is_merged() {
                continue;
            }
            let here = match when.moment() {
                Some(ms) => When::at(ms - source.clock_offset_ms()),
                None => *when,
            };
            match source.tile_mut(0).map(|tile| tile.jump_to_time(&here)) {
                Some(Ok(_)) => moved += 1,
                _ => without += 1,
            }
        }
        let clock = when.clock_text();
        let sources = |n: usize| format!("{n} {}", if n == 1 { "source" } else { "sources" });
        match (moved, without) {
            (0, 0) => self.error(NO_SOURCE),
            (0, _) => self.error("the sources have no times to go to"),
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
    pub(in crate::app) fn goto_time(&mut self, when: &When) {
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

    /// `:offset`: shifts the timestamps of the source in question, for the next `:merge`.
    pub(in crate::app) fn offset(&mut self, ms: i64) {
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
        let (id, name) = (source.id(), source.name().to_string());
        let shift = describe_offset(ms);
        // A merged timeline with this source is built again at once, filters and sizes kept.
        let in_timeline = self
            .sources
            .iter()
            .any(|source| source.is_merged() && source.members().contains(&id));
        if !in_timeline {
            self.info(format!(
                "clock offset of {name}: {shift} (:merge and :sync use it)"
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
