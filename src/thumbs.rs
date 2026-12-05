//! Thumbnails for the grid view, made in the background. The newest
//! requests go first, so the tiles on screen fill in before ones you
//! scrolled past.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

/// Pixels on the longer side (enough for sharp tiles on Retina screens).
const SIDE: u32 = 192;
const WORKERS: usize = 2;
/// Bigger images are skipped: decoding them would take too long.
const MAX_FILE_BYTES: u64 = 80 * 1024 * 1024;

type Queue = Arc<(Mutex<Vec<PathBuf>>, Condvar)>;
type Done = (PathBuf, Option<(u32, u32, Vec<u8>)>);

pub struct Thumbs {
    queue: Queue,
    rx: Receiver<Done>,
    asked: HashSet<PathBuf>,
    /// None: no thumbnail possible, show the icon.
    ready: HashMap<PathBuf, Option<TextureHandle>>,
    /// The folder these thumbnails belong to.
    dir: PathBuf,
}

impl Thumbs {
    pub fn new(ctx: egui::Context) -> Self {
        let queue: Queue = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let (tx, rx) = mpsc::channel();
        for _ in 0..WORKERS {
            let (queue, tx, ctx) = (queue.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || worker(&queue, &tx, &ctx));
        }
        Self {
            queue,
            rx,
            asked: HashSet::new(),
            ready: HashMap::new(),
            dir: PathBuf::new(),
        }
    }

    /// Forget everything when the folder changes, so memory stays small.
    pub fn set_dir(&mut self, dir: &Path) {
        if self.dir != dir {
            self.dir = dir.to_path_buf();
            self.asked.clear();
            self.ready.clear();
            self.queue
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
        }
    }

    /// Take finished thumbnails and turn them into textures.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((path, img)) = self.rx.try_recv() {
            if !path.starts_with(&self.dir) {
                continue; // from a folder we left
            }
            let tex = img.map(|(w, h, rgba)| {
                let image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                ctx.load_texture(path.to_string_lossy(), image, TextureOptions::LINEAR)
            });
            self.ready.insert(path, tex);
        }
    }

    /// The thumbnail for `path`, asking for it if needed. `None` while it
    /// is being made, or when there is none.
    pub fn get(&mut self, path: &Path) -> Option<&TextureHandle> {
        if let Some(t) = self.ready.get(path) {
            return t.as_ref();
        }
        if self.asked.insert(path.to_path_buf()) {
            let (lock, cvar) = &*self.queue;
            lock.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(path.to_path_buf());
            cvar.notify_one();
        }
        None
    }
}

fn worker(queue: &Queue, tx: &Sender<Done>, ctx: &egui::Context) {
    let (lock, cvar) = &**queue;
    loop {
        let path = {
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(p) = q.pop() {
                    break p;
                }
                q = cvar.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_FILE_BYTES);
        let img = if small {
            crate::preview::thumbnail(&path, SIDE)
        } else {
            None
        };
        if tx.send((path, img)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}
