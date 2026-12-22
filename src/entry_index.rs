//! Where the matching entries of a file filter are: for each, the byte offset it starts at and
//! how many lines it has, and from that the display row it begins at.
//!
//! A filter over a big file can match millions of entries, so this is kept small: 8 bytes for
//! the offset and 2 for the number of lines, about 10 bytes an entry (it was 16 with the first
//! row stored in each). The first row of an entry is the sum of the lines before it; one sum is
//! kept for every `STRIDE` entries, so finding it adds up at most `STRIDE - 1` counts.

/// One running sum of rows is kept for every this many entries.
const STRIDE: usize = 64;

/// A count of lines that doesn't fit in `u16` is kept in `tall`, and this stands in for it.
const TALL: u16 = u16::MAX;

#[derive(Default)]
pub struct EntryIndex {
    offsets: Vec<u64>,
    lines: Vec<u16>,
    /// Entries of `TALL` lines or more: their index and their real count, in index order.
    tall: Vec<(u32, u32)>,
    /// The first row of entry `k * STRIDE`, for every `k`.
    strides: Vec<u64>,
    total_rows: u64,
}

impl EntryIndex {
    /// Adds the next entry: it starts at byte `offset` and has `lines` lines.
    pub fn push(&mut self, offset: u64, lines: u32) {
        let index = self.offsets.len();
        if index.is_multiple_of(STRIDE) {
            self.strides.push(self.total_rows);
        }
        self.offsets.push(offset);
        match u16::try_from(lines) {
            Ok(short) if short < TALL => self.lines.push(short),
            _ => {
                self.lines.push(TALL);
                let index = u32::try_from(index).expect("a filter keeps fewer than 4G entries");
                self.tall.push((index, lines));
            }
        }
        self.total_rows += u64::from(lines);
    }

    /// Takes the last entry away again.
    pub fn pop(&mut self) {
        let Some(index) = self.len().checked_sub(1) else {
            return;
        };
        self.total_rows -= self.rows_of(index);
        self.offsets.pop();
        if self.lines.pop() == Some(TALL) {
            self.tall.pop();
        }
        if index.is_multiple_of(STRIDE) {
            self.strides.pop();
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Gives back what the vectors reserved for growth. For when no more entries are coming
    /// for a while (the scan reached the end of the file).
    pub fn shrink(&mut self) {
        self.offsets.shrink_to_fit();
        self.lines.shrink_to_fit();
        self.tall.shrink_to_fit();
        self.strides.shrink_to_fit();
    }

    pub fn len(&self) -> usize {
        self.offsets.len()
    }

    /// All rows of all entries.
    pub fn total_rows(&self) -> u64 {
        self.total_rows
    }

    /// Where entry `index` starts in the file.
    pub fn offset(&self, index: usize) -> u64 {
        self.offsets[index]
    }

    /// How many rows (lines) entry `index` has.
    pub fn rows_of(&self, index: usize) -> u64 {
        match self.lines[index] {
            TALL => {
                let at = self.tall.partition_point(|&(i, _)| (i as usize) < index);
                u64::from(self.tall[at].1)
            }
            short => u64::from(short),
        }
    }

    /// The display row entry `index` begins at.
    pub fn first_row(&self, index: usize) -> u64 {
        let stride = index / STRIDE;
        (stride * STRIDE..index).fold(self.strides[stride], |row, i| row + self.rows_of(i))
    }

    /// How many entries begin at or before display row `row`. (The one that contains `row` is
    /// the one before that.)
    pub fn begun_by(&self, row: u64) -> usize {
        partition(self.len(), |index| self.first_row(index) <= row)
    }
}

/// The number of indexes in `0..count` for which `true_first` holds, given that it holds for a
/// first stretch of them and not after: a binary search, like `slice::partition_point`.
pub fn partition(count: usize, true_first: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        if true_first(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An index of entries with these line counts, at offsets 0, 100, 200, ...
    fn index_of(lines: &[u32]) -> EntryIndex {
        let mut index = EntryIndex::default();
        for (i, &count) in lines.iter().enumerate() {
            index.push(i as u64 * 100, count);
        }
        index
    }

    #[test]
    fn rows_add_up_across_strides() {
        // Entries of 1, 2, 3, 1, 2, 3, ... lines, over several strides.
        let lines: Vec<u32> = (0..500).map(|i| i % 3 + 1).collect();
        let index = index_of(&lines);
        let mut row = 0;
        for (i, &count) in lines.iter().enumerate() {
            assert_eq!(index.first_row(i), row, "entry {i}");
            assert_eq!(index.rows_of(i), u64::from(count));
            assert_eq!(index.offset(i), i as u64 * 100);
            row += u64::from(count);
        }
        assert_eq!(index.total_rows(), row);
        assert_eq!(index.len(), 500);
    }

    #[test]
    fn an_entry_too_tall_for_16_bits_keeps_its_count() {
        let index = index_of(&[1, 70_000, 2, 65_535, 1]);
        assert_eq!(index.rows_of(1), 70_000);
        assert_eq!(index.rows_of(3), 65_535);
        assert_eq!(index.first_row(2), 70_001);
        assert_eq!(index.first_row(4), 70_001 + 2 + 65_535);
    }

    #[test]
    fn finds_the_entry_of_a_row() {
        // Rows: entry 0 is row 0, entry 1 rows 1..4, entry 2 row 4.
        let index = index_of(&[1, 3, 1]);
        assert_eq!(index.begun_by(0), 1);
        assert_eq!(index.begun_by(1), 2);
        assert_eq!(index.begun_by(3), 2, "row 3 is inside entry 1");
        assert_eq!(index.begun_by(4), 3);
    }

    #[test]
    fn the_last_entry_can_be_taken_away() {
        let mut index = index_of(&[1; STRIDE]);
        index.push(1, 70_000);
        index.pop();
        index.push(2, 3);
        assert_eq!((index.len(), index.rows_of(STRIDE)), (STRIDE + 1, 3));
        assert_eq!(index.first_row(STRIDE), STRIDE as u64);
        assert_eq!(index.total_rows(), STRIDE as u64 + 3);
        for _ in 0..STRIDE + 2 {
            index.pop();
        }
        assert_eq!((index.len(), index.total_rows()), (0, 0));
    }

    #[test]
    fn clearing_starts_over() {
        let mut index = index_of(&[2, 2]);
        index.clear();
        assert_eq!((index.len(), index.total_rows()), (0, 0));
        index.push(7, 1);
        assert_eq!((index.first_row(0), index.offset(0)), (0, 7));
    }

    #[test]
    fn partition_is_a_binary_search() {
        assert_eq!(partition(0, |_| true), 0);
        assert_eq!(partition(10, |i| i < 4), 4);
        assert_eq!(partition(10, |_| true), 10);
    }
}
