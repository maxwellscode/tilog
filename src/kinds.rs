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

use std::cmp::Reverse;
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
    /// for the kind can look for: the kind's own text has them changed. What a JSON line says
    /// besides its message is on lines of its own.
    pub example: String,
    /// The line under the first one that says more, of one of them, as written. Empty if there
    /// is none.
    pub below: String,
    pub count: u64,
    /// The first and the last time, in milliseconds, and as written in the log. In a log without
    /// times, later and earlier than any other, so that the times of another source win.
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
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ErrorSummary {
    /// The kinds, the most frequent first; of two as frequent, the one seen last first.
    pub kinds: Vec<ErrorKind>,
    /// Error entries of kinds beyond `MAX_KINDS`.
    pub others: u64,
    /// As for `:stats`: only part of what was asked for is loaded, or a filter is still
    /// finding its matches.
    pub partial: bool,
    pub scanning: bool,
    /// The whole file is being read: this is the part of it that is loaded.
    pub counting: bool,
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
        self.counting |= other.counting;
    }
}

/// Kinds being counted, one error entry at a time, in either direction.
///
/// Most entries are of a kind seen before, and all that changes is its count and its moving end
/// (the last one, or with `newest_first` the first). So for each kind only the line of that
/// end is kept, in a buffer that is reused; its time as written and its example are worked out
/// once, in `finish`. And the kind of an entry is written into a reused buffer too: a big log
/// has millions of error entries.
#[derive(Default)]
pub struct Tally {
    summary: ErrorSummary,
    index: HashMap<String, usize>,
    /// For each kind, the line of its moving end, if one came after the kind was added.
    moving: Vec<String>,
    newest_first: bool,
    /// The kind of the entry being added.
    key: String,
}

impl From<ErrorSummary> for Tally {
    fn from(summary: ErrorSummary) -> Self {
        let index = summary
            .kinds
            .iter()
            .enumerate()
            .map(|(at, kind)| (kind.message.clone(), at))
            .collect();
        let moving = vec![String::new(); summary.kinds.len()];
        Self {
            summary,
            index,
            moving,
            ..Self::default()
        }
    }
}

impl Tally {
    /// An error entry: its first line, the line under it that says more, and its time
    /// (if the log has times). With `newest_first`, the entries come from the end of the log back (as the box reads).
    pub fn add(
        &mut self,
        line: &str,
        detail: Option<&str>,
        time: impl Into<Option<i64>>,
        newest_first: bool,
    ) {
        let time = time.into();
        self.newest_first = newest_first;
        let mut key = std::mem::take(&mut self.key);
        kind_into(line, detail, &mut key);
        match self.index.get(key.as_str()) {
            Some(&at) => {
                let kind = &mut self.summary.kinds[at];
                kind.count += 1;
                if newest_first {
                    kind.first_ms = time.unwrap_or(i64::MAX);
                } else {
                    kind.last_ms = time.unwrap_or(i64::MIN);
                }
                let moving = &mut self.moving[at];
                moving.clear();
                moving.push_str(line);
            }
            None => {
                let stamp = stamp_of(line);
                self.push(ErrorKind {
                    message: key.clone(),
                    example: example_of(line),
                    below: detail.unwrap_or_default().to_string(),
                    count: 1,
                    first_ms: time.unwrap_or(i64::MAX),
                    last_ms: time.unwrap_or(i64::MIN),
                    first: stamp.clone(),
                    last: stamp,
                    sources: Vec::new(),
                });
            }
        }
        self.key = key;
    }

    /// The moving end of each kind as written: its time, and for the last one its example.
    fn settle(&mut self) {
        for (kind, line) in self.summary.kinds.iter_mut().zip(&mut self.moving) {
            if line.is_empty() {
                continue;
            }
            if self.newest_first {
                kind.first = stamp_of(line);
            } else {
                kind.last = stamp_of(line);
                kind.example = example_of(line);
            }
            line.clear();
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
            self.moving.push(String::new());
        } else {
            self.summary.others += kind.count;
        }
    }

