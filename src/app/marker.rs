//! `:marker`: named moments, such as the phases of a rollout (`:marker deploy`). Written `#deploy`,
//! a marker stands where a time could: `:goto #deploy` jumps there, `:stats #deploy` counts from
//! it, `:write #deploy..#verify file` saves a phase. The tab bar shows the newest one next to the
//! clock, the time since it or the time it is at (a click switches), the log shows `#deploy` on
//! the line where it is, and `:markers` lists them all. They are kept in the session, so `--continue` after
//! quitting mid-rollout still counts from its start.

use crate::app::overlay::{BoxKind, Overlay};
use std::ops::Range;

use super::App;
use crate::command::{Between, Moment};
use crate::session::SavedMarker;
use crate::tile::span_text;
use crate::timestamp;
use crate::when::When;

/// The name of a marker set without one: `:marker`, then `:stats marker`.
pub(crate) const DEFAULT_NAME: &str = "marker";

/// The markers box (`:markers`), while it is open.
#[derive(Debug, Default)]
pub(super) struct MarkersBox {
    /// The row that is highlighted: a position in `App::markers_in_box_order`.
    pub highlighted: usize,
}

/// The lines the last jump to a marker marked (one per source, on the overview), so that
/// removing the marker takes them away again.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MarkerJump {
    pub name: String,
    /// The source (by id), the tile in it, and the rows marked there.
    pub marks: Vec<(u64, usize, Range<u64>)>,
}

/// One marker.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Marker {
    pub name: String,
    pub at: When,
    /// Set without a time, at the moment it was typed: the tab bar can count the time since
    /// then. A time typed for it (`:marker rollout 08:16`) is a time of the log, which may be
    /// last week: the tab bar shows that time.
    pub now: Option<i64>,
}

impl Marker {
    /// As stored in a session.
    pub fn saved(&self) -> SavedMarker {
        SavedMarker {
            name: self.name.clone(),
            at: self.at.text(),
            live: self.now.is_some(),
        }
    }

    /// Back from a session; `None` if the stored time can't be read.
    pub fn from_saved(saved: &SavedMarker) -> Option<Self> {
        let at = When::parse(&saved.at)?;
        // A live marker has a date, so it is a moment of its own (whatever `resolve` is given).
        let now = saved.live.then(|| at.resolve(0));
        Some(Self {
            name: saved.name.clone(),
            at,
            now,
        })
    }
}

impl App {
    /// `:marker`, `:marker rollout`, `:marker rollout 08:16`. A name that is set already moves.
    pub(super) fn set_marker(&mut self, name: Option<String>, at: Option<When>) {
        let name = name.unwrap_or_else(|| DEFAULT_NAME.to_string());
        let marker = match at {
            Some(at) => Marker {
                name: name.clone(),
                at,
                now: None,
            },
            None => {
                let now = timestamp::now_ms();
                Marker {
                    name: name.clone(),
                    at: When::at(now),
                    now: Some(now),
                }
            }
        };
        let time = self.marker_time(&marker);
        // The newest is last: it is the one the tab bar shows.
        self.markers.retain(|m| m.name != name);
        self.markers.push(marker);
        // Moved: the line it marked before is not where it is any more.
        self.unmark_jump(Some(&name));
        self.info(format!(
            "#{name} set at {time} (:stats #{name} counts from it)"
        ));
        // Added from the box (`a`): the new one is highlighted there.
        let row = self.marker_row(self.markers.len() - 1);
        if let Some(markers_box) = self.overlays.markers_box_mut() {
            markers_box.highlighted = row;
        }
    }

    /// The markers as the box lists them, by position in `markers`: the latest moment first,
    /// as `git log` lists commits. Markers at the same moment keep the order they were set in.
    pub(super) fn markers_in_box_order(&self) -> Vec<usize> {
        let now = timestamp::now_ms();
        let mut order: Vec<usize> = (0..self.markers.len()).collect();
        order.sort_by_key(|&index| std::cmp::Reverse(self.markers[index].at.resolve(now)));
        order
    }

    /// The row of the box that shows the marker at `index` in `markers`.
    pub(super) fn marker_row(&self, index: usize) -> usize {
        self.markers_in_box_order()
            .iter()
            .position(|&i| i == index)
            .unwrap_or(0)
    }

    /// The marker (by position in `markers`) on row `row` of the box.
    pub(super) fn marker_at_row(&self, row: usize) -> Option<usize> {
        self.markers_in_box_order().get(row).copied()
    }

