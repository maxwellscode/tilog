use std::fs::{self, File, Metadata};
use std::io::{self, BufReader, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use crate::askpass::Ask;
use crate::batch::{self, Batcher};
use crate::line::{CappedLine, UNFINISHED_QUIET};
use anyhow::{Context, Result};
use notify::{RecursiveMode, Watcher};

/// Safety net: even if the OS never tells us about a change, check the file this often.
const FALLBACK_POLL: Duration = Duration::from_secs(1);

/// After a log was replaced by a new file, how long the old one is still read before moving
/// on. A program keeps writing to the old file (it holds it open) until it reopens its log,
/// which usually takes a moment.
const ROTATION_GRACE: Duration = Duration::from_millis(500);

/// How soon to look again when the sink asked for a quick re-check (see `LineSink`).
const QUICK_POLL: Duration = Duration::from_millis(150);

/// What a following thread does with the lines it reads. The thread loop is the same for every
/// consumer; the sink decides what happens to each line. (Roughly a Java interface with a
/// default method.)
///
/// `Send + 'static` is required because the sink is moved into another thread: it must be safe
/// to transfer between threads and must not borrow from the caller's stack.
pub trait LineSink: Send + 'static {
    /// A complete line (without line ending) that starts at byte `offset` in the file.
    /// Return `false` to stop following, e.g. because the receiving UI is gone.
    fn line(&mut self, offset: u64, line: &[u8]) -> bool;

    /// The last line of the file has no line ending, and nothing was added to it for a moment: a
    /// program that crashed, or one that is still writing it. If more of it comes, this is
    /// called again, or `line` with the whole of it, for the same `offset`.
    fn unfinished(&mut self, _offset: u64, _line: &[u8]) -> bool {
        true
    }

    /// The file that was waited for is there now (see `may_appear`).
    fn appeared(&mut self) -> bool {
        true
    }

    /// The file was truncated, or replaced by a new one (log rotation): reading restarts from
    /// the beginning of what is now there.
    fn reset(&mut self) -> bool;

    /// The end of the file was reached: everything written so far has been delivered.
    fn caught_up(&mut self) -> bool {
        true
    }

    /// Reading failed (the disk, a lost mount): nothing more will come.
    fn failed(&mut self, _why: String) {}

    /// Return `true` while something is waiting on a short delay, e.g. a multi-line entry that
    /// is probably complete but can't be known to be until a moment passes without new lines.
    fn wants_quick_recheck(&self) -> bool {
        false
    }
}

/// Is `path`, which does not exist, worth waiting for, as `tail -F` does? It is when its folder
/// is there and it looks like the path of a file. A bare word is more likely a mistyped name
/// from the config, and a wildcard that matched nothing is no file name.
pub fn may_appear(path: &str) -> bool {
    path.contains(['/', '.'])
        && !path.ends_with('/')
        && !crate::glob::has_wildcards(path)
        && folder_of(path).is_dir()
}

/// The folder `path` is in.
fn folder_of(path: &str) -> &Path {
    Path::new(path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Starts a background thread that follows `path` like `tail -f`, from the first byte on,
/// and feeds every line to `sink`.
pub fn follow_file(path: &str, sink: impl LineSink) -> Result<()> {
    follow_file_from(path, 0, sink)
}

/// Like `follow_file`, but starts reading at byte offset `start`, which must be the start of
/// a line. This is how a huge file is opened at its end without reading the rest.
pub fn follow_file_from(path: &str, start: u64, sink: impl LineSink) -> Result<()> {
    // Open the file *here*, on the caller's thread, so a bad path is reported
    // as a normal error instead of the thread silently dying.
    // A file that isn't there yet is waited for, by the thread.
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && may_appear(path) => None,
        opened => Some(opened.with_context(|| format!("cannot open {path}"))?),
    };

    // A channel only used as a doorbell: the OS file watcher rings it (sends `()`, a value
    // carrying no data) whenever something changes.
    let (wake_tx, wake_rx) = mpsc::channel::<()>();

    // The watcher calls this closure from *its own* thread, hence `move` for `wake_tx`.
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        // Reading the file itself triggers "access" events. Ignore them, or we would wake
        // ourselves up in an endless loop.
        if let Ok(event) = res
            && !event.kind.is_access()
        {
            let _ = wake_tx.send(());
        }
    })
    .context("cannot create file watcher")?;
    // Watch the *directory*. A watch on the file itself (inotify on Linux) follows that file
    // when it is renamed, and would never hear of the new file that log rotation puts in its
    // place. Events about other files in the directory only cause a harmless look at ours.
    if watcher
        .watch(folder_of(path), RecursiveMode::NonRecursive)
        .is_err()
    {
        watcher
            .watch(Path::new(path), RecursiveMode::NonRecursive)
            .with_context(|| format!("cannot watch {path}"))?;
    }

    // `move` transfers ownership of `file`, `sink`, `wake_rx` and `watcher` into the closure,
    // and so into the new thread. After this line, this function can no longer use them.
    // That is what makes it safe: only one thread owns each value.
    let mut sink = sink;
    let path = PathBuf::from(path);
    thread::spawn(move || {
        // A watcher stops watching when it is dropped. Binding it to a named variable keeps it
        // alive until the end of this closure. (`let _ = watcher;` would drop it at once.)
        let _watcher = watcher;

        let followed = match file {
            Some(file) => follow(file, &path, start, &mut sink, &wake_rx),
            None => match wait_for(&path, &mut sink, &wake_rx) {
                Ok(Some(file)) => follow(file, &path, 0, &mut sink, &wake_rx),
                Ok(None) => return, // nobody is waiting any more
                Err(e) => Err(e),
            },
        };
        if let Err(e) = followed {
            let why = format!("cannot read {}: {e}", path.display());
            crate::diag::log(&why);
            sink.failed(why);
        }
    });

    Ok(())
}

