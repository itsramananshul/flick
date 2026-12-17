//! A one-line text field: text, caret and selection. OS-neutral; the
//! window turns keys and the clipboard into these calls and draws the
//! result with DirectWrite (positions there are UTF-16 units).

pub const MAX_CHARS: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    SelectAll,
}

#[derive(Clone, Debug, Default)]
pub struct Field {
    text: String,
    /// Byte offsets on char boundaries.
    caret: usize,
    anchor: usize,
    /// Shown as dots, never copied.
    pub secret: bool,
}

fn prev_char(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |(j, _)| j)
}

fn next_char(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

fn prev_word(s: &str, mut i: usize) -> usize {
    while i > 0 && s[..i].ends_with(char::is_whitespace) {
        i = prev_char(s, i);
    }
    while i > 0 && !s[..i].ends_with(char::is_whitespace) {
        i = prev_char(s, i);
    }
    i
}

fn next_word(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s[i..].starts_with(char::is_whitespace) {
        i = next_char(s, i);
    }
    while i < s.len() && s[i..].starts_with(char::is_whitespace) {
        i = next_char(s, i);
    }
    i
}

impl Field {
    pub fn secret() -> Self {
        Self { secret: true, ..Self::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set(&mut self, s: &str) {
        self.text.clear();
        self.caret = 0;
        self.anchor = 0;
        self.insert(s);
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// What is drawn: the text, or one dot per character.
    pub fn display(&self) -> String {
        if self.secret { "\u{2022}".repeat(self.text.chars().count()) } else { self.text.clone() }
    }

    fn units(&self, byte: usize) -> usize {
        if self.secret { self.text[..byte].chars().count() } else { self.text[..byte].encode_utf16().count() }
    }

    fn byte(&self, units: usize) -> usize {
        let mut n = 0;
        for (i, c) in self.text.char_indices() {
            if n >= units {
                return i;
            }
            n += if self.secret { 1 } else { c.len_utf16() };
        }
        self.text.len()
    }

    /// Caret, as a UTF-16 position in `display()`.
    pub fn caret(&self) -> usize {
        self.units(self.caret)
    }

    /// Selection start and end in `display()` (equal when nothing is selected).
    pub fn selection(&self) -> (usize, usize) {
        let (a, b) = (self.units(self.anchor), self.units(self.caret));
        (a.min(b), a.max(b))
    }

    pub fn place(&mut self, units: usize, extend: bool) {
        self.caret = self.byte(units);
        if !extend {
            self.anchor = self.caret;
        }
    }

    fn take_selection(&mut self) -> bool {
        let (a, b) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        self.text.replace_range(a..b, "");
        self.caret = a;
        self.anchor = a;
        a != b
    }

    /// Typed or pasted text. Line breaks become spaces; other control
    /// characters are dropped; the field holds at most `MAX_CHARS`.
    pub fn insert(&mut self, s: &str) -> bool {
        self.take_selection();
        let room = MAX_CHARS.saturating_sub(self.text.chars().count());
        let clean: String = s
            .chars()
            .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .take(room)
            .collect();
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
        self.anchor = self.caret;
        !clean.is_empty()
    }

    /// The selected text, unless this is a secret field.
    pub fn copy(&self) -> Option<String> {
        let (a, b) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        (!self.secret && a != b).then(|| self.text[a..b].to_string())
    }

    pub fn cut(&mut self) -> Option<String> {
        let out = self.copy()?;
        self.take_selection();
        Some(out)
    }

    /// Returns whether the text changed.
    pub fn key(&mut self, key: Key, shift: bool, ctrl: bool) -> bool {
        let s = &self.text;
        let moved = |to: usize, f: &mut Self| {
            f.caret = to;
            if !shift {
                f.anchor = to;
            }
            false
        };
        let collapsed = self.anchor == self.caret;
        match key {
            Key::Left if !shift && !collapsed => moved(self.anchor.min(self.caret), self),
            Key::Right if !shift && !collapsed => moved(self.anchor.max(self.caret), self),
            Key::Left => moved(if ctrl { prev_word(s, self.caret) } else { prev_char(s, self.caret) }, self),
            Key::Right => moved(if ctrl { next_word(s, self.caret) } else { next_char(s, self.caret) }, self),
            Key::Home => moved(0, self),
            Key::End => moved(self.text.len(), self),
            Key::SelectAll => {
                self.anchor = 0;
                self.caret = self.text.len();
                false
            }
            Key::Backspace | Key::Delete if !collapsed => self.take_selection(),
            Key::Backspace => {
                let from = if ctrl { prev_word(s, self.caret) } else { prev_char(s, self.caret) };
                self.text.replace_range(from..self.caret, "");
                let changed = from != self.caret;
                self.caret = from;
                self.anchor = from;
                changed
            }
            Key::Delete => {
                let to = if ctrl { next_word(s, self.caret) } else { next_char(s, self.caret) };
                self.text.replace_range(self.caret..to, "");
                self.anchor = self.caret;
                to != self.caret
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_moving_and_deleting() {
        let mut f = Field::default();
        f.insert("hello flick");
        assert_eq!(f.caret(), 11);
        f.key(Key::Left, false, true);
        assert_eq!(f.caret(), 6);
        f.key(Key::Backspace, false, false);
        assert_eq!(f.text(), "helloflick");
        f.key(Key::Home, false, false);
        f.key(Key::Right, true, true);
        assert_eq!(f.selection(), (0, 10));
        f.insert("hi");
        assert_eq!(f.text(), "hi");
        f.key(Key::Backspace, false, true);
        assert!(f.is_empty());
    }

    #[test]
    fn utf16_positions_and_surrogates() {
        let mut f = Field::default();
        f.insert("a\u{1F600}b");
        assert_eq!(f.caret(), 4, "the emoji is two UTF-16 units");
        f.key(Key::Left, false, false);
        f.key(Key::Left, false, false);
        assert_eq!(f.caret(), 1);
        f.key(Key::Delete, false, false);
        assert_eq!(f.text(), "ab");
        f.place(4, false);
        assert_eq!(f.caret(), 2, "past the end clamps");
    }

    #[test]
    fn paste_is_one_line_and_bounded() {
        let mut f = Field::default();
        f.insert("open\r\nnotepad\u{7}");
        assert_eq!(f.text(), "open  notepad");
        f.set(&"x".repeat(MAX_CHARS + 10));
        assert_eq!(f.text().len(), MAX_CHARS);
        assert!(!f.insert("y"));
    }

    #[test]
    fn secrets_show_dots_and_never_copy() {
        let mut f = Field::secret();
        f.insert("sk-\u{e9}t");
        assert_eq!(f.display(), "\u{2022}".repeat(5));
        f.key(Key::SelectAll, false, false);
        assert_eq!(f.selection(), (0, 5));
        assert_eq!(f.copy(), None);
        assert_eq!(f.cut(), None);
        assert_eq!(f.text(), "sk-\u{e9}t");
        let mut plain = Field::default();
        plain.insert("notepad");
        plain.key(Key::SelectAll, false, false);
        assert_eq!(plain.cut().as_deref(), Some("notepad"));
        assert!(plain.is_empty());
    }
}
