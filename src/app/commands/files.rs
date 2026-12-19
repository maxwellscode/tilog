//! The commands that read or write files: `:write` (with the name it suggests) and `:reload`.

use crate::app::ui::text::count;
use crate::app::{App, NO_SOURCE};
use crate::command::Between;
use crate::completion;
use crate::config;
use crate::source::Source;
use crate::tile::Tile;
use crate::timestamp;

impl App {
    /// `:write`: the focused tile's lines go to a file, or those of a marker's phase
    /// (`#deploy..#verify`). An existing file is only replaced with `-f`.
    pub(in crate::app) fn write(&mut self, path: &str, force: bool, between: Option<&Between>) {
        let between = between.map(|between| self.in_time_order(between));
        let between = between.as_ref();
        let times = match between {
            Some(between) => match self.between_times(between) {
                Some(times) => Some(times),
                None => return,
            },
            None => None,
        };
        let path = completion::expand_home(path);
        let result = self.with_target(|tile| {
            tile.write_to(&path, force, times)
                .map(|count| (count, tile.holds_whole_log()))
        });
        let shown = completion::with_tilde(&path);
        match result {
            Some(Ok((lines, whole))) => {
                let note = if whole {
                    ""
                } else {
                    " (the loaded part: a filter writes all its matches)"
                };
                let lines = count(lines, "line", "lines");
                let of = between.map(|b| format!(" of {b}")).unwrap_or_default();
                self.info(format!("wrote {lines}{of} to {shown}{note}"));
            }
            Some(Err(err)) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                self.error(format!("{shown} exists: :write -f replaces it"));
            }
            Some(Err(err)) => self.error(format!("cannot write {shown}: {err}")),
            None => self.error(NO_SOURCE),
        }
    }

    /// A file name for `:write`, from what the focused tile shows and the time, so that none
    /// has to be thought up in a hurry: `api-ERROR-2026-12-17-0816.txt`.
    pub(in crate::app) fn suggested_file(&self) -> String {
        let index = self.tab.checked_sub(1).unwrap_or(self.selected);
        let name = self.sources.get(index).map_or("tilog", Source::name);
        let name = name.strip_suffix(".gz").unwrap_or(name);
        let name = name.strip_suffix(".log").unwrap_or(name);
        let filter = self
            .tile_ref(self.target_index())
            .and_then(Tile::filter)
            .map(|filter| filter.label());
        let mut parts: Vec<String> = [Some(name.to_string()), filter]
            .into_iter()
            .flatten()
            .map(|part| file_name_part(&part))
            .filter(|part| !part.is_empty())
            .collect();
        parts.push(timestamp::file_stamp(timestamp::now_ms()));
        format!("{}.txt", parts.join("-"))
    }

    /// `:reload`: reads the config again, and says which file that is, or how to make one.
    pub(super) fn reload_config(&mut self) {
        if let Err(err) = self.apply_config() {
            self.error(format!("config: {err:#}"));
            return;
        }
        match config::path() {
            Ok(path) => self.info(reloaded(&path)),
            Err(_) => self.info("config reloaded"),
        }
    }
}

/// What `:reload` says after reading the config at `path`.
pub(in crate::app) fn reloaded(path: &std::path::Path) -> String {
    let shown = completion::with_tilde(path);
    if path.exists() {
        format!("config reloaded from {shown}")
    } else {
        format!("no config file (tilog --print-config > {shown} makes one)")
    }
}

/// `text` as part of a file name: letters, digits, `.` and `_` stay, anything else becomes one
/// `-`, and it is kept short.
fn file_name_part(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || c == '.' || c == '_' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(30).collect()
}
