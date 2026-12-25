//! Searching a file (or counting its lines, to go to one) beyond the lines that are loaded: from where they end, in the direction of
//! the search, and then round the end (or the start) of the file. `less` does the same; it only
//! doesn't let you go on meanwhile.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;

use crate::background::Stop;
use crate::highlight::Highlight;
use crate::history;

/// Lines read per step while searching backwards.
const STEP: usize = 8192;

/// Bytes read per step while counting lines.
const COUNT_CHUNK: usize = 1 << 20;

/// What is left to search of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Beyond {
    pub path: String,
    pub forward: bool,
    /// The bytes to search first, and those after going round.
    pub ahead: Range<u64>,
    pub around: Range<u64>,
}

/// The line that was found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// The byte offset it starts at.
    pub offset: u64,
    /// The search went round to find it.
    pub wrapped: bool,
}

impl Beyond {
    /// The nearest line with a match of `highlight`. `None` if there is none, or `stop` was
    /// asked for.
    pub fn search(&self, highlight: &Highlight, stop: &Stop) -> io::Result<Option<Hit>> {
        for (range, wrapped) in [(&self.ahead, false), (&self.around, true)] {
            let found = if self.forward {
                first_match(&self.path, range.clone(), highlight, stop)?
            } else {
                last_match(&self.path, range.clone(), highlight, stop)?
            };
            if let Some(offset) = found {
                return Ok(Some(Hit { offset, wrapped }));
            }
        }
        Ok(None)
    }
}

fn first_match(
    path: &str,
    range: Range<u64>,
    highlight: &Highlight,
    stop: &Stop,
) -> io::Result<Option<u64>> {
    let mut found = None;
    history::each_line(path, range, |offset, line| {
        if highlight.is_match(line) {
            found = Some(offset);
        }
        found.is_none() && !stop.is_asked()
    })?;
    Ok(found)
}

/// Reads a stretch of lines at a time, from the end of `range` back, each of them forwards.
fn last_match(
    path: &str,
    range: Range<u64>,
    highlight: &Highlight,
    stop: &Stop,
) -> io::Result<Option<u64>> {
    let mut file = File::open(path)?;
    let mut end = range.end.min(file.metadata()?.len());
    while end > range.start && !stop.is_asked() {
        let start = history::start_of_last_lines(&mut file, end, STEP)?.max(range.start);
        let mut found = None;
        history::each_line(path, start..end, |offset, line| {
            if highlight.is_match(line) {
                found = Some(offset);
            }
            !stop.is_asked()
        })?;
        if found.is_some() {
            return Ok(found);
        }
        end = start;
    }
    Ok(None)
}

/// A line of a file by its number, where only a part of the file is loaded.
#[derive(Debug, Clone, PartialEq)]
pub struct LineInFile {
    pub path: String,
    /// Line 1 starts at this byte (0, or where `:clear` cut).
    pub floor: u64,
    pub line: u64,
}

impl LineInFile {
    /// Where the line starts. `None` if the file has fewer lines, or `stop` was asked for.
    pub fn find(&self, stop: &Stop) -> io::Result<Option<Hit>> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.floor))?;
        let (mut at, mut left) = (self.floor, self.line.saturating_sub(1));
        let mut chunk = vec![0; COUNT_CHUNK];
        while !stop.is_asked() {
            let read = file.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            // The line starts here, and there is something of it.
            if left == 0 {
                return Ok(Some(Hit {
                    offset: at,
                    wrapped: false,
                }));
            }
            let bytes = &chunk[..read];
            let ends = memchr::memchr_iter(b'\n', bytes).count() as u64;
            if ends < left {
                left -= ends;
                at += read as u64;
                continue;
            }
            let last = usize::try_from(left - 1).unwrap_or(usize::MAX);
            let end = memchr::memchr_iter(b'\n', bytes).nth(last).unwrap_or(0);
            at += end as u64 + 1;
            left = 0;
            file.seek(SeekFrom::Start(at))?;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_found_by_its_number() {
        let path = numbered("number", 200_000); // more than one chunk
        let find = |line, floor| {
            let there = LineInFile {
                path: path.clone(),
                floor,
                line,
            };
            let hit = there.find(&Stop::asked(false)).unwrap();
            hit.map(|hit| hit.offset)
        };
        let len = std::fs::metadata(&path).unwrap().len();
        assert_eq!(find(1, 0), Some(0));
        assert_eq!(find(8, 0), Some(70));
        assert_eq!(find(1, 70), Some(70), "counted from the floor");
        assert_eq!(find(3, 70), Some(90));
        assert_eq!(
            find(200_000, 0),
            Some(len - 12),
            "`line 199999` and its end"
        );
        assert_eq!(find(200_001, 0), None);
        // Chunk borders: every line around the first one.
        for line in 95_000..95_400 {
            let offset = 10_000 * 10 + (line - 10_001) * 11;
            assert_eq!(find(line, 0), Some(offset), "line {line}");
        }
        std::fs::remove_file(&path).unwrap();
    }

    /// A file of `count` lines, 10 bytes each: `line 0000`, `line 0001`, ...
    fn numbered(tag: &str, count: usize) -> String {
        let path =
            std::env::temp_dir().join(format!("tilog-search-{tag}-{}.log", std::process::id()));
        let text: String = (0..count).map(|n| format!("line {n:04}\n")).collect();
        std::fs::write(&path, text).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn it_finds_the_nearest_line_each_way_and_goes_round() {
        // More lines than one step back, so a match may be several steps away.
        let path = numbered("ways", 20_000);
        let search = |forward, ahead: Range<u64>, around: Range<u64>, text: &str| {
            let beyond = Beyond {
                path: path.clone(),
                forward,
                ahead,
                around,
            };
            let hit = beyond.search(&Highlight::literal(text), &Stop::asked(false));
            hit.unwrap().map(|hit| (hit.offset, hit.wrapped))
        };
        let bytes = 9999 * 10; // the lines up to `line 9999`, which all have 10 bytes
        // `0 0007` is in no line; `line 0007` is in one; `0007` too.
        assert_eq!(search(false, 0..bytes, 0..0, "0007"), Some((70, false)));
        assert_eq!(search(false, 0..bytes, 0..0, "line 000"), Some((90, false)));
        assert_eq!(
            search(true, 50..bytes, 0..50, "line 000"),
            Some((50, false))
        );
        assert_eq!(
            search(true, 100..bytes, 0..100, "line 0007"),
            Some((70, true))
        );
        assert_eq!(
            search(false, 0..50, 50..bytes, "line 0007"),
            Some((70, true))
        );
        assert_eq!(search(false, 0..bytes, 0..0, "nowhere"), None);
        // Up to the end of the file, wherever that is by now.
        let last = search(true, bytes..u64::MAX, 0..0, "line 19999");
        assert_eq!(last, Some((10_000 * 10 + 9_999 * 11, false)));
        assert_eq!(search(false, 0..u64::MAX, 0..0, "line 19999"), last);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn it_stops_when_nobody_waits_and_a_missing_file_is_an_error() {
        let path = numbered("stop", 100);
        let mut beyond = Beyond {
            path: path.clone(),
            forward: true,
            ahead: 0..u64::MAX,
            around: 0..0,
        };
        let text = Highlight::literal("nowhere");
        assert_eq!(beyond.search(&text, &Stop::asked(true)).unwrap(), None);
        beyond.forward = false;
        assert_eq!(beyond.search(&text, &Stop::asked(true)).unwrap(), None);
        std::fs::remove_file(&path).unwrap();
        assert!(beyond.search(&text, &Stop::asked(false)).is_err());
    }
}
