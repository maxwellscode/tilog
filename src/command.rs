//! Commands: turning text like `goto 120` (typed after `:`) into a [`Command`] value.
//!
//! This module only *parses*. It knows nothing about the UI or the app state. Applying a
//! command is the job of `App::execute`. To add a command:
//!   1. add a variant to [`Command`],
//!   2. add an entry to [`SPECS`] (the compiler then forces you to handle it in `execute`).

use std::fmt;

use crate::filter::FilterSpec;
use crate::merge;
use crate::when::When;

/// Everything the user can ask for. An `enum` is "one of these variants", and a variant may
/// carry data (`Goto` carries a line number). Java enums can't vary their data per constant;
/// Rust enums can.
#[derive(Debug, PartialEq)]
pub enum Command {
    Help,
    Quit,
    /// Follow the newest line: the focused tile, or with `all` every tile of every source.
    Follow {
        all: bool,
    },
    /// Stop following, where the view is: the focused tile, or with `all` every tile.
    Pause {
        all: bool,
    },
    Top,
    Clear,
    Goto(u64),
    /// Jump to a moment in the log.
    GotoTime(When),
    /// Jump this many milliseconds from the time shown: `:goto -5m`.
    GotoBy(i64),
    /// A variant can also have named fields, like a struct.
    Filter {
        spec: FilterSpec,
        /// Open it on every source, not just the current one.
        all: bool,
    },
    /// Close the focused tile, or the source named (a tab number or a name).
    Close(Option<String>),
    /// `None` shows the current rule; otherwise `auto`, `off`, or a regex (see `GroupRule`).
    Group(Option<String>),
    /// `pattern: None` clears the highlight.
    Highlight {
        pattern: Option<String>,
        regex: bool,
        ignore_case: bool,
    },
    Reload,
    /// Interleave sources by timestamp. Each word is a tab number or a source name; none means
    /// all of them.
    Merge(Vec<String>),
    /// Milliseconds added to the timestamps of the current source.
    Offset(i64),
    /// Every other source shows the moment this one shows.
    Sync,
    Add(String),
    /// Point the selected source somewhere else, keeping its filters and sizes.
    Edit(String),
    /// The box that lists the open sources.
    Sources,
    Overview,
    /// `None` saves under the name of the session that is currently loaded.
    Save(Option<String>),
    Load(String),
    /// Close every source and start over (asking first if there are unsaved changes).
    New,
    /// How much log the tiles' lines make: all of them, the last ones, or those since the
    /// marker.
    Stats(StatsWindow),
    /// Set a marker, by default named `marker`: now, or at a time of the log.
    Marker {
        name: Option<String>,
        at: Option<When>,
    },
    /// Remove the marker named, or all of them.
    ClearMarker(Option<String>),
    /// The box that lists the markers.
    Markers,
    /// Jump to where a marker is: `:goto #rollout`.
    GotoMarker(String),
    /// Save the focused tile's lines to a file. `force` replaces an existing file. With
    /// markers, only the lines from one on (to the next): `:write #deploy..#verify file`.
    Write {
        path: String,
        force: bool,
        between: Option<Between>,
    },
}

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

#[derive(Debug, PartialEq)]
pub enum ParseError {
    Unknown(String),
    /// Right command, wrong arguments. Carries the usage string to show.
    Usage(&'static str),
}

// Implementing the `Display` trait is how a type says "this is how I print for humans".
// It is the Rust equivalent of overriding `toString()`.
impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(f, "unknown command: {name} (try :help)"),
            Self::Usage(usage) => write!(f, "usage: {usage}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Describes one command. The single source of truth: parsing, `/help` and (later)
/// autocompletion all read this table.
pub struct Spec {
    /// First entry is the canonical name, the rest are aliases.
    names: &'static [&'static str],
    pub usage: &'static str,
    pub help: &'static str,
    /// Builds the command from the arguments, or returns `None` if they are invalid.
    /// A `fn` pointer: a plain function or a closure that captures nothing.
    build: fn(&[&str]) -> Option<Command>,
}

impl Spec {
    /// The canonical name, without the slash.
    pub fn name(&self) -> &'static str {
        self.names[0]
    }

    /// Whether the command accepts arguments: completing it should leave a space after the name.
    /// `<x>` is required, `[x]` optional.
    pub fn takes_args(&self) -> bool {
        self.usage.contains(['<', '['])
    }
}

