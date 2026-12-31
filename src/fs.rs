//! Filesystem helpers: reading directories into sorted entry lists.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    /// Last change, for the list view.
    pub modified: Option<std::time::SystemTime>,
    /// Hidden the way Finder hides it: a dot name, the hidden flag
    /// (`chflags hidden`, or Windows' hidden attribute on a USB drive), or a
    /// Windows system file such as `$RECYCLE.BIN`.
    pub hidden: bool,
}

impl Entry {
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }
}

/// Files Windows keeps on every drive it touches. They usually carry the
/// hidden attribute already; this catches drives where macOS doesn't see it.
const WINDOWS_SYSTEM_FILES: [&str; 4] = [
    "$RECYCLE.BIN",
    "System Volume Information",
    "desktop.ini",
    "Thumbs.db",
];

fn is_hidden(name: &str, own: Option<&fs::Metadata>) -> bool {
    if name.starts_with('.')
        || WINDOWS_SYSTEM_FILES
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
    {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        if own.is_some_and(|m| m.st_flags() & libc::UF_HIDDEN != 0) {
            return true;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = own;
    false
}

/// Read a directory, returning entries sorted with directories first,
/// then case-insensitively by name.
pub fn read_dir(path: &Path, show_hidden: bool) -> std::io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = fs::read_dir(path)?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            // The entry's own metadata. One `stat` per file is enough; only
            // links need a second one, for what they point at.
            let own = e.metadata().ok();
            let is_symlink = own.as_ref().is_some_and(|m| m.is_symlink());
            // fs::metadata follows symlinks, so a link to a dir counts as a dir.
            let meta = if is_symlink {
                fs::metadata(&path).ok()
            } else {
                own.clone()
            };
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            // The entry's own flags, not its link target's.
            let hidden = is_hidden(&name, own.as_ref());
            Some(Entry {
                name,
                path,
                is_dir,
                is_symlink,
                size,
                modified,
                hidden,
            })
        })
        .filter(|e| show_hidden || !e.is_hidden())
        .collect();

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| name_order(&a.name, &b.name))
    });
    Ok(entries)
}

/// Case-insensitive order, without building lowercase copies of the names
/// for every comparison (that was most of the time spent on big folders).
fn name_order(a: &str, b: &str) -> std::cmp::Ordering {
    let lower = |s| str::chars(s).flat_map(char::to_lowercase);
    lower(a).cmp(lower(b))
}

/// What folders are sorted by. Folders always come before files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Name,
    /// Newest first.
    Modified,
    /// Largest first.
    Size,
    /// By kind ("PNG image", "Rust source"…), then name.
    Kind,
}

impl SortBy {
    pub const ALL: [SortBy; 4] = [SortBy::Name, SortBy::Modified, SortBy::Size, SortBy::Kind];

