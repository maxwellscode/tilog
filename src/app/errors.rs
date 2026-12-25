//! `:errors` and `E`: the errors box, the error entries of the tab's source (every source on
//! the overview) by kind, the most frequent first. For the weekly look at what went wrong:
//! which errors, how often, since when. Enter opens a filter tile for the highlighted kind, to
//! read its entries in place.
//!
//! Like the log volume box, it reads the lines held, once when it opens and again on `r`.

use super::keys::list::ListKey;
use super::ui::list_box::ListMouse;
use crate::app::overlay::{BoxKind, Overlay};
use crossterm::event::{KeyCode, KeyEvent, MouseEvent};

use super::{App, Areas, NO_SOURCE};
use crate::background::{AT_ONCE, Background, Progress, Stop};
use crate::command::StatsWindow;
use crate::filter::FilterSpec;
use crate::kinds::{ErrorKind, ErrorSummary, filter_texts};
use crate::source::Source;
use crate::tile::ErrorsInFile;
use std::time::Duration;

/// How many characters `h`/`l` scroll the kinds sideways.
const SIDEWAYS: usize = 8;

/// The errors box, while it is open.
pub(super) struct ErrorsBox {
    /// Which lines were read: `:errors`, `:errors 24h`, `:errors #deploy..`.
    pub window: StatsWindow,
    /// What was read: the source of the tab, or `None` for every source of the overview.
    pub scope: Option<String>,
    pub summary: ErrorSummary,
    /// The highlighted kind.
    pub selected: usize,
    /// The first kind in view: the list scrolls only to keep the highlighted one in view.
    pub top: usize,
    /// How many characters the kinds are scrolled sideways.
    pub shift: usize,
    /// While the whole files are being read: `summary` is of the parts that are loaded.
    whole: Option<Counting>,
}

/// The errors of whole files being counted.
struct Counting {
    /// What was counted, by `Source::id`. A file that could not be read is left out.
    job: Background<Vec<(u64, ErrorSummary)>>,
    /// The errors of each source, as far as it is loaded.
    parts: Vec<(u64, ErrorSummary)>,
}

fn count_files(files: Vec<(u64, ErrorsInFile)>, stop: &Stop) -> Vec<(u64, ErrorSummary)> {
    let counted = files
        .iter()
        .filter_map(|(id, file)| Some((*id, file.count(stop).ok()?)));
    counted.collect()
}

/// The errors of several sources in one list. `named`: each kind knows which sources it is in.
fn together(parts: &[(u64, ErrorSummary)], named: bool) -> ErrorSummary {
    let mut all = ErrorSummary::default();
    for (id, own) in parts {
        let mut own = own.clone();
        if named {
            for kind in &mut own.kinds {
                kind.sources = vec![*id];
            }
        }
        all.absorb(own);
    }
    all
}

impl ErrorsBox {
    /// The highlighted kind, by its message: its place in the list may change.
    fn selected_message(&self) -> Option<String> {
        let kind = self.summary.kinds.get(self.selected)?;
        Some(kind.message.clone())
    }

    fn select_message(&mut self, message: Option<String>) {
        let mut kinds = self.summary.kinds.iter();
        self.selected = message
            .and_then(|message| kinds.position(|kind| kind.message == message))
            .unwrap_or(0);
    }
}

