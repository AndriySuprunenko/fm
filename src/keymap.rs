//! Vim-style key handling: modes, counts, multi-key sequences, and the
//! binding table. Knows nothing about egui — keys are plain string tokens:
//! a single character (`j`, `G`, `/`) or a named key in angle brackets
//! (`<Esc>`, `<CR>`, `<C-d>`, `<Space>`).
//!
//! The keymap starts from `DEFAULTS` and is adjusted by the config file.

use std::collections::{HashMap, HashSet};

use crate::config::{Keys, RunConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// Range selection from `anchor` to the cursor.
    Visual {
        anchor: usize,
    },
    /// Typing a `/` search query.
    Search,
    /// Typing a `:` command.
    Command,
    /// Typing a new name for the hovered entry.
    Rename,
    /// Typing the name of a new file or folder.
    Create,
    /// Waiting for y/n before trashing or deleting.
    Confirm(Confirm),
    /// Editing many names at once in the built-in editor.
    BulkRename,
    /// The fuzzy picker (`z` files, `Z` folders) is open.
    Finder,
    /// Waiting for a bookmark key after `m` (set) or `'` (go).
    Mark {
        set: bool,
    },
    /// The big preview over the window (`<Space>`).
    QuickLook,
    /// Typing a path into the path bar (click it, or `<C-l>`).
    GoTo,
    /// Moving through the Places sidebar (`gp`).
    Places,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    Trash,
    Delete,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Visual { .. } => "VISUAL",
            Mode::Search => "SEARCH",
            Mode::Command => "COMMAND",
            Mode::Rename => "RENAME",
            Mode::Create => "CREATE",
            Mode::Confirm(_) => "CONFIRM",
            Mode::BulkRename => "BULK RENAME",
            Mode::Finder => "FIND",
            Mode::Mark { set: true } => "SET MARK",
            Mode::Mark { set: false } => "GO TO MARK",
            Mode::QuickLook => "PREVIEW",
            Mode::GoTo => "GO TO",
            Mode::Places => "PLACES",
        }
    }

    /// Modes where keys go to the line editor.
    pub fn is_prompt(self) -> bool {
        matches!(
            self,
            Mode::Search | Mode::Command | Mode::Rename | Mode::Create | Mode::GoTo
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Down,
    Up,
    Leave,
    Enter,
    Top,
    Bottom,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    Back,
    Forward,
    GoHome,
    GoDownloads,
    GoDesktop,
    GoRoot,
    ToggleMark,
    VisualMode,
    SelectAll,
    Escape,
    Search,
    SearchNext,
    SearchPrev,
    Command,
    Yank,
    Cut,
    Paste,
    PasteOverwrite,
    ClearClipboard,
    Trash,
    Delete,
    Create,
    Rename,
    PreviewDown,
    PreviewUp,
    NewTab,
    NextTab,
    PrevTab,
    CloseTab,
    ToggleHidden,
    ToggleSidebar,
    Reload,
    Help,
    Hide,
    Quit,
    Find,
    Jump,
    SetMark,
    GoToMark,
    CancelTasks,
    Undo,
    Redo,
    QuickLook,
    Extract,
    /// Make the hovered image the desktop picture.
    SetWallpaper,
    /// Zip the marked / hovered items, named after the item.
    Compress,
    /// Columns → list → grid → columns.
    CycleView,
    Places,
    SwitchSide,
    SendToOther {
        cut: bool,
    },
    /// Type a path in the path bar.
    EditPath,
    /// Sort by this (again: reverse).
    Sort(crate::fs::SortBy),
    SortReverse,
    /// A `[[run]]` shell command from the config, by index.
    Run(usize),
}

pub struct DefaultBinding {
    pub name: &'static str,
    pub keys: &'static [&'static str],
    pub action: Action,
    pub desc: &'static str,
}

