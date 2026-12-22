//! Markers: the markers box, `#marker` in place of a time, and the marker's name on its line.

use super::*;
use crate::app::overlay::BoxKind;
use crate::command::{Between, Moment, StatsWindow};

#[test]
fn the_markers_box_jumps_to_a_marker_counts_from_it_and_removes_them() {
    let dir = std::env::temp_dir().join(format!("tilog-app-markers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rollout.log");
    let content: String = (0..60)
        .map(|m| format!("2026-10-03 08:{m:02}:00 INFO minute {m}\n"))
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let screen = Rect::new(0, 0, 100, 30);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    // A time is on the day of the log's newest line, so the lines have to be there.
    while app.sources[0].total_lines() < 60 {
        app.pump_sources();
    }
    let areas = app.areas(screen);
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };

    app.run_command_line("markers");
    assert!(!app.overlays.is_open(BoxKind::Markers));
    assert_eq!(
        error_text(&app),
        "no markers yet: set one with :marker deploy"
    );

    // The phases of a rollout, in order. The box lists the latest first, as `git log` does, and
    // the one set last starts out highlighted.
    for phase in ["drain 08:10", "deploy 08:20", "verify 08:40"] {
        app.run_command_line(&format!("marker {phase}"));
    }
    app.run_command_line("markers");
    assert_eq!(app.overlays.markers_box().unwrap().highlighted, 0);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    for shown in [
        "Markers",
        "#drain",
        "08:10:00",
        "deploy",
        "verify",
        "Enter jump",
        "a add",
    ] {
        assert!(text.contains(shown), "{shown} is in the box");
    }
    // A line of time: each marker an `o`, joined by `│` with how long the phase took.
    let lines: Vec<String> = app
        .markers_box_lines()
        .into_iter()
        .map(|(_, line)| line)
        .collect();
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[6], "○", "a circle closes the line of time");
    assert!(lines[0].starts_with("o  #verify ") && lines[4].starts_with("o  #drain "));
    assert!(
        lines[1].starts_with('│') && lines[1].ends_with("20m"),
        "{}",
        lines[1]
    );
    assert!(lines[3].ends_with("10m"), "{}", lines[3]);

    // `a` adds one: the prompt opens over the box, and the new one is highlighted after it.
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.prompt.input.text(), "marker ");
    app.prompt.input.set("marker check 08:30");
    press(&mut app, KeyCode::Enter);
    assert!(app.overlays.is_open(BoxKind::Markers));
    assert_eq!(
        app.overlays.markers_box().unwrap().highlighted,
        1,
        "between verify and deploy"
    );
    app.run_command_line("marker clear check");
    app.run_command_line("markers");

    // Enter jumps there, as `:goto deploy` does, and closes the box.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    assert!(!app.overlays.is_open(BoxKind::Markers));
    assert_eq!(info_text(&app), "jumped to 08:20:00");
    app.run_command_line("goto #drain");
    assert_eq!(info_text(&app), "jumped to 08:10:00");
    let marked = |app: &App| app.sources[0].main().jump_mark();
    assert!(marked(&app).is_some(), "the jump marks the line");

    // `s` opens `:stats` from it, to run as it is or adapt; the log volume box opens over the box.
    app.run_command_line("markers");
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(app.prompt.input.text(), "stats #verify");
    press(&mut app, KeyCode::Enter);
    assert!(
        app.overlays.is_open(BoxKind::Markers),
        "the markers box is under it"
    );
    app.overlays.close(BoxKind::Markers);
    let stats_box = app
        .overlays
        .take_stats_box()
        .expect("the log volume box opens");
    assert_eq!(
        stats_box.window,
        StatsWindow::Between(Between {
            from: Moment::Marker("verify".into()),
            to: None
        })
    );
    assert_eq!(stats_box.rows[0].stats.lines, 20, "08:40 to 08:59");

    // A phase, from one marker to the next: counted, and written to a file.
    app.run_command_line("stats #drain..#deploy");
    let stats_box = app.overlays.take_stats_box().expect("the box opens");
    assert_eq!(stats_box.rows[0].stats.lines, 10, "08:10 to 08:19");
    let out = dir.join("drain.txt");
    app.run_command_line(&format!("write #drain..#deploy {}", out.display()));
    assert!(
        info_text(&app).starts_with("wrote 10 lines (#drain 08:10:00 to #deploy 08:20:00) to "),
        "{}",
        info_text(&app)
    );
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(written.starts_with("2026-10-03 08:10:00") && written.lines().count() == 10);
    // The other way round counts nothing, so it says what to write instead.
    app.run_command_line("stats #deploy..#drain");
    assert!(app.overlays.take_stats_box().is_none());
    assert_eq!(
        error_text(&app),
        "#deploy..#drain ends before it starts: use #drain..#deploy"
    );
    app.overlays.close(BoxKind::Stats);
    // With dates, a phase that ends before it starts is said at once.
    app.run_command_line("marker late 2026-10-03 08:30");
    app.run_command_line("marker early 2026-10-03 08:25");
    app.run_command_line("stats #late..#early");
    assert!(!app.overlays.is_open(BoxKind::Stats));
    assert_eq!(
        error_text(&app),
        "#late..#early ends before it starts: use #early..#late"
    );
    // A plain time stands where a marker could, and the box says it as written.
    app.run_command_line("stats #drain..08:15");
    let stats_box = app.overlays.take_stats_box().expect("the box opens");
    assert_eq!(stats_box.rows[0].stats.lines, 5, "08:10 to 08:14");
    app.run_command_line("stats 08:30..2026-10-03T08:33");
    assert_eq!(app.overlays.stats_box().unwrap().rows[0].stats.lines, 3);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("08:30:00 to 2026-10-03 08:33:00"));
    app.overlays.close(BoxKind::Stats);
    app.run_command_line(&format!("write -f 08:50..08:52 {}", out.display()));
    assert!(
        info_text(&app).starts_with("wrote 2 lines (08:50:00 to 08:52:00) to "),
        "{}",
        info_text(&app)
    );
    app.run_command_line("stats #late..2026-10-03T08:00");
    assert_eq!(
        error_text(&app),
        "#late..2026-10-03T08:00:00 ends before it starts: use 2026-10-03T08:00:00..#late"
    );
    app.run_command_line("marker clear late");
    app.run_command_line("marker clear early");
    app.run_command_line(&format!("write #drain..#nope {}", out.display()));
    assert_eq!(
        error_text(&app),
        "no marker #nope: there is #drain, #deploy, #verify"
    );

    // `d` asks, another key forgets it, `d d` removes one.
    app.run_command_line("markers");
    press(&mut app, KeyCode::Char('G'));
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(info_text(&app), "press d again to remove #drain");
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(info_text(&app), "press d again to remove #deploy");
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(info_text(&app), "#deploy cleared");
    let names: Vec<&str> = app.markers.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["drain", "verify"]);
    assert!(
        marked(&app).is_some(),
        "drain's line stays while drain does"
    );

    // `D D` removes all, and the box goes with them.
    press(&mut app, KeyCode::Char('D'));
    assert_eq!(info_text(&app), "press D again to remove all 2 markers");
    press(&mut app, KeyCode::Char('D'));
    assert_eq!(info_text(&app), "2 markers cleared");
    assert!(app.markers.is_empty() && !app.overlays.is_open(BoxKind::Markers));
    assert_eq!(
        marked(&app),
        None,
        "a marker that is gone leaves no marked line"
    );

    // A line marked by something else since then stays.
    app.run_command_line("marker drain 08:10");
    app.run_command_line("goto #drain");
    app.run_command_line("goto 08:30");
    let other = marked(&app);
    assert!(other.is_some());
    app.run_command_line("marker clear");
    assert_eq!(marked(&app), other);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_line_where_a_marker_is_carries_its_name() {
    let dir = std::env::temp_dir().join(format!("tilog-app-labels-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rollout.log");
    // Every other minute, so a marker between two lines lands on the later one.
    let content: String = (0..30)
        .map(|m| format!("2026-10-03 08:{:02}:00 INFO minute {}\n", m * 2, m * 2))
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app
        .sources
        .first()
        .is_none_or(|source| source.total_lines() < 30)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.run_command_line("marker deploy 08:41");
    app.run_command_line("marker verify 08:50");
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..40)
        .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect())
        .collect();
    let row_of = |text: &str| {
        rows.iter()
            .find(|row| row.contains(text))
            .unwrap_or_else(|| panic!("{rows:#?}"))
    };
    assert!(
        row_of("minute 42").trim_end().ends_with("#deploy │"),
        "{rows:#?}"
    );
    assert!(row_of("minute 50").trim_end().ends_with("#verify │"));
    assert!(!row_of("minute 40").contains('#'), "before the marker");
    assert!(!row_of("minute 44").contains('#'), "after it");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn on_the_overview_a_marker_or_a_time_moves_every_source() {
    let dir = std::env::temp_dir().join(format!("tilog-app-overview-goto-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = App::new();
    for name in ["api", "web"] {
        let path = dir.join(format!("{name}.log"));
        let content: String = (0..60)
            .map(|m| format!("2026-10-03 08:{m:02}:00 INFO {name} minute {m}\n"))
            .collect();
        std::fs::write(&path, content).unwrap();
        app.add_path(path.to_str().unwrap()).unwrap();
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.sources.iter().any(|s| s.total_lines() < 60) {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(app.tab, 0);

    app.run_command_line("marker deploy 08:20");
    app.run_command_line("goto #deploy");
    assert_eq!(
        info_text(&app),
        "2 sources at 08:20:00 (:follow -a goes back to live)"
    );
    let marked = |app: &App| -> Vec<bool> {
        app.sources
            .iter()
            .map(|s| s.main().jump_mark().is_some())
            .collect()
    };
    assert_eq!(marked(&app), [true, true]);
    assert!(app.sources.iter().all(|s| !s.main().is_following()));

    // Clearing the marker takes the marked line away in both.
    app.run_command_line("marker clear deploy");
    assert_eq!(marked(&app), [false, false]);

    // A time does the same; in a source tab only that tile moves.
    app.run_command_line("follow -a");
    app.run_command_line("goto 08:30");
    assert!(info_text(&app).starts_with("2 sources at 08:30:00"));
    app.run_command_line("follow -a");
    app.tab = 1;
    app.run_command_line("goto 08:30");
    assert_eq!(info_text(&app), "jumped to 08:30:00");
    assert!(!app.sources[0].main().is_following());
    assert!(
        app.sources[1].main().is_following(),
        "the other source stays"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn now_tops_the_markers_box_when_the_latest_marker_was_set_live() {
    let mut app = App::new();
    app.run_command_line("marker deploy 08:16");
    let lines = |app: &App| -> Vec<String> {
        app.markers_box_lines()
            .into_iter()
            .map(|(_, line)| line)
            .collect()
    };
    // A time of the log: now could be days away from it, so it isn't shown.
    assert_eq!(lines(&app).len(), 3);

    app.run_command_line("marker verify");
    let shown = lines(&app);
    assert_eq!(shown.len(), 7, "{shown:?}");
    assert!(shown[0].starts_with("●  now "), "{shown:?}");
    assert!(
        shown[1].starts_with('│') && shown[1].ends_with("0s"),
        "{shown:?}"
    );
    assert!(shown[2].starts_with("o  #verify "), "{shown:?}");
    // `now` is not a row: the highlight is on the marker.
    app.run_command_line("markers");
    let rows: Vec<Option<usize>> = app
        .markers_box_lines()
        .into_iter()
        .map(|(row, _)| row)
        .collect();
    assert_eq!(rows, [None, None, Some(0), None, Some(1), None, None]);
    assert_eq!(app.overlays.markers_box().unwrap().highlighted, 0);
}

#[test]
fn a_hash_lists_the_markers_while_they_are_typed() {
    let (dir, paths) = logs("hashlist", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    for (name, at) in [("deploy", "08:00"), ("drain", "08:05"), ("verify", "08:10")] {
        app.run_command_line(&format!("marker {name} {at}"));
    }
    let listed = |app: &App| app.prompt.candidates.items.clone();

    // Newest first, as in the markers box, and narrowing as more is typed.
    type_text(&mut app, ":stats ");
    assert!(listed(&app).is_empty(), "nothing before the #");
    type_text(&mut app, "#");
    assert_eq!(listed(&app), ["#verify", "#drain", "#deploy"]);
    type_text(&mut app, "d");
    assert_eq!(listed(&app), ["#drain", "#deploy"]);
    key(&mut app, KeyCode::Backspace);
    assert_eq!(listed(&app).len(), 3, "Backspace widens it again");
    type_text(&mut app, "x");
    assert!(listed(&app).is_empty(), "no such marker: no list");

    // Enter puts the highlighted one in; Enter again runs the line.
    key(&mut app, KeyCode::Backspace);
    type_text(&mut app, "dr");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.prompt.input.text(), "stats #drain");
    assert!(!app.overlays.is_open(BoxKind::Stats));
    key(&mut app, KeyCode::Enter);
    assert!(app.overlays.is_open(BoxKind::Stats), "the line ran");
    key(&mut app, KeyCode::Esc);

    // Typed out in full, Enter runs it at once; after `..` the second of a phase is listed.
    type_text(&mut app, ":goto #deploy");
    assert!(listed(&app).is_empty(), "nothing left to choose");
    type_text(&mut app, "..#");
    assert_eq!(listed(&app).len(), 3);
    key(&mut app, KeyCode::Esc);

    // Every command that takes a time lists them, the alias too.
    for line in [":errors #", ":report #", ":write #", ":w -f #", ":g #"] {
        type_text(&mut app, line);
        assert_eq!(listed(&app).len(), 3, "{line}");
        key(&mut app, KeyCode::Esc);
    }

    // :marker names a new one: no list.
    type_text(&mut app, ":marker #");
    assert!(listed(&app).is_empty());
    key(&mut app, KeyCode::Esc);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A Raspberry Pi in UTC+1 writes its local time, without a zone. `:offset -1h` says so, and a
/// marker set now is then at the same moment there as in a log in UTC, for every command.
#[test]
fn a_marker_set_now_is_the_same_moment_in_a_log_with_a_clock_offset() {
    let dir = std::env::temp_dir().join(format!("tilog-app-marker-zone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The marker is at 08:30 UTC; both logs have one line a minute from 08:00 to 08:59 UTC.
    let write = |name: &str, hour: u32| {
        let path = dir.join(name);
        let content: String = (0..60)
            .map(|m| format!("2026-10-03 {hour:02}:{m:02}:00 ERROR minute {m}\n"))
            .collect();
        std::fs::write(&path, content).unwrap();
        path.to_str().unwrap().to_string()
    };
    let mut app = App::new();
    app.add_path(&write("utc.log", 8)).unwrap();
    app.add_path(&write("pi.log", 9)).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.sources.iter().any(|source| source.total_lines() < 60) {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.markers.restore(&[crate::session::SavedMarker {
        name: "deploy".into(),
        at: "2026-10-03 08:30:00".into(),
        live: true,
    }]);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let counted = |app: &mut App| -> Vec<u64> {
        app.run_command_line("stats #deploy");
        let rows = &app.overlays.stats_box().unwrap().rows;
        rows.iter().map(|row| row.stats.lines).collect()
    };
    assert_eq!(counted(&mut app), [30, 60], "the pi is an hour ahead");
    app.tab = 2;
    app.run_command_line("offset -1h");
    app.tab = 0;
    assert_eq!(counted(&mut app), [30, 30], "the overview");
    app.tab = 2;
    assert_eq!(counted(&mut app), [30], "the source's tab");
    app.overlays.close(BoxKind::Stats);

    app.run_command_line("errors #deploy");
    let kinds = &app.overlays.errors_box().unwrap().summary.kinds;
    assert_eq!(kinds.iter().map(|kind| kind.count).sum::<u64>(), 30);
    app.overlays.close(BoxKind::Errors);

    let saved = dir.join("phase.txt");
    app.run_command_line(&format!("write #deploy {}", saved.display()));
    let saved = std::fs::read_to_string(saved).unwrap();
    assert!(saved.starts_with("2026-10-03 09:30:00") && saved.lines().count() == 30);

    // The jump lands on it, and the line there carries the marker's name.
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.run_command_line("goto #deploy");
    assert_eq!(info_text(&app), "jumped to 09:30:00");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cells = terminal.backend().buffer().content();
    let rows: Vec<String> = cells
        .chunks(100)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect();
    assert!(
        rows.iter()
            .any(|row| row.contains("09:30:00") && row.contains(" #deploy ")),
        "{rows:#?}"
    );

    // A merged timeline has one clock, UTC: the pi's lines count from the marker too, whose name
    // is on the first line after it, and the title says which tab is shifted.
    app.run_command_line("merge");
    app.run_command_line("stats #deploy");
    assert_eq!(app.overlays.stats_box().unwrap().rows[0].stats.lines, 60);
    app.overlays.close(BoxKind::Stats);
    app.run_command_line("goto #deploy");
    assert_eq!(info_text(&app), "jumped to 08:30:00");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cells = terminal.backend().buffer().content();
    let merged: Vec<String> = cells
        .chunks(100)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect();
    assert!(merged[1].starts_with("┌ <merged 1: 2:> ─") && merged[1].contains(" ◂ 1 offset ─ "));
    let labelled: Vec<&String> = merged.iter().filter(|r| r.contains(" #deploy ")).collect();
    // (The tab bar has it as well.)
    assert_eq!(
        labelled.iter().filter(|r| r.contains("minute 30")).count(),
        1,
        "{merged:#?}"
    );
    let on_bar = merged[2..].iter().filter(|row| row.ends_with('#')).count();
    assert_eq!(on_bar, 1, "{merged:#?}");
    app.tab = 2;

    // The title says that the clock is shifted, until it no longer is.
    assert!(
        rows.iter()
            .any(|row| row.contains(" offset -1h ─ paused ┐"))
    );
    app.run_command_line("offset 0");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cells = terminal.backend().buffer().content();
    let text: String = cells.iter().map(|cell| cell.symbol()).collect();
    assert!(!text.contains("offset -1h ─"), "{text}");

    // A time that was typed is read as it stands in the log on screen.
    app.run_command_line("goto 09:10");
    assert_eq!(info_text(&app), "jumped to 09:10:00");
    app.run_command_line("stats 09:50");
    assert_eq!(app.overlays.stats_box().unwrap().rows[0].stats.lines, 10);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Every line of the log is one of ten rows of the bar, and the marker's row has the `#`.
#[test]
fn the_scroll_bar_shows_where_the_markers_are() {
    let dir = std::env::temp_dir().join(format!("tilog-app-bar-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rollout.log");
    // 100 lines, one a second; the lines of a stack trace have no time.
    let content: String = (0..100)
        .map(|n| match n % 10 {
            7..=9 => "    at com.example.Pool.take(Pool.java:42)\n".to_string(),
            _ => format!("2026-10-03 08:{:02}:{:02} INFO line {n}\n", n / 60, n % 60),
        })
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.sources[0].total_lines() < 100 {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let bar = |app: &mut App, rows: u16| -> String {
        let backend = ratatui::backend::TestBackend::new(80, rows);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (2..rows - 2).map(|y| buffer[(79, y)].symbol()).collect()
    };
    // The tab bar, two borders and the status line leave ten rows.
    assert_eq!(bar(&mut app, 14), "│││││││││┃");
    app.run_command_line("marker drain 08:00:35");
    app.run_command_line("marker deploy 08:00:36");
    // Between line 56 and line 60: only lines without a time are there.
    app.run_command_line("marker verify 08:00:58");
    assert_eq!(bar(&mut app, 14), "│││#││#││┃", "35 and 36 share a row");
    app.run_command_line("marker now 08:01:33");
    assert_eq!(bar(&mut app, 14), "│││#││#││#", "over the thumb");
    app.run_command_line("marker clear");
    // The first line, a time before every line, and one after them all.
    for time in ["08:00:00", "07:00:00", "2026-10-04 08:00:00"] {
        app.run_command_line(&format!("marker x {time}"));
        assert_eq!(bar(&mut app, 14), "│││││││││┃", "{time}");
    }
    // It stays on its line: 100 more lines push it up the bar.
    app.run_command_line("marker x 2026-10-03 08:00:35");
    assert_eq!(bar(&mut app, 14), "│││#│││││┃");
    let more: String = (0..100)
        .map(|n| format!("2026-10-03 08:10:{:02} INFO more\n", n / 2))
        .collect();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut file, more.as_bytes()).unwrap();
    while app.sources[0].total_lines() < 200 {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(bar(&mut app, 14), "│#│││││││┃");
    app.run_command_line("clear");
    assert!(!bar(&mut app, 14).contains('#'), "its line is gone");
    // Everything fits: there is no bar to put it on.
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    app.pump_sources();
    app.run_command_line("marker x 08:00:35");
    assert!(!bar(&mut app, 250).contains('#'));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_hash_key_goes_from_marker_to_marker_newest_first() {
    let dir = std::env::temp_dir().join(format!("tilog-app-hash-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rollout.log");
    // More lines than are loaded: the first marker is in the part that is only on disk.
    let content: String = (0..30_000)
        .map(|n| {
            let (hour, minute, second) = (n / 3600, n / 60 % 60, n % 60);
            format!("2026-10-03 {hour:02}:{minute:02}:{second:02} INFO line {n}\n")
        })
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.sources[0].total_lines() < 10_000 {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    key(&mut app, KeyCode::Char('#'));
    assert_eq!(
        error_text(&app),
        "no markers yet: set one with :marker deploy"
    );
    app.run_command_line("marker now");
    key(&mut app, KeyCode::Char('#'));
    assert_eq!(
        error_text(&app),
        "no marker has a line here: :markers shows their times"
    );

    for marker in [
        "drain 2026-10-03 00:10:00",
        "verify 2026-10-03 08:10:00",
        "deploy 2026-10-03 08:00:00",
    ] {
        app.run_command_line(&format!("marker {marker}"));
    }
    let press = |app: &mut App| {
        key(app, KeyCode::Char('#'));
        info_text(app)
    };
    assert_eq!(
        press(&mut app),
        "#verify 2026-10-03 08:10:00 UTC (1 of 3, # for the next)"
    );
    assert_eq!(
        press(&mut app),
        "#deploy 2026-10-03 08:00:00 UTC (2 of 3, # for the next)"
    );
    assert_eq!(
        press(&mut app),
        "#drain 2026-10-03 00:10:00 UTC (3 of 3, # for the next)"
    );
    assert!(app.sources[0].main().is_history_view(), "read from disk");
    let at = app.sources[0].main().marked_rows().unwrap();
    let line = app.sources[0].main().text_between(at.start, at.start);
    assert_eq!(line, ["2026-10-03 00:10:00 INFO line 600"]);
    assert_eq!(
        press(&mut app),
        "#verify 2026-10-03 08:10:00 UTC (1 of 3, # for the next)"
    );
    press(&mut app);
    key(&mut app, KeyCode::Char('G'));
    assert_eq!(
        press(&mut app),
        "#verify 2026-10-03 08:10:00 UTC (1 of 3, # for the next)",
        "from the live end"
    );

    // On the overview too.
    app.tab = 0;
    for name in ["drain", "deploy"] {
        app.run_command_line(&format!("marker clear {name}"));
    }
    assert_eq!(
        press(&mut app),
        "#verify 2026-10-03 08:10:00 UTC (the only one here)"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The clock of a Raspberry Pi in UTC+1 again: a marker typed as its log writes the time and one
/// set now are on one clock, so the box has them in the right order with the right gap.
#[test]
fn a_typed_marker_and_one_set_now_are_on_one_clock() {
    let dir = std::env::temp_dir().join(format!("tilog-app-marker-clock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pi.log");
    let content: String = (0..60)
        .map(|m| format!("2026-10-03 19:{m:02}:00 INFO minute {m}\n"))
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    while app.sources[0].total_lines() < 60 {
        app.pump_sources();
    }
    app.run_command_line("offset -1h");
    // Set live at 18:21:17 UTC, when the pi's clock said 19:21:17.
    app.markers.restore(&[crate::session::SavedMarker {
        name: "t1".into(),
        at: "2026-10-03 18:21:17".into(),
        live: true,
    }]);
    app.run_command_line("marker typed 18:30");
    assert_eq!(
        info_text(&app),
        "#typed set at 2026-10-03 17:30:00 UTC (18:30:00 in this log)"
    );
    app.run_command_line("markers");
    let lines: Vec<String> = app
        .markers_box_lines()
        .into_iter()
        .map(|(_, line)| line)
        .collect();
    let row = |text: &str| lines.iter().position(|line| line.contains(text)).unwrap();
    let (live, typed) = (
        row("18:21:17 UTC  19:21:17 in this log"),
        row("17:30:00 UTC  18:30:00 in this log"),
    );
    assert!(live < typed, "the latest first: {lines:#?}");
    assert!(lines[live + 1].ends_with("51m 17s"), "{lines:#?}");
    app.overlays.close(BoxKind::Markers);

    // Between them are the lines the pi wrote from 18:30:00 to 19:21:17.
    app.run_command_line("stats #typed..#t1");
    assert_eq!(app.overlays.stats_box().unwrap().rows[0].stats.lines, 22);
    app.overlays.close(BoxKind::Stats);
    // A marker and a time of the log, too: 19:21:17 there is before 19:30.
    app.run_command_line("stats #t1..2026-10-03T19:30");
    assert_eq!(app.overlays.stats_box().unwrap().rows[0].stats.lines, 8);
    std::fs::remove_dir_all(dir).unwrap();
}
