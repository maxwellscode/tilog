//! Tiles fed by a command: stream filters, questions, and readers that end.

use super::*;
use crate::link::Link;
use crate::tail::Status;

#[test]
fn a_stream_filter_knows_where_its_entries_are_in_the_source() {
    // The filter is made from the lines the log holds, and then shown more.
    let mut tile = Alone::stream_filtered(
        Filter::new(None, "hit", false, false).unwrap(),
        GroupRule::Off,
        &["hit 0", "other 1", "other 2", "hit 3", "other 4", "other 5"],
    );
    let seq = tile.log.lines().first_seq();
    for line in ["other 6", "hit 7"] {
        tile.tile.feed(line);
    }
    tile.pump(); // the last entry is released when nothing follows it
    std::thread::sleep(Duration::from_millis(200));
    tile.pump();
    tile.lay_out(10);

    let first = tile.on_mut().step_match(true, 10).unwrap();
    assert_eq!((first.at, first.rows, first.index), (Link::Seq(seq), 1, 0));
    let second = tile.on_mut().step_match(true, 10).unwrap();
    assert_eq!(second.at, Link::Seq(seq + 3));
    let third = tile.on_mut().step_match(true, 10).unwrap();
    assert_eq!(
        third.at,
        Link::Seq(seq + 7),
        "shown after the first ones, numbered on from them"
    );
    assert_eq!(third.total, 3);
    assert!(tile.on_mut().step_match(true, 10).unwrap().wrapped);
    assert!(tile.on().title("", usize::MAX).contains("1/3"));
}

#[test]
fn the_main_tile_of_a_stream_shows_a_seq_and_says_when_it_is_gone() {
    let mut source = Alone::over(Log::holding(&[]));
    // Nothing is held yet: a line that is not there can't be shown.
    assert!(!source.on_mut().show_link(Link::Seq(5), 1, 10));
    assert!(
        !source.on_mut().show_link(Link::Offset(0), 1, 10),
        "a command has no file to read"
    );
}

#[test]
fn a_question_is_answered_by_typing_and_a_secret_is_not_shown() {
    use crate::askpass::{Ask, Kind};
    let (path, _) = numbered_file("ask", 3);
    let mut tile = Alone::file(&path, 100).unwrap();
    assert!(!tile.log.is_asking() && tile.log.question().is_none());

    let (ask, answers) = Ask::for_test("deploy@web1's password: ", Kind::Secret);
    tile.log.ask_for_test(ask);
    assert!(tile.log.is_asking());
    for c in "s3cr".chars() {
        tile.log.type_char(c);
    }
    tile.log.erase_char();
    tile.log.type_char('e');
    tile.log.type_char('t');
    let question = tile.log.question().unwrap();
    assert_eq!(question.prompt, "deploy@web1's password: ");
    assert_eq!(question.shown, "•••••", "five typed, none of them shown");

    tile.log.submit_answer();
    assert!(!tile.log.is_asking());
    assert_eq!(answers.recv().unwrap().as_deref(), Some("s3cet"));
    assert!(tile.on().title("x", usize::MAX).find("waiting").is_none());

    // A yes/no question is typed in the open; Esc gives up.
    let (ask, answers) = Ask::for_test("Continue connecting (yes/no)? ", Kind::Confirm);
    tile.log.ask_for_test(ask);
    for c in "ye".chars() {
        tile.log.type_char(c);
    }
    assert_eq!(tile.log.question().unwrap().shown, "ye");
    assert!(
        tile.on()
            .title("x", usize::MAX)
            .contains("waiting for your answer")
    );
    tile.log.cancel_answer();
    assert_eq!(answers.recv().unwrap(), None);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_reader_that_vanishes_without_a_word_says_so_in_the_title() {
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    let mut tile = Alone::over(Log::for_test(rx, None));
    tx.send(crate::tail::TailMsg::Line {
        offset: 0,
        text: "last words".into(),
    })
    .unwrap();
    drop(tx); // as when its thread panics
    tile.pump();
    let lines = tile.on().lines();
    assert_eq!(lines.end_seq() - lines.first_seq(), 1, "what came is kept");
    let title = tile.on().title("app.log", usize::MAX);
    assert!(title.contains("ended: stopped by a bug"), "{title}");
}

#[test]
fn a_reader_that_ended_properly_keeps_its_reason() {
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    let mut tile = Alone::over(Log::for_test(rx, Some(Status::Connected)));
    tx.send(crate::tail::TailMsg::Status(Status::Ended {
        why: "input closed".into(),
    }))
    .unwrap();
    drop(tx);
    tile.pump();
    assert!(
        tile.on()
            .title("stdin", usize::MAX)
            .contains("ended: input closed")
    );
}
