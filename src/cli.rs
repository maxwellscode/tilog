//! Command line: program metadata and argument parsing.

use anyhow::{Result, bail};

// `env!` reads these from Cargo.toml *at compile time*, so they can never go out of date.
pub const NAME: &str = env!("CARGO_PKG_NAME");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The commit this was built from, if the build could tell (see `build.rs`).
pub const COMMIT: Option<&str> = option_env!("TILOG_COMMIT");
pub const DESCRIPTION: &str = env!("CARGO_PKG_DESCRIPTION");

/// `tilog 0.1.0 (954fbd1)`, for `--version` and the log for bug reports.
pub fn version() -> String {
    match COMMIT {
        Some(commit) => format!("{NAME} {VERSION} ({commit})"),
        None => format!("{NAME} {VERSION}"),
    }
}

#[derive(Debug, PartialEq)]
pub enum Cli {
    Run {
        session: Option<String>,
        /// `--continue`: start with what was open when tilog last quit.
        resume: bool,
        paths: Vec<String>,
        /// `--rotated N`: each of `paths` reads that many of its rotated files first.
        rotated: Option<u32>,
    },
    /// `--report SOURCE`: a summary of the whole log, printed instead of a screen.
    Report(ReportArgs),
    Help,
    Version,
    PrintConfig,
    PrintMan,
}

/// What `--report` reads and where it writes.
#[derive(Debug, Default, PartialEq)]
pub struct ReportArgs {
    /// A source as on the command line: a path, `ssh:...`, or a name from the config.
    pub source: String,
    /// `--rotated N`: also the N older files of a log rotated by logrotate.
    pub rotated: Option<u32>,
    /// `--since 7d`, `--until 2026-12-21`: the part of the log the report covers.
    pub since: Option<String>,
    pub until: Option<String>,
    /// `-o FILE`: write the report there instead of to the terminal.
    pub output: Option<String>,
}

/// The manual page, as it is in `man/tilog.1`.
pub const MAN_PAGE: &str = include_str!("../man/tilog.1");

