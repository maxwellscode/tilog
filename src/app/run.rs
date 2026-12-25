//! The main loop: take in what the sources delivered, draw the screen when something changed,
//! and wait for a key, the mouse or the next lines.

use super::pace::Pace;
use super::{App, selection, ui};
use crate::source::Source;
use crate::timestamp;
use crate::wake::Inbox;
use anyhow::Result;
use crossterm::event::{Event, KeyEventKind};
use crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use crossterm::{execute, queue};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use std::io::{BufWriter, Stdout};
use std::time::Duration;
use std::time::Instant;

/// The terminal the screen is drawn on: standard output through a buffer big enough for a whole
/// frame. Standard output by itself buffers 1 KiB, so a full screen of colored text went out
/// in dozens of small writes (most of the cost of scrolling); now a frame is one write, made
/// when ratatui flushes at the end of `draw`.
pub type Screen = Terminal<CrosstermBackend<BufWriter<Stdout>>>;

/// How much output is collected before it is written: a full frame of a big terminal.
const OUTPUT_BUFFER: usize = 256 * 1024;

/// The screen, for a terminal already set up (raw mode, alternate screen: see `ratatui::run`).
pub fn screen() -> std::io::Result<Screen> {
    let output = BufWriter::with_capacity(OUTPUT_BUFFER, std::io::stdout());
    Terminal::new(CrosstermBackend::new(output))
}

/// What the last drawn screen was made from, to tell when it is out of date: the sources'
/// activity, and the second (the clock, the rates and the retry countdowns change once a second).
#[derive(Default, PartialEq)]
struct Drawn {
    activity: u64,
    second: i64,
}

impl Drawn {
    fn of(app: &App) -> Self {
        Self {
            activity: app.activity(),
            second: timestamp::now_ms().div_euclid(1000),
        }
    }
}

impl App {
    /// `mut self`: we own the App and may modify it. We still consume it, as before.
    /// Returns the line to print once the screen is gone, if there is one (see `farewell`).
    pub fn run(mut self, terminal: &mut Screen) -> Result<Option<String>> {
        // What the screen showed last time: nothing is drawn again until something changes.
        // Redrawing costs more than everything else the program does while idle.
        let mut drawn = Drawn::default();
        let mut input_seen = true;
        let mut pace = Pace::default();
        let inbox = Inbox::open();
        // A closed terminal or a `kill` ends the loop too, so the sources are dropped and
        // their commands stopped, as after `q`.
        while !self.quit && !crate::signals::stop_requested() {
            // Take in what the background threads delivered. While there is a backlog (a big
            // file being loaded), don't idle: come straight back for the next chunk.
            let busy = self.pump_sources();
            self.sample_rates();
            input_seen |= self.expire_notice(Instant::now());
            input_seen |= self.follow_stats(Instant::now());
            input_seen |= self.check_report();
            input_seen |= self.check_search();
            input_seen |= self.check_errors();
            let mut drag_scrolled = false;
            if self.selection.is_dragging() {
                let size = terminal.size()?;
                drag_scrolled =
                    self.drag_scroll(&self.areas(Rect::new(0, 0, size.width, size.height)));
                input_seen |= drag_scrolled;
            }

            // New lines are drawn a frame apart at most; input at once (see `pace`).
            let now = Drawn::of(&self);
            let behind = now != drawn;
            if (input_seen || behind) && pace.may_draw(input_seen, Instant::now()) {
                // One frame at a time: a terminal that knows synchronized output shows it whole,
                // and the cursor (in the `:` prompt) is hidden while the changes are written,
                // or it would flicker across the screen with every new line. `draw` shows it
                // again where it belongs.
                queue!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
                terminal.hide_cursor()?;
                terminal.draw(|frame| {
                    self.draw(frame);
                    if self.no_color {
                        ui::mono::strip_colors(frame.buffer_mut());
                    }
                })?;
                execute!(terminal.backend_mut(), EndSynchronizedUpdate)?;
                drawn = now;
                input_seen = false;
                pace.drew(Instant::now());
            }

            // Wait for input or new lines (see `wake`).
            let wait = pace.wait(busy, Drawn::of(&self) != drawn, Instant::now());
            let timeout = if drag_scrolled {
                wait.min(selection::DRAG_SCROLL_EVERY)
            } else {
                wait
            };
            if let Some(event) = inbox.wait(timeout)? {
                let size = terminal.size()?;
                let areas = self.areas(Rect::new(0, 0, size.width, size.height));
                // Any input, a resize included, may have changed the screen. Except a mouse
                // that only moves: the terminal reports every step, and most change nothing.
                input_seen |= match event {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        self.on_key(key, &areas);
                        true
                    }
                    Event::Mouse(mouse) => self.on_mouse(mouse, &areas),
                    Event::Paste(text) => {
                        self.on_paste(&text);
                        true
                    }
                    _ => true,
                };
            }
        }
        self.remember_last();
        Ok(self.farewell())
    }

    /// Takes in what the background threads delivered. Returns `true` if more may be waiting.
    ///
    /// A merged timeline has no thread of its own: the new lines of the sources it is made of
    /// are collected here and handed to it, after which it releases the ones whose turn has come.
    pub(super) fn pump_sources(&mut self) -> bool {
        let merging = self.sources.iter().any(Source::is_merged);
        let mut busy = false;
        let mut fresh: Vec<(u64, Vec<String>)> = Vec::new();

        for source in self.sources.iter_mut().filter(|source| !source.is_merged()) {
            source.set_collect_fresh(merging);
            busy |= source.pump();
            if merging {
                fresh.push((source.id(), source.take_fresh()));
            }
        }
        for source in self.sources.iter_mut().filter(|source| source.is_merged()) {
            source.merge_in(&fresh);
            busy |= source.pump();
        }
        self.note_questions();
        busy
    }

    /// About once a second, let every source work out its lines-per-second.
    fn sample_rates(&mut self) {
        let elapsed = self.last_sample.elapsed();
        if elapsed >= Duration::from_secs(1) {
            for source in &mut self.sources {
                source.update_rate(elapsed.as_secs_f64());
            }
            self.last_sample = Instant::now();
        }
    }
}
