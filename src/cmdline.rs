//! The `:` command line's completion and the `:` / `/` history.

use std::path::{Path, PathBuf};

/// Commands offered by completion: name, other names, what it does.
pub const COMMANDS: &[(&str, &[&str], &str)] = &[
    ("cd", &[], "go to a folder (a file: its folder)"),
    (
        "open",
        &["e", "edit"],
        "open a file in its app, or a folder",
    ),
    ("tabnew", &["tabe"], "open a new tab, here or at a path"),
    ("tabclose", &["tabc"], "close the tab"),
    ("hidden", &[], "show / hide hidden files"),
    ("marks", &[], "list bookmarks and pick one"),
    (
        "delmarks",
        &["delm", "delmarks!"],
        "delete bookmarks (! = all)",
    ),
    ("undo", &["u"], "undo the last file operation"),
    ("redo", &["red"], "redo"),
    ("undolist", &["undol"], "what can be undone and redone"),
    ("extract", &[], "extract the marked / hovered archives here"),
    ("compress", &["zip"], "zip the marked / hovered items"),
    (
        "wallpaper",
        &["background"],
        "set the image as desktop picture",
    ),
    ("sort", &[], "sort this folder"),
    ("view", &[], "columns, grid or split view"),
    (
        "settings",
        &["prefs", "preferences"],
        "open the Settings window",
    ),
    ("config", &[], "open the config file"),
    ("source", &[], "reload the config"),
    ("help", &["h"], "show every key"),
    ("quit", &["q", "qa"], "quit fm"),
];

const SORTS: &[(&str, &str)] = &[
    ("name", "A to Z (again: Z to A)"),
    ("modified", "newest first"),
    ("size", "largest first"),
    ("kind", "by type"),
    ("reverse", "reverse the order"),
    ("default", "use this order for every folder"),
];

const VIEWS: &[(&str, &str)] = &[
    ("columns", "parent / current / preview"),
    ("grid", "icons and thumbnails"),
    ("split", "two folders side by side"),
];

/// Most items a list keeps (the popup scrolls through them).
const MAX_ITEMS: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Replaces the line from `Completion::start` to the end.
    pub insert: String,
    /// What the popup shows.
    pub label: String,
    pub desc: &'static str,
}

#[derive(Debug, Default)]
pub struct Completion {
    /// Byte offset in the line where the completed word starts.
    pub start: usize,
    pub items: Vec<Candidate>,
    /// The item Tab put into the line, if any.
    pub selected: Option<usize>,
}

impl Completion {
    /// Tab (`step` 1) or Shift-Tab (-1): the next item. Returns the new
    /// line text.
    pub fn step(&mut self, line: &str, step: isize) -> Option<String> {
        let n = self.items.len() as isize;
        if n == 0 {
            return None;
        }
        let next = match self.selected {
            None if step < 0 => n - 1,
            None => 0,
            Some(i) => (i as isize + step).rem_euclid(n),
        } as usize;
        self.selected = Some(next);
        let keep = line.get(..self.start).unwrap_or(line);
        Some(format!("{keep}{}", self.items[next].insert))
    }
}

/// What can complete `line`. With `forced` (Tab pressed), an empty line
/// lists every command; otherwise there is nothing to show until a
/// letter is typed.
pub fn complete(line: &str, cwd: &Path, show_hidden: bool, forced: bool) -> Option<Completion> {
    let Some((cmd, rest)) = line.split_once(' ') else {
        if line.is_empty() && !forced {
            return None;
        }
        let items: Vec<Candidate> = COMMANDS
            .iter()
            .filter(|(name, aliases, _)| {
                name.starts_with(line) || aliases.iter().any(|a| a.starts_with(line))
            })
            .map(|(name, _, desc)| Candidate {
                insert: name.to_string(),
                label: name.to_string(),
                desc,
            })
            .collect();
        return finish(0, line, items);
    };
    let arg = rest.trim_start();
    let start = line.len() - arg.len();
    let words = |list: &[(&'static str, &'static str)]| {
        list.iter()
            .filter(|(w, _)| w.starts_with(arg))
            .map(|(w, d)| Candidate {
                insert: w.to_string(),
                label: w.to_string(),
                desc: d,
            })
            .collect()
    };
    let items = match cmd {
        "cd" | "open" | "e" | "edit" => paths(arg, cwd, show_hidden, true),
        "tabnew" | "tabe" => paths(arg, cwd, show_hidden, false),
        "sort" => words(SORTS),
        "view" => words(VIEWS),
        _ => return None,
    };
    finish(start, arg, items)
}

