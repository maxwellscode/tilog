//! The shell commands behind a source: `ssh` with our options, and the scripts run on a remote
//! host (or locally) to follow a log, a container or a rotated log, and to stop when the
//! connection goes.

/// `ssh` with the options every source of ours uses, running `remote_command` on `host`.
///
/// `-T`: no terminal. `BatchMode`: never ask for a password or a passphrase on the terminal the
/// screen is drawn on (with `asking`, the question goes to tilog instead: see `askpass`). The
/// keepalives make a dead connection fail in about 45 s instead of hanging.
pub(super) fn ssh_argv(host: &str, asking: bool, remote_command: String) -> Vec<String> {
    let batch = if asking {
        "BatchMode=no"
    } else {
        "BatchMode=yes"
    };
    let mut argv: Vec<String> = [
        "ssh",
        "-T",
        "-o",
        batch,
        "-o",
        "ConnectTimeout=10",
        // Errors only: no "Permanently added ... to the list of known hosts" taken for the
        // reason a connection ended. Refusals and host key problems are errors and still show.
        "-o",
        "LogLevel=ERROR",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
    ]
    .iter()
    .map(|word| (*word).to_string())
    .collect();
    argv.push(host.to_string());
    argv.push(remote_command);
    argv
}

/// The script that runs `command` on a remote host, with a watcher that stops it when the
/// connection goes. (Without a terminal, nothing else tells a command on the other side that we left.)
/// The shell ends when the command does, with its exit status. (Of a pipeline of your own, only
/// the shell is stopped; its parts end at their next write, as those of a local `cmd:` do.)
///
/// The watcher's own output goes nowhere: if it kept the output of the shell open, the
/// connection would stay up after the command had ended, and the failure would never be seen.
///
/// The watcher reads the connection through descriptor 3: a command started in the background
/// by a shell without job control gets `/dev/null` as its standard input, which would make the
/// watcher believe the connection was gone at once.
///
/// What the shell itself says of a command that was killed (`Killed: 9 ...`) is no line of the
/// log, and the exit status tells the same.
fn watched(command: &str) -> String {
    format!(
        "exec 3<&0; {command} & p=$!; (cat <&3; kill $p 2>/dev/null) >/dev/null 2>&1 & \
         {{ wait $p; }} 2>/dev/null"
    )
}

/// The command run on the remote host for `docker logs -f`, `kubectl logs -f` or a command of
/// your own: the command itself, with its errors in its output (see `watched`).
pub(super) fn remote_run_command(command: &[String]) -> String {
    let words: Vec<String> = command.iter().map(|word| shell_quote(word)).collect();
    let script = watched(&format!("{} 2>&1", words.join(" ")));
    format!("sh -c {}", shell_quote(&script))
}

/// What the remote host prints, in place of a line of the log, when the log does not exist (yet).
/// It travels with the lines, so it can't be overtaken by the first of them. The control
/// character keeps it apart from anything a log would say.
pub const WAITING_MARK: &str = "\u{1e}tilog: waiting for the file";

/// Before a remote log is followed: a log that may not be read is a failure, with the reason.
/// `tail -F` would say so only on its stderr and then wait, behind a tile that looks fine.
/// Without access to its folder, nothing can be said about the file, so that counts too.
fn check_readable(path: &str) -> String {
    let quoted = shell_quote(path);
    format!(
        "d=$(dirname -- {quoted}); if {{ [ -e {quoted} ] && [ ! -r {quoted} ]; }} || \
         {{ [ -d \"$d\" ] && [ ! -x \"$d\" ]; }}; then \
         printf 'Permission denied: %s\\n' {quoted} >&2; exit 1; fi;"
    )
}

/// `tail -F` on the remote host, after `WAITING_MARK` if there is no such file: `tail` waits for
/// it. A bare `tail -F` would keep running there after the
/// connection is gone (without a terminal nothing tells it to stop until it next writes), so it
/// is `watched`. And the shell ends when `tail` does: killed on the
/// host, it would otherwise leave a connection that looks fine and brings nothing.
pub(super) fn remote_tail_command(path: &str, lines: usize) -> String {
    let script = format!("{} {}", check_readable(path), follow_script(path, lines));
    format!("sh -c {}", shell_quote(&script))
}

