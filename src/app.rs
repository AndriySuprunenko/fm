//! Application state and the actions that change it.
//! This module knows nothing about how things are drawn.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use crate::bookmarks::{self, Bookmark, Bookmarks};
use crate::fs::{self, Entry};
use crate::jump::JumpDb;
use crate::ops;
use crate::preview::{Preview, Previewer};
use crate::undo::{self, Direction, Op};

/// Facts about the hovered entry, shown above the preview.
pub struct FileInfo {
    /// Files only.
    pub size: Option<u64>,
    pub modified: Option<String>,
    /// `ls -l` style, e.g. `drwxr-xr-x`.
    pub permissions: String,
    pub link_target: Option<String>,
}

/// Identifies a version of a file for the preview cache.
type Stamp = (Option<SystemTime>, u64);

/// Files yanked (`y`) or cut (`x`), waiting to be pasted.
#[derive(Clone)]
pub struct Clipboard {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

/// Result a background task sends back when it finishes.
struct TaskDone {
    summary: String,
    errors: Vec<String>,
    /// Put the cursor here afterwards, if it is in the current folder.
    select: Option<PathBuf>,
    /// What to remember for undo / redo.
    record: Option<Record>,
}

/// How a finished task changes the undo history.
enum Record {
    /// A new action.
    New(undo::Op),
    /// Undone: it can be redone now.
    Undone(undo::Op),
    /// Redone: it can be undone again.
    Redone(undo::Op),
}

/// A file operation running on a worker thread.
struct Task {
    label: String,
    rx: Receiver<TaskDone>,
    /// Copies and moves report progress and can be cancelled.
    progress: Option<Arc<ops::Progress>>,
    started: Instant,
    /// Shell commands still running after this long are taken to be apps
    /// that were launched (an editor, a terminal): they leave the status
    /// bar and only report back if they fail.
    detach_after: Option<Duration>,
}

impl Task {
    fn detached(&self) -> bool {
        self.detach_after
            .is_some_and(|d| self.started.elapsed() >= d)
    }
}

/// What the status bar shows for a running task.
pub struct TaskInfo<'a> {
    pub label: &'a str,
    /// (bytes done, bytes total, bytes per second), for copies and moves.
    pub bytes: Option<(u64, u64, f64)>,
    pub cancelling: bool,
}

/// The second folder of the split view: the side without the cursor.
/// Its tab state is kept like a background tab's, plus its listing so it
/// can be drawn. `w` swaps it with the live side.
pub struct OtherSide {
    slot: TabSlot,
    pub entries: Vec<Entry>,
    pub cursor: usize,
    pub error: Option<String>,
}

impl OtherSide {
    pub fn cwd(&self) -> &Path {
        &self.slot.cwd
    }
}

/// Saved state of a tab that is not on screen. The active tab's state
/// lives directly in `App`; switching tabs swaps it in and out.
#[derive(Default)]
struct TabSlot {
    cwd: PathBuf,
    hovered: Option<PathBuf>,
    history_back: Vec<PathBuf>,
    history_forward: Vec<PathBuf>,
}

pub struct App {
    pub cwd: PathBuf,
    pub entries: Vec<Entry>,
    pub cursor: usize,
    pub parent_entries: Vec<Entry>,
    pub parent_cursor: usize,
    pub preview: Arc<Preview>,
    /// Bumped every time the hovered entry changes; tags preview requests.
    pub preview_id: u64,
    pub info: Option<FileInfo>,
    previewer: Previewer,
    preview_cache: HashMap<PathBuf, (Stamp, Arc<Preview>)>,
    /// High-resolution image for the big preview: (preview id, image).
    pub large_preview: Option<(u64, Arc<Preview>)>,
    /// Preview id a high-resolution image was last asked for.
    large_requested: u64,
    pub show_hidden: bool,
    /// `[open]` from the config: programs for some file types.
    pub openers: crate::opener::Openers,
    /// How each folder is sorted.
    pub sorts: fs::Sorts,
    pub error: Option<String>,
    /// Non-error feedback such as "Yanked 3 items".
    pub message: Option<String>,
    pub clipboard: Option<Clipboard>,
    tasks: Vec<Task>,
    /// Remembers the cursor position per directory, like yazi does.
    cursor_memory: HashMap<PathBuf, usize>,
    /// Marked entries (by path, so marks survive changing folders).
    pub marks: HashSet<PathBuf>,
    history_back: Vec<PathBuf>,
    history_forward: Vec<PathBuf>,
    /// All tabs; the slot at `active_tab` is a placeholder (its state is live).
    tabs: Vec<TabSlot>,
    pub active_tab: usize,
    /// Visited folders, for `Z`.
    pub jumps: JumpDb,
    /// Undo / redo history of file operations.
    pub history: undo::History,
    /// `m` / `'` marks.
    pub bookmarks: Bookmarks,
    /// The other folder of the split view, once it has been opened.
    pub other: Option<OtherSide>,
    /// In the split view, whether the live side (with the cursor) is the
    /// left one.
    pub active_left: bool,
}

const PREVIEW_CACHE_SIZE: usize = 64;

impl App {
    pub fn new(start: PathBuf) -> Self {
        let mut app = App {
            cwd: start,
            entries: Vec::new(),
            cursor: 0,
            parent_entries: Vec::new(),
            parent_cursor: 0,
            preview: Arc::new(Preview::Empty),
            preview_id: 0,
            info: None,
            previewer: Previewer::new(),
            preview_cache: HashMap::new(),
            large_preview: None,
            large_requested: u64::MAX,
            show_hidden: false,
            openers: Default::default(),
            sorts: fs::Sorts::load(),
            error: None,
            message: None,
            clipboard: None,
            tasks: Vec::new(),
            cursor_memory: HashMap::new(),
            marks: HashSet::new(),
            history_back: Vec::new(),
            history_forward: Vec::new(),
            tabs: vec![TabSlot::default()],
            active_tab: 0,
            jumps: JumpDb::load(),
            history: undo::History::default(),
            bookmarks: Bookmarks::load(),
            other: None,
            active_left: true,
        };
        app.jumps.visit(&app.cwd);
        app.reload();
        app
    }

