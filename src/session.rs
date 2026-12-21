//! Saving and loading the layout, like tmux sessions: which files are open, which filter tiles
//! exist, which tab is showing, and the marker. Stored as TOML, one file per session; the state that
//! `--continue` brings back is one more such file, kept apart from the named ones.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config;
use crate::filter::FilterSpec;

// `Serialize` / `Deserialize` are traits that `#[derive]` implements for us: serde walks the
// struct field by field. No hand-written parsing code, and the file format is the struct.

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The named session that was loaded. Only the state kept for `--continue` has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub tab: usize,
    pub selected: usize,
    pub sources: Vec<SourceState>,
    /// The markers (`:marker`), until they are cleared: a rollout watched before a restart
    /// still counts from its start. The newest is last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<SavedMarker>,
    /// Lines drawn short (`t`); full, the default, writes nothing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub short: bool,
}

/// A marker as stored: `name = "rollout"`, `at = "2026-12-19 18:40:16"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedMarker {
    pub name: String,
    /// A time as `:marker` and `:goto` read it (UTC, like the logs): with a date, or a time of
    /// day of the log.
    pub at: String,
    /// Set with `:marker` alone: the tab bar counts the time since it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub live: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceState {
    /// A file path, or `ssh:host:/path`, `docker:name`, `kube:pod`, `cmd:...`.
    pub path: String,
    /// A label chosen in the configuration, if any.
    #[serde(default)]
    pub name: Option<String>,
    /// How many of the log's rotated files are read first (`:rotated`); 0 writes nothing.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotated: u32,
    /// Clock offset in milliseconds, for merging with other sources.
    #[serde(default)]
    pub offset_ms: i64,
    #[serde(default)]
    pub focus: usize,
    /// How lines are grouped into entries: `auto`, `off`, or a regex (see `GroupRule`).
    #[serde(default = "default_group")]
    pub group: String,
    /// One entry per filter tile, in tile order.
    #[serde(default)]
    pub filters: Vec<FilterTile>,
    /// The main column's share of the width in percent, if it was changed (see `split`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_width: Option<u16>,
}

/// Sessions saved before grouping existed have no `group` key; they get the default.
fn default_group() -> String {
    "auto".to_string()
}

/// A filter tile as the chain of conditions it applies (inherited ones first).
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterTile {
    pub chain: Vec<FilterSpec>,
    /// Its share of the filter column's height, if the sizes were changed (see `split`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
}

impl Session {
    pub fn save(&self, name: &str) -> Result<PathBuf> {
        self.save_in(&dir()?, name)
    }

    pub fn load(name: &str) -> Result<Self> {
        Self::load_from(&dir()?, name)
    }

    pub fn save_in(&self, dir: &Path, name: &str) -> Result<PathBuf> {
        validate_name(name)?;
        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        let path = dir.join(format!("{name}.toml"));
        let text = toml::to_string_pretty(self).context("cannot serialize the session")?;
        fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(path)
    }

    pub fn load_from(dir: &Path, name: &str) -> Result<Self> {
        validate_name(name)?;
        let path = dir.join(format!("{name}.toml"));
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => bail!("no session named \"{name}\""),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        toml::from_str(&text).with_context(|| format!("{} is not a valid session", path.display()))
    }
}

/// The state kept for `--continue`, in `state_dir`.
pub const LAST: &str = "last";

/// Where tilog keeps what it remembers by itself: `$XDG_STATE_HOME/tilog`, or
/// `~/.local/state/tilog`. Not a log and not a setting, so not with either.
pub fn state_dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .context("cannot find a state directory (HOME is not set)")?;
    Ok(base.join("tilog"))
}

/// `<config dir>/sessions`, i.e. `~/.config/tilog/sessions`.
pub fn dir() -> Result<PathBuf> {
    Ok(config::dir()?.join("sessions"))
}

/// Names of the saved sessions, sorted. No sessions directory yet means none saved.
pub fn list() -> Result<Vec<String>> {
    list_in(&dir()?)
}

