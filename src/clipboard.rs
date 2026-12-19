//! Copying text to the system clipboard.
//!
//! On the local machine the platform's own tool does it: `pbcopy` on macOS, `wl-copy`, `xclip`
//! or `xsel` on Linux, and Windows' own `clip.exe` on Windows and in WSL (so the text lands
//! where Windows programs paste from).
//! Over ssh those would fill the clipboard of the *remote* machine, so there, and anywhere no
//! tool is found, the terminal is asked to do it with an OSC 52 escape sequence, which most
//! modern terminals (iTerm2, kitty, WezTerm, Alacritty, tmux with `set-clipboard on`) honor.

use std::env;
use std::io::{self, Write};
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

/// How the text got to the clipboard.
#[derive(Debug, PartialEq, Eq)]
pub enum Via {
    /// A program put it there: that one is sure.
    Program(&'static str),
    /// The terminal was asked to (OSC 52). Whether it did, nothing tells.
    Terminal,
}

/// The key that makes a mouse drag select with the terminal instead of tilog.
pub fn terminal_selection_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "Option"
    } else {
        "Shift"
    }
}

/// Puts `text` on the clipboard, and says how.
pub fn copy(text: &str) -> Result<Via> {
    if text.is_empty() {
        bail!("nothing selected");
    }
    let over_ssh = env::var_os("SSH_CONNECTION").is_some() || env::var_os("SSH_TTY").is_some();
    if !over_ssh {
        for tool in local_tools() {
            let bytes = match tool.input {
                Input::Utf8 => text.as_bytes().to_vec(),
                Input::Utf16 => utf16_for_clip(text),
            };
            if pipe_bytes(tool.program, tool.args, &bytes).is_ok() {
                return Ok(Via::Program(tool.name));
            }
        }
    }
    // The terminal's own clipboard. There is no answer to wait for: if the terminal ignores it,
    // nothing happens, and this is as far as we can tell.
    let mut stdout = io::stdout();
    stdout.write_all(osc52(text).as_bytes())?;
    stdout.flush()?;
    Ok(Via::Terminal)
}

/// A clipboard program: how to run it and what it reads.
struct Tool {
    /// What the status line calls it.
    name: &'static str,
    program: &'static str,
    args: &'static [&'static str],
    input: Input,
}

/// The text encoding a clipboard program reads on its stdin.
#[derive(Clone, Copy)]
enum Input {
    Utf8,
    /// Windows' `clip.exe`: plain UTF-8 would be read in the console's code page.
    Utf16,
}

const fn tool(name: &'static str, args: &'static [&'static str]) -> Tool {
    Tool {
        name,
        program: name,
        args,
        input: Input::Utf8,
    }
}

/// `clip.exe` by name, found on the `PATH`.
const CLIP: Tool = Tool {
    name: "clip.exe",
    program: "clip.exe",
    args: &[],
    input: Input::Utf16,
};

/// `clip.exe` where WSL mounts Windows, for when Windows' folders are left off the `PATH`
/// (`appendWindowsPath = false` in `/etc/wsl.conf`).
const CLIP_MOUNTED: Tool = Tool {
    name: "clip.exe",
    program: "/mnt/c/Windows/System32/clip.exe",
    args: &[],
    input: Input::Utf16,
};

/// The clipboard programs to try on this system, best first.
fn local_tools() -> Vec<Tool> {
    if cfg!(target_os = "macos") {
        return vec![tool("pbcopy", &[])];
    }
    if cfg!(windows) {
        return vec![CLIP];
    }
    let mut tools = Vec::new();
    // In WSL the Linux tools are usually missing, or fill a clipboard Windows doesn't see.
    if in_wsl() {
        tools.extend([CLIP, CLIP_MOUNTED]);
    }
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        tools.push(tool("wl-copy", &[]));
    }
    tools.push(tool("xclip", &["-selection", "clipboard"]));
    tools.push(tool("xsel", &["--clipboard", "--input"]));
    tools
}

/// Whether tilog runs in the Windows Subsystem for Linux (WSL sets these in every process).
fn in_wsl() -> bool {
    env::var_os("WSL_DISTRO_NAME").is_some() || env::var_os("WSL_INTEROP").is_some()
}

/// `text` as `clip.exe` reads it without mangling anything beyond ASCII: UTF-16 (little
/// endian) after a byte order mark. Plain UTF-8 would be read in the console's code page.
fn utf16_for_clip(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// Runs `program` with `bytes` on its stdin.
fn pipe_bytes(program: &str, args: &[&str], bytes: &[u8]) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(bytes)?;
    } // closing stdin tells the program the text is complete
    if !child.wait()?.success() {
        bail!("{program} failed");
    }
    Ok(())
}

/// The escape sequence that asks a terminal to put `text` on the clipboard.
fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

/// Standard base64 with padding. Small enough to write here instead of adding a dependency.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        // Up to three bytes make one 24-bit group, written as four 6-bit characters.
        let group = chunk.iter().enumerate().fold(0u32, |acc, (i, &byte)| {
            acc | u32::from(byte) << (16 - 8 * i)
        });
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(
                    ALPHABET[(group >> (18 - 6 * i) & 0x3f) as usize],
                ));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_rfc_4648_examples() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), encoded, "for {plain:?}");
        }
        assert_eq!(base64("ä€".as_bytes()), "w6Tigqw=");
    }

    #[test]
    fn clip_exe_gets_utf16_with_a_byte_order_mark() {
        assert_eq!(utf16_for_clip("Aä"), [0xff, 0xfe, 0x41, 0x00, 0xe4, 0x00]);
        assert_eq!(utf16_for_clip("🙂").len(), 2 + 4, "a surrogate pair");
    }

    #[test]
    fn the_osc52_sequence_has_the_right_shape() {
        assert_eq!(osc52("hi"), "\x1b]52;c;aGk=\x07");
    }

    #[test]
    fn each_platform_has_its_own_clipboard_program() {
        let first = local_tools().first().map(|tool| tool.name);
        if cfg!(target_os = "macos") {
            assert_eq!(first, Some("pbcopy"));
        } else if cfg!(windows) || in_wsl() {
            assert_eq!(first, Some("clip.exe"));
        } else {
            assert!(matches!(first, Some("wl-copy" | "xclip")));
        }
    }

    #[test]
    fn nothing_selected_is_an_error() {
        assert!(copy("").is_err());
    }

    #[test]
    fn a_missing_tool_is_an_error_not_a_panic() {
        assert!(pipe_bytes("tilog-no-such-clipboard-tool", &[], b"x").is_err());
    }
}