    pub fn hovered(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    /// Re-read the current dir, its parent, and refresh the preview.
    /// The cursor stays on the same file if it still exists.
    pub fn reload(&mut self) {
        let keep = self.hovered().map(|e| e.path.clone());
        match fs::read_dir(&self.cwd, self.show_hidden) {
            Ok(mut entries) => {
                fs::sort(&mut entries, self.sorts.get(&self.cwd));
                self.entries = entries;
            }
            Err(e) => {
                self.entries.clear();
                self.error = Some(format!("{}: {e}", self.cwd.display()));
            }
        }
        self.cursor = keep
            .and_then(|p| self.entries.iter().position(|e| e.path == p))
            .unwrap_or(self.cursor)
            .min(self.entries.len().saturating_sub(1));

        self.parent_entries.clear();
        self.parent_cursor = 0;
        if let Some(parent) = self.cwd.parent() {
            if let Ok(mut entries) = fs::read_dir(parent, self.show_hidden) {
                fs::sort(&mut entries, self.sorts.get(parent));
                self.parent_cursor = entries.iter().position(|e| e.path == self.cwd).unwrap_or(0);
                self.parent_entries = entries;
            }
        }
        self.update_preview();
        self.reload_other();
    }

    /// Re-read the split view's other folder, keeping its cursor on the
    /// same file.
    fn reload_other(&mut self) {
        let show_hidden = self.show_hidden;
        let Some(o) = &mut self.other else { return };
        let sort = self.sorts.get(&o.slot.cwd);
        let keep = o
            .entries
            .get(o.cursor)
            .map(|e| e.path.clone())
            .or(o.slot.hovered.take());
        match fs::read_dir(&o.slot.cwd, show_hidden) {
            Ok(mut entries) => {
                fs::sort(&mut entries, sort);
                o.entries = entries;
                o.error = None;
            }
            Err(e) => {
                o.entries.clear();
                o.error = Some(e.to_string());
            }
        }
        o.cursor = keep
            .and_then(|p| o.entries.iter().position(|e| e.path == p))
            .unwrap_or(o.cursor)
            .min(o.entries.len().saturating_sub(1));
    }

    /// Open the split view's other side the first time: the same folder.
    pub fn ensure_other(&mut self) {
        if self.other.is_none() {
            self.other = Some(OtherSide {
                slot: TabSlot {
                    cwd: self.cwd.clone(),
                    hovered: self.hovered().map(|e| e.path.clone()),
                    ..Default::default()
                },
                entries: Vec::new(),
                cursor: 0,
                error: None,
            });
            self.reload_other();
        }
    }

    /// `w`: move the cursor to the other side of the split view.
    pub fn switch_side(&mut self) {
        let Some(mut other) = self.other.take() else {
            return;
        };
        other.slot.hovered = other.entries.get(other.cursor).map(|e| e.path.clone());
        let live = self.save_tab();
        self.load_tab(other.slot);
        self.other = Some(OtherSide {
            slot: live,
            entries: Vec::new(),
            cursor: 0,
            error: None,
        });
        self.active_left = !self.active_left;
        self.reload_other();
    }

    /// Refresh the info header and preview for the hovered entry.
    /// Folders are listed right away; files go to the background worker
    /// (unless an up-to-date preview is already cached).
    fn update_preview(&mut self) {
        self.preview_id += 1;
        let Some(e) = self.hovered() else {
            self.info = None;
            self.preview = Arc::new(Preview::Empty);
            return;
        };
        let (info, path, is_dir) = (file_info(e), e.path.clone(), e.is_dir);
        self.info = Some(info);
        if is_dir {
            self.preview = Arc::new(match fs::read_dir(&path, self.show_hidden) {
                Ok(mut entries) => {
                    fs::sort(&mut entries, self.sorts.get(&path));
                    Preview::Dir(entries)
                }
                Err(err) => Preview::Error(err.to_string()),
            });
            return;
        }
        if let Some((stamp, cached)) = self.preview_cache.get(&path) {
            if *stamp == file_stamp(&path) {
                self.preview = cached.clone();
                return;
            }
        }
        self.preview = Arc::new(Preview::Loading);
        self.previewer.request(self.preview_id, path);
    }

    /// For the big preview: ask for a sharper copy of the hovered image if
    /// the normal preview was scaled down. Cheap to call every frame.
    pub fn want_large_preview(&mut self) {
        if self.large_requested == self.preview_id {
            return;
        }
        let Preview::Image {
            width,
            height,
            original,
            ..
        } = &*self.preview
        else {
            return;
        };
        if original.0 <= *width && original.1 <= *height {
            return; // already full size
        }
        let Some(path) = self.hovered().map(|e| e.path.clone()) else {
            return;
        };
        self.large_requested = self.preview_id;
        self.previewer.request_large(self.preview_id, path);
    }

    /// Change the preview highlighting theme and redo the preview.
    pub fn set_syntax_theme(&mut self, name: &str) {
        self.previewer.set_syntax_theme(name);
        self.preview_cache.clear();
        self.update_preview();
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        if self.show_hidden != show {
            self.toggle_hidden();
        }
    }

    /// Call `f` when a background preview is ready (to trigger a redraw).
    pub fn set_waker(&self, f: impl Fn() + Send + 'static) {
        self.previewer.set_waker(f);
    }

    /// Pick up finished previews. Returns true if the visible one changed.
    pub fn poll_previews(&mut self) -> bool {
        let mut changed = false;
        let results: Vec<_> = self.previewer.results().collect();
        for (id, path, preview, large) in results {
            let preview = Arc::new(preview);
            if large {
                if id == self.preview_id {
                    self.large_preview = Some((id, preview));
                    changed = true;
                }
                continue;
            }
            // Decoded images are big; re-decoding them is cheap enough.
            if !matches!(*preview, Preview::Image { .. }) {
                if self.preview_cache.len() >= PREVIEW_CACHE_SIZE {
                    self.preview_cache.clear();
                }
                self.preview_cache
                    .insert(path.clone(), (file_stamp(&path), preview.clone()));
            }
            if id == self.preview_id {
                self.preview = preview;
                changed = true;
            }
        }
        changed
    }

    fn remember_cursor(&mut self) {
        self.cursor_memory.insert(self.cwd.clone(), self.cursor);
    }

    // ---- actions -------------------------------------------------------

    /// Put the cursor on entry `i` of the current directory.
    pub fn select(&mut self, i: usize) {
        if i < self.entries.len() && i != self.cursor {
            self.cursor = i;
            self.update_preview();
        }
    }

    pub fn move_cursor(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let max = self.entries.len() as isize - 1;
        self.select((self.cursor as isize + delta).clamp(0, max) as usize);
    }

    /// Change the current directory, recording it in history.
    pub fn cd(&mut self, dir: PathBuf) {
        if dir != self.cwd {
            self.history_back.push(self.cwd.clone());
            self.history_forward.clear();
        }
        self.set_cwd(dir);
    }

    fn set_cwd(&mut self, dir: PathBuf) {
        self.remember_cursor();
        self.cursor = self.cursor_memory.get(&dir).copied().unwrap_or(0);
        if self.entries.is_empty() || dir != self.cwd {
            self.jumps.visit(&dir);
        }
        self.cwd = dir;
        self.entries.clear();
        self.error = None;
        self.reload();
    }

    /// Put the cursor on `path` if it is in the current folder.
    pub fn select_path(&mut self, path: &Path) {
        if let Some(i) = self.entries.iter().position(|e| e.path == path) {
            self.select(i);
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.history_back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.history_forward.is_empty()
    }

    /// `H`: previous folder in history.
    pub fn back(&mut self) {
        if let Some(dir) = self.history_back.pop() {
            self.history_forward.push(self.cwd.clone());
            self.set_cwd(dir);
        }
    }

    /// `L`: next folder in history.
    pub fn forward(&mut self) {
        if let Some(dir) = self.history_forward.pop() {
            self.history_back.push(self.cwd.clone());
            self.set_cwd(dir);
        }
    }

    /// cd into `dir` if it is an existing directory, else report an error.
    pub fn cd_checked(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.cd(dir);
        } else {
            self.error = Some(format!("not a folder: {}", dir.display()));
        }
    }

    /// Show `path` in its parent directory with the cursor on it.
    pub fn reveal(&mut self, path: &Path) {
        let Some(parent) = path.parent() else { return };
        self.cd(parent.to_path_buf());
        if let Some(i) = self.entries.iter().position(|e| e.path == path) {
            self.select(i);
        }
    }

    /// `m <key>`: remember this folder and the hovered entry.
    pub fn set_bookmark(&mut self, key: char) {
        if !bookmarks::valid_key(key) {
            self.error = Some(format!("bookmark names are letters or digits, not {key:?}"));
            return;
        }
        let mark = Bookmark {
            dir: self.cwd.clone(),
            hovered: self.hovered().map(|e| e.path.clone()),
        };
        match self.bookmarks.set(key, mark) {
            Ok(()) => self.message = Some(format!("Bookmark '{key} set")),
            Err(e) => self.error = Some(format!("cannot save bookmarks: {e}")),
        }
    }

    /// `' <key>`: go to a bookmark, with the cursor where it was.
    pub fn goto_bookmark(&mut self, key: char) {
        let Some(mark) = self.bookmarks.get(key).cloned() else {
            self.error = Some(format!("no bookmark '{key} (set one with m{key})"));
            return;
        };
        if !mark.dir.is_dir() {
            self.error = Some(format!(
                "bookmark '{key}: {} no longer exists",
                mark.dir.display()
            ));
            return;
        }
        self.cd(mark.dir);
        if let Some(h) = mark.hovered {
            self.select_path(&h);
        }
    }

    /// `:delmarks a b` or `:delmarks!` (all).
    pub fn delete_bookmarks(&mut self, keys: &[char]) {
        let mut removed = 0;
        for &k in keys {
            match self.bookmarks.remove(k) {
                Ok(true) => removed += 1,
                Ok(false) => {}
                Err(e) => {
                    self.error = Some(format!("cannot save bookmarks: {e}"));
                    return;
                }
            }
        }
        self.message = Some(format!(
            "Deleted {removed} bookmark{}",
            if removed == 1 { "" } else { "s" }
        ));
    }

    /// `l` / Enter / double-click: open the hovered entry.
    /// Directories are entered; files open in the system's default app.
    pub fn enter(&mut self) {
        let Some(entry) = self.hovered() else { return };
        let (path, is_dir) = (entry.path.clone(), entry.is_dir);
        self.open_path(path, is_dir);
    }

    /// Open a file the way Enter does (its `[open]` app, unpacking an
    /// archive, or the default app), or go into a folder.
    pub fn open_path(&mut self, path: PathBuf, is_dir: bool) {
        if is_dir {
            self.cd(path);
            return;
        }
        let program = self.openers.program_for(&path);
        if program.is_none() && crate::archive::extracts_on_open(&file_name(&path)) {
            self.extract_paths(vec![path]);
            return;
        }
        let result = match program {
            Some(program) => crate::opener::open_with(program, std::slice::from_ref(&path))
                .map_err(|e| format!("cannot run {program}: {e}")),
            None => open_external(&path).map_err(|e| e.to_string()),
        };
        if let Err(e) = result {
            self.error = Some(format!("cannot open {}: {e}", path.display()));
        }
    }

    /// `h`: go to the parent, with the cursor on the dir we came from.
    pub fn leave(&mut self) {
        let cwd = self.cwd.clone();
        self.reveal(&cwd);
    }

    // ---- marks ---------------------------------------------------------

    pub fn is_marked(&self, path: &Path) -> bool {
        self.marks.contains(path)
    }

    pub fn toggle_mark(&mut self) {
        if let Some(p) = self.hovered().map(|e| e.path.clone()) {
            if !self.marks.remove(&p) {
                self.marks.insert(p);
            }
        }
    }

    /// Mark entries `from..=to` of the current folder (visual mode).
    pub fn mark_range(&mut self, from: usize, to: usize) {
        let (a, b) = if from <= to { (from, to) } else { (to, from) };
        for e in self.entries.iter().skip(a).take(b - a + 1) {
            self.marks.insert(e.path.clone());
        }
    }

    pub fn mark_all(&mut self) {
        self.marks
            .extend(self.entries.iter().map(|e| e.path.clone()));
    }

    pub fn clear_marks(&mut self) {
        self.marks.clear();
    }

    // ---- search --------------------------------------------------------

    /// Index of the first entry whose name contains `query`, scanning from
    /// `start` (inclusive) and wrapping around. Smart case: case-sensitive
    /// only if the query has an uppercase letter.
    pub fn find(&self, query: &str, start: usize, forward: bool) -> Option<usize> {
        let len = self.entries.len();
        if query.is_empty() || len == 0 {
            return None;
        }
        let case_sensitive = query.chars().any(char::is_uppercase);
        let q = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let start = start % len;
        (0..len)
            .map(|k| {
                if forward {
                    (start + k) % len
                } else {
                    (start + len - k) % len
                }
            })
            .find(|&i| {
                let name = &self.entries[i].name;
                if case_sensitive {
                    name.contains(&q)
                } else {
                    name.to_lowercase().contains(&q)
                }
            })
    }

    /// Give folders their counted sizes (`size(path)`), and when a pane is
    /// sorted by size, sort it again so they take their place among the
    /// other folders. The cursor stays on the same item.
    pub fn apply_dir_sizes(&mut self, size: impl Fn(&Path) -> Option<u64>) {
        // Only the size order needs them; rows ask `DirSizes` themselves.
        let by_size = |s: fs::Sort| s.by == fs::SortBy::Size;
        let other_by_size = self
            .other
            .as_ref()
            .is_some_and(|o| by_size(self.sorts.get(&o.slot.cwd)));
        let sort = self.sort();
        if !by_size(sort) && !other_by_size {
            return;
        }
        let hovered = self.hovered().map(|e| e.path.clone());
        if update_dir_sizes(&mut self.entries, sort, &size) {
            if let Some(i) = hovered.and_then(|p| self.entries.iter().position(|e| e.path == p)) {
                self.cursor = i;
            }
        }
        if let Some(o) = &mut self.other {
            let sort = self.sorts.get(&o.slot.cwd);
            let hovered = o.entries.get(o.cursor).map(|e| e.path.clone());
            if update_dir_sizes(&mut o.entries, sort, &size) {
                if let Some(i) = hovered.and_then(|p| o.entries.iter().position(|e| e.path == p)) {
                    o.cursor = i;
                }
            }
        }
    }

    /// The current folder's order.
    pub fn sort(&self) -> fs::Sort {
        self.sorts.get(&self.cwd)
    }

    /// Sort this folder by `by`; asking for its current order again
    /// reverses it. Other folders keep their own order.
    pub fn sort_by(&mut self, by: fs::SortBy) {
        let now = self.sort();
        let sort = fs::Sort {
            by,
            reverse: now.by == by && !now.reverse,
        };
        let cwd = self.cwd.clone();
        self.sorts.set(&cwd, sort);
        self.reload();
        let dir = if sort.reverse { ", reversed" } else { "" };
        self.message = Some(format!("Sorted this folder by {}{dir}", by.name()));
    }

    /// `:sort default`: this folder's order for every folder not sorted
    /// on its own.
    pub fn sort_default(&mut self) {
        let sort = self.sort();
        self.sorts.set_default(sort);
        self.reload();
        let dir = if sort.reverse { ", reversed" } else { "" };
        self.message = Some(format!(
            "All folders sort by {}{dir} unless sorted on their own",
            sort.by.name()
        ));
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.reload();
    }

    // ---- tabs ------------------------------------------------------------

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Folder name shown for each tab.
    pub fn tab_titles(&self) -> Vec<String> {
        (0..self.tabs.len())
            .map(|i| {
                let cwd = if i == self.active_tab {
                    &self.cwd
                } else {
                    &self.tabs[i].cwd
                };
                cwd.file_name()
                    .map_or("/".into(), |n| n.to_string_lossy().into_owned())
            })
            .collect()
    }

    fn save_tab(&mut self) -> TabSlot {
        TabSlot {
            cwd: self.cwd.clone(),
            hovered: self.hovered().map(|e| e.path.clone()),
            history_back: std::mem::take(&mut self.history_back),
            history_forward: std::mem::take(&mut self.history_forward),
        }
    }

    fn load_tab(&mut self, slot: TabSlot) {
        self.remember_cursor();
        self.cursor = self.cursor_memory.get(&slot.cwd).copied().unwrap_or(0);
        self.cwd = slot.cwd;
        self.history_back = slot.history_back;
        self.history_forward = slot.history_forward;
        self.entries.clear();
        self.error = None;
        self.reload();
        if let Some(p) = slot.hovered {
            self.select_path(&p);
        }
    }

    /// `t`: open a new tab at `dir`, right after the current one.
    pub fn new_tab(&mut self, dir: PathBuf) {
        self.tabs[self.active_tab] = self.save_tab();
        self.active_tab += 1;
        self.tabs.insert(self.active_tab, TabSlot::default());
        self.load_tab(TabSlot {
            cwd: dir,
            ..Default::default()
        });
    }

    pub fn switch_tab(&mut self, i: usize) {
        if i == self.active_tab || i >= self.tabs.len() {
            return;
        }
        self.tabs[self.active_tab] = self.save_tab();
        self.active_tab = i;
        let slot = std::mem::take(&mut self.tabs[i]);
        self.load_tab(slot);
    }

    /// Close the current tab. Returns false if it is the last one.
    pub fn close_tab(&mut self) -> bool {
        if self.tabs.len() == 1 {
            return false;
        }
        self.tabs.remove(self.active_tab);
        self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        let slot = std::mem::take(&mut self.tabs[self.active_tab]);
        self.load_tab(slot);
        true
    }

    // ---- file operations -----------------------------------------------

    /// What an operation acts on: the marked files, or else the hovered one.
    pub fn targets(&self) -> Vec<PathBuf> {
        if self.marks.is_empty() {
            self.hovered()
                .map(|e| vec![e.path.clone()])
                .unwrap_or_default()
        } else {
            let mut v: Vec<_> = self.marks.iter().cloned().collect();
            v.sort();
            v
        }
    }

    /// `y` (cut = false) / `x` (cut = true).
    pub fn yank(&mut self, cut: bool) {
        let paths = self.targets();
        if paths.is_empty() {
            return;
        }
        let verb = if cut { "Cut" } else { "Yanked" };
        self.message = Some(format!("{verb} {}", plural(paths.len())));
        self.clipboard = Some(Clipboard { paths, cut });
        self.clear_marks();
    }

    /// `p` / `P`: paste the clipboard into the current folder.
    pub fn paste(&mut self, overwrite: bool) {
        let Some(cb) = self.clipboard.clone() else {
            self.error = Some("nothing to paste: yank (y) or cut (x) first".into());
            return;
        };
        if cb.cut {
            self.clipboard = None; // the files are about to move
        }
        let dest = self.cwd.clone();
        self.transfer(cb.paths, dest, cb.cut, overwrite);
    }

    /// Eject a disk in the background. Folders on it that are open move
    /// to your home folder first, so fm doesn't keep the disk busy.
    pub fn eject(&mut self, disk: PathBuf) {
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        if self.cwd.starts_with(&disk) {
            self.cd(home.clone());
        }
        if let Some(o) = &mut self.other {
            if o.slot.cwd.starts_with(&disk) {
                o.slot.cwd = home;
                o.slot.hovered = None;
                self.reload_other();
            }
        }
        let name = disk.file_name().map_or_else(
            || disk.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.spawn(format!("Ejecting {name}"), move || {
            let (summary, errors) = match crate::places::eject(&disk) {
                Ok(()) => (format!("Ejected {name}"), Vec::new()),
                Err(e) => (format!("Couldn't eject {name}"), vec![e]),
            };
            TaskDone {
                summary,
                errors,
                select: None,
                record: None,
            }
        });
    }

    /// `C` / `M` in the split view: copy or move the marked (or hovered)
    /// files into the other side's folder.
    pub fn send_to_other(&mut self, cut: bool) {
        let Some(dest) = self.other.as_ref().map(|o| o.slot.cwd.clone()) else {
            self.error = Some("open the split view first (\\ or :view split)".into());
            return;
        };
        if dest == self.cwd {
            self.error = Some("both sides show the same folder".into());
            return;
        }
        let paths = self.targets();
        if paths.is_empty() {
            return;
        }
        self.clear_marks();
        self.transfer(paths, dest, cut, false);
    }

    /// Drag and drop: move (or copy) `paths` into `dest`. Files already in
    /// `dest`, and folders dropped into themselves, are left alone.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, dest: PathBuf, copy: bool) {
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| !dest.starts_with(p) && (copy || p.parent() != Some(dest.as_path())))
            .collect();
        if paths.is_empty() {
            return;
        }
        if !copy {
            self.clear_marks();
        }
        self.transfer(paths, dest, !copy, false);
    }