/// The default keymap. `name` is what the config file uses; order is the
/// order shown in the `?` help.
pub const DEFAULTS: &[DefaultBinding] = &[
    DefaultBinding {
        name: "down",
        keys: &["j", "<Down>"],
        action: Action::Down,
        desc: "move down",
    },
    DefaultBinding {
        name: "up",
        keys: &["k", "<Up>"],
        action: Action::Up,
        desc: "move up",
    },
    DefaultBinding {
        name: "leave",
        keys: &["h", "<Left>", "<BS>"],
        action: Action::Leave,
        desc: "parent folder",
    },
    DefaultBinding {
        name: "enter",
        keys: &["l", "<Right>", "<CR>"],
        action: Action::Enter,
        desc: "open folder / file",
    },
    DefaultBinding {
        name: "top",
        keys: &["gg", "<Home>"],
        action: Action::Top,
        desc: "first entry (N gg: line N)",
    },
    DefaultBinding {
        name: "bottom",
        keys: &["G", "<End>"],
        action: Action::Bottom,
        desc: "last entry (N G: line N)",
    },
    DefaultBinding {
        name: "half_page_down",
        keys: &["<C-d>"],
        action: Action::HalfPageDown,
        desc: "half page down",
    },
    DefaultBinding {
        name: "half_page_up",
        keys: &["<C-u>"],
        action: Action::HalfPageUp,
        desc: "half page up",
    },
    DefaultBinding {
        name: "page_down",
        keys: &["<C-f>", "<PageDown>"],
        action: Action::PageDown,
        desc: "page down",
    },
    DefaultBinding {
        name: "page_up",
        keys: &["<C-b>", "<PageUp>"],
        action: Action::PageUp,
        desc: "page up",
    },
    DefaultBinding {
        name: "back",
        keys: &["H"],
        action: Action::Back,
        desc: "back in history",
    },
    DefaultBinding {
        name: "forward",
        keys: &["L"],
        action: Action::Forward,
        desc: "forward in history",
    },
    DefaultBinding {
        name: "go_home",
        keys: &["gh"],
        action: Action::GoHome,
        desc: "go home",
    },
    DefaultBinding {
        name: "go_downloads",
        keys: &["gd"],
        action: Action::GoDownloads,
        desc: "go to Downloads",
    },
    DefaultBinding {
        name: "go_desktop",
        keys: &["gD"],
        action: Action::GoDesktop,
        desc: "go to Desktop",
    },
    DefaultBinding {
        name: "go_root",
        keys: &["g/"],
        action: Action::GoRoot,
        desc: "go to /",
    },
    DefaultBinding {
        name: "places",
        keys: &["gp"],
        action: Action::Places,
        desc: "places: favorites, bookmarks and disks (e ejects)",
    },
    DefaultBinding {
        name: "toggle_sidebar",
        keys: &["<C-s>"],
        action: Action::ToggleSidebar,
        desc: "show / hide the sidebar",
    },
    DefaultBinding {
        name: "toggle_mark",
        keys: &["<Tab>"],
        action: Action::ToggleMark,
        desc: "mark / unmark, move down",
    },
    DefaultBinding {
        name: "quick_look",
        keys: &["<Space>"],
        action: Action::QuickLook,
        desc: "big preview (Space / Esc closes, j k next)",
    },
    DefaultBinding {
        name: "visual_mode",
        keys: &["v"],
        action: Action::VisualMode,
        desc: "visual mode (v again keeps range)",
    },
    DefaultBinding {
        name: "select_all",
        keys: &["<C-a>"],
        action: Action::SelectAll,
        desc: "mark all",
    },
    DefaultBinding {
        name: "escape",
        keys: &["<Esc>"],
        action: Action::Escape,
        desc: "cancel / clear marks",
    },
    DefaultBinding {
        name: "yank",
        keys: &["y"],
        action: Action::Yank,
        desc: "yank (copy) marked / hovered",
    },
    DefaultBinding {
        name: "cut",
        keys: &["x"],
        action: Action::Cut,
        desc: "cut marked / hovered",
    },
    DefaultBinding {
        name: "paste",
        keys: &["p"],
        action: Action::Paste,
        desc: "paste here (clashes get _1)",
    },
    DefaultBinding {
        name: "paste_overwrite",
        keys: &["P"],
        action: Action::PasteOverwrite,
        desc: "paste, overwrite (old one → Trash)",
    },
    DefaultBinding {
        name: "clear_clipboard",
        keys: &["Y", "X"],
        action: Action::ClearClipboard,
        desc: "cancel yank / cut",
    },
    DefaultBinding {
        name: "trash",
        keys: &["d"],
        action: Action::Trash,
        desc: "move to Trash",
    },
    DefaultBinding {
        name: "delete",
        keys: &["D"],
        action: Action::Delete,
        desc: "delete permanently",
    },
    DefaultBinding {
        name: "create",
        keys: &["a"],
        action: Action::Create,
        desc: "create (end with / for folder)",
    },
    DefaultBinding {
        name: "undo",
        keys: &["u"],
        action: Action::Undo,
        desc: "undo trash, move, rename, copy, create",
    },
    DefaultBinding {
        name: "redo",
        keys: &["<C-r>"],
        action: Action::Redo,
        desc: "redo",
    },
    DefaultBinding {
        name: "extract",
        keys: &["E"],
        action: Action::Extract,
        desc: "extract archive(s) here",
    },
    DefaultBinding {
        name: "compress",
        keys: &["gz"],
        action: Action::Compress,
        desc: "compress into <name>.zip (several: Archive.zip)",
    },
    DefaultBinding {
        name: "set_wallpaper",
        keys: &[],
        action: Action::SetWallpaper,
        desc: "set the image as desktop picture (also :wallpaper)",
    },
    DefaultBinding {
        name: "rename",
        keys: &["r"],
        action: Action::Rename,
        desc: "rename (marked files: bulk rename)",
    },
    DefaultBinding {
        name: "preview_down",
        keys: &["J"],
        action: Action::PreviewDown,
        desc: "scroll preview down",
    },
    DefaultBinding {
        name: "preview_up",
        keys: &["K"],
        action: Action::PreviewUp,
        desc: "scroll preview up",
    },
    DefaultBinding {
        name: "new_tab",
        keys: &["t"],
        action: Action::NewTab,
        desc: "new tab here",
    },
    DefaultBinding {
        name: "next_tab",
        keys: &["gt", "]"],
        action: Action::NextTab,
        desc: "next tab (N gt: tab N)",
    },
    DefaultBinding {
        name: "prev_tab",
        keys: &["gT", "["],
        action: Action::PrevTab,
        desc: "previous tab",
    },
    DefaultBinding {
        name: "close_tab",
        keys: &["<C-w>"],
        action: Action::CloseTab,
        desc: "close tab",
    },
    DefaultBinding {
        name: "search",
        keys: &["/"],
        action: Action::Search,
        desc: "search in folder",
    },
    DefaultBinding {
        name: "search_next",
        keys: &["n"],
        action: Action::SearchNext,
        desc: "next match",
    },
    DefaultBinding {
        name: "search_prev",
        keys: &["N"],
        action: Action::SearchPrev,
        desc: "previous match",
    },
    DefaultBinding {
        name: "find",
        keys: &["z"],
        action: Action::Find,
        desc: "fuzzy find files below this folder",
    },
    DefaultBinding {
        name: "jump",
        keys: &["Z"],
        action: Action::Jump,
        desc: "jump to a frequent / recent folder",
    },
    DefaultBinding {
        name: "set_mark",
        keys: &["m"],
        action: Action::SetMark,
        desc: "bookmark this place (then a letter)",
    },
    DefaultBinding {
        name: "go_to_mark",
        keys: &["'"],
        action: Action::GoToMark,
        desc: "go to bookmark (then a letter; ' = back)",
    },
    DefaultBinding {
        name: "cancel_tasks",
        keys: &["<C-c>"],
        action: Action::CancelTasks,
        desc: "cancel running copies / moves",
    },
    DefaultBinding {
        name: "command",
        keys: &[":"],
        action: Action::Command,
        desc: "command line",
    },
    DefaultBinding {
        name: "edit_path",
        keys: &["<C-l>", "<D-l>"],
        action: Action::EditPath,
        desc: "type a path to go to (Tab completes)",
    },
    DefaultBinding {
        name: "cycle_view",
        keys: &["\\"],
        action: Action::CycleView,
        desc: "switch view: columns, grid, split",
    },
    DefaultBinding {
        name: "switch_side",
        keys: &["w"],
        action: Action::SwitchSide,
        desc: "split view: go to the other side",
    },
    DefaultBinding {
        name: "copy_to_other",
        keys: &["C"],
        action: Action::SendToOther { cut: false },
        desc: "split view: copy marked / hovered to the other side",
    },
    DefaultBinding {
        name: "move_to_other",
        keys: &["M"],
        action: Action::SendToOther { cut: true },
        desc: "split view: move marked / hovered to the other side",
    },
    DefaultBinding {
        name: "sort_name",
        keys: &["on"],
        action: Action::Sort(crate::fs::SortBy::Name),
        desc: "sort by name (again: reverse)",
    },
    DefaultBinding {
        name: "sort_modified",
        keys: &["om"],
        action: Action::Sort(crate::fs::SortBy::Modified),
        desc: "sort by date, newest first",
    },
    DefaultBinding {
        name: "sort_size",
        keys: &["os"],
        action: Action::Sort(crate::fs::SortBy::Size),
        desc: "sort by size, largest first",
    },
    DefaultBinding {
        name: "sort_kind",
        keys: &["ok"],
        action: Action::Sort(crate::fs::SortBy::Kind),
        desc: "sort by kind",
    },
    DefaultBinding {
        name: "sort_reverse",
        keys: &["or"],
        action: Action::SortReverse,
        desc: "reverse the sort order",
    },
    DefaultBinding {
        name: "toggle_hidden",
        keys: &["."],
        action: Action::ToggleHidden,
        desc: "show / hide hidden files",
    },
    DefaultBinding {
        name: "reload",
        keys: &["R"],
        action: Action::Reload,
        desc: "reload",
    },
    DefaultBinding {
        name: "help",
        keys: &["?"],
        action: Action::Help,
        desc: "this help",
    },
    DefaultBinding {
        name: "close_window",
        keys: &["q"],
        action: Action::Hide,
        desc: "close the window (fm keeps running; click the Dock icon)",
    },
    DefaultBinding {
        name: "quit",
        keys: &["Q"],
        action: Action::Quit,
        desc: "quit",
    },
];

