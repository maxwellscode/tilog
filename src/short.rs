//! The short view: log lines as they are drawn by default, without the parts that are the same
//! on every line, so that a narrow tile still shows what happened.
//!
//! ```text
//! 2026-10-03T08:14:03.412Z  INFO 1 --- [nio-8080-exec-2] c.e.shop.web.OrderController   : Order created
//! 08:14:03 INFO OrderController: Order created
//!
//! {"time":"2026-10-03T08:14:00.021Z","level":"info","pid":1,"hostname":"web-7","msg":"server listening","port":3000}
//! 08:14:00 INFO server listening port=3000
//! ```
//!
//! A timestamp keeps its time of day; the date is shown only where it changes from the line
//! above. Only what is drawn changes: search, filters, `:goto` and `:write` see the whole line,
//! and `t` shows lines in full. A line that is not recognized is shown as it is.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use crate::timestamp;

/// JSON fields that are the same on every line of a process and say nothing about the event.
const NOISE_FIELDS: &[&str] = &["pid", "hostname", "v"];
const TIME_FIELDS: &[&str] = &["time", "timestamp", "@timestamp", "ts", "datetime"];
const LEVEL_FIELDS: &[&str] = &["level", "lvl", "severity"];
const MESSAGE_FIELDS: &[&str] = &["msg", "message"];

struct Patterns {
    /// Spring Boot: `INFO 1 --- [app] [thread] c.e.shop.Logger   : message`.
    spring: Regex,
    /// Tomcat / java.util.logging: `INFO [main] org.apache.catalina.Startup.log message`.
    /// The thread goes, as in Spring Boot: the full line has it.
    tomcat: Regex,
    /// A logfmt line: it starts with `key=`.
    logfmt: Regex,
    /// The time of day in an ISO time inside a JSON string.
    json_clock: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| Patterns {
    spring: Regex::new(r"^([A-Z]{4,5}) +\d+ +--- +(?:\[[^\]]*\] *)+([\w.$\[\]-]+?) *: ")
        .expect("valid regex"),
    tomcat: Regex::new(r"^([A-Z]{4,7}) +\[[^\]]*\] +([a-z][\w$]*(?:\.[\w$]+)+) ")
        .expect("valid regex"),
    logfmt: Regex::new(r"^[A-Za-z_][\w.-]*=").expect("valid regex"),
    json_clock: Regex::new(r"^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2}:\d{2})").expect("valid regex"),
});

/// The rows of a tile as the short view draws them. The first `skip` characters of each row
/// (the source label of a merged timeline) are kept as they are.
pub fn rows(rows: Vec<String>, skip: usize) -> Vec<String> {
    let mut last_date: Option<String> = None;
    rows.into_iter()
        .map(|row| {
            let split = row.char_indices().nth(skip).map_or(row.len(), |(at, _)| at);
            let (label, text) = row.split_at(split);
            let Some(short) = line(text) else {
                return row;
            };
            // The date where it changes, but not on the first line: within a day, no line
            // carries one.
            let date = match (&short.date, &last_date) {
                (Some(date), Some(last)) if date != last => Some(date.clone()),
                _ => None,
            };
            if short.date.is_some() {
                last_date.clone_from(&short.date);
            }
            let mut text = short.text;
            if let Some(date) = date {
                text.insert_str(short.time_at, &format!("{date} "));
            }
            format!("{label}{text}")
        })
        .collect()
}

/// A line in the short view.
#[derive(Debug, PartialEq, Eq)]
pub struct Short {
    pub text: String,
    /// The day of its timestamp, if it has one.
    pub date: Option<String>,
    /// Where in `text` the time of day starts: a date that is shown goes right before it.
    pub time_at: usize,
}

/// `text` in the short view, or `None` if nothing in it is recognized.
pub fn line(text: &str) -> Option<Short> {
    if text.trim_start().starts_with('{') {
        return json(text.trim());
    }
    let stamp = timestamp::locate(text)?;
    let before = &text[..stamp.range.start];
    let after = &text[stamp.range.end..];
    let after = after.strip_prefix(" UTC").unwrap_or(after);
    let text = if before.is_empty() {
        let rest = after_time(after.trim_start());
        if rest.is_empty() {
            stamp.clock
        } else {
            format!("{} {rest}", stamp.clock)
        }
    } else {
        // The time is inside something: `[03/Oct/2026:08:14:00 +0000]` or `1:C 03 Oct ...`.
        format!("{before}{}{after}", stamp.clock)
    };
    Some(Short {
        text,
        date: Some(stamp.date),
        time_at: before.len(),
    })
}

