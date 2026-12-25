//! End-to-end tests: the real binary in a pseudo-terminal, read back as a screen.
//!
//! The unit tests cover the parts; these cover what only shows when they run together: the
//! terminal is set up and given back, a file is followed through a rotation, commands stop when
//! tilog does (after `q` and after a signal), and what `:write` and `:save` leave behind.

#![allow(unsafe_code)]

mod harness;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use harness::{PATIENCE, Scratch, Tilog};

/// Whether the process `pid` still exists (a zombie waiting to be reaped counts as gone).
fn running(pid: i32) -> bool {
    let state = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&state.stdout);
    !state.trim().is_empty() && !state.trim_start().starts_with('Z')
}

/// Waits for the process id the quiet command writes when it starts.
fn pid_in(file: &Path) -> i32 {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        if let Some(pid) = fs::read_to_string(file)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            return pid;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("the command never wrote its pid");
}

/// Waits for `pid` to be gone; fails (after stopping it) if it is still there.
fn assert_ends(pid: i32, after: &str) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if !running(pid) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: `kill` takes two plain integers. The test's own leftover is cleaned up.
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    panic!("the command tilog started was still running {after}");
}

fn numbered_lines(count: usize) -> String {
    (1..=count).map(|n| format!("line {n}\n")).collect()
}

#[test]
fn a_file_opens_at_its_end_and_q_gives_the_terminal_back() {
    let scratch = Scratch::new("open");
    fs::write(scratch.path("app.log"), numbered_lines(5000)).unwrap();
    let mut tilog = Tilog::start(&scratch, &["app.log"]);
    tilog.keys("\r"); // open the source from the overview
    tilog.wait_for("line 5000");
    assert!(!tilog.screen().contains("line 1\n"), "opened at the end");

    tilog.keys("q");
    assert_eq!(tilog.wait_exit().code(), Some(0));
    let raw = tilog.raw_output();
    assert!(raw.contains("\x1b[?1049l"), "left the alternate screen");
    assert!(raw.contains("\x1b[?1000l"), "mouse reporting turned off");
    assert!(raw.contains("\x1b[?25h"), "cursor shown again");
}

#[test]
fn a_file_is_followed_through_a_rotation() {
    let scratch = Scratch::new("rotate");
    let log = scratch.path("app.log");
    fs::write(&log, "before rotation\n").unwrap();
    let mut tilog = Tilog::start(&scratch, &["app.log"]);
    tilog.keys("\r");
    tilog.wait_for("before rotation");

    fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(b"appended line\n")
        .unwrap();
    tilog.wait_for("appended line");

    // Rotated like logrotate does by default: renamed away, and a new file in its place.
    fs::rename(&log, scratch.path("app.log.1")).unwrap();
    fs::write(&log, "after rotation\n").unwrap();
    tilog.wait_for("after rotation");

    // And truncated in place, as `copytruncate` does.
    fs::write(&log, "after truncation\n").unwrap();
    tilog.wait_for("after truncation");
}

#[test]
fn write_saves_the_lines_of_the_tile() {
    let scratch = Scratch::new("write");
    fs::write(scratch.path("app.log"), numbered_lines(20)).unwrap();
    let mut tilog = Tilog::start(&scratch, &["app.log"]);
    tilog.keys("\r");
    tilog.wait_for("line 20");
    tilog.command("write saved.txt");
    tilog.wait_for("wrote 20 lines");
    assert_eq!(
        fs::read_to_string(scratch.path("saved.txt")).unwrap(),
        numbered_lines(20)
    );

    // Not over an existing file, unless asked.
    tilog.command("write saved.txt");
    tilog.wait_for("exists: :write -f replaces it");
}

#[test]
fn a_saved_session_opens_the_same_sources_again() {
    let scratch = Scratch::new("session");
    fs::write(scratch.path("first.log"), "from the first log\n").unwrap();
    fs::write(scratch.path("second.log"), "from the second log\n").unwrap();
    let mut tilog = Tilog::start(&scratch, &["first.log", "second.log"]);
    tilog.wait_for("from the second log");
    tilog.command("save e2e");
    tilog.wait_for("saved");
    tilog.keys("q");
    assert_eq!(tilog.wait_exit().code(), Some(0));
    assert!(scratch.path("config/tilog/sessions/e2e.toml").exists());

    let tilog = Tilog::start(&scratch, &["-s", "e2e"]);
    tilog.wait_for("from the first log");
    tilog.wait_for("from the second log");
}

