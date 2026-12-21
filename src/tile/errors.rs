//! `:errors`: the error entries of a tile, counted by kind, for the weekly look at what went
//! wrong. Two entries are of one kind when their message is the same once the parts that
//! change from one to the next are set aside: the timestamp, and every word with a digit in it
//! (ids, counts, durations, addresses), which becomes `#`.
//!
//! ```text
//! 08:16:51 ERROR PaymentService: Payment failed for order 10501     Payment failed for order #
//! 08:17:02 ERROR PaymentService: Payment failed for order 10502     · SocketTimeoutException: ...
//!     java.net.SocketTimeoutException: Read timed out
//! ```
//!
//! An entry is a line with a time and the lines without one below it, as for `:stats`. The
//! first of those that is not a stack frame (the exception, usually) is part of the kind, so
//! "failed" because of a timeout and "failed" because of a refusal are told apart.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::lines::Lines;
use crate::severity::{self, Level};
use crate::timestamp;

use super::stats::{CHUNK, Window, window_bounds};
use super::{Content, Tile};

/// The most kinds kept. A log whose errors all differ (each with its own text) would otherwise
/// grow the list with the log; the rest are counted together.
const MAX_KINDS: usize = 1000;

/// A message is cut after this many characters: enough to tell kinds apart and to read.
const MESSAGE_CHARS: usize = 200;

/// Words with a digit in them: ids (`r-5eb8`, `10501`), times, sizes, addresses, versions.
static VARYING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_]*[0-9][A-Za-z0-9_]*").expect("a valid pattern"));

/// What is cut from the start of a message: separators left after the time and the level.
const LEADING: &[char] = &[' ', '\t', ':', '-', '|', ']', ',', '>'];

/// One kind of error, and when it happened first and last.
#[derive(Debug, Clone, PartialEq)]
pub struct ErrorKind {
    /// The message with the varying words as `#`: `Payment failed for order #`, then, if the
    /// entry has one, ` · ` and its exception.
    pub message: String,
    /// The message of the last one as written (ids and spacing as they are), which a filter
    /// for the kind can look for: the kind's own text has them changed.
    pub example: String,
    pub count: u64,
    /// The first and the last time, in milliseconds, and as written in the log.
    pub first_ms: i64,
    pub last_ms: i64,
    pub first: Stamp,
    pub last: Stamp,
}

/// A time as the log wrote it: the day (`2026-10-03`) and the time of day (`08:16:51`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stamp {
    pub date: String,
    pub clock: String,
}

/// What `:errors` found.
#[derive(Debug, Default, PartialEq)]
pub struct ErrorSummary {
    /// The kinds, the most frequent first; of two as frequent, the one seen last first.
    pub kinds: Vec<ErrorKind>,
    /// Error entries of kinds beyond `MAX_KINDS`.
    pub others: u64,
    /// As for `:stats`: only part of what was asked for is loaded, or a filter is still
    /// finding its matches.
    pub partial: bool,
    pub scanning: bool,
}

impl ErrorSummary {
    /// Every error entry counted.
    pub fn entries(&self) -> u64 {
        self.kinds.iter().map(|kind| kind.count).sum::<u64>() + self.others
    }

    /// Adds the kinds of `other` (another source's), so the overview has one list.
    pub fn absorb(&mut self, other: Self) {
        let mut index: HashMap<String, usize> = self
            .kinds
            .iter()
            .enumerate()
            .map(|(at, kind)| (kind.message.clone(), at))
            .collect();
        for kind in other.kinds {
            match index.get(&kind.message) {
                Some(&at) => {
                    let mine = &mut self.kinds[at];
                    mine.count += kind.count;
                    if kind.first_ms < mine.first_ms {
                        (mine.first_ms, mine.first) = (kind.first_ms, kind.first);
                    }
                    if kind.last_ms > mine.last_ms {
                        (mine.last_ms, mine.last) = (kind.last_ms, kind.last);
                    }
                }
                None if self.kinds.len() < MAX_KINDS => {
                    index.insert(kind.message.clone(), self.kinds.len());
                    self.kinds.push(kind);
                }
                None => self.others += kind.count,
            }
        }
        self.others += other.others;
        self.partial |= other.partial;
        self.scanning |= other.scanning;
        sort(&mut self.kinds);
    }
}