/// No list when nothing matches, or when the only match is already typed.
fn finish(start: usize, typed: &str, items: Vec<Candidate>) -> Option<Completion> {
    match items.as_slice() {
        [] => None,
        [one] if one.insert == typed => None,
        _ => Some(Completion {
            start,
            items,
            selected: None,
        }),
    }
}

/// Folders (and with `files`, files) whose name starts with the last part
/// of `arg`, in any case. Folders come first and end in `/`.
fn paths(arg: &str, cwd: &Path, show_hidden: bool, files: bool) -> Vec<Candidate> {
    let (dir_part, prefix) = match arg.rfind('/') {
        Some(i) => (&arg[..=i], &arg[i + 1..]),
        None => ("", arg),
    };
    let dir = if dir_part.is_empty() {
        cwd.to_path_buf()
    } else {
        expand(dir_part, cwd)
    };
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let lower = prefix.to_lowercase();
    let show_hidden = show_hidden || prefix.starts_with('.');
    let mut names: Vec<(bool, String)> = rd
        .flatten()
        .map(|e| {
            (
                e.path().is_dir(),
                e.file_name().to_string_lossy().into_owned(),
            )
        })
        .filter(|(dir, n)| {
            (*dir || files)
                && n.to_lowercase().starts_with(&lower)
                && (show_hidden || !n.starts_with('.'))
        })
        .collect();
    names.sort_by_key(|(dir, n)| (!dir, n.to_lowercase()));
    names.truncate(MAX_ITEMS);
    names
        .into_iter()
        .map(|(dir, n)| {
            let slash = if dir { "/" } else { "" };
            Candidate {
                insert: format!("{dir_part}{n}{slash}"),
                label: format!("{n}{slash}"),
                desc: "",
            }
        })
        .collect()
}

fn expand(p: &str, cwd: &Path) -> PathBuf {
    let home = || {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
    };
    let path = if p == "~" || p == "~/" {
        home()
    } else if let Some(rest) = p.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(p)
    };
    if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    }
}

/// Lines typed at a prompt, oldest first, kept across runs. Up recalls
/// older lines that start with what was typed before the first Up, like
/// vim.
#[derive(Default)]
pub struct History {
    items: Vec<String>,
    file: Option<PathBuf>,
    /// Index into `items` while browsing.
    pos: Option<usize>,
    /// The line as it was before the first Up.
    draft: String,
}

const MAX_HISTORY: usize = 500;

