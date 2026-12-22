//! The command a source runs: its program and arguments, for following the log (`argv`) and
//! for reading all of it once for a report (`read_all_argv`). Which program and how is decided
//! by the kind of source; the shell scripts it sends over ssh are in `shell`.

use std::time::Duration;

use super::shell::{
    compressed_argv, older_lines_script, remote_rotated_command, remote_run_command,
    remote_tail_command, rotated_script, shell_quote, ssh_argv,
};
use super::{CommandSpec, Kind};

impl CommandSpec {
    /// The program and its arguments.
    ///
    /// The first start asks for the last `initial_lines` lines. A *restart* passes `since`, how
    /// long the connection was gone, so docker and kubectl replay only what was missed (plus a
    /// small margin, so none are lost; the repeats are left out by `overlap`). ssh and plain
    /// commands can't do that, so after a restart they continue from now and the gap stays a gap.
    #[cfg(test)]
    pub fn argv(&self, initial_lines: usize, since: Option<Duration>) -> Vec<String> {
        self.argv_with(initial_lines, since, false)
    }

    /// Like `argv`. With `asking`, an ssh login may ask questions (a password, a host key)
    /// instead of failing: the caller must have a way to answer them (see `askpass`).
    pub fn argv_with(
        &self,
        initial_lines: usize,
        since: Option<Duration>,
        asking: bool,
    ) -> Vec<String> {
        let words = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match &self.kind {
            Kind::Ssh { host, path } => {
                let lines = if since.is_some() { 0 } else { initial_lines };
                ssh_argv(host, asking, remote_tail_command(path, lines))
            }
            Kind::Remote { host, inner } => {
                // The same command as on this machine, run there, replaying only what was missed
                // after a reconnect.
                let inner = CommandSpec {
                    kind: (**inner).clone(),
                };
                let command = inner.argv_with(initial_lines, since, false);
                ssh_argv(host, asking, remote_run_command(&command))
            }
            Kind::Docker { container } => {
                let mut argv = words(&["docker", "logs", "-f"]);
                match since {
                    Some(gone) => {
                        argv.extend(["--since".to_string(), format!("{}s", gone.as_secs() + 1)])
                    }
                    None => argv.extend(["--tail".to_string(), initial_lines.to_string()]),
                }
                argv.push(container.clone());
                argv
            }
            Kind::Kube {
                namespace,
                pod,
                container,
            } => {
                let mut argv = words(&["kubectl", "logs", "-f"]);
                if let Some(namespace) = namespace {
                    argv.extend(["-n".to_string(), namespace.clone()]);
                }
                if let Some(container) = container {
                    argv.extend(["-c".to_string(), container.clone()]);
                }
                argv.push(match since {
                    Some(gone) => format!("--since={}s", gone.as_secs() + 1),
                    None => format!("--tail={initial_lines}"),
                });
                argv.push(pod.clone());
                argv
            }
            Kind::Raw { command, .. } => words(&["sh", "-c", command]),
            Kind::Compressed { host, path, tool } => {
                compressed_argv(host.as_deref(), path, tool, asking)
            }
            // After a reconnect, only what is new: the older files were read the first time.
            Kind::Rotated {
                host: Some(host),
                path,
                older,
            } => {
                let command = match since {
                    Some(_) => remote_tail_command(path, 0),
                    None => remote_rotated_command(path, *older, initial_lines),
                };
                ssh_argv(host, asking, command)
            }
            Kind::Rotated {
                host: None,
                path,
                older,
            } => match since {
                Some(_) => words(&["tail", "-n", "0", "-F", "--", path]),
                None => {
                    let script = format!(
                        "{} exec tail -n {initial_lines} -F -- {}",
                        older_lines_script(path, *older, initial_lines),
                        shell_quote(path)
                    );
                    words(&["sh", "-c", &script])
                }
            },
        }
    }

    /// The command that prints the whole log once, from its start, for `--report`: with
    /// `rotated`, the older files of a log rotated by logrotate first. `None` for a command of
    /// your own, which may never end.
    ///
    /// With `asking`, ssh may ask for a password on the terminal: `--report` runs before any
    /// screen is drawn. Without (`:report`, under the screen), a login that needs one fails.
    pub fn read_all_argv(&self, rotated: u32, asking: bool) -> Option<Vec<String>> {
        let words = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Some(match &self.kind {
            Kind::Ssh { host, path } => {
                let script =
                    rotated_script(path, rotated, &format!("cat -- {}", shell_quote(path)));
                ssh_argv(host, asking, format!("sh -c {}", shell_quote(&script)))
            }
            Kind::Remote { host, inner } => {
                let inner = CommandSpec {
                    kind: (**inner).clone(),
                };
                let command = inner.read_all_argv(0, false)?;
                let words: Vec<String> = command.iter().map(|word| shell_quote(word)).collect();
                ssh_argv(host, asking, format!("{} 2>&1", words.join(" ")))
            }
            Kind::Docker { container } => words(&["docker", "logs", container]),
            Kind::Kube {
                namespace,
                pod,
                container,
            } => {
                let mut argv = words(&["kubectl", "logs"]);
                if let Some(namespace) = namespace {
                    argv.extend(["-n".to_string(), namespace.clone()]);
                }
                if let Some(container) = container {
                    argv.extend(["-c".to_string(), container.clone()]);
                }
                argv.push(pod.clone());
                argv
            }
            Kind::Compressed { host, path, tool } => {
                compressed_argv(host.as_deref(), path, tool, asking)
            }
            Kind::Rotated { host, path, older } => {
                let rotated = if rotated > 0 { rotated } else { *older };
                let script =
                    rotated_script(path, rotated, &format!("cat -- {}", shell_quote(path)));
                match host {
                    Some(host) => ssh_argv(host, asking, format!("sh -c {}", shell_quote(&script))),
                    None => words(&["sh", "-c", &script]),
                }
            }
            Kind::Raw { .. } => return None,
        })
    }
}
