//! A command as a log source: runs `ssh`, `docker logs`, `kubectl logs` or any command, reads
//! its output as lines, and starts it again when it ends.
//!
//! One *supervisor* thread per source does the work. Dropping the `StreamGuard` kills the
//! command's whole process group right away, so closing a tile or quitting never leaves an
//! `ssh` or `kubectl` running in the background.

use std::io::{ErrorKind, PipeReader, Read};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

mod ending;

use self::ending::{explain_exit, last_line_of, ssh_refusal};
use crate::askpass::{Remembered, Server};
use crate::batch::{self, Batcher};
use crate::diag;
use crate::line::{CappedLine, has_news_within};
use crate::overlap::Overlap;
use crate::spec::{CommandSpec, Restart, WAITING_MARK};
use crate::tail::{Status, TailMsg};
use crate::wake::ScreenSender;

/// The wait before restarting doubles each time, up to this many seconds.
const MAX_BACKOFF_SECS: u64 = 30;

/// A run at least this long counts as healthy: the next wait starts from 1 s again.
const HEALTHY_AFTER: Duration = Duration::from_secs(10);

/// Added to "how long we were gone" when asking docker or kubectl to replay what was missed.
const SINCE_MARGIN: Duration = Duration::from_secs(2);

/// How long to wait before starting a command again: 1, 2, 4, 8, 16, then 30 seconds, for as
/// long as it keeps failing. A run that lasted `HEALTHY_AFTER` or more counts as a working
/// connection that dropped, not as a failure to connect, and starts the waits over at 1 second.
struct Backoff {
    attempt: u32,
}

impl Backoff {
    fn new() -> Self {
        Self { attempt: 0 }
    }

    /// The seconds to wait after a run that lasted `ran_for`.
    fn next_delay(&mut self, ran_for: Duration) -> u64 {
        if ran_for >= HEALTHY_AFTER {
            self.attempt = 0;
        }
        let delay = (1u64 << self.attempt.min(5)).min(MAX_BACKOFF_SECS);
        self.attempt += 1;
        delay
    }
}

/// Owned by the tile. Dropping it stops the source.
pub struct StreamGuard {
    shared: Arc<Shared>,
}

/// What the guard and the supervisor thread share: whether to stop, and the running command,
/// so that the guard can kill it from the outside.
struct Shared {
    stop: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Kill now, on this thread. Waiting for the supervisor would not do: when the program
        // exits, its threads are cut off before they get to clean up.
        if let Ok(mut slot) = self.shared.child.lock()
            && let Some(child) = slot.as_mut()
        {
            kill_group(child);
        }
    }
}

