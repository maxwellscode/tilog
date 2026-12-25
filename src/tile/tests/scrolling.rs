//! Opening a file at its end, loading older lines, history windows and pausing.

use super::*;

#[test]
fn showing_an_offset_far_back_loads_a_history_window_and_g_returns() {
    let (path, offsets) = numbered_file("window", 3000);
    let mut tile = Alone::file(&path, 100).unwrap(); // holds lines 2900..3000
    wait_for_lines(&mut tile, 100);

    assert!(tile.on_mut().show_offset(offsets[50], 1, 20));
    assert!(tile.is_history_view());
    assert!(!tile.is_following());
    let rows = tile.on().visible(20);
    assert!(
        rows.contains(&"line 00050".to_string()),
        "the match is on screen: {rows:?}"
    );
    assert!(rows[0].as_str() < "line 00050", "with context above it");
    let marked = tile.marked_rows().unwrap();
    assert_eq!(
        tile.on().text_between(marked.start, marked.end - 1),
        ["line 00050"]
    );

    // Scrolling past the loaded stretch reads on from disk.
    tile.on_mut().scroll_down(20, 500);
    assert!(tile.on().visible(20)[0].as_str() > "line 00500");
    // And scrolling up reads what is before it.
    tile.on_mut().jump_to_start();
    tile.on_mut().scroll_up(20, 5);
    assert!(tile.on().visible(20)[0].as_str() < "line 00050");

    tile.on_mut().jump_to_end();
    assert!(!tile.is_history_view() && tile.is_following());
    assert!(tile.marked_rows().is_none());
    assert_eq!(tile.on().visible(20).last().unwrap(), "line 02999");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn showing_an_offset_that_is_loaded_needs_no_window() {
    let (path, offsets) = numbered_file("live", 300);
    let mut tile = Alone::file(&path, 100).unwrap();
    wait_for_lines(&mut tile, 100);

    assert!(tile.on_mut().show_offset(offsets[250], 2, 20));
    assert!(!tile.is_history_view());
    let marked = tile.marked_rows().unwrap();
    assert_eq!(
        tile.on().text_between(marked.start, marked.end - 1),
        ["line 00250", "line 00251"]
    );
    assert!(tile.on().visible(20).contains(&"line 00250".to_string()));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn opens_at_the_end_and_loads_older_lines_when_scrolling_up() {
    let content: String = (0..1000).map(|i| format!("line {i:04}\n")).collect();
    let path = std::env::temp_dir().join(format!("tilog-tile-test-{}.log", std::process::id()));
    std::fs::write(&path, &content).unwrap();

    // Only the last 100 lines are loaded at startup.
    let mut tile = Alone::file(path.to_str().unwrap(), 100).unwrap();
    wait_for_lines(&mut tile, 100);
    assert_eq!(
        tile.on().visible(3),
        ["line 0997", "line 0998", "line 0999"]
    );
    assert!(tile.on().title("x", usize::MAX).contains("more above"));

    // Scrolling up past what is loaded fetches older lines from disk.
    tile.on_mut().scroll_up(3, 150);
    assert_eq!(tile.on().visible(3)[0], "line 0847");
    assert!(!tile.view.is_following());

    // Everything older fits in the history allowance, so nothing is "above" any more.
    assert!(!tile.on().title("x", usize::MAX).contains("more above"));
    tile.on_mut().scroll_up(3, 5000);
    assert_eq!(tile.on().visible(1), ["line 0000"]);

    // Following again releases the history: back to the live size.
    tile.on_mut().jump_to_end();
    tile.pump();
    assert_eq!(tile.on().visible(1), ["line 0999"]);
    assert!(tile.on().title("x", usize::MAX).contains("more above"));

    std::fs::remove_file(&path).unwrap();
}

#[test]
fn scrolling_a_log_shorter_than_its_window_does_not_panic() {
    // The reported crash: scrolling up in a tile with fewer lines than rows.
    let path = std::env::temp_dir().join(format!("tilog-tile-short-{}.log", std::process::id()));
    std::fs::write(&path, "a\nb\nc\n").unwrap();
    let mut tile = Alone::file(path.to_str().unwrap(), 100).unwrap();
    wait_for_lines(&mut tile, 3);

    for _ in 0..3 {
        tile.on_mut().scroll_up(20, 1);
        tile.on_mut().scroll_up(20, 50);
        tile.on_mut().scroll_down(20, 50);
        tile.on_mut().jump_to_start();
    }
    assert_eq!(tile.on().visible(20), ["a", "b", "c"]);
    assert_eq!(
        tile.on().vertical_extent(20),
        None,
        "everything fits: no scrollbar"
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_small_file_is_loaded_completely() {
    let path = std::env::temp_dir().join(format!("tilog-tile-small-{}.log", std::process::id()));
    std::fs::write(&path, "a\nb\n").unwrap();
    let mut tile = Alone::file(path.to_str().unwrap(), 100).unwrap();
    wait_for_lines(&mut tile, 2);
    assert_eq!(tile.on().visible(10), ["a", "b"]);
    assert!(!tile.on().title("x", usize::MAX).contains("more above"));
    tile.lay_out(1);
    tile.on_mut().jump_to_line(2);
    assert_eq!(tile.on().visible(1), ["b"]);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn pausing_freezes_the_view_where_it_is() {
    let (path, _) = numbered_file("pause", 200);
    let mut tile = Alone::file(&path, 1000).unwrap();
    wait_for_lines(&mut tile, 200);
    tile.lay_out(10);
    let rows = tile.on().visible(10);
    assert!(tile.is_following());

    tile.on_mut().pause();
    assert!(!tile.is_following());
    assert_eq!(tile.on().visible(10), rows, "nothing moved");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_paused_view_does_not_show_lines_that_arrive_after_the_pause() {
    use std::io::Write;
    // Fewer lines than the window is tall: new lines would land inside it.
    let path = std::env::temp_dir().join(format!("tilog-tile-frozen-{}.log", std::process::id()));
    std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
    let mut tile = Alone::file(path.to_str().unwrap(), 100).unwrap();
    wait_for_lines(&mut tile, 3);
    assert_eq!(tile.on().visible(10), ["one", "two", "three"]);

    tile.on_mut().pause();
    tile.pump(); // the pause takes hold with the next round of the loop
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    file.write_all(b"four\nfive\n").unwrap();
    wait_for_lines(&mut tile, 5);
    assert_eq!(
        tile.log.lines().received(),
        5,
        "the new lines were collected"
    );
    assert_eq!(
        tile.on().visible(10),
        ["one", "two", "three"],
        "but the paused view stays as it was"
    );
    assert_eq!(
        tile.on().vertical_extent(2),
        Some((2, 0)),
        "and so does its scrollbar"
    );

    // Following again brings them in.
    tile.on_mut().jump_to_end();
    tile.pump();
    assert_eq!(
        tile.on().visible(10),
        ["one", "two", "three", "four", "five"]
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn scrolling_down_to_the_end_of_a_paused_view_resumes_following() {
    use std::io::Write;
    let (path, _) = numbered_file("frozenscroll", 30);
    let mut tile = Alone::file(&path, 100).unwrap();
    wait_for_lines(&mut tile, 30);
    tile.lay_out(10);
    tile.on_mut().scroll_up(10, 5);
    tile.pump();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    file.write_all(b"line 00030\nline 00031\n").unwrap();
    wait_for_lines(&mut tile, 32);
    assert!(
        tile.on()
            .visible(10)
            .iter()
            .all(|row| row.as_str() < "line 00030")
    );

    // The bottom of the frozen lines is as far as the view goes down; past it, it follows.
    tile.on_mut().scroll_down(10, 50);
    assert!(tile.is_following());
    tile.pump();
    assert_eq!(tile.on().visible(10).last().unwrap(), "line 00031");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_huge_line_is_cut_and_the_lines_after_it_are_still_found() {
    let path = std::env::temp_dir().join(format!("tilog-tile-huge-{}.log", std::process::id()));
    let mut content = String::from("first\n");
    content.push_str(&"x".repeat(20_000_000)); // one 20 MB line
    content.push_str("\nlast\n");
    std::fs::write(&path, &content).unwrap();
    let mut tile = Alone::file(path.to_str().unwrap(), 100).unwrap();
    wait_for_lines(&mut tile, 3);

    let rows = tile.on().visible(10);
    assert_eq!(rows[0], "first");
    assert!(
        rows[1].starts_with("xxxx") && rows[1].ends_with("bytes cut]"),
        "cut: {}",
        rows[1].len()
    );
    assert!(rows[1].len() < 70_000);
    assert_eq!(rows[2], "last");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn scrolling_up_goes_on_past_what_the_buffer_may_hold() {
    // A log of 100 loaded lines may hold 50,000 more, and a window of the file 20,000.
    let (path, _) = numbered_file("farup", 90_000);
    let mut tile = Alone::file(&path, 100).unwrap();
    wait_for_lines(&mut tile, 100);
    let mut shown = 90_000;
    while shown > 0 {
        tile.on_mut().scroll_up(10, 300);
        tile.pump();
        let top: u32 = tile.on().visible(10)[0]["line ".len()..].parse().unwrap();
        assert!(top < shown && shown - top <= 310, "{shown} to {top}");
        shown = top;
    }
    // And down again the same way, to the live end.
    while !tile.is_following() {
        tile.on_mut().scroll_down(10, 300);
        tile.pump();
        let top: u32 = tile.on().visible(10)[0]["line ".len()..].parse().unwrap();
        assert!(top > shown && top - shown <= 300, "{shown} to {top}");
        shown = top;
    }
    assert_eq!(shown, 89_990);
    assert!(!tile.is_history_view());
    std::fs::remove_file(&path).unwrap();
}
