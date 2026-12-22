//! Copying a whole entry: what a double click and `c` copy. (The clipboard itself is not
//! touched: these look at what would go there.)

use super::*;

#[test]
fn a_line_is_copied_with_its_stack_trace_in_full() {
    let dir = std::env::temp_dir().join(format!("tilog-app-copy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.log");
    let rows = [
        "2026-10-03T08:00:00.000Z  INFO 1 --- [main] c.e.Shop : started",
        "2026-10-03T08:00:01.000Z ERROR 1 --- [exec-1] c.e.PaymentService : Payment failed",
        "java.net.SocketTimeoutException: Read timed out",
        "\tat com.example.GatewayClient.post(GatewayClient.java:88)",
        "2026-10-03T08:00:02.000Z  INFO 1 --- [main] c.e.Shop : retrying",
    ];
    std::fs::write(&path, rows.join("\n") + "\n").unwrap();
    let mut app = App::new();
    app.add_path(path.to_str().unwrap()).unwrap();
    app.tab = 1;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app
        .sources
        .first()
        .is_none_or(|source| source.total_lines() < 5)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the lines never arrived"
        );
        app.pump_sources();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Nothing marked yet: `c` says what to do.
    app.run_command_line("copy");
    assert_eq!(
        error_text(&app),
        "nothing to copy: step to a line with n/N, or double click one"
    );

    // A double click on any line of the error copies the whole entry, as in the log (not short).
    let first = app.sources[0].main().top_seq(100);
    let entry = app.entry_at(0, first + 3).unwrap();
    assert_eq!(entry, first + 1..first + 4);
    let (selection, text) = app.rows_to_copy(0, entry).unwrap();
    assert_eq!(
        text,
        format!(
            "{}\n{}\n    at com.example.GatewayClient.post(GatewayClient.java:88)",
            rows[1], rows[2]
        )
    );
    assert!(selection.whole);
    assert_eq!(selection.columns_in(first + 2), Some(0..usize::MAX));
    assert_eq!(selection.columns_in(first + 4), None);

    // A jump marks just the line; `c` takes the rest of its entry along.
    app.run_command_line("goto 08:00:01");
    let marked = app
        .tile_ref(0)
        .and_then(|tile| tile.marked_rows())
        .expect("the jump marks");
    assert_eq!(marked, first + 1..first + 2);
    assert_eq!(app.entry_at(0, marked.start).unwrap().end, first + 4);

    // A search marks the line `n` went to, and `c` copies that one with its entry.
    app.tile_mut(0).unwrap().unmark(&marked);
    assert_eq!(app.current_rows(0), None);
    app.highlight = Some(crate::highlight::Highlight::new("Read timed", false, false).unwrap());
    let screen = Rect::new(0, 0, 100, 30);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| app.render(frame)).unwrap();
    let areas = app.areas(screen);
    app.on_key(
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        &areas,
    );
    assert_eq!(app.current_rows(0), Some(first + 2..first + 3));
    assert_eq!(app.entry_at(0, first + 2), Some(first + 1..first + 4));

    // `:search` is `/` with flags: it jumps to the match too; without text it clears.
    app.run_command_line("search");
    assert!(app.highlight.is_none());
    assert_eq!(info_text(&app), "search cleared");
    app.run_command_line("search -i payment FAILED");
    assert_eq!(app.current_rows(0), Some(first + 1..first + 2));
    std::fs::remove_dir_all(&dir).ok();
}
