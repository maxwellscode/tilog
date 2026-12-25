//! What a box or a command says is in the log can be found there: a list and what it opens look
//! at the same lines, and "not found" says where it looked.

use super::*;
use crate::filter::{Filter, FilterSpec};
use crate::kinds::{Tally, filter_texts};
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
fn the_filter_of_every_kind_in_the_example_logs_finds_just_its_entries() {
    let mut kinds = 0;
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ending| ending != "log") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let is_error = |line: &str| severity::level(line) == Some(Level::Error);
        let mut tally = Tally::default();
        for line in text.lines().filter(|line| is_error(line)) {
            tally.add(line, None, 1, false);
        }
        let found = tally.finish().kinds;
        for kind in &found {
            let others = found.iter().filter(|other| *other != kind);
            let others: Vec<String> = others.map(|other| other.example.clone()).collect();
            let mut specs = vec![FilterSpec::errors()];
            let texts = filter_texts(&kind.example, &others);
            specs.extend(texts.into_iter().map(FilterSpec::exact));
            let filter = Filter::from_specs(&specs).unwrap();
            let matching = |line: &&str| {
                let mut entry = filter.start_entry();
                entry.feed(&filter, line.as_bytes());
                entry.is_match()
            };
            let lines: Vec<&str> = text.lines().filter(matching).collect();
            assert!(
                lines.iter().all(|line| is_error(line)),
                "{path:?}: {kind:?}"
            );
            assert_eq!(lines.len() as u64, kind.count, "{path:?}: {kind:?}");
            kinds += 1;
        }
    }
    assert!(kinds > 40, "only {kinds} kinds were looked at");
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

#[test]
fn the_filter_of_an_error_shows_as_many_entries_as_the_box_counted() {
    let entry = |n: u32, line: &str| format!("2026-10-03 08:00:{n:02} {line}\n");
    let mut log = String::new();
    for n in 0..9 {
        log += &entry(n, &format!("ERROR Payment failed for order {n}"));
        log += match n {
            0..6 => "    java.net.SocketTimeoutException: Read timed out\n",
            _ => "    java.net.ConnectException: Connection refused\n",
        };
        log += "        at com.example.GatewayClient.post(GatewayClient.java:42)\n";
    }
    // The same words, but no error.
    log += &entry(
        10,
        "INFO Payment failed for order 3: Read timed out, trying again",
    );
    let (dir, mut app) = open_log("as-many", log.as_bytes());

    let filter_of = |app: &mut App, row: usize| {
        press(app, 'E');
        for _ in 0..row {
            press(app, 'j');
        }
        let count = app.overlays.errors_box().unwrap().summary.kinds[row].count;
        key(app, KeyCode::Enter);
        let filter = app.sources[0].tiles().last().unwrap().filter().cloned();
        (count, filter.unwrap().label())
    };
    for (row, count, why) in [(0, 6, "Read timed out"), (1, 3, "Connection refused")] {
        let (counted, label) = filter_of(&mut app, row);
        assert_eq!(counted, count);
        assert!(label.starts_with("<errors> + Payment failed for order + "));
        assert!(label.ends_with(why), "{label}");
        wait_until(&mut app, "not as many", |app| {
            matches(app) == Some(count as usize)
        });
    }

    // It can go into a file name.
    let file = app.suggested_file();
    assert!(file.starts_with("app-errors-Payment-failed-for"), "{file}");

    // However long the filter, the title has the count.
    let title = app.sources[0].tiles().last().unwrap().title("", 45);
    assert!(title.ends_with("… · 3 matches "), "{title}");
    assert!(title.chars().count() <= 45, "{title}");

    // Each line on its own: the exception is not in the entry any more, and not looked for.
    app.run_command_line("close filters");
    app.run_command_line("group off");
    let (_, label) = filter_of(&mut app, 0);
    assert_eq!(label, "<errors> + Payment failed for order");
    wait_until(&mut app, "it finds nothing", |app| matches(app) == Some(9));
    std::fs::remove_dir_all(&dir).unwrap();
}
