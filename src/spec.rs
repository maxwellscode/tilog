//! Where a log comes from: a file, or a command whose output is the log.
//!
//! The text form is what you type, put in a session file or in `config.toml`:
//!
//! ```text
//! /var/log/app.log                     a file
//! ssh:prod-1:/var/log/app.log          `tail -F` on a remote host, over ssh
//! ssh:prod-1:docker:api                `docker logs -f` of a container on a remote host
//! ssh:bastion:kube:shop/web-0          `kubectl logs -f` run on a remote host
//! ssh:prod-1:cmd:journalctl -fu app    any command, run on a remote host
//! docker:api                           `docker logs -f` of a container
//! kube:pod-7                           `kubectl logs -f` (namespace/pod, namespace/pod/container)
//! cmd:journalctl -fu app               any command
//! -                                    standard input (`some-command | tilog`)
//! ```

use anyhow::{Result, bail};

use crate::overlap::Resends;

mod argv;
mod shell;

pub use shell::{WAITING_MARK, rotated_script, shell_quote};

#[derive(Debug, Clone, PartialEq)]
pub enum SourceSpec {
    File(String),
    Command(CommandSpec),
    /// Several other sources interleaved by time. It has no text form: it is made by `:merge`.
    Merged,
    /// Standard input, written `-`: `kubectl logs -f pod | tilog`.
    Stdin,
    /// A named pipe, or the one of `<(command)`. `parse` takes it for a file; opening it tells.
    Pipe(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandSpec {
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Ssh {
        host: String,
        path: String,
    },
    Docker {
        container: String,
    },
    Kube {
        namespace: Option<String>,
        pod: String,
        container: Option<String>,
    },
    Raw {
        command: String,
    },
    /// `docker logs`, `kubectl logs` or any command run on another machine, over ssh:
    /// `ssh:web1:docker:api`.
    Remote {
        host: String,
        /// What runs there: a `Docker`, a `Kube` or a `Raw`.
        inner: Box<Kind>,
    },
    /// A compressed log (`app.log.2.gz`), read with the `tool` for it, as `gzip -dc`. It has an
    /// end: it is not followed and not restarted. One on another `host` is sent over ssh as it
    /// is and unpacked here, so the host does no more than `cat` it.
    Compressed {
        host: Option<String>,
        path: String,
        tool: &'static str,
    },
    /// A log rotated by logrotate, with `older` of its older files read first (`app.log.1`,
    /// `app.log.2.gz`, ...), here or over ssh on `host`. Only as many lines as the tile keeps
    /// are read from them: just after a rotation, the end of yesterday is still there.
    Rotated {
        host: Option<String>,
        path: String,
        older: u32,
    },
}

/// When a command that ended is started again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Restart {
    /// Whatever the exit status: a dropped connection and a finished stream both come back.
    Always,
    /// Only after a failure. A command that finishes successfully is simply done.
    OnFailure,
    /// Never: whatever it did, it is done. A file that is read once has nothing to wait for.
    Never,
}

impl SourceSpec {
    /// Anything that isn't `ssh:`, `docker:`, `kube:`/`k8s:` or `cmd:` is a file path (or a
    /// compressed one, `.gz`, `.xz`, `.zst` or `.bz2`).
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text == "-" {
            return Ok(Self::Stdin);
        }
        if let Some((scheme, rest)) = text.split_once(':') {
            let kind = match scheme {
                "ssh" => parse_ssh(rest)?,
                "docker" => Kind::Docker {
                    container: safe_name(rest, "docker")?.to_string(),
                },
                "kube" | "k8s" => parse_kube(rest)?,
                "cmd" => parse_raw(rest)?,
                _ => return Ok(file_or_compressed(text)),
            };
            return Ok(Self::Command(CommandSpec { kind }));
        }
        Ok(file_or_compressed(text))
    }

    /// This log with `older` of its rotated files read first; `0` for the log alone. Only a
    /// file and an `ssh:` file have rotated files.
    pub fn with_rotated(self, older: u32) -> Result<Self> {
        if older == 0 && self.rotated() == 0 {
            return Ok(self);
        }
        let (host, path) = match self {
            Self::File(path) => (None, path),
            Self::Command(CommandSpec {
                kind:
                    Kind::Ssh { host, path }
                    | Kind::Rotated {
                        host: Some(host),
                        path,
                        ..
                    },
            }) => (Some(host), path),
            Self::Command(CommandSpec {
                kind: Kind::Rotated {
                    host: None, path, ..
                },
            }) => (None, path),
            other => bail!(
                "rotated files are read for a file or an ssh: file, not {}",
                other.describe()
            ),
        };
        Ok(match (older, host) {
            (0, None) => Self::File(path),
            (0, Some(host)) => Self::Command(CommandSpec {
                kind: Kind::Ssh { host, path },
            }),
            (older, host) => Self::Command(CommandSpec {
                kind: Kind::Rotated { host, path, older },
            }),
        })
    }

