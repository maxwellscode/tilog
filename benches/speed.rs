//! `cargo bench`: how fast tilog is and what it costs, measured on the real binary in a
//! pseudo-terminal, the way it is used. Takes about a minute and prints the numbers the README
//! promises.
//!
//! The numbers depend on the machine, so what shows a slowdown is another tilog measured next to
//! this one: `scripts/bench.sh REF` builds the commit REF and passes it as `TILOG_BENCH_BASE`.
//!
//! A time counts from the moment the input is written, or the key pressed, until the screen
//! shows the result: starting tilog is not part of it. CPU time and memory (its peak) come from
//! the system when a run ends.

#![allow(unsafe_code)]

#[allow(dead_code)] // the tests use more of it
#[path = "../tests/harness/mod.rs"]
mod harness;

use std::fs::File;
use std::io::{BufWriter, PipeWriter, Write, pipe};
use std::process::{Child, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use harness::{Scratch, Tilog, tilog};

/// A terminal of a usual size: rows and columns.
const SCREEN: (u16, u16) = (40, 160);
/// Each measurement is repeated this often, and the middle result counts.
const ROUNDS: usize = 3;
const PIPED_LINES: usize = 5_000_000;
const FILE_LINES: usize = 8_000_000;
/// How long the CPU use of a running tilog is watched.
const WATCHED: Duration = Duration::from_secs(10);
/// A tilog is given this long to start before it is watched.
const STARTED: Duration = Duration::from_secs(1);
/// No single step takes this long, however slow the machine.
const GIVE_UP: Duration = Duration::from_secs(120);

/// One measured number.
struct Figure {
    what: String,
    value: f64,
    unit: &'static str,
}

fn figure(what: &str, value: f64, unit: &'static str) -> Figure {
    Figure {
        what: what.to_string(),
        value,
        unit,
    }
}

/// What a tilog used from its start to its end.
struct Usage {
    cpu_secs: f64,
    peak_mb: f64,
}

/// The tilog being measured, and a folder with the big log.
struct Bench<'a> {
    binary: &'a str,
    scratch: &'a Scratch,
}

/// One thing to measure: runs a tilog and says what came out.
type Measure = fn(&Bench) -> Vec<Figure>;

fn main() {
    // `cargo test --benches` runs this too, with a debug build: nothing to measure there.
    if !std::env::args().any(|arg| arg == "--bench") {
        return;
    }
    let base = std::env::var("TILOG_BENCH_BASE").ok();
    let mut binaries = vec![env!("CARGO_BIN_EXE_tilog")];
    binaries.extend(base.as_deref());

    let scratch = Scratch::new("bench");
    write_log(&scratch);
    if base.is_some() {
        println!("{:<44} {:>11} {:>11}", "", "now", "base");
    }
    let measurements: [(Measure, usize); 6] = [
        (piped, ROUNDS),
        (filters, ROUNDS),
        (report, ROUNDS),
        (new_line, 1),
        (key, 1),
        (cpu, 1),
    ];
    for (measure, rounds) in measurements {
        // In turns, so that a busy moment of the machine doesn't count against one of them.
        let mut runs: Vec<Vec<Vec<Figure>>> = binaries.iter().map(|_| Vec::new()).collect();
        for _ in 0..rounds {
            for (binary, runs) in binaries.iter().zip(&mut runs) {
                let scratch = &scratch;
                runs.push(measure(&Bench { binary, scratch }));
            }
        }
        print(&runs.into_iter().map(middle).collect::<Vec<_>>());
    }
}

/// For each figure of the runs, its middle value.
fn middle(mut runs: Vec<Vec<Figure>>) -> Vec<Figure> {
    let count = runs[0].len();
    (0..count)
        .map(|i| {
            runs.sort_by(|a, b| a[i].value.total_cmp(&b[i].value));
            let run = &runs[runs.len() / 2][i];
            figure(&run.what, run.value, run.unit)
        })
        .collect()
}

/// One line per figure, with the value of every binary.
fn print(measured: &[Vec<Figure>]) {
    for (i, first) in measured[0].iter().enumerate() {
        let values: String = measured
            .iter()
            .map(|figures| format!(" {:>7.2} {:<3}", figures[i].value, figures[i].unit))
            .collect();
        println!("{:<44}{}", first.what, values.trim_end());
    }
}

