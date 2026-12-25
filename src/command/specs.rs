//! The table of commands: every command's names, usage, help, what its argument is and how
//! its arguments become a [`Command`]. Parsing, the `:` menu, `?`, the manual page and Tab
//! completion all read it, so a command is described once, here.

use super::args::{between, ignores_case, marker_name, marker_ref, split_flags};
use super::{Command, Spec, StatsWindow, Takes, stats_window};
use crate::filter::FilterSpec;
use crate::merge;
use crate::when::When;

/// In the order the `:` menu, `?` and the manual page list them: by topic, and within a
/// topic the most used first, so a typed prefix offers that one first.
pub static SPECS: &[Spec] = &[
    // Sources.
    Spec {
        names: &["add", "a"],
        usage: ":add <source>",
        help: "add a source. e.g. ssh:web1:/var/log/app.log · kube:prod/api-0",
        takes: Takes::NewSource,
        // Rejoined with single spaces, so a path with spaces still works.
        build: |args| (!args.is_empty()).then(|| Command::Add(args.join(" "))),
    },
    Spec {
        names: &["edit", "e"],
        usage: ":edit <source>",
        help: "change a source's path, or the tabs a merged timeline is made of; its filters stay. e.g. kube:prod/api-7f9c2 · 1 2 4",
        takes: Takes::NewSource,
        build: |args| (!args.is_empty()).then(|| Command::Edit(args.join(" "))),
    },
    Spec {
        names: &["rotated"],
        usage: ":rotated [n]",
        help: "read the n older files of a rotated log first, then follow it: 7 if not given, 0 for the log alone. e.g. 1 · 7 · 0",
        takes: Takes::Nothing,
        build: |args| match args {
            [] => Some(Command::Rotated(7)),
            [count] => count.parse().ok().map(Command::Rotated),
            _ => None,
        },
    },
    Spec {
        names: &["close"],
        usage: ":close [source | filters]",
        help: "close the focused tile, a source, or all filter tiles. e.g. 2 · api.log · filters",
        takes: Takes::OpenSource,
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
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Sources),
    },
    Spec {
        names: &["overview", "o"],
        usage: ":overview",
        help: "back to all sources (0)",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Overview),
    },
    // Looking at a log.
    Spec {
        names: &["filter"],
        usage: ":filter [-a] [-r] [-i] [-v] <text>",
        help: "open a tile of matches (&): -a on every source, -v without them. e.g. error · -v healthz · -a ERROR",
        takes: Takes::Nothing,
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
                    ignore_case: ignores_case(flags.ignore_case, &pattern),
                    pattern,
                    regex: flags.regex,
                    exclude: exclude || flags.exclude,
                    errors: false,
                },
                all: flags.all,
            })
        },
    },
    Spec {
        names: &["filters"],
        usage: ":filters",
        help: "list the source's filter tiles, to focus, add, change, close or move one (f in S)",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Filters),
    },
    Spec {
        names: &["search", "highlight", "hl"],
        usage: ":search [-r] [-i] [text]",
        help: "jump to text in this tile and mark it in all (/); none clears it. e.g. order-4711 · -r 5\\d\\d",
        takes: Takes::Nothing,
        build: |args| {
            let (flags, rest) = split_flags(args);
            let pattern = (!rest.is_empty()).then(|| rest.join(" "));
            // A search is in every tile already (`-a`), and marks what is there, not what is
            // not (`-v`): those two are a filter's.
            (!flags.all && !flags.exclude).then(|| Command::Search {
                ignore_case: ignores_case(flags.ignore_case, pattern.as_deref().unwrap_or("")),
                pattern,
                regex: flags.regex,
            })
        },
    },
    Spec {
        names: &["goto", "g"],
        usage: ":goto <line | time | -5m | #marker>",
        help: "jump to a line, a time or a marker. e.g. 1200 · 08:16 · -5m · +30s · #deploy",
        takes: Takes::Time,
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
        names: &["follow", "f"],
        usage: ":follow [-a]",
        help: "follow the newest line (-a: every tile of every source)",
        takes: Takes::Nothing,
        build: |args| match args {
            [] => Some(Command::Follow { all: false }),
            ["-a"] => Some(Command::Follow { all: true }),
            _ => None,
        },
    },
    Spec {
        names: &["pause", "p"],
        usage: ":pause [-a]",
        help: "stop following here (-a: every tile of every source)",
        takes: Takes::Nothing,
        build: |args| match args {
            [] => Some(Command::Pause { all: false }),
            ["-a"] => Some(Command::Pause { all: true }),
            _ => None,
        },
    },
    Spec {
        names: &["clear"],
        usage: ":clear",
        help: "hide what is shown, so only new lines appear",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Clear),
    },
    Spec {
        names: &["group"],
        usage: ":group [auto | off | regex]",
        help: "how lines join into entries (stack traces): auto, off, or a regex for the first line. e.g. ^\\d{4}-",
        takes: Takes::Nothing,
        build: |args| Some(Command::Group((!args.is_empty()).then(|| args.join(" ")))),
    },
    // Time: when things happened, and several sources side by side in time.
    Spec {
        names: &["marker", "mark"],
        usage: ":marker [name] [time] | clear [name]",
        help: "set a moment to count from, now or at a time (then #name in :goto, :stats, :errors, :write, :report). e.g. deploy · deploy 08:16 · clear deploy · clear",
        takes: Takes::Marker,
        build: |args| match args {
            [] => Some(Command::Marker {
                name: None,
                at: None,
            }),
            ["clear"] => Some(Command::ClearMarker(None)),
            ["clear", name] => marker_name(name.strip_prefix('#').unwrap_or(name))
                .map(|name| Command::ClearMarker(Some(name))),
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
    Spec {
        names: &["markers"],
        usage: ":markers",
        help: "list the markers: jump to one, add one, :stats from one, remove them",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Markers),
    },
    Spec {
        names: &["stats"],
        usage: ":stats [30min | from[..to]]",
        help: "count lines, errors and bytes per tile: all, the last ones, or from a time or #marker (Ctrl+G). e.g. 30min · #deploy..#verify · 08:10..08:40",
        takes: Takes::Time,
        build: |args| match args {
            [] => Some(Command::Stats(StatsWindow::All)),
            [word] => match stats_window(word) {
                Some(ms) => Some(Command::Stats(StatsWindow::Last(ms))),
                None => between(word).map(|between| Command::Stats(StatsWindow::Between(between))),
            },
            _ => None,
        },
    },
    Spec {
        names: &["errors"],
        usage: ":errors [24h | from[..to]]",
        help: "list the errors by kind, most frequent first: all, the last ones, or from a time or #marker (E). e.g. 24h · #deploy..",
        takes: Takes::Time,
        build: |args| match args {
            [] => Some(Command::Errors(StatsWindow::All)),
            [word] => match stats_window(word) {
                Some(ms) => Some(Command::Errors(StatsWindow::Last(ms))),
                None => between(word).map(|between| Command::Errors(StatsWindow::Between(between))),
            },
            _ => None,
        },
    },
    Spec {
        names: &["sync"],
        usage: ":sync",
        help: "show the moment of the marked line in every source. e.g. after ] · n · :goto",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Sync),
    },
    Spec {
        names: &["offset"],
        usage: ":offset <+2h | -90s | 0>",
        help: "shift this source's clock for markers, :sync and :merge; 0 takes it away. e.g. +2h · -90s · 0",
        takes: Takes::Nothing,
        build: |args| match args {
            [amount] => merge::parse_offset(amount).ok().map(Command::Offset),
            _ => None,
        },
    },
    Spec {
        names: &["merge"],
        usage: ":merge [source...]",
        help: "merge into one timeline (none: all). e.g. 1 3 · api web",
        takes: Takes::Nothing,
        build: |args| {
            Some(Command::Merge(
                args.iter().map(|word| (*word).to_string()).collect(),
            ))
        },
    },
    // Keeping what you found.
    Spec {
        names: &["copy"],
        usage: ":copy",
        help: "copy the marked line with its stack trace (c)",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Copy),
    },
    Spec {
        names: &["write", "w"],
        usage: ":write [-f] [from[..to]] <file>",
        help: "save the tile's lines, or those from a time or #marker. e.g. errors.txt · #deploy..#verify deploy.txt · 08:10..08:40 out.txt",
        takes: Takes::TimeThenFile,
        // Rejoined with single spaces, so a path with spaces still works.
        build: |args| {
            let (force, rest) = match args {
                ["-f", rest @ ..] => (true, rest),
                rest => (false, rest),
            };
            let (between, rest) = match rest {
                // A marker is never a file; a time is only one when nothing follows it.
                [first, rest @ ..] if first.starts_with('#') => (Some(between(first)?), rest),
                [first, rest @ ..] if !rest.is_empty() && between(first).is_some() => {
                    (between(first), rest)
                }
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
        names: &["report"],
        usage: ":report [7d | from[..to]] [file]",
        help: "write a report of the whole log, rotated files too: lines, warnings, errors by kind. e.g. 7d · #deploy.. · 7d week.txt",
        takes: Takes::TimeThenFile,
        build: |args| {
            let window = |word: &str| match stats_window(word) {
                Some(ms) => Some(StatsWindow::Last(ms)),
                None => between(word).map(StatsWindow::Between),
            };
            let (window, file) = match args {
                [] => (StatsWindow::All, None),
                [word] => match window(word) {
                    Some(window) => (window, None),
                    None => (StatsWindow::All, Some(word.to_string())),
                },
                [word, file] => (window(word)?, Some(file.to_string())),
                _ => return None,
            };
            Some(Command::Report { window, file })
        },
    },
    Spec {
        names: &["save"],
        usage: ":save [name | file]",
        help: "save the session (none: the loaded one); a path saves it there, to share it. e.g. deploy · ops/deploy-watch.toml",
        takes: Takes::Session,
        build: |args| match args {
            [] => Some(Command::Save(None)),
            [name] => Some(Command::Save(Some((*name).to_string()))),
            _ => None,
        },
    },
    Spec {
        names: &["load"],
        usage: ":load <name | file>",
        help: "load a session (Tab lists them), or a session file. e.g. deploy · ops/deploy-watch.toml",
        takes: Takes::Session,
        build: |args| match args {
            [name] => Some(Command::Load((*name).to_string())),
            _ => None,
        },
    },
    Spec {
        names: &["new"],
        usage: ":new [name]",
        help: "close everything and start a new session, named if a name is given: :save then keeps it under that name (asks to save the current one first). e.g. deploy-0322",
        takes: Takes::Nothing,
        build: |args| match args {
            [] => Some(Command::New(None)),
            [name] => Some(Command::New(Some((*name).to_string()))),
            _ => None,
        },
    },
    // tilog itself.
    Spec {
        names: &["reload"],
        usage: ":reload",
        help: "read config.toml again",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Reload),
    },
    Spec {
        names: &["help", "h", "?"],
        usage: ":help",
        help: "show all keys and commands (?)",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Help),
    },
    Spec {
        names: &["quit", "q", "exit"],
        usage: ":quit",
        help: "quit tilog",
        takes: Takes::Nothing,
        build: |args| args.is_empty().then_some(Command::Quit),
    },
];
