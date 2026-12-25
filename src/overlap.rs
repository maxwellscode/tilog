//! Lines a reconnected command sends again.
//!
//! After a dropped connection, `kubectl logs` and `docker logs` start again `--since` a moment
//! a little before the drop, and `tail` on another host sends its last lines again, so nothing is
//! lost; the price is lines that were already shown. These are recognized and left out: the
//! first lines after a reconnect are held back while they repeat a stretch of what came before,
//! and dropped if that stretch reaches its end. If they stop repeating it first, everything held
//! back is passed on.
//!
//! Lines are compared by their text. Of identical lines without a time (`ping`, `ping`) it can't
//! be told whether one is new; as many are taken for repeats as may be. Every other line is
//! shown, at worst twice.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

/// How many of the latest lines are remembered (as hashes: 8 bytes each). More than a margin of
/// a few seconds holds even at thousands of lines per second, and more than `tail` sends again.
const REMEMBERED: usize = 20_000;

/// The most text held back. What is over it is shown, repeat or not.
const MAX_HELD_BYTES: usize = 32 * 1024 * 1024;

/// How long the output must pause before the lines held back are settled: they come in one go.
const PAUSE: Duration = Duration::from_millis(300);

/// The same while no stretch has reached the end yet: a slow connection may only be stuck.
const LONG_PAUSE: Duration = Duration::from_secs(3);

/// Once a stretch has reached the end, how long a longer one may still be looked for.
const DEADLINE: Duration = Duration::from_secs(2);

/// What a command sends when it is started again after a dropped connection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resends {
    /// A new output of its own.
    Nothing,
    /// What came since a moment before the drop.
    Missed,
    /// The last lines there are, each time it is started.
    LastLines,
}

/// The lines held back after a reconnect.
struct Held {
    lines: Vec<String>,
    bytes: usize,
    /// Where in `recent` they could start: each such start lines up with all of them.
    starts: Vec<usize>,
    /// How many of them are repeats for sure: a stretch that long reached the end of `recent`.
    repeats: usize,
    /// When the first such stretch was found.
    found: Option<Instant>,
    /// They will all come again if the connection drops now.
    again: bool,
}

#[derive(Default)]
pub struct Overlap {
    /// Hashes of the latest lines, oldest first.
    recent: VecDeque<u64>,
    /// `None` when not checking.
    held: Option<Held>,
}

impl Overlap {
    /// The command was started again: what comes first may be a repeat.
    pub fn reconnected(&mut self, resends: Resends) {
        self.held = (resends != Resends::Nothing).then(|| Held {
            lines: Vec::new(),
            bytes: 0,
            starts: Vec::new(),
            repeats: 0,
            found: None,
            again: resends == Resends::LastLines,
        });
    }

    /// Are lines being compared, and held back, after a reconnect?
    pub fn is_checking(&self) -> bool {
        self.held.is_some()
    }

    /// If lines are held back: how long to wait for the next one before `settle`.
    pub fn patience(&self) -> Option<Duration> {
        let held = self.held.as_ref().filter(|held| !held.lines.is_empty())?;
        Some(if held.repeats > 0 { PAUSE } else { LONG_PAUSE })
    }

    /// Takes in a line from the command and returns the lines to show now (in order): none
    /// while it may still be a repeat, then those of the held ones that were not.
    pub fn take(&mut self, line: String) -> Vec<String> {
        let hash = hash_of(&line);
        let (recent, Some(held)) = (&self.recent, self.held.as_mut()) else {
            self.remember(hash);
            return vec![line];
        };

        // Which starts still line up: the first line can start anywhere it occurs, a later one
        // must be the next line after its start's run so far.
        let offset = held.lines.len();
        if offset == 0 {
            held.starts = (0..recent.len()).filter(|&i| recent[i] == hash).collect();
        } else {
            held.starts
                .retain(|&start| recent.get(start + offset) == Some(&hash));
        }
        held.bytes += line.len();
        held.lines.push(line);

        // A start whose run reached the newest remembered line: all held lines are repeats. An
        // earlier start may still be the right one, if the first line occurs more than once.
        let reaches_end = |start: &usize| start + offset + 1 == recent.len();
        if held.starts.last().is_some_and(reaches_end) {
            held.repeats = held.lines.len();
            held.found.get_or_insert_with(Instant::now);
            held.starts.pop();
        }
        let too_long = held.bytes > MAX_HELD_BYTES
            || held.found.is_some_and(|found| found.elapsed() > DEADLINE);
        if held.starts.is_empty() || too_long {
            return self.settle();
        }
        Vec::new()
    }

    /// Stops checking: returns the lines held back that are not known to be repeats.
    pub fn settle(&mut self) -> Vec<String> {
        let Some(mut held) = self.held.take() else {
            return Vec::new();
        };
        let lines = held.lines.split_off(held.repeats);
        for line in &lines {
            self.remember(hash_of(line));
        }
        lines
    }

    /// The output ended while lines were held back: they are shown after all, unless the next
    /// start sends them again.
    pub fn flush(&mut self) -> Vec<String> {
        if self.held.as_ref().is_some_and(|held| held.again) {
            self.held = None;
        }
        self.settle()
    }