/// Waits until there is a file at `path`, and opens it. `None` if the sink said stop.
fn wait_for(
    path: &Path,
    sink: &mut impl LineSink,
    wake_rx: &Receiver<()>,
) -> io::Result<Option<File>> {
    crate::diag::log(&format!("{} is not there yet: waiting", path.display()));
    loop {
        match File::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            opened => {
                let file = opened?;
                return Ok(sink.appeared().then_some(file));
            }
        }
        if !sink.caught_up() {
            return Ok(None);
        }
        let _ = wake_rx.recv_timeout(FALLBACK_POLL);
        while wake_rx.try_recv().is_ok() {}
    }
}

/// Is `a` the same file as `b`? (Same device and inode. A path can come to point at another file
/// while an open handle still refers to the old one: that is what log rotation does.)
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// The thread's main loop. Returns only on an I/O error or when the sink says stop.
///
/// Follows `path` the way `tail -F` does: when the file is truncated it starts over, and when
/// it is replaced by a new one (renamed away, new file created) it reads the old one to its end
/// and moves on to the new one.
fn follow(
    file: File,
    path: &Path,
    start: u64,
    sink: &mut impl LineSink,
    wake_rx: &Receiver<()>,
) -> io::Result<()> {
    let mut reader = crate::line::reader(file);
    reader.seek(SeekFrom::Start(start))?;
    let mut pos: u64 = start; // where we have read up to
    let mut line_start: u64 = start; // where the line currently being assembled began
    let mut line = CappedLine::new(); // the line currently being assembled
    // Set once the old file has been seen to be replaced and given its last moment.
    let mut grace_given = false;
    // When the unfinished line at the end of the file last grew, until the sink was told of it.
    let mut untold_since: Option<Instant> = None;

    loop {
        // Adds bytes up to and including '\n' to the line. Returns 0 at end of file.
        // We read raw bytes rather than a `String`, because log files are not always valid UTF-8.
        let n = line.read_from(&mut reader)?;

        if n == 0 {
            if untold_since.is_some_and(|since| since.elapsed() >= UNFINISHED_QUIET) {
                untold_since = None;
                if !sink.unfinished(line_start, &line.text()) {
                    return Ok(());
                }
            }
            if !sink.caught_up() {
                return Ok(());
            }

            // End of file: nothing new yet. Has the file been truncated (got shorter)?
            let open_file = reader.get_ref().metadata()?;
            if open_file.len() < pos {
                crate::diag::log(&format!(
                    "{} got shorter: read from its start",
                    path.display()
                ));
                start_over(&mut reader, &mut pos, &mut line_start, &mut line)?;
                untold_since = None;
                if !sink.reset() {
                    return Ok(());
                }
            }

            // Or does the path now lead to another file? (Rotated: the old one was renamed.)
            // If the path is missing for the moment, the new file isn't there yet: keep the old.
            match fs::metadata(path) {
                Ok(on_disk) if !same_file(&on_disk, &open_file) => {
                    if !grace_given {
                        // The program may still be writing to the old file. Wait a moment, then
                        // look at it once more before leaving it.
                        grace_given = true;
                        thread::sleep(ROTATION_GRACE);
                        while wake_rx.try_recv().is_ok() {}
                        continue;
                    }
                    if let Ok(replacement) = File::open(path) {
                        crate::diag::log(&format!(
                            "{} was rotated: on to the new file",
                            path.display()
                        ));
                        reader = crate::line::reader(replacement);
                        pos = 0;
                        line_start = 0;
                        line.clear();
                        untold_since = None;
                        grace_given = false;
                        if !sink.reset() {
                            return Ok(());
                        }
                        continue;
                    }
                }
                _ => grace_given = false,
            }

            // Sleep until the watcher rings the doorbell, or the fallback timeout passes.
            // Unlike `thread::sleep`, this returns immediately when there is news.
            let timeout = if sink.wants_quick_recheck() || untold_since.is_some() {
                QUICK_POLL
            } else {
                FALLBACK_POLL
            };
            let seen = bytes_before(reader.get_ref(), pos);
            let _ = wake_rx.recv_timeout(timeout);
            // Several changes may have queued several wake-ups; one read pass handles them all.
            while wake_rx.try_recv().is_ok() {}
            // Truncated and written again at once (`copytruncate`, `> app.log`), the file may
            // be longer than before by the time we look, so its length tells nothing. What was
            // read last is no longer there, though.
            if bytes_before(reader.get_ref(), pos) != seen {
                crate::diag::log(&format!(
                    "{} was rewritten: read from its start",
                    path.display()
                ));
                start_over(&mut reader, &mut pos, &mut line_start, &mut line)?;
                untold_since = None;
                if !sink.reset() {
                    return Ok(());
                }
            }
            continue;
        }

        pos += n as u64;
        grace_given = false; // the old file is still being written: it is not done yet

        // The writer may be in the middle of a line: the rest usually follows at once.
        untold_since = (!line.is_complete()).then(Instant::now);
        if line.is_complete() {
            let keep_going = sink.line(line_start, &line.text());
            line.clear();
            line_start = pos;
            if !keep_going {
                return Ok(());
            }
        }
    }
}