    /// Copy (or move, when `cut`) `paths` into `dest` in the background,
    /// with progress, cancelling and undo.
    fn transfer(&mut self, paths: Vec<PathBuf>, dest: PathBuf, cut: bool, overwrite: bool) {
        let cb = Clipboard { paths, cut };
        let n = cb.paths.len();
        let label = format!(
            "{} {}",
            if cb.cut { "Moving" } else { "Copying" },
            plural(n)
        );
        let progress = Arc::new(ops::Progress::default());
        let shared = progress.clone();
        self.spawn_task(label, Some(progress), move || {
            let r = ops::paste(&cb.paths, &dest, cb.cut, overwrite, &shared);
            let verb = if cb.cut { "Moved" } else { "Copied" };
            let stopped = if r.cancelled {
                " before you cancelled"
            } else {
                ""
            };
            let what = if cb.cut { "move" } else { "copy" };
            TaskDone {
                summary: format!("{verb} {}{stopped}", plural(r.done.len())),
                select: r.done.first().cloned(),
                errors: r.errors,
                record: Some(Record::New(Op {
                    label: format!("{what} {}", plural(r.done.len())),
                    steps: r.steps,
                })),
            }
        });
    }

    pub fn trash(&mut self, paths: Vec<PathBuf>) {
        self.forget(&paths);
        let label = format!("Trashing {}", plural(paths.len()));
        self.spawn(label, move || {
            let (steps, errors) = ops::trash(&paths);
            let n = steps.len();
            let undoable: Vec<_> = steps
                .into_iter()
                .filter(|s| {
                    matches!(
                        s,
                        ops::Step::Trash {
                            trashed: Some(_),
                            ..
                        }
                    )
                })
                .collect();
            let label = format!("trash {}", plural(undoable.len()));
            TaskDone {
                summary: format!("Moved {} to Trash", plural(n)),
                errors,
                select: None,
                record: Some(Record::New(Op {
                    label,
                    steps: undoable,
                })),
            }
        });
    }

