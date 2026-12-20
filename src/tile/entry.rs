//! The entry a line belongs to: the line that starts it and the lines that continue it (a stack
//! trace), so that it can be copied whole, with a double click or `c`.

use std::ops::Range;

use crate::group::GroupRule;
use crate::lines::Lines;

use super::frozen::Bounded;
use super::{MAX_COPY_ROWS, Tile, printable};

/// Rows read per step while looking for where an entry starts or ends.
const CHUNK: usize = 256;
/// The most rows looked at on either side of the line: an entry is never longer.
const LIMIT: u64 = 10_000;

impl Tile {
    /// The rows of the entry that row `seq` is part of, by `rule`. A row that is not loaded is
    /// an entry of its own.
    pub fn entry_around(&self, seq: u64, rule: &GroupRule) -> Range<u64> {
        let lines = Bounded::of(&self.content, self.frozen_end);
        let (first, end) = (lines.first_seq(), lines.end_seq());
        if seq < first || seq >= end {
            return seq..seq + 1;
        }
        let label_cols = self.label_cols();
        let starts = |row: &String| rule.starts_entry(without_label(row, label_cols).as_bytes());

        // Up: the nearest row at or above `seq` that starts an entry.
        let floor = first.max(seq.saturating_sub(LIMIT));
        let (mut start, mut top) = (floor, seq + 1);
        while top > floor {
            let from = top.saturating_sub(CHUNK as u64).max(floor);
            let rows = lines.range(from, (top - from) as usize);
            if let Some(i) = rows.iter().rposition(starts) {
                start = from + i as u64;
                break;
            }
            top = from;
        }

        // Down: up to the next row that starts one.
        let ceiling = end.min(seq + 1 + LIMIT);
        let mut stop = seq + 1;
        while stop < ceiling {
            let rows = lines.range(stop, ((ceiling - stop) as usize).min(CHUNK));
            if rows.is_empty() {
                break;
            }
            if let Some(i) = rows.iter().position(starts) {
                stop += i as u64;
                break;
            }
            stop += rows.len() as u64;
        }
        start..stop
    }

    /// The text of `rows` in full, as in the log: never drawn short.
    pub fn full_text(&self, rows: Range<u64>) -> Vec<String> {
        let count = usize::try_from(rows.end.saturating_sub(rows.start)).unwrap_or(usize::MAX);
        Bounded::of(&self.content, self.frozen_end)
            .range(rows.start, count.min(MAX_COPY_ROWS))
            .iter()
            .map(|row| printable(row))
            .collect()
    }
}

/// A merged timeline's row without the source's name in front of it.
fn without_label(row: &str, label_cols: usize) -> &str {
    match row.char_indices().nth(label_cols) {
        Some((i, _)) => &row[i..],
        None if label_cols == 0 => row,
        None => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{Content, SourceContent};

    /// A main tile that has received `rows`.
    fn tile_with(rows: &[&str]) -> Tile {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut tile = Tile::new(Content::Source(SourceContent {
            path: None,
            live_capacity: 100,
            lines: crate::buffer::RingBuffer::new(100),
            rx,
            status: None,
            _guard: None,
            window: None,
            asking: None,
        }));
        for row in rows {
            let text = row.to_string();
            tx.send(crate::tail::TailMsg::Line { offset: 0, text })
                .unwrap();
        }
        tile.pump();
        tile
    }

    #[test]
    fn an_entry_is_its_line_and_the_lines_that_continue_it() {
        let tile = tile_with(&[
            "08:00:00 INFO start",
            "08:00:01 ERROR boom",
            "java.lang.IllegalStateException: no",
            "    at a.B.c(B.java:1)",
            "    at a.B.d(B.java:2)",
            "08:00:02 INFO next",
        ]);
        let first = tile.oldest_seq();
        let rule = GroupRule::Auto;
        let error = first + 1..first + 5;
        for seq in error.clone() {
            assert_eq!(tile.entry_around(seq, &rule), error, "from row {seq}");
        }
        assert_eq!(tile.entry_around(first, &rule), first..first + 1);
        assert_eq!(tile.entry_around(first + 5, &rule), first + 5..first + 6);
        assert_eq!(
            tile.entry_around(first + 3, &GroupRule::Off),
            first + 3..first + 4
        );
        assert_eq!(
            tile.full_text(error)[3],
            "    at a.B.d(B.java:2)".to_string()
        );
    }

    #[test]
    fn a_label_in_front_is_not_part_of_the_line() {
        assert_eq!(without_label("web1  at a.B", 6), "at a.B");
        assert_eq!(without_label("plain", 0), "plain");
        assert_eq!(without_label("ab", 6), "");
    }
}