/// What follows a timestamp at the start of a line, shortened where its format is known.
fn after_time(rest: &str) -> Cow<'_, str> {
    let patterns = &*PATTERNS;
    if let Some(c) = patterns.spring.captures(rest) {
        let logger = short_logger(&c[2]);
        return format!("{} {logger}: {}", &c[1], &rest[c[0].len()..]).into();
    }
    if let Some(c) = patterns.tomcat.captures(rest) {
        let logger = short_logger(&c[2]);
        return format!("{} {logger} {}", &c[1], &rest[c[0].len()..]).into();
    }
    if patterns.logfmt.is_match(rest)
        && let Some(fields) = logfmt(rest)
    {
        return fields.into();
    }
    rest.into()
}

/// `c.e.shop.web.OrderController` → `OrderController`; `org.apache.Startup.log` →
/// `Startup.log`: the package goes, the class (and a method after it) stay.
fn short_logger(logger: &str) -> &str {
    let mut start = 0;
    for (at, part) in logger.split('.').scan(0, |at, part| {
        let here = *at;
        *at += part.len() + 1;
        Some((here, part))
    }) {
        if part.starts_with(|c: char| c.is_ascii_uppercase()) {
            return &logger[at..];
        }
        start = at;
    }
    // No class in it: the last part.
    &logger[start..]
}

/// A logfmt line with its level first, then its message, then the other fields as they are.
fn logfmt(text: &str) -> Option<String> {
    let mut level = None;
    let mut message = None;
    let mut others = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (key, after_key) = rest.split_once('=')?;
        if key.is_empty() || key.contains(char::is_whitespace) {
            return None;
        }
        let (value, after) = if let Some(quoted) = after_key.strip_prefix('"') {
            let end = closing_quote(quoted)?;
            (&after_key[..end + 2], &quoted[end + 1..])
        } else {
            let end = after_key.find(' ').unwrap_or(after_key.len());
            after_key.split_at(end)
        };
        let lower = key.to_ascii_lowercase();
        if LEVEL_FIELDS.contains(&lower.as_str()) && level.is_none() {
            // As written: filters and search read the full line, so `WARN` shown for `warn`
            // would be text that can't be found.
            level = Some(unquote(value));
        } else if MESSAGE_FIELDS.contains(&lower.as_str()) && message.is_none() {
            message = Some(unquote(value));
        } else {
            others.push(&rest[..key.len() + 1 + value.len()]);
        }
        rest = after.trim_start();
    }
    level.as_ref().or(message.as_ref())?;
    let parts: Vec<String> = level
        .into_iter()
        .chain(message)
        .chain(others.into_iter().map(str::to_string))
        .collect();
    Some(parts.join(" "))
}

/// Where the string that starts after an opening quote ends: the index of its closing quote.
fn closing_quote(text: &str) -> Option<usize> {
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some(at),
            _ => {}
        }
    }
    None
}

/// A value without its quotes and with the common escapes undone. A line break in it becomes a
/// space, so that the message stays on its row.
fn unquote(value: &str) -> String {
    let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return value.to_string();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'r' | 't') => out.push(' '),
            Some(other @ ('"' | '\\' | '/')) => out.push(other),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// A JSON log line: its time of day, level and message first, then the other fields as
