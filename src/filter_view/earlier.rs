//! The matches of a file that is gone from its path: it was rotated, or emptied.
//!
//! A filter keeps only where its matches are, and reads their text from the file. When another
//! file takes its place, that text can no longer be read, and an error found an hour ago would
//! vanish from the tile that is there to show it. So the scanner keeps the text of the newest
//! matches (`Recent`), up to a limit, and hands it over when the file goes (`Earlier`).

use std::collections::VecDeque;

/// The most text kept: of the newest matches of the file being read, and of the files before.
const KEPT_BYTES: usize = 1024 * 1024;

/// The most matches kept, however short they are.
const KEPT_ENTRIES: usize = 10_000;

/// A match and its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct EarlierEntry {
    /// Where it started in the file it was in.
    pub offset: u64,
    pub lines: Vec<String>,
}

/// On the scanner thread: the text of the newest matches. Every line of the log passes through
/// here before it is known whether its entry matches, so adding one is only a copy into a
/// buffer that is there already.
#[derive(Default)]
pub struct Recent {
    /// The lines of the entries one after the other, each with its `\n`, then those of the
    /// entry being read.
    text: Vec<u8>,
    /// For each entry where it starts in the file, and how many bytes of `text` it has.
    entries: VecDeque<(u64, usize)>,
    /// Where in `text` the entry being read begins.
    open: usize,
}

impl Recent {
    /// A line of the entry being read. (Of an endless entry the start is kept.)
    pub fn feed(&mut self, line: &[u8]) {
        if self.text.len() - self.open < KEPT_BYTES {
            self.text.extend_from_slice(line);
            self.text.push(b'\n');
        }
    }

    /// The entry being read matched: it started at byte `offset`.
    pub fn keep(&mut self, offset: u64) {
        self.entries
            .push_back((offset, self.text.len() - self.open));
        self.open = self.text.len();
        // Trimmed when it is twice as long as it may be, so bytes are rarely moved.
        if self.text.len() > 2 * KEPT_BYTES || self.entries.len() > 2 * KEPT_ENTRIES {
            self.trim();
        }
    }

    /// The entry being read did not match.
    pub fn discard(&mut self) {
        self.text.truncate(self.open);
    }

    /// The last entry kept is taken back.
    pub fn pop(&mut self) {
        if let Some((_, bytes)) = self.entries.pop_back() {
            self.open -= bytes;
            self.text.truncate(self.open);
        }
    }

    /// The last line of the last entry kept was only a part: this is the whole of it.
    pub fn complete_last(&mut self, line: &[u8]) {
        if let Some((_, bytes)) = self.entries.back_mut() {
            let start = self.open - *bytes;
            let entry = &self.text[start..self.open];
            let before = entry[..entry.len().saturating_sub(1)]
                .iter()
                .rposition(|&byte| byte == b'\n')
                .map_or(0, |at| at + 1);
            self.text.truncate(start + before);
            self.text.extend_from_slice(line);
            self.text.push(b'\n');
            self.open = self.text.len();
            *bytes = self.open - start;
        }
    }

    fn trim(&mut self) {
        let mut gone = 0;
        while (self.open - gone > KEPT_BYTES || self.entries.len() > KEPT_ENTRIES)
            && self.entries.len() > 1
            && let Some((_, bytes)) = self.entries.pop_front()
        {
            gone += bytes;
        }
        self.text.drain(..gone);
        self.open -= gone;
    }

    /// Hands over what is kept, and starts again with nothing.
    pub fn take(&mut self) -> Vec<EarlierEntry> {
        self.trim();
        let Self { text, entries, .. } = std::mem::take(self);
        let mut from = 0;
        entries
            .into_iter()
            .map(|(offset, bytes)| {
                let entry = &text[from..from + bytes];
                from += bytes;
                let lines = entry
                    .split_inclusive(|&byte| byte == b'\n')
                    .map(|line| crate::line::lossy(&line[..line.len() - 1]))
                    .collect();
                EarlierEntry { offset, lines }
            })
            .collect()
    }
}

/// In the view: the matches of the files before the one that is read now. Their rows come
/// before its rows, and keep the numbers they had, so a paused view stays where it is.
#[derive(Default)]
pub struct Earlier {
    /// Each match with the row it begins at.
    entries: VecDeque<(u64, EarlierEntry)>,
    /// One past their last row: where the rows of the file that is read now begin.
    end: u64,
}

impl Earlier {
    /// The file is gone. It had `count` matches in `rows` rows, of which `kept` (the newest)
    /// can still be shown. Returns how many matches there are fewer than before.
    pub fn file_gone(&mut self, count: usize, rows: u64, kept: Vec<EarlierEntry>) -> usize {
        let before = self.entries.len() + count;
        let kept_rows: u64 = kept.iter().map(|entry| entry.lines.len() as u64).sum();
        if kept.len() < count || kept_rows != rows {
            // The rows in between are lost, and the older ones go with them.
            self.entries.clear();
        }
        self.end += rows;
        let mut row = self.end - kept_rows;
        for entry in kept {
            let lines = entry.lines.len() as u64;
            self.entries.push_back((row, entry));
            row += lines;
        }
        // The same limits for all files together.
        let mut bytes: usize = self.entries.iter().map(|(_, entry)| bytes_of(entry)).sum();
        while (bytes > KEPT_BYTES || self.entries.len() > KEPT_ENTRIES)
            && self.entries.len() > 1
            && let Some((_, entry)) = self.entries.pop_front()
        {
            bytes -= bytes_of(&entry);
        }
        before - self.entries.len()
    }

