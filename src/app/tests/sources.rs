//! Opening, changing, closing and merging sources, and the sources box.

use super::*;
use crate::app::overlay::BoxKind;

#[test]
fn the_same_log_is_not_opened_twice() {
    let (dir, paths) = logs("same", 2);
    let mut app = App::new();
    assert_eq!(app.add_path(&paths[0]).unwrap(), Added::New);
    assert_eq!(app.add_path(&paths[1]).unwrap(), Added::New);

    // The same file, written another way: with a detour through `.`, and with `..`.
    let detour = paths[0].replace("/log0.log", "/./log0.log");
    let up_and_back = paths[0].replace(
        "/log0.log",
        &format!(
            "/../{}/log0.log",
            dir.file_name().unwrap().to_string_lossy()
        ),
    );
    for again in [&paths[0], &detour, &up_and_back] {
        assert_eq!(app.add_path(again).unwrap(), Added::Existing(0), "{again}");
    }
    assert_eq!(app.sources.len(), 2);
    assert_eq!(app.selected, 0, "the one that is open gets selected");

    // A symlink to it is the same file too.
    let link = dir.join("link.log");
    std::os::unix::fs::symlink(&paths[1], &link).unwrap();
    assert_eq!(
        app.add_path(link.to_str().unwrap()).unwrap(),
        Added::Existing(1)
    );

    // Through the command, with a message that says what happened.
    app.run_command_line(&format!("add {}", paths[1]));
    let message = app
        .notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default();
    assert!(
        message.contains("selected tab 2 (already open"),
        "{message}"
    );
    assert_eq!(app.sources.len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_same_command_is_not_started_twice() {
    let mut app = App::new();
    assert_eq!(app.add_path("cmd:sleep 30").unwrap(), Added::New);
    assert_eq!(
        app.add_path("cmd: sleep 30 ").unwrap(),
        Added::Existing(0),
        "spacing doesn't matter"
    );
    assert_eq!(
        app.add_path("cmd:sleep 31").unwrap(),
        Added::New,
        "a different command is another source"
    );
    assert_eq!(app.sources.len(), 2);

    // ssh by host and path; the same path on another host is another log.
    assert_eq!(app.add_path("ssh:h1:/var/log/a.log").unwrap(), Added::New);
    assert_eq!(
        app.add_path("ssh:h1:/var/log/a.log").unwrap(),
        Added::Existing(2)
    );
    assert_eq!(app.add_path("ssh:h2:/var/log/a.log").unwrap(), Added::New);
}

#[test]
fn a_named_source_is_the_same_as_its_spec() {
    let mut app = App::new();
    app.named_sources.push(NamedSource {
        name: "api".into(),
        spec: "docker:api-container".into(),
        rotated: 0,
    });
    assert_eq!(app.add_path("docker:api-container").unwrap(), Added::New);
    assert_eq!(app.add_path("api").unwrap(), Added::Existing(0));
    assert_eq!(app.sources.len(), 1);
}

#[test]
fn asking_for_an_open_log_is_fine_when_full_but_a_new_one_is_not() {
    let (dir, paths) = logs("full-same", MAX_SOURCES + 1);
    let mut app = App::new();
    for path in &paths[..MAX_SOURCES] {
        app.add_path(path).unwrap();
    }
    assert_eq!(app.add_path(&paths[3]).unwrap(), Added::Existing(3));
    assert!(app.add_path(&paths[MAX_SOURCES]).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn sources_stop_at_the_limit() {
    let (dir, paths) = logs("limit", MAX_SOURCES + 1);
    let mut app = App::new();
    for path in &paths[..MAX_SOURCES] {
        app.add_path(path).unwrap();
    }
    assert!(app.is_full());

    let err = app.add_path(&paths[MAX_SOURCES]).unwrap_err().to_string();
    assert!(err.contains("at most 9 sources"), "{err}");
    // The same through the command, which reports it instead of failing.
    app.run_command_line(&format!("add {}", paths[MAX_SOURCES]));
    assert!(error_text(&app).contains("at most 9 sources"));
    assert_eq!(app.sources.len(), MAX_SOURCES);

    // Closing one makes room again.
    app.run_command_line("close");
    assert!(!app.is_full());
    app.add_path(&paths[MAX_SOURCES]).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_timeline_is_extra_and_does_not_take_a_source_slot() {
    let (dir, paths) = logs("merge", MAX_SOURCES + 1);
    let mut app = App::new();
    for path in &paths[..MAX_SOURCES] {
        app.add_path(path).unwrap();
    }
    assert!(app.is_full());

    // With all nine slots used, merging still works: the timeline is a tenth tab.
    app.run_command_line("merge");
    assert_eq!(error_text(&app), "");
    assert_eq!(app.sources.len(), MAX_SOURCES + 1);
    assert!(app.sources.last().unwrap().is_merged());
    assert_eq!(app.tab, MAX_SOURCES + 1, "it is opened");

    // It does not make room for a tenth *source*, and merging again replaces it.
    assert!(app.is_full());
    assert!(app.add_path(&paths[MAX_SOURCES]).is_err());
    app.run_command_line("merge");
    assert_eq!(app.sources.iter().filter(|s| s.is_merged()).count(), 1);
    assert_eq!(app.sources.len(), MAX_SOURCES + 1);

    // Closing a real source makes room for a new one, timeline or not.
    app.tab = 0;
    app.selected = 0;
    app.run_command_line("close");
    assert!(!app.is_full());
    app.add_path(&paths[MAX_SOURCES]).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_m_key_jumps_to_the_timeline() {
    let (dir, paths) = logs("mkey", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }

    // No timeline yet: the key says so instead of doing nothing.
    press(&mut app, 'm');
    assert_eq!(app.tab, 0);
    assert!(
        error_text(&app).contains("no merged timeline"),
        "{}",
        error_text(&app)
    );

    app.run_command_line("merge"); // opens the timeline, the 4th tab
    app.tab = 1; // somewhere else
    press(&mut app, 'm');
    assert_eq!(app.tab, 4);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn edit_points_a_source_elsewhere_and_keeps_its_filters() {
    let (dir, paths) = logs("edit", 3);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.add_path(&paths[1]).unwrap();
    app.tab = 1;
    app.run_command_line("filter line");
    app.run_command_line("offset +2h");
    let before = app.sources[0].to_state();

    app.run_command_line(&format!("edit {}", paths[2]));
    assert!(info_text(&app).contains("now reads"), "{}", info_text(&app));
    let after = app.sources[0].to_state();
    assert!(after.path.ends_with("log2.log"), "{}", after.path);
    assert_eq!(
        (after.filters, after.offset_ms),
        (before.filters, before.offset_ms)
    );
    assert_eq!((app.tab, app.sources.len()), (1, 2), "same place, same tab");

    // A path that can't be opened leaves the source as it was.
    app.run_command_line("edit /nonexistent/tilog/nothing.log");
    assert!(!error_text(&app).is_empty());
    assert!(app.sources[0].path().ends_with("log2.log"));

    // Another source's log is refused: it is open already.
    app.run_command_line(&format!("edit {}", paths[1]));
    assert_eq!(error_text(&app), "already open as tab 2");

    // Standard input has no path to change.
    app.sources.push(Source::fake_stdin());
    app.tab = 3;
    app.run_command_line(&format!("edit {}", paths[2]));
    assert!(
        error_text(&app).contains("standard input"),
        "{}",
        error_text(&app)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn edit_picked_from_the_menu_starts_from_the_current_path() {
    let (dir, paths) = logs("edit-menu", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.sources.push(Source::fake_stdin());
    let pick_edit = |app: &mut App| {
        key(app, KeyCode::Char(':'));
        for c in "ed".chars() {
            key(app, KeyCode::Char(c));
        }
        key(app, KeyCode::Tab);
        app.prompt.input.text()
    };

    // The selected source's path, ready to be changed.
    let text = pick_edit(&mut app);
    assert!(
        text.starts_with("edit /") && text.ends_with("log0.log"),
        "{text}"
    );
    key(&mut app, KeyCode::Esc);

    // Standard input has no path: just the command.
    app.selected = 1;
    assert_eq!(pick_edit(&mut app), "edit ");
    key(&mut app, KeyCode::Esc);

    // Typed by hand, nothing is put in.
    key(&mut app, KeyCode::Char(':'));
    for c in "edit ".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.prompt.input.text(), "edit ");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn edit_keeps_the_source_in_the_merged_timeline() {
    let (dir, paths) = logs("edit-merge", 3);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.add_path(&paths[1]).unwrap();
    app.run_command_line("merge");
    let timeline = app.sources.len() - 1;
    app.tab = timeline + 1;
    app.run_command_line("filter line");
    assert!(app.sources[timeline].is_merged());

    app.tab = 1;
    app.run_command_line(&format!("edit {}", paths[2]));
    let edited = app.sources[0].id();
    let rebuilt = &app.sources[timeline];
    assert!(rebuilt.is_merged(), "still in its place");
    assert!(
        rebuilt.members().contains(&edited),
        "with the edited source"
    );
    assert_eq!(rebuilt.tiles().len(), 2, "and its filter");
    assert!(
        !info_text(&app).contains("kept the old one"),
        "{}",
        info_text(&app)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn add_with_wildcards_opens_every_matching_file() {
    let (dir, _) = logs("add-glob", 3);
    std::fs::write(dir.join("notes.txt"), "x\n").unwrap();
    let mut app = App::new();
    let pattern = format!("{}/*.log", dir.display());

    app.run_command_line(&format!("add {pattern}"));
    assert_eq!(
        info_text(&app),
        "added 3 sources (Enter opens one)",
        "{}",
        error_text(&app)
    );
    assert_eq!(app.sources.len(), 3);
    app.run_command_line(&format!("add {pattern}"));
    assert_eq!(
        info_text(&app),
        "3 matching files are open already (not added again)"
    );
    app.run_command_line(&format!("add {}/*.gz", dir.display()));
    assert!(
        error_text(&app).starts_with("no files match"),
        "{}",
        error_text(&app)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn close_takes_a_source_and_tab_offers_the_selected_one() {
    let (dir, paths) = logs("close-arg", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.selected = 1;

    // Tab after `close ` puts in the source that `:close` alone would close.
    key(&mut app, KeyCode::Char(':'));
    type_text(&mut app, "close ");
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.prompt.input.text(), "close log1.log");
    key(&mut app, KeyCode::Esc);

    // A tab number or a name closes that one, whatever is selected.
    app.run_command_line("close 3");
    assert_eq!(info_text(&app), "closed log2.log");
    app.run_command_line("close log0.log");
    assert_eq!(info_text(&app), "closed log0.log");
    assert_eq!(app.sources.len(), 1);
    app.run_command_line("close nope");
    assert_eq!(
        error_text(&app),
        "no source \"nope\": use the number in front of a tab, or its name"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_sources_box_closes_with_d_twice_and_moves_with_j_and_k() {
    let (dir, paths) = logs("box", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.tab = 2; // the second source is showing
    let names =
        |app: &App| -> Vec<String> { app.sources.iter().map(|s| s.name().to_string()).collect() };

    press(&mut app, 'S');
    assert_eq!(
        app.overlays.sources_box().unwrap().highlighted,
        1,
        "starts on the open tab"
    );

    // J moves it down: its tab number changes, and the tab that shows it follows.
    press(&mut app, 'J');
    assert_eq!(names(&app), ["log0.log", "log2.log", "log1.log"]);
    assert_eq!(app.tab, 3);
    assert_eq!(app.overlays.sources_box().unwrap().highlighted, 2);
    press(&mut app, 'K');
    assert_eq!(names(&app), ["log0.log", "log1.log", "log2.log"]);

    // One d only asks; another key in between forgets it.
    press(&mut app, 'd');
    assert!(info_text(&app).contains("press d again"));
    press(&mut app, 'j');
    press(&mut app, 'k');
    press(&mut app, 'd');
    press(&mut app, 'd');
    assert_eq!(names(&app), ["log0.log", "log2.log"]);
    assert_eq!(app.tab, 0, "the closed source's own tab is gone");

    // e opens the prompt with the path to change, the box stays underneath; Esc comes back.
    press(&mut app, 'e');
    assert!(app.prompt.input.text().starts_with("edit /"));
    key(&mut app, KeyCode::Esc);
    assert!(app.prompt.open.is_none() && app.overlays.is_open(BoxKind::Sources));

    // Enter opens the highlighted source's tab and closes the box.
    key(&mut app, KeyCode::Enter);
    assert!(!app.overlays.is_open(BoxKind::Sources));
    assert_eq!(app.tab, 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn offset_rebuilds_the_merged_timeline_at_once_and_keeps_its_filters() {
    let (dir, paths) = logs("offset-now", 2);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.add_path(&paths[1]).unwrap();
    app.run_command_line("merge");
    app.run_command_line("filter line");
    assert_eq!(app.sources[2].tiles().len(), 2);

    app.tab = 0;
    app.selected = 1;
    app.run_command_line("offset +1h");
    assert_eq!(
        info_text(&app),
        "clock offset of log1.log: +1h (the merged timeline is in step)"
    );
    assert!(app.sources[2].is_merged());
    assert_eq!(app.sources[2].tiles().len(), 2, "its filter tile stays");

    // Without a timeline it is kept for :merge and :sync.
    app.selected = 0;
    app.run_command_line("close 3");
    app.run_command_line("offset -90s");
    assert_eq!(
        info_text(&app),
        "clock offset of log0.log: -90s (for markers, :sync, :merge)"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rotated_reads_the_older_files_first_and_a_session_keeps_it() {
    let dir = std::env::temp_dir().join(format!("tilog-app-rotated-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("app.log.1"),
        "2026-12-20 23:59:00 ERROR yesterday\n",
    )
    .unwrap();
    let path = dir.join("app.log");
    std::fs::write(&path, "2026-12-21 06:25:00 INFO today\n").unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let wait_for = |app: &mut App, lines: u64| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.sources[0].total_lines() < lines {
            assert!(
                std::time::Instant::now() < deadline,
                "the lines never arrived"
            );
            app.pump_sources();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    wait_for(&mut app, 1);

    app.run_command_line("rotated 1");
    assert_eq!(
        info_text(&app),
        "app.log reads 1 rotated file first (:rotated 0 goes back)"
    );
    wait_for(&mut app, 2);
    let lines = app.sources[0].log().snapshot();
    assert_eq!(
        lines,
        [
            "2026-12-20 23:59:00 ERROR yesterday",
            "2026-12-21 06:25:00 INFO today"
        ]
    );
    let state = app.snapshot();
    assert_eq!(
        (
            state.sources[0].rotated,
            state.sources[0].path.ends_with("app.log")
        ),
        (1, true),
        "the log and the number of rotated files, apart"
    );

    app.run_command_line("rotated 1");
    assert_eq!(info_text(&app), "app.log reads 1 rotated file already");
    app.run_command_line("rotated 0");
    assert_eq!(
        info_text(&app),
        "app.log reads its log alone (:rotated 7 reads older files too)"
    );
    assert_eq!(app.sources[0].rotated(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn report_writes_the_whole_log_with_its_rotated_files_to_a_file() {
    let dir = std::env::temp_dir().join(format!("tilog-app-report-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("app.log.1"),
        "2026-12-20 23:59:00 ERROR Payment failed for order 1\n",
    )
    .unwrap();
    let path = dir.join("app.log");
    std::fs::write(
        &path,
        "2026-12-21 06:25:00 INFO today\n2026-12-21 06:26:00 ERROR Payment failed for order 2\n",
    )
    .unwrap();
    let mut app = App::new();
    app.add_path_with(path.to_str().unwrap(), Some(1)).unwrap();
    app.tab = 1;
    let file = dir.join("week.txt");
    let file = file.to_str().unwrap();

    app.run_command_line(&format!("report {file}"));
    assert_eq!(
        info_text(&app),
        "reading app.log for the report (it says when it's written)"
    );
    app.run_command_line(&format!("report {file}"));
    assert_eq!(
        error_text(&app),
        "a report is being made: wait for it to be written"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !app.check_report() {
        assert!(std::time::Instant::now() < deadline, "no report came");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        info_text(&app),
        format!("wrote {file} (2 errors in 1 kind)")
    );
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("3 lines"), "{text}");
    assert!(text.contains("Payment failed for order #"), "{text}");

    app.run_command_line(&format!("report {file}"));
    assert_eq!(
        error_text(&app),
        format!("{file} exists: give the report another name")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn back_on_the_overview_the_source_of_the_tab_is_selected() {
    let (dir, paths) = logs("back-selects", 2);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    assert_eq!(app.selected, 1, "the source added last");
    press(&mut app, '1');
    press(&mut app, 'q');
    assert_eq!((app.tab, app.selected), (0, 0), "the source just seen");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_merged_timeline_is_named_so_and_the_sources_box_says_its_tabs() {
    let (dir, paths) = logs("merge-name", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.run_command_line("merge 1 3");
    for width in [250, 80] {
        let (line, _) = app.tab_bar(width);
        let bar: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(bar.contains("4: <merged> "), "{bar}");
    }
    let tabs = |app: &App| app.member_list(app.sources.last().unwrap());
    assert_eq!(tabs(&app), "1, 3");
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    let mut text = |app: &mut App| -> String {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = terminal.backend().buffer().content();
        cells.iter().map(|cell| cell.symbol()).collect()
    };
    let shown = text(&mut app);
    assert!(shown.contains("┌ <merged 1: 3:> ─"), "its tile: {shown}");
    app.tab = 0;
    let shown = text(&mut app);
    assert!(shown.contains("┌ 4: <merged 1: 3:> ─"), "{shown}");
    app.run_command_line("sources");
    let text = text(&mut app);
    assert!(text.contains("4 <merged 1: 3:>  "), "{text}");
    key(&mut app, KeyCode::Esc);

    // Moved with J/K, a source takes its tab number along; the timeline keeps it.
    app.move_source(0, true);
    assert_eq!(tabs(&app), "2, 3");
    app.move_source(1, false);
    assert_eq!(tabs(&app), "1, 3");

    // Closing the first source moves the numbers along.
    app.tab = 0;
    app.selected = 0;
    app.run_command_line("close");
    assert_eq!(tabs(&app), "2");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The offsets are counted in the merged timeline's title until a click lists them, on its tab
/// and on the overview.
#[test]
fn a_click_on_the_offsets_of_the_merged_timeline_lists_them() {
    let (dir, paths) = logs("merge-offsets", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    for (tab, offset) in [(2, "-1h"), (3, "-2h")] {
        app.tab = tab;
        app.run_command_line(&format!("offset {offset}"));
    }
    app.run_command_line("merge");
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
    let mut rows = |app: &mut App| -> Vec<String> {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = terminal.backend().buffer().content();
        cells
            .chunks(140)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    };
    let areas_of = |app: &App| app.areas(Rect::new(0, 0, 140, 30));
    let click = |app: &mut App, rows: &[String], text: &str| {
        let (y, row) = rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.contains(text))
            .unwrap_or_else(|| panic!("{text} is not in {rows:#?}"));
        let x = row[..row.find(text).unwrap()].chars().count();
        let areas = areas_of(app);
        for kind in [MouseEventKind::Down, MouseEventKind::Up] {
            app.on_mouse(
                MouseEvent {
                    kind: kind(MouseButton::Left),
                    column: x as u16,
                    row: y as u16,
                    modifiers: KeyModifiers::NONE,
                },
                &areas,
            );
        }
    };
    let (counted, listed) = (
        " ◂ 2 offsets ─ follow ┐",
        " ▾ 2: offset -1h, 3: offset -2h ─ follow ┐",
    );
    for tab in [4, 0] {
        app.tab = tab;
        let shown = rows(&mut app);
        assert!(shown.iter().any(|row| row.contains(counted)), "{shown:#?}");
        click(&mut app, &shown, counted);
        let shown = rows(&mut app);
        assert!(shown.iter().any(|row| row.contains(listed)), "{shown:#?}");
        click(&mut app, &shown, listed);
        let shown = rows(&mut app);
        assert!(shown.iter().any(|row| row.contains(counted)), "{shown:#?}");
    }
    // A source's own is always said, and a click there changes nothing.
    app.tab = 2;
    let shown = rows(&mut app);
    click(&mut app, &shown, " offset -1h ─ follow ┐");
    assert!(!app.offsets_listed);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn edit_on_the_merged_timeline_changes_the_tabs_it_is_made_of() {
    let (dir, paths) = logs("edit-timeline", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.run_command_line("merge 1 2");
    let timeline = app.sources.len() - 1;
    app.run_command_line("filter line");

    // Picked from the menu, :edit starts from its tabs.
    key(&mut app, KeyCode::Char(':'));
    for c in "ed".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.prompt.input.text(), "edit 1 2");
    key(&mut app, KeyCode::Esc);

    // Run, it is built again in its place, with its filter.
    app.run_command_line("edit 1 2 3");
    assert_eq!(
        info_text(&app),
        "the timeline is now made of tabs 1, 2, 3 (its filters stay)"
    );
    assert_eq!(app.sources.len(), timeline + 1);
    assert_eq!(app.member_tabs(&app.sources[timeline]), [1, 2, 3]);
    assert_eq!(app.sources[timeline].tiles().len(), 2, "the filter stays");

    // A timeline of one source is no timeline.
    app.run_command_line("edit 1");
    assert!(error_text(&app).starts_with("merging needs at least two sources"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_filters_box_opens_adds_changes_moves_and_closes_filter_tiles() {
    let (dir, paths) = logs("filters-box", 2);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.tab = 1;
    app.run_command_line("filter line");
    app.run_command_line("filter -v from");
    let labels = |app: &App| -> Vec<String> {
        app.sources[0]
            .tiles()
            .filter_map(|tile| tile.filter().map(|filter| filter.label()))
            .collect()
    };
    let highlighted = |app: &App| app.overlays.filters_box().unwrap().highlighted;
    let before = labels(&app);
    assert_eq!(before.len(), 2);

    // The focused filter tile (the second) starts out highlighted.
    app.run_command_line("filters");
    assert_eq!(highlighted(&app), 1);

    // a: a new filter over the whole log, the box still open.
    key(&mut app, KeyCode::Char('a'));
    type_text(&mut app, "INFO");
    key(&mut app, KeyCode::Enter);
    assert_eq!(labels(&app).len(), 3);
    assert!(app.overlays.is_open(BoxKind::Filters));
    assert_eq!(highlighted(&app), 2, "the new one is highlighted");

    // e: the prompt starts from what it looks for; Enter changes it in its place. It was forked
    // from the first, so it keeps that condition and changes only its own.
    key(&mut app, KeyCode::Char('k'));
    key(&mut app, KeyCode::Char('e'));
    assert_eq!(app.prompt.input.text(), "-v from");
    key(&mut app, KeyCode::Esc);
    assert_eq!(labels(&app).len(), 3, "Esc changes nothing");
    key(&mut app, KeyCode::Char('e'));
    app.prompt.input.set("08:00");
    key(&mut app, KeyCode::Enter);
    assert_eq!(labels(&app)[1], "line + 08:00");
    assert_eq!(labels(&app)[0], before[0], "the others stay");

    // J moves it down, with the highlight; d d closes it.
    key(&mut app, KeyCode::Char('J'));
    assert_eq!(labels(&app)[2], "line + 08:00");
    assert_eq!(highlighted(&app), 2);
    key(&mut app, KeyCode::Char('d'));
    assert_eq!(info_text(&app), "press d again to close line + 08:00");
    key(&mut app, KeyCode::Char('d'));
    assert_eq!(labels(&app).len(), 2);
    assert_eq!(highlighted(&app), 1, "on the last one left");

    // Enter: the tab of the source with that tile selected.
    app.tab = 0;
    key(&mut app, KeyCode::Char('g'));
    key(&mut app, KeyCode::Enter);
    assert!(!app.overlays.is_open(BoxKind::Filters));
    assert_eq!((app.tab, app.sources[0].focus()), (1, 1));

    // From the sources box, f lists the highlighted source's filters: none for the second.
    app.run_command_line("sources");
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Char('f'));
    assert_eq!(app.overlays.filters_box().unwrap().source, 1);
    assert_eq!(app.filters_in_box(), 0);
    key(&mut app, KeyCode::Char('q'));
    assert!(!app.overlays.is_open(BoxKind::Filters) && app.overlays.is_open(BoxKind::Sources));

    // The key that opened a box closes it too; the box under it is on top again.
    key(&mut app, KeyCode::Char('f'));
    key(&mut app, KeyCode::Char('f'));
    assert_eq!(app.overlays.top(), Some(BoxKind::Sources));
    // The shared keys of a list: G the last row, Space a page (here the last), g the first.
    key(&mut app, KeyCode::Char('g'));
    key(&mut app, KeyCode::Char(' '));
    assert_eq!(app.overlays.sources_box().unwrap().highlighted, 1);
    key(&mut app, KeyCode::Char('S'));
    assert_eq!(app.overlays.top(), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_name_too_long_for_its_tile_keeps_the_number_in_front() {
    let (dir, paths) = logs("a-long-name-for-a-narrow-tile", 2);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.run_command_line("offset -1h");
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(62, 20)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cells = terminal.backend().buffer().content();
    let text: String = cells.iter().map(|cell| cell.symbol()).collect();
    assert!(text.contains(" 2: "), "{text}");
    assert!(text.contains(" offset -1h ─ follow "), "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_command_typed_in_the_sources_box_is_about_the_highlighted_source() {
    let (dir, paths) = logs("box-commands", 2);
    // Tab 1 is open with its filter focused, and the box over it highlights the other source,
    // which has a filter focused too.
    let in_box = |command: &str| {
        let mut app = App::new();
        for path in &paths {
            app.add_path(path).unwrap();
        }
        app.tab = 2;
        app.run_command_line("filter other");
        app.tab = 1;
        app.run_command_line("filter one");
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while app.sources.iter().any(|source| source.total_lines() == 0) {
            assert!(Instant::now() < deadline, "the lines never arrived");
            app.pump_sources();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        press(&mut app, 'S');
        press(&mut app, 'j');
        press(&mut app, 'a');
        // (With the space, the menu of commands is not in between.)
        app.prompt.input.set(&format!("{command} "));
        key(&mut app, KeyCode::Enter);
        app
    };
    let filters = |app: &App, source: usize| -> Vec<String> {
        let tiles = app.sources[source].tiles().skip(1);
        tiles.map(|tile| tile.filter().unwrap().label()).collect()
    };

    let app = in_box("filter line");
    assert_eq!((app.tab, app.overlays.top()), (2, None), "it is opened");
    assert_eq!(filters(&app, 0), ["one"]);
    assert_eq!(filters(&app, 1), ["other", "line"], "of the log");

    let app = in_box("goto 1");
    assert_eq!((app.tab, info_text(&app).as_str()), (2, "jumped to line 1"));
    assert!(app.sources[1].main().jump_mark().is_some());

    let app = in_box("stats");
    let counted = app.overlays.stats_box().unwrap().scope.clone();
    assert_eq!(counted.as_deref(), Some(app.sources[1].name()));

    let saved = dir.join("saved.txt");
    let app = in_box(&format!("write {}", saved.display()));
    assert_eq!(error_text(&app), "");
    let text = std::fs::read_to_string(&saved).unwrap();
    assert_eq!(text, "2026-10-03 08:00:01 line from 1\n");

    // What is done to a source leaves the box open, and the tab behind it.
    let app = in_box("close");
    assert_eq!((app.sources.len(), app.tab), (1, 1));
    assert_eq!(filters(&app, 0), ["one"], "the tile behind the box stays");
    assert_eq!(app.overlays.top(), Some(BoxKind::Sources));
    let app = in_box("offset -1h");
    assert_eq!(app.sources[1].clock_offset_ms(), -3_600_000);
    assert_eq!((app.tab, app.overlays.top()), (1, Some(BoxKind::Sources)));

    // The name suggested for a file is the source's, without the filter behind the box.
    let mut app = in_box("offset 0");
    assert!(
        app.suggested_file().starts_with("log1-2"),
        "{}",
        app.suggested_file()
    );
    app.overlays.clear();
    assert!(
        app.suggested_file().starts_with("log0-one-"),
        "{}",
        app.suggested_file()
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