impl Tile {
    /// The error entries of the tile in `window`, by kind.
    pub fn errors(&self, window: Window) -> ErrorSummary {
        let now = timestamp::now_ms();
        let (mut summary, covered) = summarize(self.content.lines(), window, |line| {
            timestamp::parse(line, now)
        });
        let limited = matches!(&self.content, Content::Filter(view) if view.is_limited());
        summary.scanning = matches!(&self.content, Content::Filter(view) if view.is_scanning());
        summary.partial = limited || (!self.holds_whole_log() && !covered);
        summary
    }
}

/// Reads from the newest line back, as `:stats` counts. Returns the summary and whether a line
/// older than the window was seen (so the window is covered entirely).
fn summarize(
    lines: &dyn Lines,
    window: Window,
    time_of: impl Fn(&str) -> Option<i64>,
) -> (ErrorSummary, bool) {
    let (first, mut end) = (lines.first_seq(), lines.end_seq());
    let mut summary = ErrorSummary::default();
    let mut index: HashMap<String, usize> = HashMap::new();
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
                sort(&mut summary.kinds);
                return (summary, true);
            }
            if stop.is_some_and(|stop| time >= stop) {
                continue;
            }
            if severity::level(row) != Some(Level::Error) {
                continue;
            }
            let message = kind_of(row, detail.as_deref());
            let stamp = stamp_of(row);
            match index.get(&message) {
                // Read newest first: every later one is older.
                Some(&at) => {
                    let kind = &mut summary.kinds[at];
                    kind.count += 1;
                    (kind.first_ms, kind.first) = (time, stamp);
                }
                None if summary.kinds.len() < MAX_KINDS => {
                    index.insert(message.clone(), summary.kinds.len());
                    summary.kinds.push(ErrorKind {
                        message,
                        example: message_of(row).to_string(),
                        count: 1,
                        first_ms: time,
                        last_ms: time,
                        first: stamp.clone(),
                        last: stamp,
                    });
                }
                None => summary.others += 1,
            }
        }
        end = from;
    }
    sort(&mut summary.kinds);
    (summary, false)
}

/// The most frequent first. The sort is stable and the kinds were found newest first, so of
/// two as frequent, the one seen last stays first.
fn sort(kinds: &mut [ErrorKind]) {
    kinds.sort_by(|a, b| b.count.cmp(&a.count).then(b.last_ms.cmp(&a.last_ms)));
}

/// A line below an entry's first that says more about it: not a stack frame (`at ...`), not
/// `... 53 common frames omitted`, not blank.
fn is_detail(line: &str) -> bool {
    let text = line.trim();
    !text.is_empty() && !text.starts_with("at ") && !text.starts_with("...")
}

/// The kind of an entry, from its first line and the line that says more about it.
pub fn kind_of(line: &str, detail: Option<&str>) -> String {
    let mut message = normalize(message_of(line));
    if let Some(detail) = detail {
        let detail = normalize(detail);
        if !detail.is_empty() {
            message.push_str(" · ");
            message.push_str(&detail);
        }
    }
    match message.char_indices().nth(MESSAGE_CHARS) {
        Some((cut, _)) => {
            message.truncate(cut);
            message.push('…');
            message
        }
        None => message,
    }
}

/// The part of a line that is the message: after its timestamp and its level, if they are
/// there. When nothing much is left after the level (an HTTP status in an access log), the
/// whole line after the time is the message.
fn message_of(line: &str) -> &str {
    let after_time = match timestamp::locate(line) {
        Some(stamp) => &line[stamp.range.end..],
        None => line,
    };
    let after_level = severity::error_mark_end(after_time).map(|end| &after_time[end..]);
    let letters = |text: &str| text.chars().filter(|c| c.is_alphabetic()).count();
    let message = match after_level {
        Some(rest) if letters(rest) >= 3 => rest,
        _ => after_time,
    };
    skip_prefix(message)
}

