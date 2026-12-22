//! `:errors` over a tile: its error entries by kind (see `kinds`), read from the newest line
//! back, as `:stats` counts, in the same windows.

use crate::kinds::{ErrorSummary, Tally, is_detail};
use crate::lines::Lines;
use crate::severity::{self, Level};
use crate::timestamp;

use super::Tile;
use super::stats::{CHUNK, Window, window_bounds};

impl Tile {
    /// The error entries of the tile in `window`, by kind.
    pub fn errors(&self, window: Window) -> ErrorSummary {
        let now = timestamp::now_ms();
        let (mut summary, covered) = summarize(self.content.lines(), window, |line| {
            timestamp::parse(line, now)
        });
        let limited = self.content.matches().is_some_and(|view| view.is_limited());
        summary.scanning = self
            .content
            .matches()
            .is_some_and(|view| view.is_scanning());
        summary.partial = limited || (!self.holds_whole_log() && !covered);
        summary
    }
}

/// Reads from the newest line back. Returns the summary and whether a line older than the
/// window was seen (so the window is covered entirely).
fn summarize(
    lines: &dyn Lines,
    window: Window,
    time_of: impl Fn(&str) -> Option<i64>,
) -> (ErrorSummary, bool) {
    let (first, mut end) = (lines.first_seq(), lines.end_seq());
    let mut tally = Tally::default();
    let mut newest = None::<i64>;
    // The first line below the entry's own that is not a stack frame. Lines are read upwards,
    // so the last one seen before the entry's line is the first below it.
    let mut detail: Option<String> = None;
    while end > first {
        let from = end.saturating_sub(CHUNK as u64).max(first);
        let rows = lines.range(from, (end - from) as usize);
        if rows.is_empty() {
            break;
        }
        for row in rows.iter().rev() {
            let Some(time) = time_of(row) else {
                if is_detail(row) {
                    detail = Some(row.clone());
                }
                continue;
            };
            let detail = detail.take();
            let newest = *newest.get_or_insert(time);
            let (start, stop) = window_bounds(window, newest);
            if start.is_some_and(|start| time < start) {
                return (tally.finish(), true);
            }
            if stop.is_some_and(|stop| time >= stop) {
                continue;
            }
            if severity::level(row) == Some(Level::Error) {
                tally.add(row, detail.as_deref(), time, true);
            }
        }
        end = from;
    }
    (tally.finish(), false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::RingBuffer;

    fn summary_of(text: &[&str], window: Window) -> ErrorSummary {
        let mut buffer = RingBuffer::new(1 << 20);
        for (at, line) in text.iter().enumerate() {
            buffer.push(at as u64 * 100, (*line).to_string());
        }
        summarize(&buffer, window, |line| timestamp::parse(line, 0)).0
    }

    #[test]
    fn entries_of_one_kind_are_counted_together() {
        let summary = summary_of(
            &[
                "2026-10-03 08:16:51 ERROR PaymentService: Payment failed for order 10501",
                "    java.net.SocketTimeoutException: Read timed out",
                "        at com.example.GatewayClient.post(GatewayClient.java:42)",
                "2026-10-03 08:16:52 INFO OrderController: Order created id=10502",
                "2026-10-03 08:17:02 ERROR PaymentService: Payment failed for order 10503",
                "    java.net.SocketTimeoutException: Read timed out",
                "2026-10-03 08:18:00 ERROR PaymentService: Payment failed for order 10504",
                "    java.net.ConnectException: Connection refused",
                "2026-10-03 08:19:00 WARN PaymentService: slow gateway 2300ms",
            ],
            Window::All,
        );
        let kinds: Vec<(&str, u64)> = summary
            .kinds
            .iter()
            .map(|kind| (kind.message.as_str(), kind.count))
            .collect();
        assert_eq!(
            kinds,
            [
                (
                    "PaymentService: Payment failed for order # · java.net.SocketTimeoutException: Read timed out",
                    2
                ),
                (
                    "PaymentService: Payment failed for order # · java.net.ConnectException: Connection refused",
                    1
                ),
            ],
            "a timeout and a refusal are two kinds; the warning is none"
        );
        let first = &summary.kinds[0];
        assert_eq!(
            (first.first.clock.as_str(), first.last.clock.as_str()),
            ("08:16:51", "08:17:02")
        );
        assert_eq!(first.first.date, "2026-10-03");
        assert_eq!(summary.entries(), 3);
    }

    #[test]
    fn the_window_is_the_one_of_stats() {
        let lines = [
            "2026-10-03 08:00:00 ERROR db: timeout after 30s",
            "2026-10-03 08:30:00 ERROR db: timeout after 30s",
            "2026-10-03 08:50:00 ERROR db: timeout after 31s",
        ];
        assert_eq!(summary_of(&lines, Window::All).entries(), 3);
        let last = summary_of(&lines, Window::Last(30 * 60_000));
        assert_eq!(last.kinds.len(), 1, "31s and 30s are one kind");
        assert_eq!(last.entries(), 2);
    }
}