    /// The kinds, the most frequent first; of two as frequent, the one seen last first.
    pub fn finish(mut self) -> ErrorSummary {
        self.settle();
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
#[cfg(test)]
pub fn kind_of(line: &str, detail: Option<&str>) -> String {
    let mut message = String::new();
    kind_into(line, detail, &mut message);
    message
}

/// The kind of an error entry, written into `message` (cleared first).
fn kind_into(line: &str, detail: Option<&str>, message: &mut String) {
    message.clear();
    normalize_into(message_of(line), message);
    // A JSON line says more in fields of its own: the error's message, or the request.
    let json = json_detail(line);
    if let Some(detail) = json.as_deref().or(detail) {
        let before = message.len();
        message.push_str(" · ");
        normalize_into(detail, message);
        if message.len() == before + " · ".len() {
            message.truncate(before);
        }
    }
    if let Some((cut, _)) = message.char_indices().nth(MESSAGE_CHARS) {
        message.truncate(cut);
        message.push('…');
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

/// `ErrorKind::example` for an entry that starts with `line`.
fn example_of(line: &str) -> String {
    let mut example = message_of(line).to_string();
    for detail in json_details(line) {
        example.push('\n');
        example.push_str(detail);
    }
    example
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
    let parts = json_details(line);
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The parts of `json_detail`, each as it is in the line.
fn json_details(line: &str) -> Vec<&str> {
    let Some(message) = json_message(line) else {
        return Vec::new();
    };
    let error = ["\"err\"", "\"error\""]
        .iter()
        .find_map(|key| line.find(key))
        .and_then(|at| json_text(&line[at..], "message"))
        .filter(|error| *error != message);
    if let Some(error) = error {
        return vec![error];
    }
    [
        json_text(line, "method"),
        json_text(line, "url"),
        json_number(line, "statusCode").or_else(|| json_number(line, "status")),
    ]
    .into_iter()
    .flatten()
    .collect()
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
///
/// Written out by hand rather than with `VARYING` and a split, as it runs for every error entry
/// of a big log: a word with a digit is a run of `[A-Za-z0-9_]` that has one, which is what
/// `VARYING` matches.
fn normalize_into(text: &str, out: &mut String) {
    let start = out.len();
    let mut space = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            space = out.len() > start;
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        let word = rest
            .bytes()
            .position(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
            .unwrap_or(rest.len());
        if word == 0 {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        } else {
            let (run, after) = rest.split_at(word);
            if run.bytes().any(|b| b.is_ascii_digit()) {
                out.push('#');
            } else {
                out.push_str(run);
            }
            rest = after;
        }
    }
}

/// The time of a line as written, for the box to show.
pub fn stamp_of(line: &str) -> Stamp {
    timestamp::locate(line).map_or_else(Stamp::default, |stamp| Stamp {
        date: stamp.date,
        clock: stamp.clock,
    })
}

/// What a filter for a kind looks for, from its message as written (and on further lines, what
/// more there is to it): the longest stretch of plain text in it, and if that is in `others` (the
/// other kinds) too, the stretches that tell it from them. Empty when there is too little (a
/// message of mostly ids).
pub fn filter_texts(example: &str, others: &[String]) -> Vec<String> {
    let mut stretches = Vec::new();
    for line in example.lines() {
        let mut own = plain_stretches(line);
        // A phrase says more about a kind than one long word (a logger's name, which its
        // warnings have too).
        own.sort_by_key(|text| Reverse((text.contains(' '), text.chars().count())));
        stretches.append(&mut own);
    }
    let letters = |text: &str| text.chars().filter(|c| c.is_alphabetic()).count();
    if stretches.first().is_none_or(|text| letters(text) < 4) {
        return Vec::new();
    }
    let mut texts = vec![stretches.remove(0)];
    let mut alike: Vec<&String> = others.iter().collect();
    alike.retain(|other| other.contains(texts[0].as_str()));
    while !alike.is_empty() {
        // The stretch that the fewest of them have; if they have all of them, that is all.
        let having = |text: &String| {
            alike
                .iter()
                .filter(|other| other.contains(text.as_str()))
                .count()
        };
        let Some(best) = stretches.iter().min_by_key(|text| having(text)) else {
            break;
        };
        if having(best) == alike.len() {
            break;
        }
        let best = best.clone();
        alike.retain(|other| other.contains(best.as_str()));
        texts.push(best);
    }
    texts
}

/// The parts of a message that are the same for all of its kind. They stop at a word with a digit
/// and at a run of spaces (padding that one line has and the next may not).
fn plain_stretches(example: &str) -> Vec<String> {
    let plain = VARYING.replace_all(example, "\0");
    plain
        // U+FFFD stands for bytes that are not text: the log has something else there.
        .split(['\0', '\t', '\u{fffd}'])
        .flat_map(|part| part.split("  "))
        .map(|part| part.trim_matches(|c: char| c.is_whitespace() || LEADING.contains(&c)))
        .filter(|part| part.chars().any(char::is_alphabetic))
        // A very long line is cut where it is held: its start is enough to find it by.
        .map(|part| part.chars().take(MESSAGE_CHARS).collect::<String>())
        .map(|part| part.trim_end().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizing_by_hand_is_the_same_as_with_the_pattern() {
        let by_pattern = |text: &str| {
            let replaced = VARYING.replace_all(text.trim(), "#");
            replaced.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        for text in [
            "",
            "   ",
            "Payment failed for order 10501",
            "  r-5eb8 took 12ms\t(attempt 3/5)  ",
            "user_42 and abc_def x1y 0x1F naïve2 é3 日本9語",
            "trailing word9",
            "a\u{a0}b\u{2003}c 1",
            "under_score_ 9_ _9 __",
            "café_1 1é",
        ] {
            let mut by_hand = String::from("kept:");
            normalize_into(text, &mut by_hand);
            assert_eq!(by_hand, format!("kept:{}", by_pattern(text)), "{text:?}");
        }
    }

    #[test]
    fn the_moving_end_is_the_last_line_of_its_kind() {
        let mut tally = Tally::default();
        tally.add("2026-12-22 10:00:01 ERROR job 1 failed", None, 1, false);
        tally.add("2026-12-22 10:00:02 ERROR job 2 failed", None, 2, false);
        tally.add("2026-12-22 10:00:03 ERROR other", None, 3, false);
        tally.add("2026-12-22 10:00:04 ERROR job 3 failed", None, 4, false);
        let summary = tally.finish();
        let job = &summary.kinds[0];
        assert_eq!((job.count, job.first_ms, job.last_ms), (3, 1, 4));
        assert_eq!(
            (job.first.clock.as_str(), job.last.clock.as_str()),
            ("10:00:01", "10:00:04")
        );
        assert_eq!(job.example, "job 3 failed");

        // Newest first: the moving end is the first.
        let mut tally = Tally::default();
        tally.add("2026-12-22 10:00:04 ERROR job 3 failed", None, 4, true);
        tally.add("2026-12-22 10:00:01 ERROR job 1 failed", None, 1, true);
        let job = &tally.finish().kinds[0];
        assert_eq!(
            (job.first.clock.as_str(), job.last.clock.as_str()),
            ("10:00:01", "10:00:04")
        );
        assert_eq!(
            job.example, "job 3 failed",
            "the newest, as the box shows it"
        );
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
            filter_texts(
                "c.e.shop.service.PaymentService     : Payment failed for order id=11435",
                &[]
            ),
            ["Payment failed for order id="],
            "a phrase rather than the logger's name, and not into the id"
        );
        assert_eq!(
            filter_texts("c.e.Job : Export failed", &[]),
            ["c.e.Job : Export failed"],
            "without padding, all of it"
        );
        assert!(filter_texts("4711 0x1f 2026", &[]).is_empty());
    }

    #[test]
    fn a_filter_looks_for_more_only_to_tell_a_kind_from_another() {
        let filter_texts = |example: &str, others: &[&str]| {
            let others: Vec<String> = others.iter().map(|other| other.to_string()).collect();
            super::filter_texts(example, &others)
        };
        let timeout = r#"msg="failed to write order" id=17 err="deadline exceeded""#;
        let slots = r#"msg="failed to write order" id=18 err="no slots left""#;
        let other = r#"msg="giving up" id=19"#;
        let order = r#"msg="failed to write order" id="#;
        assert_eq!(filter_texts(timeout, &[other]), [order]);
        assert_eq!(
            filter_texts(timeout, &[other, slots]),
            [order, r#"err="deadline exceeded""#]
        );
        // Nothing in the message tells them apart (the exception under it does): one is enough.
        assert_eq!(filter_texts(timeout, &[timeout]), [order]);
        // With what is under the message, or in another field of a JSON line, it does.
        assert_eq!(
            filter_texts(
                "export failed\nRead timed out",
                &["export failed\nPool is empty"]
            ),
            ["export failed", "Read timed out"]
        );
    }
}