/// In the order the `:` menu, `?` and the manual page list them: by topic, and within a
/// topic the most used first, so a typed prefix offers that one first.
pub static SPECS: &[Spec] = &[
    // Sources.
    Spec {
        names: &["add", "a"],
        usage: ":add <source>",
        help: "add a source. e.g. ssh:web1:/var/log/app.log · kube:prod/api-0",
        // Rejoined with single spaces, so a path with spaces still works.
        build: |args| (!args.is_empty()).then(|| Command::Add(args.join(" "))),
    },
    Spec {
        names: &["edit", "e"],
        usage: ":edit <source>",
        help: "change the selected source. e.g. kube:prod/api-7f9c2",
        build: |args| (!args.is_empty()).then(|| Command::Edit(args.join(" "))),
    },
    Spec {
        names: &["close"],
        usage: ":close [source | filters]",
        help: "close the focused tile, a source, or all filter tiles. e.g. 2 · api.log · filters",
        build: |args| match args {
            [] => Some(Command::Close(None)),
            [source] => Some(Command::Close(Some((*source).to_string()))),
            _ => None,
        },
    },
    Spec {
        names: &["sources"],
        usage: ":sources",
        help: "list and manage the open sources (S)",
        build: |args| args.is_empty().then_some(Command::Sources),
    },
    Spec {
        names: &["overview", "o"],
        usage: ":overview",
        help: "back to all sources (Esc)",
        build: |args| args.is_empty().then_some(Command::Overview),
    },
    // Looking at a log.
    Spec {
        names: &["filter"],
        usage: ":filter [-a] [-r] [-i] [-v] <text>",
        help: "open a tile of matches. e.g. ERROR · -i timeout · -a ERROR",
        build: |args| {
            let (flags, rest) = split_flags(args);
            // Words were split on whitespace, so runs of spaces in the pattern collapse to one.
            let text = rest.join(" ");
            // `!text` (as in less's `&!`) is the same as `-v text`.
            let (exclude, pattern) = match text.strip_prefix('!') {
                Some(after) => (true, after.trim_start().to_string()),
                None => (flags.exclude, text),
            };
            (!pattern.is_empty()).then_some(Command::Filter {
                spec: FilterSpec {
                    pattern,
                    regex: flags.regex,
                    ignore_case: flags.ignore_case,
                    exclude: exclude || flags.exclude,
                },
                all: flags.all,
            })
        },
    },
    Spec {
        names: &["highlight", "hl"],
        usage: ":highlight [-r] [-i] [text]",
        help: "mark text in every tile. e.g. order-4711 · -r 5\\d\\d",
        build: |args| {
            let (flags, rest) = split_flags(args);
            let pattern = (!rest.is_empty()).then(|| rest.join(" "));
            // Every tile is highlighted anyway, so `-a` has nothing to add.
            (!flags.all && !flags.exclude).then_some(Command::Highlight {
                pattern,
                regex: flags.regex,
                ignore_case: flags.ignore_case,
            })
        },
    },
    Spec {
        names: &["goto", "g"],
        usage: ":goto <line | time | -5m | #marker>",
        help: "jump to a line, a time or a marker. e.g. 1200 · 08:16 · -5m · +30s · #deploy",
        // Slice pattern: matches a slice with exactly one element and names it `n`.
        build: |args| match args {
            [n] if n.parse::<u64>().is_ok() => n.parse().ok().map(Command::Goto),
            [by] if by.starts_with(['+', '-']) => merge::parse_offset(by).ok().map(Command::GotoBy),
            [word] if word.starts_with('#') => marker_ref(word).map(Command::GotoMarker),
            [] => None,
            _ => When::parse(&args.join(" ")).map(Command::GotoTime),
        },
    },
    Spec {
        names: &["top"],
        usage: ":top",
        help: "jump to the first line",
        build: |args| args.is_empty().then_some(Command::Top),
    },
    Spec {
        names: &["follow", "f"],
        usage: ":follow [all]",
        help: "follow the newest line (all: every tile)",
        build: |args| match args {
            [] => Some(Command::Follow { all: false }),
            ["all"] => Some(Command::Follow { all: true }),
            _ => None,
        },
    },
    Spec {
        names: &["pause", "p"],
        usage: ":pause [all]",
        help: "stop following here (all: every tile)",
        build: |args| match args {
            [] => Some(Command::Pause { all: false }),
            ["all"] => Some(Command::Pause { all: true }),
            _ => None,
        },
    },
    Spec {
        names: &["clear"],
        usage: ":clear",
        help: "empty the view: from now on only new lines show",
        build: |args| args.is_empty().then_some(Command::Clear),
    },
    Spec {
        names: &["group"],
        usage: ":group [auto|off|regex]",
        help: "set what one entry is. e.g. auto · off · ^\\d{4}-",
        build: |args| Some(Command::Group((!args.is_empty()).then(|| args.join(" ")))),
    },
    // Several sources.
    Spec {
        names: &["merge"],
        usage: ":merge [source...]",
        help: "merge into one timeline (none: all). e.g. 1 3 · api web",
        build: |args| {
            Some(Command::Merge(
                args.iter().map(|word| (*word).to_string()).collect(),
            ))
        },
    },
    Spec {
        names: &["sync"],
        usage: ":sync",
        help: "show the moment of the marked line in every source. e.g. after ] · n · :goto",
        build: |args| args.is_empty().then_some(Command::Sync),
    },
    Spec {
        names: &["offset"],
        usage: ":offset <+2h | -90s>",
        help: "shift this source's clock for :merge and :sync. e.g. +2h · -90s",
        build: |args| match args {
            [amount] => merge::parse_offset(amount).ok().map(Command::Offset),
            _ => None,
        },
    },
    Spec {
        names: &["stats"],
        usage: ":stats [30min | #from[..#to]]",
        help: "lines, errors and bytes per tile: all, the last ones or from a marker (also Ctrl+G). e.g. 30min · #deploy · #deploy..#verify",
        build: |args| match args {
            [] => Some(Command::Stats(StatsWindow::All)),
            [word] if word.starts_with('#') => {
                between(word).map(|between| Command::Stats(StatsWindow::Markers(between)))
            }
            [word] => stats_window(word).map(|ms| Command::Stats(StatsWindow::Last(ms))),
            _ => None,
        },
    },
    Spec {
        names: &["markers"],
        usage: ":markers",
        help: "list the markers: jump to one, count from it, remove them",
        build: |args| args.is_empty().then_some(Command::Markers),
    },
    Spec {
        names: &["marker", "mark"],
        usage: ":marker [name] [time | clear]",
        help: "set a moment to count from, now or at a time (then #name in :goto, :stats, :write). e.g. deploy · deploy 08:16 · clear deploy · clear",
        build: |args| match args {
            [] => Some(Command::Marker {
                name: None,
                at: None,
            }),
            ["clear"] => Some(Command::ClearMarker(None)),
            ["clear", name] | [name, "clear"] => {
                marker_name(name.strip_prefix('#').unwrap_or(name))
                    .map(|name| Command::ClearMarker(Some(name)))
            }
            [first, rest @ ..] => match marker_name(first.strip_prefix('#').unwrap_or(first)) {
                Some(name) if rest.is_empty() => Some(Command::Marker {
                    name: Some(name),
                    at: None,
                }),
                Some(name) => When::parse(&rest.join(" ")).map(|at| Command::Marker {
                    name: Some(name),
                    at: Some(at),
                }),
                None => When::parse(&args.join(" ")).map(|at| Command::Marker {
                    name: None,
                    at: Some(at),
                }),
            },
        },
    },
    // Saving.
    Spec {
        names: &["write", "w"],
        usage: ":write [-f] [#from[..#to]] <file>",
        help: "save the tile's lines, or a marker's phase. e.g. errors.txt · -f errors.txt · #deploy..#verify deploy.txt",
        // Rejoined with single spaces, so a path with spaces still works.
        build: |args| {
            let (force, rest) = match args {
                ["-f", rest @ ..] => (true, rest),
                rest => (false, rest),
            };
            let (between, rest) = match rest {
                [first, rest @ ..] if first.starts_with('#') => (Some(between(first)?), rest),
                rest => (None, rest),
            };
            (!rest.is_empty()).then(|| Command::Write {
                path: rest.join(" "),
                force,
                between,
            })
        },
    },
    Spec {
        names: &["save"],
        usage: ":save [name]",
        help: "save the session (none: the loaded one). e.g. deploy",
        build: |args| match args {
            [] => Some(Command::Save(None)),
            [name] => Some(Command::Save(Some((*name).to_string()))),
            _ => None,
        },
    },
    Spec {
        names: &["load"],
        usage: ":load <name>",
        help: "load a session (Tab lists them). e.g. deploy",
        build: |args| match args {
            [name] => Some(Command::Load((*name).to_string())),
            _ => None,
        },
    },
    Spec {
        names: &["new"],
        usage: ":new",
        help: "close everything and start fresh (asks to save)",
        build: |args| args.is_empty().then_some(Command::New),
    },
    // tilog itself.
    Spec {
        names: &["reload"],
        usage: ":reload",
        help: "read config.toml again",
        build: |args| args.is_empty().then_some(Command::Reload),
    },
    Spec {
        names: &["help", "h", "?"],
        usage: ":help",
        help: "show all keys and commands",
        build: |args| args.is_empty().then_some(Command::Help),
    },
    Spec {
        names: &["quit", "q", "exit"],
        usage: ":quit",
        help: "quit tilog",
        build: |args| args.is_empty().then_some(Command::Quit),
    },
];

