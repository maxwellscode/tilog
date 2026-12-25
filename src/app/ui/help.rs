//! The help screen.

use super::text::wrap_words;
use crate::NAME;
use crate::VERSION;
use crate::app::{App, BORDER_ROWS};
use crate::cli;
use crate::command;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Block;
use ratatui::widgets::Clear;
use ratatui::widgets::Paragraph;

impl App {
    pub(super) fn render_help(&self, frame: &mut Frame) {
        let area = frame.area();
        let text = help_lines(help_inner_width(area.width));
        let width = area.width.min(MAX_WIDTH);
        let height = (text.len() as u16 + BORDER_ROWS).min(area.height);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let visible = usize::from(height.saturating_sub(BORDER_ROWS));
        let scroll = self.help_scroll.min(text.len().saturating_sub(visible));

        // `Clear` wipes whatever was drawn underneath, so the popup is not see-through.
        frame.render_widget(Clear, popup);
        // Where you are and how to page, as long as there is more than fits.
        let keys = if text.len() > visible {
            format!(
                " {}–{} of {} · Space/b page · g/G start/end · q close ",
                scroll + 1,
                scroll + visible,
                text.len()
            )
        } else {
            " q close ".to_string()
        };
        let block = Block::bordered()
            .title(" Help ")
            .title_bottom(Line::from(keys).dark_gray())
            .border_style(Style::new().cyan());
        let help = Paragraph::new(text)
            .block(block)
            .scroll((u16::try_from(scroll).unwrap_or(0), 0));
        frame.render_widget(help, popup);
    }
}

/// The widest the help window gets.
const MAX_WIDTH: u16 = 120;

/// The key rows, by topic: what to press, and what it does.
const KEYS: &[(&str, &[(&str, &str)])] = &[
    (
        "Moving",
        &[
            (
                "j k ↑ ↓",
                "scroll one line (Enter also scrolls down in a tab)",
            ),
            ("Space b", "page down / up (also f, PageDown, PageUp)"),
            ("d u", "half a page down / up"),
            (
                "g G",
                "first line (of the whole file) / last line and follow (also Home, End, F)",
            ),
            ("h l ← →", "scroll sideways"),
            (
                "w",
                "wrap long lines onto the rows below, or cut them at the edge again (then h l scroll sideways)",
            ),
            (
                "t",
                "short or full lines: short shows the time of day, level and message first and leaves out what repeats (pid, thread, package); search and filters use the full line",
            ),
        ],
    ),
    (
        "Finding",
        &[
            (
                "/text",
                "search: mark text everywhere, jump to the first match (smart case: error finds ERROR; -r regex, -i ignore case). A file is searched whole; Esc stops that",
            ),
            (
                "n N",
                "next / previous search match; in a filter tile its entries (or the search hits, if a search is on), shown in the main tile. Scroll the tile first to start near the one you want",
            ),
            (
                "] [",
                "next / previous error line (ERROR, level=error, [crit], HTTP 5xx, ...); on the overview on through every source",
            ),
            (
                "#",
                "jump to the newest marker, again for the one before it (:marker deploy sets one, :markers lists them)",
            ),
            (
                "c",
                "copy the line n/N or a jump marked, with its stack trace, in full (or double click a line)",
            ),
            (
                "&text",
                "filter: open a tile with the matching entries (smart case, as for /; -r regex, -i ignore case); &!text keeps the entries without it",
            ),
            (
                "Ctrl+G",
                "log volume box: lines, bytes, the time they span and each filter's share of the log as a bar, for every tile of the tab (every source on the overview). :stats 30min counts only the last 30 minutes; r re-evaluates, f follows the log",
            ),
            (
                "E",
                "errors box: the error entries of the source by kind, the most frequent first, with the first and last time. :errors 24h or :errors #deploy.. for part of the log; Enter filters for a kind, h l scroll a long one sideways, r re-evaluates",
            ),
        ],
    ),
    (
        "Commands",
        &[
            (
                ":",
                "run a command (a menu appears: Tab or Enter picks one, then Enter runs it)",
            ),
            (
                "on the overview",
                "a command that shows a summary (:stats, :errors) covers every source; one that changes or writes something (:filter, :clear, :group, :offset, :edit, :close, :write, :report) acts on the selected source; -a makes :filter, :follow and :pause act on every one",
            ),
            (
                "↑ ↓ Ctrl+P N",
                "in a prompt: earlier searches, filters and commands",
            ),
            (
                "Ctrl+W U K",
                "in a prompt, as in a shell: delete back to the last / or space (a folder of a path at a time), to the start, to the end; Ctrl+A and Ctrl+E move to the ends",
            ),
        ],
    ),
    (
        "Tiles and tabs",
        &[
            ("Tab Shift+Tab", "select the next / previous tile"),
            (
                "+ - =",
                "the selected tile bigger / smaller, = evens them out, in a source tab and on the overview. Or drag the line between two tiles (double click evens it)",
            ),
            (
                "Enter",
                "on the overview: open the selected source in its own tab",
            ),
            (
                "0-9  Alt+← →",
                "switch tabs (0 is the overview; up to 9 sources, plus one timeline)",
            ),
            ("m", "jump to the merged timeline (it can be the tenth tab)"),
            (
                "S",
                "the sources box: every open source with its lines, lines per second right now and state. Enter opens one, a adds one, e changes its path (filters stay), d d closes it, J / K move it, f lists its filter tiles (:filters)",
            ),
            (
                "in a box",
                "every box moves as less does: j k ↑ ↓ a row, Space b a page, g G the first and the last, Enter chooses, ? this help; q or Esc closes it, and so does the key that opened it (S, f, E, Ctrl+G)",
            ),
            ("Esc", "clear the search; then go back to the overview"),
            (
                "q",
                "back to the overview; on the overview quit (or Ctrl+C twice, anywhere)",
            ),
            (
                "mouse",
                "click selects a tile or tab; drag selects text and copies it (held past the edge of the tile, it scrolls on, faster the longer it is held); double click copies a line with its stack trace; wheel scrolls, with Shift sideways; a click on ▸ 2 offsets in the title of the merged timeline lists them",
            ),
        ],
    ),
];

