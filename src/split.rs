//! How a source tab is divided between its main tile (left) and its filter tiles (stacked on
//! the right), and how the user changes that: dragging the line between two tiles, or `+ - =`.
//!
//! Sizes are kept as proportions, a percentage for the main column and a weight per filter,
//! so they still fit when the terminal is resized. Everything here is plain geometry: no
//! drawing and no app state, so it is easy to test.

use ratatui::layout::Rect;
use std::cmp::Reverse;

/// The main column's share of the width until the user changes it, in percent.
pub const DEFAULT_MAIN: u16 = 45;
/// Neither side of the tab can be squeezed below this share of the width.
const MIN_MAIN: u16 = 15;
const MAX_MAIN: u16 = 85;
/// How much `+` / `-` change the main column, in percent.
const MAIN_STEP: u16 = 5;
/// The smallest a filter tile gets: its two border lines and one line of text.
pub const MIN_ROWS: u16 = 3;
/// How many rows `+` / `-` move to or from a filter tile.
const ROW_STEP: u16 = 2;

/// A line between two tiles, which the mouse can drag: in a source tab (`Main`, `Filters`) or
/// on the overview (`Row`, `Column`, see `grid`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Border {
    /// The vertical line between the main tile and the filter column.
    Main,
    /// The line between filter tile `n` and filter tile `n + 1` (counted among the filters).
    Filters(usize),
    /// On the overview, the line between row of tiles `n` and row `n + 1`.
    Row(usize),
    /// On the overview, the line between tile `index` and tile `index + 1` of row `row`.
    Column { row: usize, index: usize },
}

impl Border {
    /// Whether the line runs across the screen, so that it moves up and down.
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Filters(_) | Self::Row(_))
    }
}

/// The sizes of one source tab. The default, even split stores nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Split {
    /// The main column's share of the width in percent, if the user changed it.
    main: Option<u16>,
    /// One weight per filter tile, or none while they are all the same size.
    weights: Vec<u16>,
}

impl Split {
    /// Rebuilt from a saved session. Missing weights make the filters even.
    pub fn from_saved(main: Option<u16>, weights: &[Option<u16>]) -> Self {
        let weights = if weights.iter().all(Option::is_some) {
            weights
                .iter()
                .map(|weight| weight.unwrap_or(1).max(1))
                .collect()
        } else {
            Vec::new()
        };
        Self {
            main: main.map(|percent| percent.clamp(MIN_MAIN, MAX_MAIN)),
            weights,
        }
    }

    /// The main column's share for a session file: `None` while it is the default.
    pub fn saved_main(&self) -> Option<u16> {
        self.main
    }

    /// Filter `index`'s weight for a session file: `None` while the filters are even.
    pub fn saved_weight(&self, index: usize) -> Option<u16> {
        self.weights.get(index).copied()
    }

    pub fn main_percent(&self) -> u16 {
        self.main.unwrap_or(DEFAULT_MAIN)
    }

    /// A filter tile was added at the end. It gets an average share.
    pub fn added(&mut self) {
        if !self.weights.is_empty() {
            let mean =
                self.weights.iter().map(|&w| u32::from(w)).sum::<u32>() / self.weights.len() as u32;
            self.weights
                .push(u16::try_from(mean).unwrap_or(u16::MAX).max(1));
        }
    }

    /// Filter tile `index` was closed: the others share its room.
    pub fn removed(&mut self, index: usize) {
        if index < self.weights.len() {
            self.weights.remove(index);
        }
    }

    /// Filter tiles `a` and `b` changed places: their sizes go with them.
    pub fn swapped(&mut self, a: usize, b: usize) {
        if a < self.weights.len() && b < self.weights.len() {
            self.weights.swap(a, b);
        }
    }

    /// Every filter tile was closed.
    pub fn cleared(&mut self) {
        self.weights.clear();
    }

    /// `=`: back to the default width and even filters.
    pub fn even(&mut self) {
        *self = Self::default();
    }

