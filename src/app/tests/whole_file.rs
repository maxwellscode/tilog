//! Files with more lines than are loaded: searching, stepping through errors, counting them and
//! going to the start cover all of the file.

use super::*;
use crate::app::overlay::BoxKind;
use std::time::Duration;

/// A log of 30,000 lines, of which the last 10,000 are loaded, open in its tab. Errors are at
/// lines 7 and 9,000 (not loaded) and 25,000; `needle` is at line 5, `Pin` at 5 and 29,000.
fn big_log(tag: &str) -> (std::path::PathBuf, App) {
    let dir = std::env::temp_dir().join(format!("tilog-app-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.log");
    let text: String = (0..30_000)
        .map(|n| {
            let (m, s) = (n / 60 % 60, n % 60);
            let what = match n {
                5 => "INFO needle Pin",
                7 => "ERROR first",
                9_000 => "ERROR second",
                25_000 => "ERROR third",
                29_000 => "INFO Pin",
                _ => "INFO filler",
            };
            format!("2026-10-03 {:02}:{m:02}:{s:02} {what} {n}\n", n / 3600)
        })
        .collect();
    std::fs::write(&path, text).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.sources[0].total_lines() < 10_000 {
        assert!(Instant::now() < deadline, "the lines never arrived");
        app.pump_sources();
        std::thread::sleep(Duration::from_millis(5));
    }
    lay_out(&mut app);
    (dir, app)
}

/// Waits for a search or a count that took longer than the key press.
fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let counting = |app: &App| {
        let open = app.overlays.errors_box();
        open.is_some_and(|open| open.summary.counting)
    };
    while app.searching.is_some() || counting(app) {
        assert!(Instant::now() < deadline, "it never ended");
        app.check_search();
        app.check_errors();
        std::thread::sleep(Duration::from_millis(5));
    }
    app.pump_sources();
    lay_out(app);
}

/// The number at the end of the line that the last jump of `]`/`[` marked.
fn marked(app: &App) -> Option<String> {
    let main = app.tile_ref(0).unwrap();
    let row = main.jump_mark()?.start;
    let text = main.text_between(row, row).pop()?;
    text.rsplit(' ').next().map(str::to_string)
}

fn shows(app: &App, what: &str) -> bool {
    let rows = app.tile_ref(0).unwrap().visible(20);
    rows.iter().any(|row| row.contains(what))
}

