//! `--report` and `:report`: a summary of a whole log for the weekly look at what went wrong,
//! the rotated files included. One pass from the oldest line to the newest that keeps only
//! counts and kinds of errors (see `kinds`), never the lines, so it is complete however big
//! the log is, and costs little memory.
//!
//! ```text
//! tilog report · ssh:prod:/var/log/app.log + 7 rotated
//! 2026-12-14 06:25:01 to 2026-12-21 06:24:58
//! 1,284,113 lines · 412 errors in 9 kinds · 2,903 warnings
//!
//! count  first                last                 kind
//!   301  2026-12-14 08:16:51  2026-12-21 05:02:13  PaymentService: Payment failed for order # · ...
//! ```

use std::io::{BufRead, IsTerminal, Read};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::cli::ReportArgs;
use crate::command::stats_window;
use crate::config;
use crate::kinds::{ErrorSummary, Stamp, Tally, is_detail, stamp_of};
use crate::line::{CappedLine, printable};
use crate::number::{count, thousands};
use crate::severity::{self, Level};
use crate::spec::{self, SourceSpec};
use crate::timestamp;
use crate::when::When;

/// Which lines a report covers, in milliseconds since 1970: from (including) and to (not).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Span {
    pub from: Option<i64>,
    pub to: Option<i64>,
}

impl Span {
    fn holds(&self, time: i64) -> bool {
        self.from.is_none_or(|from| time >= from) && self.to.is_none_or(|to| time < to)
    }
}

/// What a report found.
#[derive(Debug, Default)]
pub struct Report {
    /// What was read: `ssh:prod:/var/log/app.log + 7 rotated`.
    pub what: String,
    pub span: Span,
    /// Lines of the entries inside the span, and the entries that were warnings.
    pub lines: u64,
    pub warnings: u64,
    /// The first and the last time inside the span, as written in the log.
    pub first: Option<Stamp>,
    pub last: Option<Stamp>,
    pub errors: ErrorSummary,
}

/// An entry being read: its first line, its time, and what is below it so far.
struct Pending {
    line: String,
    time: i64,
    detail: Option<String>,
    lines: u64,
}

/// Takes the lines of a log in order, from the oldest, and counts them into a `Report`.
pub struct Collector {
    report: Report,
    tally: Tally,
    /// The errors and warnings above the first time. Each line is an entry of its own there, which
    /// is all there is in a log without times.
    untimed: Tally,
    untimed_warnings: u64,
    /// A line had a time.
    timed: bool,
    pending: Option<Pending>,
    /// The first line of the newest entry inside the span: its time is stamped at the end,
    /// not for every entry on the way.
    last_line: String,
    /// A line buffer to use again, so that a long log is read without an allocation per entry.
    spare: String,
    now: i64,
}

impl Collector {
    pub fn new(what: String, span: Span) -> Self {
        Self {
            report: Report {
                what,
                span,
                ..Report::default()
            },
            tally: Tally::default(),
            untimed: Tally::default(),
            untimed_warnings: 0,
            timed: false,
            pending: None,
            last_line: String::new(),
            spare: String::new(),
            now: timestamp::now_ms(),
        }
    }

    /// The next line of the log.
    pub fn line(&mut self, line: &str) {
        match timestamp::parse(line, self.now) {
            Some(time) => {
                self.timed = true;
                self.flush();
                let mut buffer = std::mem::take(&mut self.spare);
                buffer.clear();
                buffer.push_str(line);
                self.pending = Some(Pending {
                    line: buffer,
                    time,
                    detail: None,
                    lines: 1,
                });
            }
            None => match self.pending.as_mut() {
                Some(pending) => {
                    pending.lines += 1;
                    if pending.detail.is_none() && is_detail(line) {
                        pending.detail = Some(line.to_string());
                    }
                }
                // Above the first time: part of an entry whose start isn't in the log. It counts
                // only when the report starts at the beginning.
                None if self.report.span.from.is_none() => {
                    self.report.lines += 1;
                    if !self.timed {
                        match severity::level(line) {
                            Some(Level::Error) => self.untimed.add(line, None, None, false),
                            Some(Level::Warning) => self.untimed_warnings += 1,
                            None => {}
                        }
                    }
                }
                None => {}
            },
        }
    }

