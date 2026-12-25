use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// A single-line text box.
///
/// Stored as `Vec<char>` rather than `String`: a Rust `String` is UTF-8 bytes, and one visible
/// character can take 1 to 4 bytes. Indexing by byte would put the cursor in the middle of a
/// character. A `char` is one Unicode scalar value, so "cursor position" is a plain index.
#[derive(Default)]
pub struct InputBox {
    chars: Vec<char>,
    /// Index of the character the cursor is in front of (0..=chars.len()).
    cursor: usize,
}

impl InputBox {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Returns the current text and leaves the box empty.
    pub fn take(&mut self) -> String {
        let text = self.text();
        self.clear();
        text
    }

    /// Replaces the text and puts the cursor at the end.
    pub fn set(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.cursor = self.chars.len();
    }

    /// Puts `text` in at the cursor, as if it had been typed. The box has one line, so a line
    /// break (or a tab) in it becomes a space.
    pub fn insert(&mut self, text: &str) {
        let typed: Vec<char> = one_line(text).chars().collect();
        let end = self.cursor + typed.len();
        self.chars.splice(self.cursor..self.cursor, typed);
        self.cursor = end;
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.cursor = 0;
    }

    /// Applies an editing key. Keys that aren't editing keys are ignored. Besides typing and
    /// the arrows, the keys of a shell: Home/End and Ctrl+A/E move to the ends, Ctrl+U and
    /// Ctrl+K delete to them, Ctrl+W and Alt+Backspace delete back to the last `/` or space (a
    /// folder of a path at a time).
    pub fn handle_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.chars.len(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.chars.len(),
            KeyCode::Char('u') if ctrl => {
                self.chars.drain(..self.cursor);
                self.cursor = 0;
            }
            KeyCode::Char('k') if ctrl => self.chars.truncate(self.cursor),
            KeyCode::Char('w') if ctrl => self.delete_word(),
            KeyCode::Backspace if alt => self.delete_word(),
            // A match *guard* (`if ...`): only plain typing, not Ctrl+x or Alt+x shortcuts.
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.chars.insert(self.cursor, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.chars.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < self.chars.len() => {
                self.chars.remove(self.cursor);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.chars.len()),
            _ => {}
        }
    }

    /// Deletes back from the cursor over separators (`/`, spaces), then to the one before:
    /// `load ~/ops/prod.toml` becomes `load ~/ops/`, then `load ~/`.
    fn delete_word(&mut self) {
        let is_separator = |c: char| c == '/' || c.is_whitespace();
        let mut start = self.cursor;
        while start > 0 && is_separator(self.chars[start - 1]) {
            start -= 1;
        }
        while start > 0 && !is_separator(self.chars[start - 1]) {
            start -= 1;
        }
        self.chars.drain(start..self.cursor);
        self.cursor = start;
    }
}

/// Pasted `text` as one line: without the line breaks around it, and with every other control
/// character as a space.
pub fn one_line(text: &str) -> String {
    let inner = text.trim_matches(['\r', '\n']);
    inner.replace("\r\n", " ").replace(char::is_control, " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(input: &mut InputBox, code: KeyCode) {
        input.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn the_shell_keys_edit_a_path() {
        let ctrl = |input: &mut InputBox, c: char| {
            input.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
        };
        let mut input = InputBox::default();
        input.set("save ~/.config/tilog/sessions/prod.toml");
        ctrl(&mut input, 'w');
        assert_eq!(input.text(), "save ~/.config/tilog/sessions/");
        ctrl(&mut input, 'w');
        assert_eq!(input.text(), "save ~/.config/tilog/");
        input.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT));
        assert_eq!(input.text(), "save ~/.config/");

        // Ctrl+A to the start, Ctrl+K deletes to the end; Ctrl+E, Ctrl+U clears it all.
        ctrl(&mut input, 'a');
        for _ in 0.."save ".len() {
            press(&mut input, KeyCode::Right);
        }
        ctrl(&mut input, 'k');
        assert_eq!(input.text(), "save ");
        ctrl(&mut input, 'e');
        ctrl(&mut input, 'u');
        assert_eq!((input.text().as_str(), input.cursor()), ("", 0));
    }

    #[test]
    fn edits_in_the_middle_with_multibyte_characters() {
        let mut input = InputBox::default();
        for c in "/gäto".chars() {
            press(&mut input, KeyCode::Char(c));
        }
        press(&mut input, KeyCode::Left);
        press(&mut input, KeyCode::Left);
        press(&mut input, KeyCode::Backspace); // removes 'ä'
        press(&mut input, KeyCode::Char('o'));
        assert_eq!(input.text(), "/goto");
        assert_eq!(input.cursor(), 3);
        assert_eq!(input.take(), "/goto");
        assert_eq!(input.text(), "");
    }

    #[test]
    fn pasted_text_goes_in_at_the_cursor_on_one_line() {
        let mut input = InputBox::default();
        input.set("add .gz");
        for _ in 0..3 {
            press(&mut input, KeyCode::Left);
        }
        input.insert("/var/log/a\r\nb\tc\n");
        assert_eq!(input.text(), "add /var/log/a b c.gz");
        press(&mut input, KeyCode::Char('!')); // the cursor is after what was pasted
        assert_eq!(input.text(), "add /var/log/a b c!.gz");
    }

    #[test]
    fn ctrl_combinations_do_not_type() {
        let mut input = InputBox::default();
        input.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert_eq!(input.text(), "");
    }
}
