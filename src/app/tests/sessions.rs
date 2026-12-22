//! Sessions, `:new`, `--continue`, and quitting with Ctrl+C.

use super::*;
use crate::app::confirm::Confirm;
use crate::app::overlay::BoxKind;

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

#[test]
fn new_with_a_name_starts_a_session_of_that_name() {
    let mut app = App::new();
    assert!(app.stats_text().starts_with("unnamed session · "));

    // Nothing open, nothing to ask: it starts at once, under the name.
    let name = format!("tilog-test-new-{}", std::process::id());
    app.run_command_line(&format!("new {name}"));
    assert_eq!(
        info_text(&app),
        format!("new session {name} (:save keeps it)")
    );
    assert_eq!(app.session_name.as_deref(), Some(name.as_str()));
    assert!(app.stats_text().starts_with(&format!("{name} · ")));

    // :save picked from the menu starts from it: Enter again saves there.
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    for code in [
        KeyCode::Char(':'),
        KeyCode::Char('s'),
        KeyCode::Char('a'),
        KeyCode::Tab,
    ] {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), &areas);
    }
    let file = crate::session::shown_file(&name).unwrap();
    assert!(file.ends_with(&format!("/{name}.toml")), "{file}");
    assert_eq!(app.prompt.input.text(), format!("save {file}"));
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &areas);

    // A name that can't be a file is said at once.
    app.run_command_line("new a*b");
    assert_eq!(
        error_text(&app),
        "invalid session name \"a*b\" (letters, digits, - _ . only)"
    );
    assert_eq!(app.session_name.as_deref(), Some(name.as_str()));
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
    assert_eq!(app.save_question, Some(Replace::New(None)));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.save_question, Some(Replace::New(None)));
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
    assert_eq!(app.after_save, Some(Replace::New(None)));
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
    app.run_command_line("marker rollout");
    app.remember_in(&state).unwrap();

    let mut again = App::new();
    again.continue_from(&state).unwrap();
    assert_eq!(again.sources.len(), 2);
    assert_eq!(again.tab, 2);
    assert_eq!(again.sources[1].tiles().len(), 2, "with its filter");
    assert_eq!(info_text(&again), "continued last session");
    // The marker too, still counting from when it was set (to the second, as stored).
    let (set, back) = (&app.markers[0], &again.markers[0]);
    assert_eq!(back.name, "rollout");
    assert_eq!(back.now, set.now.map(|ms| ms - ms % 1000));
    assert_eq!(back.at.text(), set.at.text());

    // A marker at a time of the log, then cleared: gone after the next quit as well.
    again.run_command_line("marker 08:16");
    again.remember_in(&state).unwrap();
    let mut third = App::new();
    third.continue_from(&state).unwrap();
    assert_eq!(third.markers.len(), 2, "rollout and the new one");
    let marker = &third.markers[1];
    assert_eq!(
        (marker.name.as_str(), marker.at.text(), marker.now),
        ("marker", "08:16:00".to_string(), None)
    );
    third.run_command_line("marker clear");
    third.remember_in(&state).unwrap();
    let mut fourth = App::new();
    fourth.continue_from(&state).unwrap();
    assert!(fourth.markers.is_empty());

    // Nothing remembered yet: said plainly.
    let err = App::new().continue_from(&dir.join("empty")).unwrap_err();
    assert!(err.to_string().starts_with("nothing to continue"), "{err}");
    std::fs::remove_dir_all(dir).unwrap();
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
    let Some(Confirm::Quit(first)) = app.pending else {
        panic!("Ctrl+C asks");
    };
    app.on_ctrl_c(first + keys::QUIT_WINDOW);
    assert!(!app.quit);

    // Twice in a row quits, from the help screen too.
    press(&mut app, KeyCode::Char('?'));
    app.on_key(ctrl_c, &areas);
    assert!(!app.quit && !app.overlays.is_open(BoxKind::Help));
    app.on_key(ctrl_c, &areas);
    assert!(app.quit);
}

#[test]
fn quitting_says_what_no_session_holds_and_how_to_get_it_back() {
    let (dir, paths) = logs("farewell", 2);
    let mut app = App::new();
    assert_eq!(app.farewell(), None, "nothing open, nothing to say");
    app.sources.push(Source::fake_stdin());
    assert_eq!(app.farewell(), None, "a pipe can't come back anyway");

    app.add_path(&paths[0]).unwrap();
    assert_eq!(
        app.farewell().as_deref(),
        Some("tilog: not saved as a session (tilog --continue brings it back)")
    );

    // Saved as prod: nothing to say until something changes.
    app.session_name = Some("prod".to_string());
    app.mark_saved();
    assert_eq!(app.farewell(), None);
    app.add_path(&paths[1]).unwrap();
    assert_eq!(
        app.farewell().as_deref(),
        Some("tilog: changes not saved to session prod (tilog --continue brings them back)")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_session_can_be_a_file_anywhere() {
    let (dir, paths) = logs("session-file", 1);
    let mut app = App::new();
    app.add_path(&paths[0]).unwrap();
    let team = dir.join("ops");
    std::fs::create_dir_all(&team).unwrap();

    // Saved to a path, .toml added; the session is called by its whole file from then on.
    let file = team.join("deploy-watch.toml");
    app.run_command_line(&format!("save {}", team.join("deploy-watch").display()));
    assert!(file.exists(), "{}", error_text(&app));
    let shown = crate::completion::with_tilde(&file);
    assert_eq!(app.session_name.as_deref(), Some(shown.as_str()));

    // Loaded from it, and a file that isn't there is said so.
    app.run_command_line("new");
    app.run_command_line(&format!("load {}", file.display()));
    assert_eq!(info_text(&app), format!("loaded session {shown}"));
    assert_eq!(app.sources.len(), 1);
    app.run_command_line(&format!("load {}", team.join("gone.toml").display()));
    assert_eq!(
        error_text(&app),
        format!(
            "no session file {}",
            crate::completion::with_tilde(&team.join("gone.toml"))
        )
    );

    // Tab after a folder lists its session files (and folders), and says where.
    let areas = app.areas(Rect::new(0, 0, 120, 30));
    std::fs::write(team.join("notes.txt"), "not a session").unwrap();
    std::fs::write(team.join("prod.toml"), "").unwrap();
    app.open_prompt(Prompt::Command);
    app.prompt.input.set(&format!("load {}/", team.display()));
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &areas);
    assert_eq!(
        app.prompt.candidates.items,
        ["deploy-watch.toml", "prod.toml"]
    );
    assert_eq!(
        app.prompt.candidates.folder.as_deref(),
        Some(crate::completion::folder_of(&format!("{}/", team.display())).as_str())
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