    /// How many rotated files are read first (see `with_rotated`).
    pub fn rotated(&self) -> u32 {
        match self {
            Self::Command(CommandSpec {
                kind: Kind::Rotated { older, .. },
            }) => *older,
            _ => 0,
        }
    }

    /// The text `parse` turns back into this spec.
    pub fn describe(&self) -> String {
        match self {
            Self::File(path) | Self::Pipe(path) => path.clone(),
            Self::Command(command) => command.describe(),
            Self::Merged => "merge:".to_string(),
            Self::Stdin => "-".to_string(),
        }
    }
}

/// A path is a file, unless it is compressed: those are unpacked by the tool for them, because
/// tilog reads plain text.
fn file_or_compressed(path: &str) -> SourceSpec {
    let path = path.to_string();
    match compression(&path) {
        Some((_, tool)) => SourceSpec::Command(CommandSpec {
            kind: Kind::Compressed {
                host: None,
                path,
                tool,
            },
        }),
        None => SourceSpec::File(path),
    }
}

/// The endings of compressed logs, and the tool that unpacks each. They all take `-dc`.
pub const COMPRESSIONS: [(&str, &str); 4] = [
    (".gz", "gzip"),
    (".xz", "xz"),
    (".zst", "zstd"),
    (".bz2", "bzip2"),
];

/// How `path` is compressed, going by its ending, in small or capital letters.
fn compression(path: &str) -> Option<(&'static str, &'static str)> {
    let path = path.to_ascii_lowercase();
    COMPRESSIONS
        .into_iter()
        .find(|(ending, _)| path.ends_with(ending))
}

fn parse_ssh(rest: &str) -> Result<Kind> {
    let Some((host, path)) = rest.split_once(':') else {
        bail!("ssh needs a host and a path: ssh:host:/path/to/log");
    };
    if path.is_empty() {
        bail!("ssh needs a path: ssh:{host}:/path/to/log");
    }
    let host = safe_name(host, "ssh host")?.to_string();
    // `ssh:host:docker:name` and `ssh:host:kube:pod` read the logs of a container or a pod on
    // that host, and `ssh:host:cmd:command` runs a command there. (A path always starts with a `/`, or at least not with these.)
    let tool = if let Some(container) = path.strip_prefix("docker:") {
        Some(Kind::Docker {
            container: safe_name(container, "docker")?.to_string(),
        })
    } else if let Some(pod) = path
        .strip_prefix("kube:")
        .or_else(|| path.strip_prefix("k8s:"))
    {
        Some(parse_kube(pod)?)
    } else if let Some(command) = path.strip_prefix("cmd:") {
        Some(parse_raw(command)?)
    } else {
        None
    };
    if let Some(inner) = tool {
        return Ok(Kind::Remote {
            host,
            inner: Box::new(inner),
        });
    }
    let path = path.to_string();
    Ok(match compression(&path) {
        Some((_, tool)) => Kind::Compressed {
            host: Some(host),
            path,
            tool,
        },
        None => Kind::Ssh { host, path },
    })
}

fn parse_kube(rest: &str) -> Result<Kind> {
    let parts: Vec<&str> = rest.split('/').collect();
    let parts = parts
        .iter()
        .map(|part| safe_name(part, "kube"))
        .collect::<Result<Vec<_>>>()?;
    Ok(match parts[..] {
        [pod] => Kind::Kube {
            namespace: None,
            pod: pod.into(),
            container: None,
        },
        [namespace, pod] => Kind::Kube {
            namespace: Some(namespace.into()),
            pod: pod.into(),
            container: None,
        },
        [namespace, pod, container] => Kind::Kube {
            namespace: Some(namespace.into()),
            pod: pod.into(),
            container: Some(container.into()),
        },
        _ => bail!("kube takes pod, namespace/pod or namespace/pod/container"),
    })
}

fn parse_raw(rest: &str) -> Result<Kind> {
    if rest.trim().is_empty() {
        bail!("cmd needs a command: cmd:journalctl -fu app");
    }
    Ok(Kind::Raw {
        command: rest.trim().to_string(),
    })
}