/// Peels leading `-r` (regex) and `-i` (ignore case) flags off the arguments.
/// Returns the flags and what is left: the text.
///
/// `[flag, tail @ ..]` is a slice pattern: it peels the first element off and names the rest.
fn split_flags<'a, 'b>(args: &'a [&'b str]) -> (Flags, &'a [&'b str]) {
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
struct Flags {
    regex: bool,
    ignore_case: bool,
    all: bool,
    exclude: bool,
}

/// Width of the column that lists the usages: the longest one and two spaces, so that every
/// description starts at the same column whatever commands exist.
pub fn usage_column_width() -> usize {
    SPECS
        .iter()
        .map(|spec| spec.usage.chars().count())
        .max()
        .unwrap_or(0)
        + 2
}

/// The commands whose name or alias starts with `prefix` (without the slash), in table order.
///
/// The `'static` lifetime says the returned references point into `SPECS`, which lives for the
/// whole program. They don't borrow from `prefix`, so the caller may drop `prefix` right away.
pub fn matching(prefix: &str) -> Vec<&'static Spec> {
    let prefix = prefix.to_lowercase();
    SPECS
        .iter()
        .filter(|spec| spec.names.iter().any(|name| name.starts_with(&prefix)))
        .collect()
}

/// Parses a command line, as typed after the `:` prompt. A leading `:` or `/` is tolerated.
pub fn parse(input: &str) -> Result<Command, ParseError> {
    let input = input.trim();
    let body = input.strip_prefix([':', '/']).unwrap_or(input);

    let mut words = body.split_whitespace();
    let name = words.next().unwrap_or("").to_lowercase();
    let args: Vec<&str> = words.collect();

    let spec = SPECS
        .iter()
        .find(|spec| spec.names.contains(&name.as_str()))
        .ok_or_else(|| ParseError::Unknown(name.clone()))?;

    (spec.build)(&args).ok_or(ParseError::Usage(spec.usage))
}