    /// `:marker clear rollout`, or every marker with `:marker clear`.
    pub(super) fn clear_marker(&mut self, name: Option<String>) {
        match name {
            None if self.markers.is_empty() => {
                self.error("no marker to clear: set one with :marker");
            }
            None => self.remove_all_markers(),
            Some(name) => match self.markers.iter().position(|m| m.name == name) {
                Some(index) => self.remove_marker(index),
                None => self.error(self.no_marker(&name)),
            },
        }
    }

    /// `:markers`. The marker set last starts out highlighted.
    pub(super) fn open_markers_box(&mut self) {
        if self.markers.is_empty() {
            self.error("no markers yet: set one with :marker deploy");
            return;
        }
        self.overlays.close(BoxKind::Help);
        self.overlays.open(Overlay::Markers(MarkersBox {
            highlighted: self.marker_row(self.markers.len() - 1),
        }));
    }

    /// `:goto rollout`: the focused tile jumps to where the marker is.
    pub(super) fn goto_marker(&mut self, name: &str) {
        let Some(at) = self.marker(name).map(|marker| marker.at) else {
            self.error(self.no_marker(name));
            return;
        };
        self.goto_moment(&at);
        // Which lines that marked, and where: the focused tile, or on the overview every
        // source's main tile.
        let tiles: Vec<(usize, usize)> = match self.tab.checked_sub(1) {
            Some(source) => vec![(source, self.target_index())],
            None => (0..self.sources.len()).map(|source| (source, 0)).collect(),
        };
        let marks = tiles
            .into_iter()
            .filter_map(|(source, tile)| {
                let source = self.sources.get(source)?;
                let rows = source.tiles().get(tile)?.jump_mark()?;
                Some((source.id(), tile, rows))
            })
            .collect();
        self.marker_jump = Some(MarkerJump {
            name: name.to_string(),
            marks,
        });
    }

    /// Takes away the line that jumping to the marker `name` marked (any marker: `None`), if
    /// it is still marked: a marker that is gone leaves nothing behind.
    fn unmark_jump(&mut self, name: Option<&str>) {
        let Some(jump) = self.marker_jump.take() else {
            return;
        };
        if name.is_some_and(|name| name != jump.name) {
            self.marker_jump = Some(jump);
            return;
        }
        for (source, tile, rows) in &jump.marks {
            if let Some(tile) = self
                .sources
                .iter_mut()
                .find(|s| s.id() == *source)
                .and_then(|s| s.tile_mut(*tile))
            {
                tile.unmark(rows);
            }
        }
    }

    /// Removes the marker at `index` in `markers`, and closes the box when none is left.
    pub(super) fn remove_marker(&mut self, index: usize) {
        if index >= self.markers.len() {
            return;
        }
        let name = self.markers.remove(index).name;
        self.unmark_jump(Some(&name));
        self.info(format!("#{name} cleared"));
        self.keep_markers_box_in_range();
    }

    /// Removes every marker, from the box (`D D`) or with `:marker clear`.
    pub(super) fn remove_all_markers(&mut self) {
        let count = self.markers.len();
        self.markers.clear();
        self.unmark_jump(None);
        self.info(if count == 1 {
            "marker cleared".to_string()
        } else {
            format!("{count} markers cleared")
        });
        self.keep_markers_box_in_range();
    }

    /// Keeps the highlight on a marker that exists; with none left there is nothing to show.
    fn keep_markers_box_in_range(&mut self) {
        let last = self.markers.len().checked_sub(1);
        match (self.overlays.markers_box_mut(), last) {
            (Some(markers_box), Some(last)) => {
                markers_box.highlighted = markers_box.highlighted.min(last);
            }
            (Some(_), None) => self.overlays.close(BoxKind::Markers),
            (None, _) => {}
        }
    }

    /// The marker called `name`.
    pub(super) fn marker(&self, name: &str) -> Option<&Marker> {
        self.markers.iter().find(|m| m.name == name)
    }

    /// What to say when `name` is not a marker: which ones there are, or how to set one.
    pub(super) fn no_marker(&self, name: &str) -> String {
        if self.markers.is_empty() {
            format!("no marker #{name}: set one with :marker {name}")
        } else {
            let names: Vec<String> = self
                .markers
                .iter()
                .map(|m| format!("#{}", m.name))
                .collect();
            format!("no marker #{name}: there is {}", names.join(", "))
        }
    }

    /// The moments of `#deploy..#verify` or `08:10..08:40`, in the order written, or an error
    /// said if a marker is not there or the range ends before it starts. Times without a date
    /// are on the log's day, so only the counting can tell; a range over midnight is fine.
    pub(super) fn between_times(&mut self, between: &Between) -> Option<(When, Option<When>)> {
        let from = self.moment_time(&between.from)?;
        let to = match &between.to {
            Some(to) => Some(self.moment_time(to)?),
            None => None,
        };
        if let (Some(to), Some(to_written)) = (to, &between.to)
            && let (Some(start), Some(end)) = (from.moment(), to.moment())
            && end < start
        {
            self.error(format!(
                "{between} ends before it starts: use {to_written}..{}",
                between.from
            ));
            return None;
        }
        Some((from, to))
    }

