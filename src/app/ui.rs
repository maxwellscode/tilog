//! Drawing. Nothing here changes the app: every function takes `&self` and only reads.

mod errors_box;
mod filters_box;
mod help;
pub(in crate::app) mod list_box;
mod manager;
mod marker_labels;
mod markers_box;
pub(in crate::app) mod mono;
mod offset_label;
mod popups;
mod stats_box;
mod status;
pub(in crate::app) mod style;
mod tab_bar;
pub(in crate::app) mod text;
mod tile_view;

pub(in crate::app) use help::{help_inner_width, help_lines};

use crate::app::overlay::BoxKind;
use crate::app::{App, Areas};
use crate::source::Source;
use ratatui::Frame;
use ratatui::layout::Alignment;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

impl App {
    /// Draws everything. The tiles must have been laid out for these `areas` (see `App::draw`).
    /// `&self` means: read-only borrow. The App stays valid after the call.
    pub(super) fn render(&self, frame: &mut Frame, areas: &Areas) {
        self.render_tabbar(frame, areas.tabbar);
        match self.current_source() {
            None => {
                self.render_overview(frame, areas);
                self.paint_border(frame, areas);
            }
            Some(source) => {
                self.render_source(frame, source, areas);
                self.paint_border(frame, areas);
            }
        }
        self.render_status(frame, areas.status);
        // The boxes from the bottom up; the menu and the matches of a prompt opened from a box
        // go over it, and the help over everything.
        for open in self.overlays.kinds() {
            match open {
                BoxKind::Sources => self.render_sources_box(frame),
                BoxKind::Filters => self.render_filters_box(frame),
                BoxKind::Markers => self.render_markers_box(frame),
                BoxKind::Stats => self.render_stats_box(frame),
                BoxKind::Errors => self.render_errors_box(frame),
                BoxKind::Help => {}
            }
        }
        self.render_menu(frame, areas);
        self.render_candidates(frame, areas);
        if self.overlays.is_open(BoxKind::Help) {
            self.render_help(frame);
        }
    }

    fn render_overview(&self, frame: &mut Frame, areas: &Areas) {
        if self.sources.is_empty() {
            let hint = Paragraph::new(vec![
                Line::from("No sources yet."),
                Line::from("Add one with :add <file | ssh:host:/path | docker:name | kube:pod>")
                    .dark_gray(),
                Line::from("or restore a session with :load <name>").dark_gray(),
                Line::from("(tilog --continue starts where you last quit)").dark_gray(),
            ])
            .alignment(Alignment::Center);
            let body = areas.body;
            let area = Rect::new(
                body.x,
                body.y + body.height.saturating_sub(4) / 2,
                body.width,
                4,
            );
            frame.render_widget(hint, area);
            return;
        }

        for (index, (source, rect)) in self.sources.iter().zip(&areas.tiles).enumerate() {
            // Numbered like the tab of the same source, so a tile can be matched to its tab.
            let title = format!("{}: {}", index + 1, self.title_of(source));
            self.render_tile(
                frame,
                index,
                source.main(),
                &title,
                *rect,
                index == self.selected,
            );
        }
    }

    /// A source's name in the tab bar: `<merged>` for the merged timeline, which is
    /// no file or command of that name.
    pub(in crate::app) fn name_of(&self, source: &Source) -> String {
        if !source.is_merged() {
            return source.name().to_string();
        }
        format!("<{}>", source.name())
    }

    /// `name_of` where there is room for the tabs the merged timeline is made of, a tile's title
    /// and the sources box: `<merged 1: 2: 4:>`, numbered as the tabs are.
    pub(super) fn title_of(&self, source: &Source) -> String {
        if !source.is_merged() {
            return self.name_of(source);
        }
        let tabs: String = self
            .member_tabs(source)
            .iter()
            .map(|tab| format!(" {tab}:"))
            .collect();
        format!("<{}{tabs}>", source.name())
    }

    fn render_source(&self, frame: &mut Frame, source: &Source, areas: &Areas) {
        // The main tile is titled with where the source comes from (the tab already shows the
        // short name). A merged timeline has no single location.
        let location = match (source.is_merged(), source.rotated()) {
            (true, _) => self.title_of(source),
            (false, 0) => source.path().to_string(),
            (false, 1) => format!("{} + 1 rotated", source.path()),
            (false, older) => format!("{} + {older} rotated", source.path()),
        };
        for (index, (tile, rect)) in source.tiles().zip(&areas.tiles).enumerate() {
            self.render_tile(
                frame,
                index,
                tile,
                &location,
                *rect,
                index == source.focus(),
            );
        }
    }
}