/// `key=value`, without the ones that are the same on every line.
fn json(text: &str) -> Option<Short> {
    let fields = json_fields(text)?;
    let mut clock = None;
    let mut date = None;
    let mut level = None;
    let mut message = None;
    let mut others = Vec::new();
    for (key, value) in fields {
        let key = unquote(key);
        let name = key.as_str();
        if TIME_FIELDS.contains(&name) && clock.is_none() {
            if let Some(c) = PATTERNS.json_clock.captures(&unquote(value)) {
                date = Some(c[1].to_string());
                clock = Some(c[2].to_string());
                continue;
            }
            if let Some(ms) = value.parse::<i64>().ok().and_then(|_| {
                timestamp::parse(&format!("{{\"time\":{value}}}"), timestamp::now_ms())
            }) {
                clock = Some(timestamp::utc_clock(ms));
                continue;
            }
        }
        if LEVEL_FIELDS.contains(&name) && level.is_none() {
            level = Some(match value.parse::<u32>() {
                // pino and bunyan write the level as a number.
                Ok(..=10) => "TRACE".to_string(),
                Ok(11..=20) => "DEBUG".to_string(),
                Ok(21..=30) => "INFO".to_string(),
                Ok(31..=40) => "WARN".to_string(),
                Ok(41..=50) => "ERROR".to_string(),
                Ok(_) => "FATAL".to_string(),
                Err(_) => unquote(value),
            });
            continue;
        }
        if MESSAGE_FIELDS.contains(&name) && message.is_none() && value.starts_with('"') {
            message = Some(unquote(value));
            continue;
        }
        if NOISE_FIELDS.contains(&name) {
            continue;
        }
        let value = if value.starts_with('"') {
            let plain = unquote(value);
            if plain.is_empty() || plain.contains(' ') {
                value.to_string()
            } else {
                plain
            }
        } else {
            value.to_string()
        };
        others.push(format!("{key}={value}"));
    }
    // Something that only looks like a log line is shown as it is.
    if clock.is_none() && level.is_none() && message.is_none() {
        return None;
    }
    let parts: Vec<String> = [clock, level, message]
        .into_iter()
        .flatten()
        .chain(others)
        .collect();
    Some(Short {
        text: parts.join(" "),
        date,
        time_at: 0,
    })
}

/// The fields of a JSON object, each as the text of its key and its value, in their order.
/// `None` if `text` is not one complete object.
fn json_fields(text: &str) -> Option<Vec<(&str, &str)>> {
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    let mut fields = Vec::new();
    let mut rest = inner.trim_start();
    while !rest.is_empty() {
        let key_end = closing_quote(rest.strip_prefix('"')?)? + 2;
        let key = &rest[..key_end];
        let after_key = rest[key_end..].trim_start().strip_prefix(':')?.trim_start();
        let value_end = json_value_end(after_key)?;
        fields.push((key, after_key[..value_end].trim_end()));
        rest = after_key[value_end..].trim_start();
        match rest.strip_prefix(',') {
            Some(after) => rest = after.trim_start(),
            None if rest.is_empty() => {}
            None => return None,
        }
    }
    Some(fields)
}