/// Kills the command and everything it started: it leads its own process group, and the signal
/// goes to the group (`sh -c 'a | b'` has helpers that a plain `kill` of the shell would leave).
fn kill_group(child: &mut Child) {
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: `killpg` takes two plain integers and has no memory-safety requirements.
        // It fails (and we ignore that) if the group is already gone.
        #[allow(unsafe_code)]
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// Starts supervising `spec`. Lines and status changes arrive on the returned channel.
pub fn spawn(spec: CommandSpec, initial_lines: usize) -> (Receiver<TailMsg>, StreamGuard) {
    let (tx, rx) = batch::channel();
    let shared = Arc::new(Shared {
        stop: AtomicBool::new(false),
        child: Mutex::new(None),
    });
    let guard = StreamGuard {
        shared: shared.clone(),
    };
    thread::spawn(move || supervise(&spec, initial_lines, &tx, &shared));
    (rx, guard)
}

/// How one run of the command ended.
enum Outcome {
    /// Stopped by the guard, or the UI is gone. Nothing more to do.
    Stopped,
    /// It could not be started at all (program not installed, ...). Retrying won't help.
    CannotStart(String),
    /// It ran and ended.
    Ended { success: bool, why: String },
    /// A login question was left unanswered (Esc): not tried again by itself.
    GaveUp,
}

fn supervise(
    spec: &CommandSpec,
    initial_lines: usize,
    tx: &ScreenSender<TailMsg>,
    shared: &Shared,
) {
    let stop = &shared.stop;
    let send_status = |status: Status| tx.send(TailMsg::Status(status)).is_ok();
    let name = spec.describe();
    let note = |what: &str| diag::log(&format!("{name}: {what}"));
    let mut backoff = Backoff::new();
    let mut gone_since: Option<Instant> = None;
    // Does an ssh login get to ask questions? Not at first: a host with a key just logs in. Only
    // a refused login turns it on, and then it stays on for the reconnects.
    let mut asking = false;
    let remembered = Remembered::default();
    let mut overlap = Overlap::default();

    while !stop.load(Ordering::SeqCst) {
        if !send_status(Status::Connecting) {
            return;
        }
        let since = gone_since.map(|moment| moment.elapsed() + SINCE_MARGIN);
        note(&match since {
            Some(since) => format!("starting again, catching up {}s", since.as_secs()),
            None => "starting".to_string(),
        });
        if since.is_some() {
            overlap.reconnected(spec.resends());
        }
        let started = Instant::now();

        let (success, why) = match run_once(
            spec,
            initial_lines,
            since,
            asking.then_some(&remembered),
            tx,
            shared,
            &mut overlap,
        ) {
            Outcome::Stopped => return note("stopped"),
            Outcome::CannotStart(why) => {
                note(&format!("cannot start: {why}"));
                send_status(Status::Ended { why });
                return;
            }
            Outcome::Ended { success, why } => {
                // Merged output: the reason may be a line of the log, which stays out of there.
                let noted = match why.split_once(": ") {
                    Some((status, _)) if spec.merges_stderr() => status,
                    _ => &why,
                };
                note(&format!("ended: {noted}"));
                (success, why)
            }
            Outcome::GaveUp => {
                note("login given up");
                let text = "── login given up: add the source again to log in ──".to_string();
                let _ = tx.send(TailMsg::Line { offset: 0, text });
                send_status(Status::Ended {
                    why: "login given up".to_string(),
                });
                return;
            }
        };

        // Some failures do not go away by trying again, and trying again is harmful: a refused
        // login repeated every few seconds is what makes `fail2ban` lock an address out.
        if let Some(host) = spec.ssh_host()
            && let Some(refusal) = ssh_refusal(&why, host)
        {
            if !asking {
                // So far ssh was told never to ask. Now it may: the question appears in the
                // tile, and the answer is typed there.
                asking = true;
                continue;
            }
            note(&format!("not logging in again: {}", refusal.short));
            for text in refusal.explanation {
                let _ = tx.send(TailMsg::Line { offset: 0, text });
            }
            send_status(Status::Ended { why: refusal.short });
            return;
        }

        // A command that is done stays done; a failure of one that is not restarted is shown as
        // it is, with the explanation the tool printed.
        let restart = spec.restart();
        if (success && restart == Restart::OnFailure) || restart == Restart::Never {
            send_status(Status::Ended {
                why: if success { "finished".to_string() } else { why },
            });
            return;
        }

        // Wait, then start again.
        let delay = backoff.next_delay(started.elapsed());
        note(&format!("trying again in {delay}s"));
        gone_since = Some(Instant::now());

        for remaining in (1..=delay).rev() {
            if !send_status(Status::Retrying {
                in_secs: remaining,
                why: why.clone(),
            }) {
                return;
            }
            if sleep_unless_stopped(Duration::from_secs(1), stop) {
                return;
            }
        }
        // A marker in the log itself, so a gap is not a mystery. (Lines sent again after it are
        // left out: see `overlap`.)
        let marker = format!("── connection lost ({why}), reconnecting ──");
        if tx
            .send(TailMsg::Line {
                offset: 0,
                text: marker,
            })
            .is_err()
        {
            return;
        }
    }
}

/// Sleeps in short steps. Returns `true` if the source was stopped meanwhile.
fn sleep_unless_stopped(total: Duration, stop: &AtomicBool) -> bool {
    let step = Duration::from_millis(100);
    let mut slept = Duration::ZERO;
    while slept < total {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        thread::sleep(step);
        slept += step;
    }
    stop.load(Ordering::SeqCst)
}

/// Starts the command once and reads it to the end.
fn run_once(
    spec: &CommandSpec,
    initial_lines: usize,
    since: Option<Duration>,
    // Where to remember a password, if ssh may ask questions this time.
    asking: Option<&Remembered>,
    tx: &ScreenSender<TailMsg>,
    shared: &Shared,
    // Leaves out what a reconnected command sends again.
    overlap: &mut Overlap,
) -> Outcome {
    let (stop, slot) = (&shared.stop, &shared.child);
    // `answers`: the questions of ssh are answered while the command runs, so the server for
    // them lives as long as this run.
    let (mut command, answers, merged_reader) =
        match prepare(spec, initial_lines, since, asking, tx) {
            Ok(prepared) => prepared,
            Err(why) => return Outcome::CannotStart(why),
        };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let program = command.get_program().to_string_lossy().into_owned();
            return Outcome::CannotStart(match e.kind() {
                ErrorKind::NotFound => format!("{program} is not installed"),
                _ => format!("cannot start {program}: {e}"),
            });
        }
    };
    // `command` still holds our copies of the pipe's write end. Dropping it lets the reader see
    // the end of the output once the child is gone.
    drop(command);

    let stdout: Box<dyn Output> = match merged_reader {
        Some(reader) => Box::new(reader),
        None => Box::new(child.stdout.take().expect("stdout was piped")),
    };
    let stderr_reader = child.stderr.take().map(last_line_of);
    // Held until this function returns: closing it is how the remote side learns we are gone.
    let _stdin = child.stdin.take();

    // Hand the child to the guard, so it can kill it from the outside.
    if let Ok(mut held) = slot.lock() {
        *held = Some(child);
    }
    if stop.load(Ordering::SeqCst) {
        if let Ok(mut held) = slot.lock()
            && let Some(child) = held.as_mut()
        {
            kill_group(child);
        }
        return Outcome::Stopped;
    }
    if tx.send(TailMsg::Status(Status::Connected)).is_err() {
        return Outcome::Stopped;
    }

    let merged = spec.merges_stderr();
    let Some(last_output) = forward_output(stdout, tx, spec, overlap) else {
        return Outcome::Stopped; // the guard is dropping us anyway
    };

    // The output ended. Reap the process and find out why.
    let child = slot.lock().ok().and_then(|mut held| held.take());
    let status = child.map(|mut child| child.wait());
    if stop.load(Ordering::SeqCst) {
        return Outcome::Stopped;
    }
    if answers.as_ref().is_some_and(Server::gave_up) {
        return Outcome::GaveUp;
    }
    let last_stderr = stderr_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    // With stderr merged into the output, the tool's own error message (docker's "No such
    // container") is among the lines: the last one explains a failed exit.
    let last_output = if merged { last_output } else { String::new() };
    let (success, why) = explain_exit(status, &last_stderr, &last_output);
    Outcome::Ended { success, why }
}

