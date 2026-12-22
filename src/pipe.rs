//! Reading a log from a pipe: standard input (`kubectl logs -f pod | tilog`), a named pipe
//! (`mkfifo`), or the one a shell makes for `tilog <(command)`.
//!
//! A pipe has no file behind it: nothing older can be read again, and it does not come back
//! when it ends. So it is a source like a command, minus the restarting: lines arrive until the
//! writer closes the pipe, and then the source says so.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, IsTerminal, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::FileTypeExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;

use anyhow::{Context, Result, bail};

use crate::batch::{self, Batcher};
use crate::line::CappedLine;
use crate::tail::{Status, TailMsg};
use crate::wake::ScreenSender;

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
    thread::spawn(move || read_lines(crate::line::reader(io::stdin()), tx));
    Ok(rx)
}

/// Is there a pipe at `path`?
pub fn is_pipe(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|found| found.file_type().is_fifo())
}

/// Is this a pipe the shell made (`<(command)`)? It is gone once it was read, unlike a named one.
pub fn is_read_once(path: &str) -> bool {
    path.starts_with("/dev/fd/") || path.starts_with("/proc/")
}

/// Starts reading the pipe at `path`.
///
/// Programs come and go at a named pipe, and each would end the input. Opened for writing as
/// well, it has no end as long as tilog reads it, and opening it does not wait for the first
/// writer. (Nothing is ever written.) Without the permission for that, it is read to its end.
pub fn open(path: &str) -> Result<Receiver<TailMsg>> {
    let (tx, rx) = batch::channel();
    let lasting = if is_read_once(path) {
        None
    } else {
        OpenOptions::new().read(true).write(true).open(path).ok()
    };
    if let Some(pipe) = lasting {
        thread::spawn(move || read_lines(crate::line::reader(pipe), tx));
        return Ok(rx);
    }
    let path = path.to_string();
    // On the thread, because opening may wait for a writer.
    thread::spawn(
        move || match File::open(&path).with_context(|| format!("cannot open {path}")) {
            Ok(pipe) => read_lines(crate::line::reader(pipe), tx),
            Err(e) => {
                let why = format!("{e:#}");
                let _ = tx.send(TailMsg::Status(Status::Ended { why }));
            }
        },
    );
    Ok(rx)
}

/// Sends every line of `input`, then says the input ended. A last line without a newline is a
/// line too: a pipe has nothing more to wait for, unlike a file that is still being written.
///
/// Lines go out a batch at a time, and whatever was collected goes out once everything read so
/// far is used up: the next read may wait for the writer, and the lines must not wait with it.
///
/// The offsets are 0: a pipe has no older part that could be read again.
fn read_lines(mut input: BufReader<impl Read + AsFd>, tx: ScreenSender<TailMsg>) {
    let mut line = CappedLine::new();
    let mut batch = Batcher::new(tx);
    let why = loop {
        line.clear();
        let read = line.read_from_pipe(&mut input, |text| {
            // If the screen is gone, sending the whole line tells.
            let _ = batch.send(TailMsg::Unfinished { offset: 0, text });
        });
        match read {
            Ok(0) => break "input closed".to_string(),
            Ok(_) => {
                let sent =
                    batch.push(0, line.to_text()) && (!input.buffer().is_empty() || batch.flush());
                if !sent {
                    return; // the UI is gone
                }
            }
            Err(e) => break format!("cannot read the pipe: {e}"),
        }
    };
    batch.send(TailMsg::Status(Status::Ended { why }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::lines_of;
    use crate::wake;
    use std::io::Write;
    use std::time::Duration;

    fn collect(bytes: &[u8]) -> Vec<TailMsg> {
        let (tx, rx) = wake::channel(100);
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(bytes).unwrap();
        drop(writer);
        read_lines(BufReader::new(reader), tx);
        rx.iter().collect()
    }

    #[test]
    fn every_line_arrives_then_the_end_is_reported() {
        let messages = collect(b"one\r\ntwo\nlast without newline");
        assert_eq!(
            lines_of(&messages),
            [(0, "one"), (0, "two"), (0, "last without newline")]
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
    fn an_unfinished_line_is_shown_and_then_replaced() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let (tx, rx) = wake::channel(100);
        std::thread::spawn(move || read_lines(BufReader::new(reader), tx));
        writer.write_all(b"one\nhal").unwrap();
        let next = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // The line before it does not wait with it.
        assert_eq!(lines_of(&[next()]), [(0, "one")]);
        assert!(matches!(next(), TailMsg::Unfinished { text, .. } if text == "hal"));
        writer.write_all(b"f\n").unwrap();
        assert_eq!(lines_of(&[next()]), [(0, "half")]);
    }

    #[test]
    fn a_named_pipe_outlives_its_writers() {
        let path = std::env::temp_dir().join(format!("tilog-fifo-{}", std::process::id()));
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        let name = path.to_str().unwrap();
        assert!(is_pipe(name) && !is_pipe("/dev/null"));
        let rx = open(name).unwrap();
        for text in ["one", "two"] {
            fs::write(&path, format!("{text}\n")).unwrap();
            let message = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(lines_of(&[message]), [(0, text)]);
        }
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_line_is_sent_at_once_while_the_writer_is_quiet() {
        // A pipe whose writer stays open: the next read would wait. The line read so far must
        // not wait with it, although its batch is far from full.
        let (reader, mut writer) = std::io::pipe().unwrap();
        let (tx, rx) = wake::channel(100);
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
