//! Reading a command's arguments: the `-r -i -a -v` flags in front of a pattern, the name of a
//! marker (`deploy`, and `#deploy` where a time could stand), a phase between two markers
//! (`#deploy..#verify`), and the window of `:stats 30min`.

use std::fmt;

/// The lines `:stats` counts.
#[derive(Debug, Clone, PartialEq)]
pub enum StatsWindow {
    All,
    /// The last that many milliseconds: `:stats 30min`.
    Last(i64),
    /// From a marker on, or between two: `:stats #deploy`, `:stats #deploy..#verify`.
    Markers(Between),
}

/// The lines from a marker on, `#deploy`, or from one to another, `#deploy..#verify` (the
/// second one's lines not included). The names are without their `#`.
#[derive(Debug, Clone, PartialEq)]
pub struct Between {
    pub from: String,
    pub to: Option<String>,
}

impl fmt::Display for Between {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.to {
            Some(to) => write!(f, "#{}..#{to}", self.from),
            None => write!(f, "#{}", self.from),
        }
    }
}

/// Peels leading `-r` (regex) and `-i` (ignore case) flags off the arguments.
/// Returns the flags and what is left: the text.
///
/// `[flag, tail @ ..]` is a slice pattern: it peels the first element off and names the rest.
pub(super) fn split_flags<'a, 'b>(args: &'a [&'b str]) -> (Flags, &'a [&'b str]) {
    let mut flags = Flags::default();
    let mut rest = args;
    while let [flag, tail @ ..] = rest {
        match *flag {
            "-r" => flags.regex = true,
            "-i" => flags.ignore_case = true,
            "-a" => flags.all = true,
            "-v" => flags.exclude = true,
            _ => break,
        }
        rest = tail;
    }
    (flags, rest)
}

/// The `-r -i -a -v` flags in front of a pattern.
#[derive(Default)]
pub(super) struct Flags {
    pub regex: bool,
    pub ignore_case: bool,
    pub all: bool,
    pub exclude: bool,
}

/// A marker's name: a letter, then letters, digits, `-` and `_`, at most 20 in all, so it is
/// never taken for a time (`08:16`) or a window (`30min`). `clear` is a word of `:marker`.
pub(super) fn marker_name(word: &str) -> Option<String> {
    let mut chars = word.chars();
    let starts_well = chars.next().is_some_and(char::is_alphabetic);
    let rest_ok = chars.all(|c| c.is_alphanumeric() || c == '-' || c == '_');
    (starts_well && rest_ok && word.chars().count() <= 20 && word != "clear")
        .then(|| word.to_string())
}

/// `#rollout`: the name of a marker, written with its `#` where a time could stand.
pub(super) fn marker_ref(word: &str) -> Option<String> {
    marker_name(word.strip_prefix('#')?)
}

/// `#deploy` or `#deploy..#verify`.
pub(super) fn between(word: &str) -> Option<Between> {
    let (from, to) = match word.split_once("..") {
        Some((from, to)) => (from, Some(marker_ref(to)?)),
        None => (word, None),
    };
    Some(Between {
        from: marker_ref(from)?,
        to,
    })
}

/// The window of `:stats 30m`: a positive amount and a unit, written short or long (`90s`,
/// `30min`, `2h`, `1day`). No sign: it always reaches back from the newest line.
pub(super) fn stats_window(text: &str) -> Option<i64> {
    let digits = text.find(|c: char| !c.is_ascii_digit())?;
    let (amount, unit) = text.split_at(digits);
    let unit_ms = match unit.to_ascii_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => 1000,
        "m" | "min" | "mins" | "minute" | "minutes" => 60_000,
        "h" | "hour" | "hours" => 3_600_000,
        "d" | "day" | "days" => 86_400_000,
        _ => return None,
    };
    let amount: i64 = amount.parse().ok().filter(|&n| n > 0)?;
    amount.checked_mul(unit_ms)
}