    pub fn delete(&mut self, paths: Vec<PathBuf>) {
        self.forget(&paths);
        let label = format!("Deleting {}", plural(paths.len()));
        self.spawn(label, move || {
            let errors = ops::delete(&paths);
            TaskDone {
                summary: format!("Deleted {} permanently (no undo)", plural(paths.len())),
                errors,
                select: None,
                record: None,
            }
        });
    }

    /// `a`: create a file, or a folder if the name ends with `/`.
    pub fn create(&mut self, name: &str) {
        match ops::create(&self.cwd, name) {
            Ok((path, new_root)) => {
                let label = format!("create {}", name.trim());
                self.history.record(Op {
                    label,
                    steps: vec![ops::Step::Create {
                        path: new_root,
                        trashed: None,
                    }],
                });
                self.reload();
                self.select_path(&path);
                self.message = Some(format!("Created {}", name.trim()));
            }
            Err(e) => self.error = Some(format!("create {name}: {e}")),
        }
    }

    /// `r`: rename the hovered entry.
    pub fn rename(&mut self, new_name: &str) {
        let Some(old) = self.hovered().map(|e| e.path.clone()) else {
            return;
        };
        match ops::rename(&old, new_name) {
            Ok(path) => {
                if path != old {
                    let label = format!("rename {} → {}", file_name(&old), file_name(&path));
                    self.history.record(Op {
                        label,
                        steps: vec![ops::Step::Move {
                            from: old.clone(),
                            to: path.clone(),
                        }],
                    });
                }
                if self.marks.remove(&old) {
                    self.marks.insert(path.clone());
                }
                self.reload();
                self.select_path(&path);
            }
            Err(e) => self.error = Some(format!("rename: {e}")),
        }
    }

