//! Commands: turning text like `goto 120` (typed after `:`) into a [`Command`] value.
//!
//! This module only *parses*. It knows nothing about the UI or the app state. Applying a
//! command is the job of `App::execute`. To add a command:
//!   1. add a variant to [`Command`],
//!   2. add an entry to [`SPECS`] in `command/specs.rs` (the compiler then forces you to
//!      handle it in `execute`).

mod args;
mod specs;

use std::fmt;

pub use self::args::{Between, Moment, StatsWindow, stats_window};
pub use self::specs::SPECS;
use crate::filter::FilterSpec;
use crate::when::When;

/// Everything the user can ask for. An `enum` is "one of these variants", and a variant may
/// carry data (`Goto` carries a line number). Java enums can't vary their data per constant;
/// Rust enums can.
#[derive(Debug, PartialEq)]
pub enum Command {
    Help,
    Quit,
    /// Follow the newest line: the focused tile, or with `-a` every tile of every source.
    Follow {
        all: bool,
    },
    /// Stop following, where the view is: the focused tile, or with `-a` every tile of every source.
    Pause {
        all: bool,
    },
    Clear,
    /// Copy the marked entry to the clipboard (also `c`).
    Copy,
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
    /// `:search`, as `/` does: find the text in every tile and jump to it. `pattern: None`
    /// clears the search.
    Search {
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
    /// The box that lists the filter tiles of a source.
    Filters,
    Overview,
    /// `None` saves under the name of the session that is currently loaded.
    Save(Option<String>),
    Load(String),
    /// Close every source and start over (asking first if there are unsaved changes), in a
    /// session of the given name.
    New(Option<String>),
    /// How much log the tiles' lines make: all of them, the last ones, or those since the
    /// marker.
    Stats(StatsWindow),
    /// `:rotated 7`: the source reads that many of its log's rotated files first.
    Rotated(u32),
    /// `:report`: the report of `--report` for the source, written to a file.
    Report {
        window: StatsWindow,
        file: Option<String>,
    },
    /// `:errors`, `E`: the error entries by kind, in the same windows as `:stats`.
    Errors(StatsWindow),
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

impl Command {
    /// Is it about the lines of one source: does it show, count, search or save them? Typed in
    /// the sources box, it opens the highlighted source first. The others name their source,
    /// are about all of them, or do something to a source that doesn't have to be in view.
    pub fn is_about_lines(&self) -> bool {
        match self {
            Self::Follow { all } | Self::Pause { all } | Self::Filter { all, .. } => !all,
            Self::Search { pattern, .. } => pattern.is_some(),
            Self::Copy
            | Self::Goto(_)
            | Self::GotoTime(_)
            | Self::GotoBy(_)
            | Self::GotoMarker(_)
            | Self::Sync
            | Self::Stats(_)
            | Self::Errors(_)
            | Self::Markers
            | Self::Write { .. } => true,
            Self::Help
            | Self::Quit
            | Self::Clear
            | Self::Close(_)
            | Self::Group(_)
            | Self::Reload
            | Self::Merge(_)
            | Self::Offset(_)
            | Self::Add(_)
            | Self::Edit(_)
            | Self::Sources
            | Self::Filters
            | Self::Overview
            | Self::Save(_)
            | Self::Load(_)
            | Self::New(_)
            | Self::Rotated(_)
            | Self::Report { .. }
            | Self::Marker { .. }
            | Self::ClearMarker(_) => false,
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

/// What a command's arguments are: what Tab completes, and whether `#` lists the markers.
/// Every command says it, so a new one can't be forgotten in the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// Nothing that Tab completes.
    Nothing,
    /// A source to open: a path, `ssh:host:/path`, ... (`:add`, `:edit`).
    NewSource,
    /// A source that is open, by its name (`:close`).
    OpenSource,
    /// The name of a saved session (`:load`, `:save`).
    Session,
    /// A moment or a stretch of time, where `#marker` stands for a time (`:goto`, `:stats`).
    Time,
    /// A stretch of time, then a file (`:write`, `:report`).
    TimeThenFile,
    /// The name of a marker (`:marker clear #deploy`).
    Marker,
}

/// Describes one command. The single source of truth: parsing, `?`, the `:` menu, the manual
/// page and completion in the prompt all read this table.
pub struct Spec {
    /// First entry is the canonical name, the rest are aliases.
    names: &'static [&'static str],
    pub usage: &'static str,
    pub help: &'static str,
    /// What its arguments are, for completion in the prompt.
    pub takes: Takes,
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

    /// Whether a word starting with `#` is a marker here: `#` then lists them.
    pub fn takes_markers(&self) -> bool {
        matches!(
            self.takes,
            Takes::Time | Takes::TimeThenFile | Takes::Marker
        )
    }
}

/// The command called `name` (or one of its aliases), in any case.
pub fn find(name: &str) -> Option<&'static Spec> {
    let name = name.to_lowercase();
    SPECS
        .iter()
        .find(|spec| spec.names.contains(&name.as_str()))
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

    let spec = find(&name).ok_or_else(|| ParseError::Unknown(name.clone()))?;

    (spec.build)(&args).ok_or(ParseError::Usage(spec.usage))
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
        // Longer than any log is all of it, and nothing that overflows.
        for long in [
            "stats 99999d",
            "stats 99999999999d",
            "stats 9999999999999999h",
        ] {
            let all = StatsWindow::Last(crate::timestamp::LONGEST_MS);
            assert_eq!(parse(long), Ok(Command::Stats(all)));
        }
        assert!(parse("stats 5ms").is_err());
        assert_eq!(
            parse("stats #deploy"),
            Ok(Command::Stats(StatsWindow::Between(Between {
                from: Moment::Marker("deploy".into()),
                to: None
            })))
        );
        assert_eq!(
            parse("stats #deploy..#verify"),
            Ok(Command::Stats(StatsWindow::Between(Between {
                from: Moment::Marker("deploy".into()),
                to: Some(Moment::Marker("verify".into()))
            })))
        );
        assert_eq!(
            parse("errors #deploy.."),
            parse("errors #deploy"),
            "an open end is the same as none"
        );
        assert!(parse("stats ..").is_err());
        assert!(parse("stats deploy").is_err(), "a marker is written with #");
        assert!(parse("stats #deploy..verify").is_err());
        // A time stands where a marker could, on either side.
        let time = |text| Moment::Time(When::parse(text).unwrap());
        assert_eq!(
            parse("stats 08:10..08:40"),
            Ok(Command::Stats(StatsWindow::Between(Between {
                from: time("08:10"),
                to: Some(time("08:40"))
            })))
        );
        assert_eq!(
            parse("stats #deploy..2026-10-03T08:40"),
            Ok(Command::Stats(StatsWindow::Between(Between {
                from: Moment::Marker("deploy".into()),
                to: Some(time("2026-10-03 08:40"))
            })))
        );
        assert_eq!(
            parse("stats 08:10"),
            Ok(Command::Stats(StatsWindow::Between(Between {
                from: time("08:10"),
                to: None
            })))
        );
        assert_eq!(parse("stats 08:10.."), parse("stats 08:10"));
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
        assert!(
            parse("marker rollout clear").is_err(),
            "one way to say it: clear first"
        );
        assert!(parse("marker rollout soon").is_err());
        assert!(parse("marker 1st").is_err(), "a name starts with a letter");
        assert_eq!(parse("markers"), Ok(Command::Markers));
        assert_eq!(parse("copy"), Ok(Command::Copy));
        assert!(parse("copy all").is_err());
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
    fn the_commands_that_take_a_time_take_a_marker_and_say_so() {
        let timed: Vec<&Spec> = SPECS
            .iter()
            .filter(|spec| matches!(spec.takes, Takes::Time | Takes::TimeThenFile))
            .collect();
        for spec in &timed {
            let args: &[&str] = match spec.takes {
                Takes::Time => &["#deploy"],
                _ => &["#deploy..#verify", "phase.txt"],
            };
            assert!((spec.build)(args).is_some(), ":{} #deploy", spec.name());
        }
        // The help of :marker says where #name works: all of them, and only those.
        let marker = find("marker").unwrap().help;
        let named: Vec<&str> = SPECS
            .iter()
            .filter(|spec| {
                marker.contains(&format!(":{},", spec.name()))
                    || marker.contains(&format!(":{})", spec.name()))
            })
            .map(Spec::name)
            .collect();
        let expected: Vec<&str> = timed.iter().map(|spec| spec.name()).collect();
        assert_eq!(named, expected);
    }

    #[test]
    fn matching_narrows_down_by_prefix_and_alias() {
        let names = |prefix| -> Vec<&str> { matching(prefix).iter().map(|s| s.name()).collect() };
        assert_eq!(
            names(""),
            [
                "add", "edit", "rotated", "close", "sources", "overview", "filter", "filters",
                "search", "goto", "follow", "pause", "clear", "group", "marker", "markers",
                "stats", "errors", "sync", "offset", "merge", "copy", "write", "report", "save",
                "load", "new", "reload", "help", "quit",
            ]
        );
        assert_eq!(names("f"), ["filter", "filters", "follow"]);
        assert_eq!(names("s"), ["sources", "search", "stats", "sync", "save"]);
        assert_eq!(
            parse("report 7d week.txt"),
            Ok(Command::Report {
                window: StatsWindow::Last(7 * 86_400_000),
                file: Some("week.txt".into())
            })
        );
        assert_eq!(
            parse("report week.txt"),
            Ok(Command::Report {
                window: StatsWindow::All,
                file: Some("week.txt".into())
            }),
            "a word that is no window is the file"
        );
        assert_eq!(names("n"), ["new"]);
        assert_eq!(names("g"), ["goto", "group"]);
        assert_eq!(
            names("h"),
            ["search", "help"],
            "highlight is search's old name"
        );
        assert_eq!(names("hl"), ["search"]);
        assert_eq!(names("o"), ["overview", "offset"]);
        assert_eq!(names("m"), ["marker", "markers", "merge"]);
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
                    errors: false,
                },
                all: true
            })
        );
        assert_eq!(parse("/pause"), Ok(Command::Pause { all: false }));
        assert_eq!(parse("/pause -a"), Ok(Command::Pause { all: true }));
        assert_eq!(parse("/pause x"), Err(ParseError::Usage(":pause [-a]")));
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
            Err(ParseError::Usage(":write [-f] [from[..to]] <file>"))
        );
        assert_eq!(
            parse("/write -f"),
            Err(ParseError::Usage(":write [-f] [from[..to]] <file>"))
        );
        assert_eq!(
            parse("/write -f #deploy..#verify deploy.txt"),
            Ok(Command::Write {
                path: "deploy.txt".into(),
                force: true,
                between: Some(Between {
                    from: Moment::Marker("deploy".into()),
                    to: Some(Moment::Marker("verify".into()))
                }),
            })
        );
        assert!(parse("/write #deploy").is_err(), "a file is still needed");
        assert_eq!(
            parse("/write 08:10..08:40 out.txt"),
            Ok(Command::Write {
                path: "out.txt".into(),
                force: false,
                between: Some(Between {
                    from: Moment::Time(When::parse("08:10").unwrap()),
                    to: Some(Moment::Time(When::parse("08:40").unwrap()))
                }),
            })
        );
        assert_eq!(
            parse("/write 08:10"),
            write("08:10", false),
            "alone, a time is a file"
        );
    }

    #[test]
    fn follow_takes_an_optional_all() {
        assert_eq!(parse("/follow"), Ok(Command::Follow { all: false }));
        assert_eq!(parse("/follow -a"), Ok(Command::Follow { all: true }));
        assert_eq!(
            parse("/follow some"),
            Err(ParseError::Usage(":follow [-a]"))
        );
    }

    #[test]
    fn parses_session_commands() {
        assert_eq!(parse("/save"), Ok(Command::Save(None)));
        assert_eq!(parse("/save work"), Ok(Command::Save(Some("work".into()))));
        assert_eq!(
            parse("/save a b"),
            Err(ParseError::Usage(":save [name | file]"))
        );
        assert_eq!(parse("/load work"), Ok(Command::Load("work".into())));
        assert_eq!(
            parse("/load"),
            Err(ParseError::Usage(":load <name | file>"))
        );
        // `takes_args` covers both required `<x>` and optional `[x]` arguments.
        let spec = |name: &str| SPECS.iter().find(|s| s.name() == name).unwrap();
        assert!(
            spec("save").takes_args() && spec("load").takes_args() && !spec("quit").takes_args()
        );
        assert!(
            spec("follow").takes_args() && spec("pause").takes_args(),
            "optional `[-a]`"
        );
    }

    #[test]
    fn parses_search_and_reload() {
        let highlight = |pattern: Option<&str>, regex, ignore_case| {
            Ok(Command::Search {
                pattern: pattern.map(String::from),
                regex,
                ignore_case,
            })
        };
        assert_eq!(parse("/search"), highlight(None, false, true));
        // Smart case: lowercase ignores case, a capital letter makes it count, -i ignores it.
        assert_eq!(
            parse("/search order-4711"),
            highlight(Some("order-4711"), false, true)
        );
        assert_eq!(
            parse("/search Order"),
            highlight(Some("Order"), false, false)
        );
        assert_eq!(
            parse("/search -i Order"),
            highlight(Some("Order"), false, true)
        );
        // The old name still works.
        assert_eq!(parse("/highlight"), highlight(None, false, true));
        assert_eq!(
            parse("/hl timeout"),
            highlight(Some("timeout"), false, true)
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
                    errors: false,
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
        // Smart case, as for a search: lowercase finds WARN and Warn too.
        assert_eq!(parse("/filter warn"), filter("warn", false, true));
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