impl App {
    /// Reads the error entries of the tab's source (or of every source) and opens the box.
    pub(super) fn errors(&mut self, window: StatsWindow) {
        if self.sources.is_empty() {
            self.error(NO_SOURCE);
            return;
        }
        let Some(tile_window) = self.tile_window(&window) else {
            return;
        };
        let scope = self
            .current_source()
            .map(|source| source.name().to_string());
        let read = |source: &Source| {
            let own = source.main().errors(source.in_own_clock(tile_window));
            (source.id(), own)
        };
        let parts: Vec<(u64, ErrorSummary)> = match self.current_source() {
            Some(source) => vec![read(source)],
            // A merged timeline has nothing of its own: its lines are the other sources'.
            None => {
                let own = self.sources.iter().filter(|source| !source.is_merged());
                own.map(read).collect()
            }
        };
        // Of a big file only a part is loaded: all of it is read on a thread of its own.
        let files: Vec<(u64, ErrorsInFile)> = parts
            .iter()
            .filter(|(_, summary)| summary.partial)
            .filter_map(|(id, _)| {
                let source = self.sources.iter().find(|source| source.id() == *id)?;
                let window = source.in_own_clock(tile_window);
                Some((*id, source.main().errors_in_file(window)?))
            })
            .collect();
        let mut summary = together(&parts, scope.is_none());
        summary.counting = !files.is_empty();
        let whole = summary.counting.then(|| Counting {
            job: Background::start(move |stop| count_files(files, stop)),
            parts,
        });
        // Read again (`r`), the box stays on the kind it was on.
        let previous = self
            .overlays
            .errors_box()
            .filter(|open| open.window == window)
            .and_then(ErrorsBox::selected_message);
        let mut errors_box = ErrorsBox {
            window,
            scope,
            summary,
            whole,
            selected: 0,
            top: 0,
            shift: 0,
        };
        errors_box.select_message(previous);
        self.overlays.open(Overlay::Errors(errors_box));
        self.look_at_count(AT_ONCE);
    }

    /// From the main loop: whether the errors of the whole files are counted by now.
    pub(super) fn check_errors(&mut self) -> bool {
        self.look_at_count(Duration::ZERO)
    }

    /// If the whole files are read within `wait`, their errors take the place of those of the
    /// loaded parts. Returns whether the box has changed.
    fn look_at_count(&mut self, wait: Duration) -> bool {
        let Some(open) = self.overlays.errors_box_mut() else {
            return false;
        };
        let Some(Counting { job, .. }) = &open.whole else {
            return false;
        };
        let counted = match job.progress(wait) {
            Progress::Running => return false,
            Progress::Done(counted) => counted,
            Progress::Failed => Vec::new(),
        };
        let mut parts = open.whole.take().map_or(Vec::new(), |whole| whole.parts);
        for (id, summary) in counted {
            if let Some(part) = parts.iter_mut().find(|(part, _)| *part == id) {
                part.1 = summary;
            }
        }
        let selected = open.selected_message();
        open.summary = together(&parts, open.scope.is_none());
        open.select_message(selected);
        true
    }

    /// Keys while the box is open: `j`/`k` and the arrows choose, Space and `b` (or the page
    /// keys) a page at a time, `d`/`u` half of one, `h`/`l` and the arrows sideways, Enter
    /// filters for the kind, `r` reads again, `q`, Esc and `E` close it. As in a tile.
    pub(super) fn on_errors_box_key(&mut self, key: KeyEvent, areas: &Areas) {
        let Some(open) = self.overlays.errors_box() else {
            return;
        };
        let page = self
            .errors_view(areas.screen)
            .map_or(1, |view| view.list.visible);
        let (row, half) = (open.selected, (page / 2).max(1));
        let rows = open.summary.kinds.len();
        match ListKey::of(&key) {
            Some(ListKey::Move(step)) => {
                return self.highlight_kind(step.from(row, rows, page), areas);
            }
            Some(ListKey::Close) => return self.overlays.close(BoxKind::Errors),
            Some(ListKey::Help) => return self.open_help(),
            Some(ListKey::Choose) => return self.filter_for_kind(),
            None => {}
        }
        match key.code {
            // The key that opened the box closes it.
            KeyCode::Char('E') => self.overlays.close(BoxKind::Errors),
            // As in a tile: `f` a page too, `d`/`u` half of one, `h`/`l` sideways.
            KeyCode::Char('f') => self.highlight_kind(row + page, areas),
            KeyCode::Char('d') => self.highlight_kind(row + half, areas),
            KeyCode::Char('u') => self.highlight_kind(row.saturating_sub(half), areas),
            KeyCode::Char('h') | KeyCode::Left => self.shift_kinds(false, areas),
            KeyCode::Char('l') | KeyCode::Right => self.shift_kinds(true, areas),
            KeyCode::Char('r') => {
                let window = open.window.clone();
                self.errors(window);
            }
            _ => {}
        }
    }