pub fn usage() -> String {
    format!(
        "{NAME} v{VERSION}\n{DESCRIPTION}\n\n\
         USAGE:\n    {NAME} [OPTIONS] [SOURCE]...\n\n\
         SOURCE is a file, a name from the config, or:\n    \
         ssh:[user@]host:/path   docker:container   kube:[namespace/]pod[/container]   cmd:COMMAND\n    \
         ssh:[user@]host:docker:container   ssh:[user@]host:kube:[namespace/]pod[/container]\n    \
         ssh:[user@]host:cmd:COMMAND\n\n\
         Standard input is read when something is piped in (or with `-`):\n    \
         kubectl logs -f pod | {NAME}\n\n\
         OPTIONS:\n    \
         -s, --session <NAME>  Load a saved session (see :save inside {NAME})\n    \
         --continue            Start with what was open when {NAME} last quit\n    \
         -c, --command <CMD>   Follow the output of a command (same as cmd:CMD)\n    \
         --report <SOURCE>     Print a summary of the whole log: lines, warnings, errors by kind\n    \
         --rotated <N>         Read the N older rotated files first (app.log.1, .2.gz, ...)\n    \
         --since, --until <T>  With --report, only that part: 7d, 24h, 2026-12-14, 2026-12-14T06:00\n    \
         -o, --output <FILE>   With --report, write it to FILE\n    \
         -h, --help            Print this help\n    \
         -V, --version         Print the version\n    \
         --print-config        Print the built-in configuration (colors) as a starting point\n    \
         --print-man           Print the manual page (save it as tilog.1 in a man1 directory)\n\n\
         CONFIG:\n    ~/.config/tilog/config.toml  (try: {NAME} --print-config > that file)\n\n\
         ENVIRONMENT:\n    \
         NO_COLOR=1             No colors\n    \
         TILOG_LOG=FILE         Write what happens (connects, errors) to FILE, for bug reports"
    )
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Cli> {
    let mut session = None;
    let mut resume = false;
    let mut paths = Vec::new();
    let mut report = ReportArgs::default();
    let mut reporting = false;
    let mut args = args.into_iter();
    let value = |arg: &str, args: &mut dyn Iterator<Item = String>| match args.next() {
        Some(value) => Ok(value),
        None => Err(anyhow::anyhow!("{arg} needs a value")),
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Cli::Help),
            "-V" | "--version" => return Ok(Cli::Version),
            "--print-config" => return Ok(Cli::PrintConfig),
            "--print-man" => return Ok(Cli::PrintMan),
            "--continue" => resume = true,
            "--report" => {
                report.source = value(&arg, &mut args)?;
                reporting = true;
            }
            "--rotated" => {
                let count = value(&arg, &mut args)?;
                match count.parse() {
                    Ok(count) => report.rotated = Some(count),
                    Err(_) => bail!("--rotated needs a number of files, not {count}"),
                }
            }
            "--since" => report.since = Some(value(&arg, &mut args)?),
            "--until" => report.until = Some(value(&arg, &mut args)?),
            "-o" | "--output" => report.output = Some(value(&arg, &mut args)?),
            "-c" | "--command" => match args.next() {
                Some(command) => paths.push(format!("cmd:{command}")),
                None => bail!("{arg} needs a command"),
            },
            "-s" | "--session" => match args.next() {
                Some(name) => session = Some(name),
                None => bail!("{arg} needs a session name"),
            },
            // `--session=name` form.
            other if other.starts_with("--session=") => {
                session = Some(other["--session=".len()..].to_string());
            }
            other if other.starts_with('-') && other != "-" => {
                bail!("unknown option {other} (try --help)")
            }
            _ => paths.push(arg),
        }
    }
    if reporting {
        if resume || session.is_some() || !paths.is_empty() {
            bail!("--report reads one source and draws no screen: give it alone");
        }
        return Ok(Cli::Report(report));
    }
    let rotated = report.rotated.take();
    if report != ReportArgs::default() {
        bail!("--since, --until and -o go with --report SOURCE");
    }
    if resume && session.is_some() {
        bail!("--continue and --session both say what to start with: use one");
    }
    Ok(Cli::Run {
        session,
        resume,
        paths,
        rotated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Cli> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_paths_and_session() {
        assert_eq!(
            parse_strs(&["a.log", "-s", "work", "b.log"]).unwrap(),
            Cli::Run {
                session: Some("work".into()),
                resume: false,
                paths: vec!["a.log".into(), "b.log".into()],
                rotated: None
            }
        );
        assert_eq!(
            parse_strs(&["--session=prod"]).unwrap(),
            Cli::Run {
                session: Some("prod".into()),
                resume: false,
                paths: vec![],
                rotated: None
            }
        );
        assert_eq!(
            parse_strs(&[]).unwrap(),
            Cli::Run {
                session: None,
                resume: false,
                paths: vec![],
                rotated: None
            }
        );
    }

    #[test]
    fn continue_starts_from_the_last_state_and_not_with_a_session_too() {
        assert_eq!(
            parse_strs(&["--continue", "a.log"]).unwrap(),
            Cli::Run {
                session: None,
                resume: true,
                paths: vec!["a.log".into()],
                rotated: None
            }
        );
        assert!(parse_strs(&["--continue", "-s", "work"]).is_err());
    }

    #[test]
    fn commands_become_cmd_sources() {
        assert_eq!(
            parse_strs(&["-c", "journalctl -fu app", "ssh:h:/x", "a.log"]).unwrap(),
            Cli::Run {
                session: None,
                resume: false,
                paths: vec![
                    "cmd:journalctl -fu app".into(),
                    "ssh:h:/x".into(),
                    "a.log".into()
                ],
                rotated: None
            }
        );
        assert!(parse_strs(&["-c"]).is_err());
    }

    #[test]
    fn parses_flags_and_errors() {
        assert_eq!(parse_strs(&["-V"]).unwrap(), Cli::Version);
        assert_eq!(parse_strs(&["--print-config"]).unwrap(), Cli::PrintConfig);
        assert_eq!(parse_strs(&["--print-man"]).unwrap(), Cli::PrintMan);
        assert_eq!(parse_strs(&["x.log", "--help"]).unwrap(), Cli::Help);
        assert!(parse_strs(&["--session"]).is_err());
        assert!(parse_strs(&["--bogus"]).is_err());
    }

    #[test]
    fn a_report_takes_its_own_options() {
        assert_eq!(
            parse_strs(&[
                "--report",
                "prod",
                "--rotated",
                "7",
                "--since",
                "7d",
                "-o",
                "w.txt"
            ])
            .unwrap(),
            Cli::Report(ReportArgs {
                source: "prod".into(),
                rotated: Some(7),
                since: Some("7d".into()),
                until: None,
                output: Some("w.txt".into()),
            })
        );
        assert!(parse_strs(&["--report"]).is_err(), "it needs a source");
        assert!(parse_strs(&["--rotated", "x", "--report", "a"]).is_err());
        assert!(
            parse_strs(&["--since", "7d", "a.log"]).is_err(),
            "only with --report"
        );
        assert!(
            parse_strs(&["--report", "a.log", "b.log"]).is_err(),
            "one source"
        );
    }

    /// The manual page is written by hand, so this keeps it from falling behind the program.
    #[test]
    fn the_manual_page_matches_the_program() {
        let man = MAN_PAGE
            .replace("\\-", "-")
            .replace("\\fB", "")
            .replace("\\fI", "")
            .replace("\\fR", "");
        let title = MAN_PAGE.lines().next().unwrap();
        assert!(
            title.contains(&format!("tilog {VERSION}")),
            "the version in {title}"
        );

        for spec in crate::command::SPECS {
            assert!(
                man.contains(&format!(":{}", spec.name())),
                "no :{} in the man page",
                spec.name()
            );
        }
        let options = [
            "-s",
            "--session",
            "-c",
            "--command",
            "--print-config",
            "--print-man",
            "--continue",
            "--report",
            "--rotated",
            "--since",
            "--until",
            "--output",
        ];
        for option in options.iter().chain(&["-h", "--help", "-V", "--version"]) {
            assert!(man.contains(option), "no {option} in the man page");
            assert!(usage().contains(option), "no {option} in --help");
        }
        for source in [
            "ssh:",
            "docker:",
            "kube:",
            "cmd:",
            ".gz",
            "NO_COLOR",
            "TILOG_LOG",
            "~/.config/tilog",
        ] {
            assert!(man.contains(source), "no {source} in the man page");
        }
    }

    #[test]
    fn metadata_comes_from_cargo_toml() {
        assert_eq!(NAME, "tilog");
        assert!(!VERSION.is_empty() && !DESCRIPTION.is_empty());
        assert!(usage().starts_with(&format!("tilog v{VERSION}")));
    }
}