    /// The entry read so far is complete: count it if it is inside the span.
    fn flush(&mut self) {
        let Some(entry) = self.pending.take() else {
            return;
        };
        if !self.report.span.holds(entry.time) {
            return;
        }
        let report = &mut self.report;
        report.lines += entry.lines;
        report.first.get_or_insert_with(|| stamp_of(&entry.line));
        match severity::level(&entry.line) {
            Some(Level::Error) => {
                self.tally
                    .add(&entry.line, entry.detail.as_deref(), entry.time, false);
            }
            Some(Level::Warning) => report.warnings += 1,
            None => {}
        }
        self.spare = std::mem::replace(&mut self.last_line, entry.line);
    }

    pub fn finish(mut self) -> Report {
        self.flush();
        if self.report.first.is_some() {
            self.report.last = Some(stamp_of(&self.last_line));
        }
        let whole = self.report.span.from.is_none() && self.report.span.to.is_none();
        if !self.timed && whole {
            self.report.errors = self.untimed.finish();
            self.report.warnings = self.untimed_warnings;
            return self.report;
        }
        self.report.errors = self.tally.finish();
        self.report
    }
}

impl Report {
    /// The report as text, for the terminal or a file, without control characters from the log.
    pub fn text(&self) -> String {
        let stamp = |stamp: &Stamp| format!("{} {}", stamp.date, stamp.clock).trim().to_string();
        let mut out = format!("tilog report · {}\n", printable(&self.what));
        match (&self.first, &self.last) {
            (Some(first), Some(last)) => {
                out += &format!("{} to {}\n", stamp(first), stamp(last));
            }
            _ => out += "no lines with a time in the span\n",
        }
        let kinds = self.errors.kinds.len() + usize::from(self.errors.others > 0);
        out += &format!(
            "{} · {} in {} · {}\n",
            count(self.lines, "line", "lines"),
            count(self.errors.entries(), "error", "errors"),
            count(kinds as u64, "kind", "kinds"),
            count(self.warnings, "warning", "warnings"),
        );
        if self.errors.kinds.is_empty() {
            return out;
        }
        let rows: Vec<[String; 4]> = self
            .errors
            .kinds
            .iter()
            .map(|kind| {
                [
                    thousands(kind.count),
                    stamp(&kind.first),
                    stamp(&kind.last),
                    printable(&kind.message),
                ]
            })
            .collect();
        let width = |column: usize, header: &str| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .chain([header.len()])
                .max()
                .unwrap_or(0)
        };
        let (count_w, first_w, last_w) = (width(0, "count"), width(1, "first"), width(2, "last"));
        out += &format!(
            "\n{:>count_w$}  {:<first_w$}  {:<last_w$}  kind\n",
            "count", "first", "last"
        );
        for [count, first, last, kind] in &rows {
            out += &format!("{count:>count_w$}  {first:<first_w$}  {last:<last_w$}  {kind}\n");
        }
        if self.errors.others > 0 {
            out += &format!(
                "{:>count_w$}  of other kinds\n",
                thousands(self.errors.others)
            );
        }
        out
    }
}

/// `tilog --report SOURCE`: reads it and prints the report, or writes it to `-o FILE`. While
/// it reads, the terminal says how far it got.
pub fn from_command_line(args: &ReportArgs) -> Result<()> {
    let config = config::load().context("config")?;
    let named = config
        .sources
        .iter()
        .find(|named| named.name == args.source);
    let text = named.map_or(args.source.as_str(), |named| named.spec.as_str());
    let spec = SourceSpec::parse(text)?;
    let rotated = args
        .rotated
        .unwrap_or_else(|| named.map_or(0, |named| named.rotated));
    let now = timestamp::now_ms();
    let moment = |text: &Option<String>, option: &str| -> Result<Option<i64>> {
        text.as_deref()
            .map(|text| match (stats_window(text), When::parse(text)) {
                (Some(ms), _) => Ok(now - ms),
                (None, Some(when)) => Ok(when.resolve(now)),
                (None, None) => bail!(
                    "{option} needs a time: 7d, 24h, 2026-12-14 or 2026-12-14T06:00, not {text}"
                ),
            })
            .transpose()
    };
    let span = Span {
        from: moment(&args.since, "--since")?,
        to: moment(&args.until, "--until")?,
    };
    let terminal = std::io::stderr().is_terminal();
    let report = run(&spec, rotated, span, true, |read| {
        if terminal {
            eprint!("\rread {} lines", thousands(read));
        }
    });
    if terminal {
        eprint!("\r\x1b[K");
    }
    let report = report?;
    match &args.output {
        Some(path) => {
            std::fs::write(path, report.text()).with_context(|| format!("can't write {path}"))?;
            let errors = report.errors.entries();
            eprintln!(
                "wrote {path} ({}, {})",
                count(errors, "error", "errors"),
                count(report.lines, "line", "lines"),
            );
        }
        None => print!("{}", report.text()),
    }
    Ok(())
}