/// One action and the key sequences that trigger it.
pub struct Binding {
    /// Normalized key strings as shown to the user, e.g. `["gg", "<Home>"]`.
    pub keys: Vec<String>,
    seqs: Vec<Vec<String>>,
    pub action: Action,
    pub desc: String,
}

/// A `[[run]]` shell command.
pub struct RunCommand {
    pub cmd: String,
    pub desc: String,
}

pub struct Keymap {
    pub bindings: Vec<Binding>,
    pub runs: Vec<RunCommand>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::from_config(&HashMap::new(), &[]).0
    }
}

impl Keymap {
    /// Whether any shortcut contains this key.
    pub fn uses(&self, token: &str) -> bool {
        let mut seqs = self.bindings.iter().flat_map(|b| &b.seqs);
        seqs.any(|seq| seq.iter().any(|t| t == token))
    }

    /// Build the keymap: defaults, with config overrides applied.
    ///
    /// Setting an action in the config replaces its default keys, and any
    /// key the config uses is removed from the other defaults, so the
    /// user's binding always wins. Problems come back as warnings.
    pub fn from_config(user: &HashMap<String, Keys>, runs: &[RunConfig]) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();

        let mut overrides: HashMap<&str, Vec<String>> = HashMap::new();
        let mut names: Vec<&String> = user.keys().collect();
        names.sort(); // deterministic warnings
        for name in names {
            match DEFAULTS.iter().find(|d| d.name == name.as_str()) {
                Some(d) => {
                    let keys = normalize_all(&format!("keymap.{name}"), &user[name], &mut warnings);
                    overrides.insert(d.name, keys);
                }
                None => warnings.push(format!("keymap: unknown action \"{name}\"")),
            }
        }
        let run_keys: Vec<Vec<String>> = runs
            .iter()
            .enumerate()
            .map(|(i, r)| normalize_all(&format!("run #{}", i + 1), &r.keys, &mut warnings))
            .collect();

