//! Reading a command's arguments: the `-r -i -a -v` flags in front of a pattern, the name of a
//! marker (`deploy`, and `#deploy` where a time could stand), a range of time between two
//! markers or times (`#deploy..#verify`, `08:10..08:40`), and the window of `:stats 30min`.

use std::fmt;

use crate::timestamp::LONGEST_MS;
use crate::when::When;

/// The lines `:stats` counts.
#[derive(Debug, Clone, PartialEq)]
pub enum StatsWindow {
    All,
    /// The last that many milliseconds: `:stats 30min`.
    Last(i64),
    /// From a moment on, or between two: `:stats #deploy`, `:stats #deploy..#verify`,
    /// `:stats 08:10..08:40`.
    Between(Between),
}

/// The lines from a moment on, `#deploy` or `08:10`, or from one to another, `#deploy..#verify`
/// or `08:10..08:40` (the second one's lines not included).
#[derive(Debug, Clone, PartialEq)]
pub struct Between {
    pub from: Moment,
    pub to: Option<Moment>,
}

/// One end of a [`Between`]: a marker, which is a name for a time, or a time written plainly.
#[derive(Debug, Clone, PartialEq)]
pub enum Moment {
    /// The marker's name, without its `#`.
    Marker(String),
    Time(When),
}

impl Moment {
    /// `#deploy` or `08:10:00`, as written (`2026-10-03T08:10:00` with a date: one word).
    fn read(word: &str) -> Option<Self> {
        match word.strip_prefix('#') {
            Some(_) => marker_ref(word).map(Self::Marker),
            None => When::parse(word).map(Self::Time),
        }
    }
}

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Marker(name) => write!(f, "#{name}"),
            Self::Time(when) => write!(f, "{}", when.text().replace(' ', "T")),
        }
    }
}

impl fmt::Display for Between {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.to {
            Some(to) => write!(f, "{}..{to}", self.from),
            None => write!(f, "{}", self.from),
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

/// Smart case, for searches and filters alike: text without a capital letter ignores case, so
/// `error` finds `ERROR`; with one (`Error`) case counts. `-i` always ignores it.
pub(super) fn ignores_case(flag: bool, text: &str) -> bool {
    flag || !text.chars().any(char::is_uppercase)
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

/// `#deploy`, `#deploy..#verify`, `08:10..08:40` or `#deploy..08:40`. A date and a time are
/// one word with a `T`: `2026-10-03T08:10`.
pub(super) fn between(word: &str) -> Option<Between> {
    let (from, to) = match word.split_once("..") {
        // `#deploy..`, open at the end, is `#deploy`: from it on.
        Some((from, "")) => (from, None),
        Some((from, to)) => (from, Some(Moment::read(to)?)),
        None => (word, None),
    };
    Some(Between {
        from: Moment::read(from)?,
        to,
    })
}

/// The window of `:stats 30m`: a positive amount and a unit, written short or long (`90s`,
/// `30min`, `2h`, `1day`). No sign: it always reaches back from the newest line.
/// More than a hundred years is a hundred years, which is all of any log.
pub fn stats_window(text: &str) -> Option<i64> {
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
    Some(amount.saturating_mul(unit_ms).min(LONGEST_MS))
}
