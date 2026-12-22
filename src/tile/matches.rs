//! What every filter tile is, whether it reads the whole file (`FilterView`, filled by a scan
//! on another thread) or only the lines as they arrive (`StreamFilterView`, for standard input
//! and commands): its matching entries, which one `n`/`N` is on, and where each is in the
//! source. The tile asks this, not which kind it holds.

use super::content::Content;
use super::search::Link;
use crate::filter::Filter;
use crate::filter_view::FilterView;
use crate::lines::Lines;
use crate::stream_filter::StreamFilterView;
use std::ops::Range;

pub(super) trait Matches: Lines {
    fn filter(&self) -> &Filter;
    /// How many entries matched.
    fn len(&self) -> usize;
    /// How many of them are kept to step through (fewer when more matched than fit).
    fn kept(&self) -> usize;
    /// Moves to the next (`forward`) or previous entry from the one at `anchor_row`: which one,
    /// and whether it went round.
    fn step(&mut self, forward: bool, anchor_row: u64) -> Option<(usize, bool)>;
    /// The entry that holds display row `row`.
    fn entry_of_row(&self, row: u64) -> Option<usize>;
    /// Where entry `index` is in the source, and how many lines it has.
    fn entry_link(&self, index: usize) -> (Link, usize);
    /// The first display row of entry `index`.
    fn first_row(&self, index: usize) -> u64;
    /// Forgets the entry `n`/`N` was on: the next one starts from the view.
    fn forget_current(&mut self);
    fn current_index(&self) -> Option<usize>;
    /// The rows of the entry `n`/`N` is on.
    fn current_rows(&self) -> Option<Range<u64>>;
    /// Still reading the file for matches.
    fn is_scanning(&self) -> bool {
        false
    }
    /// More entries matched than are kept.
    fn is_limited(&self) -> bool {
        false
    }
}

impl Matches for FilterView {
    fn filter(&self) -> &Filter {
        FilterView::filter(self)
    }
    fn len(&self) -> usize {
        FilterView::len(self)
    }
    fn kept(&self) -> usize {
        FilterView::len(self)
    }
    fn step(&mut self, forward: bool, anchor_row: u64) -> Option<(usize, bool)> {
        FilterView::step(self, forward, anchor_row)
    }
    fn entry_of_row(&self, row: u64) -> Option<usize> {
        FilterView::entry_of_row(self, row)
    }
    fn entry_link(&self, index: usize) -> (Link, usize) {
        let (offset, rows) = self.entry(index);
        (Link::Offset(offset), rows)
    }
    fn first_row(&self, index: usize) -> u64 {
        FilterView::first_row(self, index)
    }
    fn forget_current(&mut self) {
        FilterView::forget_current(self);
    }
    fn current_index(&self) -> Option<usize> {
        FilterView::current_index(self)
    }
    fn current_rows(&self) -> Option<Range<u64>> {
        FilterView::current_rows(self)
    }
    fn is_scanning(&self) -> bool {
        FilterView::is_scanning(self)
    }
    fn is_limited(&self) -> bool {
        FilterView::is_limited(self)
    }
}

impl Matches for StreamFilterView {
    fn filter(&self) -> &Filter {
        StreamFilterView::filter(self)
    }
    fn len(&self) -> usize {
        StreamFilterView::len(self)
    }
    fn kept(&self) -> usize {
        StreamFilterView::kept(self)
    }
    fn step(&mut self, forward: bool, anchor_row: u64) -> Option<(usize, bool)> {
        StreamFilterView::step(self, forward, anchor_row)
    }
    fn entry_of_row(&self, row: u64) -> Option<usize> {
        StreamFilterView::entry_of_row(self, row)
    }
    fn entry_link(&self, index: usize) -> (Link, usize) {
        let (seq, rows) = self.entry(index);
        (Link::Seq(seq), rows)
    }
    fn first_row(&self, index: usize) -> u64 {
        StreamFilterView::first_row(self, index)
    }
    fn forget_current(&mut self) {
        StreamFilterView::forget_current(self);
    }
    fn current_index(&self) -> Option<usize> {
        StreamFilterView::current_index(self)
    }
    fn current_rows(&self) -> Option<Range<u64>> {
        StreamFilterView::current_rows(self)
    }
}

impl Content {
    /// The matches of a filter tile; `None` for a main tile or the merged timeline.
    pub(super) fn matches(&self) -> Option<&dyn Matches> {
        match self {
            Content::Filter(view) => Some(view),
            Content::StreamFilter(view) => Some(view),
            Content::Source(_) | Content::Merged { .. } => None,
        }
    }

    pub(super) fn matches_mut(&mut self) -> Option<&mut dyn Matches> {
        match self {
            Content::Filter(view) => Some(view),
            Content::StreamFilter(view) => Some(view),
            Content::Source(_) | Content::Merged { .. } => None,
        }
    }
}