        let taken: HashSet<&String> = overrides
            .values()
            .flatten()
            .chain(run_keys.iter().flatten())
            .collect();
        let mut bindings = Vec::new();
        for d in DEFAULTS {
            let keys = match overrides.get(d.name) {
                Some(keys) => keys.clone(),
                None => d
                    .keys
                    .iter()
                    .map(|k| normalize_keys(k).expect("default keys are valid"))
                    .filter(|k| !taken.contains(k))
                    .collect(),
            };
            bindings.push(Binding::new(keys, d.action, d.desc.to_string()));
        }
        let mut commands = Vec::new();
        for (i, (r, keys)) in runs.iter().zip(run_keys).enumerate() {
            let desc = r.desc.clone().unwrap_or_else(|| r.cmd.clone());
            bindings.push(Binding::new(keys, Action::Run(i), desc.clone()));
            commands.push(RunCommand {
                cmd: r.cmd.clone(),
                desc,
            });
        }

        let keymap = Keymap {
            bindings,
            runs: commands,
        };
        warnings.extend(keymap.conflicts());
        (keymap, warnings)
    }

    /// Keys bound twice, or a sequence that hides a longer one (binding
    /// `g` alone would make `gg` unreachable).
    fn conflicts(&self) -> Vec<String> {
        let all: Vec<(&Vec<String>, &str, &str)> = self
            .bindings
            .iter()
            .flat_map(|b| {
                b.seqs
                    .iter()
                    .zip(&b.keys)
                    .map(move |(s, k)| (s, k.as_str(), b.desc.as_str()))
            })
            .collect();
        let mut out = Vec::new();
        for (i, (a, ka, da)) in all.iter().enumerate() {
            for (b, kb, db) in &all[i + 1..] {
                if a == b {
                    out.push(format!(
                        "{ka} is bound to both \"{da}\" and \"{db}\"; the first wins"
                    ));
                } else if b.starts_with(a) {
                    out.push(format!("{ka} (\"{da}\") makes {kb} (\"{db}\") unreachable"));
                } else if a.starts_with(b) {
                    out.push(format!("{kb} (\"{db}\") makes {ka} (\"{da}\") unreachable"));
                }
            }
        }
        out
    }
}