/// The script of `remote_tail_command`, once the log is known to be readable.
fn follow_script(path: &str, lines: usize) -> String {
    let quoted = shell_quote(path);
    // `\036` is the control character of the mark, for a `printf` of any age.
    let mark = WAITING_MARK.replace('\u{1e}', "\\036");
    let tail = watched(&format!("tail -n {lines} -F {quoted}"));
    format!("[ -e {quoted} ] || printf '{mark}\\n'; {tail}")
}

/// Unpacks the compressed file `path` with `tool`. One on another `host` comes over ssh as it is
/// and is unpacked here: less to send, and nothing for the host to do or to have installed.
///
/// A pipeline ends with the status of its last command, but a login that was refused is known
/// by the status and the words of ssh. So ssh's status goes around the pipeline, through
/// descriptor 3, and the tool says nothing itself: it would complain about a file cut short.
pub(super) fn compressed_argv(
    host: Option<&str>,
    path: &str,
    tool: &str,
    asking: bool,
) -> Vec<String> {
    let Some(host) = host else {
        return [tool, "-dc", "--", path].map(str::to_string).to_vec();
    };
    let cat = format!(
        "sh -c {}",
        shell_quote(&format!("cat -- {}", shell_quote(path)))
    );
    let ssh: Vec<String> = ssh_argv(host, asking, cat)
        .iter()
        .skip(1) // `ssh` itself
        .map(|word| shell_quote(word))
        .collect();
    let script = format!(
        "command -v {tool} >/dev/null || {{ echo '{tool} is not installed' >&2; exit 127; }}; \
         exec 4>&1; ended=$( {{ {{ ssh {} 3>&- 4>&-; echo $? >&3; }} | \
         {tool} -dc 2>/dev/null >&4 3>&- 4>&- || echo bad >&3; }} 3>&1 ); \
         case $ended in 0) ;; 0*|bad*) echo '{tool} cannot unpack it' >&2; exit 1;; \
         *) exit ${{ended%%[!0-9]*}};; esac",
        ssh.join(" ")
    );
    ["sh", "-c", &script].map(str::to_string).to_vec()
}

/// The first part of following a rotated log: if the log has fewer than `lines` lines, the
/// last lines of its older files make up the rest. Ends with `;`, for what follows it.
pub(super) fn older_lines_script(path: &str, older: u32, lines: usize) -> String {
    let quoted = shell_quote(path);
    format!(
        "c=$( (wc -l < {quoted}) 2>/dev/null | tr -d ' '); c=${{c:-0}}; \
         if [ \"$c\" -lt {lines} ]; then {{ {}; }} | tail -n $(({lines} - c)); fi;",
        rotated_loop(path, older)
    )
}

/// On the remote host, for a rotated log: the end of its older files (see
/// `older_lines_script`), then `tail -F` as `remote_tail_command` runs it, stopped when the
/// connection goes.
pub(super) fn remote_rotated_command(path: &str, older: u32, lines: usize) -> String {
    let script = format!(
        "{} {} {}",
        check_readable(path),
        older_lines_script(path, older, lines),
        follow_script(path, lines)
    );
    format!("sh -c {}", shell_quote(&script))
}

/// A shell script that prints the `rotated` older files of a log rotated by logrotate, the
/// oldest first (`app.log.7.gz` ... `app.log.1`, each plain or compressed: `gzip -dcf` passes
/// plain text through, and the others go by their ending), then runs `then` for the log itself. Files that aren't there are
/// skipped.
pub fn rotated_script(path: &str, rotated: u32, then: &str) -> String {
    if rotated == 0 {
        return then.to_string();
    }
    format!("{}; {then}", rotated_loop(path, rotated))
}

/// The loop that prints the `older` rotated files of `path`, the oldest first.
fn rotated_loop(path: &str, older: u32) -> String {
    format!(
        "p={}; n={older}; while [ \"$n\" -gt 0 ]; do \
         for f in \"$p.$n\" \"$p.$n.gz\" \"$p.$n.xz\" \"$p.$n.zst\" \"$p.$n.bz2\"; do \
         if [ -f \"$f\" ]; then case \"$f\" in \
         *.xz) xz -dc -- \"$f\";; *.zst) zstd -dc -- \"$f\";; *.bz2) bzip2 -dc -- \"$f\";; \
         *) gzip -dcf -- \"$f\";; esac; fi; done; n=$((n-1)); done",
        shell_quote(path)
    )
}

/// Quotes `text` for a POSIX shell: inside single quotes nothing is special, except the single
/// quote itself, which is written as `'\''`.
pub fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}
