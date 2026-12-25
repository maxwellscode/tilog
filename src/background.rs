//! Work that may take a while (reading a whole file), on a thread of its own while the screen
//! goes on. The main loop is woken when it is done (see `wake`), and looks at the result then.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use crate::wake;

/// How long a key press waits for the result by itself: what takes no longer than this (most
/// files) is answered at once, without a word about it.
pub const AT_ONCE: Duration = Duration::from_millis(80);

/// A piece of work being done. Dropping it tells the thread to stop.
pub struct Background<T> {
    done: Receiver<T>,
    stop: Arc<AtomicBool>,
}

/// Told to a thread whose work nobody waits for any more. It asks now and then.
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn is_asked(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// For tests: asked for already, or never.
    #[cfg(test)]
    pub fn asked(yes: bool) -> Self {
        Self(Arc::new(AtomicBool::new(yes)))
    }
}

/// How far the work is.
pub enum Progress<T> {
    Running,
    Done(T),
    /// The thread is gone without a result: it panicked (see `diag`).
    Failed,
}

impl<T: Send + 'static> Background<T> {
    pub fn start(work: impl FnOnce(&Stop) -> T + Send + 'static) -> Self {
        let (tx, done) = wake::channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let asked = Stop(stop.clone());
        thread::spawn(move || {
            let _ = tx.send(work(&asked));
        });
        Self { done, stop }
    }

    /// The result, if it comes within `wait`. It is given once.
    pub fn progress(&self, wait: Duration) -> Progress<T> {
        match self.done.recv_timeout(wait) {
            Ok(result) => Progress::Done(result),
            Err(RecvTimeoutError::Timeout) => Progress::Running,
            Err(RecvTimeoutError::Disconnected) => Progress::Failed,
        }
    }
}

impl<T> Drop for Background<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn it_gives_its_result_once_and_stops_when_nobody_waits() {
        let job = Background::start(|_| 7);
        let Progress::Done(7) = job.progress(Duration::from_secs(5)) else {
            panic!("no result");
        };

        let (told, stopped) = mpsc::channel();
        let job = Background::start(move |stop| {
            while !stop.is_asked() {
                thread::sleep(Duration::from_millis(1));
            }
            told.send(()).unwrap();
        });
        assert!(matches!(job.progress(Duration::ZERO), Progress::Running));
        drop(job);
        stopped.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}