#[test]
fn new_asks_to_save_and_continue_brings_back_what_was_open() {
    let scratch = Scratch::new("continue");
    fs::write(scratch.path("first.log"), "from the first log\n").unwrap();
    fs::write(scratch.path("second.log"), "from the second log\n").unwrap();
    let mut tilog = Tilog::start(&scratch, &["first.log", "second.log"]);
    tilog.wait_for("from the second log");

    // Not saved: :new asks, y asks for a name, and once saved the new session starts. (Enter
    // on `new` in the menu waits for its optional name; Enter again runs it.)
    tilog.command("new");
    tilog.keys("\r");
    tilog.wait_for("save current session? (y/n, Esc cancels)");
    tilog.keys("y");
    tilog.keys("both\r");
    tilog.wait_for("new session");
    assert!(scratch.path("config/tilog/sessions/both.toml").exists());

    // Loading it asks nothing: nothing is open that isn't saved.
    tilog.command("load both");
    tilog.wait_for("loaded session both");
    tilog.keys("q");
    assert_eq!(tilog.wait_exit().code(), Some(0));
    assert!(scratch.path("state/tilog/last.toml").exists());

    let tilog = Tilog::start(&scratch, &["--continue"]);
    tilog.wait_for("continued last session");
    tilog.wait_for("from the first log");
    tilog.wait_for("both · 2 sources");
}

/// Keys and lines wake the same loop: lines that never stop must not keep the keys waiting.
#[test]
fn keys_are_answered_while_lines_pour_in() {
    let scratch = Scratch::new("flood");
    let mut tilog = Tilog::start(&scratch, &["cmd:yes 'INFO flood of lines'"]);
    tilog.wait_for("INFO flood of lines");
    tilog.keys(":");
    tilog.wait_for("Commands");
    tilog.keys("\x1b");
    tilog.keys(" "); // any key that is no part of an escape sequence
    tilog.keys("?");
    tilog.wait_for("Help");
    tilog.keys("\x1b");
    tilog.keys("q");
    assert_eq!(tilog.wait_exit().code(), Some(0));
}

/// The question comes from a thread of its own, and so does its answer's way back. `ssh` is a
/// stand-in on `PATH` that refuses until it may ask, as a host without a key does.
#[test]
fn an_ssh_password_is_asked_for_in_the_tile() {
    let scratch = Scratch::new("ssh-password");
    let bin = scratch.path("bin");
    fs::create_dir_all(&bin).unwrap();
    let ssh = bin.join("ssh");
    fs::write(
        &ssh,
        "#!/bin/sh\n\
         if [ -z \"$SSH_ASKPASS\" ]; then\n\
           echo 'me@web1: Permission denied (publickey,password).' >&2; exit 255\n\
         fi\n\
         answer=$(\"$SSH_ASKPASS\" \"me@web1's password: \")\n\
         [ \"$answer\" = sesame ] && echo 'the log of web1'\n\
         exec sleep 60\n",
    )
    .unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    for source in [
        "ssh:web1:/var/log/app.log",
        "ssh:web1:docker:api",
        "ssh:web1:cmd:journalctl -f",
    ] {
        let mut tilog = Tilog::start_with(&scratch, &[source], &[("PATH", &path)]);
        tilog.wait_for("me@web1's password:");
        tilog.keys("sesame\r");
        tilog.wait_for("the log of web1");
        assert!(!tilog.screen().contains("sesame"), "never shown");
    }
}

/// The terminal is tilog's own: a command that reaches for it could read the keys or draw over
/// the screen, and an interactive shell (`cmd:zsh -ic myalias`) is stopped by the system.
#[test]
fn a_command_cannot_reach_the_terminal() {
    let scratch = Scratch::new("no-terminal");
    let source = "cmd:(: < /dev/tty) 2> /dev/null && echo it-has-one || echo it-has-none";
    let tilog = Tilog::start(&scratch, &[source]);
    // The source text is in no title, only the output is on the screen.
    tilog.wait_for("finished");
    let screen = tilog.screen();
    assert!(screen.contains("it-has-none"), "{screen}");
}

#[test]
fn a_command_stops_when_tilog_quits() {
    let scratch = Scratch::new("quit-stops");
    let (script, pid_file) = scratch.quiet_command();
    let source = format!("cmd:{}", script.display());
    let mut tilog = Tilog::start(&scratch, &[&source]);
    tilog.wait_for("quiet-command-started");
    let pid = pid_in(&pid_file);

    tilog.keys("q");
    assert_eq!(tilog.wait_exit().code(), Some(0));
    assert_ends(pid, "after q");
}

