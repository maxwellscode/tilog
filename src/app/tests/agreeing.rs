//! What a box or a command says is in the log can be found there: a list and what it opens look
//! at the same lines, and "not found" says where it looked.

use super::*;
use crate::kinds::{Tally, filter_text};
use crate::severity::{self, Level};
use std::time::Duration;

/// `content` as a file, open in its tab with all its lines there.
fn open_log(tag: &str, content: &[u8]) -> (std::path::PathBuf, App) {
    let dir = std::env::temp_dir().join(format!("tilog-app-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.log");
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let lines = content.iter().filter(|&&byte| byte == b'\n').count() as u64;
    let all = |app: &App| app.sources[0].total_lines() == lines;
    wait_until(&mut app, "the lines never arrived", all);
    (dir, app)
}

fn wait_until(app: &mut App, problem: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(app) {
        assert!(Instant::now() < deadline, "{problem}");
        app.pump_sources();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// How many matches the newest filter tile has.
fn matches(app: &App) -> Option<usize> {
    app.sources[0].tiles().last()?.matches()
}

const TIMED: &str = "2026-10-03 08:00:00 INFO all good\n\
                     2026-10-03 08:01:00 ERROR boom hard now\n\
                     2026-10-03 08:02:00 INFO all good\n";

#[test]
fn the_filter_of_every_kind_in_the_example_logs_finds_its_entries() {
    let mut kinds = 0;
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ending| ending != "log") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let errors: Vec<&str> = text
            .lines()
            .filter(|line| severity::level(line) == Some(Level::Error))
            .collect();
        let mut tally = Tally::default();
        for line in &errors {
            tally.add(line, None, 1, false);
        }
        for kind in tally.finish().kinds {
            let wanted = filter_text(&kind.example).expect("enough text");
            let found = errors.iter().filter(|line| line.contains(&wanted)).count() as u64;
            assert!(found >= kind.count, "{path:?}: {wanted} for {kind:?}");
            kinds += 1;
        }
    }
    assert!(kinds > 30, "only {kinds} kinds were looked at");
}

#[test]
fn an_error_with_odd_bytes_or_a_very_long_line_is_found_by_its_filter() {
    let mut latin1 = b"2026-10-03 08:00:00 ERROR gr\xfc\xdfe an alle hier\n".to_vec();
    latin1.extend_from_slice(TIMED.as_bytes());
    let long = format!(
        "2026-10-03 08:00:00 ERROR {}\n2026-10-03 08:00:01 INFO x\n",
        "far too long ".repeat(20_000)
    );
    for (tag, content) in [("latin1", latin1), ("long", long.into_bytes())] {
        let (dir, mut app) = open_log(tag, &content);
        press(&mut app, 'E');
        let kinds = &app.overlays.errors_box().unwrap().summary.kinds;
        let odd = |text: &str| text.contains("alle hier") || text.contains("far too");
        let row = kinds.iter().position(|kind| odd(&kind.message)).unwrap();
        for _ in 0..row {
            press(&mut app, 'j');
        }
        key(&mut app, KeyCode::Enter);
        wait_until(&mut app, "its filter finds nothing", |app| {
            matches(app) == Some(1)
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn a_filter_from_the_overview_is_of_the_log_not_of_the_tile_last_focused() {
    let (dir, mut app) = open_log("overview-filter", TIMED.as_bytes());
    app.run_command_line("filter good");
    app.tab = 0;
    app.run_command_line("filter boom");
    assert_eq!(app.tab, 1);
    let label = |app: &App| {
        let last = app.sources[0].tiles().last().unwrap();
        last.filter().unwrap().label().to_string()
    };
    assert_eq!(label(&app), "boom");
    wait_until(&mut app, "it finds nothing", |app| matches(app) == Some(1));

    // In the tab, the tile you look at is narrowed down.
    app.run_command_line("filter hard");
    assert_eq!(label(&app), "boom + hard");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn not_found_in_a_filter_tile_says_that_it_is_the_filter() {
    let (dir, mut app) = open_log("not-in-filter", TIMED.as_bytes());
    app.run_command_line("marker here 08:01");
    app.run_command_line("filter good");
    wait_until(&mut app, "no matches", |app| matches(app) == Some(2));
    app.run_command_line("search boom");
    assert_eq!(
        error_text(&app),
        "boom is not in this filter: Tab to the log, then n"
    );
    press(&mut app, ']');
    assert_eq!(
        error_text(&app),
        "no error lines in this filter: Tab to the log, then ]"
    );

    // As it says: in the main tile both are there.
    key(&mut app, KeyCode::Tab);
    press(&mut app, 'n');
    assert_eq!(error_text(&app), "");
    press(&mut app, ']');
    assert_eq!(error_text(&app), "");

    app.run_command_line("filter nowhere");
    app.run_command_line("goto 08:01");
    assert_eq!(
        error_text(&app),
        "nothing in this filter to go to: Tab to the log first"
    );
    press(&mut app, '#');
    assert_eq!(
        error_text(&app),
        "no marker has a line in this filter: Tab to the log, then #"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_line_that_is_not_there_is_not_jumped_to() {
    let (dir, mut app) = open_log("no-line", TIMED.as_bytes());
    app.run_command_line("goto 2");
    assert_eq!(info_text(&app), "jumped to line 2");
    app.run_command_line("goto 99");
    assert_eq!(error_text(&app), "no line 99: there are 3 lines");
    std::fs::remove_dir_all(&dir).unwrap();

    // A command's oldest lines are dropped, and the others keep their numbers.
    let mut app = App::new();
    let lines: Vec<String> = (1..=15_000).map(|n| format!("line {n}")).collect();
    stream_source(&mut app, &lines);
    app.tab = 1;
    app.run_command_line("goto 1");
    let said = error_text(&app);
    let first = said.strip_prefix("line 1 is no longer held: the first one is ");
    let first: u64 = first.expect(&said).parse().unwrap();
    assert!((2..15_000).contains(&first));
    for line in [first, 14_000] {
        app.run_command_line(&format!("goto {line}"));
        let main = app.sources[0].main();
        let row = main.jump_mark().unwrap().start;
        assert_eq!(main.text_between(row, row), [format!("line {line}")]);
    }
}

#[test]
fn the_errors_of_a_log_without_times_are_counted() {
    let log = b"starting\nERROR job 1 failed\nWARN slow\nERROR job 2 failed\ndone\n";
    let (dir, mut app) = open_log("untimed", log);
    press(&mut app, 'E');
    let kinds = |app: &App| -> Vec<(String, u64)> {
        let summary = &app.overlays.errors_box().unwrap().summary;
        let kinds = summary.kinds.iter();
        kinds
            .map(|kind| (kind.message.clone(), kind.count))
            .collect()
    };
    assert_eq!(kinds(&app), [("job # failed".to_string(), 2)]);
    lay_out(&mut app);

    // Which lines are of the last hour can't be told.
    app.run_command_line("errors 1h");
    assert_eq!(kinds(&app), []);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_time_is_found_past_a_long_dump_without_times() {
    let timed = |range: std::ops::Range<u32>| -> String {
        range
            .map(|n| format!("2026-10-03 08:{:02}:{:02} INFO row {n}\n", n / 60, n % 60))
            .collect()
    };
    let dump = "  \"worker\" waiting on a condition\n".repeat(3000);
    let ends_in_it = timed(0..600) + &dump;
    let (dir, mut app) = open_log("dump", ends_in_it.as_bytes());
    app.run_command_line("goto 08:05");
    assert_eq!(info_text(&app), "jumped to 08:05:00");
    std::fs::remove_dir_all(&dir).unwrap();

    // In the output of a command there is only what is held to look in.
    for text in [ends_in_it, timed(0..400) + &dump + &timed(400..600)] {
        let mut app = App::new();
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        stream_source(&mut app, &lines);
        app.tab = 1;
        for (name, minute) in [("early", "08:05"), ("late", "08:09")] {
            app.run_command_line(&format!("marker clear {name}"));
            app.run_command_line(&format!("marker {name} 2026-10-03 {minute}"));
            app.run_command_line("follow");
            press(&mut app, '#');
            assert_eq!(error_text(&app), "", "{name}");
            let main = app.sources[0].main();
            let row = main.jump_mark().unwrap().start;
            let line = main.text_between(row, row).pop().unwrap();
            assert!(line.contains(&format!("{minute}:00")), "{line}");
        }
    }
}
