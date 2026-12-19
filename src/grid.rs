//! How the overview divides the screen between the sources, and how the user changes that:
//! dragging the line between two rows of tiles or between two tiles of a row, or `+ - =`.
//!
//! Until something is changed the grid is the even one from `layout::grid`. A change keeps
//! the row heights and, per row, the tile widths as weights, so they still fit when the
//! terminal is resized. They belong to one number of sources: adding or closing one changes
//! the shape of the grid, and it starts even again. Plain geometry, like `split`.

use ratatui::layout::Rect;

use crate::layout;
use crate::split::{Border, distribute};

/// The smallest a tile gets: two border lines and one line of text, or a few characters.
const MIN_ROWS: u16 = 3;
const MIN_COLUMNS: u16 = 12;
/// How much `+` / `-` move: rows for the height, columns for the width.
const ROW_STEP: u16 = 2;
const COLUMN_STEP: u16 = 4;

/// The sizes of the overview's grid. The default, even grid stores nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grid {
    /// The number of tiles the sizes are for; for any other number the grid is even.
    count: usize,
    /// The height weight of each row of tiles.
    rows: Vec<u16>,
    /// The width weight of each tile, row by row.
    columns: Vec<Vec<u16>>,
}

/// How many tiles each row of a grid of `count` holds: as square as possible, the last row
/// shorter (the same shape as `layout::grid`).
fn shape(count: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let per_row = count.isqrt() + usize::from(count.isqrt().pow(2) < count);
    (0..count.div_ceil(per_row))
        .map(|row| (count - row * per_row).min(per_row))
        .collect()
}

impl Grid {
    /// Whether the user's sizes apply to a grid of `count` tiles.
    fn applies(&self, count: usize) -> bool {
        self.count == count && !self.rows.is_empty()
    }

    /// `=`: back to the even grid.
    pub fn even(&mut self) {
        *self = Self::default();
    }

    /// The rectangle of each of `count` tiles, row by row.
    pub fn tiles(&self, area: Rect, count: usize) -> Vec<Rect> {
        if !self.applies(count) {
            return layout::grid(area, count);
        }
        let heights = distribute(area.height, &self.rows, MIN_ROWS);
        let mut tiles = Vec::with_capacity(count);
        let mut y = area.y;
        for (height, weights) in heights.into_iter().zip(&self.columns) {
            let mut x = area.x;
            for width in distribute(area.width, weights, MIN_COLUMNS) {
                tiles.push(Rect::new(x, y, width, height));
                x += width;
            }
            y += height;
        }
        tiles
    }

    /// The tiles as they are now, grouped by row.
    fn rows_of(&self, area: Rect, count: usize) -> Vec<Vec<Rect>> {
        let mut tiles = self.tiles(area, count).into_iter();
        shape(count)
            .into_iter()
            .map(|in_row| tiles.by_ref().take(in_row).collect())
            .collect()
    }

    /// Takes the sizes shown now as the weights, so a change starts from what is on screen.
    fn hold(&mut self, area: Rect, count: usize) -> Vec<Vec<Rect>> {
        let rows = self.rows_of(area, count);
        self.count = count;
        self.rows = rows.iter().map(|row| row[0].height).collect();
        self.columns = rows
            .iter()
            .map(|row| row.iter().map(|tile| tile.width).collect())
            .collect();
        rows
    }

    /// Where each line can be grabbed: both frame lines that meet there.
    pub fn borders(&self, area: Rect, count: usize) -> Vec<(Border, Rect)> {
        let rows = self.rows_of(area, count);
        let mut borders = Vec::new();
        for (row, tiles) in rows.iter().enumerate() {
            let first = tiles[0];
            if row > 0 {
                let rect = Rect::new(area.x, first.y.saturating_sub(1), area.width, 2);
                borders.push((Border::Row(row - 1), rect));
            }
            for (index, tile) in tiles.iter().enumerate().skip(1) {
                let rect = Rect::new(tile.x.saturating_sub(1), first.y, 2, first.height);
                borders.push((
                    Border::Column {
                        row,
                        index: index - 1,
                    },
                    rect,
                ));
            }
        }
        borders
    }

