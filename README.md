# tilog

[![CI](https://github.com/maxwellscode/tilog/actions/workflows/ci.yml/badge.svg)](https://github.com/maxwellscode/tilog/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A small, fast, read-only terminal viewer for live logs during a deployment
and for checking production errors afterwards. Written in Rust. [Homepage](https://maxwellscode.github.io/tilog/).

It feels like `less` and `tail`, works with no configuration, and never changes a log or a
server. If you know `less`, you already know most of it.

![tilog following four logs, setting a marker as a rollout starts, filtering one for ERROR, stepping through the matches, counting the errors and warnings of each tile, and listing the markers and the sources](docs/demo.gif)

- **Live:** watch the logs of several VMs, containers and pods side by side during a deployment.
- **Review:** open the logs, jump between errors, filter, and save what you found.
- **A source** is a file, standard input, or any command that prints lines, so SSH, Docker,
  Kubernetes and `journalctl` all work like a local file.
- **Read-only:** it installs nothing on remote hosts and only runs `tail`, `ssh`, `docker` and
  `kubectl` the way you would.
- **Not a log platform:** no storage, indexing, alerting, dashboards or query language. For
  that, use a tool built for it (lnav for format parsing and SQL, or a hosted service).

## Install

**A release archive**, from the [releases page](https://github.com/maxwellscode/tilog/releases):
Linux (x86_64 and aarch64, static, so any distribution) and macOS (Intel and Apple silicon).
Unpack it and put `tilog` on your `PATH`; the archive also holds the manual page, in `man/`.

```sh
tar xzf tilog-0.1.0-x86_64-unknown-linux-musl.tar.gz
install -m 755 tilog-0.1.0-x86_64-unknown-linux-musl/tilog ~/.local/bin/
```

Check the download against `SHA256SUMS` from the same page (`shasum -a 256 -c SHA256SUMS --ignore-missing`).

**From source**, with Rust 1.88 or newer. tilog is not on crates.io yet:

```sh
cargo install --git https://github.com/maxwellscode/tilog
```

It runs on Linux and macOS (see [Platforms](#platforms)).

The manual page is built in, so that it can be installed with a cargo-installed binary too:

```sh
mkdir -p ~/.local/share/man/man1
tilog --print-man > ~/.local/share/man/man1/tilog.1
man tilog
```

## Usage

```sh
tilog app.log nginx.log                      # local files
tilog ssh:deploy@web1:/var/log/app.log       # remote file (reconnects when the link drops)
tilog docker:api kube:prod/web-0 cmd:'journalctl -fu app'
tilog ssh:web1:docker:api ssh:bastion:kube:shop/web-0   # docker / kubectl on another host, over ssh
tilog -s deploy                              # a saved session
tilog --continue                             # what was open when tilog last quit
kubectl logs -f web-0 | tilog                # anything piped in (or `tilog -`)
tilog app.log.2.gz                           # compressed logs are unpacked with gzip
```

Keys follow `less`: `j k Space b g G` scroll, `/` searches, `&` filters (`&!` leaves out), `:` runs a command
(`:add`, `:merge`, `:save`, ...), `?` shows all keys, `1`-`9` open a source, `w` wraps long lines, `q` goes back.
In a filter tile, `n` / `N` step through its matches and the main tile shows each one in
its place in the file.

How much storage does a kind of log line cost? Filter on it, then `:stats 30min` opens a box with
the lines and bytes of every tile in the last 30 minutes (`Ctrl+G`: all lines), how many of them
are errors and warnings, and each filter's share of the log as a bar, with the errors in red and
the warnings in orange at its start. The time comes from the timestamps in the lines, so it
works on last week's file as well as live. `:marker deploy` at the start of each phase of a rollout,
and `:stats #deploy` counts from there (`:stats #deploy..#verify` just that phase, and
`:stats 08:10..08:40` works with plain times too):

```text
┌ Log volume · api.log · last 30m ─────────────────────────────────────────────────────────────┐
│tile                     lines  errors   warns      size     time share                        │
│api.log                  1,981      42     120   142 KiB      30m  100% ████████████████████████│
│&CacheWarmup               181       0      12    15 KiB      30m    9% ██▏                     │
└ r count again · q close ─────────────────────────────────────────────────────────────────────┘
```

`:markers` lists the markers, and Enter jumps to the first line after one:

![Two markers, #deploy and #verify, in the tab bar, on the lines where they were set, and in the :markers box](docs/screenshot-markers.png)

Lines are drawn short, so that a narrow tile still shows what happened: the time of day instead
of the whole timestamp, Spring Boot and Tomcat lines without process id, thread and package,
JSON and logfmt lines as time, level and message. `t` shows them in full. Search, filters and
`:write` always see the full line.

```text
2026-10-03T08:14:03.412Z  INFO 1 --- [nio-8080-exec-2] c.e.shop.web.OrderController : Order created
08:14:03 INFO OrderController: Order created
```

![A filter on ERROR next to the log it was made from: the main tile shows the match in its place](docs/screenshot-filter.png)

Colors, named sources and the clock live in `~/.config/tilog/config.toml`
(`tilog --print-config` prints the defaults). The clock in the tab bar shows UTC; for logs
written in local time, `clock = "local"` shows the machine's own time zone. Example logs and a live writer for trying
it out are in [`examples/`](examples/).

## SSH logins

A host that accepts your key (or your agent) just works. If a login is refused, tilog lets
`ssh` ask its question **in the tile of that source**, as an ordinary `ssh` session would:

```
deploy@web1's password: ••••••
```

Type the answer and press Enter (Esc gives up, Tab moves to the tile of another source). The
same works for a key's passphrase, a one-time code, and the "unknown host key, continue?" question.

- The answer is kept in memory only, so that a dropped connection reconnects by itself. It is
  never written to disk or to a session file.
- tilog never logs in again by itself after a refusal: repeated failed logins are what locks an
  address out. After a wrong password ssh asks again (each try is typed by you); Esc gives up at
  once, without sending anything more. Add the source again to try once more.
- A key is easier and safer for production hosts: `ssh-copy-id host`, or `ssh-add` for a key
  with a passphrase.
- Questions need OpenSSH 8.4 or later (current macOS, Ubuntu 22.04 and newer).

## Small and fast

Measured with a release build on a MacBook; `examples/live.sh` and the scripts in the test
suite reproduce most of it.

| | |
|---|---|
| Binary | about 3 MB (2.7 MB on macOS, 3.3 MB for the static Linux build), no runtime |
| First log line on screen | about 12 ms after start, for a 10 KB file and a 1.1 GB file alike (it opens at the end) |
| Idle | 0.3 % CPU with one file, 0.5 % with nine sources: nothing is redrawn when nothing changed, and moving the mouse redraws only when it crosses a tile border |
| Memory | 15 MB with a 1.1 GB file open, 17 MB with nine sources, 15 MB after 5 million lines through a pipe |
| Throughput | 5 million lines (490 MB) through a pipe in 3.2 s |
| Filter over a 1.1 GB file | 2.5 million matches found in about a second, 16 bytes per match |
| One hour under load (Linux VM, static build) | 13 million lines at 5,000 a second, the file rotated every minute (rename and `copytruncate` in turn), a filter and a live pod beside it: every line arrived, 7 to 8 MB of memory, 7 % of one core, no growth in threads or open files |

Memory stays bounded whatever the input:

- A line is cut at 64 KiB (a note at its end says how much). A single 50 MB line costs 20 MB in
  total instead of gigabytes.
- Each source holds at most 32 MiB of text, however many lines that is.
- A file filter keeps at most 4 million matches and says so in its title.

Set `NO_COLOR=1` for a screen without color (reverse video marks what color marked).

## Platforms

Linux and macOS. On Windows, use WSL: the Linux build runs there unchanged. A native Windows
build is not supported yet (process handling and file identity use Unix APIs).

## When something goes wrong

Start tilog with `TILOG_LOG=/tmp/tilog.log tilog ...` and it writes down what happens: sources
starting and ending (and why), reconnects, rotations, errors and crashes. It never holds log
lines or passwords. Please attach it to a [bug report](https://github.com/maxwellscode/tilog/issues).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md): how to build and test, what belongs in tilog and what
does not, and a dev container for Linux. Changes are listed in [CHANGELOG.md](CHANGELOG.md).

## License

MIT, see [LICENSE](LICENSE).
