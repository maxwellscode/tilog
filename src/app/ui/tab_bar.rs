//! The bar on top: brand, tabs, clock.

use super::style;
use crate::NAME;
use crate::app::App;
use crate::merge;
use crate::source::Source;
use crate::timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::text::Span;
use std::ops::Range;

/// The overview's tab, as it is drawn, for measuring.
const OVERVIEW_TAB: &str = " 0: Overview ";

/// Columns kept free at the right end of the tab bar for the clock (`19:23:13 UTC`) and a gap.
pub(super) const CLOCK_RESERVE: usize = 15;
/// Columns kept free in front of the clock for a marker, besides its name: ` +12h 18m` and a
/// gap. Fixed, so the tabs don't shift as the time since the marker grows.
const MARKER_TIME_RESERVE: usize = 11;
/// A name cut to fewer characters than this, the `…` included, says too little.
const READABLE: usize = 5;

impl App {
    /// The tab bar for a screen `width` columns wide, and the horizontal span of each tab so
    /// mouse clicks can be mapped back. Long names are shortened until all the tabs fit.
    pub(in crate::app) fn tab_bar(&self, width: u16) -> (Line<'static>, Vec<Range<u16>>) {
        let active = self.tab.checked_sub(1);
        let names: Vec<String> = self.sources.iter().map(|s| self.name_of(s)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let digits = if self.sources.len() >= 10 { 2 } else { 1 }; // "10: merged"
        let overview_width = OVERVIEW_TAB.chars().count() + 1;

        // The names in what the brand and the overview tab leave, with `reserve` columns kept
        // free at the right.
        let used = NAME.chars().count() + 2 + overview_width;
        let fit = |reserve: usize, active: Option<usize>| -> Vec<String> {
            let room = usize::from(width).saturating_sub(used + reserve);
            let fitted = fit_labels(&names, active, room, digits);
            if fitted.iter().zip(&names).all(|(fit, name)| fit == name) {
                return fitted;
            }
            // They don't fit as they are. Drop what the names share and the `.log` first
            // (`example_nginx.log`, `example_redis.log` become `nginx`, `redis`), and cut
            // only what is still too long.
            let compact = self.compact_names();
            let compact: Vec<&str> = compact.iter().map(String::as_str).collect();
            fit_labels(&compact, active, room, digits)
        };
        // Names that can be told apart come before the marker. The clock stays as long as the
        // tabs fit next to it at all. (Decided without the open tab, so that neither comes and
        // goes with it.)
        let with_marker = self.markers.last().map_or(CLOCK_RESERVE, |marker| {
            CLOCK_RESERVE + 1 + marker.name.chars().count() + MARKER_TIME_RESERVE
        });
        let is_readable =
            |label: &String| !label.ends_with('…') || label.chars().count() >= READABLE;
        let columns = |labels: &[String]| -> usize {
            labels.iter().map(|l| l.chars().count() + 5 + digits).sum()
        };
        let reserve = if fit(with_marker, None).iter().all(is_readable) {
            with_marker
        } else if used + columns(&fit(CLOCK_RESERVE, None)) + CLOCK_RESERVE <= usize::from(width) {
            CLOCK_RESERVE
        } else {
            0
        };
        let fitted = fit(reserve, active);

        // The name only: the version is at the top of `?` and in `tilog --version`.
        let brand_width = NAME.chars().count() + 2;
        let mut x = u16::try_from(brand_width).unwrap_or(u16::MAX);
        // Without color, the name is bold: in the terminal's own text color, that is the plainest
        // way to make it stand out without a background.
        let brand_style = if self.no_color {
            Style::new().bold()
        } else {
            Style::new().bold().cyan()
        };
        let mut spans = vec![Span::styled(NAME, brand_style), Span::raw("  ")];
        let mut ranges = Vec::new();

        let labels = std::iter::once("Overview".to_string()).chain(fitted);
        for (index, label) in labels.enumerate() {
            // Tabs are numbered like the keys that open them: `0` is the overview, `1`, `2`, ...
            // the sources (the numbers `:merge 1 2` takes).
            let text = format!(" {index}: {label} ");
            let width = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
            let style = if index == self.tab {
                style::ACTIVE_TAB
            } else {
                Style::new().gray()
            };
            spans.push(Span::styled(text, style));
            spans.push(Span::raw(" "));
            ranges.push(x..x.saturating_add(width));
            x = x.saturating_add(width + 1);
        }
        (Line::from(spans), ranges)
    }

    /// The source names without their common start and `.log` (see `merge::short_labels`). The
    /// merged timeline is left out of that: its name shares nothing with the files.
    pub(in crate::app) fn compact_names(&self) -> Vec<String> {
        let sources: Vec<&Source> = self
            .sources
            .iter()
            .filter(|source| !source.is_merged())
            .collect();
        let names: Vec<&str> = sources.iter().map(|source| source.name()).collect();
        let mut short = merge::short_labels(&names).into_iter();
        self.sources
            .iter()
            .map(|source| {
                if source.is_merged() {
                    self.name_of(source)
                } else {
                    short.next().unwrap_or_default()
                }
            })
            .collect()
    }

    /// Which tab, if any, is at screen column `x` in a tab bar `width` columns wide.
    pub(in crate::app) fn tab_at(&self, x: u16, width: u16) -> Option<usize> {
        self.tab_bar(width)
            .1
            .iter()
            .position(|range| range.contains(&x))
    }

    pub(super) fn render_tabbar(&self, frame: &mut Frame, area: Rect) {
        let (tabs, ranges) = self.tab_bar(area.width);
        frame.render_widget(tabs, area);

        // The current time at the right edge, in UTC or in local time (`clock` in the config):
        // a way to see how old the newest line is. (A span is styled, not the
        // line: a line's style would repaint the whole area, including the tabs.)
        //
        // Where a source comes from is not here: it belongs to one source, so it is in the
        // title of that source's window.
        //
        // A marker (`:marker`) is in front of it, in teal: the time since it, or the time it is at.
        let now = timestamp::now_ms();
        let mut right = Vec::new();
        if let Some(marker) = self.marker_label(now) {
            let style = if self.no_color {
                Style::new()
            } else {
                Style::new().fg(Color::Indexed(37))
            };
            right.push(Span::styled(marker, style));
            right.push(Span::raw("  "));
        }
        let clock = Span::styled(self.clock.show(now), Style::new().gray());
        right.push(clock.clone());
        let mut right = Line::from(right);
        if !self.right_fits_after(&ranges, area.width, right.width()) {
            right = Line::from(clock);
        }
        if self.right_fits_after(&ranges, area.width, right.width()) {
            frame.render_widget(right.right_aligned(), area);
        }
    }

    /// Whether `right_width` columns at the right end of a tab bar `width` wide fit after the
    /// tabs (the marker and the clock; the marker, then both, are left out on a screen too
    /// narrow for them).
    pub(in crate::app) fn right_fits(&self, width: u16, right_width: usize) -> bool {
        self.right_fits_after(&self.tab_bar(width).1, width, right_width)
    }

    fn right_fits_after(&self, ranges: &[Range<u16>], width: u16, right_width: usize) -> bool {
        let used = ranges.last().map_or(0, |range| range.end);
        let right_width = u16::try_from(right_width + 1).unwrap_or(u16::MAX);
        width > used.saturating_add(right_width).saturating_add(2)
    }
}

/// The labels of the source tabs, shortened so that all of them fit in `room` columns.
///
/// Names that are already short stay as they are. The longest ones lose a character at a time
/// (the cut shows as `…`), and the tab that is open is the last to be touched, because it is the
/// one you are reading. A label is never cut below a few characters: the tab number in front
/// of it still tells the tabs apart.
pub(super) fn fit_labels(
    names: &[&str],
    active: Option<usize>,
    room: usize,
    number_digits: usize,
) -> Vec<String> {
    const SMALLEST: usize = 2;
    // Around a label: " 3: " in front (one more column for a two-digit number), " " behind,
    // and a space between tabs.
    let around = 5 + number_digits;

    let original: Vec<Vec<char>> = names.iter().map(|name| name.chars().collect()).collect();
    let mut lengths: Vec<usize> = original.iter().map(Vec::len).collect();
    let used = |lengths: &[usize]| lengths.iter().map(|len| len + around).sum::<usize>();

    while used(&lengths) > room {
        // The longest label that may still shrink, the open tab last.
        let candidate = (0..lengths.len())
            .filter(|&i| lengths[i] > SMALLEST)
            .max_by_key(|&i| (Some(i) != active, lengths[i]));
        match candidate {
            Some(i) => lengths[i] -= 1,
            None => break,
        }
    }

    original
        .iter()
        .zip(&lengths)
        .map(|(chars, &len)| {
            if len < chars.len() {
                // The last character of the shortened label is the ellipsis.
                chars[..len - 1].iter().collect::<String>() + "…"
            } else {
                chars.iter().collect()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VERSION;

    #[test]
    fn a_click_on_the_marker_switches_between_time_since_and_time() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let mut app = App::new();
        assert_eq!(app.marker_columns(120), None);
        app.run_command_line("marker rollout");
        let now = timestamp::now_ms();
        assert_eq!(app.marker_label(now).as_deref(), Some("#rollout +0s"));
        assert_eq!(
            app.marker_label(now + 72_000).as_deref(),
            Some("#rollout +1m 12s")
        );

        // It sits right before the clock: `#rollout +0s  18:40:16 UTC`.
        let columns = app.marker_columns(120).expect("shown");
        assert_eq!(columns, 120 - 26..120 - 14);
        let areas = app.areas(Rect::new(0, 0, 120, 30));
        let click = |app: &mut App, column| {
            for kind in [
                MouseEventKind::Down(MouseButton::Left),
                MouseEventKind::Up(MouseButton::Left),
            ] {
                let event = MouseEvent {
                    kind,
                    column,
                    row: 0,
                    modifiers: KeyModifiers::NONE,
                };
                app.on_mouse(event, &areas);
            }
        };
        click(&mut app, columns.start);
        let time = app.clock.show(app.markers[0].now.unwrap());
        let time = time.split(' ').next().unwrap();
        assert_eq!(app.marker_label(now), Some(format!("#rollout {time}")));
        click(&mut app, columns.end - 1);
        assert_eq!(app.marker_label(now).as_deref(), Some("#rollout +0s"));
    }

    #[test]
    fn the_tab_bar_starts_with_the_name_without_the_version() {
        let app = App::new();
        let text = |app: &App| -> String {
            app.tab_bar(120)
                .0
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        };
        assert!(text(&app).starts_with("tilog  "), "{:?}", text(&app));
        assert!(!text(&app).contains(VERSION));
    }

    #[test]
    fn without_color_the_name_is_bold_text() {
        let mut app = App::new();
        let brand = |app: &App| app.tab_bar(120).0.spans[0].style;
        assert_eq!(brand(&app).fg, Some(ratatui::style::Color::Cyan));
        app.no_color = true;
        let style = brand(&app);
        assert!(style.add_modifier.contains(ratatui::style::Modifier::BOLD));
        assert!(
            !style
                .add_modifier
                .contains(ratatui::style::Modifier::REVERSED),
            "no white background"
        );
        assert_eq!(style.fg, None);
    }

    #[test]
    fn clicks_find_the_right_tab_and_the_gaps_between_tabs_are_no_tab() {
        let dir = std::env::temp_dir().join(format!("tilog-tabs-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new();
        for name in ["one.log", "two.log"] {
            let path = dir.join(name);
            std::fs::write(&path, "x\n").unwrap();
            app.add_path(path.to_str().unwrap()).unwrap();
        }

        let (line, ranges) = app.tab_bar(120);
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            !text.contains('│'),
            "no divider after the overview: {text:?}"
        );

        // Every tab is found by clicking anywhere on its label, the space between two tabs is
        // no tab, and the tabs are not shifted off their labels.
        assert_eq!(ranges.len(), 3);
        for (index, range) in ranges.iter().enumerate() {
            assert_eq!(app.tab_at(range.start, 120), Some(index));
            assert_eq!(app.tab_at(range.end - 1, 120), Some(index));
        }
        assert_eq!(app.tab_at(ranges[0].end, 120), None);
        let label_at = |range: &std::ops::Range<u16>| -> String {
            text.chars()
                .skip(usize::from(range.start))
                .take(usize::from(range.end - range.start))
                .collect()
        };
        assert_eq!(label_at(&ranges[0]).trim(), "0: Overview");
        assert_eq!(label_at(&ranges[1]).trim(), "1: one.log");
        assert_eq!(label_at(&ranges[2]).trim(), "2: two.log");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn fit(names: &[&str], active: Option<usize>, room: usize) -> Vec<String> {
        fit_labels(names, active, room, 1)
    }

    #[test]
    fn labels_that_fit_are_left_alone() {
        assert_eq!(
            fit(&["web.log", "db.log"], None, 100),
            ["web.log", "db.log"]
        );
        assert!(fit(&[], None, 0).is_empty());
    }

    #[test]
    fn the_longest_labels_shrink_first() {
        // 10 + 2 + 10 characters plus 3 x 6 around them = 40; only 34 columns are free.
        assert_eq!(
            fit(&["aaaaaaaaaa", "bb", "cccccccccc"], None, 34),
            ["aaaaaa…", "bb", "cccccc…"]
        );
    }

    #[test]
    fn the_open_tab_is_shortened_last() {
        let names = ["long_active_name", "other_long_name"];
        // Short by 8 columns: the other tab pays all of it.
        assert_eq!(fit(&names, Some(0), 35), ["long_active_name", "other_…"]);
        // Short by much more: the other one bottoms out, then the active one gives way too.
        let tight = fit(&names, Some(0), 20);
        assert_eq!(tight[1], "o…");
        assert!(tight[0].chars().count() < "long_active_name".chars().count());
    }

    #[test]
    fn a_label_is_never_cut_below_a_couple_of_characters() {
        assert_eq!(fit(&["abcdef", "ghijkl"], None, 0), ["a…", "g…"]);
        assert_eq!(
            fit(&["ä", "ö"], None, 0),
            ["ä", "ö"],
            "short names stay whole"
        );
        assert_eq!(
            fit(&["äöüßäöüß"], None, 0),
            ["ä…"],
            "cut on characters, not bytes"
        );
    }

    #[test]
    fn nine_sources_with_long_names_still_fit_the_tab_bar() {
        let dir = std::env::temp_dir().join(format!("tilog-nine-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new();
        for i in 0..9 {
            let path = dir.join(format!("a_rather_long_log_file_name_{i}.log"));
            std::fs::write(&path, "x\n").unwrap();
            app.add_path(path.to_str().unwrap()).unwrap();
        }
        app.tab = 4; // the open tab keeps the most of its name

        let width: u16 = 130;
        let (line, ranges) = app.tab_bar(width);
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(ranges.len(), 10);
        assert!(
            usize::from(ranges.last().unwrap().end) + CLOCK_RESERVE <= usize::from(width),
            "the tabs run into the clock: {text:?}"
        );

        // Every tab can be clicked, and the open one is the most readable.
        let label = |range: &std::ops::Range<u16>| -> String {
            text.chars()
                .skip(usize::from(range.start))
                .take(usize::from(range.end - range.start))
                .collect()
        };
        for (index, range) in ranges.iter().enumerate() {
            assert_eq!(app.tab_at(range.start, width), Some(index));
            if index > 0 {
                assert!(
                    label(range).trim().starts_with(&format!("{index}: ")),
                    "{:?}",
                    label(range)
                );
            }
        }
        let open = label(&ranges[4]).chars().count();
        assert!(
            ranges
                .iter()
                .enumerate()
                .all(|(i, r)| i == 4 || label(r).chars().count() <= open)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tenth_tab_for_the_timeline_fits_and_can_be_clicked() {
        let dir = std::env::temp_dir().join(format!("tilog-ten-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new();
        for i in 0..9 {
            let path = dir.join(format!("source_number_{i}.log"));
            std::fs::write(&path, format!("2026-10-03 08:00:0{i} line\n")).unwrap();
            app.add_path(path.to_str().unwrap()).unwrap();
        }
        app.run_command_line("merge");
        assert_eq!(app.sources.len(), 10);

        let width: u16 = 140;
        let (line, ranges) = app.tab_bar(width);
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(ranges.len(), 11);
        assert!(
            usize::from(ranges.last().unwrap().end) + CLOCK_RESERVE <= usize::from(width),
            "{text:?}"
        );

        let last: String = text
            .chars()
            .skip(usize::from(ranges[10].start))
            .take(usize::from(ranges[10].end - ranges[10].start))
            .collect();
        assert!(
            last.trim().starts_with("10: "),
            "the two-digit number is shown: {last:?}"
        );
        assert_eq!(app.tab_at(ranges[10].start, width), Some(10));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_digit_tab_numbers_take_one_more_column() {
        // Two names of 10 characters: with 1-digit numbers 2 x (10 + 6) = 32 columns...
        assert_eq!(
            fit_labels(&["abcdefghij", "klmnopqrst"], None, 32, 1),
            ["abcdefghij", "klmnopqrst"]
        );
        // ...with 2-digit numbers 34, so the same room is one column short for each.
        let tighter = fit_labels(&["abcdefghij", "klmnopqrst"], None, 32, 2);
        assert_eq!(
            tighter.iter().map(|l| l.chars().count()).sum::<usize>(),
            20 - 2
        );
    }

    #[test]
    fn tabs_that_share_a_prefix_are_shortened_by_dropping_it() {
        let dir = std::env::temp_dir().join(format!("tilog-prefix-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new();
        for name in [
            "example_nginx_access.log",
            "example_postgres.log",
            "example_redis.log",
            "example_syslog.log",
        ] {
            let path = dir.join(name);
            std::fs::write(&path, "x\n").unwrap();
            app.add_path(path.to_str().unwrap()).unwrap();
        }
        let text = |width| -> String {
            app.tab_bar(width)
                .0
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        };

        // Room enough: the names are shown as they are.
        assert!(text(200).contains("1: example_nginx_access.log"));
        // Not enough: the shared start and `.log` go, and the tabs stay tell-apart-able.
        let tight = text(100);
        for expected in ["1: nginx_access", "2: postgres", "3: redis", "4: syslog"] {
            assert!(
                tight.contains(expected),
                "{expected:?} missing in {tight:?}"
            );
        }
        assert!(!tight.contains("example_") && !tight.contains(".log"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn on_a_narrow_screen_the_marker_gives_way_to_readable_names() {
        let mut app = App::new();
        for name in ["nginx_access", "gunicorn_app", "redis"] {
            app.add_path(&format!("cmd:{name}")).unwrap();
        }
        app.run_command_line("marker deploy");
        let bar = |app: &App, width: u16| -> String {
            let backend = ratatui::backend::TestBackend::new(width, 1);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| app.render_tabbar(frame, frame.area()))
                .unwrap();
            let cells = terminal.backend().buffer().content();
            cells.iter().map(|cell| cell.symbol()).collect()
        };
        let wide = bar(&app, 110);
        assert!(
            wide.contains("1: nginx_access ") && wide.contains("#deploy +") && wide.contains("UTC")
        );
        let narrow = bar(&app, 72);
        assert!(!narrow.contains("#deploy"), "{narrow}");
        assert!(
            narrow.contains("1: nginx") && narrow.contains("2: gunic"),
            "{narrow}"
        );
        for tab in 0..=3 {
            app.tab = tab;
            assert!(
                bar(&app, 72).contains("UTC"),
                "the clock stays on tab {tab}"
            );
        }
    }
}