    /// A double click on `border`: just that border goes back to the default.
    pub fn even_border(&mut self, border: Border) {
        match border {
            Border::Main => self.main = None,
            Border::Filters(_) => self.weights.clear(),
            Border::Row(_) | Border::Column { .. } => {}
        }
    }

    /// The weight of each of `count` filters.
    fn weights(&self, count: usize) -> Vec<u16> {
        if self.weights.len() == count {
            self.weights.clone()
        } else {
            vec![1; count]
        }
    }

    /// The rectangle of each of `tile_count` tiles: the main tile first, then the filters
    /// from the top. Until the first filter exists, the main tile gets the whole area.
    pub fn tiles(&self, area: Rect, tile_count: usize) -> Vec<Rect> {
        if tile_count <= 1 {
            return vec![area];
        }
        let (left, right) = self.columns(area);
        let rows = distribute(right.height, &self.weights(tile_count - 1), MIN_ROWS);
        let mut tiles = Vec::with_capacity(tile_count);
        tiles.push(left);
        let mut y = right.y;
        for height in rows {
            tiles.push(Rect { y, height, ..right });
            y += height;
        }
        tiles
    }

    fn columns(&self, area: Rect) -> (Rect, Rect) {
        let width = u16::try_from(u32::from(area.width) * u32::from(self.main_percent()) / 100)
            .unwrap_or(0);
        let left = Rect { width, ..area };
        let right = Rect {
            x: area.x + width,
            width: area.width - width,
            ..area
        };
        (left, right)
    }

    /// Where each border can be grabbed: both lines that meet there (each tile draws its own
    /// frame), so a grab one cell off still works.
    pub fn borders(&self, area: Rect, tile_count: usize) -> Vec<(Border, Rect)> {
        let tiles = self.tiles(area, tile_count);
        if tiles.len() < 2 {
            return Vec::new();
        }
        let right = tiles[1];
        let mut borders = vec![(
            Border::Main,
            Rect::new(right.x.saturating_sub(1), area.y, 2, area.height),
        )];
        for (index, pair) in tiles[1..].windows(2).enumerate() {
            let y = pair[1].y.saturating_sub(1);
            borders.push((
                Border::Filters(index),
                Rect::new(right.x, y, right.width, 2),
            ));
        }
        borders
    }

    /// Where `border` is now, along the axis it moves on: a column for the main border, a row
    /// for the others. A drag remembers how far from it the mouse grabbed.
    pub fn position(&self, border: Border, area: Rect, tile_count: usize) -> u16 {
        let tiles = self.tiles(area, tile_count);
        match border {
            Border::Main => tiles.get(1).map_or(area.x, |right| right.x),
            Border::Filters(index) => tiles.get(index + 2).map_or(area.y, |below| below.y),
            Border::Row(_) | Border::Column { .. } => 0,
        }
    }

    /// Moves `border` so that it sits at `to` (a column or a row, see `position`).
    pub fn drag(&mut self, border: Border, area: Rect, tile_count: usize, to: u16) {
        match border {
            Border::Main => {
                if area.width == 0 {
                    return;
                }
                let width = u32::from(to.saturating_sub(area.x));
                let width_total = u32::from(area.width);
                let percent = (width * 100 + width_total / 2) / width_total;
                let percent = u16::try_from(percent).unwrap_or(MAX_MAIN);
                self.main = Some(percent.clamp(MIN_MAIN, MAX_MAIN));
            }
            Border::Filters(index) => {
                let tiles = self.tiles(area, tile_count);
                let (Some(upper), Some(_)) = (tiles.get(index + 1), tiles.get(index + 2)) else {
                    return;
                };
                let mut rows: Vec<u16> = tiles[1..].iter().map(|tile| tile.height).collect();
                let both = rows[index] + rows[index + 1];
                if both < 2 * MIN_ROWS {
                    return;
                }
                let upper_rows = to.saturating_sub(upper.y).clamp(MIN_ROWS, both - MIN_ROWS);
                rows[index] = upper_rows;
                rows[index + 1] = both - upper_rows;
                // The rows themselves become the weights: they reproduce this layout exactly.
                self.weights = rows;
            }
            Border::Row(_) | Border::Column { .. } => {}
        }
    }

