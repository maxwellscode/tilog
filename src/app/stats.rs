//! `:stats` and Ctrl+G: how much log the selected tile's lines make, said on the status line.

use super::ui::text::count;
use super::{App, NO_SOURCE};
use crate::source::Source;
use crate::tile::{Stats, Tile, bytes_text, span_text};

const MINUTE_MS: f64 = 60_000.0;
const DAY_MS: f64 = 86_400_000.0;

impl App {
    /// Counts the selected tile's lines and bytes, all of them or those of the `last_ms` before
    /// its newest time, and says how much that is per minute and per day.
    pub(super) fn stats(&mut self, last_ms: Option<i64>) {
        let Some(tile) = self.tile_ref(self.target_index()) else {
            self.error(NO_SOURCE);
            return;
        };
        let label = match tile.filter() {
            Some(filter) => filter.label(),
            None => {
                let index = self.tab.checked_sub(1).unwrap_or(self.selected);
                self.sources.get(index).map_or("", Source::name).to_string()
            }
        };
        let stats = Tile::stats(tile, last_ms);
        self.info(message(&label, &stats));
    }
}

/// `err: 1,234 lines · 180 KiB in 10m · 18 KiB/min · ≈ 26 MiB/day`.
fn message(label: &str, stats: &Stats) -> String {
    let lines = count(stats.lines, "line", "lines");
    let size = bytes_text(stats.bytes as f64);
    let partial = if stats.partial {
        " (the loaded part)"
    } else {
        ""
    };
    match stats.bytes_per_ms() {
        Some(rate) => format!(
            "{label}: {lines} · {size} in {} · {}/min · ≈ {}/day{partial}",
            span_text(stats.span_ms),
            bytes_text(rate * MINUTE_MS),
            bytes_text(rate * DAY_MS),
        ),
        None => format!("{label}: {lines} · {size}{partial} (no rate: the lines need times)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_the_size_per_minute_and_per_day() {
        let stats = Stats {
            lines: 1234,
            bytes: 10 * 1024 * 180,
            span_ms: 600_000,
            partial: false,
        };
        assert_eq!(
            message("err", &stats),
            "err: 1,234 lines · 1.8 MiB in 10m · 180 KiB/min · ≈ 253 MiB/day"
        );
    }

    #[test]
    fn without_times_says_why_there_is_no_rate() {
        let stats = Stats {
            lines: 1,
            bytes: 40,
            span_ms: 0,
            partial: true,
        };
        assert_eq!(
            message("api.log", &stats),
            "api.log: 1 line · 40 B (the loaded part) (no rate: the lines need times)"
        );
    }
}