/// What a report says it read: the source, and how many rotated files.
pub fn describe(spec: &SourceSpec, rotated: u32) -> String {
    match rotated {
        0 => spec.describe(),
        n => format!("{} + {n} rotated", spec.describe()),
    }
}

/// Reads the whole of `spec` (and its `rotated` older files) into a report. `progress` is told
/// how many lines were read, now and then. With `terminal`, the command may use the terminal
/// (ssh asks for a password there); without, it runs out of sight, as under the screen.
pub fn run(
    spec: &SourceSpec,
    rotated: u32,
    span: Span,
    terminal: bool,
    mut progress: impl FnMut(u64),
) -> Result<Report> {
    let mut collector = Collector::new(describe(spec, rotated), span);
    let mut read = 0u64;
    let mut each = |mut reader: &mut dyn BufRead| -> Result<()> {
        let mut line = CappedLine::new();
        loop {
            line.clear();
            if line.read_from(&mut reader).context("reading the log")? == 0 {
                return Ok(());
            }
            collector.line(&crate::line::as_text(&line.text()));
            read += 1;
            if read.is_multiple_of(200_000) {
                progress(read);
            }
        }
    };
    match spec {
        SourceSpec::File(path) if rotated == 0 => {
            let file = std::fs::File::open(path).with_context(|| format!("can't open {path}"))?;
            each(&mut crate::line::reader(file))?;
        }
        SourceSpec::File(path) => {
            let then = format!("cat -- {}", spec::shell_quote(path));
            let script = spec::rotated_script(path, rotated, &then);
            read_command(&["sh".into(), "-c".into(), script], terminal, &mut each)?;
        }
        SourceSpec::Command(command) => match command.read_all_argv(rotated, terminal) {
            Some(argv) => read_command(&argv, terminal, &mut each)?,
            None => bail!("a report reads files, ssh, docker and kube sources, not cmd:"),
        },
        SourceSpec::Stdin | SourceSpec::Pipe(_) => {
            bail!("a report needs a file or a source to read, not a pipe")
        }
        SourceSpec::Merged => bail!("a report reads one source"),
    }
    progress(read);
    Ok(collector.finish())
}