impl Binding {
    fn new(keys: Vec<String>, action: Action, desc: String) -> Self {
        let seqs = keys.iter().map(|k| parse_seq(k)).collect();
        Self {
            keys,
            seqs,
            action,
            desc,
        }
    }
}

/// Normalize every key in `keys`, turning bad ones into warnings.
fn normalize_all(what: &str, keys: &Keys, warnings: &mut Vec<String>) -> Vec<String> {
    keys.list()
        .iter()
        .filter_map(|k| match normalize_keys(k) {
            Ok(k) => Some(k),
            Err(e) => {
                warnings.push(format!("{what}: {e}"));
                None
            }
        })
        .collect()
}

/// Split "g/" into ["g", "/"] and "<C-d>x" into ["<C-d>", "x"].
pub fn parse_seq(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' && s.len() > 1 {
            let mut tok = String::from('<');
            for c in chars.by_ref() {
                tok.push(c);
                if c == '>' {
                    break;
                }
            }
            out.push(tok);
        } else {
            out.push(c.to_string());
        }
    }
    out
}

/// Turn a key sequence from the config into canonical form, accepting
/// common spellings: `<enter>` → `<CR>`, `<c-d>` → `<C-d>`, `<cmd-s>` →
/// `<D-s>`, a literal space → `<Space>`.
pub fn normalize_keys(s: &str) -> Result<String, String> {
    if s.is_empty() {
        return Err("empty key".into());
    }
    let mut out = String::new();
    for tok in parse_seq(s) {
        out.push_str(
            &normalize_token(&tok).ok_or_else(|| format!("unknown key {tok:?} in {s:?}"))?,
        );
    }
    Ok(out)
}

