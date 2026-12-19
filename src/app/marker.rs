//! `:marker`: a moment to count from, such as the start of a rollout. The tab bar shows the
//! time since it next to the clock, and `:stats marker` counts the lines from it on. It is kept
//! in the session, so `--continue` after quitting mid-rollout still counts from its start.

use super::App;
use crate::session::SavedMarker;
use crate::tile::span_text;
use crate::timestamp;
use crate::when::When;

/// The marker, while one is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Marker {
    pub at: When,
    /// Set with `:marker` alone, at the moment it was typed: the tab bar counts the time since
    /// then. A time typed for it (`:marker 08:16`) is a time of the log, which may be last week:
    /// the tab bar shows that time instead.
    pub now: Option<i64>,
}

impl Marker {
    /// As stored in a session.
    pub fn saved(self) -> SavedMarker {
        SavedMarker {
            at: self.at.text(),
            live: self.now.is_some(),
        }
    }

    /// Back from a session; `None` if the stored time can't be read.
    pub fn from_saved(saved: &SavedMarker) -> Option<Self> {
        let at = When::parse(&saved.at)?;
        // A live marker has a date, so it is a moment of its own (whatever `resolve` is given).
        let now = saved.live.then(|| at.resolve(0));
        Some(Self { at, now })
    }
}

impl App {
    /// `:marker` and `:marker 08:16`.
    pub(super) fn set_marker(&mut self, at: Option<When>) {
        let marker = match at {
            Some(at) => Marker { at, now: None },
            None => {
                let now = timestamp::now_ms();
                Marker {
                    at: When::at(now),
                    now: Some(now),
                }
            }
        };
        self.marker = Some(marker);
        self.info(format!(
            "marker set at {} (:stats marker counts from it)",
            self.marker_time(marker)
        ));
    }

    /// `:marker clear`.
    pub(super) fn clear_marker(&mut self) {
        if self.marker.take().is_some() {
            self.info("marker cleared");
        } else {
            self.error("no marker to clear: set one with :marker");
        }
    }

    /// When the marker is: `14:05:12 UTC` (in the clock of the tab bar) for one set now, the
    /// time as typed for one set at a time of the log.
    pub(super) fn marker_time(&self, marker: Marker) -> String {
        match marker.now {
            Some(now) => self.clock.show(now),
            None => marker.at.clock_text(),
        }
    }

    /// What the tab bar shows for the marker at `now_ms`: `marker +4m 12s` for one set now,
    /// `marker 08:16:00` for one set at a time of the log.
    pub(super) fn marker_label(&self, now_ms: i64) -> Option<String> {
        let marker = self.marker?;
        Some(match marker.now {
            Some(set) => {
                let seconds = (now_ms - set).max(0) / 1000;
                let since = if seconds == 0 {
                    "0s".to_string()
                } else {
                    span_text(seconds * 1000)
                };
                format!("marker +{since}")
            }
            None => format!("marker {}", marker.at.clock_text()),
        })
    }
}
