//! The fuzzy picker behind `z` (files below the current folder) and `Z`
//! (frequently visited folders).
//!
//! For `z`, a parallel walk (the `ignore` crate, as used by ripgrep and fd,
//! so `.gitignore` is respected) streams paths in on background threads
//! while you type. Matching uses nucleo, the matcher from the Helix editor.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use ignore::{WalkBuilder, WalkState};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// Stop walking after this many entries (e.g. when started from `/`).
pub const MAX_ITEMS: usize = 300_000;

pub struct Item {
    /// What is shown and matched against (relative path, `/` after dirs).
    pub text: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

pub struct Finder {
    pub title: String,
    items: Vec<Item>,
    rx: Option<Receiver<Item>>,
    cancel: Arc<AtomicBool>,
    matcher: Matcher,
    query: String,
    pattern: Pattern,
    /// (score, item index), best first once sorted.
    matches: Vec<(u32, usize)>,
    needs_sort: bool,
    pub selected: usize,
    /// First visible row of the result list.
    pub top: usize,
}

impl Finder {
    fn new(
        title: String,
        items: Vec<Item>,
        rx: Option<Receiver<Item>>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        let mut f = Finder {
            title,
            items: Vec::new(),
            rx,
            cancel,
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
            query: String::new(),
            pattern: Pattern::default(),
            matches: Vec::new(),
            needs_sort: false,
            selected: 0,
            top: 0,
        };
        f.add_items(items);
        f
    }

    /// Files and folders below `root`, found in the background.
    pub fn files(title: String, root: PathBuf, show_hidden: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::spawn(move || {
            let count = Arc::new(AtomicUsize::new(0));
            WalkBuilder::new(&root)
                .hidden(!show_hidden)
                .follow_links(false)
                .filter_entry(|e| e.file_name() != ".git")
                .build_parallel()
                .run(|| {
                    let (tx, stop, count, root) =
                        (tx.clone(), stop.clone(), count.clone(), root.clone());
                    Box::new(move |entry| {
                        if stop.load(Ordering::Relaxed) {
                            return WalkState::Quit;
                        }
                        let Ok(entry) = entry else {
                            return WalkState::Continue;
                        };
                        if entry.depth() == 0 {
                            return WalkState::Continue; // the root itself
                        }
                        if count.fetch_add(1, Ordering::Relaxed) >= MAX_ITEMS {
                            return WalkState::Quit;
                        }
                        let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
                        let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
                        let mut text = rel.to_string_lossy().into_owned();
                        if is_dir {
                            text.push('/');
                        }
                        let item = Item {
                            text,
                            path: entry.into_path(),
                            is_dir,
                        };
                        if tx.send(item).is_err() {
                            WalkState::Quit
                        } else {
                            WalkState::Continue
                        }
                    })
                });
            // All senders drop here, which tells the picker the walk is done.
        });
        Self::new(title, Vec::new(), Some(rx), cancel)
    }

    /// A fixed list (used for `Z`), already in the preferred order.
    pub fn list(title: String, items: Vec<Item>) -> Self {
        Self::new(title, items, None, Arc::new(AtomicBool::new(true)))
    }

    /// Still walking the filesystem?
    pub fn is_loading(&self) -> bool {
        self.rx.is_some()
    }

    pub fn total(&self) -> usize {
        self.items.len()
    }

    pub fn truncated(&self) -> bool {
        self.items.len() >= MAX_ITEMS
    }

