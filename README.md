# tilog

[![CI](https://github.com/maxwellscode/tilog/actions/workflows/ci.yml/badge.svg)](https://github.com/maxwellscode/tilog/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

`tig` for logs: a small, fast, read-only terminal viewer for live logs during a deployment and
for checking production errors afterwards. If you know `less`, you already know most of it.
[Homepage](https://maxwellscode.github.io/tilog/).

![tilog following four logs, setting a marker as a rollout starts, filtering one for ERROR, stepping through the matches, counting the errors and warnings of each tile, and listing the markers and the sources](docs/demo.gif)

- **No setup:** local files, SSH, Docker, Kubernetes and any command that prints lines, side by
  side. No config file needed.
- **Read-only:** it never changes a log and installs nothing on a server. It runs `tail`, `ssh`,
  `docker` and `kubectl` the way you would.
- **Not a log platform:** no storage, indexing or dashboards. For format parsing and SQL, use lnav.

## Install

A static binary for Linux and macOS is on the [releases page](https://github.com/maxwellscode/tilog/releases).
Or build it with Rust 1.88 or newer:

```sh
cargo install --git https://github.com/maxwellscode/tilog
tilog --print-man > ~/.local/share/man/man1/tilog.1    # the manual, if you want it
```

On Windows, use WSL.

## Start

```sh
tilog app.log nginx.log                      # local files
tilog ssh:deploy@web1:/var/log/app.log       # a remote file
tilog docker:api kube:prod/web-0             # a container and a pod
tilog cmd:'journalctl -fu app'               # any command
tilog ssh:web1:cmd:'journalctl -fu app'      # any command on another host
kubectl logs -f web-0 | tilog                # anything piped in
tilog app.log.2.gz                           # compressed: .gz .xz .zst .bz2, also over ssh
tilog --continue                             # what was open when tilog last quit
```

## Keys

| Key | |
|---|---|
| `j k Space b g G` | scroll, as in `less` |
| `/text`, `n N` | search the whole file, next and previous match |
| `&text` | a filter tile with the matching lines; in it, `n N` show each match in its place in the log |
| `] [` | next and previous error |
| `#` | the newest marker (`:marker deploy`), then the ones before it |
| `c`, double click | copy the marked line, or the one clicked, with its stack trace |
| `1`-`9`, `0`, `Tab` | a source, the overview, the next tile |
| `:` | commands, with a menu: `:goto 08:16`, `:write`, `:merge`, `:save` ... |
| `?` | all keys and commands |
| `q` | back, and quit |

The hint line at the bottom always shows the keys that work right now, and the mouse works too.

![A filter on ERROR next to the log it was made from: the main tile shows the match in its place](docs/screenshot-filter.png)

## During a rollout

Mark each phase as it starts, then count or save just that part:

```text
:marker deploy                  # now; the tab bar shows #deploy +4m 12s
:marker verify
:stats #deploy..#verify         # lines, errors and warnings of each tile in that phase
:write #deploy..#verify out.txt # save them
:write 08:10..08:40 out.txt     # plain times work too
```

`:markers` lists them; Enter jumps to one. Markers are kept in sessions and with `--continue`.

![Two markers, #deploy and #verify, in the tab bar, on the lines where they were set, and in the :markers box](docs/screenshot-markers.png)

## The weekly review

`E` lists the errors of a log by kind, the most frequent first; Enter opens a filter for just those entries.
For a whole week, rotated files included, a report reads everything once and prints a summary:

```sh
tilog --report ssh:prod:/var/log/app.log --rotated 7 --since 7d -o weekly.txt
tilog --report prod --since 7d -o weekly.txt   # a named source with rotated = 7 in the config
```

```text
tilog report · ssh:prod:/var/log/app.log + 7 rotated
2026-12-14 06:25:01 to 2026-12-21 06:24:58
1,284,113 lines · 412 errors in 9 kinds · 2,903 warnings

count  first                last                 kind
  301  2026-12-14 08:16:51  2026-12-21 05:02:13  PaymentService: Payment failed for order # · java.net.SocketTimeoutException: Read timed out
   88  2026-12-17 14:02:00  2026-12-17 14:09:40  db: connection pool exhausted after #
```

Ids and other words with a digit are read as `#`, so one kind of error is one row however many
orders it hit.

Inside tilog, `:report 7d` writes the same report for the tab's source to a file while you go on.

## SSH logins

A host that accepts your key just works. If ssh asks for a password, a passphrase or a one-time
code, the question appears in that source's tile. The answer is kept in memory only, and tilog
never retries a login that was refused.

## Small and fast

Measured with a release build on a MacBook (most of it by `cargo bench`):

| | |
|---|---|
| Binary | about 3 MB, no runtime |
| A 1 GB file | first lines on screen in under 20 ms (it opens at the end), 15 MB of memory |
| A filter over it | 8 million lines searched in 0.5 s; 4 million matches (the most kept) in 42 MB |
| A search of all of it | `/` and `n N` past the loaded lines: 1.5 s, and the screen stays usable |
| A report of it | `tilog --report`: 8 million lines in 2.6 s, 12 MB of memory |
| Idle | 0.1 % CPU: nothing is redrawn when nothing changed |
| Throughput | 5 million log lines of 120 bytes through a pipe in 0.4 s; a new line shows within 20 ms on a quiet log |
| One hour under load | 13 million lines, rotated every minute: every line arrived, 8 MB of memory |

Memory is bounded whatever comes in: a line is cut at 64 KiB, a source keeps at most 32 MiB of
text, a filter at most 4 million matches, and lines on their way to the screen take at most
512 KiB a source. Lines that wait for their turn in a merged timeline take at most 32 MiB: with
two sources writing 1.3 million lines a second together, tilog stays at 85 MB.

## More

- Colors, named sources and the clock's time zone: `~/.config/tilog/config.toml`
  (`tilog --print-config` prints the defaults). `NO_COLOR` is honored.
- Example logs and a live writer to try it out: [`examples/`](examples/).
- Something wrong? Run `TILOG_LOG=/tmp/tilog.log tilog ...` and attach that file to an
  [issue](https://github.com/maxwellscode/tilog/issues). It never holds log lines or passwords.
- [CONTRIBUTING.md](CONTRIBUTING.md) · [CHANGELOG.md](CHANGELOG.md) · MIT [license](LICENSE)