    /// Apply an edited bulk-rename list right away (built-in editor).
    pub fn bulk_rename(&mut self, old: &[PathBuf], text: &str) {
        match ops::plan_bulk_rename(old, text, &self.cwd) {
            Err(e) => self.error = Some(format!("bulk rename: {e}")),
            Ok(plan) if plan.is_empty() => self.message = Some("Nothing renamed".into()),
            Ok(plan) => {
                let report = ops::execute_bulk_rename(&plan);
                let label = format!("rename {}", plural(report.done.len()));
                self.history.record(Op {
                    label,
                    steps: report.steps.clone(),
                });
                self.clear_marks();
                self.reload();
                if let Some(first) = report.done.first() {
                    self.select_path(first);
                }
                match report.errors.first() {
                    None => self.message = Some(format!("Renamed {}", plural(report.done.len()))),
                    Some(e) => self.error = Some(format!("bulk rename: {e}")),
                }
            }
        }
    }

    /// Bulk rename in an external editor command (e.g. `kitty nvim`):
    /// write the list to a temp file, wait for the editor, then apply.
    pub fn bulk_rename_external(&mut self, old: Vec<PathBuf>, text: String, editor: String) {
        let base = self.cwd.clone();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let file =
            std::env::temp_dir().join(format!("fm-bulk-rename-{}-{nanos}.txt", std::process::id()));
        if let Err(e) = std::fs::write(&file, text + "\n") {
            self.error = Some(format!("bulk rename: {e}"));
            return;
        }
        self.clear_marks();
        self.spawn(
            format!("Renaming {} in {editor}", plural(old.len())),
            move || {
                let fail = |e: String| TaskDone {
                    summary: "Bulk rename".into(),
                    errors: vec![e],
                    select: None,
                    record: None,
                };
                // `sh -c` lets FM_EDITOR contain arguments, e.g. "kitty nvim".
                let status = crate::shellpath::command("sh")
                    .arg("-c")
                    .arg(format!("{editor} \"$1\""))
                    .arg("sh")
                    .arg(&file)
                    .status();
                let text = std::fs::read_to_string(&file);
                let _ = std::fs::remove_file(&file);
                match status {
                    Err(e) => return fail(format!("cannot run {editor}: {e}")),
                    Ok(s) if !s.success() => {
                        return fail(format!("{editor} exited with {s}; nothing renamed"));
                    }
                    Ok(_) => {}
                }
                let text = match text {
                    Ok(t) => t,
                    Err(e) => return fail(e.to_string()),
                };
                match ops::plan_bulk_rename(&old, &text, &base) {
                    Err(e) => fail(e),
                    Ok(plan) => {
                        let r = ops::execute_bulk_rename(&plan);
                        let label = format!("rename {}", plural(r.done.len()));
                        TaskDone {
                            summary: format!("Renamed {}", plural(r.done.len())),
                            select: r.done.first().cloned(),
                            errors: r.errors,
                            record: Some(Record::New(Op {
                                label,
                                steps: r.steps,
                            })),
                        }
                    }
                }
            },
        );
    }

