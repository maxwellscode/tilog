//! What wakes the main loop: input, and news from the threads that read the logs.
//!
//! The loop sleeps on one `Inbox`. A thread of its own waits for keys and the mouse and puts
//! them there, and whatever a reading thread sends through a `wake::channel` rings a bell there
//! too. So a new line is taken in as it arrives, a big load never waits for a timer, and a
//! quiet screen costs next to nothing.
//!
//! The bell carries nothing: what was sent waits in the channel it was sent on. However many
//! messages arrive before the loop gets to them, the bell is rung once.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SendError, Sender, SyncSender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use crossterm::event::{self, Event};

/// The bell of the main loop, once it runs. There is one screen, so there is one bell; before
/// the loop runs (and in tests without one) sending works the same and rings nothing.
static BELL: OnceLock<Bell> = OnceLock::new();

enum Wake {
    Input(io::Result<Event>),
    News,
}

struct Bell {
    inbox: Sender<Wake>,
    /// Rung, and not yet heard: ringing again would say nothing new.
    rung: Arc<AtomicBool>,
}

impl Bell {
    fn ring(&self) {
        if !self.rung.swap(true, Ordering::SeqCst) {
            let _ = self.inbox.send(Wake::News);
        }
    }
}

/// Where the main loop waits.
pub struct Inbox {
    wakes: Receiver<Wake>,
    rung: Arc<AtomicBool>,
}

impl Inbox {
    /// The inbox of the main loop, with a thread that waits for keys and the mouse. From now on
    /// everything sent through a `channel` rings here.
    pub fn open() -> Self {
        let (inbox, bell) = Self::with_bell();
        let input = bell.inbox.clone();
        let _ = BELL.set(bell);
        thread::spawn(move || {
            loop {
                let event = event::read();
                let failed = event.is_err();
                // The loop is told of a failure too (the terminal is gone), and ends.
                if input.send(Wake::Input(event)).is_err() || failed {
                    return;
                }
            }
        });
        inbox
    }

    fn with_bell() -> (Self, Bell) {
        let (tx, wakes) = mpsc::channel();
        let rung = Arc::new(AtomicBool::new(false));
        let bell = Bell {
            inbox: tx,
            rung: rung.clone(),
        };
        (Self { wakes, rung }, bell)
    }

    /// Waits for input or news, at most `timeout`. Returns the input, if that is what came;
    /// after `None` there may be news to take in.
    pub fn wait(&self, timeout: Duration) -> io::Result<Option<Event>> {
        match self.wakes.recv_timeout(timeout) {
            Ok(Wake::Input(event)) => event.map(Some),
            Ok(Wake::News) => {
                // Before the loop looks at the channels: whatever is sent from here on rings
                // again, and whatever was sent before is there to be found.
                self.rung.store(false, Ordering::SeqCst);
                Ok(None)
            }
            Err(_) => Ok(None),
        }
    }
}

/// A channel from a background thread to the screen, holding at most `bound` messages (the
/// thread waits when it is full). Sending wakes the main loop.
pub fn channel<T>(bound: usize) -> (ScreenSender<T>, Receiver<T>) {
    let (tx, rx) = mpsc::sync_channel(bound);
    (ScreenSender { tx }, rx)
}

/// The sending end of a `channel`.
pub struct ScreenSender<T> {
    tx: SyncSender<T>,
}

impl<T> ScreenSender<T> {
    /// Fails only when the receiver is gone: the tile was closed, or tilog has quit.
    pub fn send(&self, message: T) -> Result<(), SendError<T>> {
        self.tx.send(message)?;
        if let Some(bell) = BELL.get() {
            bell.ring();
        }
        Ok(())
    }
}

// Not derived: that would ask for `T: Clone`, which a sender doesn't need.
impl<T> Clone for ScreenSender<T> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn news_ends_the_wait_at_once() {
        let (inbox, bell) = Inbox::with_bell();
        let start = Instant::now();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            bell.ring();
            thread::sleep(LONG); // the bell stays: only the ringing may end the wait
        });
        assert!(inbox.wait(LONG).unwrap().is_none());
        assert!(start.elapsed() < LONG / 2, "woken, not timed out");
    }

    #[test]
    fn many_messages_ring_once_until_they_are_heard() {
        let (inbox, bell) = Inbox::with_bell();
        (0..1000).for_each(|_| bell.ring());
        assert_eq!(inbox.wakes.try_iter().count(), 1);

        // Heard: the next one rings again. (Otherwise the loop would sleep through it.)
        inbox.rung.store(false, Ordering::SeqCst);
        bell.ring();
        assert!(inbox.wait(Duration::ZERO).unwrap().is_none());
        bell.ring();
        assert_eq!(inbox.wakes.try_iter().count(), 1);
    }

    #[test]
    fn nothing_sent_is_ever_slept_through() {
        // A sender and a loop that takes in what is there and then waits, as the main loop does.
        // If a ring could get lost between the two, a wait would run into its timeout.
        let (inbox, bell) = Inbox::with_bell();
        let (tx, rx) = mpsc::sync_channel(4);
        let sender = thread::spawn(move || {
            for i in 0..20_000u32 {
                tx.send(i).unwrap();
                bell.ring();
            }
            bell // kept until the end, so the inbox stays connected
        });
        let mut next = 0;
        while next < 20_000 {
            for got in rx.try_iter() {
                assert_eq!(got, next);
                next += 1;
            }
            if next < 20_000 {
                let start = Instant::now();
                inbox.wait(LONG).unwrap();
                assert!(start.elapsed() < LONG, "slept through message {next}");
            }
        }
        sender.join().unwrap();
    }

    #[test]
    fn input_comes_through_in_order_and_a_failure_is_passed_on() {
        let (inbox, bell) = Inbox::with_bell();
        let key = |c| Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        for event in [Ok(key('a')), Ok(key('b')), Err(io::Error::other("gone"))] {
            bell.inbox.send(Wake::Input(event)).unwrap();
        }
        assert_eq!(inbox.wait(LONG).unwrap(), Some(key('a')));
        assert_eq!(inbox.wait(LONG).unwrap(), Some(key('b')));
        assert!(inbox.wait(LONG).is_err());
    }

    #[test]
    fn without_a_loop_sending_still_works() {
        let (tx, rx) = channel(2);
        tx.clone().send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [1, 2]);
        drop(rx);
        assert!(tx.send(3).is_err(), "the tile is gone");
    }
}