    /// The wheel moves the highlight; a click highlights a kind, and a click on the highlighted
    /// one filters for it, as Enter does. A click outside the box closes it.
    pub(in crate::app) fn on_errors_box_mouse(&mut self, mouse: MouseEvent, areas: &Areas) {
        let (Some(open), Some(view)) = (self.overlays.errors_box(), self.errors_view(areas.screen))
        else {
            return;
        };
        let row = open.selected;
        match view.list.mouse(mouse) {
            ListMouse::Down => self.highlight_kind(row + 1, areas),
            ListMouse::Up => self.highlight_kind(row.saturating_sub(1), areas),
            ListMouse::Left => self.shift_kinds(false, areas),
            ListMouse::Right => self.shift_kinds(true, areas),
            ListMouse::Click(clicked) if clicked == row => self.filter_for_kind(),
            // Below the kinds, the lines about the others pick nothing.
            ListMouse::Click(clicked) if clicked < open.summary.kinds.len() => {
                self.highlight_kind(clicked, areas);
            }
            ListMouse::Outside => self.overlays.close(BoxKind::Errors),
            ListMouse::Click(_) | ListMouse::Nothing => {}
        }
    }

    /// Scrolls the kinds sideways by a few characters, as far as the longest one goes.
    fn shift_kinds(&mut self, right: bool, areas: &Areas) {
        let Some(view) = self.errors_view(areas.screen) else {
            return;
        };
        let shift = if right {
            (view.shift + SIDEWAYS).min(view.max_shift)
        } else {
            view.shift.saturating_sub(SIDEWAYS)
        };
        if let Some(open) = self.overlays.errors_box_mut() {
            open.shift = shift;
        }
    }

    /// Highlights kind `row` (the last one if there are fewer) and scrolls it into view.
    fn highlight_kind(&mut self, row: usize, areas: &Areas) {
        let Some(open) = self.overlays.errors_box_mut() else {
            return;
        };
        open.selected = row.min(open.summary.kinds.len().saturating_sub(1));
        // The view works out what is in view now; the box keeps it, so the list stays put
        // until the highlight leaves it.
        if let Some(view) = self.errors_view(areas.screen)
            && let Some(open) = self.overlays.errors_box_mut()
        {
            open.top = view.list.top;
        }
    }

    /// Enter: a filter tile for the highlighted kind, on its source. From the overview, on the
    /// sources it was found in: in the tab of the one source, or on each of several. The box
    /// closes, so the entries can be read.
    fn filter_for_kind(&mut self) {
        let Some(open) = self.overlays.errors_box() else {
            return;
        };
        let Some(kind) = open.summary.kinds.get(open.selected) else {
            return;
        };
        let found_in = kind.sources.clone();
        let overview = open.scope.is_none();
        let sources: Vec<&Source> = match self.current_source() {
            Some(source) => vec![source],
            None => {
                let all = self.sources.iter();
                all.filter(|source| found_in.contains(&source.id()))
                    .collect()
            }
        };
        // The line under the message is in the same entry, unless `:group` says otherwise.
        let whole = |kind: &ErrorKind| {
            let apart = |source: &&Source| source.group().starts_entry(kind.below.as_bytes());
            if kind.below.is_empty() || sources.iter().any(apart) {
                kind.example.clone()
            } else {
                format!("{}\n{}", kind.example, kind.below)
            }
        };
        let others = open.summary.kinds.iter().filter(|other| *other != kind);
        let others: Vec<String> = others.map(whole).collect();
        let texts = filter_texts(&whole(kind), &others);
        if texts.is_empty() {
            self.error("too little text to filter for: this kind is mostly ids");
            return;
        }
        self.overlays.close(BoxKind::Errors);
        // The text alone may be in lines that are no errors: the same request, answered.
        let mut specs = vec![FilterSpec::errors()];
        specs.extend(texts.into_iter().map(FilterSpec::exact));
        let indices: Vec<usize> = found_in
            .iter()
            .filter_map(|id| self.sources.iter().position(|source| source.id() == *id))
            .collect();
        match indices[..] {
            // The errors of the whole log were counted, so it is searched, whatever tile is focused.
            _ if !overview => self.filter_here(|source| source.open_root_filter(&specs)),
            [] => self.error(NO_SOURCE),
            [index] => {
                self.selected = index;
                self.filter_here(|source| source.open_root_filter(&specs));
            }
            _ => self.filter_on(&indices, &specs),
        }
    }
}
