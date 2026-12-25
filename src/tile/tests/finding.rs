//! Filters, search, error keys, `:goto` and `:write` in one tile.

use super::*;
use crate::link::Link;
use crate::tile::LineJump;

#[test]
fn stepping_through_a_filter_reports_each_match_with_its_place() {
    let (path, offsets) = numbered_file("step", 500);
    let filter = Filter::new(None, "line 00(100|300)", true, false).unwrap();
    let mut tile = Alone::filtered(&path, filter, GroupRule::default()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while tile.matches() != Some(2) {
        assert!(Instant::now() < deadline, "matches never arrived");
        tile.pump();
        std::thread::sleep(Duration::from_millis(10));
    }

    let first = tile.on_mut().step_match(true, 10).unwrap();
    assert_eq!(
        (first.at, first.index, first.total),
        (Link::Offset(offsets[100]), 0, 2)
    );
    let second = tile.on_mut().step_match(true, 10).unwrap();
    assert_eq!(second.at, Link::Offset(offsets[300]));
    let wrapped = tile.on_mut().step_match(true, 10).unwrap();
    assert!(wrapped.wrapped && wrapped.index == 0);
    assert!(tile.marked_rows().is_some() && tile.on().title("", usize::MAX).contains("1/2"));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn searching_moves_to_the_next_and_previous_match() {
    let content: String = (0..100).map(|i| format!("line {i:03}\n")).collect();
    let path = std::env::temp_dir().join(format!("tilog-tile-find-{}.log", std::process::id()));
    std::fs::write(&path, &content).unwrap();
    let mut tile = Alone::file(path.to_str().unwrap(), 1000).unwrap();
    wait_for_lines(&mut tile, 100);

    let pattern = Highlight::literal("line 05"); // matches lines 050 to 059
    let at = |tile: &Alone| {
        tile.match_row
            .map(|row| row - tile.on().lines().first_seq())
    };

    // Following the end of the log, the first search finds the newest match.
    assert_eq!(
        tile.on_mut().find_match(&pattern, 6, Find::First),
        Found::Here { wrapped: false }
    );
    assert_eq!(at(&tile), Some(59));
    // `n` continues downwards: nothing below, so it wraps around to the first one.
    assert_eq!(
        tile.on_mut().find_match(&pattern, 6, Find::Next),
        Found::Here { wrapped: true }
    );
    assert_eq!(at(&tile), Some(50));
    assert_eq!(
        tile.on_mut().find_match(&pattern, 6, Find::Next),
        Found::Here { wrapped: false }
    );
    assert_eq!(at(&tile), Some(51));
    // `N` goes back up, and wraps from the first match to the last.
    assert_eq!(
        tile.on_mut().find_match(&pattern, 6, Find::Previous),
        Found::Here { wrapped: false }
    );
    assert_eq!(at(&tile), Some(50));
    assert_eq!(
        tile.on_mut().find_match(&pattern, 6, Find::Previous),
        Found::Here { wrapped: true }
    );
    assert_eq!(at(&tile), Some(59));

    // Not following: the first search looks down from the top of the view.
    tile.on_mut().jump_to_start();
    assert_eq!(
        tile.on_mut().find_match(&pattern, 6, Find::First),
        Found::Here { wrapped: false }
    );
    assert_eq!(at(&tile), Some(50));
    assert!(tile.on().visible(6).contains(&"line 050".to_string()));

    assert_eq!(
        tile.on_mut()
            .find_match(&Highlight::literal("absent"), 6, Find::First),
        Found::Nothing
    );
    assert_eq!(
        tile.on_mut()
            .find_match(&Highlight::literal("absent"), 6, Find::Previous),
        Found::Nothing
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn error_keys_jump_between_error_lines_and_mark_them() {
    let path = std::env::temp_dir().join(format!("tilog-tile-errors-{}.log", std::process::id()));
    let content: String = (0..300)
        .map(|i| match i {
            50 | 150 | 250 => format!("2026-10-03 08:00:00 ERROR boom {i}\n"),
            _ => format!("2026-10-03 08:00:00 INFO fine {i}\n"),
        })
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut tile = Alone::file(path.to_str().unwrap(), 1000).unwrap();
    wait_for_lines(&mut tile, 300);

    // Following the end, `[` finds the newest error first, then the one before it.
    assert_eq!(
        tile.on_mut().find_error(false, 10),
        Found::Here { wrapped: false }
    );
    assert!(
        tile.on()
            .visible(10)
            .iter()
            .any(|row| row.ends_with("boom 250"))
    );
    let marked = tile.marked_rows().unwrap();
    assert_eq!(
        tile.on().text_between(marked.start, marked.end - 1),
        ["2026-10-03 08:00:00 ERROR boom 250"]
    );
    assert_eq!(
        tile.on_mut().find_error(false, 10),
        Found::Here { wrapped: false }
    );
    assert!(
        tile.on()
            .visible(10)
            .iter()
            .any(|row| row.ends_with("boom 150"))
    );
    // `]` goes forward again, and wraps past the last one.
    assert_eq!(
        tile.on_mut().find_error(true, 10),
        Found::Here { wrapped: false }
    );
    assert!(
        tile.on()
            .visible(10)
            .iter()
            .any(|row| row.ends_with("boom 250"))
    );
    assert_eq!(
        tile.on_mut().find_error(true, 10),
        Found::Here { wrapped: true }
    );
    assert!(
        tile.on()
            .visible(10)
            .iter()
            .any(|row| row.ends_with("boom 50"))
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn goto_time_finds_a_line_outside_the_loaded_ones_and_the_nearest_after() {
    let path = timed_file("goto", 3000); // 08:00:00 .. 08:49:59, only the newest 100 loaded
    let mut tile = Alone::file(&path, 100).unwrap();
    wait_for_lines(&mut tile, 100);
    tile.lay_out(10);

    let landed = tile
        .on_mut()
        .jump_to_time(&When::parse("08:10:30").unwrap())
        .unwrap();
    assert_eq!(
        landed,
        super::time::Landed {
            time: timestamp::parse("2026-10-03 08:10:30", 0).unwrap(),
            past_end: false
        }
    );
    assert!(tile.is_history_view());
    assert!(
        tile.on()
            .visible(10)
            .iter()
            .any(|row| row.contains("08:10:30 INFO line 630"))
    );
    let marked = tile.marked_rows().unwrap();
    assert!(tile.on().text_between(marked.start, marked.end - 1)[0].contains("08:10:30"));

    // A time that no line has lands on the next one.
    std::fs::write(
        &path,
        "2026-10-03 08:00:00 a\n2026-10-03 08:00:10 b\n2026-10-03 08:00:20 c\n",
    )
    .unwrap();
    let mut small = Alone::file(&path, 100).unwrap();
    wait_for_lines(&mut small, 3);
    small.lay_out(10);
    let landed = small
        .on_mut()
        .jump_to_time(&When::parse("08:00:05").unwrap())
        .unwrap();
    assert_eq!(timestamp::utc_clock(landed.time), "08:00:10");
    // After the end: the last line with a time, and it says so.
    let landed = small
        .on_mut()
        .jump_to_time(&When::parse("2026-10-03 09:00").unwrap())
        .unwrap();
    assert!(landed.past_end);
    assert_eq!(timestamp::utc_clock(landed.time), "08:00:20");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn goto_time_works_in_a_filter_and_says_when_there_are_no_times() {
    let path = timed_file("gotofilter", 600);
    let filter = Filter::new(None, "line 3", false, false).unwrap(); // lines 3, 30-39, 300-399...
    let mut tile = Alone::filtered(&path, filter, GroupRule::default()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while tile.matches().is_none_or(|n| n < 111) {
        assert!(Instant::now() < deadline, "matches never arrived");
        tile.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    tile.lay_out(10);
    // 08:05:00 is line 300: the first matching entry at or after it.
    let landed = tile
        .on_mut()
        .jump_to_time(&When::parse("08:05:00").unwrap())
        .unwrap();
    assert_eq!(timestamp::utc_clock(landed.time), "08:05:00");

    let mut stream = Alone::stream_filtered(
        Filter::new(None, "x", false, false).unwrap(),
        GroupRule::default(),
        &["no time here x"],
    );
    let err = stream
        .on_mut()
        .jump_to_time(&When::parse("08:00").unwrap())
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "nothing in this filter to go to: Tab to the log first"
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn error_keys_and_search_keys_continue_from_their_own_position() {
    let path = std::env::temp_dir().join(format!("tilog-tile-own-{}.log", std::process::id()));
    let content: String = (0..300)
        .map(|i| match i {
            50 | 250 => format!("2026-10-03 08:00:00 ERROR boom {i}\n"),
            100 | 200 => format!("2026-10-03 08:00:00 INFO needle {i}\n"),
            _ => format!("2026-10-03 08:00:00 INFO fine {i}\n"),
        })
        .collect();
    std::fs::write(&path, content).unwrap();
    let mut tile = Alone::file(path.to_str().unwrap(), 1000).unwrap();
    wait_for_lines(&mut tile, 300);
    let needle = Highlight::literal("needle");
    let shows =
        |tile: &Alone, text: &str| tile.on().visible(10).iter().any(|row| row.ends_with(text));

    tile.on_mut().find_match(&needle, 10, Find::First); // the newest: needle 200
    assert!(shows(&tile, "needle 200"));
    let search_row = tile.match_row();

    // Stepping through errors leaves the search's position alone ...
    tile.on_mut().find_error(true, 10);
    assert!(shows(&tile, "boom 250"));
    assert_eq!(tile.match_row(), search_row);
    // ... and continues from the error it is at, not from the search.
    tile.on_mut().find_error(false, 10);
    assert!(shows(&tile, "boom 50"));
    assert_eq!(tile.match_row(), search_row);

    // `n` is still a search: it never lands on an error line.
    tile.on_mut().find_match(&needle, 10, Find::Next);
    assert!(shows(&tile, "needle 100"), "{:?}", tile.on().visible(10));
    assert!(
        tile.marked_rows().is_none(),
        "the error marker gives way to the search"
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn goto_line_marks_the_row_with_context_above_it() {
    let (path, _) = numbered_file("gotoline", 100);
    let mut tile = Alone::file(&path, 1000).unwrap();
    wait_for_lines(&mut tile, 100);
    tile.lay_out(12);

    tile.on_mut().jump_to_line(40);
    let rows = tile.on().visible(12);
    assert!(
        rows.contains(&"line 00039".to_string()),
        "line 40 is the 40th: {rows:?}"
    );
    assert!(rows[0].as_str() < "line 00039", "context above it");
    let marked = tile.marked_rows().unwrap();
    assert_eq!(
        tile.on().text_between(marked.start, marked.end - 1),
        ["line 00039"]
    );

    // Past the end there is nothing to go to: the view stays, and it is said.
    let past = tile.on_mut().jump_to_line(10_000);
    assert_eq!(past, LineJump::PastEnd { lines: 100 });
    assert_eq!(tile.marked_rows(), Some(marked));
    assert_eq!(tile.on().visible(12), rows);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn stepping_in_a_long_filter_starts_from_where_the_pane_was_scrolled_to() {
    let (path, offsets) = numbered_file("longfilter", 200);
    let filter = Filter::new(None, "line", false, false).unwrap(); // every line is an entry
    let mut tile = Alone::filtered(&path, filter, GroupRule::default()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while tile.matches() != Some(200) {
        assert!(Instant::now() < deadline, "matches never arrived");
        tile.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    tile.lay_out(10);

    // A new filter pane follows the end, so stepping starts from the top of what is shown.
    assert_eq!(
        tile.on_mut().step_match(true, 10).unwrap().at,
        Link::Offset(offsets[190])
    );
    // From the start of the pane, stepping goes one entry at a time.
    tile.on_mut().jump_to_start();
    tile.lay_out(10);
    assert_eq!(
        tile.on_mut().step_match(true, 10).unwrap().at,
        Link::Offset(offsets[0])
    );
    assert_eq!(
        tile.on_mut().step_match(true, 10).unwrap().at,
        Link::Offset(offsets[1])
    );

    // Scroll far down (a page at a time, as a person would), then step: it continues from the
    // top of the view, not from entry 1.
    tile.on_mut().scroll_down(10, 120);
    tile.lay_out(10);
    let top = tile.on().top_seq(10) as usize;
    assert_eq!(top, 120);
    let step = tile.on_mut().step_match(true, 10).unwrap();
    assert_eq!(
        step.at,
        Link::Offset(offsets[top]),
        "the first entry at the top of the view"
    );
    assert_eq!(step.index, top);
    // `N` from a scrolled view goes to the entry before the top.
    tile.on_mut().scroll_down(10, 30);
    tile.lay_out(10);
    let top = tile.on().top_seq(10) as usize;
    let back = tile.on_mut().step_match(false, 10).unwrap();
    assert_eq!(back.index, top - 1);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn write_saves_all_matches_of_a_filter_and_never_overwrites_without_force() {
    let (path, _) = numbered_file("write", 5000);
    let filter = Filter::new(None, "line 004", false, false).unwrap(); // 004xx: 100 matches
    let mut tile = Alone::filtered(&path, filter, GroupRule::default()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while tile.matches() != Some(100) {
        assert!(Instant::now() < deadline, "matches never arrived");
        tile.pump();
        std::thread::sleep(Duration::from_millis(10));
    }

    let out = std::env::temp_dir().join(format!("tilog-write-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out);
    assert_eq!(tile.on().write_to(&out, false, None).unwrap(), 100);
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(text.lines().count(), 100);
    assert!(text.starts_with("line 00400\n") && text.ends_with("line 00499\n"));

    let again = tile.on().write_to(&out, false, None).unwrap_err();
    assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        text,
        "the file was left alone"
    );
    assert_eq!(tile.on().write_to(&out, true, None).unwrap(), 100);

    // The main tile of a big file holds only its end; a small one holds all of it.
    let mut main = Alone::file(&path, 100).unwrap();
    wait_for_lines(&mut main, 100);
    assert!(!main.on().holds_whole_log());
    std::fs::remove_file(&out).unwrap();
    std::fs::remove_file(&path).unwrap();
}
