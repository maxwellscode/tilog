//! When the main loop draws, and how long it may sleep.
//!
//! Drawing costs far more than taking in lines. Drawn after every batch, a big backlog (a log
//! piped in, an `ssh` source catching up) is drawn thousands of times that nobody sees, and the
//! reading threads wait for the screen. So new lines are drawn at most `FRAME` apart, while a
//! key or the mouse is answered at once.
//!
//! Input and new lines end the sleep (see `wake`). The rest is looked at every `IDLE_WAIT`: the
//! clock, a message that expires, lines held back for a moment (a merged timeline, the last
//! entry of a live filter), and a signal to stop.

use std::time::{Duration, Instant};

/// New lines are drawn at most this often: 10 frames a second. After a quiet moment a line shows
/// at once, and nobody reads a log that scrolls faster than this, while every frame costs: at
/// 30 a second a steady log of 50 lines a second took twice the CPU.
const FRAME: Duration = Duration::from_millis(100);

/// The longest the loop sleeps when nothing wakes it.
const IDLE_WAIT: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct Pace {
    /// When the screen was last drawn.
    drawn_at: Option<Instant>,
}

impl Pace {
    /// May the screen be drawn now? At once for input; for new lines, a frame after the last.
    pub fn may_draw(&self, input_seen: bool, now: Instant) -> bool {
        input_seen
            || self
                .drawn_at
                .is_none_or(|at| now.saturating_duration_since(at) >= FRAME)
    }

    pub fn drew(&mut self, now: Instant) {
        self.drawn_at = Some(now);
    }

    /// How long the loop may sleep. Not at all while lines are waiting (`busy`); and never past
    /// the moment a screen that is out of date (`behind`) may be drawn.
    pub fn wait(&self, busy: bool, behind: bool, now: Instant) -> Duration {
        if busy {
            return Duration::ZERO;
        }
        match self.drawn_at {
            Some(at) if behind => FRAME
                .saturating_sub(now.saturating_duration_since(at))
                .min(IDLE_WAIT),
            _ => IDLE_WAIT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn new_lines_are_drawn_a_frame_apart_and_input_at_once() {
        let start = Instant::now();
        let mut pace = Pace::default();
        assert!(pace.may_draw(false, start), "the first screen at once");
        pace.drew(start);
        assert!(!pace.may_draw(false, start + 10 * MS));
        assert!(
            pace.may_draw(true, start + 10 * MS),
            "a key is answered at once"
        );
        assert!(pace.may_draw(false, start + FRAME));
    }

    #[test]
    fn a_screen_behind_is_drawn_when_its_frame_comes() {
        let start = Instant::now();
        let mut pace = Pace::default();
        pace.drew(start);
        // Up to date: the loop may sleep its full time.
        assert_eq!(pace.wait(false, false, start + 10 * MS), IDLE_WAIT);
        // Behind: it wakes for the next frame, not later.
        assert_eq!(pace.wait(false, true, start + 10 * MS), FRAME - 10 * MS);
        assert_eq!(
            pace.wait(false, true, start + FRAME + 10 * MS),
            Duration::ZERO
        );
    }

    #[test]
    fn lines_that_are_waiting_are_taken_in_without_a_pause() {
        let start = Instant::now();
        let mut pace = Pace::default();
        pace.drew(start);
        assert_eq!(pace.wait(true, true, start), Duration::ZERO);
        assert_eq!(pace.wait(true, false, start), Duration::ZERO);
    }
}