    /// Where `border` is now: the row a `Row` line is on, the column of a `Column` line.
    pub fn position(&self, border: Border, area: Rect, count: usize) -> u16 {
        let rows = self.rows_of(area, count);
        match border {
            Border::Row(index) => rows.get(index + 1).map_or(area.y, |below| below[0].y),
            Border::Column { row, index } => rows
                .get(row)
                .and_then(|tiles| tiles.get(index + 1))
                .map_or(area.x, |right| right.x),
            Border::Main | Border::Filters(_) => 0,
        }
    }

    /// Moves `border` so that it sits at `to` (a row or a column, see `position`).
    pub fn drag(&mut self, border: Border, area: Rect, count: usize, to: u16) {
        let rows = self.hold(area, count);
        match border {
            Border::Row(index) if index + 1 < rows.len() => {
                let top = rows[index][0].y;
                move_line(&mut self.rows, index, to.saturating_sub(top), MIN_ROWS);
            }
            Border::Column { row, index } if index + 1 < rows.get(row).map_or(0, Vec::len) => {
                let left = rows[row][index].x;
                move_line(
                    &mut self.columns[row],
                    index,
                    to.saturating_sub(left),
                    MIN_COLUMNS,
                );
            }
            _ => {}
        }
    }

    /// A double click on `border`: the rows (for a `Row` line) or the tiles of that row (for a
    /// `Column` line) are even again.
    pub fn even_border(&mut self, border: Border) {
        match border {
            Border::Row(_) => self.rows.fill(1),
            Border::Column { row, .. } => {
                if let Some(columns) = self.columns.get_mut(row) {
                    columns.fill(1);
                }
            }
            Border::Main | Border::Filters(_) => {}
        }
    }

    /// `+` (`grow`) or `-` on tile `tile`: its row taller or shorter and the tile wider or
    /// narrower within its row, taking room from the others or giving it to them. Returns
    /// `false` if nothing could change.
    pub fn resize(&mut self, tile: usize, grow: bool, area: Rect, count: usize) -> bool {
        let shape = shape(count);
        let mut before = 0;
        let Some(row) = shape.iter().position(|&in_row| {
            before += in_row;
            tile < before
        }) else {
            return false;
        };
        let column = tile - (before - shape[row]);
        self.hold(area, count);
        let taller = shift(&mut self.rows, row, grow, ROW_STEP, MIN_ROWS);
        let wider = shift(
            &mut self.columns[row],
            column,
            grow,
            COLUMN_STEP,
            MIN_COLUMNS,
        );
        taller || wider
    }
}

/// Puts the line after share `index` at `at` from the start of that share: the two shares on
/// either side change, their sum stays.
fn move_line(sizes: &mut [u16], index: usize, at: u16, min: u16) {
    let both = sizes[index] + sizes[index + 1];
    if both < 2 * min {
        return;
    }
    let first = at.clamp(min, both - min);
    sizes[index] = first;
    sizes[index + 1] = both - first;
}

