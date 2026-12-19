//! Tiles fed by a command: stream filters, questions, and readers that end.

use super::*;

#[test]
fn long_error_messages_are_cut_for_the_title() {
    assert_eq!(shorten("exit 1", 44), "exit 1");
    let long = "exit 255: ssh: Could not resolve hostname prod-1: nodename nor servname provided";
    let short = shorten(long, MAX_WHY);
    assert_eq!(short.chars().count(), MAX_WHY);
    assert!(short.starts_with("exit 255: ssh: Could not resolve") && short.ends_with('…'));
}

#[test]
fn a_stream_filter_knows_where_its_entries_are_in_the_source() {
    // A stream's main tile holds lines 1000.. (older ones were evicted); the filter is made
    // from them and then fed more.
    let backfill: Vec<String> = (0..6)
        .map(|i| {
            if i % 3 == 0 {
                format!("hit {i}")
            } else {
                format!("other {i}")
            }
        })
        .collect();
    let filter = Filter::new(None, "hit", false, false).unwrap();
    let mut tile = Tile::stream_filtered(filter, GroupRule::Off, &backfill, 1000, 0);
    tile.feed(&["other 6".to_string(), "hit 7".to_string()]);
    tile.pump(); // the last entry is released when nothing follows it
    std::thread::sleep(Duration::from_millis(200));
    tile.pump();
    tile.visible(10);

    let first = tile.step_match(true, 10).unwrap();
    assert_eq!((first.at, first.rows, first.index), (Link::Seq(1000), 1, 0));
    let second = tile.step_match(true, 10).unwrap();
    assert_eq!(second.at, Link::Seq(1003));
    let third = tile.step_match(true, 10).unwrap();
    assert_eq!(
        third.at,
        Link::Seq(1007),
        "fed after the backfill, numbered on from it"
    );
    assert_eq!(third.total, 3);
    assert!(tile.step_match(true, 10).unwrap().wrapped);
    assert!(tile.title("").contains("1/3"));
}

#[test]
fn the_main_tile_of_a_stream_shows_a_seq_and_says_when_it_is_gone() {
    let mut source = Tile::stream(
        match crate::spec::SourceSpec::parse("cmd:true").unwrap() {
            crate::spec::SourceSpec::Command(command) => command,
            _ => unreachable!(),
        },
        1000,
    );
    // Nothing is held yet: a line that is not there can't be shown.
    assert!(!source.show_link(Link::Seq(5), 1, 10));
    assert!(
        !source.show_link(Link::Offset(0), 1, 10),
        "a command has no file to read"
    );
}

#[test]
fn a_question_is_answered_by_typing_and_a_secret_is_not_shown() {
    use crate::askpass::{Ask, Kind};
    let (path, _) = numbered_file("ask", 3);
    let mut tile = Tile::source(&path, 100).unwrap();
    assert!(!tile.is_asking() && tile.question().is_none());

    let (ask, answers) = Ask::for_test("deploy@web1's password: ", Kind::Secret);
    tile.ask_for_test(ask);
    assert!(tile.is_asking());
    for c in "s3cr".chars() {
        tile.type_char(c);
    }
    tile.erase_char();
    tile.type_char('e');
    tile.type_char('t');
    let question = tile.question().unwrap();
    assert_eq!(question.prompt, "deploy@web1's password: ");
    assert_eq!(question.shown, "•••••", "five typed, none of them shown");

    tile.submit_answer();
    assert!(!tile.is_asking());
    assert_eq!(answers.recv().unwrap().as_deref(), Some("s3cet"));
    assert!(tile.title("x").find("waiting").is_none());

    // A yes/no question is typed in the open; Esc gives up.
    let (ask, answers) = Ask::for_test("Continue connecting (yes/no)? ", Kind::Confirm);
    tile.ask_for_test(ask);
    for c in "ye".chars() {
        tile.type_char(c);
    }
    assert_eq!(tile.question().unwrap().shown, "ye");
    assert!(tile.title("x").contains("waiting for your answer"));
    tile.cancel_answer();
    assert_eq!(answers.recv().unwrap(), None);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_reader_that_vanishes_without_a_word_says_so_in_the_title() {
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    let mut tile = tile_fed_by(rx, None);
    tx.send(crate::tail::TailMsg::Line {
        offset: 0,
        text: "last words".into(),
    })
    .unwrap();
    drop(tx); // as when its thread panics
    tile.pump();
    let lines = tile.content.lines();
    assert_eq!(lines.end_seq() - lines.first_seq(), 1, "what came is kept");
    let title = tile.title("app.log");
    assert!(title.contains("ended: stopped by a bug"), "{title}");
}

#[test]
fn a_reader_that_ended_properly_keeps_its_reason() {
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    let mut tile = tile_fed_by(rx, Some(Status::Connected));
    tx.send(crate::tail::TailMsg::Status(Status::Ended {
        why: "input closed".into(),
    }))
    .unwrap();
    drop(tx);
    tile.pump();
    assert!(tile.title("stdin").contains("ended: input closed"));
}