#[test]
fn a_search_goes_on_in_the_part_of_the_file_that_is_not_loaded() {
    let (dir, mut app) = big_log("whole-search");
    app.run_command_line("search needle");
    settle(&mut app);
    assert!(shows(&app, "needle Pin 5"));
    assert!(app.tile_ref(0).unwrap().is_history_view());
    assert_eq!(error_text(&app), "");

    // The newest first, then back, over the edge of what is loaded, and round.
    press(&mut app, 'G');
    app.run_command_line("search Pin");
    settle(&mut app);
    assert!(shows(&app, "INFO Pin 29000"));
    for (key, line, says) in [
        ('N', "Pin 5", ""),
        ('N', "Pin 29000", "search wrapped around"),
        ('n', "Pin 5", "search wrapped around"),
        ('n', "Pin 29000", ""),
    ] {
        press(&mut app, key);
        settle(&mut app);
        assert!(shows(&app, line), "{key} to {line}");
        assert_eq!(info_text(&app), says, "{key} to {line}");
    }

    app.run_command_line("search nowhere");
    settle(&mut app);
    assert_eq!(error_text(&app), "pattern not found: nowhere");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_error_keys_and_the_errors_box_know_every_error_of_the_file() {
    let (dir, mut app) = big_log("whole-errors");
    for (key, line) in [('[', "25000"), ('[', "9000"), ('[', "7"), (']', "9000")] {
        press(&mut app, key);
        settle(&mut app);
        assert_eq!(marked(&app).as_deref(), Some(line), "{key}");
        assert_eq!(info_text(&app), "");
    }
    press(&mut app, ']');
    settle(&mut app);
    assert_eq!(marked(&app).as_deref(), Some("25000"));
    press(&mut app, ']');
    settle(&mut app);
    assert_eq!(marked(&app).as_deref(), Some("7"));
    assert_eq!(info_text(&app), "error lines wrapped around");

    // Counted: all three, whatever the tile shows, and in a window of time that reaches back.
    let count = |app: &App| {
        let summary = &app.overlays.errors_box().unwrap().summary;
        (summary.entries(), summary.partial)
    };
    press(&mut app, 'E');
    settle(&mut app);
    assert_eq!(count(&app), (3, false));
    app.run_command_line("errors 6h"); // from line 8,399 on
    settle(&mut app);
    assert_eq!(count(&app), (2, false));

    // On the overview, too.
    app.overlays.close(BoxKind::Errors);
    app.tab = 0;
    app.run_command_line("errors");
    settle(&mut app);
    assert_eq!(count(&app), (3, false));
    let kinds = &app.overlays.errors_box().unwrap().summary.kinds;
    assert!(
        kinds
            .iter()
            .all(|kind| kind.sources == [app.sources[0].id()])
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn g_goes_to_the_first_line_of_the_file_and_scrolling_up_gets_there_too() {
    let (dir, mut app) = big_log("whole-start");
    press(&mut app, 'g');
    lay_out(&mut app);
    let first = |app: &App| app.tile_ref(0).unwrap().visible(20)[0].clone();
    assert!(first(&app).ends_with("INFO filler 0"), "{}", first(&app));
    press(&mut app, 'j');
    assert!(first(&app).ends_with("INFO filler 1"), "and on from there");
    press(&mut app, 'G');
    assert!(!app.tile_ref(0).unwrap().is_history_view());

    // Up from the end, a page at a time, no line is skipped.
    let mut expected = 30_000;
    for _ in 0..3_000 {
        let top = first(&app);
        let number: i32 = top.rsplit(' ').next().unwrap().parse().unwrap();
        assert!(number < expected, "{number} after {expected}");
        assert!(number > expected - 60, "{number} after {expected}");
        expected = number;
        if number == 0 {
            break;
        }
        press(&mut app, 'b');
    }
    assert_eq!(expected, 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_key_ends_a_search_that_is_still_running() {
    let (dir, mut app) = big_log("whole-stop");
    let start = |app: &mut App| {
        let mut main = app.tile_mut(0).unwrap();
        let crate::tile::Found::Beyond(beyond) =
            main.find_match(&Highlight::literal("nowhere"), 20, crate::tile::Find::First)
        else {
            panic!("there is more of the file");
        };
        app.search_for_test(beyond);
    };
    start(&mut app);
    key(&mut app, KeyCode::Esc);
    assert!(app.searching.is_none());
    assert_eq!(info_text(&app), "search stopped");
    assert_eq!(app.tab, 1, "Esc did nothing else");

    start(&mut app);
    press(&mut app, 'k');
    assert!(app.searching.is_none(), "another key stops it, and works");
    assert!(!app.tile_ref(0).unwrap().is_following());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_line_is_counted_from_the_start_of_the_file() {
    let (dir, mut app) = big_log("goto-line");
    for line in [1, 6, 9_001, 25_001, 30_000] {
        app.run_command_line(&format!("goto {line}"));
        settle(&mut app);
        assert_eq!(info_text(&app), format!("jumped to line {line}"));
        // The lines count from 0.
        assert_eq!(marked(&app), Some((line - 1).to_string()));
    }
    app.run_command_line("goto 30001");
    settle(&mut app);
    assert_eq!(error_text(&app), "no line 30001: the log is shorter");
    assert_eq!(marked(&app), Some("29999".to_string()), "the view stays");
    std::fs::remove_dir_all(&dir).unwrap();
}
