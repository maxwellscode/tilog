# Contributing to tilog

tilog: a small, fast, read-only terminal viewer for live logs during a
deployment and for checking production errors afterwards. Changes are welcome when they fit that;
please open an issue first for anything bigger than a fix.

## What belongs in tilog

- It feels like `less`, `head` and `tail`: a new key should look like it could have been in `less`.
- It works with no configuration. Config is an optional extra, never a requirement.
- It only reads: it never changes a log or a server, and installs nothing on remote hosts.
- It stays small and fast, and memory stays bounded whatever the input.

What it is **not**: log storage, indexing, alerting, dashboards, format parsing or SQL (use
[lnav](https://lnav.org) for that), agents or accounts, a plugin system, native Windows (WSL
works for now).

## Building and testing

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --all
```

All of them must pass; CI runs the same on Linux and macOS. The minimum Rust version is 1.88.
CI also runs `cargo deny check` (security advisories, licenses, crate sources; see `deny.toml`),
and every Monday as well, so that a new advisory shows up without a push.

`cargo test` includes end-to-end tests (`tests/e2e.rs`) that run the real binary in a
pseudo-terminal, and randomized tests of every parser (`src/robustness.rs`); for a long run of
those: `TILOG_FUZZ_ROUNDS=1000000 cargo test --release robustness`.

The tests read the logs in `examples/`, so keep them as they are. To watch tilog with logs that
grow, run `examples/live.sh` (it writes to a copy, see [`examples/README.md`](examples/README.md)).

A change that affects the screen or the keyboard should be tried in a real terminal.
`tmux capture-pane -p -e` shows what is drawn and `tmux send-keys` types into it; use a tmux
server of your own (`tmux -L name`) so that yours is not touched. `docs/demo/make_demo.py` does
exactly that and makes the GIF in the README (it needs Pillow and a monospace font).

The manual page, `man/tilog.1`, is written by hand and built into the program (`tilog --print-man`).
A test checks that it lists every command and option, so a new one fails the build until the page
says something about it. Check the page with `mandoc -T lint -W warning man/tilog.1`.

A change that touches reading, buffers or drawing should keep the numbers in the README's
*Small and fast* section true. `cargo bench` measures them in about a minute, on the real binary
in a pseudo-terminal (`benches/speed.rs`); it writes a log of 1 GB to the temporary folder and
removes it again. The numbers depend on the machine, so to see whether a change made something
slower, measure an older commit next to it: `scripts/bench.sh main`, or any tag or commit. Times and
memory agree within a few percent from run to run, CPU use within about 20 %.

## Dev container

`.devcontainer/` has a Linux environment with Rust, tmux and ssh for VS Code and GitHub
Codespaces. Open the folder in a container and run the commands above.

## Releasing

Releases are made by `.github/workflows/release.yml` when a tag is pushed. It builds static Linux
binaries (x86_64 and aarch64, musl) and macOS binaries (Intel and Apple silicon), runs the tests
for the Linux and Apple silicon ones, and attaches the archives and `SHA256SUMS` to a GitHub release.

1. Set the new version in `Cargo.toml`, in the first line of `man/tilog.1`, and date the entry in
   `CHANGELOG.md`. `cargo test` fails until the manual page and the version agree.
2. Run `scripts/bench.sh` with the tag of the last release: nothing should have become slower or
   bigger without a reason.
3. Make sure CI is green, then try the workflow with a pre-release: `git tag v0.2.0-rc.1 && git push
   origin v0.2.0-rc.1`. A tag with a `-` is published as a pre-release; delete it afterwards.
4. Tag the release itself: `git tag v0.2.0 && git push origin v0.2.0`. The workflow refuses a tag that
   does not belong to the version in `Cargo.toml`.

`scripts/package.sh <target>` makes the same archive from a local build. For the Linux builds the
workflow also makes a `.deb` and an `.rpm` (with cargo-deb and cargo-generate-rpm, from
`[package.metadata.deb]` and `[package.metadata.generate-rpm]` in `Cargo.toml`) and installs each
once on Ubuntu and Fedora.

After the release is on GitHub:

5. `cargo publish` puts it on crates.io (`cargo publish --dry-run` first).
6. `scripts/fill-packaging.sh 0.2.0` writes `dist/tilog.rb` and `dist/PKGBUILD` with the version and
   checksums of the release, from the templates in `packaging/`.
7. Homebrew: copy `dist/tilog.rb` to `Formula/tilog.rb` in the tap
   (`maxwellscode/homebrew-tap`), then `brew install maxwellscode/tap/tilog` to try it.
8. AUR: copy `dist/PKGBUILD` into the AUR repository of `tilog`, then on Arch run
   `makepkg -si` to try it and `makepkg --printsrcinfo > .SRCINFO` before committing.

## Code

- The code is organised by topic. Each module starts with a `//!` comment saying what it is for;
  `src/tile/` is one window, `src/app/` is the application (keys, drawing, commands).
- Keep files focused: roughly 500 lines of production code at most. Tests live next to the code.
- Say *why* in comments, not what. Prefer a small test that shows the bug over a long explanation.

## Commits

One logical change per commit, with a short imperative subject (`perf: redraw only when
something changed`) and a body that says what changed and why. Each commit should build and pass
the tests on its own.