fn normalize_token(tok: &str) -> Option<String> {
    if tok == " " {
        return Some("<Space>".into());
    }
    let Some(inner) = tok.strip_prefix('<').and_then(|t| t.strip_suffix('>')) else {
        return (tok.chars().count() == 1).then(|| tok.to_string());
    };
    let lower = inner.to_ascii_lowercase();
    let named = match lower.as_str() {
        "esc" | "escape" => "<Esc>",
        "cr" | "enter" | "return" => "<CR>",
        "bs" | "backspace" => "<BS>",
        "tab" => "<Tab>",
        "del" | "delete" => "<Del>",
        "space" => "<Space>",
        "up" => "<Up>",
        "down" => "<Down>",
        "left" => "<Left>",
        "right" => "<Right>",
        "pageup" => "<PageUp>",
        "pagedown" => "<PageDown>",
        "home" => "<Home>",
        "end" => "<End>",
        "lt" => "<",
        _ => {
            // <C-x> (Ctrl) and <D-x> / <Cmd-x> (Command), letters only.
            let (prefix, key) = lower.split_once('-')?;
            let prefix = match prefix {
                "c" | "ctrl" => "C",
                "d" | "cmd" => "D",
                _ => return None,
            };
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            return c.is_ascii_alphabetic().then(|| format!("<{prefix}-{c}>"));
        }
    };
    Some(named.into())
}

pub enum Feed {
    /// Waiting for more keys (a count digit or a prefix like `g`).
    Pending,
    Matched(Action, Option<usize>),
    NoMatch,
}

/// Accumulates a count and a key sequence until it matches a binding.
#[derive(Default)]
pub struct KeyParser {
    keymap: Keymap,
    pending: Vec<String>,
    count: Option<usize>,
}

impl KeyParser {
    pub fn new(keymap: Keymap) -> Self {
        Self {
            keymap,
            pending: Vec::new(),
            count: None,
        }
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    pub fn feed(&mut self, token: &str) -> Feed {
        // Counts: 1-9 start one, 0 only continues one (like vim).
        if self.pending.is_empty() {
            if let Some(d) = token.parse::<usize>().ok().filter(|_| token.len() == 1) {
                if d != 0 || self.count.is_some() {
                    self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(d));
                    return Feed::Pending;
                }
            }
        }

        self.pending.push(token.to_string());
        let mut is_prefix = false;
        for b in &self.keymap.bindings {
            for seq in &b.seqs {
                if *seq == self.pending {
                    let count = self.count.take();
                    self.pending.clear();
                    return Feed::Matched(b.action, count);
                }
                if seq.len() > self.pending.len() && seq.starts_with(&self.pending) {
                    is_prefix = true;
                }
            }
        }
        if is_prefix {
            Feed::Pending
        } else {
            self.reset();
            Feed::NoMatch
        }
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.count = None;
    }

    /// What has been typed so far, like vim's `showcmd`.
    pub fn display(&self) -> String {
        let mut s = self.count.map(|c| c.to_string()).unwrap_or_default();
        s.extend(self.pending.iter().map(String::as_str));
        s
    }

