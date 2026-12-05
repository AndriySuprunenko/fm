//! Vim-style marks: `m a` remembers the current folder and hovered entry
//! under the letter `a`; `' a` goes back there. They are saved to
//! `$XDG_DATA_HOME/fm/bookmarks.tsv` (default `~/.local/share/fm/`) as
//! `key<TAB>folder<TAB>hovered` lines, so they survive restarts.

use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub dir: PathBuf,
    /// The entry the cursor was on, to put it back there.
    pub hovered: Option<PathBuf>,
}

pub struct Bookmarks {
    marks: BTreeMap<char, Bookmark>,
    /// None = keep in memory only (tests).
    file: Option<PathBuf>,
}

/// Can `c` name a bookmark? Letters and digits, like vim.
pub fn valid_key(c: char) -> bool {
    c.is_alphanumeric()
}

impl Bookmarks {
    pub fn in_memory() -> Self {
        Bookmarks {
            marks: BTreeMap::new(),
            file: None,
        }
    }

    /// Load the bookmarks file. Tests never touch the real file.
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::in_memory();
        }
        let Some(file) = crate::jump::data_dir().map(|d| d.join("bookmarks.tsv")) else {
            return Self::in_memory();
        };
        let mut b = Bookmarks {
            marks: BTreeMap::new(),
            file: Some(file.clone()),
        };
        if let Ok(text) = std::fs::read_to_string(&file) {
            b.parse(&text);
        }
        b
    }

    fn parse(&mut self, text: &str) {
        for line in text.lines() {
            let mut parts = line.split('\t');
            let (Some(key), Some(dir)) = (parts.next(), parts.next()) else {
                continue;
            };
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                continue;
            };
            let hovered = parts.next().filter(|h| !h.is_empty()).map(PathBuf::from);
            self.marks.insert(
                c,
                Bookmark {
                    dir: PathBuf::from(dir),
                    hovered,
                },
            );
        }
    }

    fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let mut out = String::new();
        for (c, b) in &self.marks {
            let ok = |p: &PathBuf| {
                p.to_str()
                    .filter(|s| !s.contains(['\t', '\n']))
                    .map(str::to_owned)
            };
            let Some(dir) = ok(&b.dir) else { continue };
            let hovered = b.hovered.as_ref().and_then(ok).unwrap_or_default();
            out.push_str(&format!("{c}\t{dir}\t{hovered}\n"));
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = file.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, out)
            .and_then(|_| std::fs::rename(&tmp, file))
            .map_err(|e| e.to_string())
    }

    pub fn set(&mut self, key: char, mark: Bookmark) -> Result<(), String> {
        self.marks.insert(key, mark);
        self.save()
    }

    pub fn get(&self, key: char) -> Option<&Bookmark> {
        self.marks.get(&key)
    }

    /// Returns false if there was no such bookmark.
    pub fn remove(&mut self, key: char) -> Result<bool, String> {
        let had = self.marks.remove(&key).is_some();
        if had {
            self.save()?;
        }
        Ok(had)
    }

    pub fn iter(&self) -> impl Iterator<Item = (char, &Bookmark)> {
        self.marks.iter().map(|(c, b)| (*c, b))
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_remove_and_parse() {
        let mut b = Bookmarks::in_memory();
        let m = Bookmark {
            dir: "/tmp".into(),
            hovered: Some("/tmp/x".into()),
        };
        b.set('a', m.clone()).unwrap();
        assert_eq!(b.get('a'), Some(&m));
        assert_eq!(b.remove('a'), Ok(true));
        assert_eq!(b.remove('a'), Ok(false));

        b.parse("w\t/work\t/work/src\nh\t/home\t\nbad line\nxy\t/nope\t\n");
        let keys: Vec<char> = b.iter().map(|(c, _)| c).collect();
        assert_eq!(keys, ['h', 'w']);
        assert_eq!(b.get('h').unwrap().hovered, None);
        assert_eq!(
            b.get('w').unwrap().hovered,
            Some(PathBuf::from("/work/src"))
        );
        assert!(valid_key('a') && valid_key('7') && !valid_key('\'') && !valid_key(' '));
    }
}
