//! The markers in the log: the line where a marker is (the first one at or after its time)
//! carries its name, `#deploy`, at the right edge, so the phases of a rollout show while
//! scrolling.
//!
//! The scroll bar has a `#` where each of those lines is: how far back the deploy was, and
//! whether what is on screen came before or after it.

use super::style;
use crate::app::App;
use crate::tile::TileRef;
use crate::timestamp;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

impl App {
    /// The markers that have a line in the tile, each with that row. `offset_ms` is the clock
    /// offset of its source.
    pub(super) fn marker_rows(&self, tile: TileRef, offset_ms: i64) -> Vec<(&str, u64)> {
        if self.markers.is_empty() {
            return Vec::new();
        }
        let moments = self.markers.iter();
        let moments = moments.map(|marker| marker.at.in_clock_of(offset_ms));
        let rows = tile.rows_at(moments, timestamp::now_ms());
        let names = self.markers.iter().map(|marker| marker.name.as_str());
        names
            .zip(rows)
            .filter_map(|(name, row)| Some((name, row?)))
            .collect()
    }
}

/// What the line of row `seq` is labelled with: `#deploy`, or every marker that is there.
pub(super) fn label_at(markers: &[(&str, u64)], seq: u64) -> Option<String> {
    let here = markers.iter().filter(|(_, row)| *row == seq);
    let names: Vec<String> = here.map(|(name, _)| format!("#{name}")).collect();
    (!names.is_empty()).then(|| names.join(" "))
}

/// `line` with `label` at its right edge, `width` columns in all: the text under the label is
/// cut, the rest is kept.
pub(super) fn with_label(
    mut line: Line<'static>,
    label: &str,
    width: usize,
    no_color: bool,
) -> Line<'static> {
    let label = format!(" {label} ");
    let label_width = label.chars().count();
    let room = width.saturating_sub(label_width);
    let mut used = 0;
    let mut kept = Vec::new();
    for mut span in line.spans.drain(..) {
        let length = span.content.chars().count();
        if used + length <= room {
            used += length;
            kept.push(span);
        } else {
            let cut: String = span.content.chars().take(room - used).collect();
            used += cut.chars().count();
            span.content = cut.into();
            kept.push(span);
            break;
        }
    }
    kept.push(Span::raw(" ".repeat(room - used)));
    let style = if no_color {
        Style::new().reversed()
    } else {
        style::MARKER_LABEL
    };
    kept.push(Span::styled(
        label.chars().take(width).collect::<String>(),
        style,
    ));
    line.spans = kept;
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn the_label_sits_at_the_right_edge_over_what_was_there() {
        let short = with_label(Line::from("10:05 INFO ok"), "#deploy", 30, false);
        // 13 columns of text, 8 of space, and ` #deploy ` (9).
        assert_eq!(
            text(&short),
            format!("10:05 INFO ok{} #deploy ", " ".repeat(8))
        );
        assert_eq!(text(&short).chars().count(), 30);
        let long = Line::from(vec![Span::raw("10:05 INFO "), Span::raw("x".repeat(40))]);
        let long = with_label(long, "#deploy", 30, false);
        assert_eq!(
            text(&long),
            format!("10:05 INFO {} #deploy ", "x".repeat(10))
        );
        assert_eq!(long.spans.last().unwrap().style, style::MARKER_LABEL);
    }
}
