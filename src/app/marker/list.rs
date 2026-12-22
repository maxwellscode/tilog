//! The markers that are set, whatever asks for them: the commands, the box, the tab bar, the
//! log's lines and the session.

use std::cmp::Reverse;
use std::ops::{Deref, Range};

use crate::session::SavedMarker;
use crate::timestamp;
use crate::when::When;

/// The lines the last jump to a marker marked (one per source, on the overview), so that
/// removing the marker takes them away again.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct MarkerJump {
    pub name: String,
    /// The source (by id), the tile in it, and the rows marked there.
    pub marks: Vec<(u64, usize, Range<u64>)>,
}

/// One marker.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct Marker {
    pub name: String,
    /// One moment, in UTC, for every log: also for a marker set at a time of one of them, whose
    /// clock may be another. (Only one from an older session can be a time without a date.)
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
        let mut at = When::parse(&saved.at)?;
        // A live marker has a date, so it is a moment of its own (whatever `resolve` is given).
        let now = saved.live.then(|| at.resolve(0));
        if let Some(moment) = at.moment() {
            at = When::shared(moment);
        }
        Some(Self {
            name: saved.name.clone(),
            at,
            now,
        })
    }
}

/// Every marker, in the order they were set: the newest last. Reads like a slice of them.
#[derive(Default)]
pub(in crate::app) struct Markers {
    list: Vec<Marker>,
    /// The line the last jump to a marker marked.
    jump: Option<MarkerJump>,
    /// Whether the tab bar shows the newest marker's time instead of the time since it (a
    /// click on it switches).
    pub absolute: bool,
}

impl Deref for Markers {
    type Target = [Marker];
    fn deref(&self) -> &[Marker] {
        &self.list
    }
}

impl Markers {
    /// As stored in a session.
    pub fn saved(&self) -> Vec<SavedMarker> {
        self.iter().map(Marker::saved).collect()
    }

    /// Back from a session, in place of the ones that are set.
    pub fn restore(&mut self, saved: &[SavedMarker]) {
        self.list = saved.iter().filter_map(Marker::from_saved).collect();
    }

    /// Sets `marker`; one of that name that is set already moves.
    pub fn set(&mut self, marker: Marker) {
        self.list.retain(|m| m.name != marker.name);
        self.list.push(marker);
    }

    pub fn remove(&mut self, index: usize) -> Marker {
        self.list.remove(index)
    }

    /// Removes all of them.
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The marker called `name`.
    pub fn named(&self, name: &str) -> Option<&Marker> {
        self.iter().find(|m| m.name == name)
    }

    /// What to say when `name` is not a marker: which ones there are, or how to set one.
    pub fn missing(&self, name: &str) -> String {
        if self.is_empty() {
            return format!("no marker #{name}: set one with :marker {name}");
        }
        let names: Vec<String> = self.iter().map(|m| format!("#{}", m.name)).collect();
        format!("no marker #{name}: there is {}", names.join(", "))
    }

    /// The markers as the box lists them, by position: the latest moment first, as `git log`
    /// lists commits. Markers at the same moment keep the order they were set in.
    pub fn in_box_order(&self) -> Vec<usize> {
        let now = timestamp::now_ms();
        let mut order: Vec<usize> = (0..self.len()).collect();
        order.sort_by_key(|&index| Reverse(self[index].at.resolve(now)));
        order
    }

    /// The row of the box that shows the marker at `index`.
    pub fn row_of(&self, index: usize) -> usize {
        let order = self.in_box_order();
        order.iter().position(|&i| i == index).unwrap_or(0)
    }

    /// The row of the box that shows the marker set last.
    pub fn newest_row(&self) -> usize {
        self.row_of(self.len().saturating_sub(1))
    }

    /// The marker (by position) on row `row` of the box.
    pub fn at_row(&self, row: usize) -> Option<usize> {
        self.in_box_order().get(row).copied()
    }

    /// A jump to a marker marked these lines.
    pub fn jumped(&mut self, jump: MarkerJump) {
        self.jump = Some(jump);
    }

    /// The marker the last jump went to.
    pub fn last_jump(&self) -> Option<&str> {
        self.jump.as_ref().map(|jump| jump.name.as_str())
    }

    /// The lines the last jump marked, if it was to the marker `name` (any marker: `None`).
    /// They are forgotten here.
    pub fn take_jump(&mut self, name: Option<&str>) -> Option<MarkerJump> {
        self.jump
            .take_if(|jump| name.is_none_or(|name| name == jump.name))
    }
}
