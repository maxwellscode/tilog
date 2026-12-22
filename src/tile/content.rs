//! What a tile shows of its source.

use crate::filter_view::FilterView;
use crate::lines::Lines;
use crate::log::Log;
use crate::stream_filter::StreamFilterView;

use super::window::HistoryWindow;

/// What a tile shows. The set of kinds is closed (we know them all), so an `enum` fits; the
/// shared *reading* interface is the `Lines` trait.
pub(super) enum Content {
    /// The main tile: the lines of the source's log.
    Main {
        /// When set, this stretch of the file is shown instead (see `HistoryWindow`).
        window: Option<HistoryWindow>,
    },
    /// A filter over a file: the whole file, as an index of byte offsets.
    Filter(FilterView),
    /// A filter over a command's output: what matched, kept in memory.
    StreamFilter(StreamFilterView),
}

impl Content {
    /// The lines shown, given the source's log. All kinds are coerced to `&dyn Lines` here, in
    /// one place.
    pub(super) fn lines<'a>(&'a self, log: &'a Log) -> &'a dyn Lines {
        match self {
            Self::Main { window: None } => log.lines(),
            Self::Main {
                window: Some(window),
            } => &window.lines,
            Self::Filter(view) => view,
            Self::StreamFilter(view) => view,
        }
    }

    /// Where in the file the line (or the entry) of row `row` starts; `None` if the row is not
    /// held. Nothing is read. For a command, whose rows never change their number, always 0.
    pub(super) fn offset_of(&self, log: &Log, row: u64) -> Option<u64> {
        match self {
            Self::Main { window: None } => log.lines().offset_at(row),
            Self::Main {
                window: Some(window),
            } => window.lines.offset_at(row),
            Self::Filter(view) => view.offset_of_row(row),
            Self::StreamFilter(view) => (view.first_seq()..view.end_seq())
                .contains(&row)
                .then_some(0),
        }
    }
}