    /// A `[[run]]` command: `sh -c cmd sh <targets>` in the current folder.
    pub fn run_shell(&mut self, cmd: String, desc: String) {
        let targets = self.targets();
        let cwd = self.cwd.clone();
        self.spawn_detachable(desc.clone(), move || {
            let output = crate::shellpath::command("sh")
                .arg("-c")
                .arg(&cmd)
                .arg("sh")
                .args(&targets)
                .current_dir(&cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output();
            let errors = match output {
                Err(e) => vec![format!("cannot run: {e}")],
                Ok(o) if !o.status.success() => {
                    let stderr = String::from_utf8_lossy(&o.stderr);
                    let last = stderr
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("");
                    vec![format!("{} {last}", o.status)]
                }
                Ok(_) => Vec::new(),
            };
            TaskDone {
                summary: format!("Ran: {desc}"),
                errors,
                select: None,
                record: None,
            }
        });
    }

    /// Open a text file for editing: in `editor` if given (not waited
    /// for), else the system's default text editor.
    pub fn edit_file(&mut self, path: &Path, editor: Option<&str>) {
        let result = match editor {
            Some(ed) => crate::shellpath::command("sh")
                .arg("-c")
                .arg(format!("{ed} \"$1\""))
                .arg("sh")
                .arg(path)
                .spawn(),
            None if cfg!(target_os = "macos") => Command::new("open").arg("-t").arg(path).spawn(),
            None => Command::new("xdg-open").arg(path).spawn(),
        };
        match result {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(e) => self.error = Some(format!("cannot open {}: {e}", path.display())),
        }
    }

    /// `:wallpaper`: make the hovered image the desktop picture.
    pub fn set_wallpaper(&mut self) {
        let Some(e) = self.hovered() else { return };
        if e.is_dir || crate::style::Kind::of(&e.name, false) != crate::style::Kind::Image {
            self.error = Some(format!("{} is not an image", e.name));
            return;
        }
        let (path, name) = (e.path.clone(), e.name.clone());
        #[cfg(target_os = "macos")]
        let result = crate::macos::set_desktop_picture(&path);
        #[cfg(not(target_os = "macos"))]
        let result: Result<(), String> = {
            let _ = &path;
            Err("only on macOS".into())
        };
        match result {
            Ok(()) => self.message = Some(format!("Desktop picture: {name}")),
            Err(e) => self.error = Some(format!("cannot set the desktop picture: {e}")),
        }
    }

    /// `E`: extract the marked or hovered archives into the current folder.
    pub fn extract(&mut self) {
        let targets = self.targets();
        self.clear_marks();
        self.extract_paths(targets);
    }

    /// Extract these archives (others are skipped) into the current folder.
    fn extract_paths(&mut self, paths: Vec<PathBuf>) {
        let archives: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| !p.is_dir() && crate::archive::is_archive(&file_name(p)))
            .collect();
        if archives.is_empty() {
            self.error = Some("not an archive (E extracts zip, tar, 7z, rar …)".into());
            return;
        }
        let dir = self.cwd.clone();
        let label = match archives.as_slice() {
            [one] => format!("Extracting {}", file_name(one)),
            many => format!("Extracting {} archives", many.len()),
        };
        self.spawn(label, move || {
            let mut steps = Vec::new();
            let mut errors = Vec::new();
            for a in &archives {
                match crate::archive::extract(a, &dir) {
                    Ok(path) => steps.push(ops::Step::Create {
                        path,
                        trashed: None,
                    }),
                    Err(e) => errors.push(format!("{}: {e}", file_name(a))),
                }
            }
            let select = steps.first().and_then(|s| match s {
                ops::Step::Create { path, .. } => Some(path.clone()),
                _ => None,
            });
            let what = match select.as_deref() {
                Some(p) if steps.len() == 1 => file_name(p),
                _ => plural(steps.len()),
            };
            TaskDone {
                summary: format!("Extracted {what}"),
                errors,
                select,
                record: Some(Record::New(Op {
                    label: format!("extract {what}"),
                    steps,
                })),
            }
        });
    }

    /// `gz`: zip the marked or hovered items into the current folder. One
    /// item becomes `<name>.zip`, several become `Archive.zip` (like
    /// Finder); a taken name gets `_1`.
    pub fn compress(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.clear_marks();
        let dir = self.cwd.clone();
        let zip_name = match targets.as_slice() {
            [one] => format!("{}.zip", file_name(one)),
            _ => "Archive.zip".to_string(),
        };
        let dest = ops::unique_dest(&dir, std::ffi::OsStr::new(&zip_name));
        let label = format!("Compressing into {}", file_name(&dest));
        self.spawn(label, move || {
            let errors = match zip_into(&dir, &targets, &dest) {
                Ok(()) => Vec::new(),
                Err(e) => {
                    let _ = std::fs::remove_file(&dest);
                    vec![e]
                }
            };
            let ok = errors.is_empty();
            TaskDone {
                summary: format!("Compressed into {}", file_name(&dest)),
                errors,
                select: ok.then(|| dest.clone()),
                record: ok.then(|| {
                    Record::New(Op {
                        label: format!("compress {}", file_name(&dest)),
                        steps: vec![ops::Step::Create {
                            path: dest.clone(),
                            trashed: None,
                        }],
                    })
                }),
            }
        });
    }