/// A host, container or pod name. It ends up as a command-line argument, so one starting with
/// `-` would be read as an *option* (`ssh:-oProxyCommand=...`). Session and config files can come
/// from other people, so this is refused rather than trusted.
fn safe_name<'a>(name: &'a str, what: &str) -> Result<&'a str> {
    if name.is_empty() {
        bail!("{what}: a name is missing");
    }
    if name.starts_with('-') || name.chars().any(char::is_whitespace) {
        bail!("{what}: \"{name}\" is not a valid name");
    }
    Ok(name)
}

impl CommandSpec {
    /// A short label for tabs and tiles.
    pub fn name(&self) -> String {
        match &self.kind {
            Kind::Ssh { host, path } => {
                format!(
                    "{host}:{}",
                    path.rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(path)
                )
            }
            Kind::Remote { host, inner } => {
                let inner = CommandSpec {
                    kind: (**inner).clone(),
                };
                format!("{host}:{}", inner.name())
            }
            Kind::Docker { container } => container.clone(),
            Kind::Kube { pod, .. } => pod.clone(),
            Kind::Raw { command, .. } => command
                .split_whitespace()
                .next()
                .unwrap_or("command")
                .to_string(),
            Kind::Compressed { host, path, .. } | Kind::Rotated { host, path, .. } => {
                let file = path
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(path);
                match host {
                    Some(host) => format!("{host}:{file}"),
                    None => file.to_string(),
                }
            }
        }
    }

