//! `:report`: the report of `--report` (see `report`) for the tab's source, made on a thread
//! of its own while the screen goes on, and written to a file. For the weekly review from
//! inside tilog: the rotated files the source reads (`:rotated`) are read whole.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;

use anyhow::Result;

use super::commands::files::file_name_part;
use super::ui::text::count;
use super::{App, NO_SOURCE};
use crate::command::StatsWindow;
use crate::completion;
use crate::report::{self, Span};
use crate::timestamp;
use crate::wake;

/// A report being made: what the thread will send when it is done, and of which source.
pub(super) struct ReportJob {
    done: Receiver<Result<String>>,
    name: String,
}

impl App {
    /// Starts the report of the tab's source (the selected one on the overview), over `window`,
    /// into `file` or a file named after the source and the time.
    pub(super) fn start_report(&mut self, window: StatsWindow, file: Option<String>) {
        if self.report_job.is_some() {
            self.error("a report is being made: wait for it to be written");
            return;
        }
        let index = self.here();
        let Some(source) = self.sources.get(index) else {
            self.error(NO_SOURCE);
            return;
        };
        if source.is_stdin() || source.is_merged() {
            self.error(format!(
                "a report reads a file, ssh, docker or kube source, not {}",
                source.name()
            ));
            return;
        }
        // The window as `--since` reads it: a duration counts back from now.
        let now = timestamp::now_ms();
        let offset = source.clock_offset_ms();
        let span = match &window {
            StatsWindow::All => Span::default(),
            StatsWindow::Last(ms) => Span {
                from: Some(now - offset - ms),
                to: None,
            },
            StatsWindow::Between(between) => match self.between_times(between) {
                Some((from, to)) => Span {
                    from: Some(from.in_clock_of(offset).resolve(now)),
                    to: to.map(|to| to.in_clock_of(offset).resolve(now)),
                },
                None => return,
            },
        };
        let source = &self.sources[index];
        let (spec, rotated, name) = (
            source.spec().clone(),
            source.rotated(),
            source.name().to_string(),
        );
        let file = file.unwrap_or_else(|| {
            let base = name.strip_suffix(".log").unwrap_or(&name);
            format!(
                "{}-report-{}.txt",
                file_name_part(base),
                timestamp::file_stamp(now)
            )
        });
        let path = completion::expand_home(&file);
        let shown = completion::with_tilde(&path);
        if path.exists() {
            self.error(format!("{shown} exists: give the report another name"));
            return;
        }
        let (tx, done) = wake::channel(1);
        thread::spawn(move || {
            let written = report::run(&spec, rotated, span, false, |_| {}).and_then(|report| {
                std::fs::write(&path, report.text())?;
                let found = match report.errors.entries() {
                    0 => "no errors".to_string(),
                    errors => format!(
                        "{} in {}",
                        count(errors, "error", "errors"),
                        count(report.errors.kinds.len() as u64, "kind", "kinds")
                    ),
                };
                Ok(format!("wrote {shown} ({found})"))
            });
            let _ = tx.send(written);
        });
        self.info(format!(
            "reading {name} for the report (it says when it's written)"
        ));
        self.report_job = Some(ReportJob { done, name });
    }

    /// From the main loop: whether a report was written (or failed) since the last look, so
    /// the screen says so.
    pub(super) fn check_report(&mut self) -> bool {
        let Some(job) = &self.report_job else {
            return false;
        };
        let outcome = match job.done.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("it stopped")),
        };
        let name = job.name.clone();
        self.report_job = None;
        match outcome {
            Ok(message) => self.info(message),
            Err(err) => self.error(format!(
                "no report of {name}: {err:#} (a login with a password works with tilog --report in a terminal)"
            )),
        }
        true
    }
}
