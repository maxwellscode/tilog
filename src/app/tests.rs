use super::*;
use crate::app::ask::Replace;
use crate::timestamp;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

/// `count` small log files in a fresh temp directory.
fn logs(tag: &str, count: usize) -> (std::path::PathBuf, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("tilog-app-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = (0..count)
        .map(|i| {
            let path = dir.join(format!("log{i}.log"));
            std::fs::write(&path, format!("2026-10-03 08:00:0{i} line from {i}\n")).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();
    (dir, paths)
}

fn error_text(app: &App) -> String {
    match &app.notice {
        Some(notice) if notice.is_error => notice.text.clone(),
        _ => String::new(),
    }
}

fn info_text(app: &App) -> String {
    match &app.notice {
        Some(notice) if !notice.is_error => notice.text.clone(),
        _ => String::new(),
    }
}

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
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, ch: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), &areas);
    };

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
fn a_session_leaves_out_standard_input_and_keeps_the_positions_right() {
    let (dir, paths) = logs("stdinsession", 2);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.sources.push(Source::fake_stdin()); // second in the list
    app.add_path(&paths[1]).unwrap(); // third
    app.run_command_line("merge 1 3");
    assert_eq!(app.sources.len(), 4);

    app.tab = 3; // the log that comes after the pipe
    app.selected = 2;
    let session = app.snapshot();
    let saved: Vec<&str> = session.sources.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(saved.len(), 3, "{saved:?}");
    assert!(!saved.contains(&"-"), "the pipe is not saved");
    assert_eq!(
        saved[2], "merge:0,1",
        "the members are the two logs, counted without the pipe"
    );
    assert_eq!(
        session.tab, 2,
        "tab 3 was the second log, which is now the second tab"
    );
    assert_eq!(session.selected, 1);

    // On the pipe itself there is nothing to come back to: the overview.
    app.tab = 2;
    assert_eq!(app.snapshot().tab, 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A source that is a command whose output is `lines`, with its main tile filled.
fn stream_source(app: &mut App, lines: &[String]) {
    let mut source = Source::fake_stdin();
    source.tile_mut(0).unwrap().push_for_test(lines);
    app.sources.push(source);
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
    type_text(&mut app, "top");
    key(&mut app, KeyCode::Enter);
    assert!(app.prompt.open.is_none());
    assert!(
        info_text(&app).contains("first line"),
        "{}",
        info_text(&app)
    );
}

#[test]
fn typing_answers_the_question_of_the_selected_tile_on_the_overview() {
    use crate::askpass::{Ask, Kind};
    let mut app = App::new();
    let (_dir, paths) = logs("askkeys", 1);
    app.add_path(&paths[0]).unwrap();
    app.sources.push(Source::fake_stdin());
    app.selected = 1;
    let (ask, answers) = Ask::for_test("deploy@web1's password: ", Kind::Secret);
    app.sources[1].tile_mut(0).unwrap().ask_for_test(ask);
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let key = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };

    // The keys go to the question, even the ones that mean something otherwise.
    assert!(
        app.hint().contains("asks: type the answer"),
        "{}",
        app.hint()
    );
    for c in "q:1&?".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Backspace);
    assert!(!app.quit && app.tab == 0 && app.prompt.open.is_none() && !app.show_help);
    key(&mut app, KeyCode::Enter);
    assert_eq!(answers.recv().unwrap().as_deref(), Some("q:1&"));

    // Esc gives up the next question.
    let (ask, answers) = Ask::for_test("password: ", Kind::Secret);
    app.sources[1].tile_mut(0).unwrap().ask_for_test(ask);
    key(&mut app, KeyCode::Esc);
    assert_eq!(answers.recv().unwrap(), None);

    // A question in a tile that is not selected is left alone: Tab chooses between them.
    let (ask, answers) = Ask::for_test("password: ", Kind::Secret);
    app.sources[1].tile_mut(0).unwrap().ask_for_test(ask);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.selected, 0, "Tab still moves the selection");
    key(&mut app, KeyCode::Char('x'));
    assert!(
        answers.try_recv().is_err(),
        "x was not typed into the other tile"
    );
    assert!(app.sources[1].is_asking());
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
fn one_ctrl_c_does_not_quit_two_in_a_row_do() {
    let mut app = App::new();
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };

    // The first one backs out of the open prompt and says how to quit.
    press(&mut app, KeyCode::Char(':'));
    app.on_key(ctrl_c, &areas);
    assert!(!app.quit && app.prompt.open.is_none());
    assert!(
        info_text(&app).contains("Ctrl+C again"),
        "{}",
        info_text(&app)
    );

    // Another key in between starts over.
    press(&mut app, KeyCode::Char('j'));
    app.on_key(ctrl_c, &areas);
    assert!(!app.quit);

    // So does waiting too long.
    let first = app.quit_asked.unwrap();
    app.on_ctrl_c(first + keys::QUIT_WINDOW);
    assert!(!app.quit);

    // Twice in a row quits, from the help screen too.
    press(&mut app, KeyCode::Char('?'));
    app.on_key(ctrl_c, &areas);
    assert!(!app.quit && !app.show_help);
    app.on_key(ctrl_c, &areas);
    assert!(app.quit);
}