/// Grows (or shrinks) share `index` by up to `step`, one at a time from the biggest other share
/// (or to the smallest), never below `min`. Returns whether anything moved.
fn shift(sizes: &mut [u16], index: usize, grow: bool, step: u16, min: u16) -> bool {
    if sizes.len() < 2 {
        return false;
    }
    let mut moved = false;
    for _ in 0..step {
        let others = (0..sizes.len()).filter(|&i| i != index);
        let (from, to) = if grow {
            let Some(donor) = others.max_by_key(|&i| sizes[i]) else {
                break;
            };
            (donor, index)
        } else {
            let Some(taker) = others.min_by_key(|&i| sizes[i]) else {
                break;
            };
            (index, taker)
        };
        if sizes[from] <= min {
            break;
        }
        sizes[from] -= 1;
        sizes[to] += 1;
        moved = true;
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 1, 120, 40);

    #[test]
    fn the_shape_matches_the_even_grid() {
        assert_eq!(shape(0), Vec::<usize>::new());
        assert_eq!(shape(1), [1]);
        assert_eq!(shape(2), [2]);
        assert_eq!(shape(3), [2, 1]);
        assert_eq!(shape(4), [2, 2]);
        assert_eq!(shape(5), [3, 2]);
        assert_eq!(shape(9), [3, 3, 3]);
        for count in 0..12 {
            let rows: usize = shape(count).iter().sum();
            assert_eq!(rows, count);
            assert_eq!(layout::grid(AREA, count).len(), count);
        }
    }

    #[test]
    fn untouched_it_is_the_even_grid() {
        let grid = Grid::default();
        assert_eq!(grid.tiles(AREA, 3), layout::grid(AREA, 3));
        assert_eq!(grid.borders(AREA, 1), []);
        let borders: Vec<Border> = grid.borders(AREA, 3).iter().map(|(b, _)| *b).collect();
        assert_eq!(
            borders,
            [Border::Column { row: 0, index: 0 }, Border::Row(0)]
        );
    }

    #[test]
    fn dragging_moves_one_line_and_keeps_the_rest() {
        let mut grid = Grid::default();
        grid.drag(Border::Column { row: 0, index: 0 }, AREA, 4, 30);
        let tiles = grid.tiles(AREA, 4);
        assert_eq!((tiles[0].width, tiles[1].x, tiles[1].width), (30, 30, 90));
        assert_eq!(
            (tiles[2].width, tiles[3].width),
            (60, 60),
            "the other row stays"
        );
        assert_eq!(
            grid.position(Border::Column { row: 0, index: 0 }, AREA, 4),
            30
        );

        grid.drag(Border::Row(0), AREA, 4, 11);
        let tiles = grid.tiles(AREA, 4);
        assert_eq!((tiles[0].height, tiles[2].y, tiles[2].height), (10, 11, 30));
        assert_eq!(tiles[0].width, 30, "the widths stay");

        // Not past the smallest a tile may be.
        grid.drag(Border::Row(0), AREA, 4, 0);
        assert_eq!(grid.tiles(AREA, 4)[0].height, MIN_ROWS);
    }

    #[test]
    fn plus_grows_the_tile_both_ways_and_equals_evens_out() {
        let mut grid = Grid::default();
        assert!(grid.resize(0, true, AREA, 4));
        let tiles = grid.tiles(AREA, 4);
        assert_eq!((tiles[0].width, tiles[0].height), (64, 22));
        assert_eq!(tiles[1].width, 56);
        assert!(grid.resize(0, false, AREA, 4));
        assert_eq!(grid.tiles(AREA, 4)[0].width, 60);

        // The single tile of the last row only gets taller.
        assert!(grid.resize(2, true, AREA, 3));
        let tiles = grid.tiles(AREA, 3);
        assert_eq!((tiles[2].width, tiles[2].height), (120, 22));

        assert!(
            !Grid::default().resize(0, true, AREA, 1),
            "one tile has no room to take"
        );
        grid.even();
        assert_eq!(grid.tiles(AREA, 4), layout::grid(AREA, 4));
    }

    #[test]
    fn another_number_of_sources_starts_even() {
        let mut grid = Grid::default();
        grid.drag(Border::Column { row: 0, index: 0 }, AREA, 2, 30);
        assert_eq!(grid.tiles(AREA, 2)[0].width, 30);
        assert_eq!(grid.tiles(AREA, 3), layout::grid(AREA, 3));
    }

    #[test]
    fn a_double_click_evens_that_line() {
        let mut grid = Grid::default();
        grid.drag(Border::Column { row: 0, index: 0 }, AREA, 4, 30);
        grid.drag(Border::Row(0), AREA, 4, 11);
        grid.even_border(Border::Column { row: 0, index: 0 });
        let tiles = grid.tiles(AREA, 4);
        assert_eq!(tiles[0].width, 60);
        assert_eq!(tiles[0].height, 10, "the rows stay");
    }
}