/// A marker's name: a letter, then letters, digits, `-` and `_`, at most 20 in all, so it is
/// never taken for a time (`08:16`) or a window (`30min`). `clear` is a word of `:marker`.
fn marker_name(word: &str) -> Option<String> {
    let mut chars = word.chars();
    let starts_well = chars.next().is_some_and(char::is_alphabetic);
    let rest_ok = chars.all(|c| c.is_alphanumeric() || c == '-' || c == '_');
    (starts_well && rest_ok && word.chars().count() <= 20 && word != "clear")
        .then(|| word.to_string())
}

/// `#rollout`: the name of a marker, written with its `#` where a time could stand.
fn marker_ref(word: &str) -> Option<String> {
    marker_name(word.strip_prefix('#')?)
}

/// `#deploy` or `#deploy..#verify`.
fn between(word: &str) -> Option<Between> {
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
fn stats_window(text: &str) -> Option<i64> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands_and_aliases() {
        assert_eq!(parse("/help"), Ok(Command::Help));
        assert_eq!(parse("  /Q  "), Ok(Command::Quit));
        assert_eq!(parse("/goto 42"), Ok(Command::Goto(42)));
        assert_eq!(parse("goto -5m"), Ok(Command::GotoBy(-300_000)));
        assert_eq!(parse("goto +90s"), Ok(Command::GotoBy(90_000)));
        assert_eq!(parse("stats"), Ok(Command::Stats(StatsWindow::All)));
        assert_eq!(
            parse("stats 10m"),
            Ok(Command::Stats(StatsWindow::Last(600_000)))
        );
        assert_eq!(
            parse("stats 2h"),
            Ok(Command::Stats(StatsWindow::Last(7_200_000)))
        );
        assert!(parse("stats 10").is_err(), "a window needs a unit");
        assert!(parse("stats -10m").is_err());
        assert!(parse("stats 0").is_err());
        assert!(parse("stats 0m").is_err());
        assert_eq!(
            parse("stats 30min"),
            Ok(Command::Stats(StatsWindow::Last(1_800_000)))
        );
        assert_eq!(
            parse("stats 90sec"),
            Ok(Command::Stats(StatsWindow::Last(90_000)))
        );
        assert_eq!(
            parse("stats 2hours"),
            Ok(Command::Stats(StatsWindow::Last(7_200_000)))
        );
        assert_eq!(
            parse("stats 1d"),
            Ok(Command::Stats(StatsWindow::Last(86_400_000)))
        );
        assert!(parse("stats 5ms").is_err());
        assert_eq!(
            parse("stats #deploy"),
            Ok(Command::Stats(StatsWindow::Markers(Between {
                from: "deploy".into(),
                to: None
            })))
        );
        assert_eq!(
            parse("stats #deploy..#verify"),
            Ok(Command::Stats(StatsWindow::Markers(Between {
                from: "deploy".into(),
                to: Some("verify".into())
            })))
        );
        assert!(parse("stats deploy").is_err(), "a marker is written with #");
        assert!(parse("stats #deploy..verify").is_err());
        assert!(parse("stats 5x").is_err(), "neither a window nor a name");
        assert_eq!(
            parse("mark"),
            Ok(Command::Marker {
                name: None,
                at: None
            })
        );
        assert_eq!(
            parse("marker rollout"),
            Ok(Command::Marker {
                name: Some("rollout".into()),
                at: None
            })
        );
        assert_eq!(
            parse("marker hot-fix_2 08:16"),
            Ok(Command::Marker {
                name: Some("hot-fix_2".into()),
                at: When::parse("08:16")
            })
        );
        assert_eq!(
            parse("marker 2026-10-03 08:16"),
            Ok(Command::Marker {
                name: None,
                at: When::parse("2026-10-03 08:16")
            })
        );
        assert_eq!(parse("marker clear"), Ok(Command::ClearMarker(None)));
        assert_eq!(
            parse("marker clear rollout"),
            Ok(Command::ClearMarker(Some("rollout".into())))
        );
        assert_eq!(
            parse("marker rollout clear"),
            Ok(Command::ClearMarker(Some("rollout".into())))
        );
        assert!(parse("marker rollout soon").is_err());
        assert!(parse("marker 1st").is_err(), "a name starts with a letter");
        assert_eq!(parse("markers"), Ok(Command::Markers));
        assert_eq!(
            parse("goto #rollout"),
            Ok(Command::GotoMarker("rollout".into()))
        );
        assert_eq!(
            parse("marker clear #rollout"),
            Ok(Command::ClearMarker(Some("rollout".into())))
        );
        assert!(parse("goto -23").is_err(), "a jump back needs a unit");
        assert_eq!(parse("/g   7"), Ok(Command::Goto(7)));
    }

    #[test]
    fn matching_narrows_down_by_prefix_and_alias() {
        let names = |prefix| -> Vec<&str> { matching(prefix).iter().map(|s| s.name()).collect() };
        assert_eq!(
            names(""),
            [
                "add",
                "edit",
                "close",
                "sources",
                "overview",
                "filter",
                "highlight",
                "goto",
                "top",
                "follow",
                "pause",
                "clear",
                "group",
                "merge",
                "sync",
                "offset",
                "stats",
                "markers",
                "marker",
                "write",
                "save",
                "load",
                "new",
                "reload",
                "help",
                "quit",
            ]
        );
        assert_eq!(names("f"), ["filter", "follow"]);
        assert_eq!(names("s"), ["sources", "sync", "stats", "save"]);
        assert_eq!(names("n"), ["new"]);
        assert_eq!(names("g"), ["goto", "group"]);
        assert_eq!(names("h"), ["highlight", "help"]);
        assert_eq!(names("hl"), ["highlight"]);
        assert_eq!(names("o"), ["overview", "offset"]);
        assert_eq!(names("m"), ["merge", "markers", "marker"]);
        assert_eq!(names("Q"), ["quit"]); // case-insensitive, matches the alias "q"
        assert_eq!(names("?"), ["help"]);
        assert!(names("zz").is_empty());
    }

    #[test]
    fn a_filter_can_leave_out_what_it_matches() {
        let exclude = |text: &str| match parse(text) {
            Ok(Command::Filter { spec, .. }) => (spec.exclude, spec.pattern),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            exclude("/filter -v healthcheck"),
            (true, "healthcheck".to_string())
        );
        assert_eq!(
            exclude("/filter !healthcheck"),
            (true, "healthcheck".to_string())
        );
        assert_eq!(
            exclude("/filter ! GET /health"),
            (true, "GET /health".to_string())
        );
        assert_eq!(exclude("/filter -a -v x"), (true, "x".to_string()));
        assert_eq!(exclude("/filter a!b"), (false, "a!b".to_string()));
        assert!(parse("/filter !").is_err(), "nothing left to leave out");
        assert!(parse("/highlight -v x").is_err());
    }

    #[test]
    fn filter_and_pause_take_the_all_option() {
        assert_eq!(
            parse("/filter -a -i boom"),
            Ok(Command::Filter {
                spec: FilterSpec {
                    pattern: "boom".into(),
                    regex: false,
                    ignore_case: true,
                    exclude: false,
                },
                all: true
            })
        );
        assert_eq!(parse("/pause"), Ok(Command::Pause { all: false }));
        assert_eq!(parse("/pause all"), Ok(Command::Pause { all: true }));
        assert_eq!(parse("/pause x"), Err(ParseError::Usage(":pause [all]")));
        // Every window is highlighted already, so the flag makes no sense there.
        assert!(parse("/highlight -a x").is_err());
    }

    #[test]
    fn goto_takes_a_line_number_or_a_time() {
        assert_eq!(parse("/goto 120"), Ok(Command::Goto(120)));
        assert_eq!(
            parse("/goto 08:16"),
            Ok(Command::GotoTime(When::parse("08:16").unwrap()))
        );
        assert_eq!(
            parse("/goto 2026-10-03 08:16:50"),
            Ok(Command::GotoTime(
                When::parse("2026-10-03 08:16:50").unwrap()
            ))
        );
        assert!(parse("/goto 25:99").is_err());
        assert!(parse("/goto").is_err());
    }

    #[test]
    fn write_takes_a_path_and_an_optional_force() {
        let write = |path: &str, force| {
            Ok(Command::Write {
                path: path.into(),
                force,
                between: None,
            })
        };
        assert_eq!(parse("/write out.log"), write("out.log", false));
        assert_eq!(
            parse("/w -f ~/my dir/out.log"),
            write("~/my dir/out.log", true)
        );
        assert_eq!(
            parse("/write"),
            Err(ParseError::Usage(":write [-f] [#from[..#to]] <file>"))
        );
        assert_eq!(
            parse("/write -f"),
            Err(ParseError::Usage(":write [-f] [#from[..#to]] <file>"))
        );
        assert_eq!(
            parse("/write -f #deploy..#verify deploy.txt"),
            Ok(Command::Write {
                path: "deploy.txt".into(),
                force: true,
                between: Some(Between {
                    from: "deploy".into(),
                    to: Some("verify".into())
                }),
            })
        );
        assert!(parse("/write #deploy").is_err(), "a file is still needed");
    }

    #[test]
    fn follow_takes_an_optional_all() {
        assert_eq!(parse("/follow"), Ok(Command::Follow { all: false }));
        assert_eq!(parse("/follow all"), Ok(Command::Follow { all: true }));
        assert_eq!(
            parse("/follow some"),
            Err(ParseError::Usage(":follow [all]"))
        );
    }

    #[test]
    fn parses_session_commands() {
        assert_eq!(parse("/save"), Ok(Command::Save(None)));
        assert_eq!(parse("/save work"), Ok(Command::Save(Some("work".into()))));
        assert_eq!(parse("/save a b"), Err(ParseError::Usage(":save [name]")));
        assert_eq!(parse("/load work"), Ok(Command::Load("work".into())));
        assert_eq!(parse("/load"), Err(ParseError::Usage(":load <name>")));
        // `takes_args` covers both required `<x>` and optional `[x]` arguments.
        let spec = |name: &str| SPECS.iter().find(|s| s.name() == name).unwrap();
        assert!(
            spec("save").takes_args() && spec("load").takes_args() && !spec("quit").takes_args()
        );
        assert!(
            spec("follow").takes_args() && spec("pause").takes_args(),
            "optional `[all]`"
        );
    }

    #[test]
    fn parses_highlight_and_reload() {
        let highlight = |pattern: Option<&str>, regex, ignore_case| {
            Ok(Command::Highlight {
                pattern: pattern.map(String::from),
                regex,
                ignore_case,
            })
        };
        assert_eq!(parse("/highlight"), highlight(None, false, false));
        assert_eq!(
            parse("/hl timeout"),
            highlight(Some("timeout"), false, false)
        );
        assert_eq!(
            parse("/highlight -r -i a|b"),
            highlight(Some("a|b"), true, true)
        );
        assert_eq!(parse("/reload"), Ok(Command::Reload));
        assert_eq!(parse("/reload now"), Err(ParseError::Usage(":reload")));
    }

    #[test]
    fn parses_merge_and_offset() {
        assert_eq!(parse("merge"), Ok(Command::Merge(vec![])));
        assert_eq!(
            parse("merge 1 api"),
            Ok(Command::Merge(vec!["1".into(), "api".into()]))
        );
        assert_eq!(parse("offset +2h"), Ok(Command::Offset(7_200_000)));
        assert_eq!(parse("offset -90s"), Ok(Command::Offset(-90_000)));
        assert!(matches!(parse("offset"), Err(ParseError::Usage(_))));
        assert!(matches!(parse("offset soon"), Err(ParseError::Usage(_))));
        // `:o` is still the alias of :overview.
        assert_eq!(parse("o"), Ok(Command::Overview));
    }

    #[test]
    fn parses_group() {
        assert_eq!(parse("/group"), Ok(Command::Group(None)));
        assert_eq!(parse("/group off"), Ok(Command::Group(Some("off".into()))));
        assert_eq!(
            parse(r"/group ^\d{4}-\d{2} "),
            Ok(Command::Group(Some(r"^\d{4}-\d{2}".into())))
        );
        // `/g` stays the alias of /goto.
        assert_eq!(parse("/g 7"), Ok(Command::Goto(7)));
    }

    #[test]
    fn parses_add_and_overview() {
        assert_eq!(
            parse("/add logs/a.log"),
            Ok(Command::Add("logs/a.log".into()))
        );
        assert_eq!(
            parse("/add my logs/a b.log"),
            Ok(Command::Add("my logs/a b.log".into()))
        );
        assert_eq!(parse("/add"), Err(ParseError::Usage(":add <source>")));
        assert_eq!(parse("/o"), Ok(Command::Overview));
    }

    #[test]
    fn parses_filter_flags_and_pattern() {
        let filter = |pattern: &str, regex, ignore_case| {
            Ok(Command::Filter {
                spec: FilterSpec {
                    pattern: pattern.into(),
                    regex,
                    ignore_case,
                    exclude: false,
                },
                all: false,
            })
        };
        assert_eq!(parse("/filter Error:"), filter("Error:", false, false));
        assert_eq!(
            parse("/filter -i -r err(or)?"),
            filter("err(or)?", true, true)
        );
        assert_eq!(
            parse("/filter Payment failed"),
            filter("Payment failed", false, false)
        );
        assert_eq!(
            parse("/filter"),
            Err(ParseError::Usage(":filter [-a] [-r] [-i] [-v] <text>"))
        );
        assert_eq!(
            parse("/filter -r"),
            Err(ParseError::Usage(":filter [-a] [-r] [-i] [-v] <text>"))
        );
    }

    #[test]
    fn reports_errors() {
        assert_eq!(parse("hello"), Err(ParseError::Unknown("hello".into())));
        assert_eq!(parse("/nope"), Err(ParseError::Unknown("nope".into())));
        assert_eq!(parse("/"), Err(ParseError::Unknown(String::new())));
        assert_eq!(
            parse("/goto"),
            Err(ParseError::Usage(":goto <line | time | -5m | #marker>"))
        );
        assert_eq!(
            parse("/goto 1st"),
            Err(ParseError::Usage(":goto <line | time | -5m | #marker>"))
        );
        assert_eq!(parse("/quit now"), Err(ParseError::Usage(":quit")));
    }
}
