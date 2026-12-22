//! Lines on their way from a reading thread to the screen, sent a batch at a time.
//!
//! One message per line made the reader and the screen take turns: each line cost a wake-up on
//! both sides, and a channel of single lines held either too few of them to keep the reader busy
//! or, with long lines, too many bytes. A batch is sent when it is big enough, or as soon as the
//! reader has nothing more at hand (see `flush`), so a line written to a quiet log still shows at
//! once.

use crate::tail::TailMsg;
use crate::wake::{self, ScreenSender};
use std::sync::mpsc::Receiver;

/// A batch is sent once its text reaches this many bytes.
pub const BATCH_BYTES: usize = 64 * 1024;

/// ...or this many lines, so short lines don't make a batch that takes long to take in.
pub const BATCH_LINES: usize = 1024;

/// How many messages may wait in the channel. With batches of at most `BATCH_BYTES` (plus one
/// line of at most 64 KiB), what waits for the screen stays around 512 KiB whatever the input.
/// More would not be faster: the screen is woken by every batch (see `wake`), and 5M lines piped
/// in took 0.3 s with 4 batches as with 32.
pub const CHANNEL_BOUND: usize = 4;

/// The channel a reading thread sends a source's lines on.
pub fn channel() -> (ScreenSender<TailMsg>, Receiver<TailMsg>) {
    wake::channel(CHANNEL_BOUND)
}

/// Collects lines and sends them as one `TailMsg::Lines`. Every other message goes through
/// `send`, which sends the lines collected so far first, so the order stays as it was read.
pub struct Batcher {
    tx: ScreenSender<TailMsg>,
    lines: Vec<(u64, String)>,
    bytes: usize,
}

impl Batcher {
    pub fn new(tx: ScreenSender<TailMsg>) -> Self {
        Self {
            tx,
            lines: Vec::new(),
            bytes: 0,
        }
    }

    /// Adds a line, and sends the batch once it is full. `false` once the screen is gone.
    pub fn push(&mut self, offset: u64, text: String) -> bool {
        self.bytes += text.len();
        self.lines.push((offset, text));
        if self.bytes >= BATCH_BYTES || self.lines.len() >= BATCH_LINES {
            return self.flush();
        }
        true
    }

    /// Sends the lines collected so far. The reader calls this whenever it has nothing more at
    /// hand, before it waits for more input. `false` once the screen is gone.
    pub fn flush(&mut self) -> bool {
        if self.lines.is_empty() {
            return true;
        }
        self.bytes = 0;
        let lines = std::mem::take(&mut self.lines);
        self.tx.send(TailMsg::Lines(lines)).is_ok()
    }

    /// Sends a message other than a line, after the lines collected before it.
    pub fn send(&mut self, message: TailMsg) -> bool {
        self.flush() && self.tx.send(message).is_ok()
    }
}

/// Every line in `messages`, batches taken apart, with its offset. For tests of the readers.
#[cfg(test)]
pub fn lines_of(messages: &[TailMsg]) -> Vec<(u64, &str)> {
    messages
        .iter()
        .flat_map(|message| match message {
            TailMsg::Lines(lines) => lines
                .iter()
                .map(|(offset, text)| (*offset, text.as_str()))
                .collect(),
            TailMsg::Line { offset, text } => vec![(*offset, text.as_str())],
            _ => Vec::new(),
        })
        .collect()
}

/// A receiving end that hands out a batch one line at a time, as `TailMsg::Line`: tests of the
/// readers check lines one by one, however they were batched.
#[cfg(test)]
pub struct Unbatched {
    rx: Receiver<TailMsg>,
    waiting: std::collections::VecDeque<TailMsg>,
}

#[cfg(test)]
impl Unbatched {
    pub fn new(rx: Receiver<TailMsg>) -> Self {
        Self {
            rx,
            waiting: std::collections::VecDeque::new(),
        }
    }

    pub fn recv_timeout(
        &mut self,
        wait: std::time::Duration,
    ) -> Result<TailMsg, std::sync::mpsc::RecvTimeoutError> {
        if let Some(message) = self.waiting.pop_front() {
            return Ok(message);
        }
        match self.rx.recv_timeout(wait)? {
            TailMsg::Lines(lines) => {
                self.waiting.extend(
                    lines
                        .into_iter()
                        .map(|(offset, text)| TailMsg::Line { offset, text }),
                );
                Ok(self.waiting.pop_front().expect("a batch is never empty"))
            }
            other => Ok(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(rx: &Receiver<TailMsg>) -> Vec<TailMsg> {
        rx.try_iter().collect()
    }

    #[test]
    fn lines_wait_until_the_batch_is_flushed() {
        let (tx, rx) = channel();
        let mut batch = Batcher::new(tx);
        assert!(batch.push(0, "one".into()));
        assert!(batch.push(4, "two".into()));
        assert!(received(&rx).is_empty());
        assert!(batch.flush());
        let messages = received(&rx);
        assert_eq!(messages.len(), 1);
        assert_eq!(lines_of(&messages), vec![(0, "one"), (4, "two")]);
        // Nothing collected: nothing sent.
        assert!(batch.flush());
        assert!(received(&rx).is_empty());
    }

    #[test]
    fn a_full_batch_is_sent_by_itself() {
        let (tx, rx) = channel();
        let mut batch = Batcher::new(tx);
        for i in 0..BATCH_LINES {
            batch.push(i as u64, "x".into());
        }
        assert_eq!(lines_of(&received(&rx)).len(), BATCH_LINES);

        let long = "y".repeat(BATCH_BYTES);
        batch.push(0, long);
        assert_eq!(
            received(&rx).len(),
            1,
            "a batch of enough bytes goes at once"
        );
    }

    #[test]
    fn other_messages_keep_their_place_after_the_lines() {
        let (tx, rx) = channel();
        let mut batch = Batcher::new(tx);
        batch.push(0, "before".into());
        assert!(batch.send(TailMsg::Rotated));
        let messages = received(&rx);
        assert!(matches!(messages[0], TailMsg::Lines(_)));
        assert!(matches!(messages[1], TailMsg::Rotated));
    }

    #[test]
    fn a_gone_screen_stops_the_reader() {
        let (tx, rx) = channel();
        let mut batch = Batcher::new(tx);
        drop(rx);
        batch.push(0, "lost".into());
        assert!(!batch.flush());
        assert!(!batch.send(TailMsg::Rotated));
    }
}
