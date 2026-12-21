//! Kinds of errors, for `:errors` and `--report`. Two error entries are of one kind when their
//! message is the same once the parts that change from one to the next are set aside: the
//! timestamp, and every word with a digit in it (ids, counts, durations, addresses), which
//! becomes `#`.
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

use crate::severity;
use crate::timestamp;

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
    /// Which sources it was found in (their ids), when the kinds of several are put together
    /// (`E` on the overview): a filter for the kind opens only there. Empty for one source.
    pub sources: Vec<u64>,
}

/// A time as the log wrote it: the day (`2026-10-03`) and the time of day (`08:16:51`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stamp {
    pub date: String,
    pub clock: String,
}

/// The kinds found.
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
        let mut tally = Tally::from(std::mem::take(self));
        for kind in other.kinds {
            tally.merge(kind);
        }
        *self = tally.finish();
        self.others += other.others;
        self.partial |= other.partial;
        self.scanning |= other.scanning;
    }
}

/// Kinds being counted, one error entry at a time, in either direction.
#[derive(Default)]
pub struct Tally {
    summary: ErrorSummary,
    index: HashMap<String, usize>,
}

impl From<ErrorSummary> for Tally {
    fn from(summary: ErrorSummary) -> Self {
        let index = summary
            .kinds
            .iter()
            .enumerate()
            .map(|(at, kind)| (kind.message.clone(), at))
            .collect();
        Self { summary, index }
    }
}

impl Tally {
    /// An error entry: its first line, the line under it that says more, and its time. With
    /// `newest_first`, the entries come from the end of the log back (as the box reads).
    pub fn add(&mut self, line: &str, detail: Option<&str>, time: i64, newest_first: bool) {
        let message = kind_of(line, detail);
        let stamp = stamp_of(line);
        match self.index.get(&message) {
            Some(&at) => {
                let kind = &mut self.summary.kinds[at];
                kind.count += 1;
                if newest_first {
                    (kind.first_ms, kind.first) = (time, stamp);
                } else {
                    (kind.last_ms, kind.last) = (time, stamp);
                    kind.example = message_of(line).to_string();
                }
            }
            None => self.push(ErrorKind {
                message,
                example: message_of(line).to_string(),
                count: 1,
                first_ms: time,
                last_ms: time,
                first: stamp.clone(),
                last: stamp,
                sources: Vec::new(),
            }),
        }
    }

    /// A kind counted elsewhere (another source's), added to this one's.
    fn merge(&mut self, kind: ErrorKind) {
        match self.index.get(&kind.message) {
            Some(&at) => {
                let mine = &mut self.summary.kinds[at];
                mine.count += kind.count;
                if kind.first_ms < mine.first_ms {
                    (mine.first_ms, mine.first) = (kind.first_ms, kind.first);
                }
                if kind.last_ms > mine.last_ms {
                    (mine.last_ms, mine.last) = (kind.last_ms, kind.last);
                }
                for source in kind.sources {
                    if !mine.sources.contains(&source) {
                        mine.sources.push(source);
                    }
                }
            }
            None => self.push(kind),
        }
    }

    fn push(&mut self, kind: ErrorKind) {
        if self.summary.kinds.len() < MAX_KINDS {
            self.index
                .insert(kind.message.clone(), self.summary.kinds.len());
            self.summary.kinds.push(kind);
        } else {
            self.summary.others += kind.count;
        }
    }

    /// The kinds, the most frequent first; of two as frequent, the one seen last first.
    pub fn finish(mut self) -> ErrorSummary {
        self.summary
            .kinds
            .sort_by(|a, b| b.count.cmp(&a.count).then(b.last_ms.cmp(&a.last_ms)));
        self.summary
    }
}

/// A line below an entry's first that says more about it: not a stack frame (`at ...`), not
/// `... 53 common frames omitted`, not blank.
pub fn is_detail(line: &str) -> bool {
    let text = line.trim();
    !text.is_empty() && !text.starts_with("at ") && !text.starts_with("...")
}