/// Runs `argv` and hands its output to `each`. On a `terminal` its errors go there (ssh's
/// password question too); otherwise the last of them says why it failed.
fn read_command(
    argv: &[String],
    terminal: bool,
    each: &mut dyn FnMut(&mut dyn BufRead) -> Result<()>,
) -> Result<()> {
    let (stdin, stderr) = if terminal {
        (Stdio::inherit(), Stdio::inherit())
    } else {
        (Stdio::null(), Stdio::piped())
    };
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .with_context(|| format!("can't run {}", argv[0]))?;
    // Read on a thread of its own, so a command that writes much there doesn't stall.
    let errors = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        })
    });
    let stdout: Box<dyn Read> = Box::new(child.stdout.take().context("no output")?);
    let result = each(&mut crate::line::reader(stdout));
    let status = child.wait().context("waiting for the command")?;
    let errors = errors
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    result?;
    if !status.success() {
        match errors.lines().rev().find(|line| !line.trim().is_empty()) {
            Some(why) => bail!("{}: {}", argv[0], why.trim()),
            None => bail!("{} ended with {status}", argv[0]),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report_of(lines: &[&str], span: Span) -> Report {
        let mut collector = Collector::new("app.log".to_string(), span);
        for line in lines {
            collector.line(line);
        }
        collector.finish()
    }

    const LOG: &[&str] = &[
        "2026-12-14 08:00:00 INFO started",
        "2026-12-14 08:16:51 ERROR PaymentService: Payment failed for order 10501",
        "    java.net.SocketTimeoutException: Read timed out",
        "        at com.example.GatewayClient.post(GatewayClient.java:42)",
        "2026-12-15 09:00:00 WARN slow 2300ms",
        "2026-12-20 05:02:13 ERROR PaymentService: Payment failed for order 10999",
        "    java.net.SocketTimeoutException: Read timed out",
        "2026-12-21 06:00:00 ERROR db: pool exhausted after 30s",
    ];

    #[test]
    fn a_log_without_times_has_an_entry_per_line() {
        let untimed = [
            "starting",
            "ERROR job 1 failed",
            "WARN slow",
            "ERROR job 2 failed",
        ];
        let report = report_of(&untimed, Span::default());
        assert_eq!((report.lines, report.warnings), (4, 1));
        assert_eq!(report.errors.kinds[0].message, "job # failed");
        assert_eq!(report.errors.entries(), 2);
        // Above the first time of a log that has some, they are the end of an entry that is gone.
        let cut = [&untimed[..], LOG].concat();
        let report = report_of(&cut, Span::default());
        assert_eq!((report.errors.entries(), report.warnings), (3, 1));
    }

    #[test]
    fn a_report_counts_kinds_from_the_oldest_line_on() {
        let report = report_of(LOG, Span::default());
        assert_eq!((report.lines, report.warnings), (8, 1));
        let first = &report.errors.kinds[0];
        assert_eq!(first.count, 2);
        assert_eq!(
            (first.first.clock.as_str(), first.last.clock.as_str()),
            ("08:16:51", "05:02:13"),
            "read forward: the first is the oldest"
        );
        assert_eq!(report.errors.entries(), 3);
        assert_eq!(
            report.text(),
            "tilog report · app.log\n\
             2026-12-14 08:00:00 to 2026-12-21 06:00:00\n\
             8 lines · 3 errors in 2 kinds · 1 warning\n\
             \n\
             count  first                last                 kind\n    \
                 2  2026-12-14 08:16:51  2026-12-20 05:02:13  PaymentService: Payment failed for order # · java.net.SocketTimeoutException: Read timed out\n    \
                 1  2026-12-21 06:00:00  2026-12-21 06:00:00  db: pool exhausted after #\n"
        );
    }

    #[test]
    fn a_report_passes_no_control_characters_to_the_terminal() {
        let line = "2026-12-14 08:00:00 ERROR bell\u{7} back\u{8} csi\u{9b}31m cr\rover";
        let text = report_of(&[line], Span::default()).text();
        assert!(text.contains("bell· back· csi·"), "{text}");
        assert!(!text.contains(|c: char| c.is_control() && c != '\n'));
    }

    #[test]
    fn a_span_leaves_out_the_entries_outside_it() {
        let from = timestamp::parse("2026-12-15 00:00:00", 0);
        let report = report_of(LOG, Span { from, to: None });
        assert_eq!(report.errors.entries(), 2);
        assert_eq!(
            report.lines, 4,
            "the warning, and two errors with their lines"
        );
        assert_eq!(report.first.unwrap().date, "2026-12-15");
    }

    #[test]
    fn a_log_without_errors_says_so_in_one_line() {
        let report = report_of(&["2026-12-14 08:00:00 INFO started"], Span::default());
        assert_eq!(
            report.text(),
            "tilog report · app.log\n\
             2026-12-14 08:00:00 to 2026-12-14 08:00:00\n\
             1 line · 0 errors in 0 kinds · 0 warnings\n"
        );
    }

    #[test]
    fn rotated_files_are_read_oldest_first() {
        let dir = std::env::temp_dir().join(format!("tilog-report-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.log");
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        write("app.log.2", "2026-12-14 08:00:00 ERROR a: old one\n");
        let gzip = std::process::Command::new("gzip")
            .arg("-f")
            .arg(dir.join("app.log.2"))
            .status()
            .unwrap();
        assert!(gzip.success());
        write("app.log.1", "2026-12-15 08:00:00 ERROR a: old one\n");
        write("app.log", "2026-12-16 08:00:00 ERROR a: old one\n");
        let spec = SourceSpec::File(path.to_string_lossy().into_owned());
        let report = run(&spec, 3, Span::default(), false, |_| {}).unwrap();
        let kind = &report.errors.kinds[0];
        assert_eq!(kind.count, 3, "the .gz, the plain one and the log itself");
        assert_eq!(
            (kind.first.date.as_str(), kind.last.date.as_str()),
            ("2026-12-14", "2026-12-16")
        );
        assert!(report.what.ends_with("app.log + 3 rotated"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
