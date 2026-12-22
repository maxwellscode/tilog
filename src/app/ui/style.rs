//! The styles of what is selected or stands out: the active tab, the selected row of a list,
//! the frame of the selected tile, the follow / paused / history labels and a line being
//! resized.
//!
//! One rule for all of them: bold, with their own text color, and a background where there is
//! one, taken from the fixed 256-color palette (16 and up), which terminal themes don't change.
//! A color of the terminal's own sixteen (`cyan`, `green`, `darkgray`) is whatever the theme
//! makes of it, light on one and dark on the next; text on it can all but disappear. Each pair
//! with a background has a contrast of about 7:1 or more. The follow, paused and history labels
//! of a tile are the exception to bold: lowercase and normal weight, so they read a size
//! smaller than the tile's title (paused also has no background, so it is the quietest).
//! Without color (`NO_COLOR`) a background becomes reverse video and bold stays, so all of it
//! still stands out.

use ratatui::style::{Color, Modifier, Style};

/// `#000000` and `#ffffff`: the terminal's own black and white can be any shade of gray.
const BLACK: Color = Color::Indexed(16);
const WHITE: Color = Color::Indexed(231);

const fn bold(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
}

/// A tile's label: normal weight, even in the bold frame of the selected tile.
const fn label(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg).remove_modifier(Modifier::BOLD)
}

/// The tab that is open: black on bright teal (`#00afaf`).
pub(in crate::app) const ACTIVE_TAB: Style = bold(BLACK, Color::Indexed(37));

/// The selected row of a list (the `:` menu, the sources box, the log volume box): white on
/// dark gray (`#444444`).
pub(in crate::app) const SELECTED_ROW: Style = bold(WHITE, Color::Indexed(238));

/// A row about to be closed (the first `d` of `d d`): white on dark red (`#af0000`).
pub(in crate::app) const CLOSING_ROW: Style = bold(WHITE, Color::Indexed(124));

/// The frame of the selected tile: bright teal like the active tab, and bold.
pub(in crate::app) const SELECTED_FRAME: Style = Style::new()
    .fg(Color::Indexed(37))
    .add_modifier(Modifier::BOLD);

/// The view follows the newest line: black on green (`#00af00`).
pub(in crate::app) const FOLLOW: Style = label(BLACK, Color::Indexed(34));

/// The view stays where it is and new lines don't show: yellow text, not bold and no
/// background, so it is quieter than follow.
/// It turns bold off, as it sits in the selected tile's bold frame and would take that on.
pub(in crate::app) const PAUSED: Style = Style::new()
    .fg(Color::Yellow)
    .remove_modifier(Modifier::BOLD);

/// A line between two tiles under the mouse, or being dragged: blue (`#0087ff`), like the line
/// between two panels of an editor, and unlike the teal of a selected frame.
pub(in crate::app) const GRABBED_LINE: Style = Style::new()
    .fg(Color::Indexed(33))
    .add_modifier(Modifier::BOLD);

/// A marker's name on its line in the log, `#deploy`: black on teal, the teal of the marker in
/// the tab bar.
pub(in crate::app) const MARKER_LABEL: Style = bold(BLACK, Color::Indexed(37));

/// A window of older lines read from disk: white on dark magenta (`#870087`).
pub(in crate::app) const HISTORY: Style = label(WHITE, Color::Indexed(90));
