//! How the screen is divided: the fixed regions and the rectangle of every tile. Laying the
//! tiles out in them is the step before drawing (`App::lay_out`).

use super::{App, BORDER_ROWS};
use crate::split::Border;
use crate::tile::Look;
use ratatui::Frame;
use ratatui::layout::Constraint;
use ratatui::layout::Layout;
use ratatui::layout::Rect;

/// The screen split into regions, plus the rectangle of every tile on the current tab.
pub(super) struct Areas {
    pub(super) screen: Rect,
    pub(super) tabbar: Rect,
    pub(super) body: Rect,
    /// One line: messages and stats, or the prompt while typing.
    pub(super) status: Rect,
    pub(super) tiles: Vec<Rect>,
    /// In a source tab: where the lines between its tiles can be grabbed to resize them.
    pub(super) borders: Vec<(Border, Rect)>,
}

impl Areas {
    /// Splits the screen into its fixed regions. `tiles` is filled in by `App::areas`,
    /// because only the app knows which tab is showing.
    pub(super) fn new(screen: Rect) -> Self {
        let [tabbar, body, status] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .areas(screen);
        Self {
            screen,
            tabbar,
            body,
            status,
            tiles: Vec::new(),
            borders: Vec::new(),
        }
    }

    /// Number of text rows inside tile `index`.
    pub(super) fn tile_height(&self, index: usize) -> usize {
        self.tiles.get(index).map_or(0, |rect| {
            usize::from(rect.height.saturating_sub(BORDER_ROWS))
        })
    }

    /// Number of text columns inside tile `index`.
    pub(super) fn tile_width(&self, index: usize) -> usize {
        self.tiles.get(index).map_or(0, |rect| {
            usize::from(rect.width.saturating_sub(BORDER_ROWS))
        })
    }
}

impl App {
    /// One frame: the tiles on show are laid out for its size, then everything is drawn.
    pub(super) fn draw(&mut self, frame: &mut Frame) {
        let areas = self.areas(frame.area());
        self.lay_out(&areas);
        self.render(frame, &areas);
    }

    /// Works out what every tile on show has on its rows. Drawing only reads that, and so do
    /// the mouse and the keys until the next frame.
    pub(super) fn lay_out(&mut self, areas: &Areas) {
        let (short, wrap) = (self.short, self.wrap);
        for index in 0..areas.tiles.len() {
            let look = Look {
                height: areas.tile_height(index),
                width: areas.tile_width(index),
                short,
                wrap,
            };
            if let Some(mut tile) = self.tile_mut(index) {
                tile.lay_out(look);
            }
        }
    }
}