    /// `u`: undo the last file operation.
    pub fn undo(&mut self) {
        match self.history.pop_undo() {
            Some(op) => self.replay(op, Direction::Undo),
            None => self.message = Some("Nothing to undo".into()),
        }
    }

    /// `<C-r>`: redo what was undone last.
    pub fn redo(&mut self) {
        match self.history.pop_redo() {
            Some(op) => self.replay(op, Direction::Redo),
            None => self.message = Some("Nothing to redo".into()),
        }
    }

    fn replay(&mut self, op: Op, dir: Direction) {
        let (verb, done) = match dir {
            Direction::Undo => ("Undoing", "Undid"),
            Direction::Redo => ("Redoing", "Redid"),
        };
        let label = op.label.clone();
        self.spawn(format!("{verb} {label}"), move || {
            let select = undo::focus(&op, dir);
            let (op, errors) = undo::apply(op, dir);
            let record = match dir {
                Direction::Undo => Record::Undone(op),
                Direction::Redo => Record::Redone(op),
            };
            TaskDone {
                summary: format!("{done}: {label}"),
                errors,
                select,
                record: Some(record),
            }
        });
    }

    /// Drop deleted paths from marks and clipboard.
    fn forget(&mut self, paths: &[PathBuf]) {
        for p in paths {
            self.marks.remove(p);
        }
        if let Some(cb) = &mut self.clipboard {
            cb.paths.retain(|p| !paths.contains(p));
            if cb.paths.is_empty() {
                self.clipboard = None;
            }
        }
    }

    // ---- background tasks ----------------------------------------------

    fn spawn(&mut self, label: String, job: impl FnOnce() -> TaskDone + Send + 'static) {
        self.spawn_task(label, None, job);
    }

    /// Like `spawn`, for jobs that may be long-lived apps rather than work
    /// to wait for (see `Task::detach_after`).
    fn spawn_detachable(&mut self, label: String, job: impl FnOnce() -> TaskDone + Send + 'static) {
        self.spawn_task(label, None, job);
        if let Some(t) = self.tasks.last_mut() {
            t.detach_after = Some(Duration::from_millis(1500));
        }
    }

    fn spawn_task(
        &mut self,
        label: String,
        progress: Option<Arc<ops::Progress>>,
        job: impl FnOnce() -> TaskDone + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
        self.tasks.push(Task {
            label,
            rx,
            progress,
            started: Instant::now(),
            detach_after: None,
        });
    }

    pub fn task_infos(&self) -> impl Iterator<Item = TaskInfo<'_>> {
        self.tasks.iter().filter(|t| !t.detached()).map(|t| {
            let bytes = t.progress.as_ref().map(|p| {
                let (done, total) = p.bytes();
                let secs = t.started.elapsed().as_secs_f64();
                (
                    done,
                    total,
                    if secs > 0.0 { done as f64 / secs } else { 0.0 },
                )
            });
            let cancelling = t.progress.as_ref().is_some_and(|p| p.is_cancelled());
            TaskInfo {
                label: &t.label,
                bytes,
                cancelling,
            }
        })
    }

    /// `<C-c>`: stop running copies and moves. What is already done stays;
    /// a half-copied item is removed.
    pub fn cancel_tasks(&mut self) {
        let mut n = 0;
        for p in self.tasks.iter().filter_map(|t| t.progress.as_ref()) {
            p.cancel();
            n += 1;
        }
        if n == 0 {
            self.message = Some("nothing to cancel".into());
        }
    }

    pub fn has_tasks(&self) -> bool {
        self.tasks.iter().any(|t| !t.detached())
    }

    /// Collect finished tasks. Returns true if any finished (UI changed).
    pub fn poll_tasks(&mut self) -> bool {
        let mut finished = Vec::new();
        self.tasks.retain(|t| match t.rx.try_recv() {
            Ok(done) => {
                // A launched app that quit fine needs no message hours later.
                if !(t.detached() && done.errors.is_empty()) {
                    finished.push(done);
                }
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                finished.push(TaskDone {
                    summary: format!("{} failed", t.label),
                    errors: vec!["worker thread crashed".into()],
                    select: None,
                    record: None,
                });
                false
            }
        });
        if finished.is_empty() {
            return false;
        }
        self.reload();
        for mut done in finished {
            match done.record.take() {
                Some(Record::New(op)) => self.history.record(op),
                Some(Record::Undone(op)) => self.history.push_redo(op),
                Some(Record::Redone(op)) => self.history.push_undo(op),
                None => {}
            }
            if let Some(p) = &done.select {
                self.select_path(p);
            }
            match done.errors.as_slice() {
                [] => self.message = Some(done.summary),
                [first, rest @ ..] => {
                    let more = if rest.is_empty() {
                        String::new()
                    } else {
                        format!(" (+{} more)", rest.len())
                    };
                    self.error = Some(format!("{}; error: {first}{more}", done.summary));
                }
            }
        }
        true
    }
}

/// Open a file with the OS default application.
/// Zip `items` (all in `dir`) into `dest`, storing them by name so the
/// archive holds `photos/…`, not the whole path. Symlinks stay links, and
/// Finder's .DS_Store files are left out.
fn zip_into(dir: &Path, items: &[PathBuf], dest: &Path) -> Result<(), String> {
    let names: Vec<&std::ffi::OsStr> = items.iter().filter_map(|p| p.file_name()).collect();
    let out = Command::new("zip")
        .arg("-r")
        .arg("-q")
        .arg("-y")
        .arg(dest)
        .args(&names)
        .args(["-x", "*.DS_Store"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run zip: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().last().unwrap_or("zip failed").to_string())
    }
}

fn open_external(path: &Path) -> std::io::Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        Command::new("xdg-open")
    };
    let mut child = cmd.arg(path).spawn()?;
    // Reap the child in the background so it doesn't linger as a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn file_stamp(path: &Path) -> Stamp {
    std::fs::metadata(path).map_or((None, 0), |m| (m.modified().ok(), m.len()))
}

