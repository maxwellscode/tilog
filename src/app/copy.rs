//! Copying a whole log entry, the line and the lines that belong to it (a stack trace): a
//! double click on a line, or `c` (`:copy`) for the entry that `n/N` or a jump marked. Unlike a
//! drag, it copies the lines in full, as in the log, even when they are drawn short.

use std::ops::Range;
use std::time::{Duration, Instant};

use super::App;
use crate::group::GroupRule;
use crate::select::{Point, Selection};

/// Two presses on the same line within this time are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

impl App {
    /// A press on line `seq` of tile `index`. The second press on that line in a short time
    /// copies its entry; returns whether it did.
    pub(super) fn press_on_line(&mut self, index: usize, seq: u64) -> bool {
        let now = Instant::now();
        let double = self.last_press.is_some_and(|(tile, line, when)| {
            tile == index && line == seq && now.duration_since(when) < DOUBLE_CLICK
        });
        self.last_press = (!double).then_some((index, seq, now));
        if double && let Some(rows) = self.entry_at(index, seq) {
            self.copy_rows(index, rows);
        }
        double
    }

    /// `c` and `:copy`: the line drawn marked in the selected tile, where `n/N`, `]` or a jump
    /// went, with the rest of its entry.
    pub(super) fn copy_marked(&mut self) {
        let index = self.target_index();
        match self.current_rows(index) {
            Some(rows) => {
                // A jump or a search marks just the line: the lines that belong to it go along.
                let rows = match self.entry_at(index, rows.start) {
                    Some(entry) if rows.end - rows.start <= 1 => entry,
                    _ => rows,
                };
                self.copy_rows(index, rows);
            }
            None => self.error("nothing to copy: step to a line with n/N, or double click one"),
        }
    }

    /// The rows drawn marked in tile `index`: the entry a filter's `n/N` or a jump went to, or
    /// else the line the search that is on went to.
    pub(super) fn current_rows(&self, index: usize) -> Option<Range<u64>> {
        let tile = self.tile_ref(index)?;
        tile.marked_rows().or_else(|| {
            self.active_highlight()?;
            tile.match_row().map(|row| row..row + 1)
        })
    }

    /// Copies `rows` of tile `index` in full, and shows them selected until the next key.
    fn copy_rows(&mut self, index: usize, rows: Range<u64>) {
        match self.rows_to_copy(index, rows) {
            Some((selection, text)) => {
                self.selection = Some(selection);
                self.copy_text(&text);
            }
            None => self.error("nothing to copy: the line is no longer in memory"),
        }
    }

    /// What copying `rows` of tile `index` shows selected, and the text it copies.
    pub(super) fn rows_to_copy(
        &self,
        index: usize,
        rows: Range<u64>,
    ) -> Option<(Selection, String)> {
        let lines: Vec<String> = self
            .tile_ref(index)?
            .full_text(rows.clone())
            .iter()
            .map(|line| line.trim_end().to_string())
            .collect();
        let last = rows.start + (lines.len() as u64).checked_sub(1)?;
        let selection = Selection {
            tile: index,
            anchor: Point {
                seq: rows.start,
                col: 0,
            },
            head: Point {
                seq: last,
                col: usize::MAX - 1,
            },
            dragged: true,
            whole: true,
        };
        Some((selection, lines.join("\n")))
    }

    /// The entry around line `seq` of tile `index`.
    pub(super) fn entry_at(&self, index: usize, seq: u64) -> Option<Range<u64>> {
        let rule = self.group_rule(index);
        Some(self.tile_ref(index)?.entry_around(seq, &rule))
    }

    /// How the lines of tile `index` are grouped into entries: by its source's rule.
    fn group_rule(&self, index: usize) -> GroupRule {
        let source = match self.tab.checked_sub(1) {
            Some(source) => self.sources.get(source),
            None => self.sources.get(index),
        };
        source
            .map(|source| source.group().clone())
            .unwrap_or_default()
    }
}
