//! The clock offset of a source in its tile's title: a label beside `follow`, as it changes what
//! the times below mean. The merged timeline's says how many of its tabs have one, and which
//! when it is clicked: the triangle says so, pointing at the count, or down when
//! the list is open.

use super::text::ellipsize_end;
use crate::app::App;
use crate::number;
use crate::source::Source;
use crate::tile::TileRef;
use ratatui::layout::{Position, Rect};

/// Columns of a title besides the name and the labels: the corners, spaces, the number on the
/// overview and some border between them.
const TITLE_EXTRAS: usize = 10;
/// A label has this many columns, however long the name is.
const LABEL_MIN: usize = 12;

/// Whether the view follows the newest line, as the label at the right end of the title.
pub(super) fn mode_text(tile: TileRef) -> &'static str {
    if tile.is_history_view() {
        " history "
    } else if tile.is_following() {
        " follow "
    } else {
        " paused "
    }
}

impl App {
    /// The label of the tile drawn at `index`, `area.width` columns wide: ` offset -1h `, for
    /// the merged timeline ` ▸ 2 offsets ` or ` ▾ 2: offset -1h, 3: offset -2h `. A filter tile has
    /// none: it is beside the main tile, which does.
    pub(super) fn offset_label(&self, index: usize, tile: TileRef, area: Rect) -> Option<String> {
        if self.tab > 0 && index > 0 {
            return None;
        }
        let source = self.source_of(index)?;
        if !source.is_merged() {
            return source.offset_label().map(|label| format!(" {label} "));
        }
        // The list may be long: it leaves the name its room.
        let label = self.member_offsets(source)?;
        let name = self.title_of(source).chars().count();
        let room =
            usize::from(area.width).saturating_sub(name + TITLE_EXTRAS + mode_text(tile).len());
        Some(format!(" {} ", ellipsize_end(&label, room.max(LABEL_MIN))))
    }

    fn member_offsets(&self, timeline: &Source) -> Option<String> {
        let labels: Vec<String> = self
            .member_tabs(timeline)
            .into_iter()
            .filter_map(|tab| {
                let label = self.sources[tab - 1].offset_label()?;
                Some(format!("{tab}: {label}"))
            })
            .collect();
        match labels.len() {
            0 => None,
            _ if self.offsets_listed => Some(format!("▾ {}", labels.join(", "))),
            count => {
                let count = number::count(count as u64, "offset", "offsets");
                Some(format!("▸ {count}"))
            }
        }
    }

    /// The tile whose label a click at `position` switches between the count and the list: the
    /// merged timeline's.
    pub(in crate::app) fn offsets_at(&self, position: Position, tiles: &[Rect]) -> Option<usize> {
        let index = tiles.iter().position(|area| area.contains(position))?;
        let area = tiles[index];
        if position.y != area.y || !self.source_of(index)?.is_merged() {
            return None;
        }
        let tile = self.tile_ref(index)?;
        let label = self.offset_label(index, tile, area)?;
        // From the right: the corner, the mode, a column of border, the label.
        let end = area.right().checked_sub(2 + mode_text(tile).len() as u16)?;
        let start = end.saturating_sub(label.chars().count() as u16);
        (start..end).contains(&position.x).then_some(index)
    }
}