fn file_info(e: &Entry) -> FileInfo {
    let meta = std::fs::metadata(&e.path).ok();
    let modified = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| {
        let ts = jiff::Timestamp::try_from(t).ok()?;
        Some(
            ts.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string(),
        )
    });
    FileInfo {
        size: (!e.is_dir).then_some(e.size),
        modified,
        permissions: meta
            .as_ref()
            .map_or_else(String::new, |m| permissions(m, e.is_symlink)),
        link_target: e
            .is_symlink
            .then(|| std::fs::read_link(&e.path).ok())
            .flatten()
            .map(|t| t.display().to_string()),
    }
}

#[cfg(unix)]
fn permissions(meta: &std::fs::Metadata, is_symlink: bool) -> String {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode();
    let kind = if is_symlink {
        'l'
    } else if meta.is_dir() {
        'd'
    } else {
        '-'
    };
    let bits = "rwxrwxrwx"
        .chars()
        .enumerate()
        .map(|(i, c)| if mode & (1 << (8 - i)) != 0 { c } else { '-' });
    std::iter::once(kind).chain(bits).collect()
}

#[cfg(not(unix))]
fn permissions(meta: &std::fs::Metadata, _is_symlink: bool) -> String {
    if meta.permissions().readonly() {
        "read-only".into()
    } else {
        String::new()
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn plural(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_keep_their_own_folder_and_history() {
        let root = std::env::temp_dir().join(format!("fm-test-tabs-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        let mut app = App::new(a.clone());
        app.cd(a.join("sub")); // history in tab 1: a -> a/sub
        app.new_tab(b.clone());
        assert_eq!(app.active_tab, 1);
        assert_eq!(app.tab_titles(), ["sub", "b"]);

        app.switch_tab(0);
        assert_eq!(app.cwd, a.join("sub"));
        app.back(); // tab 1's history survived the switch
        assert_eq!(app.cwd, a);

        app.switch_tab(1);
        assert_eq!(app.cwd, b);
        assert!(app.close_tab());
        assert_eq!((app.active_tab, app.cwd.clone()), (0, a));
        assert!(!app.close_tab()); // can't close the last tab

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn launched_apps_leave_the_status_bar() {
        let root = std::env::temp_dir().join(format!("fm-test-run-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut app = App::new(root.clone());

        // Quick commands report back as before.
        app.run_shell("true".into(), "quick".into());
        std::thread::sleep(Duration::from_millis(300));
        assert!(app.poll_tasks());
        assert_eq!(app.message.as_deref(), Some("Ran: quick"));

        // One that keeps running (like `kitty -1 nvim`) is dropped from the
        // status bar, and its later quiet exit shows nothing.
        app.message = None;
        app.run_shell("sleep 2".into(), "app".into());
        assert!(app.has_tasks());
        std::thread::sleep(Duration::from_millis(1600));
        assert!(!app.has_tasks());
        assert_eq!(app.task_infos().count(), 0);
        std::thread::sleep(Duration::from_millis(700));
        app.poll_tasks();
        assert!(app.message.is_none());

        // But a launched app that fails still says so.
        app.run_shell("sleep 1.6; echo boom >&2; exit 3".into(), "bad".into());
        std::thread::sleep(Duration::from_millis(2000));
        app.poll_tasks();
        assert!(app.error.as_deref().unwrap_or("").contains("boom"));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn compress_names_the_zip_after_the_item() {
        let root = std::env::temp_dir().join(format!("fm-test-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("photos")).unwrap();
        std::fs::write(root.join("photos/a.txt"), "a").unwrap();
        std::fs::write(root.join("notes.txt"), "n").unwrap();
        let mut app = App::new(root.clone());
        let wait = |app: &mut App| {
            while app.has_tasks() {
                std::thread::sleep(Duration::from_millis(20));
                app.poll_tasks();
            }
            app.poll_tasks();
        };
        let go = |app: &mut App, name: &str| {
            let i = app.entries.iter().position(|e| e.name == name).unwrap();
            app.select(i);
        };

        go(&mut app, "photos");
        app.compress();
        wait(&mut app);
        assert!(root.join("photos.zip").is_file(), "{:?}", app.error);
        assert_eq!(app.hovered().unwrap().name, "photos.zip");
        // Stored as photos/a.txt, not the full path.
        let listing = crate::archive::list(&root.join("photos.zip")).unwrap();
        assert!(listing.items.iter().any(|it| it.path == "photos/a.txt"));

        go(&mut app, "photos");
        app.compress();
        wait(&mut app);
        assert!(root.join("photos_1.zip").is_file());

        go(&mut app, "photos");
        app.toggle_mark();
        go(&mut app, "notes.txt");
        app.toggle_mark();
        app.compress();
        wait(&mut app);
        assert!(root.join("Archive.zip").is_file());

        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// Set the folders' sizes; re-sort when sorted by size and one changed.
/// True if the order may have changed.
fn update_dir_sizes(
    entries: &mut [Entry],
    sort: fs::Sort,
    size: &impl Fn(&Path) -> Option<u64>,
) -> bool {
    let mut changed = false;
    for e in entries.iter_mut().filter(|e| e.is_dir) {
        if let Some(b) = size(&e.path) {
            if e.size != b {
                e.size = b;
                changed = true;
            }
        }
    }
    if changed && sort.by == fs::SortBy::Size {
        fs::sort(entries, sort);
        return true;
    }
    false
}

#[cfg(test)]
mod dir_size_tests {
    use super::*;

    fn dir(name: &str, size: u64) -> Entry {
        Entry {
            name: name.into(),
            path: PathBuf::from("/x").join(name),
            is_dir: true,
            is_symlink: false,
            size,
            modified: None,
            hidden: false,
        }
    }

    #[test]
    fn size_sort_uses_counted_folder_sizes() {
        let by_size = fs::Sort {
            by: fs::SortBy::Size,
            reverse: false,
        };
        let mut entries = vec![dir("a", 96), dir("b", 96), dir("c", 96)];
        let counted = |p: &Path| match p.file_name()?.to_str()? {
            "a" => Some(10),
            "c" => Some(5000),
            _ => None, // not counted yet
        };
        assert!(update_dir_sizes(&mut entries, by_size, &counted));
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["c", "b", "a"]);
        // Nothing new: no re-sort.
        assert!(!update_dir_sizes(&mut entries, by_size, &counted));
        // Sorted by name: sizes are set but the order stays.
        let mut entries = vec![dir("a", 96), dir("c", 96)];
        assert!(!update_dir_sizes(
            &mut entries,
            fs::Sort::default(),
            &counted
        ));
        assert_eq!(entries[1].size, 5000);
    }
}