    pub fn has_pending_keys(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Bindings that can complete the current pending prefix (for the
    /// "which key" popup): (remaining keys, description).
    pub fn continuations(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for b in &self.keymap.bindings {
            for seq in &b.seqs {
                if seq.len() > self.pending.len() && seq.starts_with(&self.pending) {
                    out.push((seq[self.pending.len()..].concat(), b.desc.clone()));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(p: &mut KeyParser, keys: &str) -> Option<(Action, Option<usize>)> {
        let mut last = None;
        for t in parse_seq(keys) {
            last = match p.feed(&t) {
                Feed::Matched(a, c) => Some((a, c)),
                _ => None,
            };
        }
        last
    }

    fn keys(list: &[&str]) -> Keys {
        Keys::Many(list.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn parses_sequences() {
        assert_eq!(parse_seq("g/"), ["g", "/"]);
        assert_eq!(parse_seq("<C-d>"), ["<C-d>"]);
        assert_eq!(parse_seq("<"), ["<"]);
    }

    #[test]
    fn normalizes_key_spellings() {
        assert_eq!(normalize_keys("<enter>").unwrap(), "<CR>");
        assert_eq!(normalize_keys("<ctrl-D>").unwrap(), "<C-d>");
        assert_eq!(normalize_keys("<Cmd-s>").unwrap(), "<D-s>");
        assert_eq!(normalize_keys("g<lt>").unwrap(), "g<");
        assert_eq!(normalize_keys(" ").unwrap(), "<Space>");
        assert!(normalize_keys("<C-1>").is_err());
        assert!(normalize_keys("<Hyper-x>").is_err());
    }

    #[test]
    fn counts_and_sequences() {
        let mut p = KeyParser::default();
        assert_eq!(feed_all(&mut p, "j"), Some((Action::Down, None)));
        assert_eq!(feed_all(&mut p, "12j"), Some((Action::Down, Some(12))));
        assert_eq!(feed_all(&mut p, "gg"), Some((Action::Top, None)));
        assert_eq!(feed_all(&mut p, "3gg"), Some((Action::Top, Some(3))));
        assert_eq!(feed_all(&mut p, "gD"), Some((Action::GoDesktop, None)));
        assert_eq!(feed_all(&mut p, "2gt"), Some((Action::NextTab, Some(2))));
        assert_eq!(feed_all(&mut p, "gT"), Some((Action::PrevTab, None)));
    }

    #[test]
    fn unknown_sequence_resets() {
        let mut p = KeyParser::default();
        assert!(matches!(p.feed("g"), Feed::Pending));
        assert!(matches!(p.feed("x"), Feed::NoMatch));
        assert!(!p.has_pending_keys());
        assert_eq!(feed_all(&mut p, "k"), Some((Action::Up, None)));
    }

    #[test]
    fn defaults_have_no_conflicts() {
        let (_, warnings) = Keymap::from_config(&HashMap::new(), &[]);
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut names = HashSet::new();
        assert!(
            DEFAULTS.iter().all(|d| names.insert(d.name)),
            "duplicate action name"
        );
    }

    #[test]
    fn config_overrides_and_steals_keys() {
        let user = HashMap::from([
            ("down".to_string(), keys(&["n"])), // steal `n` from search_next
            ("bogus".to_string(), keys(&["z"])),
        ]);
        let runs = [RunConfig {
            keys: keys(&["<c-o>"]),
            cmd: "open \"$@\"".into(),
            desc: None,
        }];
        let (km, warnings) = Keymap::from_config(&user, &runs);
        assert_eq!(warnings, ["keymap: unknown action \"bogus\""]);

        let mut p = KeyParser::new(km);
        assert_eq!(feed_all(&mut p, "n"), Some((Action::Down, None)));
        assert_eq!(feed_all(&mut p, "j"), None); // replaced, no longer bound
        assert_eq!(feed_all(&mut p, "<C-o>"), Some((Action::Run(0), None)));
        assert_eq!(p.keymap().runs[0].desc, "open \"$@\"");
    }

    #[test]
    fn q_closes_the_window_and_can_swap_with_quit() {
        let (km, _) = Keymap::from_config(&HashMap::new(), &[]);
        let mut p = KeyParser::new(km);
        assert_eq!(feed_all(&mut p, "q"), Some((Action::Hide, None)));
        assert_eq!(feed_all(&mut p, "Q"), Some((Action::Quit, None)));

        let user = HashMap::from([
            ("quit".to_string(), keys(&["q"])),
            ("close_window".to_string(), keys(&["Q"])),
        ]);
        let (km, warnings) = Keymap::from_config(&user, &[]);
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut p = KeyParser::new(km);
        assert_eq!(feed_all(&mut p, "q"), Some((Action::Quit, None)));
        assert_eq!(feed_all(&mut p, "Q"), Some((Action::Hide, None)));
    }

    #[test]
    fn warns_about_unreachable_sequences() {
        let user = HashMap::from([("quit".to_string(), keys(&["g"]))]);
        let (_, warnings) = Keymap::from_config(&user, &[]);
        assert!(
            warnings.iter().any(|w| w.contains("makes gg")),
            "{warnings:?}"
        );
    }
}
