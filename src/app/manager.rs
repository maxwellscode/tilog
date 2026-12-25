//! Managing the open sources: the sources box (`S` or `:sources`), and what can be done to a
//! source from it or with a command: point it somewhere else (`:edit`), close it, move it.

use super::{App, NO_SOURCE};
use crate::app::overlay::{BoxKind, Overlay};
use crate::source::Source;
use anyhow::{Result, bail};

/// The sources box, while it is open.
#[derive(Default)]
pub(super) struct SourcesBox {
    /// The row that is highlighted: a position in `App::sources`.
    pub(super) highlighted: usize,
}

impl App {
    /// `S` or `:sources`. The row of the source that is showing (or selected) starts out
    /// highlighted.
    pub(super) fn open_sources_box(&mut self) {
        self.overlays.close(BoxKind::Help);
        self.overlays.open(Overlay::Sources(SourcesBox {
            highlighted: self.here(),
        }));
        self.clamp_highlight();
    }

    pub(super) fn close_sources_box(&mut self) {
        self.overlays.close(BoxKind::Sources);
    }

    /// Leaves the sources box, if it is open, for the tab of the highlighted source, as Enter
    /// does. In another tab than the one behind the box, the log itself is focused: which of its
    /// tiles was focused last can't be seen from the box.
    pub(super) fn open_highlighted(&mut self) {
        let Some(row) = self.overlays.sources_box().map(|open| open.highlighted) else {
            return;
        };
        self.close_sources_box();
        if self.tab != row + 1
            && let Some(source) = self.sources.get_mut(row)
        {
            source.set_focus(0);
            self.tab = row + 1;
        }
    }

    /// Keeps the highlight on a row that exists, after sources came or went.
    pub(super) fn clamp_highlight(&mut self) {
        let last = self.sources.len().saturating_sub(1);
        if let Some(sources_box) = self.overlays.sources_box_mut() {
            sources_box.highlighted = sources_box.highlighted.min(last);
        }
    }

    /// `:edit <source>`: the source reads from somewhere else, for example the new pod after a
    /// deploy. Its filters, sizes, grouping and clock offset stay, and so does its place (and
    /// tab number). If the new path can't be opened, the old source stays as it was.
    pub(super) fn edit_source(&mut self, text: &str) -> Result<String> {
        let index = self.here();
        let Some(source) = self.sources.get(index) else {
            bail!("{NO_SOURCE}");
        };
        if source.is_stdin() {
            bail!("standard input can't be pointed elsewhere: pipe the new input into tilog");
        }
        if source.is_merged() {
            return self.edit_merged(index, text);
        }

        // A name from the configuration means its spec, as with `:add`.
        let text = text.trim();
        let (spec, name) = match self.named_sources.iter().find(|named| named.name == text) {
            Some(named) => (named.spec.clone(), Some(named.name.clone())),
            None => (text.to_string(), None),
        };
        let identity = Source::identity_of(&spec)?;
        if let Some(other) = self.sources.iter().position(|s| s.identity() == identity) {
            if other == index {
                return Ok(format!("{} already reads from there", source.name()));
            }
            bail!("already open as tab {}", other + 1);
        }

        let mut state = source.to_state();
        state.path = spec;
        state.name = name; // a name from the configuration belonged to the old path
        let (old_id, old_name) = (source.id(), source.name().to_string());
        let edited = Source::from_state(&state)?;
        // Dropping the old source stops its command.
        self.sources[index] = edited;

        let mut message = format!("{old_name} now reads {}", self.sources[index].path());
        if let Some(problem) = self.remerge_after_edit(old_id, self.sources[index].id()) {
            message += &format!(" (the merged timeline kept the old one: {problem})");
        }
        Ok(message)
    }

    /// `:rotated 7`: the source reads that many of its log's rotated files first, built again
    /// in its place with its filters, sizes and clock offset. `0` reads the log alone.
    pub(super) fn set_rotated(&mut self, older: u32) -> Result<String> {
        let index = self.here();
        let Some(source) = self.sources.get(index) else {
            bail!("{NO_SOURCE}");
        };
        if source.is_stdin() || source.is_merged() {
            bail!(
                "rotated files are read for a file or an ssh: file, not {}",
                source.name()
            );
        }
        let name = source.name().to_string();
        if source.rotated() == older {
            return Ok(format!("{name} reads {} already", files(older)));
        }
        let mut state = source.to_state();
        state.rotated = older;
        let old_id = source.id();
        let rebuilt = Source::from_state(&state)?;
        // Dropping the old source stops its command.
        self.sources[index] = rebuilt;
        let mut message = match older {
            0 => format!("{name} reads its log alone (:rotated 7 reads older files too)"),
            _ => format!("{name} reads {} first (:rotated 0 goes back)", files(older)),
        };
        if let Some(problem) = self.remerge_after_edit(old_id, self.sources[index].id()) {
            message += &format!(" (the merged timeline kept the old one: {problem})");
        }
        Ok(message)
    }