    /// The output ended in the middle of `line`. It is shown, but the whole of it will not be a
    /// repeat.
    pub fn cut_off(&mut self, line: String) -> Vec<String> {
        let mut lines = self.flush();
        lines.push(line);
        lines
    }

    fn remember(&mut self, hash: u64) {
        if self.recent.len() == REMEMBERED {
            self.recent.pop_front();
        }
        self.recent.push_back(hash);
    }
}

fn hash_of(line: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    line.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `lines` and returns what was shown.
    fn feed(overlap: &mut Overlap, lines: &[&str]) -> Vec<String> {
        lines
            .iter()
            .flat_map(|line| overlap.take((*line).to_string()))
            .collect()
    }

    #[test]
    fn lines_pass_straight_through_without_a_reconnect() {
        let mut overlap = Overlap::default();
        assert_eq!(feed(&mut overlap, &["a", "a", "b"]), ["a", "a", "b"]);
    }

    #[test]
    fn the_repeated_end_after_a_reconnect_is_left_out() {
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["t1", "t2", "t3", "t4"]);
        overlap.reconnected(Resends::Missed);
        // `--since` went back two lines: those two are repeats, the rest is new.
        assert_eq!(feed(&mut overlap, &["t3", "t4", "t5", "t6"]), ["t5", "t6"]);
    }

    #[test]
    fn after_a_connection_that_brought_nothing_everything_is_new() {
        let mut overlap = Overlap::default();
        overlap.reconnected(Resends::LastLines);
        assert_eq!(feed(&mut overlap, &["a", "b"]), ["a", "b"]);
    }

    #[test]
    fn a_new_start_with_nothing_in_common_is_shown_whole() {
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["t1", "t2"]);
        overlap.reconnected(Resends::Missed);
        // A restarted pod: a log of its own.
        assert_eq!(feed(&mut overlap, &["n1", "n2"]), ["n1", "n2"]);
    }

    #[test]
    fn lines_that_only_look_like_the_end_for_a_while_are_not_lost() {
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["a", "b", "c", "d"]);
        overlap.reconnected(Resends::Missed);
        // `b c` repeat the middle, then something new follows instead of `d`: nothing goes.
        assert_eq!(feed(&mut overlap, &["b", "c", "x"]), ["b", "c", "x"]);
    }

    #[test]
    fn repeated_identical_lines_line_up_with_the_newest_end() {
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["ping", "ping", "ping"]);
        overlap.reconnected(Resends::Missed);
        // Two may be repeats, or one, or none (it can't be told): they count as repeats.
        assert_eq!(feed(&mut overlap, &["ping", "ping", "pong"]), ["pong"]);

        // More of them than there were: the rest is new.
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["ping"; 3]);
        overlap.reconnected(Resends::Missed);
        assert_eq!(feed(&mut overlap, &["ping"; 5]), ["ping", "ping"]);
    }

    #[test]
    fn a_line_like_the_last_one_does_not_end_the_search_too_soon() {
        // `}` is the last line, and it is the first one sent again, from far before it.
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["{", "a", "}", "{", "b", "}"]);
        overlap.reconnected(Resends::LastLines);
        assert_eq!(feed(&mut overlap, &["}", "{", "b"]), Vec::<String>::new());
        assert_eq!(feed(&mut overlap, &["}", "{", "c"]), ["{", "c"]);

        // Nothing new was written: a pause settles it, and nothing is shown.
        overlap.reconnected(Resends::LastLines);
        feed(&mut overlap, &["{", "b", "}", "{", "c"]);
        assert!(overlap.settle().is_empty());
        assert_eq!(feed(&mut overlap, &["}"]), ["}"]);
    }

    #[test]
    fn a_drop_in_the_middle_of_what_is_sent_again_shows_nothing_twice() {
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["a", "b", "c"]);
        overlap.reconnected(Resends::LastLines);
        feed(&mut overlap, &["a", "b"]);
        assert!(overlap.flush().is_empty(), "they come again");
        overlap.reconnected(Resends::LastLines);
        assert_eq!(feed(&mut overlap, &["a", "b", "c", "d"]), ["d"]);
    }

    #[test]
    fn a_line_cut_off_by_the_drop_is_shown_whole_after_it() {
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["a", "b"]);
        assert_eq!(overlap.cut_off("ERROR pay".into()), ["ERROR pay"]);
        overlap.reconnected(Resends::LastLines);
        assert_eq!(
            feed(&mut overlap, &["a", "b", "ERROR payment"]),
            ["ERROR payment"]
        );
    }

    #[test]
    fn lines_held_when_the_output_ends_are_shown() {
        let mut overlap = Overlap::default();
        feed(&mut overlap, &["a", "b", "c"]);
        overlap.reconnected(Resends::Missed);
        assert!(feed(&mut overlap, &["a", "b"]).is_empty(), "held back");
        assert_eq!(overlap.flush(), ["a", "b"]);
    }

    #[test]
    fn only_so_many_lines_are_remembered() {
        let mut overlap = Overlap::default();
        for n in 0..REMEMBERED + 10 {
            overlap.take(n.to_string());
        }
        assert_eq!(overlap.recent.len(), REMEMBERED);
    }
}