/// A line as a Spring service writes it, about 125 bytes: every sixth one an error.
fn log_line(out: &mut impl Write, n: usize) {
    let secs = n / 200;
    let level = ["INFO ", "INFO ", "INFO ", "DEBUG", "WARN ", "ERROR"][n % 6];
    writeln!(
        out,
        "2026-12-{:02} {:02}:{:02}:{:02}.{:03} {level} 4711 --- [http-nio-8080-exec-{}] \
         c.e.shop.service.OrderService : processed order id={} in {} ms",
        1 + secs / 86_400,
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60,
        n % 1000,
        n % 20,
        100_000 + n,
        n % 300,
    )
    .unwrap();
}

/// The big log: about 1 GB, written fresh so that nothing has to be kept or downloaded.
fn write_log(scratch: &Scratch) {
    let mut out = BufWriter::with_capacity(1 << 20, File::create(scratch.path("big.log")).unwrap());
    (0..FILE_LINES).for_each(|n| log_line(&mut out, n));
    out.flush().unwrap();
}

impl Bench<'_> {
    fn open_log(&self) -> Tilog {
        let mut command = tilog(self.binary, self.scratch);
        command.arg("big.log");
        let running = Tilog::launch(command, SCREEN, None);
        wait(&running, |screen| screen.contains("processed order"));
        running
    }

    /// A tilog that reads its standard input, and the other end of that pipe.
    fn open_pipe(&self) -> (Tilog, PipeWriter) {
        let (reader, mut writer) = pipe().unwrap();
        let command = tilog(self.binary, self.scratch);
        let running = Tilog::launch(command, SCREEN, Some(Stdio::from(reader)));
        writer.write_all(b"the first line\n").unwrap();
        wait(&running, |screen| screen.contains("the first line"));
        (running, writer)
    }
}

/// Waits until `done` says so of the screen. Returns when that was.
fn wait(running: &Tilog, done: impl Fn(&str) -> bool) -> Instant {
    let start = Instant::now();
    loop {
        let screen = running.screen();
        if done(&screen) {
            return Instant::now();
        }
        assert!(start.elapsed() < GIVE_UP, "it never came:\n{screen}");
        thread::sleep(Duration::from_micros(500));
    }
}

/// A big log through a pipe, until its last line is on the screen.
fn piped(bench: &Bench) -> Vec<Figure> {
    const BLOCK_LINES: usize = 10_000;
    let mut block = Vec::new();
    (0..BLOCK_LINES).for_each(|n| log_line(&mut block, n));

    let (running, mut writer) = bench.open_pipe();
    let start = Instant::now();
    for _ in 0..PIPED_LINES / BLOCK_LINES {
        writer.write_all(&block).unwrap();
    }
    writer.write_all(b"the last line\n").unwrap();
    let took = wait(&running, |screen| screen.contains("the last line")) - start;
    let usage = stop(running);
    vec![
        figure("5 million lines through a pipe", took.as_secs_f64(), "s"),
        figure("  memory", usage.peak_mb, "MB"),
    ]
}

/// A filter over the big log, until all of it is searched: one match, and a lot of them.
fn filters(bench: &Bench) -> Vec<Figure> {
    let mut figures = Vec::new();
    for (what, text) in [
        ("a filter over 1 GB, 1 match", "id=7654321 "),
        ("a filter over 1 GB, 1.3 million matches", "ERROR"),
        ("a filter over 1 GB, 4 million matches", "INFO"),
    ] {
        let mut running = bench.open_log();
        running.keys("&");
        running.keys(text);
        let start = Instant::now();
        running.press("\r");
        let took = wait(&running, |screen| {
            screen.contains("filter: ") && screen.contains(" match") && !screen.contains("scanning")
        }) - start;
        let usage = stop(running);
        figures.push(figure(what, took.as_secs_f64(), "s"));
        figures.push(figure("  memory", usage.peak_mb, "MB"));
    }
    figures
}

fn report(bench: &Bench) -> Vec<Figure> {
    let mut command = tilog(bench.binary, bench.scratch);
    command.args(["--report", "big.log"]).stdout(Stdio::null());
    let start = Instant::now();
    let usage = wait_for_end(&command.spawn().unwrap());
    vec![
        figure("--report of 1 GB", start.elapsed().as_secs_f64(), "s"),
        figure("  memory", usage.peak_mb, "MB"),
    ]
}