pub fn list_in(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", dir.display())),
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .filter_map(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    Ok(names)
}

/// The name becomes a file name, so keep it boring: no slashes, no `..`.
pub fn validate_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !valid {
        bail!("invalid session name \"{name}\" (letters, digits, - _ . only)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn sample() -> Session {
        Session {
            name: None,
            tab: 1,
            selected: 0,
            sources: vec![
                SourceState {
                    path: "/var/log/tomcat/catalina.out".into(),
                    name: None,
                    rotated: 0,
                    offset_ms: 7_200_000,
                    focus: 2,
                    group: r"^\d{2}-\w{3}-\d{4}".into(),
                    filters: vec![
                        FilterTile {
                            chain: vec![FilterSpec {
                                pattern: "SEVERE".into(),
                                regex: false,
                                ignore_case: false,
                                exclude: false,
                            }],
                            weight: Some(30),
                        },
                        FilterTile {
                            chain: vec![
                                FilterSpec {
                                    pattern: "SEVERE".into(),
                                    regex: false,
                                    ignore_case: false,
                                    exclude: false,
                                },
                                FilterSpec {
                                    pattern: r"order \d+".into(),
                                    regex: true,
                                    ignore_case: true,
                                    exclude: false,
                                },
                            ],
                            weight: Some(10),
                        },
                    ],
                    main_width: Some(60),
                },
                SourceState {
                    path: "ssh:prod-2:/var/log/nginx/access.log".into(),
                    name: Some("edge".into()),
                    rotated: 7,
                    offset_ms: 0,
                    focus: 0,
                    group: "off".into(),
                    filters: vec![],
                    main_width: None,
                },
            ],
            markers: vec![
                SavedMarker {
                    name: "rollout".into(),
                    at: "2026-12-19 18:40:16".into(),
                    live: true,
                },
                SavedMarker {
                    name: "marker".into(),
                    at: "08:16:00".into(),
                    live: false,
                },
            ],
            short: true,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        env::temp_dir().join(format!("tilog-session-{tag}-{}", std::process::id()))
    }

    #[test]
    fn roundtrips_through_a_file() {
        let dir = temp_dir("roundtrip");
        let session = sample();
        let path = session.save_in(&dir, "work").unwrap();
        assert!(path.ends_with("work.toml"));

        assert_eq!(Session::load_from(&dir, "work").unwrap(), session);
        assert_eq!(list_in(&dir).unwrap(), ["work"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_sessions_without_a_group_key_still_load() {
        let text = "tab = 0\nselected = 0\n\n[[sources]]\npath = \"/x.log\"\n";
        let session: Session = toml::from_str(text).unwrap();
        assert_eq!(session.sources[0].group, "auto");
        assert!(session.sources[0].filters.is_empty());
        assert_eq!(session.sources[0].main_width, None);
        assert!(session.markers.is_empty());
    }

    #[test]
    fn default_sizes_write_nothing_and_old_filters_load_without_a_weight() {
        let mut session = sample();
        session.sources[0].main_width = None;
        for filter in &mut session.sources[0].filters {
            filter.weight = None;
        }
        let text = toml::to_string_pretty(&session).unwrap();
        assert!(
            !text.contains("main_width") && !text.contains("weight"),
            "{text}"
        );
        assert_eq!(toml::from_str::<Session>(&text).unwrap(), session);
    }

    #[test]
    fn missing_session_and_missing_directory() {
        let dir = temp_dir("missing");
        assert!(list_in(&dir).unwrap().is_empty());
        let err = Session::load_from(&dir, "nope").unwrap_err().to_string();
        assert_eq!(err, "no session named \"nope\"");
    }

    #[test]
    fn rejects_names_that_could_escape_the_directory() {
        for bad in ["", "../x", "a/b", ".hidden", "with space"] {
            assert!(validate_name(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(validate_name("prod-deploy_2.1").is_ok());
    }
}
