//! Reading a log from standard input: `kubectl logs -f pod | tilog`.
//!
//! A pipe has no file behind it: nothing older can be read again, and it does not come back
//! when it ends. So it is a source like a command, minus the restarting: lines arrive until the
//! writer closes the pipe, and then the source says so.

use std::io::{self, BufReader, IsTerminal, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::thread;

use anyhow::{Result, bail};

use crate::batch::{self, Batcher};
use crate::line::CappedLine;
use crate::tail::{Status, TailMsg};

/// There is only one standard input, so it can be a source only once.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// Starts reading standard input. Lines and the end of the input arrive on the channel.
pub fn spawn() -> Result<Receiver<TailMsg>> {
    if io::stdin().is_terminal() {
        bail!("stdin is a terminal: pipe a log into tilog, e.g. `kubectl logs -f pod | tilog`");
    }
    if TAKEN.swap(true, Ordering::SeqCst) {
        bail!("stdin can be read once, and it was used already");
    }
    let (tx, rx) = batch::channel();
    thread::spawn(move || read_lines(BufReader::with_capacity(64 * 1024, io::stdin()), tx));
    Ok(rx)
}

/// Sends every line of `input`, then says the input ended. A last line without a newline is a
/// line too: a pipe has nothing more to wait for, unlike a file that is still being written.
///
/// Lines go out a batch at a time, and whatever was collected goes out once everything read so
/// far is used up: the next read may wait for the writer, and the lines must not wait with it.
fn read_lines(mut input: BufReader<impl Read>, tx: SyncSender<TailMsg>) {
    let (mut offset, mut line) = (0u64, CappedLine::new());
    let mut batch = Batcher::new(tx);
    let why = loop {
        line.clear();
        match line.read_from(&mut input) {
            Ok(0) => break "input closed".to_string(),
            Ok(read) => {
                let sent = batch.push(offset, line.to_text())
                    && (!input.buffer().is_empty() || batch.flush());
                if !sent {
                    return; // the UI is gone
                }
                offset += read as u64;
            }
            Err(e) => break format!("cannot read stdin: {e}"),
        }
    };
    batch.send(TailMsg::Status(Status::Ended { why }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::lines_of;
    use std::io::{Cursor, Write};
    use std::sync::mpsc;
    use std::time::Duration;

    fn collect(bytes: &[u8]) -> Vec<TailMsg> {
        let (tx, rx) = mpsc::sync_channel(100);
        read_lines(BufReader::new(Cursor::new(bytes.to_vec())), tx);
        rx.iter().collect()
    }

    #[test]
    fn every_line_arrives_then_the_end_is_reported() {
        let messages = collect(b"one\r\ntwo\nlast without newline");
        assert_eq!(
            lines_of(&messages),
            [(0, "one"), (5, "two"), (9, "last without newline")]
        );
        assert!(matches!(
            messages.last(),
            Some(TailMsg::Status(Status::Ended { why })) if why == "input closed"
        ));
    }

    #[test]
    fn invalid_utf8_is_replaced_and_empty_input_just_ends() {
        let messages = collect(b"ok \xff\xfe bad\n");
        assert_eq!(lines_of(&messages), [(0, "ok \u{fffd}\u{fffd} bad")]);
        assert_eq!(collect(b"").len(), 1, "only the end");
    }

    #[test]
    fn a_line_is_sent_at_once_while_the_writer_is_quiet() {
        // A pipe whose writer stays open: the next read would wait. The line read so far must
        // not wait with it, although its batch is far from full.
        let (reader, mut writer) = std::io::pipe().unwrap();
        let (tx, rx) = mpsc::sync_channel(100);
        std::thread::spawn(move || read_lines(BufReader::new(reader), tx));
        writer.write_all(b"one\ntwo\n").unwrap();
        let mut seen = Vec::new();
        while seen.len() < 2 {
            let message = rx
                .recv_timeout(Duration::from_secs(2))
                .expect("the lines came without the writer closing the pipe");
            seen.extend(
                lines_of(&[message])
                    .into_iter()
                    .map(|(_, text)| text.to_string()),
            );
        }
        assert_eq!(seen, ["one", "two"]);
        drop(writer);
    }
}
