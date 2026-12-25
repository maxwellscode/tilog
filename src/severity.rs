//! What counts as an error line, for the `[` and `]` keys that jump between them, and what
//! counts as a warning, for the log volume box.
//!
//! It is the same idea as the built-in color rules: a severe level in any of the common
//! spellings (`ERROR`, `level=error`, `"level":50`, nginx's `[crit]`, klog's `E1003`), or an
//! HTTP 5xx status. Warnings are not something `[` and `]` stop at: they are too frequent to
//! jump between.

use std::sync::LazyLock;

use crate::highlight::Highlight;

/// Uppercase words must match exactly (`error` in prose is not an error line), while a level
/// written as a field is matched in any case.
pub const PATTERN: &str = concat!(
    r"\b(?:ERROR|SEVERE|FATAL|CRITICAL|PANIC)\b",
    r#"|(?i:\b(?:level|lvl|severity)["']?\s*[=:]\s*["']?(?:fatal|crit(?:ical)?|panic|emerg|alert|err(?:or)?)\b)"#,
    r"|\[(?:emerg|alert|crit|error)\]",
    r#"|"level"\s*:\s*(?:50|60)\b"#,
    r"|^[EF]\d{4} ",
    r#"|"\s5\d\d\s"#,
);

/// A warning in the same spellings: `WARN`, `level=warning`, `"level":40`, `[warn]`, klog's
/// `W1003`, or an HTTP 4xx status.
const WARNING_PATTERN: &str = concat!(
    r"\b(?:WARN|WARNING)\b",
    r#"|(?i:\b(?:level|lvl|severity)["']?\s*[=:]\s*["']?warn(?:ing)?\b)"#,
    r"|\[warn\]",
    r#"|"level"\s*:\s*40\b"#,
    r"|^W\d{4} ",
    r#"|"\s4\d\d\s"#,
);

/// The same pattern, to find where the level is in a line.
static SEVERE_AT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(PATTERN).expect("the severity pattern is valid"));

static SEVERE: LazyLock<Highlight> =
    LazyLock::new(|| Highlight::new(PATTERN, true, false).expect("the severity pattern is valid"));

/// Either pattern: most lines are neither, and one search over both says so about four times
/// faster than the two one after the other (the regex crate picks a better plan for the whole).
static ANY: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(&format!("(?:{PATTERN})|(?:{WARNING_PATTERN})"))
        .expect("the severity patterns are valid")
});

/// Matches the lines worth jumping to.
pub fn errors() -> &'static Highlight {
    &SEVERE
}

/// How bad a line says it is, as far as the log volume box cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

/// The first mark of an error in `line` (`ERROR`, `level=error`, a 5xx status): what follows it
/// is usually the message, and for an HTTP status, what comes before it.
pub fn error_mark(line: &str) -> Option<std::ops::Range<usize>> {
    SEVERE_AT.find(line).map(|found| found.range())
}

/// The level of `line`: an error wins over a warning, and most lines are neither.
pub fn level(line: &str) -> Option<Level> {
    if !ANY.is_match(line) {
        None
    } else if SEVERE.is_match(line) {
        Some(Level::Error)
    } else {
        // Not an error, so the warning half matched.
        Some(Level::Warning)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_errors_in_the_common_spellings() {
        for line in [
            "2026-10-03 08:16:51 ERROR [x] boom",
            "03-Oct-2026 08:16:51.209 SEVERE [http-nio-8080-exec-7] boom",
            "ts=1 level=error msg=boom",
            r#"{"level":"ERROR","msg":"boom"}"#,
            r#"{"level":50,"msg":"boom"}"#,
            "2026/10/03 08:14:00 [crit] 1#1: boom",
            "E1003 08:14:00.1 controller.go:1] boom",
            r#"10.0.0.1 - - [03/Oct/2026:08:14:00 +0000] "GET /x HTTP/1.1" 503 12"#,
        ] {
            assert!(errors().is_match(line), "{line}");
        }
    }

    #[test]
    fn ignores_warnings_success_and_the_word_in_prose() {
        for line in [
            "2026-10-03 08:16:51 WARN [x] slow",
            "ts=1 level=warn msg=slow",
            "2026-10-03 08:16:51 INFO there was an error in the past",
            r#"{"level":30,"msg":"ok"}"#,
            r#"10.0.0.1 - - [03/Oct/2026:08:14:00 +0000] "GET /x HTTP/1.1" 200 5000"#,
            "retrying with error_count=3",
        ] {
            assert!(!errors().is_match(line), "{line}");
        }
    }

    #[test]
    fn warnings_in_the_common_spellings_and_errors_first() {
        for line in [
            "2026-10-03 08:16:51 WARN [x] slow",
            "2026-10-03 08:16:51 WARNING slow",
            "ts=1 level=warn msg=slow",
            r#"{"level":"warning","msg":"slow"}"#,
            r#"{"level":40,"msg":"slow"}"#,
            "2026/10/03 08:14:00 [warn] 1#1: slow",
            "W1003 08:14:00.1 controller.go:1] slow",
            r#"10.0.0.1 - - [03/Oct/2026:08:14:00 +0000] "GET /x HTTP/1.1" 404 12"#,
        ] {
            assert_eq!(level(line), Some(Level::Warning), "{line}");
        }
        assert_eq!(level("ERROR after a WARN"), Some(Level::Error));
        assert_eq!(level("INFO a warning in prose"), None);
        assert_eq!(level("retrying with warn_count=3"), None);
    }
}