    /// How many matches there are.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The first row there still is, or `end` if there is none.
    pub fn first(&self) -> u64 {
        self.entries.front().map_or(self.end, |(row, _)| *row)
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    /// Match `index`: the row it begins at, and the match.
    pub fn get(&self, index: usize) -> Option<(u64, &EarlierEntry)> {
        self.entries.get(index).map(|(row, entry)| (*row, entry))
    }

    /// The match that contains row `row`.
    pub fn index_of_row(&self, row: u64) -> Option<usize> {
        self.entries
            .partition_point(|(first, _)| *first <= row)
            .checked_sub(1)
    }

    /// Up to `count` lines from row `from` on.
    pub fn range(&self, from: u64, count: usize) -> Vec<String> {
        let Some(index) = self.index_of_row(from) else {
            return Vec::new();
        };
        let skip = usize::try_from(from - self.entries[index].0).unwrap_or(usize::MAX);
        self.entries
            .range(index..)
            .flat_map(|(_, entry)| &entry.lines)
            .skip(skip)
            .take(count)
            .cloned()
            .collect()
    }
}

fn bytes_of(entry: &EarlierEntry) -> usize {
    entry.lines.iter().map(|line| line.len() + 1).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(offset: u64, lines: &[&str]) -> EarlierEntry {
        EarlierEntry {
            offset,
            lines: lines.iter().map(|line| (*line).to_string()).collect(),
        }
    }

    #[test]
    fn only_what_matched_is_kept_and_the_last_can_be_taken_back() {
        let mut recent = Recent::default();
        recent.feed(b"ERROR a");
        recent.feed(b"  at x");
        recent.keep(10);
        recent.feed(b"INFO b");
        recent.discard();
        recent.feed(b"ERROR par");
        recent.keep(40);
        recent.pop();
        recent.feed(b"ERROR partial no more");
        recent.keep(40);
        let kept = [
            entry(10, &["ERROR a", "  at x"]),
            entry(40, &["ERROR partial no more"]),
        ];
        assert_eq!(recent.take(), kept);
        assert_eq!(recent.take(), [], "handed over");

        // The end of an entry that was cut off is put right.
        recent.feed(b"ERROR a");
        recent.feed(b"  at x.F");
        recent.keep(0);
        recent.complete_last(b"  at x.Foo");
        assert_eq!(recent.take(), [entry(0, &["ERROR a", "  at x.Foo"])]);
    }

    #[test]
    fn the_text_kept_is_bounded_and_the_newest_stays() {
        let mut recent = Recent::default();
        let long = vec![b'x'; 1000];
        for n in 0..10_000 {
            recent.feed(&long);
            recent.keep(n);
            assert!(recent.text.len() <= 2 * KEPT_BYTES + long.len() + 1);
        }
        let kept = recent.take();
        assert!((1000..1100).contains(&kept.len()), "{}", kept.len());
        assert_eq!(kept.last().unwrap().offset, 9_999);

        // Nor does one endless entry, or a flood of tiny ones.
        for _ in 0..10_000 {
            recent.feed(&long);
        }
        assert!(recent.text.len() <= KEPT_BYTES + long.len() + 1);
        recent.keep(0);
        for n in 0..50_000 {
            recent.feed(b"");
            recent.keep(n);
        }
        assert_eq!(recent.take().len(), KEPT_ENTRIES);
    }

    #[test]
    fn rows_keep_their_numbers_when_the_file_goes() {
        let mut earlier = Earlier::default();
        // All three matches of the first file (four rows) are kept.
        let first = vec![entry(0, &["a"]), entry(5, &["b", "b2"]), entry(9, &["c"])];
        assert_eq!(earlier.file_gone(3, 4, first), 0);
        assert_eq!((earlier.first(), earlier.end()), (0, 4));
        assert_eq!(earlier.range(2, 9), ["b2", "c"]);
        assert_eq!(earlier.index_of_row(2), Some(1));

        // The next file adds to them.
        assert_eq!(earlier.file_gone(1, 1, vec![entry(0, &["d"])]), 0);
        assert_eq!(earlier.range(0, 9), ["a", "b", "b2", "c", "d"]);

        // Of a file with more matches than were kept, the newest stay, at their own rows.
        assert_eq!(earlier.file_gone(100, 100, vec![entry(99, &["z"])]), 103);
        assert_eq!((earlier.first(), earlier.end()), (104, 105));
        assert_eq!(earlier.range(0, 9), Vec::<String>::new());
        assert_eq!(earlier.range(104, 9), ["z"]);
    }
}
