//! The text in a tile's border.

use super::content::Content;
use super::{Tile, TileRef};

impl Tile {
    /// What a filter tile is doing, in a word or two for the filters box: still reading the
    /// log, stopped at its limit, or (for a command) finding matches in what comes in from now
    /// on. `None` for a main tile.
    pub fn filter_state(&self) -> Option<&'static str> {
        Some(match &self.content {
            Content::Filter(view) if view.is_scanning() => "scanning…",
            Content::Filter(view) if view.is_limited() => "first matches only",
            Content::Filter(_) => "whole log",
            Content::StreamFilter(_) => "live only",
            _ => return None,
        })
    }
}

impl TileRef<'_> {
    /// `name` labels a main tile (the source's name or path); filter tiles describe themselves.
    pub fn title(self, name: &str) -> String {
        match &self.content {
            // The app names the timeline with the tabs it is made of.
            Content::Main { .. } if self.log.is_merged() => format!(" {name} "),
            Content::Main { window } => {
                // Older lines exist on disk. Scrolling up loads them, up to a limit.
                let more = match (self.log.lines().has_older(), self.log.history_is_full()) {
                    _ if window.is_some() => " · G = back to the live end",
                    _ if self.log.has_lost_its_start() => " · older lines dropped",
                    (false, _) => "",
                    (true, false) => " · more above (scroll up)",
                    (true, true) => " · history limit (use & to filter)",
                };
                // A command's state comes first: when it is not running, that matters most.
                let state = self
                    .log
                    .state()
                    .map(|state| format!(" · {state}"))
                    .unwrap_or_default();
                format!(" {name}{state}{more} ")
            }
            Content::Filter(_) | Content::StreamFilter(_) => {
                let Some(view) = self.content.matches() else {
                    return format!(" {name} ");
                };
                let scanning = if view.is_scanning() {
                    " · scanning…"
                } else if view.is_limited() {
                    " · first matches only: narrow the filter"
                } else if matches!(self.content, Content::StreamFilter(_)) {
                    " · live only"
                } else {
                    ""
                };
                let at = view.current_index().map_or(String::new(), |i| {
                    format!("{}/", crate::number::thousands(i as u64 + 1))
                });
                format!(
                    " filter: {} · {at}{}{scanning} ",
                    view.filter().label(),
                    matches(view.len())
                )
            }
        }
    }
}

/// `1 match`, `2 matches`, `1,509,307 matches`.
fn matches(count: usize) -> String {
    crate::number::count(count as u64, "match", "matches")
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn match_counts_are_grouped_and_singular_or_plural() {
        assert_eq!(matches(1), "1 match");
        assert_eq!(matches(0), "0 matches");
        assert_eq!(matches(1_509_307), "1,509,307 matches");
    }
}
