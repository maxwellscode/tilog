//! The text in a tile's border.

use crate::tail::Status;

use super::content::SourceContent;
use super::window::HISTORY_MAX;
use super::{Content, Tile};

/// How much of a command's error message goes into the title. A long one (ssh explains at
/// length) would push the name of the source out of it.
pub(super) const MAX_WHY: usize = 44;

/// `text` cut to at most `max` characters, with `…` where it was cut.
pub(super) fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{head}…")
}

impl Tile {
    /// What a source's command is doing, when that is worth saying: `None` while it runs, and
    /// for a file. Shown in the tile's title and in the sources box.
    pub fn state(&self) -> Option<String> {
        let Content::Source(SourceContent { status, asking, .. }) = &self.content else {
            return None;
        };
        match status {
            _ if asking.is_some() => Some("waiting for your answer".to_string()),
            None | Some(Status::Connected) => None,
            Some(Status::Connecting) => Some("connecting…".to_string()),
            Some(Status::Retrying { in_secs, why }) => {
                Some(format!("⟳ retry in {in_secs}s ({})", shorten(why, MAX_WHY)))
            }
            Some(Status::Ended { why }) => Some(format!("ended: {}", shorten(why, MAX_WHY))),
        }
    }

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

    /// `name` labels a main tile (the source's name or path); filter tiles describe themselves.
    pub fn title(&self, name: &str) -> String {
        match &self.content {
            Content::Source(SourceContent {
                live_capacity,
                lines,
                window,
                ..
            }) => {
                // Older lines exist on disk. Scrolling up loads them, up to a limit.
                let more = match (
                    lines.has_older(),
                    lines.len() >= *live_capacity + HISTORY_MAX,
                ) {
                    _ if window.is_some() => " · G = back to the live end",
                    (false, _) => "",
                    (true, false) => " · more above (scroll up)",
                    (true, true) => " · history limit (use & to filter)",
                };
                // A command's state comes first: when it is not running, that matters most.
                let state = self
                    .state()
                    .map(|state| format!(" · {state}"))
                    .unwrap_or_default();
                format!(" {name}{state}{more} ")
            }
            // The app names the timeline with the tabs it is made of.
            Content::Merged { .. } => format!(" {name} "),
            Content::StreamFilter(view) => {
                let at = view.current_index().map_or(String::new(), |i| {
                    format!("{}/", super::thousands(i as u64 + 1))
                });
                format!(
                    " filter: {} · {at}{} · live only ",
                    view.filter().label(),
                    matches(view.len())
                )
            }
            Content::Filter(view) => {
                let scanning = if view.is_scanning() {
                    " · scanning…"
                } else if view.is_limited() {
                    " · first matches only: narrow the filter"
                } else {
                    ""
                };
                let at = view.current_index().map_or(String::new(), |i| {
                    format!("{}/", super::thousands(i as u64 + 1))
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
    let word = if count == 1 { "match" } else { "matches" };
    format!("{} {word}", super::thousands(count as u64))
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
