//! When the main loop draws, and how long it waits for input before it looks for lines again.
//!
//! Drawing costs far more than taking in lines. Drawn after every batch, a big backlog (a log
//! piped in, an `ssh` source catching up) is drawn thousands of times that nobody sees, and the
//! reading threads wait for the screen. So new lines are drawn at most `FRAME` apart, while a
//! key or the mouse is answered at once.
//!
//! Waiting is the other half. A quiet loop sleeps up to `IDLE_WAIT`, so idle costs next to
//! nothing. In a rush (lines kept coming, batch after batch) it waits only `RUSH_WAIT`: the
//! readers would otherwise fill their channels and stand still for most of every sleep.

use std::time::{Duration, Instant};

/// New lines are drawn at most this often: about 30 frames a second.
pub const FRAME: Duration = Duration::from_millis(33);

/// How long a quiet loop waits for input before it looks for new lines again.
pub const IDLE_WAIT: Duration = Duration::from_millis(100);

/// How long the loop waits during a rush.
pub const RUSH_WAIT: Duration = Duration::from_millis(1);

/// How long a rush lasts after lines last came in back to back.
const RUSH: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct Pace {
    /// When the screen was last drawn.
    drawn_at: Option<Instant>,
    /// Lines were taken in by the last pump too.
    was_busy: bool,
    /// Until when the loop is in a rush.
    rush_until: Option<Instant>,
}

impl Pace {
    /// The sources were pumped: `busy` if lines came in. Lines in two pumps one after the
    /// other, with no wait between them, mean more are on their way: a rush.
    pub fn pumped(&mut self, busy: bool, now: Instant) {
        if busy && self.was_busy {
            self.rush_until = Some(now + RUSH);
        }
        self.was_busy = busy;
    }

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

    /// How long to wait for input. Not at all while lines are waiting (`busy`); and never past
    /// the moment a screen that is out of date (`behind`) may be drawn.
    pub fn wait(&self, busy: bool, behind: bool, now: Instant) -> Duration {
        if busy {
            return Duration::ZERO;
        }
        let mut wait = if self.rush_until.is_some_and(|until| now < until) {
            RUSH_WAIT
        } else {
            IDLE_WAIT
        };
        if behind && let Some(at) = self.drawn_at {
            wait = wait.min(FRAME.saturating_sub(now.saturating_duration_since(at)));
        }
        wait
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
        assert_eq!(pace.wait(false, true, start + 50 * MS), Duration::ZERO);
    }

    #[test]
    fn lines_back_to_back_make_a_rush_and_quiet_ends_it() {
        let start = Instant::now();
        let mut pace = Pace::default();
        // Lines that are waiting are taken in at once.
        assert_eq!(pace.wait(true, false, start), Duration::ZERO);

        // One line now and then (a live log) is no rush: idle stays idle.
        pace.pumped(true, start);
        pace.pumped(false, start);
        assert_eq!(pace.wait(false, false, start), IDLE_WAIT);

        // Lines in pump after pump are.
        pace.pumped(true, start);
        pace.pumped(true, start);
        pace.pumped(false, start);
        assert_eq!(pace.wait(false, false, start + 50 * MS), RUSH_WAIT);
        assert_eq!(pace.wait(false, false, start + 200 * MS), IDLE_WAIT);
    }
}