    /// What a `:stats` or `:errors` window covers, for the title of its box: `all lines`,
    /// `last 30m`, or the range with each marker's time.
    pub(super) fn window_text(&self, window: &crate::command::StatsWindow) -> String {
        use crate::command::StatsWindow;
        match window {
            StatsWindow::All => "all lines".to_string(),
            StatsWindow::Last(ms) => format!("last {}", crate::tile::span_text(*ms)),
            StatsWindow::Between(between) => self.range_text(between),
        }
    }

    /// A range said with each marker's time, so that it can be checked at a glance:
    /// `#deploy 08:20:00 to #verify 08:40:00`, `since 08:10:00`.
    pub(super) fn range_text(&self, between: &Between) -> String {
        let at = |moment: &Moment| match moment {
            Moment::Marker(name) => match self.marker(name) {
                Some(marker) => format!("#{name} {}", self.marker_clock(marker)),
                None => format!("#{name}"),
            },
            Moment::Time(when) => when.text(),
        };
        match &between.to {
            Some(to) => format!("{} to {}", at(&between.from), at(to)),
            None => format!("since {}", at(&between.from)),
        }
    }

    /// The time of one end of a range: the marker's, or the time as written.
    fn moment_time(&mut self, moment: &Moment) -> Option<When> {
        match moment {
            Moment::Time(when) => Some(*when),
            Moment::Marker(name) => match self.marker(name) {
                Some(marker) => Some(marker.at),
                None => {
                    self.error(self.no_marker(name));
                    None
                }
            },
        }
    }

    /// How long ago a marker set now was, `12m 4s`; nothing for one at a time of the log.
    pub(super) fn marker_age(marker: &Marker, now_ms: i64) -> String {
        match marker.now {
            Some(set) => {
                // Whole seconds of the clock, so that it matches the times shown.
                let seconds = (now_ms.div_euclid(1000) - set.div_euclid(1000)).max(0);
                if seconds == 0 {
                    "0s".to_string()
                } else {
                    span_text(seconds * 1000)
                }
            }
            None => String::new(),
        }
    }

    /// What the matches of Tab say beside a marker: its time, `14:05:12 UTC`, which tells
    /// markers apart (how long ago is in the tab bar).
    pub(super) fn marker_note(&self, name: &str) -> String {
        self.marker(name)
            .map(|marker| self.marker_time(marker))
            .unwrap_or_default()
    }

    /// When a marker is: `14:05:12 UTC` (in the clock of the tab bar) for one set now, the
    /// time as typed for one set at a time of the log.
    pub(super) fn marker_time(&self, marker: &Marker) -> String {
        match marker.now {
            Some(now) => self.clock.show(now),
            None => marker.at.clock_text(),
        }
    }

    /// `marker_time` without the clock's zone, `14:05:12`, where the tab bar's clock says it.
    pub(super) fn marker_clock(&self, marker: &Marker) -> String {
        let time = self.marker_time(marker);
        time.split(' ').next().unwrap_or_default().to_string()
    }

    /// What the tab bar shows for the newest marker at `now_ms`: `rollout +4m 12s`, or after a
    /// click on it `rollout 14:05:12`; always the time for one set at a time of the log.
    pub(super) fn marker_label(&self, now_ms: i64) -> Option<String> {
        let marker = self.markers.last()?;
        let name = &marker.name;
        Some(match marker.now {
            Some(_) if self.marker_absolute => format!("#{name} {}", self.marker_clock(marker)),
            Some(_) => format!("#{name} +{}", Self::marker_age(marker, now_ms)),
            None => format!("#{name} {}", marker.at.clock_text()),
        })
    }

    /// Where the marker is in a tab bar `width` columns wide, for clicks; `None` when none is
    /// shown. It sits right before the clock, at the right end.
    pub(in crate::app) fn marker_columns(&self, width: u16) -> Option<Range<u16>> {
        let now = timestamp::now_ms();
        let label = self.marker_label(now)?.chars().count();
        let clock = self.clock.show(now).chars().count();
        if !self.right_fits(width, label + 2 + clock) {
            return None;
        }
        let start = usize::from(width).checked_sub(label + 2 + clock)?;
        let start = u16::try_from(start).ok()?;
        Some(start..start + u16::try_from(label).ok()?)
    }
}
