//! Filters, search, error keys and jumps in time, across tiles and sources.

use super::*;
use crate::command::{Between, StatsWindow};

#[test]
fn n_in_a_filter_pane_moves_the_main_pane_to_the_match() {
    let dir = std::env::temp_dir().join(format!("tilog-app-nstep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.log").to_string_lossy().into_owned();
    let content: String = (0..20_000)
        .map(|i| {
            if i == 100 {
                "needle here\n".to_string()
            } else {
                format!("2026-10-03 08:00:00 filler {i}\n")
            }
        })
        .collect();
    std::fs::write(&path, content).unwrap();

    let mut app = App::new();
    app.add_path(&path).unwrap();
    app.tab = 1;
    app.run_command_line("filter needle");
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.tile_ref(1).and_then(Tile::matches) != Some(1) {
        assert!(
            std::time::Instant::now() < deadline,
            "the filter found nothing"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.sources[0].set_focus(1);

    let press = |app: &mut App, ch: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), &areas);
    };
    press(&mut app, 'n');
    let main = app.tile_ref(0).unwrap();
    assert!(
        main.visible(areas.tile_height(0))
            .contains(&"needle here".to_string())
    );
    assert!(
        main.is_history_view(),
        "line 100 is far from the loaded end"
    );

    // G in the main pane returns it to the live end.
    app.sources[0].set_focus(0);
    press(&mut app, 'G');
    assert!(!app.tile_ref(0).unwrap().is_history_view());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn follow_all_resumes_following_in_every_tile_of_every_source() {
    let (dir, paths) = logs("followall", 2);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    for tab in 1..=2 {
        app.tab = tab;
        app.run_command_line("filter line");
        app.sources[tab - 1].tile_mut(0).unwrap().jump_to_start();
    }
    assert!(
        app.sources
            .iter()
            .all(|source| !source.main().is_following())
    );

    app.tab = 0;
    app.run_command_line("follow all");
    for source in &app.sources {
        assert!(source.tiles().iter().all(|tile| tile.is_following()));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn filter_a_opens_the_filter_on_every_source_and_pause_all_freezes_them() {
    let (dir, paths) = logs("filtera", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.run_command_line("filter -a line");
    for source in &app.sources {
        assert_eq!(source.tiles().len(), 2, "main tile and one filter");
        assert_eq!(
            source.tiles()[1].filter().map(|f| f.label()),
            Some("line".into())
        );
    }

    app.run_command_line("pause all");
    for source in &app.sources {
        assert!(source.tiles().iter().all(|tile| !tile.is_following()));
    }
    app.run_command_line("follow all");
    assert!(
        app.sources
            .iter()
            .all(|source| source.main().is_following())
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn n_in_a_filter_of_a_stream_moves_the_main_pane_and_a_search_does_too() {
    let mut app = App::new();
    let lines: Vec<String> = (0..200)
        .map(|i| match i {
            40 => "2026-10-03 08:00:00 INFO needle alpha".to_string(),
            150 => "2026-10-03 08:00:00 INFO needle beta".to_string(),
            _ => format!("2026-10-03 08:00:00 INFO filler {i}"),
        })
        .collect();
    stream_source(&mut app, &lines);
    app.tab = 1;
    app.run_command_line("filter needle");
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, ch: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), &areas);
    };
    let main_shows = |app: &App, text: &str| {
        app.tile_ref(0)
            .unwrap()
            .visible(areas.tile_height(0))
            .iter()
            .any(|row| row.ends_with(text))
    };
    assert_eq!(app.target_index(), 1, "the new filter is focused");

    // Without a search, `n` steps through the filter's entries and the main pane follows.
    press(&mut app, 'n');
    assert!(main_shows(&app, "needle alpha"));
    press(&mut app, 'n');
    assert!(main_shows(&app, "needle beta"));
    press(&mut app, 'N');
    assert!(main_shows(&app, "needle alpha"));

    // With a search on, `n` goes to the next hit in the filter pane, and the main pane follows.
    app.highlight = Some(Highlight::literal("beta"));
    press(&mut app, 'n');
    assert!(main_shows(&app, "needle beta"));
}

#[test]
fn a_search_in_a_file_filter_pane_also_moves_the_main_pane() {
    let dir = std::env::temp_dir().join(format!("tilog-app-fsearch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.log").to_string_lossy().into_owned();
    let content: String = (0..20_000)
        .map(|i| match i {
            100 => "WARN disk almost full on sda1\n".to_string(),
            200 => "WARN disk almost full on sdb1\n".to_string(),
            _ => format!("2026-10-03 08:00:00 INFO filler {i}\n"),
        })
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(&path).unwrap();
    app.tab = 1;
    app.run_command_line("filter WARN");
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.tile_ref(1).and_then(Tile::matches) != Some(2) {
        assert!(
            std::time::Instant::now() < deadline,
            "the filter found nothing"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.highlight = Some(Highlight::literal("sdb1"));
    app.on_key(
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        &areas,
    );

    let main = app.tile_ref(0).unwrap();
    assert!(main.is_history_view());
    assert!(
        main.visible(areas.tile_height(0))
            .iter()
            .any(|row| row.ends_with("sdb1"))
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn errors_on_the_overview_lead_on_to_the_next_source_that_has_some() {
    let mut app = App::new();
    let quiet: Vec<String> = (0..20).map(|i| format!("INFO fine {i}")).collect();
    let mut noisy = quiet.clone();
    noisy[5] = "ERROR first".to_string();
    noisy[15] = "ERROR second".to_string();
    stream_source(&mut app, &quiet);
    stream_source(&mut app, &quiet);
    stream_source(&mut app, &noisy);
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, c: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), &areas);
    };

    // The selected source has none: on to the next that has, past the one without.
    press(&mut app, ']');
    assert_eq!(app.selected, 2);
    assert_eq!(info_text(&app), "on to the errors of stdin");
    let first = app.sources[2].main().marked_rows().unwrap().start;
    // Within that source as before, and when it would wrap, the only one with errors wraps.
    press(&mut app, ']');
    assert_eq!(
        app.sources[2].main().marked_rows().unwrap().start,
        first + 10
    );
    press(&mut app, ']');
    assert_eq!(app.selected, 2);
    assert_eq!(info_text(&app), "error lines wrapped around");
    // The others did not move.
    assert!(app.sources[0].main().is_following());
}

#[test]
fn goto_with_a_sign_moves_by_that_much_from_the_time_shown() {
    let dir = std::env::temp_dir().join(format!("tilog-app-goto-by-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("minutes.log");
    let content: String = (0..60)
        .map(|m| format!("2026-10-03 08:{m:02}:00 INFO minute {m}\n"))
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    // Drawing tells the tile how tall it is, as on the screen.
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    let mut draw = |app: &App| {
        terminal.draw(|frame| app.render(frame)).unwrap();
    };
    draw(&app);

    app.run_command_line("goto 08:30");
    assert_eq!(info_text(&app), "jumped to 08:30:00");
    draw(&app);
    app.run_command_line("goto -5m");
    assert_eq!(
        info_text(&app),
        "jumped to 08:25:00",
        "from the time shown, not the newest"
    );
    draw(&app);
    app.run_command_line("goto +90s");
    assert_eq!(
        info_text(&app),
        "jumped to 08:27:00",
        "the first line at or after 08:26:30"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sync_shows_the_same_moment_in_every_source_with_their_clock_offsets() {
    let dir = std::env::temp_dir().join(format!("tilog-app-sync-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // api writes UTC, db the local time two hours ahead; db's offset brings it in line.
    let write = |name: &str, hour: u32| {
        let path = dir.join(name);
        let content: String = (0..60)
            .map(|m| format!("2026-10-03 {hour:02}:{m:02}:00 INFO minute {m}\n"))
            .collect();
        std::fs::write(&path, content).unwrap();
        path.to_str().unwrap().to_string()
    };
    let (api, db) = (write("api.log", 8), write("db.log", 10));
    let mut app = App::new();
    app.add_path(&api).unwrap();
    app.add_path(&db).unwrap();
    app.sources[1].set_clock_offset_ms(-2 * 3_600_000);
    app.tab = 1;
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    let mut draw = |app: &App| {
        terminal.draw(|frame| app.render(frame)).unwrap();
    };
    draw(&app);

    app.run_command_line("goto 08:30");
    draw(&app);
    app.run_command_line("sync");
    assert_eq!(
        info_text(&app),
        "1 source at 08:30:00 (:follow all goes back to live)"
    );
    let db_time = app.sources[1].main().shown_time().unwrap();
    assert_eq!(timestamp::utc_clock(db_time), "10:30:00");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clear_empties_the_view_and_close_filters_closes_the_filter_tiles() {
    let (dir, paths) = logs("clear", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.tab = 1;
    app.run_command_line("filter line");

    app.run_command_line("clear");
    assert_eq!(
        info_text(&app),
        "cleared log0.log (new lines show as they come)"
    );
    assert_eq!(app.sources[0].main().total_lines(), 0);
    assert_eq!(app.sources[0].tiles().len(), 2, "the filter tile stays");

    app.run_command_line("close filters");
    assert_eq!(info_text(&app), "closed 1 filter tile");
    assert_eq!(app.sources[0].tiles().len(), 1);
    app.run_command_line("close filters");
    assert_eq!(
        error_text(&app),
        "no filter tiles to close: open one with &"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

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
    terminal.draw(|frame| app.render(frame)).unwrap();
    let areas = app.areas(screen);
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };

    app.run_command_line("markers");
    assert!(app.markers_box.is_none());
    assert_eq!(
        error_text(&app),
        "no markers yet: set one with :marker deploy"
    );

    // The phases of a rollout, in order. The newest starts out highlighted.
    for phase in ["drain 08:10", "deploy 08:20", "verify 08:40"] {
        app.run_command_line(&format!("marker {phase}"));
    }
    app.run_command_line("markers");
    assert_eq!(app.markers_box.as_ref().unwrap().highlighted, 2);
    terminal.draw(|frame| app.render(frame)).unwrap();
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
    ] {
        assert!(text.contains(shown), "{shown} is in the box");
    }

    // Enter jumps there, as `:goto deploy` does, and closes the box.
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Enter);
    assert!(app.markers_box.is_none());
    assert_eq!(info_text(&app), "jumped to 08:20:00");
    app.run_command_line("goto #drain");
    assert_eq!(info_text(&app), "jumped to 08:10:00");
    let marked = |app: &App| app.sources[0].main().jump_mark();
    assert!(marked(&app).is_some(), "the jump marks the line");

    // `s` counts from it.
    app.run_command_line("markers");
    press(&mut app, KeyCode::Char('s'));
    let stats_box = app.stats_box.take().expect("the log volume box opens");
    assert_eq!(
        stats_box.window,
        StatsWindow::Markers(Between {
            from: "verify".into(),
            to: None
        })
    );
    assert_eq!(stats_box.rows[0].stats.lines, 20, "08:40 to 08:59");

    // A phase, from one marker to the next: counted, and written to a file.
    app.run_command_line("stats #drain..#deploy");
    let stats_box = app.stats_box.take().expect("the box opens");
    assert_eq!(stats_box.rows[0].stats.lines, 10, "08:10 to 08:19");
    let out = dir.join("drain.txt");
    app.run_command_line(&format!("write #drain..#deploy {}", out.display()));
    assert!(
        info_text(&app).starts_with("wrote 10 lines of #drain..#deploy to "),
        "{}",
        info_text(&app)
    );
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(written.starts_with("2026-10-03 08:10:00") && written.lines().count() == 10);
    app.run_command_line(&format!("write #drain..#nope {}", out.display()));
    assert_eq!(
        error_text(&app),
        "no marker #nope: there is #drain, #deploy, #verify"
    );

    // `d` asks, another key forgets it, `d d` removes one.
    app.run_command_line("markers");
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(info_text(&app), "press d again to remove #drain");
    press(&mut app, KeyCode::Char('j'));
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
    assert!(app.markers.is_empty() && app.markers_box.is_none());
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
    while app.tile_ref(0).is_none_or(|tile| tile.total_lines() < 30) {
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
    terminal.draw(|frame| app.render(frame)).unwrap();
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