/// The kind of an entry, from its first line and the line that says more about it.
pub fn kind_of(line: &str, detail: Option<&str>) -> String {
    let mut message = normalize(message_of(line));
    // A JSON line says more in fields of its own: the error's message, or the request.
    let detail = match json_detail(line) {
        Some(more) => Some(more),
        None => detail.map(str::to_string),
    };
    if let Some(detail) = detail.as_deref() {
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
/// there. In an access log the request and its status are the message, not the user agent
/// after them; and when nothing much is left after the level, the whole line after the time is.
pub fn message_of(line: &str) -> &str {
    if let Some(message) = json_message(line) {
        return message;
    }
    let after_time = match timestamp::locate(line) {
        Some(stamp) => &line[stamp.range.end..],
        None => line,
    };
    let letters = |text: &str| text.chars().filter(|c| c.is_alphabetic()).count();
    let message = match severity::error_mark(after_time) {
        // `"POST /api/cart HTTP/1.1" 500 `: up to the status.
        Some(mark) if after_time[mark.clone()].starts_with('"') => &after_time[..mark.end],
        Some(mark) if letters(&after_time[mark.end..]) >= 3 => &after_time[mark.end..],
        _ => after_time,
    };
    skip_prefix(message)
}

/// The message of a JSON line (`"msg"`, or else `"message"`), if it is one.
fn json_message(line: &str) -> Option<&str> {
    if !line.trim_start().starts_with('{') {
        return None;
    }
    json_text(line, "msg").or_else(|| json_text(line, "message"))
}

/// What a JSON line says besides its message: the message of its error (`"err": {...}`), or
/// else the request and its status, `GET /api/products/42 504`.
fn json_detail(line: &str) -> Option<String> {
    let message = json_message(line)?;
    let error = ["\"err\"", "\"error\""]
        .iter()
        .find_map(|key| line.find(key))
        .and_then(|at| json_text(&line[at..], "message"))
        .filter(|error| *error != message);
    if let Some(error) = error {
        return Some(error.to_string());
    }
    let request: Vec<&str> = [
        json_text(line, "method"),
        json_text(line, "url"),
        json_number(line, "statusCode").or_else(|| json_number(line, "status")),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!request.is_empty()).then(|| request.join(" "))
}

/// The text of the first `"key": "..."` in `line`, as written (escapes and all).
fn json_text<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let value = json_value(line, key)?.strip_prefix('"')?;
    let mut escaped = false;
    for (at, c) in value.char_indices() {
        match c {
            '\\' if !escaped => escaped = true,
            '"' if !escaped => return Some(&value[..at]),
            _ => escaped = false,
        }
    }
    None
}

/// The digits of the first `"key": 504` in `line`.
fn json_number<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let value = json_value(line, key)?;
    let end = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    (end > 0).then(|| &value[..end])
}

/// What follows `"key":` in `line`, spaces left out.
fn json_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let quoted = format!("\"{key}\"");
    let at = line.find(&quoted)? + quoted.len();
    line[at..]
        .trim_start()
        .strip_prefix(':')
        .map(str::trim_start)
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
pub fn stamp_of(line: &str) -> Stamp {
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
            r#""GET /api/orders/# HTTP/#.#" #"#,
            "an access log: the request is the message"
        );
        assert_eq!(
            kind(
                r#"10.0.2.88 - - [03/Oct/2026:20:32:08 +0000] "POST /api/cart/items HTTP/1.1" 500 210 "-" "kube-probe/1.28" rt=1.887"#
            ),
            r#""POST /api/cart/items HTTP/#.#" #"#,
            "not the user agent after the status"
        );
    }

    #[test]
    fn a_json_line_is_known_by_its_message_and_its_error() {
        let upstream = r#"{"time":"2026-10-03T08:16:49.550Z","level":"error","pid":1,"hostname":"web-7","reqId":"r-1a08","err":{"type":"Error","message":"connect ETIMEDOUT 10.0.3.5:8080","stack":"Error: connect\n    at x"},"msg":"upstream request failed"}"#;
        assert_eq!(
            kind_of(upstream, None),
            "upstream request failed · connect ETIMEDOUT #.#.#.#:#"
        );
        assert_eq!(message_of(upstream), "upstream request failed");
        let request = r#"{"time":"2026-10-03T08:16:50.003Z","level":"error","pid":1,"reqId":"r-1a09","method":"GET","url":"/api/products/42","statusCode":504,"responseTime":30001,"msg":"request completed"}"#;
        assert_eq!(
            kind_of(request, None),
            "request completed · GET /api/products/# #"
        );
        let stamp = stamp_of(request);
        assert_eq!(
            (stamp.date.as_str(), stamp.clock.as_str()),
            ("2026-10-03", "08:16:50")
        );
    }

    #[test]
    fn put_together_a_kind_knows_every_source_it_was_found_in() {
        let summary = |source: u64, lines: &[&str]| {
            let mut tally = Tally::default();
            for (time, line) in lines.iter().enumerate() {
                tally.add(line, None, time as i64, false);
            }
            let mut summary = tally.finish();
            for kind in &mut summary.kinds {
                kind.sources = vec![source];
            }
            summary
        };
        let mut all = summary(1, &["ERROR db down", "ERROR disk full"]);
        all.absorb(summary(3, &["ERROR db down"]));
        let sources = |message: &str| {
            let kind = all.kinds.iter().find(|kind| kind.message == message);
            kind.map(|kind| kind.sources.clone()).unwrap_or_default()
        };
        assert_eq!(sources("db down"), [1, 3]);
        assert_eq!(sources("disk full"), [1]);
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