/// The command of one run, ready to be started: arguments, a session of its own, and the
/// wiring of its input and output. With `asking`, ssh may ask questions, and the server that
/// answers them comes back too. With merged output, so does the end of the pipe to read.
fn prepare(
    spec: &CommandSpec,
    initial_lines: usize,
    since: Option<Duration>,
    asking: Option<&Remembered>,
    tx: &ScreenSender<TailMsg>,
) -> Result<(Command, Option<Server>, Option<PipeReader>), String> {
    let argv = spec.argv_with(initial_lines, since, asking.is_some());
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]);
    let mut answers = None;
    if let Some(remembered) = asking {
        let server = Server::start(tx.clone(), remembered.clone())
            .map_err(|e| format!("cannot prepare the login question: {e}"))?;
        command.envs(server.env());
        answers = Some(server);
    }
    // A session of its own, so without a terminal: the screen is drawn on ours. ssh must ask the
    // helper, not read the answer from it, and an interactive shell (`cmd:zsh -ic myalias`)
    // would be stopped by the system for reaching for it. It is also its own process group,
    // which is what `kill_group` needs.
    #[allow(unsafe_code)]
    // SAFETY: `setsid` is async-signal-safe, which is all `pre_exec` asks of its closure.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    die_with_us(&mut command);
    command.stdin(if spec.keeps_stdin_open() {
        Stdio::piped()
    } else {
        Stdio::null()
    });

    // Output wiring. Merged: one pipe receives both streams. Separate: two pipes, and stderr
    // is only read for the last line, which explains a failure.
    let mut merged_reader = None;
    if spec.merges_stderr() {
        let pipe_error = |e: std::io::Error| format!("cannot create a pipe: {e}");
        let (reader, writer) = std::io::pipe().map_err(pipe_error)?;
        let writer_copy = writer.try_clone().map_err(pipe_error)?;
        command.stdout(writer_copy).stderr(writer);
        merged_reader = Some(reader);
    } else {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    Ok((command, answers, merged_reader))
}

