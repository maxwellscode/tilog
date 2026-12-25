//! What the screen shows and the mouse does: questions in tiles, sizes, short and wrapped lines, selecting.

use super::*;
use crate::app::overlay::BoxKind;
use crate::tile::Look;

#[test]
fn typing_answers_the_question_of_the_selected_tile_on_the_overview() {
    use crate::askpass::{Ask, Kind};
    let mut app = App::new();
    let (_dir, paths) = logs("askkeys", 1);
    app.add_path(&paths[0]).unwrap();
    app.sources.push(Source::fake_stdin());
    app.selected = 1;
    let (ask, answers) = Ask::for_test("deploy@web1's password: ", Kind::Secret);
    app.sources[1].log_mut().ask_for_test(ask);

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
    assert!(
        !app.quit
            && app.tab == 0
            && app.prompt.open.is_none()
            && !app.overlays.is_open(BoxKind::Help)
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(answers.recv().unwrap().as_deref(), Some("q:1&"));

    // Esc gives up the next question.
    let (ask, answers) = Ask::for_test("password: ", Kind::Secret);
    app.sources[1].log_mut().ask_for_test(ask);
    key(&mut app, KeyCode::Esc);
    assert_eq!(answers.recv().unwrap(), None);

    // A question in a tile that is not selected is left alone: Tab chooses between them.
    let (ask, answers) = Ask::for_test("password: ", Kind::Secret);
    app.sources[1].log_mut().ask_for_test(ask);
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
fn pasted_text_is_text_and_never_keys() {
    use crate::askpass::{Ask, Kind};
    let mut app = App::new();
    let (_dir, paths) = logs("paste", 1);
    app.add_path(&paths[0]).unwrap();

    // Over the log: nothing runs, nothing opens, and it is said why.
    app.on_paste(":add cmd:touch PWNED\n");
    assert_eq!((app.sources.len(), app.prompt.open.is_none()), (1, true));
    assert!(
        app.notice
            .as_ref()
            .unwrap()
            .text
            .contains("open a prompt first")
    );

    // In a prompt it is typed in where the cursor is. Its line break is no Enter.
    press(&mut app, ':');
    type_text(&mut app, "add ");
    app.on_paste("/var/log/app.log\n");
    assert_eq!(app.prompt.input.text(), "add /var/log/app.log");
    assert_eq!(app.sources.len(), 1);
    key(&mut app, KeyCode::Esc);

    // A search shows what it finds, as when it is typed.
    press(&mut app, '/');
    app.on_paste("line");
    assert!(app.prompt.preview.is_some());
    key(&mut app, KeyCode::Esc);

    // A password: Enter is still up to the user.
    app.sources.push(Source::fake_stdin());
    app.selected = 1;
    let (ask, answers) = Ask::for_test("me@web1's password: ", Kind::Secret);
    app.sources[1].log_mut().ask_for_test(ask);
    app.on_paste("hunter2\n");
    assert!(answers.try_recv().is_err(), "not sent yet");
    key(&mut app, KeyCode::Enter);
    assert_eq!(answers.recv().unwrap().as_deref(), Some("hunter2"));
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
    assert!(app.selection.get().is_none());

    // A double click on it evens it out.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 70, 11);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 70, 11);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 70, 11);
    assert_eq!(heights(&app), [20, 20]);

    // Where the line down meets the line between the filters, a drag moves both.
    let main_width = |app: &App| app.areas(screen).tiles[0].width;
    let before = main_width(&app);
    assert!(mouse(&mut app, MouseEventKind::Moved, 45, 21));
    assert_eq!(app.resize_lines().len(), 2, "both lines are highlighted");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 45, 21);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 55, 11);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 55, 11);
    assert_eq!(heights(&app), [10, 30]);
    assert_eq!(main_width(&app), before + 10);
    // And a double click there evens both out.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 55, 11);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 55, 11);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 55, 11);
    assert_eq!(heights(&app), [20, 20]);
    assert_eq!(main_width(&app), before);

    // Sizes go into a session and come back from it.
    press(&mut app, '-');
    let session = app.snapshot();
    let restored = Source::from_state(&session.sources[0]).unwrap();
    assert_eq!(restored.split(), app.sources[0].split());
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
        app.selection.get().is_none(),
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

fn look(height: usize, width: usize, short: bool, wrap: bool) -> Look {
    Look {
        height,
        width,
        short,
        wrap,
    }
}