    /// `:edit 1 2 4` on the merged timeline: it is made of those sources (tab numbers or
    /// names), built again in its place with its filters, grouping and sizes.
    fn edit_merged(&mut self, index: usize, text: &str) -> Result<String> {
        let words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
        let ids = self.merge_ids(&words).map_err(anyhow::Error::msg)?;
        let members: Vec<&Source> = ids
            .iter()
            .filter_map(|id| self.sources.iter().find(|source| source.id() == *id))
            .collect();
        let rebuilt = self.sources[index].remerged(&members)?;
        self.sources[index] = rebuilt;
        Ok(format!(
            "the timeline is now made of tabs {} (its filters stay)",
            self.member_list(&self.sources[index])
        ))
    }

    /// The tab numbers of the sources a merged timeline is made of, in order.
    pub(super) fn member_tabs(&self, timeline: &Source) -> Vec<usize> {
        let mut tabs: Vec<usize> = timeline
            .members()
            .iter()
            .filter_map(|id| self.sources.iter().position(|other| other.id() == *id))
            .map(|index| index + 1)
            .collect();
        tabs.sort_unstable();
        tabs
    }

    /// `member_tabs` as text, `1, 2, 4`.
    pub(super) fn member_list(&self, timeline: &Source) -> String {
        let tabs: Vec<String> = self
            .member_tabs(timeline)
            .iter()
            .map(usize::to_string)
            .collect();
        tabs.join(", ")
    }

    /// What `:edit` would change for source `index`, to start the prompt from: its path, or
    /// for the merged timeline the tabs it is made of (`1 2 4`). `None` for standard input.
    pub(super) fn edit_text(&self, index: usize) -> Option<String> {
        let source = self.sources.get(index)?;
        if source.is_stdin() {
            return None;
        }
        if source.is_merged() {
            let tabs: Vec<String> = self
                .member_tabs(source)
                .iter()
                .map(usize::to_string)
                .collect();
            return Some(tabs.join(" "));
        }
        Some(source.path().to_string())
    }

    /// A merged timeline that had the source `old` gets the source `new` in its place, built
    /// again where it is (same tab, filters and sizes). A timeline that can't be rebuilt stays
    /// as it was, with the old source's lines; then this says why.
    pub(super) fn remerge_after_edit(&mut self, old: u64, new: u64) -> Option<String> {
        let mut problem = None;
        for index in 0..self.sources.len() {
            let timeline = &self.sources[index];
            if !timeline.is_merged() || !timeline.members().contains(&old) {
                continue;
            }
            let members: Vec<&Source> = timeline
                .members()
                .iter()
                .map(|&id| if id == old { new } else { id })
                .filter_map(|id| self.sources.iter().find(|source| source.id() == id))
                .collect();
            match timeline.remerged(&members) {
                Ok(rebuilt) => self.sources[index] = rebuilt,
                Err(err) => problem = Some(format!("{err:#}")),
            }
        }
        problem
    }

    /// Closes source `index`. The tab that is showing and the selection stay on the sources
    /// they were on; the closed source's own tab goes back to the overview. Returns its name,
    /// or `None` if there is no such source.
    pub(super) fn close_source(&mut self, index: usize) -> Option<String> {
        if index >= self.sources.len() {
            return None;
        }
        // Dropping the source drops its tiles and channels; their threads stop by themselves,
        // and a command's process is killed.
        let source = self.sources.remove(index);
        self.tab = match self.tab {
            tab if tab == index + 1 => 0,
            tab if tab > index + 1 => tab - 1,
            tab => tab,
        };
        if self.selected > index {
            self.selected -= 1;
        }
        self.selected = self.selected.min(self.sources.len().saturating_sub(1));
        self.clamp_highlight();
        Some(source.name().to_string())
    }

    /// Moves source `index` one place down (or up), which changes its tab number. The tab that
    /// is showing and the selection follow their sources. Returns where it went.
    pub(super) fn move_source(&mut self, index: usize, down: bool) -> Option<usize> {
        let other = if down {
            index + 1
        } else {
            index.checked_sub(1)?
        };
        if other >= self.sources.len() {
            return None;
        }
        self.sources.swap(index, other);
        let swapped = |position: usize| match position {
            p if p == index => other,
            p if p == other => index,
            p => p,
        };
        self.selected = swapped(self.selected);
        if let Some(open) = self.tab.checked_sub(1) {
            self.tab = swapped(open) + 1;
        }
        Some(other)
    }
}

/// `1 rotated file`, `7 rotated files`, `its log alone`.
fn files(older: u32) -> String {
    match older {
        0 => "its log alone".to_string(),
        1 => "1 rotated file".to_string(),
        n => format!("{n} rotated files"),
    }
}
