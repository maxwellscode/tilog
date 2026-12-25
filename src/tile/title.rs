//! The text in a tile's border.

use super::content::Content;
use super::{Tile, TileRef};

/// The start or end of a name that is always shown, however narrow the tile.
pub const NAME_MIN: usize = 8;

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
    /// The note at the end is left out if it doesn't fit in `room` columns as a whole.
    pub fn title(self, name: &str, room: usize) -> String {
        let with_note = |title: String, note: &str| {
            // A name to be put in later has at least `NAME_MIN` columns.
            let later = NAME_MIN.saturating_sub(name.chars().count());
            let width = title.chars().count() + note.chars().count() + later + 2;
            let note = if width <= room { note } else { "" };
            format!(" {title}{note} ")
        };
        match &self.content {
            // The app names the timeline with the tabs it is made of.
            Content::Main { .. } if self.log.is_merged() => format!(" {name} "),
            Content::Main { window } => {
                // Older lines exist on disk. Scrolling up loads them.
                let more = if window.is_some() {
                    " · G = back to the live end"
                } else if self.log.has_lost_its_start() {
                    " · older lines dropped"
                } else if self.log.lines().has_older() {
                    " · more above (scroll up)"
                } else {
                    ""
                };
                // A command's state comes first: when it is not running, that matters most.
                let state = self
                    .log
                    .state()
                    .map(|state| format!(" · {state}"))
                    .unwrap_or_default();
                with_note(format!("{name}{state}"), more)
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
                let count = format!(" · {at}{}", matches(view.len()));
                // The count is what one looks for, and whether it is final: a long filter is cut.
                let taken = "filter: ".len() + count.chars().count() + scanning.chars().count() + 2;
                let label = shorten(view.filter().label(), room.saturating_sub(taken));
                let title = format!("filter: {label}{count}");
                with_note(title, scanning)
            }
        }
    }
}

/// `text` cut at its end to `max` characters, but not to less than `NAME_MIN`.
fn shorten(text: String, max: usize) -> String {
    let max = max.max(NAME_MIN);
    if text.chars().count() <= max {
        return text;
    }
    let start: String = text.chars().take(max - 1).collect();
    format!("{}…", start.trim_end())
}

/// `1 match`, `2 matches`, `1,509,307 matches`.
fn matches(count: usize) -> String {
    crate::number::count(count as u64, "match", "matches")
}

#[cfg(test)]
mod tests {
    use super::{matches, shorten};

    #[test]
    fn a_long_filter_is_cut_but_never_to_nothing() {
        assert_eq!(shorten("errors + boom".into(), 13), "errors + boom");
        assert_eq!(shorten("errors + boom".into(), 10), "errors +…");
        assert_eq!(shorten("errors + boom".into(), 0), "errors…");
    }

    #[test]
    fn match_counts_are_grouped_and_singular_or_plural() {
        assert_eq!(matches(1), "1 match");
        assert_eq!(matches(0), "0 matches");
        assert_eq!(matches(1_509_307), "1,509,307 matches");
    }
}
