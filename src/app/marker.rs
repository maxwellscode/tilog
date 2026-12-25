//! `:marker`: named moments, such as the phases of a rollout (`:marker deploy`). Written `#deploy`,
//! a marker stands where a time could: `:goto #deploy` jumps there, `:stats #deploy` counts from
//! it, `:write #deploy..#verify file` saves a phase. The tab bar shows the newest one next to the
//! clock, the time since it or the time it is at (a click switches), the log shows `#deploy` on
//! the line where it is, and `:markers` lists them all. They are kept in the session, so `--continue` after
//! quitting mid-rollout still counts from its start.

mod list;

use crate::app::overlay::{BoxKind, Overlay};
use std::ops::Range;

use super::App;
use crate::command::{Between, Moment};
use crate::tile::{Reach, span_text};
use crate::timestamp;
use crate::when::When;

use list::MarkerJump;
pub(super) use list::{Marker, Markers};

/// The name of a marker set without one: `:marker`, then `:stats marker`.
pub(crate) const DEFAULT_NAME: &str = "marker";

/// A log whose newest line is younger than this is being written.
const LIVE_MS: i64 = 3_600_000;

/// The markers box (`:markers`), while it is open.
#[derive(Debug, Default)]
pub(super) struct MarkersBox {
    /// The row that is highlighted: a position in `Markers::in_box_order`.
    pub highlighted: usize,
}

impl App {
    /// `:marker`, `:marker rollout`, `:marker rollout 08:16`. A name that is set already moves.
    pub(super) fn set_marker(&mut self, name: Option<String>, at: Option<When>) {
        let name = name.unwrap_or_else(|| DEFAULT_NAME.to_string());
        let marker = match at {
            Some(at) => Marker {
                name: name.clone(),
                at: self.moment_here(at),
                now: None,
            },
            None => {
                let now = timestamp::now_ms();
                Marker {
                    name: name.clone(),
                    at: When::shared(now),
                    now: Some(now),
                }
            }
        };
        let (time, here) = (self.marker_time(&marker), self.marker_here(&marker));
        // The newest is last: it is the one the tab bar shows.
        self.markers.set(marker);
        // Moved: the line it marked before is not where it is any more.
        self.unmark_jump(Some(&name));
        self.info(match here {
            Some(here) => format!("#{name} set at {time} ({here})"),
            None => format!("#{name} set at {time} (:stats #{name} counts from it)"),
        });
        // Added from the box (`a`): the new one is highlighted there.
        let row = self.markers.newest_row();
        if let Some(markers_box) = self.overlays.markers_box_mut() {
            markers_box.highlighted = row;
        }
    }