#[test]
fn a_closed_terminal_or_kill_stops_the_commands_too() {
    for (signal, name) in [(libc::SIGHUP, "SIGHUP"), (libc::SIGTERM, "SIGTERM")] {
        let scratch = Scratch::new(&format!("signal-{signal}"));
        let (script, pid_file) = scratch.quiet_command();
        let source = format!("cmd:{}", script.display());
        let mut tilog = Tilog::start(&scratch, &[&source]);
        tilog.wait_for("quiet-command-started");
        let pid = pid_in(&pid_file);

        tilog.signal(signal);
        assert_eq!(tilog.wait_exit().code(), Some(128 + signal), "{name}");
        assert_ends(pid, &format!("after {name}"));
    }
}

/// Only Linux can promise this: the kernel kills the command when its parent dies. It is the
/// command tilog starts itself (here `ssh`, a stand-in on `PATH`); see `die_with_us`.
#[cfg(target_os = "linux")]
#[test]
fn even_kill_9_leaves_no_ssh_behind_on_linux() {
    let scratch = Scratch::new("kill-9");
    let (script, pid_file) = scratch.quiet_command();
    let bin = scratch.path("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::rename(&script, bin.join("ssh")).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut tilog = Tilog::start_with(&scratch, &["ssh:web1:/var/log/app.log"], &[("PATH", &path)]);
    tilog.wait_for("quiet-command-started");
    let pid = pid_in(&pid_file);

    tilog.signal(libc::SIGKILL);
    tilog.wait_exit();
    assert_ends(pid, "after kill -9");
}

#[test]
fn tilog_log_records_what_happened_but_no_log_lines() {
    let scratch = Scratch::new("diag");
    let script = scratch.path("failing.sh");
    fs::write(
        &script,
        "#!/bin/sh\necho private-log-line\necho broken >&2\nexit 3\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let log = scratch.path("diag.log");
    let source = format!("cmd:{}", script.display());
    let mut tilog = Tilog::start_with(
        &scratch,
        &[&source],
        &[("TILOG_LOG", log.to_str().unwrap())],
    );
    tilog.wait_for("private-log-line");
    tilog.wait_for("retry in");
    tilog.keys("q");
    assert_eq!(tilog.wait_exit().code(), Some(0));

    let text = fs::read_to_string(&log).unwrap();
    // The log starts with what `--version` says, as bug reports have either.
    let version = std::process::Command::new(env!("CARGO_BIN_EXE_tilog"))
        .arg("--version")
        .output()
        .unwrap();
    let version = String::from_utf8(version.stdout).unwrap();
    assert!(version.starts_with(concat!("tilog ", env!("CARGO_PKG_VERSION"))));
    for expected in [
        format!("{} started", version.trim_end()).as_str(),
        ": starting",
        "ended: exit 3",
        "trying again in",
    ] {
        assert!(
            text.contains(expected),
            "{expected:?} missing from:\n{text}"
        );
    }
    assert!(
        text.trim_end().ends_with("] ended"),
        "the end is noted:\n{text}"
    );
    assert!(
        !text.contains("private-log-line") && !text.contains("broken"),
        "no log lines in it:\n{text}"
    );
}

#[test]
fn output_into_a_pipe_is_refused_with_a_plain_message() {
    let scratch = Scratch::new("pipe");
    fs::write(scratch.path("app.log"), "x\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tilog"))
        .arg("app.log")
        .current_dir(&scratch.0)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("must be a terminal"), "{stderr}");
    assert!(
        output.stdout.is_empty(),
        "no escape codes written into the pipe"
    );
}

#[test]
fn a_missing_file_is_refused_before_the_screen_is_drawn() {
    let scratch = Scratch::new("missing");
    let mut tilog = Tilog::start(&scratch, &["no-such-folder/no-such.log"]);
    assert_eq!(tilog.wait_exit().code(), Some(1));
    // The reader thread may still be taking in the last bytes.
    thread::sleep(Duration::from_millis(200));
    let raw = tilog.raw_output();
    assert!(raw.contains("no-such.log"), "{raw}");
    assert!(
        !raw.contains("\x1b[?1049h"),
        "the screen was never taken over"
    );
}