/// What comes before the message in many Java formats and is no part of it: a process id
/// (`1234`), Spring's `---`, a thread in brackets (`[nio-8080-exec-7]`), and separators.
fn skip_prefix(mut text: &str) -> &str {
    loop {
        text = text.trim_start_matches(LEADING);
        let word = text.split_whitespace().next().unwrap_or_default();
        if text.starts_with('[') {
            match text.find(']') {
                Some(end) => text = &text[end + 1..],
                None => return text,
            }
        } else if !word.is_empty() && (word == "---" || word.chars().all(|c| c.is_ascii_digit())) {
            text = &text[word.len()..];
        } else {
            return text;
        }
    }
}

/// Every word with a digit as `#`, and runs of spaces as one.
fn normalize(text: &str) -> String {
    let replaced = VARYING.replace_all(text.trim(), "#");
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The time of a line as written, for the box to show.
fn stamp_of(line: &str) -> Stamp {
    timestamp::locate(line).map_or_else(Stamp::default, |stamp| Stamp {
        date: stamp.date,
        clock: stamp.clock,
    })
}

/// The longest stretch of plain text in a kind's message as written: what a filter for the
/// kind looks for. It stops at a word with a digit and at a run of spaces (padding that one
/// line has and the next may not). `None` when there is too little (a message of mostly ids).
pub fn filter_text(example: &str) -> Option<String> {
    let plain = VARYING.replace_all(example, "\0");
    plain
        .split(['\0', '\t'])
        .flat_map(|part| part.split("  "))
        .map(|part| part.trim_matches(|c: char| c.is_whitespace() || LEADING.contains(&c)))
        // A phrase says more about a kind than one long word (a logger's name, which its
        // warnings have too).
        .max_by_key(|part| (part.contains(' '), part.chars().count()))
        .filter(|part| part.chars().filter(|c| c.is_alphabetic()).count() >= 4)
        .map(str::to_string)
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

    #[test]
    fn the_message_is_found_in_the_common_formats() {
        let kind = |line: &str| kind_of(line, None);
        assert_eq!(
            kind(
                "2026-10-03 08:16:51.209 ERROR 1234 --- [nio-8080-exec-7] c.e.PaymentService : Payment failed"
            ),
            "c.e.PaymentService : Payment failed",
            "the process id and the thread are no part of the message"
        );
        assert_eq!(
            kind("ts=2026-10-03T08:16:51Z level=error msg=\"upstream failed\" reqId=r-5eb8"),
            "msg=\"upstream failed\" reqId=r-#"
        );
        assert_eq!(
            kind(
                r#"10.0.0.1 - - [03/Oct/2026:08:14:00 +0000] "GET /api/orders/42 HTTP/1.1" 503 12"#
            ),
            r#""GET /api/orders/# HTTP/#.#" # #"#,
            "an access log: the request is the message"
        );
    }

    #[test]
    fn a_thread_first_is_left_out_too() {
        assert_eq!(
            kind_of(
                "08:16:51.209 [pool-3-thread-7] ERROR c.e.Job - Export failed",
                None
            ),
            "c.e.Job - Export failed"
        );
    }

    #[test]
    fn a_filter_looks_for_the_longest_plain_part() {
        assert_eq!(
            filter_text("c.e.shop.service.PaymentService     : Payment failed for order id=11435")
                .as_deref(),
            Some("Payment failed for order id="),
            "a phrase rather than the logger's name, and not into the id"
        );
        assert_eq!(
            filter_text("c.e.Job : Export failed").as_deref(),
            Some("c.e.Job : Export failed"),
            "without padding, all of it"
        );
        assert_eq!(filter_text("4711 0x1f 2026"), None);
    }
}
