//! The boxes that open over the tiles (the help, the sources, filters, markers, errors and log
//! volume boxes), kept as a stack: the last one opened is on top. Keys and the mouse go to the
//! box on top, the boxes are drawn from the bottom up, and closing one shows the one under it
//! again. The filters box opened from the sources box is simply on top of it.

use super::errors::ErrorsBox;
use super::filters_box::FiltersBox;
use super::manager::SourcesBox;
use super::marker::MarkersBox;
use super::stats::StatsBox;

/// An open box, with its state.
pub(super) enum Overlay {
    Help,
    Sources(SourcesBox),
    Filters(FiltersBox),
    Markers(MarkersBox),
    Errors(ErrorsBox),
    Stats(StatsBox),
}

/// Which box, without its state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoxKind {
    Help,
    Sources,
    Filters,
    Markers,
    Errors,
    Stats,
}

impl Overlay {
    pub(super) fn kind(&self) -> BoxKind {
        match self {
            Overlay::Help => BoxKind::Help,
            Overlay::Sources(_) => BoxKind::Sources,
            Overlay::Filters(_) => BoxKind::Filters,
            Overlay::Markers(_) => BoxKind::Markers,
            Overlay::Errors(_) => BoxKind::Errors,
            Overlay::Stats(_) => BoxKind::Stats,
        }
    }
}

/// The open boxes, from the bottom to the top.
#[derive(Default)]
pub(super) struct Overlays(Vec<Overlay>);

/// `sources_box()` and `sources_box_mut()`: the state of one kind of box, if it is open.
macro_rules! accessors {
    ($($get:ident, $get_mut:ident, $variant:ident, $state:ty;)*) => {$(
        pub(super) fn $get(&self) -> Option<&$state> {
            self.0.iter().find_map(|open| match open {
                Overlay::$variant(state) => Some(state),
                _ => None,
            })
        }

        pub(super) fn $get_mut(&mut self) -> Option<&mut $state> {
            self.0.iter_mut().find_map(|open| match open {
                Overlay::$variant(state) => Some(state),
                _ => None,
            })
        }
    )*};
}

impl Overlays {
    accessors! {
        sources_box, sources_box_mut, Sources, SourcesBox;
        filters_box, filters_box_mut, Filters, FiltersBox;
        markers_box, markers_box_mut, Markers, MarkersBox;
        errors_box, errors_box_mut, Errors, ErrorsBox;
        stats_box, stats_box_mut, Stats, StatsBox;
    }

    /// Opens `overlay` on top. One of its kind that was open already is replaced.
    pub(super) fn open(&mut self, overlay: Overlay) {
        self.close(overlay.kind());
        self.0.push(overlay);
    }

    /// Closes the box of `kind`, wherever it is in the stack.
    pub(super) fn close(&mut self, kind: BoxKind) {
        self.0.retain(|open| open.kind() != kind);
    }

    /// Closes every box.
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn is_open(&self, kind: BoxKind) -> bool {
        self.0.iter().any(|open| open.kind() == kind)
    }

    /// The box on top, which gets the keys and the mouse.
    pub(super) fn top(&self) -> Option<BoxKind> {
        self.0.last().map(Overlay::kind)
    }

    /// Takes the log volume box out, to look at it.
    #[cfg(test)]
    pub(super) fn take_stats_box(&mut self) -> Option<StatsBox> {
        let at = self
            .0
            .iter()
            .position(|open| open.kind() == BoxKind::Stats)?;
        match self.0.remove(at) {
            Overlay::Stats(state) => Some(state),
            _ => None,
        }
    }

    /// The open boxes, from the bottom to the top: the order they are drawn in.
    pub(super) fn kinds(&self) -> Vec<BoxKind> {
        self.0.iter().map(Overlay::kind).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_box_opened_is_on_top_and_closing_it_shows_the_one_under_it() {
        let mut open = Overlays::default();
        open.open(Overlay::Sources(SourcesBox::default()));
        open.open(Overlay::Help);
        assert_eq!(open.top(), Some(BoxKind::Help));
        open.close(BoxKind::Help);
        assert_eq!(open.top(), Some(BoxKind::Sources));
        assert!(open.sources_box().is_some());
        assert!(open.filters_box().is_none());
    }

    #[test]
    fn opening_a_box_again_brings_it_to_the_top_once() {
        let mut open = Overlays::default();
        open.open(Overlay::Help);
        open.open(Overlay::Sources(SourcesBox::default()));
        open.open(Overlay::Help);
        assert_eq!(open.kinds(), vec![BoxKind::Sources, BoxKind::Help]);
    }
}
