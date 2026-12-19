//! The styles of what is selected or stands out: the active tab, the selected row of a list,
//! the frame of the selected tile, and the FOLLOW / PAUSED / HISTORY labels.
//!
//! One rule for all of them: bold, with their own text color *and* background, taken from the
//! fixed 256-color palette (16 and up), which terminal themes don't change. A color of the
//! terminal's own sixteen (`cyan`, `green`, `darkgray`) is whatever the theme makes of it, light
//! on one and dark on the next; text on it can all but disappear. Each pair here has a contrast
//! of about 7:1 or more. Without color (`NO_COLOR`) a background becomes reverse video and bold
//! stays, so all of it still stands out.

use ratatui::style::{Color, Modifier, Style};

/// `#000000` and `#ffffff`: the terminal's own black and white can be any shade of gray.
const BLACK: Color = Color::Indexed(16);
const WHITE: Color = Color::Indexed(231);

const fn bold(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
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

/// The view follows the newest line: white on dark green (`#005f00`).
pub(in crate::app) const FOLLOW: Style = bold(WHITE, Color::Indexed(22));

/// The view stays where it is and new lines don't show: black on amber (`#d7af00`), as easy to
/// spot as FOLLOW, because it is the one to notice.
pub(in crate::app) const PAUSED: Style = bold(BLACK, Color::Indexed(178));

/// A window of older lines read from disk: white on dark magenta (`#870087`).
pub(in crate::app) const HISTORY: Style = bold(WHITE, Color::Indexed(90));