    /// `+` (`grow`) or `-` on tile `tile` of a tab with `tile_count` tiles: the main tile gets
    /// wider or narrower, a filter tile taller or shorter. Returns `false` if nothing could
    /// change (no other tile to take room from, or a limit was reached).
    pub fn resize(&mut self, tile: usize, grow: bool, area: Rect, tile_count: usize) -> bool {
        if tile_count < 2 {
            return false;
        }
        if tile == 0 {
            let before = self.main_percent();
            let after = if grow {
                before + MAIN_STEP
            } else {
                before.saturating_sub(MAIN_STEP)
            }
            .clamp(MIN_MAIN, MAX_MAIN);
            self.main = Some(after);
            return after != before;
        }

        let filter = tile - 1;
        let tiles = self.tiles(area, tile_count);
        let mut rows: Vec<u16> = tiles[1..].iter().map(|tile| tile.height).collect();
        if filter >= rows.len() || rows.len() < 2 {
            return false;
        }
        let mut moved = false;
        for _ in 0..ROW_STEP {
            // Growing takes a row from the biggest other filter, shrinking gives one to the
            // smallest, so the others stay as even as they can.
            let others = (0..rows.len()).filter(|&i| i != filter);
            if grow {
                let Some(donor) = others.max_by_key(|&i| (rows[i], Reverse(i))) else {
                    break;
                };
                if rows[donor] <= MIN_ROWS {
                    break;
                }
                rows[donor] -= 1;
                rows[filter] += 1;
            } else {
                let Some(taker) = others.min_by_key(|&i| (rows[i], i)) else {
                    break;
                };
                if rows[filter] <= MIN_ROWS {
                    break;
                }
                rows[filter] -= 1;
                rows[taker] += 1;
            }
            moved = true;
        }
        if moved {
            self.weights = rows;
        }
        moved
    }
}