    pub fn name(self) -> &'static str {
        match self {
            SortBy::Name => "name",
            SortBy::Modified => "modified",
            SortBy::Size => "size",
            SortBy::Kind => "kind",
        }
    }

    pub fn named(s: &str) -> Option<SortBy> {
        SortBy::ALL
            .into_iter()
            .find(|b| b.name() == s || (s.len() == 1 && b.name().starts_with(s)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sort {
    pub by: SortBy,
    /// The other way round from the natural order.
    pub reverse: bool,
}

impl Sort {
    /// "size", "modified reverse" …
    fn to_line(self) -> String {
        let rev = if self.reverse { " reverse" } else { "" };
        format!("{}{rev}\n", self.by.name())
    }

    fn from_line(line: &str) -> Option<Sort> {
        let mut words = line.split_whitespace();
        let by = SortBy::named(words.next()?)?;
        Some(Sort {
            by,
            reverse: words.next() == Some("reverse"),
        })
    }

    fn file() -> Option<PathBuf> {
        Some(crate::jump::data_dir()?.join("sort"))
    }

    /// The order fm used last time (name if there is none).
    pub fn load() -> Sort {
        Sort::file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| Sort::from_line(&s))
            .unwrap_or_default()
    }

    /// Remember this order for next time. Failing to save is harmless.
    pub fn save(self) {
        let Some(file) = Sort::file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, self.to_line());
    }
}

/// Each folder's own order, like Finder: sorting a folder changes only
/// that folder. Folders you never sorted use the default order (the one
/// from `:sort default`, or by name).
#[derive(Debug, Clone, Default)]
pub struct Sorts {
    pub default: Sort,
    dirs: std::collections::HashMap<PathBuf, Sort>,
}

impl Sorts {
    fn file() -> Option<PathBuf> {
        Some(crate::jump::data_dir()?.join("sorts.tsv"))
    }

    /// The saved orders. The default comes from the `sort` file, which used
    /// to hold the one order for every folder.
    pub fn load() -> Sorts {
        let mut sorts = Sorts {
            default: Sort::load(),
            dirs: Default::default(),
        };
        let text = Sorts::file().and_then(|f| std::fs::read_to_string(f).ok());
        for line in text.iter().flat_map(|t| t.lines()) {
            if let Some((dir, order)) = line.rsplit_once('\t') {
                if let Some(sort) = Sort::from_line(order) {
                    sorts.dirs.insert(PathBuf::from(dir), sort);
                }
            }
        }
        sorts
    }

    pub fn get(&self, dir: &Path) -> Sort {
        self.dirs.get(dir).copied().unwrap_or(self.default)
    }

    /// Remember `sort` for `dir`, and save.
    pub fn set(&mut self, dir: &Path, sort: Sort) {
        if sort == self.default {
            self.dirs.remove(dir);
        } else {
            self.dirs.insert(dir.to_path_buf(), sort);
        }
        self.save();
    }

    /// Make `sort` the order of every folder you haven't sorted yourself.
    pub fn set_default(&mut self, sort: Sort) {
        self.default = sort;
        sort.save();
        self.dirs.retain(|_, s| *s != sort);
        self.save();
    }

    fn save(&self) {
        let Some(file) = Sorts::file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut lines: Vec<String> = self
            .dirs
            .iter()
            .filter(|(dir, _)| !dir.to_string_lossy().contains(['\t', '\n']))
            .map(|(dir, s)| format!("{}\t{}", dir.display(), s.to_line().trim_end()))
            .collect();
        lines.sort();
        let _ = std::fs::write(file, lines.join("\n") + "\n");
    }
}

/// Sort a listing; folders first, ties broken by name.
pub fn sort(entries: &mut [Entry], sort: Sort) {
    if sort == Sort::default() {
        return; // read_dir already sorts by name
    }
    let kind = |e: &Entry| crate::style::Kind::of(&e.name, e.is_dir).describe(&e.name);
    entries.sort_by(|a, b| {
        let by = match sort.by {
            SortBy::Name => std::cmp::Ordering::Equal,
            SortBy::Modified => b.modified.cmp(&a.modified),
            SortBy::Size => b.size.cmp(&a.size),
            SortBy::Kind => kind(a).cmp(&kind(b)),
        };
        let name = || name_order(&a.name, &b.name);
        let order = if sort.by == SortBy::Name {
            name()
        } else {
            by.then_with(name)
        };
        b.is_dir
            .cmp(&a.is_dir)
            .then(if sort.reverse { order.reverse() } else { order })
    });
}

/// Human-readable file size, e.g. "4.2K", "1.0M".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes}B")
    } else {
        format!("{size:.1}{}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64, secs: u64) -> Entry {
        Entry {
            name: name.into(),
            path: PathBuf::from(name),
            is_dir: dir,
            is_symlink: false,
            size,
            modified: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)),
            hidden: false,
        }
    }

    #[test]
    fn hides_like_finder() {
        let dir = std::env::temp_dir().join(format!("fm-hidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("$RECYCLE.BIN")).unwrap();
        for f in [".env", "desktop.ini", "flagged.txt", "normal.txt"] {
            fs::write(dir.join(f), "").unwrap();
        }
        #[cfg(target_os = "macos")]
        std::process::Command::new("chflags")
            .args(["hidden"])
            .arg(dir.join("flagged.txt"))
            .status()
            .unwrap();
        let shown = read_dir(&dir, false).unwrap();
        let all = read_dir(&dir, true).unwrap();
        let _ = fs::remove_dir_all(&dir);
        #[cfg(target_os = "macos")]
        assert_eq!(names(&shown), ["normal.txt"]);
        assert_eq!(all.len(), 5);
    }

    fn names(v: &[Entry]) -> Vec<&str> {
        v.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn sort_round_trips_as_text() {
        for by in SortBy::ALL {
            for reverse in [false, true] {
                let s = Sort { by, reverse };
                assert_eq!(Sort::from_line(&s.to_line()), Some(s));
            }
        }
        assert_eq!(Sort::from_line("nonsense"), None);
    }

    #[test]
    fn sorts_with_folders_first() {
        let mut v = vec![
            e("b.txt", false, 5, 1),
            e("z", true, 0, 9),
            e("a.png", false, 50, 3),
            e("c", true, 0, 2),
        ];
        sort(
            &mut v,
            Sort {
                by: SortBy::Size,
                reverse: false,
            },
        );
        assert_eq!(names(&v), ["c", "z", "a.png", "b.txt"]);
        sort(
            &mut v,
            Sort {
                by: SortBy::Modified,
                reverse: false,
            },
        );
        assert_eq!(names(&v), ["z", "c", "a.png", "b.txt"]);
        sort(
            &mut v,
            Sort {
                by: SortBy::Name,
                reverse: true,
            },
        );
        assert_eq!(names(&v), ["z", "c", "b.txt", "a.png"]);
        sort(
            &mut v,
            Sort {
                by: SortBy::Kind,
                reverse: false,
            },
        );
        assert_eq!(names(&v), ["c", "z", "a.png", "b.txt"]);
    }
}