    /// Take in newly found paths. Returns true if anything changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut new = Vec::new();
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(item) => new.push(item),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.rx = None;
        }
        let changed = finished || !new.is_empty();
        self.add_items(new);
        changed
    }

    fn add_items(&mut self, new: Vec<Item>) {
        let start = self.items.len();
        self.items.extend(new);
        let mut buf = Vec::new();
        for i in start..self.items.len() {
            if let Some(score) = self.score(i, &mut buf) {
                self.matches.push((score, i));
                self.needs_sort = true;
            }
        }
    }

    fn score(&mut self, i: usize, buf: &mut Vec<char>) -> Option<u32> {
        if self.query.is_empty() {
            return Some(0);
        }
        self.pattern
            .score(Utf32Str::new(&self.items[i].text, buf), &mut self.matcher)
    }

    pub fn set_query(&mut self, query: &str) {
        if query == self.query {
            return;
        }
        // Typing more characters can only narrow the matches, so only the
        // current matches need rescoring.
        let narrowing = !self.query.is_empty() && query.starts_with(self.query.as_str());
        self.query = query.to_string();
        self.pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
        let candidates: Vec<usize> = if narrowing {
            self.matches.iter().map(|&(_, i)| i).collect()
        } else {
            (0..self.items.len()).collect()
        };
        let mut buf = Vec::new();
        self.matches = candidates
            .into_iter()
            .filter_map(|i| self.score(i, &mut buf).map(|s| (s, i)))
            .collect();
        self.needs_sort = true;
        self.selected = 0;
        self.top = 0;
    }

    /// Best matches first; ties keep the original order (walk order, or
    /// frecency order for `Z`).
    pub fn matches(&mut self) -> &[(u32, usize)] {
        if self.needs_sort {
            self.matches
                .sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            self.needs_sort = false;
        }
        &self.matches
    }

    pub fn item(&self, i: usize) -> &Item {
        &self.items[i]
    }

    /// Char positions in item `i`'s text that match the query.
    pub fn highlights(&mut self, i: usize) -> Vec<u32> {
        let mut idx = Vec::new();
        if !self.query.is_empty() {
            let mut buf = Vec::new();
            self.pattern.indices(
                Utf32Str::new(&self.items[i].text, &mut buf),
                &mut self.matcher,
                &mut idx,
            );
            idx.sort_unstable();
            idx.dedup();
        }
        idx
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.matches.len();
        if len > 0 {
            self.selected = (self.selected as isize + delta).clamp(0, len as isize - 1) as usize;
        }
    }

    /// Keep the selection inside a window of `rows` visible rows.
    pub fn scroll_into_view(&mut self, rows: usize) {
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
    }

    pub fn selected_item(&mut self) -> Option<&Item> {
        let sel = self.selected;
        let i = self.matches().get(sel)?.1;
        Some(&self.items[i])
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // Closing the picker stops the walk.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn texts(f: &mut Finder) -> Vec<String> {
        let ids: Vec<usize> = f.matches().iter().map(|&(_, i)| i).collect();
        ids.into_iter().map(|i| f.item(i).text.clone()).collect()
    }

    #[test]
    fn fuzzy_matching_ranks_and_narrows() {
        let items = ["src/main.rs", "src/gui.rs", "docs/manual.md", "Cargo.toml"]
            .iter()
            .map(|t| Item {
                text: t.to_string(),
                path: PathBuf::from(t),
                is_dir: false,
            })
            .collect();
        let mut f = Finder::list("t".into(), items);
        assert_eq!(texts(&mut f).len(), 4); // empty query: everything, original order

        f.set_query("mn");
        let got = texts(&mut f);
        assert!(
            got.contains(&"src/main.rs".to_string()) && got.contains(&"docs/manual.md".to_string())
        );
        assert!(!got.contains(&"Cargo.toml".to_string()));

        f.set_query("mnrs"); // narrowing
        assert_eq!(texts(&mut f), ["src/main.rs"]);
        let first = f.matches()[0].1;
        let hl = f.highlights(first);
        assert_eq!(hl.len(), 4);

        f.set_query("toml"); // not narrowing: rescans everything
        assert_eq!(texts(&mut f), ["Cargo.toml"]);
    }

    #[test]
    fn walks_a_folder_respecting_gitignore() {
        let root = std::env::temp_dir().join(format!("fm-test-finder-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap(); // makes .gitignore apply
        std::fs::write(root.join("a/b/deep.txt"), "").unwrap();
        std::fs::write(root.join("skip.log"), "").unwrap();
        std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();

        let mut f = Finder::files("t".into(), root.clone(), false);
        let deadline = Instant::now() + Duration::from_secs(5);
        while f.is_loading() && Instant::now() < deadline {
            f.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut got = texts(&mut f);
        got.sort();
        assert_eq!(got, ["a/", "a/b/", "a/b/deep.txt"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