    /// The moment a time means that was typed as the log at hand writes it (`:marker x 19:30`):
    /// with its clock offset, and without a date on the day of its newest line. A log that is
    /// being written is at the present, also when its newest line is some minutes old.
    fn moment_here(&self, typed: When) -> When {
        let offset = self.here_offset_ms();
        let now = timestamp::now_ms() - offset;
        let newest = self
            .sources
            .get(self.here())
            .and_then(|source| source.main().newest_in_log())
            .map_or(now, |newest| match now - newest {
                0..LIVE_MS => now,
                _ => newest,
            });
        When::shared(typed.resolve(newest) + offset)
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
                None => self.error(self.markers.missing(&name)),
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
            highlighted: self.markers.newest_row(),
        }));
    }

    /// `:goto rollout`: the focused tile jumps to where the marker is.
    pub(super) fn goto_marker(&mut self, name: &str) {
        let Some(at) = self.markers.named(name).map(|marker| marker.at) else {
            self.error(self.markers.missing(name));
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
                let rows = source.tile(tile)?.jump_mark()?;
                Some((source.id(), tile, rows))
            })
            .collect();
        self.markers.jumped(MarkerJump {
            name: name.to_string(),
            marks,
        });
    }

    /// `#`: jumps to the newest marker, pressed again to the one before it, and after the oldest
    /// to the newest again. Markers without a line in the log (last week's log has none for
    /// today's) are left out. Back at the live end it starts at the newest again.
    pub(super) fn step_marker(&mut self) {
        if self.markers.is_empty() {
            self.error("no markers yet: set one with :marker deploy");
            return;
        }
        let following = self.target().is_none_or(|tile| tile.is_following());
        let order = self.markers.in_box_order().into_iter();
        let there: Vec<&Marker> = order
            .map(|index| &self.markers[index])
            .filter(|marker| self.can_go_to(marker))
            .collect();
        if there.is_empty() {
            self.error(match self.reach() {
                Reach::Filter => "no marker has a line in this filter: Tab to the log, then #",
                _ => "no marker has a line here: :markers shows their times",
            });
            return;
        }
        let last = self.markers.last_jump().filter(|_| !following);
        let last = there
            .iter()
            .position(|marker| Some(marker.name.as_str()) == last);
        let next = last.map_or(0, |last| (last + 1) % there.len());
        let name = there[next].name.clone();
        let time = match self.marker_here(there[next]) {
            Some(here) => format!("{}, {here}", self.marker_time(there[next])),
            None => self.marker_time(there[next]),
        };
        let place = match there.len() {
            1 => "the only one here".to_string(),
            all => format!("{} of {all}, # for the next", next + 1),
        };
        self.goto_marker(&name);
        if self.notice.as_ref().is_none_or(|notice| !notice.is_error) {
            self.info(format!("#{name} {time} ({place})"));
        }
    }

    /// Does the marker have a line in the focused tile, or on the overview in any source?
    fn can_go_to(&self, marker: &Marker) -> bool {
        if self.tab > 0 {
            let at = marker.at.in_clock_of(self.here_offset_ms());
            return self.target().is_some_and(|tile| tile.has_moment(at));
        }
        let mut sources = self.sources.iter().filter(|source| !source.is_merged());
        sources.any(|source| {
            let at = marker.at.in_clock_of(source.clock_offset_ms());
            source.main().has_moment(at)
        })
    }

    /// Takes away the line that jumping to the marker `name` marked (any marker: `None`), if
    /// it is still marked: a marker that is gone leaves nothing behind.
    fn unmark_jump(&mut self, name: Option<&str>) {
        let Some(jump) = self.markers.take_jump(name) else {
            return;
        };
        for (source, tile, rows) in &jump.marks {
            if let Some(mut tile) = self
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

    /// The moments of `#deploy..#verify` or `08:10..08:40`, in the order written, or an error
    /// said if a marker is not there or the range ends before it starts. Times without a date
    /// are on the log's day, so only the counting can tell; a range over midnight is fine.
    pub(super) fn between_times(&mut self, between: &Between) -> Option<(When, Option<When>)> {
        let from = self.moment_time(&between.from)?;
        let to = match &between.to {
            Some(to) => Some(self.moment_time(to)?),
            None => None,
        };
        // A marker and a typed time are compared in one clock, the log's.
        let offset = self.here_offset_ms();
        let in_log = |when: When| when.in_clock_of(offset).moment();
        if let (Some(to), Some(to_written)) = (to, &between.to)
            && let (Some(start), Some(end)) = (in_log(from), in_log(to))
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
            Moment::Marker(name) => match self.markers.named(name) {
                // A log with a clock of its own: the zone says that this is not a time of it.
                Some(marker) if self.marker_here(marker).is_some() => {
                    format!("#{name} {}", self.marker_time(marker))
                }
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
            Moment::Marker(name) => match self.markers.named(name) {
                Some(marker) => Some(marker.at),
                None => {
                    self.error(self.markers.missing(name));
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
        self.markers
            .named(name)
            .map(|marker| self.marker_time(marker))
            .unwrap_or_default()
    }

    /// When a marker is: `14:05:12 UTC`, in the clock of the tab bar, and with its date if it
    /// is not of today, `2026-10-03 14:05:12 UTC`.
    pub(super) fn marker_time(&self, marker: &Marker) -> String {
        match marker.at.moment() {
            Some(moment) => self.clock.show_day(moment, timestamp::now_ms()),
            None => marker.at.clock_text(),
        }
    }

    /// The same moment as the log at hand writes it, `15:05:12 in this log`, if its clock is
    /// another (`:offset`): the time to look for in its lines.
    pub(super) fn marker_here(&self, marker: &Marker) -> Option<String> {
        let offset = self.here_offset_ms();
        let moment = marker.at.moment().filter(|_| offset != 0)?;
        Some(format!(
            "{} in this log",
            timestamp::utc_clock(moment - offset)
        ))
    }

    /// The time of day alone, `14:05:12`, where there is little room and the tab bar's clock
    /// says the zone.
    pub(super) fn marker_clock(&self, marker: &Marker) -> String {
        let Some(moment) = marker.at.moment() else {
            return marker.at.clock_text();
        };
        let time = self.clock.show(moment);
        time.split(' ').next().unwrap_or_default().to_string()
    }

    /// What the tab bar shows for the newest marker at `now_ms`: `rollout +4m 12s`, or after a
    /// click on it `rollout 14:05:12`; always the time for one set at a time of the log.
    pub(super) fn marker_label(&self, now_ms: i64) -> Option<String> {
        let marker = self.markers.last()?;
        let name = &marker.name;
        Some(match marker.now {
            Some(_) if self.markers.absolute => format!("#{name} {}", self.marker_clock(marker)),
            Some(_) => format!("#{name} +{}", Self::marker_age(marker, now_ms)),
            None => format!("#{name} {}", self.marker_clock(marker)),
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