/// How many bytes before the read position are compared to notice a rewritten file.
const RECHECKED_BYTES: u64 = 64;

/// The last bytes before `pos` (at most `RECHECKED_BYTES`), or `None` if the file no longer
/// reaches that far. Read in place, so the reader's position stays where it is.
fn bytes_before(file: &File, pos: u64) -> Option<Vec<u8>> {
    let from = pos.saturating_sub(RECHECKED_BYTES);
    let mut bytes = vec![0; usize::try_from(pos - from).ok()?];
    file.read_exact_at(&mut bytes, from).ok()?;
    Some(bytes)
}

/// Back to the start of the file, as after a truncation.
fn start_over(
    reader: &mut BufReader<File>,
    pos: &mut u64,
    line_start: &mut u64,
    line: &mut CappedLine,
) -> io::Result<()> {
    reader.seek(SeekFrom::Start(0))?;
    *pos = 0;
    *line_start = 0;
    line.clear();
    Ok(())
}

/// `line` without its trailing `\n` / `\r\n`. Returns a sub-slice: no copy.
pub fn trim_eol(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    while end > 0 && matches!(line[end - 1], b'\n' | b'\r') {
        end -= 1;
    }
    &line[..end]
}

/// What the following thread of the main tile tells the UI.
#[derive(Debug)]
pub enum TailMsg {
    /// A complete line, and the byte offset it starts at. (Lines of a command have no file
    /// offset; theirs is 0.)
    Line { offset: u64, text: String },
    /// Lines read in one go, each with its offset (see `batch`).
    Lines(Vec<(u64, String)>),
    /// The newest line as far as it was written: it has no line ending yet. The next line is the
    /// whole of it.
    Unfinished { offset: u64, text: String },
    /// The file was truncated or replaced (log rotation). The lines already received stay, but
    /// they no longer come from the file at the path: older lines can't be read from disk.
    Rotated,
    /// The state of a command source's process, or of a pipe. Of a file only that it is waited
    /// for, or can't be read.
    Status(Status),
    /// The command asks a question (`ssh` wants a password): to be answered in the tile.
    Ask(Ask),
}

/// Where a command source (ssh, docker, kubectl, ...) is in its life.
#[derive(Debug, Clone, PartialEq, Hash)]
pub enum Status {
    Connecting,
    Connected,
    /// The file does not exist yet. It is read as soon as it does.
    Waiting,
    /// The command ended and will be started again in `in_secs` seconds.
    Retrying {
        in_secs: u64,
        why: String,
    },
    /// The command ended and will not be started again.
    Ended {
        why: String,
    },
}

