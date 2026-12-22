//! Why a command ended, said for the tile's title and the log: its exit status with the last
//! line it wrote, and whether an ssh login was refused (then it is not tried again).

use std::io::BufReader;
use std::os::unix::process::ExitStatusExt;
use std::process::{ChildStderr, ExitStatus};
use std::thread;

use crate::line::CappedLine;

/// Why an ssh login will not be tried again.
pub(super) struct Refusal {
    /// For the title: short, and about what to do.
    pub(super) short: String,
    /// For the log: the whole story, one line each.
    pub(super) explanation: Vec<String>,
}

/// If `why` (the end of ssh's error message) says that logging in cannot work without the user
/// doing something, what to tell them. This is only asked after ssh was allowed to ask its
/// questions (a password, a host key) and the answer did not work or was not given: trying
/// again would only add failed logins to the host's log.
///
/// ssh itself exits with 255. Any other status is that of the command on the host, so the login
/// worked, and its "Permission denied" is about a file.
pub(super) fn ssh_refusal(why: &str, host: &str) -> Option<Refusal> {
    if !why.starts_with("exit 255") {
        return None;
    }
    // With what it tried in brackets, as ssh writes it: a line of the log may say the rest.
    if why.contains("Permission denied (") {
        return Some(Refusal {
            short: "login refused (wrong password or no key)".to_string(),
            explanation: vec![
                format!("── ssh to {host} was refused: {why}"),
                "   tilog asked for the password here, once, and does not try again, so the host \
                 is not hammered with failed logins."
                    .to_string(),
                format!(
                    "   A key is easier (ssh-copy-id {host}, ssh-add). Add the source again to \
                     try another password. ──"
                ),
            ],
        });
    }
    if why.contains("Host key verification failed")
        || why.contains("HOST IDENTIFICATION HAS CHANGED")
    {
        return Some(Refusal {
            short: format!("host key not trusted: ssh {host} once"),
            explanation: vec![
                format!("── ssh to {host}: the host key is not trusted: {why}"),
                format!(
                    "   Run `ssh {host}` once to check it and accept it, then add the source again. ──"
                ),
            ],
        });
    }
    None
}

/// Reads `stderr` to its end on a thread of its own, keeping only the last line that is not
/// blank: the one that explains why a command failed.
pub(super) fn last_line_of(stderr: ChildStderr) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut last = String::new();
        let (mut reader, mut line) = (BufReader::new(stderr), CappedLine::new());
        loop {
            line.clear();
            if !matches!(line.read_from(&mut reader), Ok(read) if read > 0) {
                return last;
            }
            let text = line.to_text();
            if !text.trim().is_empty() {
                last = text;
            }
        }
    })
}

/// Whether the command succeeded, and why it ended: its exit status, followed by the last line
/// it wrote to stderr, or else by the last line of its (merged) output.
pub(super) fn explain_exit(
    status: Option<std::io::Result<ExitStatus>>,
    last_stderr: &str,
    last_output: &str,
) -> (bool, String) {
    let (success, why) = match &status {
        Some(Ok(status)) => (
            status.success(),
            status
                .code()
                .map_or("killed by a signal".to_string(), |code| {
                    format!("exit {code}")
                }),
        ),
        Some(Err(e)) => (false, format!("cannot wait for the command: {e}")),
        None => (false, "the command vanished".to_string()),
    };
    // Ended by a signal (or by a tool that exits 128 + the signal when it gets one, as docker
    // does): it was stopped, and its last line of output is a log line, not the reason. 255 is
    // no signal: it is how ssh ends when it can't log in or loses the connection.
    let signalled = match status {
        Some(Ok(status)) => {
            status.signal().is_some() || status.code().is_some_and(|c| c > 128 && c != 255)
        }
        _ => false,
    };
    let why = if !last_stderr.is_empty() {
        format!("{why}: {last_stderr}")
    } else if !success && !signalled && !last_output.is_empty() {
        format!("{why}: {last_output}")
    } else {
        why
    };
    (success, why)
}
