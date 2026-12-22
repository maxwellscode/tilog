//! Filters, search, error keys and jumps in time, across tiles and sources.

use super::*;
use crate::app::overlay::BoxKind;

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
fn the_errors_box_counts_kinds_and_enter_filters_for_one() {
    let dir = std::env::temp_dir().join(format!("tilog-app-errors-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.log");
    let mut content = String::new();
    for i in 0..5 {
        content +=
            &format!("2026-10-03 08:0{i}:00 ERROR PaymentService: Payment failed for order {i}\n");
    }
    content += "2026-10-03 08:06:00 ERROR db: pool exhausted after 30s\n";
    content += "2026-10-03 08:07:00 INFO all good\n";
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.tile_ref(0).is_none_or(|tile| tile.total_lines() < 7) {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };

    press(&mut app, KeyCode::Char('E'));
    let open = app.overlays.errors_box().expect("E opens the box");
    let kinds: Vec<(&str, u64)> = open
        .summary
        .kinds
        .iter()
        .map(|kind| (kind.message.as_str(), kind.count))
        .collect();
    assert_eq!(
        kinds,
        [
            ("PaymentService: Payment failed for order #", 5),
            ("db: pool exhausted after #", 1)
        ]
    );

    // The second kind, then Enter: a filter tile for it, and the box is gone.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    assert!(!app.overlays.is_open(BoxKind::Errors));
    let filters: Vec<String> = app.sources[0]
        .tiles()
        .iter()
        .filter_map(|tile| tile.filter().map(|filter| filter.label().to_string()))
        .collect();
    assert_eq!(filters, ["db: pool exhausted after"]);

    // A window: only the last 3 minutes.
    app.run_command_line("errors 3m");
    let open = app.overlays.errors_box().unwrap();
    assert_eq!(open.summary.entries(), 2, "08:04 and 08:06, from 08:04 on");
    press(&mut app, KeyCode::Char('q'));
    assert!(!app.overlays.is_open(BoxKind::Errors));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn on_the_overview_a_kind_is_filtered_for_only_where_it_was_found() {
    let dir = std::env::temp_dir().join(format!("tilog-app-errors-all-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, lines: &[&str]| {
        let path = dir.join(name);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        path.to_string_lossy().into_owned()
    };
    let paths = [
        write(
            "api.log",
            &[
                "2026-10-03 08:00:00 ERROR db: pool exhausted",
                "2026-10-03 08:01:00 INFO ok",
            ],
        ),
        write(
            "web.log",
            &[
                "2026-10-03 08:00:00 ERROR render: template missing",
                "2026-10-03 08:01:00 INFO ok",
            ],
        ),
        write(
            "job.log",
            &[
                "2026-10-03 08:00:00 ERROR db: pool exhausted",
                "2026-10-03 08:01:00 INFO ok",
            ],
        ),
    ];
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.run_command_line("merge");
    app.tab = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.sources[..3]
        .iter()
        .any(|source| source.main().total_lines() < 2)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
    let filters = |app: &App| -> Vec<usize> {
        app.sources[..3]
            .iter()
            .map(|source| source.tiles().len() - 1)
            .collect()
    };

    press(&mut app, KeyCode::Char('E'));
    let open = app.overlays.errors_box().expect("E opens the box");
    let kinds: Vec<(&str, u64, usize)> = open
        .summary
        .kinds
        .iter()
        .map(|kind| (kind.message.as_str(), kind.count, kind.sources.len()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("db: pool exhausted", 2, 2),
            ("render: template missing", 1, 1)
        ],
        "the merged timeline is not counted again"
    );

    // Found in two sources: a filter tile on those two, the overview stays.
    press(&mut app, KeyCode::Enter);
    assert_eq!(filters(&app), [1, 0, 1]);
    assert_eq!(app.tab, 0);

    // Found in one: its tab opens with the filter tile.
    press(&mut app, KeyCode::Char('E'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(filters(&app), [1, 1, 1]);
    assert_eq!(app.tab, 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_errors_box_scrolls_by_page_wheel_and_click() {
    let dir = std::env::temp_dir().join(format!("tilog-app-errors-scroll-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.log");
    // 40 kinds, each a word apart; the first one the most frequent.
    let words = [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
        "juliet", "kilo", "lima", "mike", "november", "oscar", "papa", "quebec", "romeo", "sierra",
        "tango", "uniform", "victor", "whiskey", "xray", "yankee", "zulu", "amber", "basalt",
        "cobalt", "dune", "ember", "fjord", "garnet", "harbor", "indigo", "jasper", "krypton",
        "lagoon", "marble", "nickel",
    ];
    // One more, far too long for its column.
    let long = format!(
        "ERROR {} end of the long one",
        "very long message ".repeat(8)
    );
    let mut content = format!("2026-10-03 08:01:00 {long}\n");
    for (i, word) in words.iter().enumerate() {
        let times = if i == 0 { 3 } else { 1 };
        for _ in 0..times {
            content += &format!("2026-10-03 08:00:{:02} ERROR {word} broke\n", i % 60);
        }
    }
    std::fs::write(&path, content).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.tile_ref(0).is_none_or(|tile| tile.total_lines() < 43) {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let screen = Rect::new(0, 0, 120, 30);
    let areas = app.areas(screen);
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
    let mouse = |app: &mut App, kind: MouseEventKind, column: u16, row: u16| {
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        app.on_mouse(event, &areas);
    };
    let selected = |app: &App| app.overlays.errors_box().unwrap().selected;

    press(&mut app, KeyCode::Char('E'));
    let view = app.errors_view(screen).unwrap();
    assert_eq!(app.overlays.errors_box().unwrap().summary.kinds.len(), 41);
    assert!(view.list.visible < 41, "more kinds than fit");

    // l and h scroll the kinds sideways, as far as the long one goes, and back.
    assert!(view.max_shift > 0);
    press(&mut app, KeyCode::Char('l'));
    assert_eq!(app.errors_view(screen).unwrap().shift, 8);
    for _ in 0..50 {
        press(&mut app, KeyCode::Char('l'));
    }
    assert_eq!(app.errors_view(screen).unwrap().shift, view.max_shift);
    for _ in 0..50 {
        press(&mut app, KeyCode::Char('h'));
    }
    assert_eq!(app.errors_view(screen).unwrap().shift, 0);

    // Space: a page on; b: back. G and g: the ends.
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(selected(&app), view.list.visible);
    press(&mut app, KeyCode::Char('b'));
    assert_eq!(selected(&app), 0);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(selected(&app), 40);
    assert_eq!(
        app.errors_view(screen).unwrap().list.top,
        41 - view.list.visible
    );
    press(&mut app, KeyCode::Char('g'));
    assert_eq!(selected(&app), 0);

    // The wheel moves the highlight; the list doesn't jump while it stays in view.
    mouse(&mut app, MouseEventKind::ScrollDown, 60, 15);
    mouse(&mut app, MouseEventKind::ScrollDown, 60, 15);
    assert_eq!(selected(&app), 2);
    assert_eq!(app.errors_view(screen).unwrap().list.top, 0);

    // A click highlights a kind; a click on it again filters for it.
    let left = MouseEventKind::Down(MouseButton::Left);
    let fifth = view.list.area.y + 2 + 4; // under the border and the column names
    mouse(&mut app, left, view.list.area.x + 10, fifth);
    assert_eq!(selected(&app), 4);
    mouse(&mut app, left, view.list.area.x + 10, fifth);
    assert!(!app.overlays.is_open(BoxKind::Errors));
    assert_eq!(app.sources[0].tiles().len(), 2, "a filter tile for it");

    // A click outside the box closes it.
    press(&mut app, KeyCode::Char('E'));
    mouse(&mut app, left, 0, 1);
    assert!(!app.overlays.is_open(BoxKind::Errors));
    std::fs::remove_dir_all(&dir).unwrap();
}