#[test]
fn t_switches_between_short_and_full_lines_and_copying_takes_what_is_shown() {
    let mut app = App::new();
    let line =
        "2026-10-03T08:14:03.412Z  INFO 1 --- [exec-2] c.e.shop.OrderController : Order created";
    stream_source(&mut app, &[line.to_string()]);
    let shown = |app: &mut App| {
        let look = look(10, 200, app.short, false);
        app.sources[0].tile_mut(0).unwrap().lay_out(look);
        app.sources[0].main().layout().shown.clone()
    };
    let copied = |app: &App| app.sources[0].main().text_between(0, 0);
    // Full lines unless asked: nothing is left out by default.
    assert!(!app.short);
    assert_eq!(shown(&mut app), [line]);
    assert_eq!(copied(&app), [line]);

    press(&mut app, 't');
    assert!(app.short);
    assert_eq!(info_text(&app), "short lines (t toggles)");
    assert!(app.snapshot().short, "sessions and --continue keep it");
    let short = "08:14:03 INFO OrderController: Order created";
    assert_eq!(shown(&mut app), [short]);
    assert_eq!(copied(&app), [short]);
}

#[test]
fn w_wraps_long_lines_and_the_layout_maps_rows_back_to_lines() {
    let mut app = App::new();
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
    press(&mut app, 'w');
    assert!(app.wrap);
    assert_eq!(info_text(&app), "long lines wrap (w toggles)");

    // Following: the newest line is on the last row, the long line before it fills three.
    let mut tile = app.sources[0].tile_mut(0).unwrap();
    tile.lay_out(look(5, 10, false, true));
    let drawn = tile.layout();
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
    tile.lay_out(look(5, 10, false, true));
    let drawn = tile.layout();
    assert_eq!(drawn.rows[0].seq, base + 6);

    // A marked line that wrapped lines above would push off the screen is shown at the top.
    tile.jump_to_line(9);
    tile.lay_out(look(5, 10, false, true));
    let drawn = tile.layout();
    assert!(
        drawn.rows.iter().any(|row| row.seq == base + 8),
        "{:?}",
        drawn.rows
    );

    // Scrolling down reaches the end, and the view follows again.
    tile.scroll_down(5, 1);
    tile.lay_out(look(5, 10, false, true));
    tile.scroll_down(5, 1);
    assert!(tile.is_following());

    // Cut again: one row per line, from the top the view had.
    tile.lay_out(look(5, 10, false, false));
    let drawn = tile.layout();
    assert_eq!(drawn.rows.len(), 5);
    assert!(drawn.max_x > 0);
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
    while app
        .sources
        .first()
        .is_none_or(|source| source.total_lines() < 1)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the line never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    let mut draw = |app: &mut App| {
        terminal.draw(|frame| app.draw(frame)).unwrap();
    };
    draw(&mut app);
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
        draw(&mut app);
    }
    app.drag_scroll(&areas);

    let selection = app.selection.get().unwrap();
    let (first, last) = selection.ordered();
    let text = selection.extract(&app.tile_ref(0).unwrap().text_between(first.seq, last.seq));
    assert!(text.ends_with("xxxEND"), "{text}");
    assert!(text.starts_with("2026-10-03 08:00:00 INFO xxx"), "{text}");

    // Away from the edge, nothing scrolls.
    app.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 50), &areas);
    assert!(!app.drag_scroll(&areas));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A note at the end of a title is there as a whole or not at all: never `· liv`.
#[test]
fn a_note_in_a_title_is_never_cut() {
    let (dir, paths) = logs("title-notes", 2);
    let mut app = App::new();
    for path in &paths {
        app.add_path(path).unwrap();
    }
    app.run_command_line("merge");
    app.tab = 3;
    app.run_command_line("filter line");
    let mut with_note = 0;
    for width in 64..130 {
        let backend = ratatui::backend::TestBackend::new(width, 12);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = terminal.backend().buffer().content();
        let row = &cells[usize::from(width)..2 * usize::from(width)];
        let title: String = row.iter().map(|cell| cell.symbol()).collect();
        let whole = title.contains(" · live only ");
        assert!(
            title.contains("matches ") || title.contains("match "),
            "{title}"
        );
        assert!(whole || !title.contains("· l"), "{title}");
        with_note += usize::from(whole);
    }
    assert!(
        (1..66).contains(&with_note),
        "shown once it fits: {with_note}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
