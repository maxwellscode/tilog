mod app;
mod askpass;
mod background;
mod batch;
mod buffer;
mod cli;
mod clipboard;
mod clock;
mod command;
mod completion;
mod config;
mod diag;
mod entry_index;
mod file_search;
mod filter;
mod filter_view;
mod glob;
mod grid;
mod group;
mod highlight;
mod history;
mod input;
mod kinds;
mod layout;
mod line;
mod lines;
mod link;
mod log;
mod merge;
mod number;
mod overlap;
mod pipe;
mod report;
#[cfg(test)]
mod robustness;
mod select;
mod session;
mod severity;
mod short;
mod signals;
mod source;
mod spec;
mod split;
mod stream;
mod stream_filter;
mod tail;
mod theme;
mod tile;
mod timestamp;
mod viewport;
mod wake;
mod when;

use std::env;
use std::io::{self, IsTerminal};

use anyhow::{Result, bail};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;

use crate::app::{Added, App, MAX_SOURCES};
use crate::cli::{Cli, NAME, VERSION};

/// Turns on what the terminal reports besides keys, and off again when dropped: the mouse, and
/// pasted text as such. (Without that, a paste arrives as key presses, and every letter of it
/// would be taken for a command.)
///
/// `Drop` runs when a value goes out of scope, *including* while unwinding from a panic, so the
/// terminal can't be left sending mouse escape codes into your shell. This pattern is called
/// RAII.
struct Reports;

impl Reports {
    fn enable() -> Result<Self> {
        execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
        Ok(Self)
    }
}

impl Drop for Reports {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture);
    }
}

fn main() -> Result<()> {
    // `ssh` starts tilog as its helper to ask a question: see `askpass`.
    if env::var_os(askpass::ENV_SOCKET).is_some() {
        std::process::exit(askpass::run_helper());
    }
    match cli::parse(env::args().skip(1))? {
        Cli::Help => println!("{}", cli::usage()),
        Cli::Version => println!("{}", cli::version()),
        Cli::PrintConfig => print!("{}", config::DEFAULT_CONFIG),
        Cli::PrintMan => print!("{}", cli::MAN_PAGE),
        Cli::Report(args) => report::from_command_line(&args)?,
        Cli::Run {
            session,
            resume,
            paths,
            rotated,
        } => {
            // A screen can only be drawn on a terminal. Said plainly, instead of failing deep in
            // the terminal setup (and writing its escape codes into a pipe).
            if !io::stdout().is_terminal() {
                bail!(
                    "tilog draws a screen, so its output must be a terminal \
                     (to save lines to a file, use :write inside tilog)"
                );
            }
            diag::init();
            diag::log(&format!("{} started", cli::version()));
            signals::install();
            let mut app = App::new();
            // The config first: named sources must be known before paths are opened. A problem
            // in it is shown at the end, so the messages of the steps below don't hide it.
            let config_error = app.apply_config().err();
            // Like `less`: with nothing else to open and something piped in, read the pipe.
            let mut paths = paths;
            let read_pipe =
                paths.is_empty() && session.is_none() && !resume && !io::stdin().is_terminal();
            // The session (or what was open last time) next, then the sources from the command
            // line on top of it.
            if let Some(name) = session {
                app.load_session(&name)?;
            }
            if resume {
                app.continue_last()?;
            }
            if read_pipe {
                paths.push("-".to_string());
            }
            let (mut skipped, mut repeated) = (0, 0);
            for path in &paths {
                // The same log twice, or more files than there is room for (`tilog *.log`),
                // is not an error: open what fits and say so.
                if app.is_full() {
                    skipped += 1;
                    continue;
                }
                if app.add_path_with(path, rotated)? != Added::New {
                    repeated += 1;
                }
            }
            if skipped > 0 {
                app.show_error(&format!(
                    "opened {MAX_SOURCES} sources, skipped {skipped} more (limit {MAX_SOURCES})"
                ));
            } else if repeated > 0 {
                let which = if repeated == 1 {
                    "1 source was".to_string()
                } else {
                    format!("{repeated} sources were")
                };
                app.show_error(&format!("{which} given twice and opened once"));
            }
            if let Some(err) = config_error {
                app.show_error(&format!("config: {err:#}"));
            }

            // `ratatui::run` sets the terminal up and puts it back afterwards, a panic included.
            // The screen is drawn through a terminal of our own on the same output, buffered.
            let result = ratatui::run(|_| {
                diag::install_panic_hook();
                let _reports = Reports::enable()?; // dropped when this closure ends
                app.run(&mut app::screen()?)
            });
            // Ended by a signal: the terminal may be gone, so whatever failed while letting go
            // of it doesn't matter. The exit status says which signal it was, as a shell does.
            if let Some(signal) = signals::received() {
                diag::log(&format!("ended by signal {signal}"));
                std::process::exit(128 + signal);
            }
            diag::log("ended");
            if let Some(line) = result? {
                eprintln!("{line}");
            }
        }
    }
    Ok(())
}
