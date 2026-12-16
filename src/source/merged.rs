//! The merged timeline as a source: built from other sources, and fed their new lines.

use std::mem;

use anyhow::Result;

use super::Source;
use crate::filter::Filter;
use crate::merge::{self, MemberInit};
use crate::spec::SourceSpec;
use crate::tile::Tile;

impl Source {
    /// A timeline that interleaves `sources` by timestamp, as a source of its own.
    pub fn merged(sources: &[&Source]) -> Self {
        let names: Vec<&str> = sources.iter().map(|source| source.name.as_str()).collect();
        let labels = merge::short_labels(&names);
        let members = sources
            .iter()
            .zip(labels)
            .map(|(source, label)| MemberInit {
                id: source.id,
                label,
                offset_ms: source.clock_offset_ms,
                lines: source.tiles[0].snapshot(),
            })
            .collect();
        let main = Tile::merged(members);

        let names: Vec<&str> = sources.iter().map(|s| s.name.as_str()).collect();
        let mut merged = Self::assemble(
            format!("merged: {}", names.join(" + ")),
            "merged".to_string(),
            None,
            SourceSpec::Merged,
            main,
        );
        merged.members = sources.iter().map(|source| source.id).collect();
        merged
    }

    /// This merged timeline built again from `sources` (after one of them was pointed
    /// elsewhere), keeping its filter tiles, grouping, sizes and focus.
    pub fn remerged(&self, sources: &[&Source]) -> Result<Self> {
        let mut merged = Self::merged(sources);
        merged.group = self.group.clone();
        for filter in self.tiles.iter().filter_map(Tile::filter) {
            merged.push_filter(Filter::from_specs(&filter.specs())?)?;
        }
        merged.split = self.split.clone();
        merged.set_focus(self.focus);
        Ok(merged)
    }

    /// The ids of the sources a merged timeline is made of.
    pub fn members(&self) -> &[u64] {
        &self.members
    }

    /// Ask for the new lines of the main tile to be kept for `take_fresh`.
    pub fn set_collect_fresh(&mut self, collect: bool) {
        self.collect_fresh = collect;
    }

    /// The lines that arrived since the last call (only while `set_collect_fresh(true)`).
    pub fn take_fresh(&mut self) -> Vec<String> {
        mem::take(&mut self.fresh)
    }

    /// For a merged timeline: hands it the new lines of the sources it follows.
    pub fn merge_in(&mut self, fresh: &[(u64, Vec<String>)]) {
        for (id, lines) in fresh {
            self.tiles[0].merge_feed(*id, lines);
        }
    }
}