/// Width of the key column.
const KEY_COLUMN: usize = 16;

/// The text columns of the help window on a screen `screen_width` wide: the window is at most
/// `MAX_WIDTH` wide and loses two columns to its border.
pub(in crate::app) fn help_inner_width(screen_width: u16) -> usize {
    usize::from(screen_width.min(MAX_WIDTH)).saturating_sub(2)
}

/// A row of the help: a label in a column of `label_width`, then the text, which is wrapped to
/// `inner_width` with the following lines indented to line up under it.
fn row(label: &str, label_width: usize, text: &str, inner_width: usize) -> Vec<Line<'static>> {
    let room = inner_width.saturating_sub(label_width).max(MIN_TEXT);
    let mut pieces = wrap_words(text, room).into_iter();
    let first = pieces.next().unwrap_or_default();
    let mut lines = vec![Line::from(vec![
        Span::from(format!("{label:<label_width$}")).cyan(),
        Span::raw(first),
    ])];
    lines.extend(pieces.map(|piece| Line::from(format!("{}{piece}", " ".repeat(label_width)))));
    lines
}

/// The least width the text of a row is wrapped to, however narrow the window.
const MIN_TEXT: usize = 20;

/// The help screen for a window `inner_width` columns wide: what this is, the keys, and every
/// command. Long descriptions are wrapped, never cut off.
pub(in crate::app) fn help_lines(inner_width: usize) -> Vec<Line<'static>> {
    let mut title = Line::from(format!("{NAME} v{VERSION}").bold().cyan());
    if let Some(commit) = cli::COMMIT {
        title.push_span(format!(" ({commit})").dark_gray());
    }
    let mut lines = vec![title];
    lines.extend(
        wrap_words(cli::DESCRIPTION, inner_width.max(MIN_TEXT))
            .into_iter()
            .map(Line::from),
    );
    lines.push(Line::raw(""));
    for (topic, keys) in KEYS {
        lines.push(Line::from(*topic).bold());
        for (keys, what) in *keys {
            lines.extend(row(keys, KEY_COLUMN, what, inner_width));
        }
        lines.push(Line::raw(""));
    }
    lines.push(Line::from("Every command (type : first)").bold());
    let column = command::usage_column_width();
    for spec in command::SPECS {
        lines.extend(row(spec.usage, column, spec.help, inner_width));
    }
    lines.push(Line::raw(""));
    for note in [
        "Sources: a file, ssh:host:/path, docker:name, kube:pod, ssh:host:docker:name, ssh:host:kube:pod, cmd:command, ssh:host:cmd:command.",
        "Colors and named sources: ~/.config/tilog/config.toml (tilog --print-config).",
    ] {
        lines.extend(
            wrap_words(note, inner_width.max(MIN_TEXT))
                .into_iter()
                .map(|l| Line::from(l).dark_gray()),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_with_the_version_and_the_commit_if_that_is_known() {
        let title = help_lines(80)[0].to_string();
        let version = format!("tilog v{VERSION}");
        match cli::COMMIT {
            Some(commit) => assert_eq!(title, format!("{version} ({commit})")),
            None => assert_eq!(title, version),
        }
    }

    /// The headings of the man page's KEYS entries (the line after each `.TP`), as plain
    /// words: `\fBj k\fR, \fB\(ua \(da\fR` is `j k ↑ ↓`.
    fn man_key_headings() -> Vec<Vec<String>> {
        let man = crate::cli::MAN_PAGE;
        let keys = &man[man.find(".SH KEYS").unwrap()..];
        let keys = &keys[..keys[4..].find(".SH").unwrap() + 4];
        let lines: Vec<&str> = keys.lines().collect();
        lines
            .windows(2)
            .filter(|pair| pair[0] == ".TP")
            .map(|pair| {
                let mut text = pair[1].trim_start_matches(".B ").to_string();
                for (roff, plain) in [
                    ("\\fB", ""),
                    ("\\fR", ""),
                    ("\\fI", ""),
                    ("\\-", "-"),
                    ("\\(ua", "↑"),
                    ("\\(da", "↓"),
                    ("\\(<-", "←"),
                    ("\\(->", "→"),
                    (",", " "),
                ] {
                    text = text.replace(roff, plain);
                }
                text.split_whitespace().map(str::to_string).collect()
            })
            .collect()
    }

    #[test]
    fn every_key_in_the_help_is_in_the_man_page_too() {
        let headings = man_key_headings();
        let man_keys: Vec<&String> = headings.iter().flatten().collect();
        for (_, rows) in KEYS {
            for (keys, _) in *rows {
                let words: Vec<&str> = keys.split_whitespace().collect();
                // A row named in words (`in a box`, `mouse`) is said somewhere in the page.
                if words
                    .iter()
                    .all(|word| word.len() > 1 && word.chars().all(char::is_lowercase))
                {
                    assert!(
                        crate::cli::MAN_PAGE.contains(keys),
                        "{keys} is not in the man page"
                    );
                    continue;
                }
                // Each key has an entry; `Ctrl+W U K` is short for Ctrl+W, Ctrl+U, Ctrl+K.
                let mut modifier = "";
                for word in words {
                    let key = match word.split_once('+') {
                        Some((held, _)) if !held.is_empty() => {
                            modifier = held;
                            word.to_string()
                        }
                        _ if word.len() == 1 && !modifier.is_empty() => {
                            format!("{modifier}+{word}")
                        }
                        _ => word.to_string(),
                    };
                    assert!(
                        man_keys.iter().any(|man| **man == key),
                        "{key} (from `{keys}` in ?) has no entry under KEYS in the man page"
                    );
                }
            }
        }
    }

    fn plain(line: &Line) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn every_description_starts_in_the_same_column() {
        // The column used to be a fixed 28 wide, which a longer usage pushed out of line.
        let column = command::usage_column_width();
        for spec in command::SPECS {
            assert!(
                spec.usage.chars().count() < column,
                "{} does not fit",
                spec.usage
            );
        }
        let rows: Vec<_> = help_lines(118)
            .into_iter()
            .filter(|line| {
                let Some(first) = line.spans.first().map(|span| span.content.trim_end()) else {
                    return false;
                };
                command::SPECS.iter().any(|spec| spec.usage == first)
            })
            .collect();
        assert_eq!(rows.len(), command::SPECS.len());
        assert!(
            rows.iter()
                .all(|line| line.spans[0].content.chars().count() == column)
        );
    }

    #[test]
    fn long_descriptions_wrap_under_their_column_instead_of_being_cut() {
        for width in [118, 80, 60] {
            let lines = help_lines(width);
            // Nothing is wider than the window, and every command's whole text is still there.
            assert!(
                lines
                    .iter()
                    .all(|line| plain(line).chars().count() <= width),
                "width {width}"
            );
            let text: String = lines.iter().map(plain).collect::<Vec<_>>().join(" ");
            let squashed: String = text.split_whitespace().collect();
            for spec in command::SPECS {
                let help: String = spec.help.split_whitespace().collect();
                assert!(squashed.contains(&help), "width {width}: {}", spec.help);
            }
        }
        // At 80 columns the longest description needs more than one line, and the second one
        // starts in the description column.
        let column = command::usage_column_width();
        let lines = help_lines(80);
        let at = lines
            .iter()
            .position(|line| plain(line).starts_with(":goto"))
            .expect("the goto row");
        assert!(plain(&lines[at + 1]).starts_with(&" ".repeat(column)));
    }

    #[test]
    fn the_help_lists_every_command_and_the_main_keys() {
        let text: String = help_lines(118)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        for spec in command::SPECS {
            assert!(text.contains(spec.usage), "help is missing {}", spec.usage);
        }
        for expected in ["tilog v", "/text", "&text", "Space b", "n N"] {
            assert!(text.contains(expected), "help is missing {expected:?}");
        }
    }
}