#[test]
fn tiles_of_a_source_tab_resize_with_keys_and_mouse_and_keep_their_size_in_a_session() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    let (dir, paths) = logs("resize", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.tab = 1;
    app.run_command_line("filter line");
    app.run_command_line("filter from");
    let screen = Rect::new(0, 0, 100, 42); // a body of 40 rows
    let heights = |app: &App| -> Vec<u16> {
        app.areas(screen).tiles[1..]
            .iter()
            .map(|t| t.height)
            .collect()
    };
    let press = |app: &mut App, ch: char| {
        let areas = app.areas(screen);
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), &areas);
    };
    let mouse = |app: &mut App, kind: MouseEventKind, column: u16, row: u16| {
        let areas = app.areas(screen);
        app.on_mouse(
            MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            &areas,
        )
    };
    assert_eq!(heights(&app), [20, 20]);

    // The second filter is focused: + makes it taller, = evens out again.
    press(&mut app, '+');
    assert_eq!(heights(&app), [18, 22]);
    press(&mut app, '=');
    assert_eq!(heights(&app), [20, 20]);

    // The line between the filters is at row 1 + 20 (under the tab bar). Hovering it only
    // redraws when the highlight changes; dragging it moves it, and no text gets selected.
    assert!(mouse(&mut app, MouseEventKind::Moved, 70, 21));
    assert!(!mouse(&mut app, MouseEventKind::Moved, 71, 21));
    assert!(
        mouse(&mut app, MouseEventKind::Moved, 72, 5),
        "leaving it redraws too"
    );
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 70, 21);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 70, 11);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 70, 11);
    assert_eq!(heights(&app), [10, 30]);
    assert!(app.selection.is_none());

    // A double click on it evens it out.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 70, 11);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 70, 11);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 70, 11);
    assert_eq!(heights(&app), [20, 20]);

    // Sizes go into a session and come back from it.
    press(&mut app, '-');
    let session = app.snapshot();
    let restored = Source::from_state(&session.sources[0]).unwrap();
    assert_eq!(restored.split(), app.sources[0].split());
    std::fs::remove_dir_all(dir).unwrap();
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
fn the_sources_box_closes_with_d_twice_and_moves_with_j_and_k() {
    let (dir, paths) = logs("box", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.tab = 2; // the second source is showing
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, ch: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), &areas);
    };
    let names =
        |app: &App| -> Vec<String> { app.sources.iter().map(|s| s.name().to_string()).collect() };

    press(&mut app, 'S');
    assert_eq!(
        app.sources_box.as_ref().unwrap().highlighted,
        1,
        "starts on the open tab"
    );

    // J moves it down: its tab number changes, and the tab that shows it follows.
    press(&mut app, 'J');
    assert_eq!(names(&app), ["log0.log", "log2.log", "log1.log"]);
    assert_eq!(app.tab, 3);
    assert_eq!(app.sources_box.as_ref().unwrap().highlighted, 2);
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
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &areas);
    assert!(app.prompt.open.is_none() && app.sources_box.is_some());

    // Enter opens the highlighted source's tab and closes the box.
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &areas);
    assert!(app.sources_box.is_none());
    assert_eq!(app.tab, 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn new_asks_to_save_only_when_something_is_not_saved() {
    let (dir, paths) = logs("new", 2);
    let mut app = App::new();
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let press = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
    app.sources.push(Source::fake_stdin());
    for path in &paths {
        app.add_path(path).unwrap();
    }

    // Nothing saved yet: it asks. Other keys leave the question; Esc keeps everything.
    app.run_command_line("new");
    assert_eq!(app.save_question, Some(Replace::New));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.save_question, Some(Replace::New));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.save_question, None);
    assert_eq!(
        (app.sources.len(), info_text(&app).as_str()),
        (3, "nothing closed")
    );

    // y with no session to save into asks for a name; Esc there gives up the whole thing.
    app.run_command_line("new");
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(app.prompt.input.text(), "save ");
    assert_eq!(app.after_save, Some(Replace::New));
    press(&mut app, KeyCode::Esc);
    assert_eq!((app.after_save.clone(), app.sources.len()), (None, 3));

    // n starts fresh without saving. The pipe stays.
    app.run_command_line("new");
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.sources.len(), 1);
    assert!(app.sources[0].is_stdin());
    assert_eq!(info_text(&app), "new session");

    // As saved (looking at another tab or tile is no change): no question.
    app.add_path(&paths[0]).unwrap();
    app.mark_saved();
    app.tab = 2;
    app.sources[1].set_focus(0);
    assert!(!app.has_unsaved_changes());
    app.run_command_line("new");
    assert_eq!(app.save_question, None);
    assert_eq!(app.sources.len(), 1);

    // A session that isn't there is said at once, before any question.
    app.add_path(&paths[1]).unwrap();
    app.run_command_line("load tilog-test-no-such-session");
    assert_eq!(app.save_question, None);
    assert!(
        error_text(&app).contains("no session named"),
        "{}",
        error_text(&app)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_is_open_at_quit_comes_back_with_continue() {
    let (dir, paths) = logs("continue", 2);
    let state = dir.join("state");
    let mut app = App::new();
    app.remember_in(&state).unwrap();
    assert!(
        !state.join("last.toml").exists(),
        "nothing open, nothing written"
    );

    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.tab = 2;
    app.run_command_line("filter line");
    app.remember_in(&state).unwrap();

    let mut again = App::new();
    again.continue_from(&state).unwrap();
    assert_eq!(again.sources.len(), 2);
    assert_eq!(again.tab, 2);
    assert_eq!(again.sources[1].tiles().len(), 2, "with its filter");
    assert_eq!(info_text(&again), "continued where you left off");

    // Nothing remembered yet: said plainly.
    let err = App::new().continue_from(&dir.join("empty")).unwrap_err();
    assert!(err.to_string().starts_with("nothing to continue"), "{err}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn edit_picked_from_the_menu_starts_from_the_current_path() {
    let (dir, paths) = logs("edit-menu", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    app.sources.push(Source::fake_stdin());
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let key = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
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
fn t_switches_between_short_and_full_lines_and_copying_takes_what_is_shown() {
    let mut app = App::new();
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let line =
        "2026-10-03T08:14:03.412Z  INFO 1 --- [exec-2] c.e.shop.OrderController : Order created";
    stream_source(&mut app, &[line.to_string()]);
    let shown = |tile: &crate::tile::Tile, short: bool| tile.draw_rows(10, 200, short, false).shown;
    let tile = app.sources[0].tile_mut(0).unwrap();
    assert_eq!(
        shown(tile, true),
        ["08:14:03 INFO OrderController: Order created"]
    );
    assert_eq!(
        tile.text_between(0, 0),
        ["08:14:03 INFO OrderController: Order created"]
    );

    assert!(app.short);
    app.on_key(
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE),
        &areas,
    );
    assert!(!app.short);
    assert_eq!(info_text(&app), "full lines (t shortens them)");
    let tile = app.sources[0].tile_mut(0).unwrap();
    assert_eq!(shown(tile, app.short), [line]);
    assert_eq!(tile.text_between(0, 0), [line]);
}

#[test]
fn w_wraps_long_lines_and_the_layout_maps_rows_back_to_lines() {
    let mut app = App::new();
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    // Ten lines; every other one takes three rows of a tile 10 columns wide.
    let lines: Vec<String> = (0..10)
        .map(|i| {
            if i % 2 == 0 {
                format!("{i}{}", "x".repeat(24))
            } else {
                format!("short {i}")
            }
        })
        .collect();
    stream_source(&mut app, &lines);
    app.on_key(
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
        &areas,
    );
    assert!(app.wrap);
    assert_eq!(info_text(&app), "long lines wrap (w cuts them at the edge)");

    // Following: the newest line is on the last row, the long line before it fills three.
    let tile = app.sources[0].tile_mut(0).unwrap();
    let drawn = tile.draw_rows(5, 10, false, true);
    let text: Vec<String> = drawn
        .rows
        .iter()
        .map(|row| {
            let piece: String = drawn.shown[row.line]
                .chars()
                .skip(row.from)
                .take(10 - row.indent)
                .collect();
            format!("{}{piece}", " ".repeat(row.indent))
        })
        .collect();
    assert_eq!(
        text,
        [
            "short 7",
            "8xxxxxxxxx",
            "  xxxxxxxx",
            "  xxxxxxx",
            "short 9"
        ]
    );
    assert_eq!(drawn.max_x, 0, "nothing to scroll sideways");
    let base = drawn.rows[4].seq - 9; // the sequence number of the first line
    // A click on the third row, after its indent, is on line 8, ten characters in.
    assert_eq!(tile.point_at(2, 2), Some((base + 8, 10)));
    assert_eq!(tile.point_at(2, 0), Some((base + 8, 10)));
    assert_eq!(tile.point_at(99, 3), Some((base + 9, 3)));

    // Scrolling up starts from what was on screen, not from where ten cut lines would start.
    tile.scroll_up(5, 1);
    let drawn = tile.draw_rows(5, 10, false, true);
    assert_eq!(drawn.rows[0].seq, base + 6);

    // A marked line that wrapped lines above would push off the screen is shown at the top.
    tile.jump_to_line(9);
    let drawn = tile.draw_rows(5, 10, false, true);
    assert!(
        drawn.rows.iter().any(|row| row.seq == base + 8),
        "{:?}",
        drawn.rows
    );

    // Scrolling down reaches the end, and the view follows again.
    tile.scroll_down(5, 1);
    tile.draw_rows(5, 10, false, true);
    tile.scroll_down(5, 1);
    assert!(tile.is_following());

    // Cut again: one row per line, from the top the view had.
    let drawn = tile.draw_rows(5, 10, false, false);
    assert_eq!(drawn.rows.len(), 5);
    assert!(drawn.max_x > 0);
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
fn close_takes_a_source_and_tab_offers_the_selected_one() {
    let (dir, paths) = logs("close-arg", 3);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.selected = 1;
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    let key = |app: &mut App, code: KeyCode| {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    };
    let typed = |app: &mut App, text: &str| {
        for c in text.chars() {
            key(app, KeyCode::Char(c));
        }
    };

    // Tab after `close ` puts in the source that `:close` alone would close.
    key(&mut app, KeyCode::Char(':'));
    typed(&mut app, "close ");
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
fn reload_says_which_config_file_it_read_or_how_to_make_one() {
    let dir = std::env::temp_dir().join(format!("tilog-app-reload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    assert_eq!(
        commands::reloaded(&path),
        format!(
            "no config file (tilog --print-config > {} makes one)",
            path.display()
        )
    );
    std::fs::write(&path, "").unwrap();
    assert_eq!(
        commands::reloaded(&path),
        format!("config reloaded from {}", path.display())
    );
    std::fs::remove_dir_all(dir).unwrap();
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
        "clock offset of log0.log: -90s (:merge and :sync use it)"
    );
    std::fs::remove_dir_all(dir).unwrap();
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
    let stats_box = app.stats_box.as_ref().expect("Ctrl+G opens the box");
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
    assert!(
        stats_box.rows[1].selected,
        "the new filter tile is the selected one"
    );

    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(app.stats_box.is_some(), "other keys leave the box open");
    press(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
    assert!(app.stats_box.is_none());

    app.run_command_line("stats 10m");
    assert_eq!(app.stats_box.as_ref().unwrap().last_ms, Some(600_000));
    press(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert_eq!(
        app.stats_box.as_ref().unwrap().last_ms,
        Some(600_000),
        "r keeps the window"
    );
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.stats_box.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_selection_dragged_past_the_edge_scrolls_on_to_the_end_of_a_long_line() {
    let dir = std::env::temp_dir().join(format!("tilog-app-drag-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.log");
    let long = format!("2026-10-03 08:00:00 INFO {}END", "x".repeat(1000));
    std::fs::write(&path, format!("{long}\n")).unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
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
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    let mut draw = |app: &App| {
        terminal.draw(|frame| app.render(frame)).unwrap();
    };
    draw(&app);
    let areas = app.areas(Rect::new(0, 0, 100, 30));
    let mouse = |kind, column| MouseEvent {
        kind,
        column,
        row: 2,
        modifiers: KeyModifiers::NONE,
    };

    // From the first character to the right edge, then held there (no letting go: that
    // would copy to the real clipboard).
    app.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 1), &areas);
    app.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 99), &areas);
    for _ in 0..60 {
        app.drag_scroll(&areas);
        draw(&app);
    }
    app.drag_scroll(&areas);

    let selection = app.selection.unwrap();
    let (first, last) = selection.ordered();
    let text = selection.extract(&app.tile_ref(0).unwrap().text_between(first.seq, last.seq));
    assert!(text.ends_with("xxxEND"), "{text}");
    assert!(text.starts_with("08:00:00 INFO xxx"), "{text}");

    // Away from the edge, nothing scrolls.
    app.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 50), &areas);
    assert!(!app.drag_scroll(&areas));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tiles_of_the_overview_resize_with_keys_and_mouse() {
    let (dir, paths) = logs("grid", 4);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    let screen = Rect::new(0, 0, 120, 42); // a body of 40 rows: 2 by 2 tiles of 60 by 20
    let sizes = |app: &App| -> Vec<(u16, u16)> {
        app.areas(screen)
            .tiles
            .iter()
            .map(|t| (t.width, t.height))
            .collect()
    };
    let press = |app: &mut App, ch: char| {
        let areas = app.areas(screen);
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), &areas);
    };
    let mouse = |app: &mut App, kind: MouseEventKind, column: u16, row: u16| {
        let areas = app.areas(screen);
        app.on_mouse(
            MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            &areas,
        );
    };
    assert_eq!(sizes(&app), [(60, 20), (60, 20), (60, 20), (60, 20)]);

    // `+` on the selected tile: its row taller, the tile wider.
    app.selected = 0;
    press(&mut app, '+');
    assert_eq!(sizes(&app), [(64, 22), (56, 22), (60, 18), (60, 18)]);
    press(&mut app, '=');
    assert_eq!(sizes(&app)[0], (60, 20));

    // The line between the two tiles of the lower row, dragged 20 columns to the left.
    let row = 1 + 20 + 5;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 60, row);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 40, row);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 40, row);
    assert_eq!(sizes(&app), [(60, 20), (60, 20), (40, 20), (80, 20)]);
    assert!(
        app.selection.is_none(),
        "a drag on a line resizes, it doesn't select"
    );

    // The line between the rows, dragged up.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 10, 21);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 10, 11);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 10, 11);
    assert_eq!(sizes(&app), [(60, 10), (60, 10), (40, 30), (80, 30)]);

    // A source more changes the shape of the grid: even again.
    app.run_command_line("close");
    assert_eq!(app.areas(screen).tiles.len(), 3);
    assert_eq!(sizes(&app)[0], (60, 20));
    std::fs::remove_dir_all(dir).unwrap();
}