    /// The text of the log itself, without its rotated files (they are kept apart, as the
    /// number of them is in a session).
    pub fn describe(&self) -> String {
        match &self.kind {
            Kind::Ssh { host, path } => format!("ssh:{host}:{path}"),
            Kind::Remote { host, inner } => {
                let inner = CommandSpec {
                    kind: (**inner).clone(),
                };
                format!("ssh:{host}:{}", inner.describe())
            }
            Kind::Docker { container } => format!("docker:{container}"),
            Kind::Kube {
                namespace,
                pod,
                container,
            } => {
                let parts: Vec<&str> = [namespace.as_deref(), Some(pod), container.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect();
                format!("kube:{}", parts.join("/"))
            }
            Kind::Raw { command, .. } => format!("cmd:{command}"),
            Kind::Compressed { host, path, .. } | Kind::Rotated { host, path, .. } => match host {
                Some(host) => format!("ssh:{host}:{path}"),
                None => path.clone(),
            },
        }
    }

    /// The local file that is read, compressed or rotated, to tell whether it is there and
    /// whether it is open already.
    pub fn local_path(&self) -> Option<&str> {
        match &self.kind {
            Kind::Rotated {
                host: None, path, ..
            }
            | Kind::Compressed {
                host: None, path, ..
            } => Some(path),
            _ => None,
        }
    }

    /// `docker logs` sends what the *container* wrote to stderr to its own stderr, and many apps
    /// log there, as may a command of your own. So for these the two streams are merged. For the
    /// rest, stderr carries the tool's own errors ("Permission denied"), which are shown as
    /// status, not as log lines.
    pub fn merges_stderr(&self) -> bool {
        matches!(
            self.kind,
            Kind::Docker { .. } | Kind::Remote { .. } | Kind::Compressed { .. } | Kind::Raw { .. }
        )
    }

    /// The host of an ssh source.
    pub fn ssh_host(&self) -> Option<&str> {
        match &self.kind {
            Kind::Ssh { host, .. } | Kind::Remote { host, .. } => Some(host),
            Kind::Rotated { host, .. } | Kind::Compressed { host, .. } => host.as_deref(),
            _ => None,
        }
    }

    /// Reads a compressed file, here or on another host.
    pub fn is_compressed(&self) -> bool {
        matches!(self.kind, Kind::Compressed { .. })
    }

    /// Keep the command's stdin open (and empty) while it runs. See `remote_tail_command`.
    pub fn keeps_stdin_open(&self) -> bool {
        matches!(
            self.kind,
            Kind::Ssh { .. } | Kind::Remote { .. } | Kind::Rotated { host: Some(_), .. }
        )
    }

    /// Follows a file on another host, which says so when the file is missing (`WAITING_MARK`).
    pub fn marks_a_missing_file(&self) -> bool {
        matches!(
            self.kind,
            Kind::Ssh { .. } | Kind::Rotated { host: Some(_), .. }
        )
    }

    /// What a restart sends of what was already shown (see `argv`). A command on another host
    /// starts over when the connection drops: `journalctl -n 1000 -f` sends its last lines again.
    pub fn resends(&self) -> Resends {
        match self.kind {
            Kind::Ssh { .. } | Kind::Rotated { .. } => Resends::LastLines,
            Kind::Docker { .. } | Kind::Kube { .. } | Kind::Remote { .. } => Resends::Missed,
            Kind::Raw { .. } | Kind::Compressed { .. } => Resends::Nothing,
        }
    }

    pub fn restart(&self) -> Restart {
        match &self.kind {
            Kind::Raw { .. } => Restart::OnFailure,
            Kind::Remote { inner, .. } if matches!(**inner, Kind::Raw { .. }) => Restart::OnFailure,
            Kind::Compressed { .. } => Restart::Never,
            _ => Restart::Always,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::shell::older_lines_script;
    use super::*;
    use std::time::Duration;

    fn command(text: &str) -> CommandSpec {
        match SourceSpec::parse(text).unwrap() {
            SourceSpec::Command(command) => command,
            _ => panic!("{text} should be a command"),
        }
    }

    #[test]
    fn a_report_reads_the_whole_log_and_the_rotated_files_first() {
        let command = |text: &str| match SourceSpec::parse(text).unwrap() {
            SourceSpec::Command(command) => command,
            other => panic!("{other:?}"),
        };
        let argv = command("ssh:prod:/var/log/app.log")
            .read_all_argv(7, true)
            .unwrap();
        assert_eq!(&argv[0], "ssh");
        assert!(
            argv.contains(&"BatchMode=no".to_string()),
            "ssh may ask on the terminal"
        );
        let remote = argv.last().unwrap();
        assert!(remote.starts_with("sh -c "), "{remote}");
        assert!(
            remote.contains("n=7;") && remote.contains("gzip -dcf"),
            "{remote}"
        );
        assert!(remote.contains("cat -- "), "then the log itself: {remote}");
        assert!(
            !remote.contains("tail"),
            "read once, not followed: {remote}"
        );

        assert_eq!(
            command("docker:api").read_all_argv(0, true).unwrap(),
            ["docker", "logs", "api"]
        );
        assert_eq!(
            command("kube:shop/web-0").read_all_argv(0, true).unwrap(),
            ["kubectl", "logs", "-n", "shop", "web-0"]
        );
        let remote_docker = command("ssh:web1:docker:api")
            .read_all_argv(0, true)
            .unwrap();
        assert_eq!(remote_docker.last().unwrap(), "'docker' 'logs' 'api' 2>&1");
        assert_eq!(
            command("cmd:journalctl -fu app").read_all_argv(0, true),
            None
        );

        // What ssh runs on the host, run here: the old file, then the log, quotes and all.
        let dir = std::env::temp_dir().join(format!("tilog-spec-rot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("it's.log");
        std::fs::write(dir.join("it's.log.1"), "old\n").unwrap();
        // bzip2 is on every system the tests run on.
        std::fs::write(dir.join("it's.log.2"), "older\n").unwrap();
        let packed = std::process::Command::new("bzip2")
            .arg(dir.join("it's.log.2"))
            .status();
        assert!(packed.unwrap().success());
        std::fs::write(&path, "new\n").unwrap();
        let spec = command(&format!("ssh:h:{}", path.display()));
        let argv = spec.read_all_argv(3, true).unwrap();
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(argv.last().unwrap())
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "older\nold\nnew\n");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(rotated_script("/x", 0, "cat -- '/x'"), "cat -- '/x'");
    }

    #[test]
    fn a_rotated_log_starts_with_the_end_of_its_older_files() {
        let dir = std::env::temp_dir().join(format!("tilog-spec-older-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.log");
        std::fs::write(dir.join("app.log.2"), "a\nb\n").unwrap();
        std::fs::write(dir.join("app.log.1"), "c\nd\n").unwrap();
        std::fs::write(&path, "e\n").unwrap();
        let path = path.to_string_lossy().into_owned();
        let run = |lines: usize| {
            let script = format!(
                "{} cat -- {}",
                older_lines_script(&path, 3, lines),
                shell_quote(&path)
            );
            let output = std::process::Command::new("sh")
                .args(["-c", &script])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        assert_eq!(
            run(4),
            "b\nc\nd\ne\n",
            "3 older lines make 4 with the log's one"
        );
        assert_eq!(run(10), "a\nb\nc\nd\ne\n", "all there is");
        assert_eq!(run(1), "e\n", "the log alone is enough");

        // In a session, the log is kept apart from how many rotated files go with it.
        let spec = SourceSpec::parse(&path).unwrap().with_rotated(3).unwrap();
        assert_eq!((spec.describe(), spec.rotated()), (path.clone(), 3));
        assert_eq!(
            spec.with_rotated(0).unwrap(),
            SourceSpec::File(path.clone())
        );
        let ssh = SourceSpec::parse("ssh:prod:/var/log/app.log").unwrap();
        let rotated = ssh.clone().with_rotated(7).unwrap();
        assert_eq!(rotated.describe(), "ssh:prod:/var/log/app.log");
        assert_eq!(rotated.with_rotated(0).unwrap(), ssh);
        assert!(
            SourceSpec::parse("docker:api")
                .unwrap()
                .with_rotated(2)
                .is_err()
        );
        let docker = SourceSpec::parse("docker:api").unwrap();
        assert_eq!(
            docker.clone().with_rotated(0).unwrap(),
            docker,
            "0 changes nothing"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plain_text_is_a_file() {
        assert_eq!(
            SourceSpec::parse("/var/log/app.log").unwrap(),
            SourceSpec::File("/var/log/app.log".into())
        );
        assert_eq!(
            SourceSpec::parse("logs/a:b.log").unwrap(),
            SourceSpec::File("logs/a:b.log".into())
        );
        assert_eq!(
            SourceSpec::parse("C:/x").unwrap(),
            SourceSpec::File("C:/x".into())
        );
    }

    #[test]
    fn parses_and_describes_every_kind() {
        for text in [
            "ssh:me@prod-1:/var/log/app.log",
            "docker:api",
            "kube:pod-7",
            "kube:shop/pod-7",
            "kube:shop/pod-7/sidecar",
            "cmd:journalctl -fu app",
            "ssh:pi:cmd:journalctl -fu app",
        ] {
            assert_eq!(SourceSpec::parse(text).unwrap().describe(), text);
        }
        assert_eq!(
            command("k8s:pod-7").describe(),
            "kube:pod-7",
            "k8s is an alias"
        );
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "ssh:host",                // no path
            "ssh::/x",                 // no host
            "ssh:-oProxyCommand=x:/p", // an option in disguise
            "docker:",
            "docker:--privileged",
            "kube:a/b/c/d",
            "kube:ns//pod",
            "cmd:  ",
        ] {
            assert!(
                SourceSpec::parse(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn labels() {
        assert_eq!(
            command("ssh:prod-1:/var/log/app.log").name(),
            "prod-1:app.log"
        );
        assert_eq!(command("docker:api").name(), "api");
        assert_eq!(command("kube:shop/pod-7/side").name(), "pod-7");
        assert_eq!(command("cmd:journalctl -fu app").name(), "journalctl");
    }

    #[test]
    fn builds_the_commands() {
        let docker = command("docker:api");
        assert_eq!(
            docker.argv(500, None),
            ["docker", "logs", "-f", "--tail", "500", "api"]
        );
        assert_eq!(
            docker.argv(500, Some(Duration::from_secs(7))),
            ["docker", "logs", "-f", "--since", "8s", "api"]
        );

        let kube = command("kube:shop/pod-7/side");
        assert_eq!(
            kube.argv(500, None),
            [
                "kubectl",
                "logs",
                "-f",
                "-n",
                "shop",
                "-c",
                "side",
                "--tail=500",
                "pod-7"
            ]
        );
        assert_eq!(
            command("kube:pod-7").argv(1, Some(Duration::from_secs(0))),
            ["kubectl", "logs", "-f", "--since=1s", "pod-7"]
        );

        assert_eq!(
            command("cmd:echo a | wc").argv(1, None),
            ["sh", "-c", "echo a | wc"]
        );
    }

    #[test]
    fn ssh_never_prompts_and_cleans_up_the_remote_tail() {
        let argv = command("ssh:prod-1:/var/log/my app.log").argv(1000, None);
        assert_eq!(argv[0], "ssh");
        assert!(argv.windows(2).any(|pair| pair == ["-o", "BatchMode=yes"]));
        assert_eq!(argv[argv.len() - 2], "prod-1");
        // The path with a space survives two levels of quoting.
        let remote = argv.last().unwrap();
        assert!(remote.starts_with("sh -c '"), "{remote}");
        assert!(
            remote.ends_with(
                r#"tail -n 1000 -F '\''/var/log/my app.log'\'' & p=$!; (cat <&3; kill $p 2>/dev/null) >/dev/null 2>&1 & { wait $p; } 2>/dev/null'"#
            ),
            "{remote}"
        );
        // After a reconnect it sends them again, so what was written meanwhile is among them.
        let again = command("ssh:prod-1:/x").argv(1000, Some(Duration::from_secs(5)));
        assert!(again.last().unwrap().contains("tail -n 1000 -F"));
    }

    #[test]
    fn shell_quoting() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote("$(rm -rf /)"), "'$(rm -rf /)'");
    }

    #[test]
    fn behaviour_flags() {
        assert!(command("docker:api").merges_stderr() && command("cmd:true").merges_stderr());
        assert!(!command("kube:p").merges_stderr());
        assert!(command("ssh:h:/p").keeps_stdin_open());
        assert!(!command("docker:api").keeps_stdin_open());
        for since in ["docker:api", "kube:p", "ssh:h:kube:p"] {
            assert_eq!(command(since).resends(), Resends::Missed);
        }
        assert_eq!(command("ssh:h:/p").resends(), Resends::LastLines);
        assert_eq!(command("cmd:true").resends(), Resends::Nothing);
        assert_eq!(command("ssh:h:/p").restart(), Restart::Always);
        assert_eq!(command("cmd:true").restart(), Restart::OnFailure);
    }

    #[test]
    fn a_dash_is_standard_input() {
        assert_eq!(SourceSpec::parse("-").unwrap(), SourceSpec::Stdin);
        assert_eq!(SourceSpec::parse(" - ").unwrap(), SourceSpec::Stdin);
        assert_eq!(SourceSpec::Stdin.describe(), "-");
        // Only the lone dash: a file can still have a name that starts with one.
        assert_eq!(
            SourceSpec::parse("-x.log").unwrap(),
            SourceSpec::File("-x.log".into())
        );
        assert_eq!(
            SourceSpec::parse("./-").unwrap(),
            SourceSpec::File("./-".into())
        );
    }

    #[test]
    fn a_compressed_file_is_read_with_the_tool_for_it() {
        for (path, tool) in [("a.xz", "xz"), ("a.log.1.zst", "zstd"), ("a.bz2", "bzip2")] {
            assert_eq!(command(path).argv(10, None), [tool, "-dc", "--", path]);
        }
        let spec = command("/var/log/app.log.2.GZ");
        assert_eq!(
            spec.argv(1000, None),
            ["gzip", "-dc", "--", "/var/log/app.log.2.GZ"]
        );
        assert_eq!(spec.name(), "app.log.2.GZ");
        assert!(spec.is_compressed());
        assert_eq!(spec.local_path(), Some("/var/log/app.log.2.GZ"));
        // It has an end, so it is not restarted when it finishes, and the explanation of a
        // failure (not in gzip format) is among its output.
        assert_eq!(spec.restart(), Restart::Never);
        assert!(spec.merges_stderr());
        // The text form comes back as the same thing.
        assert_eq!(
            SourceSpec::parse(&spec.describe()).unwrap(),
            SourceSpec::Command(spec)
        );
        // Plain files, and paths that only look like a scheme, are unchanged.
        assert_eq!(
            SourceSpec::parse("app.log").unwrap(),
            SourceSpec::File("app.log".into())
        );
        assert!(matches!(
            SourceSpec::parse("odd:name.log.gz").unwrap(),
            SourceSpec::Command(_)
        ));
    }

    #[test]
    fn docker_and_kubectl_can_run_on_another_host_over_ssh() {
        let docker = command("ssh:web1:docker:api");
        assert_eq!(docker.name(), "web1:api");
        assert_eq!(docker.describe(), "ssh:web1:docker:api");
        assert_eq!(docker.ssh_host(), Some("web1"));
        assert_eq!(docker.restart(), Restart::Always);
        assert!(docker.merges_stderr() && docker.keeps_stdin_open());
        // The text form comes back as the same thing.
        assert_eq!(
            SourceSpec::parse(&docker.describe()).unwrap(),
            SourceSpec::Command(docker)
        );

        let kube = command("ssh:bastion:kube:shop/web-0/app");
        assert_eq!(kube.name(), "bastion:web-0");
        assert_eq!(kube.describe(), "ssh:bastion:kube:shop/web-0/app");
        assert_eq!(
            command("ssh:bastion:k8s:web-0").describe(),
            "ssh:bastion:kube:web-0"
        );

        // A file path is still a file, whatever it is called.
        assert!(matches!(
            SourceSpec::parse("ssh:web1:/var/log/docker.log").unwrap(),
            SourceSpec::Command(c) if c.name() == "web1:docker.log"
        ));
        for bad in [
            "ssh:web1:docker:",
            "ssh:web1:docker:-x",
            "ssh:web1:kube:",
            "ssh:web1:kube:a/b/c/d",
            "ssh:web1:cmd: ",
        ] {
            assert!(SourceSpec::parse(bad).is_err(), "{bad}");
        }
    }

    /// Runs the command an ssh source sends to the other side, on this machine, with a fake
    /// `tool` first in the path that prints the arguments it was started with, one per line.
    fn run_remote(remote: &str, tool: &str) -> Vec<String> {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "tilog-remote-{tool}-{}-{}",
            std::process::id(),
            remote.len()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join(tool);
        std::fs::write(
            &script,
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let path = format!(
            "{}:{}",
            dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut child = std::process::Command::new("sh")
            .args(["-c", remote])
            .env("PATH", path)
            .stdin(std::process::Stdio::piped()) // held open, like the ssh connection
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        drop(child.stdin.take()); // the connection goes
        assert!(child.wait().unwrap().success());
        std::fs::remove_dir_all(&dir).unwrap();
        out.lines().map(str::to_string).collect()
    }

    #[test]
    fn the_remote_command_is_the_local_one_with_its_errors_and_a_watcher() {
        let argv = command("ssh:web1:docker:api").argv(500, None);
        assert_eq!(&argv[..4], ["ssh", "-T", "-o", "BatchMode=yes"]);
        assert_eq!(argv[argv.len() - 2], "web1");
        let remote = argv.last().unwrap();
        assert!(remote.starts_with("sh -c '"), "{remote}");
        // Run for real: docker gets exactly the arguments it would get here, and the shell ends
        // when it does.
        assert_eq!(
            run_remote(remote, "docker"),
            ["logs", "-f", "--tail", "500", "api"]
        );

        // After a reconnect only what was missed is asked for, as for a local container.
        let again = command("ssh:web1:docker:api").argv(500, Some(Duration::from_secs(7)));
        assert_eq!(
            run_remote(again.last().unwrap(), "docker"),
            ["logs", "-f", "--since", "8s", "api"]
        );

        let kube = command("ssh:b:kube:shop/web-0/app").argv(100, None);
        assert_eq!(
            run_remote(kube.last().unwrap(), "kubectl"),
            [
                "logs",
                "-f",
                "-n",
                "shop",
                "-c",
                "app",
                "--tail=100",
                "web-0"
            ]
        );

        // With questions allowed, ssh may ask: the same options otherwise.
        let asking = command("ssh:web1:docker:api").argv_with(500, None, true);
        assert_eq!(&asking[..4], ["ssh", "-T", "-o", "BatchMode=no"]);
    }

    /// `ssh` is a stand-in: what it prints and how it ends is given, as a script.
    #[test]
    fn a_compressed_file_on_another_host_is_unpacked_here() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let dir = std::env::temp_dir().join(format!("tilog-remote-gz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let packed = dir.join("it's old.log.gz");
        let mut gzip = Command::new("gzip")
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(&packed).unwrap())
            .spawn()
            .unwrap();
        gzip.stdin
            .take()
            .unwrap()
            .write_all(
                b"a
b
",
            )
            .unwrap();
        assert!(gzip.wait().unwrap().success());

        let text = format!("ssh:pi:{}", packed.display());
        let spec = command(&text);
        assert_eq!(spec.name(), "pi:it's old.log.gz");
        assert_eq!(spec.describe(), text);
        assert_eq!((spec.ssh_host(), spec.local_path()), (Some("pi"), None));
        assert!(spec.is_compressed() && spec.merges_stderr());
        assert_eq!(spec.restart(), Restart::Never);
        assert_eq!(spec.argv(10, None), spec.read_all_argv(0, false).unwrap());

        let run = |ssh: &str| {
            let argv = spec.argv(10, None);
            // A function comes before a program of the same name.
            let script = format!(
                "ssh() ( {ssh} )
{}",
                argv[2]
            );
            let out = Command::new("sh").args(["-c", &script]).output().unwrap();
            (
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
                out.status.code().unwrap(),
            )
        };
        // The host runs what it is asked to: `cat`, and nothing that unpacks.
        let host = r#"for a; do last=$a; done; gzip() { exit 9; }; eval "$last""#;
        assert_eq!(
            run(host),
            (
                "a
b
"
                .into(),
                String::new(),
                0
            )
        );
        // What ssh or the host says comes through alone, with its status: a refused login is
        // known by both.
        assert_eq!(
            run("echo 'pi: Permission denied (publickey).' >&2; exit 255"),
            (
                String::new(),
                "pi: Permission denied (publickey).\n".into(),
                255
            )
        );
        // Damaged from the start, or cut off.
        for ssh in ["echo plain text", &format!("{host} | head -c 12")] {
            let (_, why, code) = run(ssh);
            assert_eq!(
                (why.as_str(), code),
                ("gzip cannot unpack it\n", 1),
                "{ssh}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn any_command_can_run_on_another_host() {
        let spec = command("ssh:pi:cmd:journalctl -n 100 -f | cat; echo 'it is' $((1+1))");
        assert_eq!(spec.name(), "pi:journalctl");
        assert_eq!(spec.ssh_host(), Some("pi"));
        assert!(spec.keeps_stdin_open() && spec.resends() == Resends::Missed);
        // Finished is finished, as for a local command; a dropped connection is a failure.
        assert_eq!(spec.restart(), Restart::OnFailure);
        assert_eq!(spec.read_all_argv(0, true), None, "it may never end");
        // The shell on the host sees the command as it was typed.
        assert_eq!(
            run_remote(spec.argv(10, None).last().unwrap(), "journalctl"),
            ["-n", "100", "-f", "it is 2"]
        );
    }

    #[test]
    fn a_remote_file_that_is_missing_or_unreadable_is_said() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("tilog-remote-missing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("it's app.log");
        // What the host prints once the connection is closed, and whether that was a failure.
        let run = |rotated: u32| {
            let spec = SourceSpec::parse(&format!("ssh:h:{}", log.display())).unwrap();
            let SourceSpec::Command(spec) = spec.with_rotated(rotated).unwrap() else {
                unreachable!()
            };
            assert!(spec.marks_a_missing_file());
            let out = std::process::Command::new("sh")
                .args(["-c", spec.argv(10, None).last().unwrap()])
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            (
                String::from_utf8(out.stdout).unwrap(),
                String::from_utf8(out.stderr).unwrap(),
                out.status.code(),
            )
        };
        for rotated in [0, 2] {
            let (out, _, _) = run(rotated);
            assert_eq!(out.lines().next(), Some(WAITING_MARK), "{rotated} rotated");
        }
        std::fs::write(&log, "a\n").unwrap();
        for rotated in [0, 2] {
            assert!(!run(rotated).0.contains(WAITING_MARK), "it exists");
        }

        // SAFETY: `geteuid` only returns a number.
        #[allow(unsafe_code)]
        let root = unsafe { libc::geteuid() } == 0;
        if !root {
            let mode = |path: &std::path::Path, mode| {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            for (path, back) in [(&log, 0o644), (&dir, 0o755)] {
                mode(path, 0o000);
                let (out, why, code) = run(0);
                mode(path, back);
                assert_eq!((out.as_str(), code), ("", Some(1)));
                assert!(why.starts_with("Permission denied: "), "{why}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_remote_tail_that_ends_ends_the_connection() {
        // Killed on the host (out of memory, a cleanup job): the shell must not stay, or the tile
        // would say it follows while nothing comes. `run_remote` holds the connection open and
        // waits for the shell; the stand-in for `tail` ends at once.
        for (spec, lines) in [("ssh:web1:/x/app.log", "7"), ("ssh:web1:/x/it's.log", "9")] {
            let spec = command(spec);
            let path = spec.describe()["ssh:web1:".len()..].to_string();
            let remote = spec.argv(lines.parse().unwrap(), None).pop().unwrap();
            assert_eq!(
                run_remote(&remote, "tail")[1..], // after the mark of a missing file
                ["-n", lines, "-F", &path]
            );
        }
    }

    #[test]
    fn a_quote_in_a_name_cannot_break_out_of_the_remote_command() {
        // Names are checked to hold no whitespace, but a quote and a `;` are legal parts of
        // one; they must arrive as part of the name, not as a command of their own.
        let spec = command("ssh:web1:docker:a'b;echo-pwned");
        let remote = spec.argv(10, None).pop().unwrap();
        assert_eq!(
            run_remote(&remote, "docker"),
            ["logs", "-f", "--tail", "10", "a'b;echo-pwned"]
        );
    }
}