/// Splits `total` rows by `weights`, every share at least `min` rows when there is room for
/// that. Rows left over by rounding go to the largest remainders, so weights that are row
/// counts adding up to `total` come back unchanged.
pub fn distribute(total: u16, weights: &[u16], min: u16) -> Vec<u16> {
    if weights.is_empty() {
        return Vec::new();
    }
    let count = weights.len();
    let total = u64::from(total);
    let min = u64::from(min).min(total / count as u64);
    let weights: Vec<u64> = weights.iter().map(|&w| u64::from(w.max(1))).collect();
    let sum: u64 = weights.iter().sum();

    let mut rows: Vec<u64> = weights.iter().map(|w| total * w / sum).collect();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&i| (Reverse(total * weights[i] % sum), i));
    let left = total - rows.iter().sum::<u64>();
    for &i in order.iter().take(usize::try_from(left).unwrap_or(0)) {
        rows[i] += 1;
    }

    // A tile below the minimum takes rows from the biggest one.
    while let Some(small) = rows.iter().position(|&r| r < min) {
        let Some(big) = (0..count).max_by_key(|&i| (rows[i], Reverse(i))) else {
            break;
        };
        if rows[big] <= min {
            break;
        }
        rows[big] -= 1;
        rows[small] += 1;
    }
    rows.into_iter()
        .map(|r| u16::try_from(r).unwrap_or(u16::MAX))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 100, 40);

    fn heights(split: &Split, count: usize) -> Vec<u16> {
        split.tiles(AREA, count)[1..]
            .iter()
            .map(|tile| tile.height)
            .collect()
    }

    #[test]
    fn the_default_is_45_percent_and_even_filters() {
        let split = Split::default();
        assert_eq!(split.tiles(AREA, 1), [AREA]);

        let tiles = split.tiles(AREA, 3);
        assert_eq!(tiles.len(), 3);
        assert_eq!(tiles[0].width, 45);
        assert_eq!(tiles[1].x, 45);
        assert_eq!((tiles[1].height, tiles[2].height), (20, 20));
        assert_eq!(tiles[2].y, 20);
    }

    #[test]
    fn distribute_keeps_the_total_the_minimum_and_exact_row_counts() {
        assert_eq!(distribute(40, &[1, 1, 1], 3), [14, 13, 13]);
        assert_eq!(distribute(40, &[30, 10], 3), [30, 10]);
        assert_eq!(distribute(40, &[100, 1, 1], 3), [34, 3, 3]);
        // Not even room for the minimum: as fair as it gets.
        assert_eq!(distribute(4, &[1, 1, 1], 3), [2, 1, 1]);
        assert!(distribute(10, &[], 3).is_empty());
    }

    #[test]
    fn dragging_a_filter_border_moves_rows_between_its_two_neighbours() {
        let mut split = Split::default();
        // Three filters of 14, 13, 13 rows; the line under the first one moves down by 6.
        let at = split.position(Border::Filters(0), AREA, 4);
        assert_eq!(at, 14);
        split.drag(Border::Filters(0), AREA, 4, at + 6);
        assert_eq!(heights(&split, 4), [20, 7, 13]);

        // It can't squeeze the tile below under the minimum.
        split.drag(Border::Filters(0), AREA, 4, 39);
        assert_eq!(heights(&split, 4), [24, 3, 13]);
    }

    #[test]
    fn dragging_the_main_border_sets_the_width_within_limits() {
        let mut split = Split::default();
        assert_eq!(split.position(Border::Main, AREA, 2), 45);
        split.drag(Border::Main, AREA, 2, 60);
        assert_eq!(split.tiles(AREA, 2)[0].width, 60);
        split.drag(Border::Main, AREA, 2, 2);
        assert_eq!(split.main_percent(), 15);
        split.drag(Border::Main, AREA, 2, 99);
        assert_eq!(split.main_percent(), 85);
    }

    #[test]
    fn plus_and_minus_trade_rows_and_equals_resets() {
        let mut split = Split::default();
        assert!(split.resize(2, true, AREA, 4)); // the second filter grows
        assert_eq!(heights(&split, 4), [12, 15, 13]); // a tie gives from the upper one
        assert!(split.resize(2, false, AREA, 4));
        assert_eq!(heights(&split, 4).iter().sum::<u16>(), 40);

        assert!(split.resize(0, true, AREA, 4));
        assert_eq!(split.main_percent(), 50);

        // A single filter has no one to trade with.
        assert!(!Split::default().resize(1, true, AREA, 2));

        split.even();
        assert_eq!(split, Split::default());
    }

    #[test]
    fn filters_coming_and_going_keep_the_others_sizes() {
        let mut split = Split::default();
        split.drag(Border::Filters(0), AREA, 3, 30);
        assert_eq!(heights(&split, 3), [30, 10]);

        split.added(); // a new filter gets the average weight
        assert_eq!(heights(&split, 4), [20, 7, 13]);
        split.removed(2); // the new one closes again
        assert_eq!(heights(&split, 3), [30, 10]);
        split.cleared();
        assert_eq!(heights(&split, 2), [40]);
    }

    #[test]
    fn borders_are_where_the_tiles_meet() {
        let split = Split::default();
        assert!(split.borders(AREA, 1).is_empty());
        let borders = split.borders(AREA, 3);
        assert_eq!(borders[0], (Border::Main, Rect::new(44, 0, 2, 40)));
        assert_eq!(borders[1], (Border::Filters(0), Rect::new(45, 19, 55, 2)));
    }

    #[test]
    fn saved_sizes_round_trip_and_partial_weights_mean_even() {
        let mut split = Split::default();
        split.drag(Border::Filters(0), AREA, 3, 30);
        split.drag(Border::Main, AREA, 3, 60);
        let weights = [split.saved_weight(0), split.saved_weight(1)];
        assert_eq!(Split::from_saved(split.saved_main(), &weights), split);

        assert_eq!(Split::from_saved(None, &[Some(3), None]), Split::default());
        assert_eq!(Split::default().saved_weight(0), None);
    }
}
