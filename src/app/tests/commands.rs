//! The `:` prompt and its commands: `:write`, `:reload`, `:stats`, the menu and messages.

use super::*;
use crate::app::overlay::BoxKind;
use crate::command::{Between, Moment, StatsWindow};

#[test]
fn write_command_reports_success_and_refuses_to_overwrite() {
    let (dir, paths) = logs("writecmd", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.tile_ref(0).is_none_or(|tile| tile.total_lines() < 1) {
        assert!(
            std::time::Instant::now() < deadline,
            "the line never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let out = dir.join("out.txt").to_string_lossy().into_owned();

    app.run_command_line(&format!("write {out}"));
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "2026-10-03 08:00:00 line from 0\n"
    );
    assert!(
        info_text(&app).contains("wrote 1 line to"),
        "{}",
        info_text(&app)
    );

    app.run_command_line(&format!("write {out}"));
    assert!(error_text(&app).contains("exists"), "{}", error_text(&app));
    app.run_command_line(&format!("write -f {out}"));
    assert!(info_text(&app).contains("wrote 1 line to"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn write_suggests_a_name_from_the_source_the_filter_and_the_time() {
    let (dir, paths) = logs("write-name", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.tab = 1;
    app.run_command_line("filter line from");
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let key = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
    key(&mut app, KeyCode::Char(':'));
    for c in "write ".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Tab);
    let text = app.prompt.input.text();
    let name = text.strip_prefix("write ").unwrap();
    assert!(
        name.starts_with("log0-line-from-20") && name.ends_with(".txt"),
        "{name}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reload_says_which_config_file_it_read_or_how_to_make_one() {
    let dir = std::env::temp_dir().join(format!("tilog-app-reload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    assert_eq!(
        crate::app::commands::reloaded(&path),
        format!(
            "no config file (tilog --print-config > {} makes one)",
            path.display()
        )
    );
    std::fs::write(&path, "").unwrap();
    assert_eq!(
        crate::app::commands::reloaded(&path),
        format!("config reloaded from {}", path.display())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn picking_a_command_with_optional_arguments_from_the_menu_waits_for_them() {
    let mut app = App::new();
    app.add_path(&logs("menuwait", 1).1[0]).unwrap();
    app.tab = 1;
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let key = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
    let type_text = |app: &mut App, text: &str| {
        for ch in text.chars() {
            key(app, KeyCode::Char(ch));
        }
    };

    // `follow [all]`: Enter on the menu entry puts the command in the prompt and waits, so
    // `all` can still be typed.
    key(&mut app, KeyCode::Char(':'));
    type_text(&mut app, "follow");
    key(&mut app, KeyCode::Enter);
    assert!(app.prompt.open.is_some(), "the prompt is still open");
    assert_eq!(app.prompt.input.text(), "follow ");
    assert!(app.notice.is_none(), "nothing ran yet");
    type_text(&mut app, "all");
    key(&mut app, KeyCode::Enter);
    assert!(app.prompt.open.is_none());
    assert!(
        info_text(&app).contains("following everywhere"),
        "{}",
        info_text(&app)
    );

    // A command without arguments still runs at once.
    key(&mut app, KeyCode::Char(':'));
    type_text(&mut app, "copy");
    key(&mut app, KeyCode::Enter);
    assert!(app.prompt.open.is_none());
    assert!(
        error_text(&app).starts_with("nothing to copy"),
        "{}",
        error_text(&app)
    );
}

#[test]
fn earlier_searches_and_commands_come_back_with_up_and_down() {
    let mut app = App::new();
    app.add_path(&logs("recall", 1).1[0]).unwrap();
    app.tab = 1;
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let key = |app: &mut App, code: KeyCode, modifiers: KeyModifiers| {
        app.on_key(KeyEvent::new(code, modifiers), &areas);
    };
    let type_line = |app: &mut App, text: &str| {
        for ch in text.chars() {
            key(app, KeyCode::Char(ch), KeyModifiers::NONE);
        }
        key(app, KeyCode::Enter, KeyModifiers::NONE);
    };

    type_line(&mut app, "/ERROR");
    type_line(&mut app, "/timeout");
    key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE); // typed, then left for the history
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.prompt.input.text(), "timeout");
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(app.prompt.input.text(), "ERROR");
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        app.prompt.input.text(),
        "x",
        "what was typed comes back after the newest"
    );
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    // At `:` the arrows belong to the menu; Ctrl+P still reaches the history.
    type_line(&mut app, ":top");
    key(&mut app, KeyCode::Char(':'), KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert_eq!(app.prompt.input.text(), "top");
    // Searches and commands are kept apart.
    key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert_eq!(app.prompt.input.text(), "top", "there is no older command");
}

#[test]
fn messages_fade_after_a_while_and_errors_last_longer() {
    let mut app = App::new();
    let start = std::time::Instant::now();
    let after = |seconds| start + std::time::Duration::from_secs(seconds);

    app.info("done");
    app.expire_notice(after(2));
    assert!(app.notice.is_some(), "still there after 2 s");
    app.expire_notice(after(4));
    assert!(app.notice.is_none(), "gone after 3 s");

    app.error("it failed");
    app.expire_notice(after(4));
    assert!(app.notice.is_some(), "an error is still there after 4 s");
    app.expire_notice(after(6));
    assert!(app.notice.is_none(), "but not after 5 s");
}

#[test]
fn ctrl_g_counts_every_tile_of_the_tab_in_a_box_and_q_closes_it() {
    let (dir, paths) = logs("stats", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.tile_ref(0).is_none_or(|tile| tile.total_lines() < 1) {
        assert!(
            std::time::Instant::now() < deadline,
            "the line never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.run_command_line("filter line from");
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, code: KeyCode, modifiers: KeyModifiers| {
        app.on_key(KeyEvent::new(code, modifiers), &areas);
    };

    press(&mut app, KeyCode::Char('g'), KeyModifiers::CONTROL);
    let stats_box = app.overlays.stats_box().expect("Ctrl+G opens the box");
    let labels: Vec<&str> = stats_box
        .rows
        .iter()
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(labels, ["log0.log", "&line from"]);
    let main = &stats_box.rows[0].stats;
    assert_eq!(
        (main.lines, main.bytes),
        (1, 32),
        "31 characters and the newline"
    );

    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(
        app.overlays.is_open(BoxKind::Stats),
        "other keys leave the box open"
    );
    press(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
    assert!(!app.overlays.is_open(BoxKind::Stats));

    app.run_command_line("stats 10m");
    assert_eq!(
        app.overlays.stats_box().unwrap().window,
        StatsWindow::Last(600_000)
    );
    press(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert_eq!(
        app.overlays.stats_box().unwrap().window,
        StatsWindow::Last(600_000),
        "r keeps the window"
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!app.overlays.is_open(BoxKind::Stats));

    // Since a marker: none yet, then one with a name, and one without.
    app.run_command_line("stats #rollout");
    assert!(!app.overlays.is_open(BoxKind::Stats));
    assert_eq!(
        error_text(&app),
        "no marker #rollout: set one with :marker rollout"
    );
    app.run_command_line("marker rollout 00:00");
    assert_eq!(
        info_text(&app),
        "#rollout set at 00:00:00 (:stats #rollout counts from it)"
    );
    app.run_command_line("marker");
    assert!(info_text(&app).starts_with("#marker set at "));
    app.run_command_line("stats #rollout");
    let stats_box = app.overlays.stats_box().expect("the box opens");
    assert_eq!(
        stats_box.window,
        StatsWindow::Between(Between {
            from: Moment::Marker("rollout".into()),
            to: None
        })
    );
    assert_eq!(stats_box.rows[0].stats.lines, 1);
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.run_command_line("stats #hotfix");
    assert_eq!(
        error_text(&app),
        "no marker #hotfix: there is #rollout, #marker"
    );

    // Setting a name again moves it, and makes it the newest.
    app.run_command_line("marker rollout 00:05");
    let names: Vec<&str> = app.markers.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["marker", "rollout"]);
    app.run_command_line("marker clear rollout");
    assert_eq!(info_text(&app), "#rollout cleared");
    app.run_command_line("marker clear rollout");
    assert_eq!(error_text(&app), "no marker #rollout: there is #marker");
    app.run_command_line("marker deploy");
    app.run_command_line("marker clear");
    assert_eq!(info_text(&app), "2 markers cleared");
    app.run_command_line("marker clear");
    assert_eq!(error_text(&app), "no marker to clear: set one with :marker");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tab_after_a_hash_completes_the_names_of_the_markers() {
    let mut app = App::new();
    for name in ["deploy", "drain", "verify"] {
        app.run_command_line(&format!("marker {name}"));
    }
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let complete = |app: &mut App, typed: &str| -> (String, Vec<String>) {
        app.on_key(
            KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
            &areas,
        );
        app.prompt.input.set(typed);
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &areas);
        let shown = (
            app.prompt.input.text().to_string(),
            app.prompt.candidates.items.clone(),
        );
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &areas);
        shown
    };

    let (text, choices) = complete(&mut app, "stats #d");
    assert_eq!(text, "stats #d");
    assert_eq!(choices, ["#deploy", "#drain"]);
    assert_eq!(complete(&mut app, "goto #v").0, "goto #verify");
    assert_eq!(
        complete(&mut app, "stats #deploy..#v").0,
        "stats #deploy..#verify",
        "the second of a phase"
    );
    assert_eq!(
        complete(&mut app, "write -f #dr").0,
        "write -f #drain",
        "after -f too"
    );
    assert_eq!(
        complete(&mut app, "stats #x").0,
        "stats #x",
        "no such marker"
    );

    // Each match says when its marker is, as the command menu describes each command.
    app.run_command_line("marker dns 08:16");
    app.on_key(
        KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
        &areas,
    );
    app.prompt.input.set("goto #d");
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &areas);
    let candidates = &app.prompt.candidates;
    assert_eq!(candidates.items, ["#deploy", "#dns", "#drain"]);
    assert!(
        candidates.notes[0].ends_with(" UTC"),
        "{:?}",
        candidates.notes
    );
    assert_eq!(candidates.notes[1], "08:16:00");
}

#[test]
fn f_makes_the_log_volume_box_follow_the_log() {
    use crate::app::stats::FOLLOW_EVERY;
    let (dir, paths) = logs("statsfollow", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
    let later = || std::time::Instant::now() + FOLLOW_EVERY;

    app.run_command_line("stats");
    assert!(!app.overlays.stats_box().unwrap().following, "off at first");
    assert!(
        !app.follow_stats(later()),
        "not following: never counted again"
    );

    press(&mut app, KeyCode::Char('f'));
    assert!(app.overlays.stats_box().unwrap().following);
    assert_eq!(info_text(&app), "log volume follows new lines (f toggles)");
    assert!(
        !app.follow_stats(later()),
        "no new lines and a window that doesn't move: nothing to count"
    );
    press(&mut app, KeyCode::Char('r'));
    assert!(
        app.overlays.stats_box().unwrap().following,
        "r keeps following"
    );

    // A window that moves with the clock is counted again, but not before its time.
    press(&mut app, KeyCode::Esc);
    app.run_command_line("stats 10m");
    press(&mut app, KeyCode::Char('f'));
    assert!(!app.follow_stats(std::time::Instant::now()), "too soon");
    assert!(app.follow_stats(later()));
    assert!(
        app.overlays.stats_box().unwrap().following,
        "still following"
    );

    press(&mut app, KeyCode::Char('f'));
    assert_eq!(info_text(&app), "log volume stays as counted (f toggles)");
    assert!(!app.follow_stats(later()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_following_box_since_a_marker_says_how_long_ago_it_was() {
    let (dir, paths) = logs("statssince", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    let mut title = |app: &App| -> (String, String) {
        terminal.draw(|frame| app.render(frame)).unwrap();
        let rows: Vec<String> = (0..30)
            .map(|y| {
                (0..120)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol().to_string())
                    .collect()
            })
            .collect();
        let find = |text: &str| {
            rows.iter()
                .find(|row| row.contains(text))
                .cloned()
                .unwrap_or_default()
        };
        (find("Log volume"), find("lines"))
    };

    app.run_command_line("marker deploy");
    app.run_command_line("stats #deploy");
    let (top, header) = title(&app);
    assert!(!top.contains('+'), "counted once: no time since, {top}");
    assert!(header.contains("span"), "{header}");

    app.on_key(
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
        &areas,
    );
    let (top, _) = title(&app);
    // `+0s`, or more on a slow machine: the marker was set a moment ago.
    let since = top.split(" +").nth(1).unwrap_or_default();
    assert!(
        top.contains("since #deploy") && since.starts_with(|c: char| c.is_ascii_digit()),
        "{top}"
    );
    assert!(top.contains("follow"), "{top}");

    // A closed range has a fixed length: nothing ticks.
    app.run_command_line("marker verify");
    app.run_command_line("stats #deploy..#verify");
    app.on_key(
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
        &areas,
    );
    let (top, _) = title(&app);
    assert!(!top.contains(" +"), "{top}");
    std::fs::remove_dir_all(&dir).unwrap();
}
