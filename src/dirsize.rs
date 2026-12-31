//! Folder sizes: the total of every file inside, worked out on a background
//! thread (like `du`), one folder at a time, and remembered for a while.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How long a finished size is trusted before it is counted again.
const FRESH: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    /// Still counting: the bytes found so far.
    Counting(u64),
    Done(u64),
}

#[derive(Default)]
struct State {
    sizes: HashMap<PathBuf, (Size, Instant)>,
    /// Waiting folders, the first is next.
    queue: VecDeque<PathBuf>,
    /// The folders the window shows now; a walk of any other one stops.
    wanted: HashSet<PathBuf>,
    waker: Option<Box<dyn Fn() + Send>>,
}

#[derive(Clone)]
pub struct DirSizes {
    shared: Arc<(Mutex<State>, Condvar)>,
}

impl DirSizes {
    pub fn new() -> Self {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("dir-sizes".into())
            .spawn(move || run(&worker))
            .expect("spawn dir-sizes thread");
        DirSizes { shared }
    }

    /// Called when a size changes, so the window redraws.
    pub fn set_waker(&self, f: impl Fn() + Send + 'static) {
        self.shared.0.lock().unwrap().waker = Some(Box::new(f));
    }

    /// The folders to count, most wanted first. Replaces the last request
    /// (so the hovered folder can jump the queue); folders counted recently
    /// are not counted again.
    pub fn want(&self, dirs: &[&Path]) {
        let (lock, cv) = &*self.shared;
        let mut s = lock.lock().unwrap();
        let wanted: HashSet<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
        let queue: VecDeque<PathBuf> = dirs
            .iter()
            .filter(|d| match s.sizes.get(**d) {
                Some((Size::Done(_), at)) => at.elapsed() > FRESH,
                Some((Size::Counting(_), _)) => false, // being counted now
                None => true,
            })
            .map(|d| d.to_path_buf())
            .collect();
        s.wanted = wanted;
        s.queue = queue;
        cv.notify_one();
    }

    pub fn get(&self, dir: &Path) -> Option<Size> {
        self.shared
            .0
            .lock()
            .unwrap()
            .sizes
            .get(dir)
            .map(|(s, _)| *s)
    }

    /// Forget every size (`R` reload), so they are counted again.
    pub fn clear(&self) {
        let mut s = self.shared.0.lock().unwrap();
        s.sizes
            .retain(|_, (size, _)| matches!(size, Size::Counting(_)));
    }
}

fn run(shared: &(Mutex<State>, Condvar)) {
    let (lock, cv) = shared;
    loop {
        let dir = {
            let mut s = lock.lock().unwrap();
            loop {
                if let Some(d) = s.queue.pop_front() {
                    // Marked as being counted, so `want` doesn't queue it again.
                    s.sizes
                        .insert(d.clone(), (Size::Counting(0), Instant::now()));
                    break d;
                }
                s = cv.wait(s).unwrap();
            }
        };
        let mut total = 0u64;
        let mut seen = 0u32;
        let mut last_report = Instant::now();
        let finished = walk(&dir, device(&dir), &mut total, &mut |bytes| {
            seen += 1;
            if seen % 2048 != 0 {
                return true;
            }
            let mut s = lock.lock().unwrap();
            if !s.wanted.contains(&dir) {
                s.sizes.remove(&dir);
                return false; // not shown any more
            }
            if last_report.elapsed() > Duration::from_millis(250) {
                last_report = Instant::now();
                s.sizes
                    .insert(dir.clone(), (Size::Counting(bytes), Instant::now()));
                if let Some(w) = &s.waker {
                    w();
                }
            }
            true
        });
        let mut s = lock.lock().unwrap();
        if finished {
            s.sizes.insert(dir, (Size::Done(total), Instant::now()));
        } else {
            s.sizes.remove(&dir);
        }
        if let Some(w) = &s.waker {
            w();
        }
    }
}

fn device(p: &Path) -> Option<u64> {
    std::fs::symlink_metadata(p)
        .ok()
        .and_then(|m| device_of(&m))
}

#[cfg(unix)]
fn device_of(m: &std::fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(m.dev())
}

#[cfg(not(unix))]
fn device_of(_: &std::fs::Metadata) -> Option<u64> {
    None
}

/// Add up the files under `dir`, without following links or going onto
/// another disk. `tick` is called for every entry with the total so far;
/// returning false stops the walk (and `walk` returns false).
fn walk(dir: &Path, dev: Option<u64>, total: &mut u64, tick: &mut dyn FnMut(u64) -> bool) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return true; // unreadable: counts as empty
    };
    for entry in rd.flatten() {
        let Ok(meta) = entry.metadata() else { continue }; // does not follow links
        if meta.is_dir() {
            if dev.is_some() && device_of(&meta) != dev {
                continue; // a mounted disk
            }
            if !walk(&entry.path(), dev, total, tick) {
                return false;
            }
        } else if meta.is_file() {
            *total += meta.len(); // links count as nothing
        }
        if !tick(*total) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_up_nested_files() {
        let tmp = std::env::temp_dir().join(format!("fm-dirsize-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("a/b")).unwrap();
        std::fs::write(tmp.join("one"), vec![0u8; 1000]).unwrap();
        std::fs::write(tmp.join("a/two"), vec![0u8; 200]).unwrap();
        std::fs::write(tmp.join("a/b/three"), vec![0u8; 30]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&tmp, tmp.join("a/loop")).unwrap();

        let sizes = DirSizes::new();
        let (tx, rx) = std::sync::mpsc::channel();
        sizes.set_waker(move || {
            let _ = tx.send(());
        });
        sizes.want(&[tmp.as_path(), &tmp.join("a")]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(matches!(sizes.get(&tmp), Some(Size::Done(_)))
            && matches!(sizes.get(&tmp.join("a")), Some(Size::Done(_))))
        {
            assert!(Instant::now() < deadline, "timed out");
            let _ = rx.recv_timeout(Duration::from_millis(100));
        }
        assert_eq!(sizes.get(&tmp), Some(Size::Done(1230)));
        assert_eq!(sizes.get(&tmp.join("a")), Some(Size::Done(230)));
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
