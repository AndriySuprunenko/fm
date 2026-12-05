//! Notices when files change in the folders on screen (another app saved a
//! file, a download finished, a disk was plugged in), so fm can re-read
//! them without `R`.
//!
//! Each folder is watched on its own, not its subfolders: a busy folder
//! deep below (caches, builds) doesn't keep waking fm.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eframe::egui::Context;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

pub struct Watcher {
    inner: Option<RecommendedWatcher>,
    watched: Vec<PathBuf>,
    /// Something changed in a watched folder since the last `take_changed`.
    changed: Arc<AtomicBool>,
}

impl Watcher {
    pub fn new(ctx: Context) -> Self {
        let changed = Arc::new(AtomicBool::new(false));
        let flag = changed.clone();
        let inner = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            flag.store(true, Ordering::Relaxed);
            // Let a burst of changes (a big copy) settle before re-reading.
            ctx.request_repaint_after(Duration::from_millis(150));
        })
        .ok();
        Watcher {
            inner,
            watched: Vec::new(),
            changed,
        }
    }

    /// Watch exactly these folders (and stop watching the others).
    pub fn watch(&mut self, dirs: &[&Path]) {
        if self
            .watched
            .iter()
            .map(PathBuf::as_path)
            .eq(dirs.iter().copied())
        {
            return;
        }
        let Some(inner) = &mut self.inner else { return };
        for old in self.watched.drain(..) {
            let _ = inner.unwatch(&old);
        }
        for dir in dirs {
            // A folder that can't be watched (gone, no permission) just
            // isn't refreshed automatically; `R` still works.
            let _ = inner.watch(dir, RecursiveMode::NonRecursive);
            self.watched.push(dir.to_path_buf());
        }
    }

    /// Whether anything changed since the last call.
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }
}
