//! The main loop: take in what the sources delivered, draw the screen when something changed,
//! and wait for a key, the mouse or the next lines.

use super::{App, selection, ui};
use crate::source::Source;
use crate::timestamp;
use anyhow::Result;
use crossterm::event;
use crossterm::event::{Event, KeyEventKind};
use crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use crossterm::{execute, queue};
use ratatui::DefaultTerminal;
use ratatui::layout::Rect;
use std::time::Duration;
use std::time::Instant;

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
            activity: app
                .sources
                .iter()
                .fold(0u64, |sum, source| sum.rotate_left(11) ^ source.activity()),
            second: timestamp::now_ms().div_euclid(1000),
        }
    }
}

impl App {
    /// `mut self`: we own the App and may modify it. We still consume it, as before.
    /// Returns the line to print once the screen is gone, if there is one (see `farewell`).
    pub fn run(mut self, terminal: &mut DefaultTerminal) -> Result<Option<String>> {
        // What the screen showed last time: nothing is drawn again until something changes.
        // Redrawing costs more than everything else the program does while idle.
        let mut drawn = Drawn::default();
        let mut input_seen = true;
        // A closed terminal or a `kill` ends the loop too, so the sources are dropped and
        // their commands stopped, as after `q`.
        while !self.quit && !crate::signals::stop_requested() {
            // Take in what the background threads delivered. While there is a backlog (a big
            // file being loaded), don't idle: come straight back for the next chunk.
            let busy = self.pump_sources();
            self.sample_rates();
            input_seen |= self.expire_notice(Instant::now());
            let mut drag_scrolled = false;
            if self.drag_at.is_some() {
                let size = terminal.size()?;
                drag_scrolled =
                    self.drag_scroll(&self.areas(Rect::new(0, 0, size.width, size.height)));
                input_seen |= drag_scrolled;
            }

            let now = Drawn::of(&self);
            if input_seen || now != drawn {
                // One frame at a time: a terminal that knows synchronized output shows it whole,
                // and the cursor (in the `:` prompt) is hidden while the changes are written,
                // or it would flicker across the screen with every new line. `draw` shows it
                // again where it belongs.
                queue!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
                terminal.hide_cursor()?;
                terminal.draw(|frame| {
                    self.render(frame);
                    if self.no_color {
                        ui::mono::strip_colors(frame.buffer_mut());
                    }
                })?;
                execute!(terminal.backend_mut(), EndSynchronizedUpdate)?;
                drawn = now;
                input_seen = false;
            }

            // Otherwise wait for input at most 100 ms, then loop again to check for new data.
            let timeout = if busy {
                Duration::ZERO
            } else if drag_scrolled {
                selection::DRAG_SCROLL_EVERY
            } else {
                Duration::from_millis(100)
            };
            if event::poll(timeout)? {
                let size = terminal.size()?;
                let areas = self.areas(Rect::new(0, 0, size.width, size.height));
                // Any input, a resize included, may have changed the screen. Except a mouse
                // that only moves: the terminal reports every step, and most change nothing.
                input_seen |= match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        self.on_key(key, &areas);
                        true
                    }
                    Event::Mouse(mouse) => self.on_mouse(mouse, &areas),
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