/// The main tile's sink: forwards the lines, with their offsets, a batch at a time. What was
/// collected goes out at the end of the file at the latest.
struct MessageSink {
    batch: Batcher,
}

impl LineSink for MessageSink {
    fn line(&mut self, offset: u64, line: &[u8]) -> bool {
        // Fails only if the receiver was dropped, i.e. the UI has quit.
        self.batch.push(offset, crate::line::lossy(line))
    }

    fn unfinished(&mut self, offset: u64, line: &[u8]) -> bool {
        let text = crate::line::lossy(line);
        self.batch.send(TailMsg::Unfinished { offset, text })
    }

    fn appeared(&mut self) -> bool {
        self.batch.send(TailMsg::Status(Status::Connected))
    }

    fn reset(&mut self) -> bool {
        self.batch.send(TailMsg::Rotated)
    }

    fn caught_up(&mut self) -> bool {
        self.batch.flush()
    }

    fn failed(&mut self, why: String) {
        let _ = self.batch.send(TailMsg::Status(Status::Ended { why }));
    }
}

/// Follows `path` from byte offset `start` (a line start) and returns the receiving end of a
/// channel carrying its lines.
///
/// `pub` makes the function visible outside this module. Everything else is private by default.
pub fn spawn(path: &str, start: u64) -> Result<Receiver<TailMsg>> {
    // A channel has two ends: `tx` (transmitter) sends, `rx` (receiver) receives.
    let (tx, rx) = batch::channel();
    follow_file_from(
        path,
        start,
        MessageSink {
            batch: Batcher::new(tx),
        },
    )?;
    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::Unbatched;
    use std::fs::OpenOptions;
    use std::io::Write;

    const WAIT: Duration = Duration::from_secs(2);

    /// The next line, with its offset. Fails the test on a reset or a timeout.
    fn next_line(rx: &mut Unbatched) -> (u64, String) {
        match rx.recv_timeout(WAIT).expect("no message in time") {
            TailMsg::Line { offset, text } => (offset, text),
            other => panic!(
                "unexpected message: {}",
                match other {
                    TailMsg::Rotated => "rotated",
                    _ => "status",
                }
            ),
        }
    }

    #[test]
    fn follows_appended_lines_and_waits_for_complete_ones() {
        let path = std::env::temp_dir().join(format!("tilog-tail-test-{}.log", std::process::id()));
        std::fs::write(&path, "a\nb\n").unwrap();

        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 0).unwrap());
        assert_eq!(next_line(&mut rx), (0, "a".to_string()));
        assert_eq!(next_line(&mut rx), (2, "b".to_string()));

        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"c\npart").unwrap();
        assert_eq!(next_line(&mut rx), (4, "c".to_string()));
        // "part" has no newline yet: once nothing more comes, it is shown as far as it goes.
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap(),
            TailMsg::Unfinished { offset: 6, text } if text == "part"
        ));
        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_err(),
            "told once"
        );

        f.write_all(b"ial\n").unwrap();
        assert_eq!(next_line(&mut rx), (6, "partial".to_string()));

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_file_that_is_not_there_yet_is_waited_for() {
        let dir = std::env::temp_dir().join(format!("tilog-tail-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.log");
        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 0).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());

        std::fs::write(&path, "first\n").unwrap();
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap(),
            TailMsg::Status(Status::Connected)
        ));
        assert_eq!(next_line(&mut rx), (0, "first".to_string()));

        // No folder, a bare word (a mistyped name) and a wildcard are not waited for.
        for hopeless in ["no-such-folder/app.log", "prdo", "*.log", "logs/"] {
            assert!(spawn(hopeless, 0).is_err(), "{hopeless}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn can_start_in_the_middle_of_a_file() {
        let path = std::env::temp_dir().join(format!("tilog-tail-from-{}.log", std::process::id()));
        std::fs::write(&path, "skipped\nfirst\nsecond\n").unwrap();

        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 8).unwrap()); // right after "skipped\n"
        assert_eq!(next_line(&mut rx), (8, "first".to_string()));
        assert_eq!(next_line(&mut rx), (14, "second".to_string()));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_truncated_file_is_reported_and_read_from_the_start() {
        let path =
            std::env::temp_dir().join(format!("tilog-tail-trunc-{}.log", std::process::id()));
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 0).unwrap());
        for _ in 0..3 {
            next_line(&mut rx);
        }

        std::fs::write(&path, "new\n").unwrap(); // shorter than before
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            TailMsg::Rotated
        ));
        assert_eq!(next_line(&mut rx), (0, "new".to_string()));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_file_truncated_and_written_longer_at_once_is_read_from_the_start() {
        let path =
            std::env::temp_dir().join(format!("tilog-tail-rewrite-{}.log", std::process::id()));
        std::fs::write(&path, "short\n").unwrap();
        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 0).unwrap());
        next_line(&mut rx);

        // Longer than before by the time it is looked at: the length alone can't tell.
        std::fs::write(&path, "a much longer first line\n").unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            TailMsg::Rotated
        ));
        assert_eq!(
            next_line(&mut rx),
            (0, "a much longer first line".to_string()),
            "the whole line, not its end"
        );
        std::fs::remove_file(&path).unwrap();
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tilog-rotate-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The next message, whatever it is, as `line:text` or `rotated`.
    fn next_event(rx: &mut Unbatched) -> String {
        match rx
            .recv_timeout(Duration::from_secs(4))
            .expect("no message in time")
        {
            TailMsg::Line { text, .. } => format!("line:{text}"),
            TailMsg::Lines(_) => unreachable!("taken apart by Unbatched"),
            TailMsg::Unfinished { text, .. } => format!("unfinished:{text}"),
            TailMsg::Rotated => "rotated".to_string(),
            TailMsg::Status(_) => "status".to_string(),
            TailMsg::Ask(_) => "ask".to_string(),
        }
    }

    #[test]
    fn a_log_replaced_by_rotation_is_followed_to_its_successor() {
        let dir = temp_dir("rename");
        let path = dir.join("app.log");
        std::fs::write(&path, "a\nb\n").unwrap();
        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 0).unwrap());
        assert_eq!(
            (next_event(&mut rx), next_event(&mut rx)),
            ("line:a".into(), "line:b".into())
        );

        // What logrotate does: rename the log, create a new one in its place.
        let rotated = dir.join("app.log.1");
        std::fs::rename(&path, &rotated).unwrap();
        std::fs::write(&path, "c\nd\n").unwrap();
        // The program still has the old file open and writes to it for a moment.
        let mut old = OpenOptions::new().append(true).open(&rotated).unwrap();
        old.write_all(b"late\n").unwrap();

        // The line written to the old file is not lost, then the new file starts over.
        let seen: Vec<String> = (0..4).map(|_| next_event(&mut rx)).collect();
        assert_eq!(seen, ["line:late", "rotated", "line:c", "line:d"]);

        // And the new file is followed from now on.
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"e\n")
            .unwrap();
        assert_eq!(next_event(&mut rx), "line:e");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rotation_where_the_new_file_appears_a_little_later() {
        let dir = temp_dir("gap");
        let path = dir.join("app.log");
        std::fs::write(&path, "a\n").unwrap();
        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 0).unwrap());
        assert_eq!(next_event(&mut rx), "line:a");

        // Between the rename and the new file there is no file at the path at all.
        std::fs::rename(&path, dir.join("app.log.1")).unwrap();
        thread::sleep(Duration::from_millis(1500));
        std::fs::write(&path, "fresh\n").unwrap();
        assert_eq!(
            (next_event(&mut rx), next_event(&mut rx)),
            ("rotated".into(), "line:fresh".into())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_log_that_is_deleted_and_never_returns_is_simply_left_alone() {
        let dir = temp_dir("deleted");
        let path = dir.join("app.log");
        std::fs::write(&path, "a\n").unwrap();
        let mut rx = Unbatched::new(spawn(path.to_str().unwrap(), 0).unwrap());
        assert_eq!(next_event(&mut rx), "line:a");
        std::fs::remove_file(&path).unwrap();
        // Nothing arrives, and nothing breaks: the thread keeps waiting for the file.
        assert!(rx.recv_timeout(Duration::from_millis(1500)).is_err());
        std::fs::write(&path, "back\n").unwrap();
        assert_eq!(
            (next_event(&mut rx), next_event(&mut rx)),
            ("rotated".into(), "line:back".into())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trims_line_endings() {
        assert_eq!(trim_eol(b"abc\r\n"), b"abc");
        assert_eq!(trim_eol(b"abc\n"), b"abc");
        assert_eq!(trim_eol(b"\n"), b"");
        assert_eq!(trim_eol(b"abc"), b"abc");
    }
}