/// On Linux the kernel kills the command if tilog dies without cleaning up (`kill -9`, a crash):
/// the one way out that `Drop` and the signal handlers in `signals` can't cover. (It fires when
/// the *thread* that started the command ends; that thread reads the command until it is gone.)
/// It reaches the command tilog starts, which is `ssh`, `docker` or `kubectl` itself; what a
/// `cmd:` shell starts in turn, and every command on other systems, ends at its next write into
/// the closed pipe instead.
#[cfg(target_os = "linux")]
fn die_with_us(command: &mut Command) {
    let parent = std::process::id();
    #[allow(unsafe_code)]
    // SAFETY: `prctl`, `getppid` and `_exit` are async-signal-safe, which is all `pre_exec`
    // asks of its closure.
    unsafe {
        command.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            // tilog may have died before the line above: then nobody is reading anyway.
            if u32::try_from(libc::getppid()).ok() != Some(parent) {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn die_with_us(_: &mut Command) {}

/// The end of a pipe that the output of a command is read from.
trait Output: Read + AsFd + Send {}
impl<T: Read + AsFd + Send> Output for T {}

/// Sends every line of the command's output to the screen, until the output ends. Returns the
/// last line that is not blank (with merged output, it may explain a failure), or `None` if
/// the screen is gone.
///
/// A remote file that is missing is said by the host in place of a line: the source is waiting
/// for it then, until the first line comes.
fn forward_output(
    output: Box<dyn Output>,
    tx: &ScreenSender<TailMsg>,
    spec: &CommandSpec,
    overlap: &mut Overlap,
) -> Option<String> {
    let (merged, marks) = (spec.merges_stderr(), spec.marks_a_missing_file());
    let mut waiting = false;
    let mut reader = crate::line::reader(output);
    let mut line = CappedLine::new();
    let mut last_output = String::new();
    // A batch at a time, and what was collected goes out once everything read so far is used up:
    // the next read may wait for the command, and the lines must not wait with it.
    let mut batch = Batcher::new(tx.clone());
    let send =
        |batch: &mut Batcher, lines: Vec<String>| lines.into_iter().all(|text| batch.push(0, text));
    loop {
        line.clear();
        // Lines held back as possible repeats: when nothing follows them, it is decided.
        if reader.buffer().is_empty()
            && let Some(patience) = overlap.patience()
            && !has_news_within(reader.get_ref(), patience)
            && !(send(&mut batch, overlap.settle()) && batch.flush())
        {
            return None;
        }
        let read = line.read_from_pipe(&mut reader, |text| {
            // While lines are held back as possible repeats, this one waits with them. If the
            // screen is gone, sending the whole line tells.
            if !overlap.is_checking() {
                if std::mem::take(&mut waiting) {
                    let _ = batch.send(TailMsg::Status(Status::Connected));
                }
                let _ = batch.send(TailMsg::Unfinished { offset: 0, text });
            }
        });
        match read {
            Ok(0) | Err(_) => {
                let sent = send(&mut batch, overlap.flush());
                return (sent && batch.flush()).then_some(last_output);
            }
            Ok(_) => {
                let text = line.to_text();
                if marks && text == WAITING_MARK {
                    waiting = true;
                    if !batch.send(TailMsg::Status(Status::Waiting)) {
                        return None;
                    }
                    continue;
                }
                if std::mem::take(&mut waiting) && !batch.send(TailMsg::Status(Status::Connected)) {
                    return None;
                }
                if merged && !text.trim().is_empty() {
                    last_output.clone_from(&text);
                }
                let shown = if line.is_complete() {
                    overlap.take(text)
                } else {
                    overlap.cut_off(text)
                };
                if !send(&mut batch, shown) || (reader.buffer().is_empty() && !batch.flush()) {
                    return None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::Unbatched;
    use crate::spec::SourceSpec;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_stopped_command_is_not_explained_by_its_last_log_line() {
        let exited = |raw: i32| Some(Ok(ExitStatus::from_raw(raw)));
        let log_line = "2026-10-18T19:15:32Z INFO tick 119";
        // A failure: the tool's last words say why (docker's "No such container").
        assert_eq!(
            explain_exit(exited(1 << 8), "", "Error: No such container: api"),
            (false, "exit 1: Error: No such container: api".to_string())
        );
        // ssh can't log in: its reason is among the output, too, for a command on the host.
        let refused = "me@web1: Permission denied (publickey).";
        assert_eq!(
            explain_exit(exited(255 << 8), "", refused),
            (false, format!("exit 255: {refused}"))
        );
        // docker exits 143 when it gets SIGTERM; killed by a signal is the same story.
        assert_eq!(
            explain_exit(exited(143 << 8), "", log_line),
            (false, "exit 143".to_string())
        );
        assert_eq!(
            explain_exit(exited(libc::SIGTERM), "", log_line),
            (false, "killed by a signal".to_string())
        );
    }

    fn raw(command: &str) -> CommandSpec {
        match SourceSpec::parse(&format!("cmd:{command}")).unwrap() {
            SourceSpec::Command(spec) => spec,
            _ => unreachable!(),
        }
    }

    /// The next message, as a short string: `line:text`, `status:...`.
    fn next(rx: &mut Unbatched) -> String {
        match rx.recv_timeout(WAIT).expect("no message in time") {
            TailMsg::Line { text, .. } => format!("line:{text}"),
            TailMsg::Lines(_) => unreachable!("taken apart by Unbatched"),
            TailMsg::Unfinished { text, .. } => format!("unfinished:{text}"),
            TailMsg::Rotated => "rotated".to_string(),
            TailMsg::Status(Status::Waiting) => "waiting".to_string(),
            TailMsg::Status(Status::Connecting) => "connecting".to_string(),
            TailMsg::Status(Status::Connected) => "connected".to_string(),
            TailMsg::Status(Status::Retrying { why, .. }) => format!("retrying:{why}"),
            TailMsg::Status(Status::Ended { why }) => format!("ended:{why}"),
            TailMsg::Ask(ask) => format!("ask:{}", ask.prompt),
        }
    }

    #[test]
    fn the_wait_grows_while_it_keeps_failing_and_stops_at_thirty_seconds() {
        let mut backoff = Backoff::new();
        let quick = Duration::from_millis(300);
        let waits: Vec<u64> = (0..8).map(|_| backoff.next_delay(quick)).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);
    }

    #[test]
    fn a_connection_that_held_for_ten_seconds_starts_the_waits_over() {
        let mut backoff = Backoff::new();
        let quick = Duration::from_secs(1);
        for _ in 0..5 {
            backoff.next_delay(quick); // 1, 2, 4, 8, 16
        }
        // It connected, ran for a while, then dropped: that is not a failure to connect.
        assert_eq!(backoff.next_delay(HEALTHY_AFTER), 1);
        assert_eq!(
            backoff.next_delay(quick),
            2,
            "and the growth starts again from there"
        );

        // Just under the limit does not count as healthy.
        let mut backoff = Backoff::new();
        for _ in 0..3 {
            backoff.next_delay(quick);
        }
        assert_eq!(
            backoff.next_delay(HEALTHY_AFTER - Duration::from_millis(1)),
            8
        );
    }

    #[test]
    fn reads_lines_and_ends_when_a_command_finishes_successfully() {
        let (rx, _guard) = spawn(raw("printf 'a\\nb\\npartial'"), 100);
        let mut rx = Unbatched::new(rx);
        let seen: Vec<String> = (0..6).map(|_| next(&mut rx)).collect();
        assert_eq!(
            seen,
            [
                "connecting",
                "connected",
                "line:a",
                "line:b",
                "line:partial",
                "ended:finished"
            ]
        );
    }

    #[test]
    fn a_failing_command_is_restarted_and_its_stderr_explains_why() {
        let (rx, _guard) = spawn(raw("echo out; echo oops >&2; exit 3"), 100);
        let mut rx = Unbatched::new(rx);
        assert_eq!(next(&mut rx), "connecting");
        assert_eq!(next(&mut rx), "connected");
        // Shown as it comes, in its place among the other lines.
        assert_eq!(next(&mut rx), "line:out");
        assert_eq!(next(&mut rx), "line:oops");
        assert_eq!(next(&mut rx), "retrying:exit 3: oops");
        // One second later it runs again, with a marker in the log first.
        let mut messages = Vec::new();
        for _ in 0..4 {
            messages.push(next(&mut rx));
        }
        assert!(
            messages
                .iter()
                .any(|m| m.starts_with("line:── connection lost (exit 3: oops)"))
        );
        assert!(
            messages.contains(&"line:out".to_string()),
            "second run: {messages:?}"
        );
    }

    #[test]
    fn with_merged_streams_the_last_line_explains_a_failure() {
        let spec = raw("echo started; echo 'Error: No such container: x' >&2; exit 1");
        let (rx, _guard) = spawn(spec, 10);
        let mut rx = Unbatched::new(rx);
        let events: Vec<String> = (0..5).map(|_| next(&mut rx)).collect();
        assert!(
            events
                .iter()
                .any(|e| e == "retrying:exit 1: Error: No such container: x"),
            "{events:?}"
        );
    }

    #[test]
    fn a_missing_program_ends_the_source_instead_of_retrying_forever() {
        // `sh` exists, but the spec below runs a program that doesn't: use a docker-less path.
        let spec = match SourceSpec::parse("docker:x").unwrap() {
            SourceSpec::Command(spec) => spec,
            _ => unreachable!(),
        };
        // Only meaningful where docker is not installed; there the source must end at once.
        if std::process::Command::new("docker")
            .arg("--version")
            .output()
            .is_err()
        {
            let (rx, _guard) = spawn(spec, 10);
            let mut rx = Unbatched::new(rx);
            assert_eq!(next(&mut rx), "connecting");
            assert!(next(&mut rx).starts_with("ended:docker is not installed"));
        }
    }

    #[test]
    fn a_missing_remote_file_is_waited_for_until_its_first_line() {
        let messages = |source: &str, output: &str| {
            let SourceSpec::Command(spec) = SourceSpec::parse(source).unwrap() else {
                unreachable!()
            };
            let (reader, mut writer) = std::io::pipe().unwrap();
            std::io::Write::write_all(&mut writer, output.as_bytes()).unwrap();
            drop(writer);
            let (tx, rx) = batch::channel();
            forward_output(Box::new(reader), &tx, &spec, &mut Overlap::default());
            drop(tx);
            let mut seen = Vec::new();
            for message in rx.try_iter() {
                match message {
                    TailMsg::Lines(lines) => seen.extend(lines.into_iter().map(|(_, text)| text)),
                    TailMsg::Status(status) => seen.push(format!("{status:?}")),
                    _ => {}
                }
            }
            seen
        };
        let output = format!("old\n{WAITING_MARK}\nfirst\nsecond\n");
        assert_eq!(
            messages("ssh:h:/x.log", &output),
            ["old", "Waiting", "Connected", "first", "second"]
        );
        // Only a file is waited for: in the output of a command it is a line like any other.
        assert_eq!(
            messages("cmd:x", &output),
            ["old", WAITING_MARK, "first", "second"]
        );
    }

    #[test]
    fn merged_streams_carry_stderr_lines_too() {
        let spec = raw("echo to-out; echo to-err >&2");
        let (rx, _guard) = spawn(spec, 10);
        let mut rx = Unbatched::new(rx);
        let mut lines: Vec<String> = (0..5)
            .map(|_| next(&mut rx))
            .filter(|m| m.starts_with("line:"))
            .collect();
        lines.sort();
        assert_eq!(lines, ["line:to-err", "line:to-out"]);
    }

    /// Whether process `pid` still exists.
    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn what_was_written_while_the_connection_was_down_comes_after_it_once() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("tilog-gap-{}.log", std::process::id()));
        std::fs::write(&path, "a\nb\n").unwrap();
        // `tail` on this machine, started and started again as it is on another host.
        let spec = SourceSpec::parse(path.to_str().unwrap()).unwrap();
        let SourceSpec::Command(spec) = spec.with_rotated(1).unwrap() else {
            unreachable!()
        };
        let (rx, guard) = spawn(spec, 100);
        let mut rx = Unbatched::new(rx);
        while next(&mut rx) != "line:b" {}

        if let Some(child) = guard.shared.child.lock().unwrap().as_mut() {
            kill_group(child); // the connection drops
        }
        while !next(&mut rx).starts_with("retrying") {}
        let mut log = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        log.write_all(b"c\n").unwrap();
        while !next(&mut rx).contains("connection lost") {}
        while next(&mut rx) != "connected" {}
        assert_eq!(
            next(&mut rx),
            "line:c",
            "neither lost, nor after a and b again"
        );
        log.write_all(b"d\n").unwrap();
        assert_eq!(next(&mut rx), "line:d");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn dropping_the_guard_kills_the_command_and_its_helpers() {
        let pid_file =
            std::env::temp_dir().join(format!("tilog-stream-pid-{}", std::process::id()));
        let helper_file =
            std::env::temp_dir().join(format!("tilog-stream-helper-{}", std::process::id()));
        // A shell that starts a helper in the background, records both pids, and waits.
        let script = format!(
            "sleep 60 & echo $! > {}; echo $$ > {}; echo started; wait",
            helper_file.display(),
            pid_file.display()
        );
        let (rx, guard) = spawn(raw(&script), 10);
        let mut rx = Unbatched::new(rx);
        while next(&mut rx) != "line:started" {}

        let shell = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .to_string();
        let helper = std::fs::read_to_string(&helper_file)
            .unwrap()
            .trim()
            .to_string();
        assert!(alive(&shell) && alive(&helper));

        drop(guard);
        let deadline = Instant::now() + Duration::from_secs(3);
        while (alive(&shell) || alive(&helper)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!alive(&shell), "the shell must be gone");
        assert!(!alive(&helper), "so must the helper it started");
        let _ = std::fs::remove_file(&pid_file);
        let _ = std::fs::remove_file(&helper_file);
    }

    #[test]
    fn a_refused_login_or_an_untrusted_host_is_not_retried_but_a_lost_connection_is() {
        let refused =
            ssh_refusal("exit 255: Permission denied (publickey,password).", "web1").unwrap();
        assert!(refused.short.starts_with("login refused"));
        assert!(refused.short.chars().count() <= 44, "fits the title");
        let story = refused.explanation.join(" ");
        assert!(story.contains("ssh-copy-id web1") && story.contains("once"));

        let host_key = ssh_refusal("exit 255: Host key verification failed.", "web1").unwrap();
        assert!(host_key.short.contains("ssh web1"));

        // A dropped connection or an unreachable host may come back: those are retried.
        assert!(ssh_refusal("exit 255: Connection timed out", "web1").is_none());
        // Said by a command on the host: the login worked.
        assert!(ssh_refusal("exit 1: /var/log/x: Permission denied", "web1").is_none());
        assert!(ssh_refusal("exit 255: Could not resolve hostname web1", "web1").is_none());
        assert!(ssh_refusal("exit 255: Connection refused", "web1").is_none());
    }
}
