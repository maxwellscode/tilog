//! Wildcards in `:add`: `:add /var/log/nginx/*.log` opens every file that matches, as the
//! shell does for `tilog *.log`. `*` stands for any run of characters and `?` for one, in the
//! file name only (not in the folders above it), and hidden files are left out unless the
//! pattern itself starts with a dot.

use std::fs;
use std::io;
use std::path::Path;

/// Whether `text` asks for wildcards: a local path with `*` or `?` in it. A source with a
/// scheme (`cmd:grep x *.log`, `ssh:...`) is never expanded here.
pub fn has_wildcards(text: &str) -> bool {
    !text.contains(':') && text.contains(['*', '?'])
}

/// The files `pattern` matches, sorted, each written as the pattern was (`logs/a.log` for
/// `logs/*.log`, `~/x.log` for `~/*.log`).
pub fn expand(pattern: &str) -> io::Result<Vec<String>> {
    let (folder, name) = match pattern.rfind('/') {
        Some(slash) => (&pattern[..=slash], &pattern[slash + 1..]),
        None => ("", pattern),
    };
    if has_wildcards(folder) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wildcards only work in the file name, not in the folders",
        ));
    }
    let real_folder = crate::completion::expand_home(if folder.is_empty() { "." } else { folder });
    let mut found: Vec<String> = fs::read_dir(&real_folder)?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_file() || kind.is_symlink())
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|file| name.starts_with('.') || !file.starts_with('.'))
        .filter(|file| matches(name, file))
        .filter(|file| Path::new(&real_folder).join(file).is_file())
        .map(|file| format!("{folder}{file}"))
        .collect();
    found.sort();
    Ok(found)
}

/// Whether `name` fits `pattern`, where `*` is any run of characters and `?` one character.
fn matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    // The classic greedy match with one point to go back to: the last `*` and where in the
    // name it started taking characters.
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                // Let the last `*` take one more character and try again from there.
                Some((star_p, star_n)) => {
                    star = Some((star_p, star_n + 1));
                    p = star_p + 1;
                    n = star_n + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_and_question_marks_match_like_the_shell() {
        assert!(matches("*.log", "app.log"));
        assert!(matches("*.log", ".log"));
        assert!(matches("app-?.log", "app-1.log"));
        assert!(matches("a*b*c", "aXbYbZc"));
        assert!(matches("*", "anything"));
        assert!(!matches("*.log", "app.log.1"));
        assert!(!matches("app-?.log", "app-12.log"));
        assert!(!matches("a*b", "acd"));
    }

    #[test]
    fn only_local_paths_with_wildcards_are_expanded() {
        assert!(has_wildcards("logs/*.log"));
        assert!(has_wildcards("app-?.log"));
        assert!(!has_wildcards("app.log"));
        assert!(!has_wildcards("cmd:grep x *.log"));
        assert!(!has_wildcards("ssh:web1:/var/log/*.log"));
    }

    #[test]
    fn expand_lists_the_matching_files_in_order_without_hidden_ones() {
        let dir = std::env::temp_dir().join(format!("tilog-glob-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for file in ["b.log", "a.log", ".hidden.log", "notes.txt"] {
            std::fs::write(dir.join(file), "x\n").unwrap();
        }
        let pattern = format!("{}/*.log", dir.display());
        let found = expand(&pattern).unwrap();
        assert_eq!(
            found,
            [
                format!("{}/a.log", dir.display()),
                format!("{}/b.log", dir.display())
            ]
        );
        let hidden = expand(&format!("{}/.*.log", dir.display())).unwrap();
        assert_eq!(hidden.len(), 1);
        assert!(expand(&format!("{}/*/x.log", dir.display())).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