impl History {
    /// Load `name` from fm's data folder (`~/.local/share/fm`).
    pub fn load(name: &str) -> Self {
        let file = crate::jump::data_dir().map(|d| d.join(name));
        let items = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|s| {
                s.lines()
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        History {
            items,
            file,
            ..Default::default()
        }
    }

    /// Remember a submitted line (a repeat moves to the end).
    pub fn push(&mut self, line: &str) {
        self.reset();
        let line = line.trim();
        if line.is_empty() || line.contains('\n') {
            return;
        }
        self.items.retain(|l| l != line);
        self.items.push(line.to_string());
        if self.items.len() > MAX_HISTORY {
            self.items.drain(..self.items.len() - MAX_HISTORY);
        }
        if let Some(file) = &self.file {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(file, self.items.join("\n") + "\n");
        }
    }

    /// Stop browsing (the next Up starts from the newest line again).
    pub fn reset(&mut self) {
        self.pos = None;
    }

    /// Up: the next older line starting with the draft.
    pub fn older(&mut self, current: &str) -> Option<String> {
        let end = match self.pos {
            None => {
                self.draft = current.to_string();
                self.items.len()
            }
            Some(p) => p,
        };
        let i = self.items[..end]
            .iter()
            .rposition(|l| l.starts_with(&self.draft))?;
        self.pos = Some(i);
        Some(self.items[i].clone())
    }

    /// Down: the next newer line, and finally the draft again.
    pub fn newer(&mut self) -> Option<String> {
        let p = self.pos?;
        match self.items[p + 1..]
            .iter()
            .position(|l| l.starts_with(&self.draft))
        {
            Some(j) => {
                self.pos = Some(p + 1 + j);
                Some(self.items[p + 1 + j].clone())
            }
            None => {
                self.pos = None;
                Some(self.draft.clone())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(c: Option<Completion>) -> Vec<String> {
        c.map(|c| c.items.into_iter().map(|i| i.label).collect())
            .unwrap_or_default()
    }

    #[test]
    fn completes_command_names() {
        let cwd = Path::new("/");
        assert_eq!(
            labels(complete("ta", cwd, false, false)),
            ["tabnew", "tabclose"]
        );
        assert_eq!(labels(complete("zi", cwd, false, false)), ["compress"]);
        assert!(complete("", cwd, false, false).is_none());
        assert_eq!(
            complete("", cwd, false, true).unwrap().items.len(),
            COMMANDS.len()
        );
        // Fully typed: nothing left to offer.
        assert!(complete("settings", cwd, false, false).is_none());
    }

    #[test]
    fn completes_arguments() {
        let cwd = Path::new("/");
        assert_eq!(labels(complete("sort m", cwd, false, false)), ["modified"]);
        assert_eq!(
            labels(complete("view ", cwd, false, false)),
            ["columns", "grid", "split"]
        );
        let tmp = std::env::temp_dir().join(format!("fm-cmdline-{}", std::process::id()));
        for d in ["Docs", "downloads", "music", ".hidden"] {
            std::fs::create_dir_all(tmp.join(d)).unwrap();
        }
        std::fs::write(tmp.join("dfile"), "").unwrap();
        // Folders first, then files; :tabnew only wants folders.
        assert_eq!(
            labels(complete("cd d", &tmp, false, false)),
            ["Docs/", "downloads/", "dfile"]
        );
        assert_eq!(labels(complete("e df", &tmp, false, false)), ["dfile"]);
        let mut c = complete("tabnew d", &tmp, false, false).unwrap();
        assert_eq!(c.start, 7);
        assert_eq!(
            c.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["Docs/", "downloads/"]
        );
        assert_eq!(c.step("tabnew d", 1).as_deref(), Some("tabnew Docs/"));
        assert_eq!(
            c.step("tabnew Docs/", 1).as_deref(),
            Some("tabnew downloads/")
        );
        assert_eq!(
            c.step("tabnew downloads/", 1).as_deref(),
            Some("tabnew Docs/")
        );
        assert_eq!(
            c.step("tabnew Docs/", -1).as_deref(),
            Some("tabnew downloads/")
        );
        let abs = format!("tabnew {}/m", tmp.display());
        let c = complete(&abs, Path::new("/"), false, false).unwrap();
        assert_eq!(c.items[0].insert, format!("{}/music/", tmp.display()));
        assert_eq!(labels(complete("cd .h", &tmp, false, false)), [".hidden/"]);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn history_recalls_by_prefix() {
        let mut h = History::default();
        for l in ["cd ~", "sort size", "cd /tmp", "view grid"] {
            h.push(l);
        }
        assert_eq!(h.older("").as_deref(), Some("view grid"));
        assert_eq!(h.older("").as_deref(), Some("cd /tmp"));
        assert_eq!(h.newer().as_deref(), Some("view grid"));
        assert_eq!(h.newer().as_deref(), Some(""));
        assert_eq!(h.newer(), None);
        // Only lines starting with what was typed.
        assert_eq!(h.older("cd").as_deref(), Some("cd /tmp"));
        assert_eq!(h.older("cd /tmp").as_deref(), Some("cd ~"));
        assert_eq!(h.older("cd ~"), None);
        assert_eq!(h.newer().as_deref(), Some("cd /tmp"));
        assert_eq!(h.newer().as_deref(), Some("cd"));
        // A repeat moves to the end.
        h.push("sort size");
        assert_eq!(h.older("").as_deref(), Some("sort size"));
        assert_eq!(h.older("").as_deref(), Some("view grid"));
    }
}
