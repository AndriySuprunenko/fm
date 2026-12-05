//! A one-line text editor with a cursor, used for the `/` `:` rename and
//! create prompts. Supports readline-style keys.

#[derive(Default)]
pub struct LineEdit {
    text: String,
    /// Byte offset, always on a char boundary.
    cursor: usize,
}

impl LineEdit {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replace the text and put the cursor at char index `cursor_chars`.
    pub fn set(&mut self, text: &str, cursor_chars: usize) {
        self.text = text.to_string();
        self.cursor = self
            .text
            .char_indices()
            .nth(cursor_chars)
            .map_or(self.text.len(), |(i, _)| i);
    }

    pub fn clear(&mut self) {
        self.set("", 0);
    }

    pub fn take(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.text)
    }

    /// Text before and after the cursor, for drawing.
    pub fn split(&self) -> (&str, &str) {
        self.text.split_at(self.cursor)
    }

    fn prev_boundary(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }

    pub fn insert(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    /// Handle an editing key token. Returns false if the key isn't an edit key.
    pub fn handle(&mut self, token: &str) -> bool {
        match token {
            "<BS>" => {
                let start = self.prev_boundary();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            "<Del>" | "<C-d>" => {
                let end = self.next_boundary();
                self.text.replace_range(self.cursor..end, "");
            }
            "<Left>" | "<C-b>" => self.cursor = self.prev_boundary(),
            "<Right>" | "<C-f>" => self.cursor = self.next_boundary(),
            "<Home>" | "<C-a>" => self.cursor = 0,
            "<End>" | "<C-e>" => self.cursor = self.text.len(),
            "<C-u>" => {
                self.text.replace_range(..self.cursor, "");
                self.cursor = 0;
            }
            "<C-k>" => self.text.truncate(self.cursor),
            "<C-w>" => {
                // Delete the word before the cursor (and spaces before it).
                let before = &self.text[..self.cursor];
                let trimmed = before.trim_end();
                let start = trimmed
                    .rfind(|c: char| c.is_whitespace() || c == '/' || c == '.')
                    .map_or(0, |i| i + 1);
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            "<Space>" => self.insert(" "),
            t if t.chars().count() == 1 => self.insert(t),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(start: &str, cursor: usize, keys: &[&str]) -> String {
        let mut l = LineEdit::default();
        l.set(start, cursor);
        for k in keys {
            l.handle(k);
        }
        let (a, b) = l.split();
        format!("{a}|{b}")
    }

    #[test]
    fn editing() {
        assert_eq!(edit("", 0, &["a", "b", "<Left>", "x"]), "ax|b");
        assert_eq!(edit("hello", 5, &["<BS>", "<Home>", "<Del>"]), "|ell");
        assert_eq!(edit("päß", 3, &["<BS>", "<Left>", "<BS>"]), "|ä");
        assert_eq!(edit("foo bar", 7, &["<C-w>"]), "foo |");
        assert_eq!(edit("report.txt", 6, &["<C-u>", "x"]), "x|.txt");
        assert_eq!(edit("abc", 1, &["<C-k>", "<Space>"]), "a |");
    }
}