/// From a line being written to a quiet log until it is on the screen.
fn new_line(bench: &Bench) -> Vec<Figure> {
    let (running, mut writer) = bench.open_pipe();
    let times = (0..30).map(|n| {
        thread::sleep(Duration::from_millis(137)); // out of step with any timer of tilog
        let text = format!("line number {n}.");
        let start = Instant::now();
        writeln!(writer, "{text}").unwrap();
        wait(&running, |screen| screen.contains(&text)) - start
    });
    let figures = vec![figure("a new line on a quiet log", middle_ms(times), "ms")];
    stop(running);
    figures
}

/// From a key that scrolls until the screen has moved, with long lines wrapped.
fn key(bench: &Bench) -> Vec<Figure> {
    let mut running = bench.open_log();
    running.keys("\r");
    running.keys("w");
    running.keys("k");
    let times = (0..60).map(|_| {
        thread::sleep(Duration::from_millis(23));
        let before = running.screen();
        let start = Instant::now();
        running.press("k");
        wait(&running, |screen| screen != before) - start
    });
    let figures = vec![figure("a key that scrolls", middle_ms(times), "ms")];
    stop(running);
    figures
}

/// CPU use while nothing happens, and while a log grows at different speeds.
fn cpu(bench: &Bench) -> Vec<Figure> {
    let logs = [
        ("idle", 0),
        ("50 lines a second, one at a time", 50),
        ("2000 lines a second, one at a time", 2000),
    ];
    thread::scope(|scope| {
        let watched = logs.map(|(what, rate)| {
            scope.spawn(move || {
                // What starting costs is taken off: the same run, ended once it has started.
                let start = scope.spawn(move || growing(bench, rate, STARTED));
                let whole = growing(bench, rate, STARTED + WATCHED);
                let used = whole.cpu_secs - start.join().unwrap().cpu_secs;
                let percent = used.max(0.0) / WATCHED.as_secs_f64() * 100.0;
                [
                    figure(&format!("CPU, {what}"), percent, "%"),
                    figure("  memory", whole.peak_mb, "MB"),
                ]
            })
        });
        watched
            .into_iter()
            .flat_map(|figures| figures.join().unwrap())
            .collect()
    })
}

/// Runs a tilog for `time` while `rate` lines a second are written to it, each on its own.
fn growing(bench: &Bench, rate: usize, time: Duration) -> Usage {
    let (running, mut writer) = bench.open_pipe();
    let start = Instant::now();
    let mut written = 0;
    while start.elapsed() < time {
        while (written as f64) < start.elapsed().as_secs_f64() * rate as f64 {
            let mut line = Vec::new();
            log_line(&mut line, written);
            writer.write_all(&line).unwrap();
            written += 1;
        }
        thread::sleep(Duration::from_micros(300));
    }
    stop(running)
}

fn middle_ms(times: impl Iterator<Item = Duration>) -> f64 {
    let mut times: Vec<Duration> = times.collect();
    times.sort();
    times[times.len() / 2].as_secs_f64() * 1000.0
}

/// Ends a tilog and returns what it used.
fn stop(mut running: Tilog) -> Usage {
    running.child.kill().unwrap();
    let usage = wait_for_end(&running.child);
    running.reaped = true;
    usage
}

/// Waits for `child` to end. `Child::wait` doesn't say what the process used; `wait4` does.
fn wait_for_end(child: &Child) -> Usage {
    // SAFETY: all zeros is a valid `rusage` (plain numbers), and `wait4` only writes to the two
    // places it is given, which outlive the call.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        let mut status = 0;
        let pid = child.id() as i32;
        assert_eq!(libc::wait4(pid, &raw mut status, 0, &raw mut usage), pid);
        usage
    };
    let secs = |time: libc::timeval| time.tv_sec as f64 + time.tv_usec as f64 / 1e6;
    // Counted in bytes on macOS and in KiB everywhere else.
    let unit = if cfg!(target_os = "macos") {
        1.0
    } else {
        1024.0
    };
    Usage {
        cpu_secs: secs(usage.ru_utime) + secs(usage.ru_stime),
        peak_mb: usage.ru_maxrss as f64 * unit / (1024.0 * 1024.0),
    }
}
