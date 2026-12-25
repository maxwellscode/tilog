//! Tells the program which commit it is built from (`TILOG_COMMIT`), for the help screen: a build
//! between two releases has the version of the one before. Without git, or from an archive of the
//! source, there is none, and the build goes on without it.

use std::path::Path;
use std::process::Command;

/// As many characters of the commit as `git log --oneline` shows.
const SHORT: usize = 7;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if let Some(commit) = from_git().or_else(from_package) {
        println!("cargo::rustc-env=TILOG_COMMIT={commit}");
    }
}

/// The commit that is checked out. Only of a repository of tilog itself: an unpacked archive may
/// lie in another one (the package of a distribution), whose commit says nothing.
fn from_git() -> Option<String> {
    if !Path::new(".git").exists() {
        return None;
    }
    // Written with every commit and every checkout.
    let log = git(&["rev-parse", "--git-path", "logs/HEAD"])?;
    if Path::new(&log).exists() {
        println!("cargo::rerun-if-changed={log}");
    }
    short(&git(&["rev-parse", "HEAD"])?)
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_string())
}

/// In a package from crates.io, cargo has noted the commit it was made from.
fn from_package() -> Option<String> {
    let info = std::fs::read_to_string(".cargo_vcs_info.json").ok()?;
    let (_, after) = info.split_once("\"sha1\"")?;
    short(after.split('"').nth(1)?)
}

fn short(commit: &str) -> Option<String> {
    let commit = commit.get(..SHORT)?;
    let is_hex = commit.chars().all(|c| c.is_ascii_hexdigit());
    is_hex.then(|| commit.to_string())
}