/// The length of the JSON value at the start of `text`: a string, an object or array (to its
/// matching bracket), or anything else up to the next comma.
fn json_value_end(text: &str) -> Option<usize> {
    if let Some(string) = text.strip_prefix('"') {
        return Some(closing_quote(string)? + 2);
    }
    if !text.starts_with(['{', '[']) {
        return Some(text.find(',').unwrap_or(text.len()));
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '{' | '[' if !in_string => depth += 1,
            '}' | ']' if !in_string => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(text: &str) -> String {
        line(text).map_or_else(|| text.to_string(), |short| short.text)
    }

    #[test]
    fn spring_boot_keeps_level_class_and_message() {
        assert_eq!(
            short(
                "2026-10-03T08:14:03.412Z  INFO 1 --- [nio-8080-exec-2] c.e.shop.web.OrderController             : Order created id=10501"
            ),
            "08:14:03 INFO OrderController: Order created id=10501"
        );
        assert_eq!(
            short("2026-10-03T08:14:44.032Z DEBUG 1 --- [shop] [main] o.s.web.Servlet : GET \"/\""),
            "08:14:44 DEBUG Servlet: GET \"/\""
        );
    }

    #[test]
    fn tomcat_loses_the_package() {
        assert_eq!(
            short(
                "03-Oct-2026 08:14:02.113 INFO [main] org.apache.catalina.startup.VersionLoggerListener.log Server version"
            ),
            "08:14:02 INFO VersionLoggerListener.log Server version"
        );
    }

    #[test]
    fn other_timestamps_keep_their_place() {
        assert_eq!(
            short("[2026-10-03 08:14:00 +0000] [1] [INFO] Starting gunicorn"),
            "[08:14:00] [1] [INFO] Starting gunicorn"
        );
        assert_eq!(
            short("2026-10-03 08:14:02.113 UTC [27] LOG:  checkpoint"),
            "08:14:02 [27] LOG:  checkpoint"
        );
        assert_eq!(
            short(r#"10.0.1.23 - - [03/Oct/2026:08:14:00 +0000] "GET / HTTP/1.1" 200"#),
            r#"10.0.1.23 - - [08:14:00] "GET / HTTP/1.1" 200"#
        );
        assert_eq!(
            short("1:C 03 Oct 2026 08:14:00.001 # Redis"),
            "1:C 08:14:00 # Redis"
        );
        assert_eq!(
            short("Oct  3 08:14:01 shop-1 CRON[8123]: (root) CMD"),
            "08:14:01 shop-1 CRON[8123]: (root) CMD"
        );
        assert_eq!(
            short("2026/10/03 08:14:00 [notice] 1#1: nginx/1.25.3"),
            "08:14:00 [notice] 1#1: nginx/1.25.3"
        );
    }

    #[test]
    fn logfmt_puts_level_and_message_first() {
        assert_eq!(
            short(
                r#"2026-10-03T08:14:00.101264873Z level=info msg="starting orders-worker" version=2.3.1 queue=orders"#
            ),
            "08:14:00 info starting orders-worker version=2.3.1 queue=orders"
        );
        // Not logfmt after all: shown as it is, after the time.
        assert_eq!(
            short("2026-10-03T08:14:00Z a=1 and then words"),
            "08:14:00 a=1 and then words"
        );
    }

    #[test]
    fn json_lines_read_like_text() {
        assert_eq!(
            short(
                r#"{"time":"2026-10-03T08:14:03.412Z","level":"info","pid":1,"hostname":"web-7","reqId":"r-1a01","method":"GET","statusCode":200,"msg":"request completed"}"#
            ),
            "08:14:03 info request completed reqId=r-1a01 method=GET statusCode=200"
        );
        assert_eq!(
            short(
                r#"{"level":50,"time":1791015243412,"pid":1,"req":{"method":"GET","url":"/a"},"msg":"failed: \"x\"\nretry","note":"two words"}"#
            ),
            r#"08:14:03 ERROR failed: "x" retry req={"method":"GET","url":"/a"} note="two words""#
        );
        // Not a log line, and not JSON: as it is.
        assert_eq!(short(r#"{"a":1}"#), r#"{"a":1}"#);
        assert_eq!(short(r#"{"msg":"cut off"#), r#"{"msg":"cut off"#);
        assert_eq!(short("{ not json }"), "{ not json }");
    }

    #[test]
    fn the_date_shows_where_it_changes() {
        let lines = vec![
            "2026-10-03T23:59:58Z INFO 1 --- [m] a.B : one".to_string(),
            "\tat com.example.Thing.run(Thing.java:1)".to_string(),
            "2026-10-04T00:00:01Z INFO 1 --- [m] a.B : two".to_string(),
            "2026-10-04T00:00:02Z INFO 1 --- [m] a.B : three".to_string(),
        ];
        assert_eq!(
            rows(lines, 0),
            [
                "23:59:58 INFO B: one",
                "\tat com.example.Thing.run(Thing.java:1)",
                "2026-10-04 00:00:01 INFO B: two",
                "00:00:02 INFO B: three",
            ]
        );
    }

    #[test]
    fn a_date_goes_where_the_time_is() {
        let lines = vec![
            r#"10.0.1.4 - - [03/Oct/2026:23:59:59 +0000] "GET /""#.to_string(),
            r#"10.0.1.4 - - [04/Oct/2026:00:00:01 +0000] "GET /""#.to_string(),
        ];
        assert_eq!(
            rows(lines, 0),
            [
                r#"10.0.1.4 - - [23:59:59] "GET /""#,
                r#"10.0.1.4 - - [2026-10-04 00:00:01] "GET /""#,
            ]
        );
    }

    #[test]
    fn a_merged_label_stays_in_front() {
        let lines = vec!["api │ 2026-10-03T08:14:00Z level=warn msg=slow".to_string()];
        assert_eq!(rows(lines, 6), ["api │ 08:14:00 warn slow"]);
    }

    #[test]
    fn plain_lines_are_kept() {
        for text in ["", "hello", "   at x.y", "{", "\"", "k=\"open"] {
            assert_eq!(line(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_level_is_shown_as_written_so_a_filter_for_it_finds_it() {
        for line in [
            r#"2026-10-03T08:15:58Z level=warn msg="slow consumer" queue=orders"#,
            r#"{"time":"2026-10-03T08:15:58Z","level":"warn","msg":"slow consumer"}"#,
            r#"2026-10-03T08:15:58Z level=WARN msg="slow consumer""#,
        ] {
            let shown = short(line);
            let level = shown.split(' ').nth(1).unwrap();
            assert!(
                line.contains(level),
                "{shown} shows {level}, which {line} doesn't hold"
            );
        }
    }
}
