//! File operations: copy, move, trash, delete, create, rename.
//! Pure filesystem code with no UI state, so it can run on a worker thread.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Shared between a copy/move worker and the UI: bytes done out of the
/// total, and a cancel flag the worker checks between chunks.
#[derive(Debug, Default)]
pub struct Progress {
    total: AtomicU64,
    done: AtomicU64,
    cancel: AtomicBool,
}

impl Progress {
    fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    /// (bytes done, bytes total).
    pub fn bytes(&self) -> (u64, u64) {
        (
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn check(&self) -> io::Result<()> {
        if self.is_cancelled() {
            Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
        } else {
            Ok(())
        }
    }
}

/// Files at least this big are copied in chunks so progress moves smoothly;
/// smaller ones use the OS copy (which can clone instantly on APFS).
const CHUNKED_COPY_MIN: u64 = 8 << 20;

/// Total size of the files in a tree (symlinks count as 0).
pub fn tree_size(p: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(p) else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(p).map_or(0, |rd| rd.flatten().map(|e| tree_size(&e.path())).sum())
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

fn copy_file(src: &Path, dst: &Path, meta: &fs::Metadata, progress: &Progress) -> io::Result<()> {
    if meta.len() < CHUNKED_COPY_MIN {
        fs::copy(src, dst)?;
        progress.add(meta.len());
        return Ok(());
    }
    let result = (|| {
        let mut r = fs::File::open(src)?;
        let mut w = fs::File::create(dst)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            progress.check()?;
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
            progress.add(n as u64);
        }
        w.set_permissions(meta.permissions())?;
        if let Ok(t) = meta.modified() {
            let _ = w.set_modified(t);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(dst); // don't leave half a file behind
    }
    result
}

/// True if something (file, dir, or even a dangling symlink) is at `p`.
fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// `dir/name`, or `dir/name_1.ext`, `dir/name_2.ext`, ... if that's taken.
pub fn unique_dest(dir: &Path, name: &OsStr) -> PathBuf {
    let candidate = dir.join(name);
    if !exists(&candidate) {
        return candidate;
    }
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or(name).to_string_lossy();
    let ext = p.extension().map(|e| e.to_string_lossy());
    (1..)
        .map(|i| match &ext {
            Some(ext) => dir.join(format!("{stem}_{i}.{ext}")),
            None => dir.join(format!("{stem}_{i}")),
        })
        .find(|c| !exists(c))
        .expect("infinite iterator")
}

/// Copy a file, symlink (as a link), or whole directory tree.
#[cfg(test)]
pub fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    copy_tree(src, dst, &Progress::default())
}

fn copy_tree(src: &Path, dst: &Path, progress: &Progress) -> io::Result<()> {
    progress.check()?;
    let meta = fs::symlink_metadata(src)?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(fs::read_link(src)?, dst)?;
        #[cfg(not(unix))]
        fs::copy(src, dst)?;
    } else if ft.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dst.join(entry.file_name()), progress)?;
        }
        // Set permissions last, in case the source dir is read-only.
        fs::set_permissions(dst, meta.permissions())?;
    } else {
        copy_file(src, dst, &meta, progress)?;
    }
    Ok(())
}

/// Remove a file, symlink, or directory tree (no trash!).
pub fn remove_path(p: &Path) -> io::Result<()> {
    if fs::symlink_metadata(p)?.is_dir() {
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
}

/// Move via rename; across filesystems fall back to copy + delete.
/// `size` is the tree's size, credited at once when a rename is enough.
fn move_path(src: &Path, dst: &Path, size: u64, progress: &Progress) -> io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => {
            progress.add(size);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            if let Err(e) = copy_tree(src, dst, progress) {
                if e.kind() != io::ErrorKind::AlreadyExists {
                    let _ = remove_path(dst); // the source is still complete
                }
                return Err(e);
            }
            remove_path(src)
        }
        Err(e) => Err(e),
    }
}

/// One undoable change to the filesystem (see `undo.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `path` was moved to the Trash, where it is now `trashed` (unknown on
    /// systems that don't say where, which makes the step not undoable).
    Trash {
        path: PathBuf,
        trashed: Option<PathBuf>,
    },
    /// Moved or renamed.
    Move { from: PathBuf, to: PathBuf },
    /// A new file or folder (copy, create, extract). Undoing it moves it to
    /// the Trash, at `trashed`.
    Create {
        path: PathBuf,
        trashed: Option<PathBuf>,
    },
}

#[derive(Debug, Default)]
pub struct Report {
    /// Paths that now exist as a result of the operation.
    pub done: Vec<PathBuf>,
    /// What changed, for undo.
    pub steps: Vec<Step>,
    pub errors: Vec<String>,
    /// Stopped early by the user.
    pub cancelled: bool,
}

fn display_name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Copy or move `srcs` into `dest_dir`. Name clashes get a `_1` suffix,
/// unless `overwrite` is set, in which case the existing item goes to the
/// trash first.
pub fn paste(
    srcs: &[PathBuf],
    dest_dir: &Path,
    cut: bool,
    overwrite: bool,
    progress: &Progress,
) -> Report {
    let mut report = Report::default();
    let sizes: Vec<u64> = srcs.iter().map(|s| tree_size(s)).collect();
    progress.total.store(sizes.iter().sum(), Ordering::Relaxed);
    for (src, &size) in srcs.iter().zip(&sizes) {
        if progress.is_cancelled() {
            report.cancelled = true;
            break;
        }
        let Some(name) = src.file_name() else {
            report
                .errors
                .push(format!("cannot paste {}", src.display()));
            continue;
        };
        if dest_dir.starts_with(src) {
            report
                .errors
                .push(format!("cannot paste {} into itself", display_name(src)));
            continue;
        }
        if cut && src.parent() == Some(dest_dir) {
            progress.add(size);
            continue; // moving into the same folder: nothing to do
        }
        let dst = if overwrite {
            let dst = dest_dir.join(name);
            if dst == *src {
                continue;
            }
            if exists(&dst) {
                match trash_one(&dst) {
                    Ok(trashed) => report.steps.push(Step::Trash {
                        path: dst.clone(),
                        trashed,
                    }),
                    Err(e) => {
                        report.errors.push(format!("{}: {e}", display_name(&dst)));
                        continue;
                    }
                }
            }
            dst
        } else {
            unique_dest(dest_dir, name)
        };
        let result = if cut {
            move_path(src, &dst, size, progress)
        } else {
            copy_tree(src, &dst, progress).inspect_err(|e| {
                if e.kind() != io::ErrorKind::AlreadyExists {
                    let _ = remove_path(&dst); // drop a partial copy
                }
            })
        };
        match result {
            Ok(()) => {
                report.steps.push(if cut {
                    Step::Move {
                        from: src.clone(),
                        to: dst.clone(),
                    }
                } else {
                    Step::Create {
                        path: dst.clone(),
                        trashed: None,
                    }
                });
                report.done.push(dst);
            }
            Err(_) if progress.is_cancelled() => {
                report.cancelled = true;
                break;
            }
            Err(e) => report.errors.push(format!("{}: {e}", display_name(src))),
        }
    }
    report
}

/// Move paths to the system trash, one by one. Returns a step for each
/// path trashed (with where it ended up, if the system says) and an error
/// for each failure.
pub fn trash(paths: &[PathBuf]) -> (Vec<Step>, Vec<String>) {
    let mut steps = Vec::new();
    let mut errors = Vec::new();
    for p in paths {
        match trash_one(p) {
            Ok(trashed) => steps.push(Step::Trash {
                path: p.clone(),
                trashed,
            }),
            Err(e) => errors.push(format!("{}: {e}", display_name(p))),
        }
    }
    (steps, errors)
}

/// Trash one item; returns its new path inside the Trash when known.
#[cfg(target_os = "macos")]
pub fn trash_one(path: &Path) -> Result<Option<PathBuf>, String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let Some(s) = path.to_str() else {
        // Not valid UTF-8: NSString can't hold it, use the trash crate.
        return trash::delete(path)
            .map(|()| None)
            .map_err(|e| e.to_string());
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(s));
    let mut resulting = None;
    match NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
    {
        Ok(()) => Ok(resulting
            .and_then(|u| u.path())
            .map(|p| PathBuf::from(p.to_string()))),
        // Apps without Full Disk Access may not write to some Trash
        // folders (an iCloud Drive Desktop's goes to iCloud's Trash), but
        // Finder may. macOS asks once whether fm can control Finder.
        Err(e) => trash_with_finder(path).map(Some).map_err(|finder| {
            let ns = e.localizedDescription().to_string();
            if finder.is_empty() {
                ns
            } else {
                format!("{ns} (Finder: {finder})")
            }
        }),
    }
}

/// Ask Finder to trash `path`; returns where it went in the Trash.
#[cfg(target_os = "macos")]
fn trash_with_finder(path: &Path) -> Result<PathBuf, String> {
    let out = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "tell application \"Finder\" to set r to delete (POSIX file (item 1 of argv) as alias)",
            "-e",
            "return POSIX path of (r as alias)",
            "-e",
            "end run",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let trashed = stdout.trim_end_matches('\n');
    if out.status.success() && !trashed.is_empty() {
        // Folders come back as ".../name/"; keep the path without it.
        let trashed = if trashed.len() > 1 {
            trashed.trim_end_matches('/')
        } else {
            trashed
        };
        return Ok(PathBuf::from(trashed));
    }
    let err = String::from_utf8_lossy(&out.stderr);
    // "execution error: Finder got an error: … (-1743)" → the middle part.
    let msg = err
        .trim()
        .split(": ")
        .skip(1)
        .collect::<Vec<_>>()
        .join(": ");
    Err(msg
        .trim_end_matches(|c: char| c == ')' || c == '-' || c.is_ascii_digit() || c == '(')
        .trim()
        .to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn trash_one(path: &Path) -> Result<Option<PathBuf>, String> {
    trash::delete(path)
        .map(|()| None)
        .map_err(|e| e.to_string())
}

/// Put an item back from the Trash (or anywhere) at `to`, which must be free.
pub fn restore(from: &Path, to: &Path) -> io::Result<()> {
    if exists(to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", display_name(to)),
        ));
    }
    if !exists(from) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no longer in the Trash",
        ));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    move_path(from, to, 0, &Progress::default())
}

/// Move several items at once, safely even when names are swapped (a → b,
/// b → a): everything is first renamed to a temporary name next to its
/// source, then moved to its destination. Destinations must be free once
/// the sources have left. Returns the pairs that moved, and errors.
pub fn move_all(pairs: &[(PathBuf, PathBuf)]) -> (Vec<(PathBuf, PathBuf)>, Vec<String>) {
    let mut errors = Vec::new();
    let mut staged = Vec::new();
    for (i, (src, dst)) in pairs.iter().enumerate() {
        let tmp = src.with_file_name(format!(".fm-move-{}-{i}", std::process::id()));
        match fs::rename(src, &tmp) {
            Ok(()) => staged.push((tmp, src, dst)),
            Err(e) => errors.push(format!("{}: {e}", display_name(src))),
        }
    }
    let mut moved = Vec::new();
    for (tmp, src, dst) in staged {
        let case_only = src.parent() == dst.parent()
            && display_name(src).to_lowercase() == display_name(dst).to_lowercase();
        let result = if exists(dst) && !case_only {
            Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists", display_name(dst)),
            ))
        } else {
            dst.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| move_path(&tmp, dst, 0, &Progress::default()))
        };
        match result {
            Ok(()) => moved.push((src.clone(), dst.clone())),
            Err(e) => {
                errors.push(format!("{}: {e}", display_name(src)));
                if fs::rename(&tmp, src).is_err() {
                    errors.push(format!(
                        "{} was left as {}",
                        display_name(src),
                        tmp.display()
                    ));
                }
            }
        }
    }
    (moved, errors)
}

/// Delete permanently. Returns one error string per failure.
pub fn delete(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| {
            remove_path(p)
                .err()
                .map(|e| format!("{}: {e}", display_name(p)))
        })
        .collect()
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

/// Create a file, or a folder if `name` ends with `/`. Nested names like
/// `a/b/c.txt` create the missing parents. Returns the top-level item
/// inside `dir` (so the caller can put the cursor on it) and the outermost
/// item that did not exist before (what undo removes).
pub fn create(dir: &Path, name: &str) -> io::Result<(PathBuf, PathBuf)> {
    let name = name.trim();
    if name.is_empty() || name == "/" {
        return Err(invalid("empty name"));
    }
    if Path::new(name).is_absolute() || name.split('/').any(|c| c == "..") {
        return Err(invalid("name must stay inside the current folder"));
    }
    let path = dir.join(name.trim_end_matches('/'));
    if exists(&path) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "already exists",
        ));
    }
    let rel = Path::new(name.trim_end_matches('/'));
    let mut new_root = dir.to_path_buf();
    for c in rel.components() {
        new_root.push(c);
        if !exists(&new_root) {
            break;
        }
    }
    if name.ends_with('/') {
        fs::create_dir_all(&path)?;
    } else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::File::create_new(&path)?;
    }
    let first = Path::new(name).components().next().expect("non-empty name");
    Ok((dir.join(first), new_root))
}

/// Rename `path` within its folder. Refuses to clobber an existing item.
pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    let new_name = new_name.trim();
    if new_name.is_empty() || new_name.contains('/') || new_name == "." || new_name == ".." {
        return Err(invalid("invalid name"));
    }
    let parent = path.parent().ok_or_else(|| invalid("cannot rename /"))?;
    let dst = parent.join(new_name);
    if dst == path {
        return Ok(dst);
    }
    // On case-insensitive filesystems (macOS default) "a" -> "A" looks like
    // a clash with itself; allow that.
    let case_only = display_name(path).to_lowercase() == new_name.to_lowercase();
    if exists(&dst) && !case_only {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{new_name} already exists"),
        ));
    }
    fs::rename(path, &dst)?;
    Ok(dst)
}

// ---- bulk rename -------------------------------------------------------

/// How a path appears in the bulk-rename list: relative to `base` if it is
/// inside it, otherwise absolute.
pub fn display_rel(p: &Path, base: &Path) -> String {
    match p.strip_prefix(base) {
        Ok(rel) => rel.to_string_lossy().into_owned(),
        Err(_) => p.to_string_lossy().into_owned(),
    }
}

/// Turn the edited list (one line per path in `old`, same order) into
/// (from, to) pairs, checking everything before anything is touched.
pub fn plan_bulk_rename(
    old: &[PathBuf],
    text: &str,
    base: &Path,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    // Editors often leave a trailing empty line.
    while lines.len() > old.len() && lines.last() == Some(&"") {
        lines.pop();
    }
    if lines.len() != old.len() {
        return Err(format!(
            "expected {} lines, got {} — don't add or remove lines",
            old.len(),
            lines.len()
        ));
    }

    let mut plan = Vec::new();
    let mut seen = HashSet::new();
    for (i, (src, line)) in old.iter().zip(&lines).enumerate() {
        let n = i + 1;
        let line = line.trim();
        if line.is_empty() {
            return Err(format!("line {n} is empty"));
        }
        let p = Path::new(line);
        if p.components().any(|c| c == Component::ParentDir) {
            return Err(format!("line {n}: '..' is not allowed"));
        }
        let dst = if p.is_absolute() {
            p.to_path_buf()
        } else {
            base.join(p)
        };
        if !seen.insert(dst.clone()) {
            return Err(format!("line {n}: {line} is used twice"));
        }
        if dst != *src {
            plan.push((src.clone(), dst));
        }
    }

    let sources: HashSet<&PathBuf> = plan.iter().map(|(s, _)| s).collect();
    for (src, dst) in &plan {
        let case_only = src.parent() == dst.parent()
            && display_name(src).to_lowercase() == display_name(dst).to_lowercase();
        if exists(dst) && !sources.contains(dst) && !case_only {
            return Err(format!("{} already exists", display_rel(dst, base)));
        }
        if !dst.parent().is_some_and(Path::is_dir) {
            return Err(format!("no such folder for {}", display_rel(dst, base)));
        }
    }
    Ok(plan)
}

/// Apply a plan in two phases (everything to a temp name, then to the
/// final name) so swaps like a→b, b→a work.
pub fn execute_bulk_rename(plan: &[(PathBuf, PathBuf)]) -> Report {
    let mut report = Report::default();
    let mut staged = Vec::new();
    for (i, (src, dst)) in plan.iter().enumerate() {
        let tmp = src.with_file_name(format!(".fm-rename-{}-{i}", std::process::id()));
        match fs::rename(src, &tmp) {
            Ok(()) => staged.push((tmp, src, dst)),
            Err(e) => {
                report.errors.push(format!("{}: {e}", display_name(src)));
                // Undo phase one so nothing is left half-renamed.
                for (tmp, src, _) in staged.iter().rev() {
                    let _ = fs::rename(tmp, src);
                }
                return report;
            }
        }
    }
    for (tmp, src, dst) in staged {
        match fs::rename(&tmp, dst) {
            Ok(()) => {
                report.done.push(dst.clone());
                report.steps.push(Step::Move {
                    from: src.clone(),
                    to: dst.clone(),
                });
            }
            Err(e) => {
                report.errors.push(format!("{}: {e}", display_name(src)));
                if fs::rename(&tmp, src).is_err() {
                    report.errors.push(format!(
                        "{} was left as {}",
                        display_name(src),
                        tmp.display()
                    ));
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh, empty temp dir that is removed when dropped.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let p =
                std::env::temp_dir().join(format!("fm-test-{tag}-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn unique_names() {
        let t = TempDir::new("unique");
        fs::write(t.0.join("a.txt"), "x").unwrap();
        fs::write(t.0.join("a_1.txt"), "x").unwrap();
        fs::create_dir(t.0.join("dir")).unwrap();
        assert_eq!(unique_dest(&t.0, OsStr::new("b.txt")), t.0.join("b.txt"));
        assert_eq!(unique_dest(&t.0, OsStr::new("a.txt")), t.0.join("a_2.txt"));
        assert_eq!(unique_dest(&t.0, OsStr::new("dir")), t.0.join("dir_1"));
    }

    #[test]
    fn copy_and_move_trees() {
        let t = TempDir::new("copy");
        let src = t.0.join("src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub/f.txt"), "hello").unwrap();
        let dest = t.0.join("dest");
        fs::create_dir(&dest).unwrap();

        let r = paste(&[src.clone()], &dest, false, false, &Progress::default());
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(
            fs::read_to_string(dest.join("src/sub/f.txt")).unwrap(),
            "hello"
        );

        // Copying again auto-renames.
        let r = paste(&[src.clone()], &dest, false, false, &Progress::default());
        assert_eq!(r.done, [dest.join("src_1")]);

        // Cut moves it.
        let r = paste(&[src.clone()], &dest, true, false, &Progress::default());
        assert_eq!(r.done, [dest.join("src_2")]);
        assert!(!src.exists());
    }

    #[test]
    fn copy_reports_progress_and_can_be_cancelled() {
        let t = TempDir::new("progress");
        let src = t.0.join("src");
        fs::create_dir(&src).unwrap();
        let big = vec![7u8; (CHUNKED_COPY_MIN + 12345) as usize];
        fs::write(src.join("big.bin"), &big).unwrap();
        fs::write(src.join("small.txt"), "hello").unwrap();
        let dest = t.0.join("dest");
        fs::create_dir(&dest).unwrap();

        let p = Progress::default();
        let r = paste(&[src.clone()], &dest, false, false, &p);
        assert!(r.errors.is_empty() && !r.cancelled, "{:?}", r.errors);
        let total = big.len() as u64 + 5;
        assert_eq!(p.bytes(), (total, total));
        assert_eq!(fs::read(dest.join("src/big.bin")).unwrap(), big);

        // Cancelled before it starts: nothing is copied, nothing left behind.
        let p = Progress::default();
        p.cancel();
        let r = paste(&[src.clone()], &dest, false, false, &p);
        assert!(r.cancelled && r.done.is_empty());
        assert!(!dest.join("src_1").exists());

        // Cancelled in the middle of the big file: the partial copy is removed.
        let p = Progress::default();
        p.total.store(1, Ordering::Relaxed);
        let out = t.0.join("partial.bin");
        let meta = fs::metadata(src.join("big.bin")).unwrap();
        let cancel_after_first_chunk = std::thread::scope(|s| {
            s.spawn(|| {
                while p.bytes().0 == 0 {
                    std::hint::spin_loop();
                }
                p.cancel();
            });
            copy_file(&src.join("big.bin"), &out, &meta, &p)
        });
        assert!(cancel_after_first_chunk.is_err() || p.bytes().0 == meta.len());
        if cancel_after_first_chunk.is_err() {
            assert!(!out.exists());
        }
    }

    #[test]
    fn refuses_paste_into_itself() {
        let t = TempDir::new("self");
        let dir = t.0.join("d");
        fs::create_dir_all(dir.join("inner")).unwrap();
        let r = paste(
            &[dir.clone()],
            &dir.join("inner"),
            false,
            false,
            &Progress::default(),
        );
        assert!(r.done.is_empty());
        assert_eq!(r.errors.len(), 1);
    }

    #[test]
    fn create_and_rename() {
        let t = TempDir::new("create");
        assert_eq!(
            create(&t.0, "new.txt").unwrap(),
            (t.0.join("new.txt"), t.0.join("new.txt"))
        );
        assert!(t.0.join("new.txt").is_file());
        assert_eq!(create(&t.0, "folder/").unwrap().0, t.0.join("folder"));
        assert!(t.0.join("folder").is_dir());
        assert_eq!(
            create(&t.0, "a/b/c.txt").unwrap(),
            (t.0.join("a"), t.0.join("a"))
        );
        assert!(t.0.join("a/b/c.txt").is_file());
        // "a" already existed, so undo must only remove the new "d".
        assert_eq!(
            create(&t.0, "a/d/e.txt").unwrap(),
            (t.0.join("a"), t.0.join("a/d"))
        );
        assert!(create(&t.0, "new.txt").is_err());
        assert!(create(&t.0, "../escape").is_err());

        let renamed = rename(&t.0.join("new.txt"), "renamed.txt").unwrap();
        assert_eq!(renamed, t.0.join("renamed.txt"));
        assert!(rename(&renamed, "folder").is_err()); // clash
        assert!(rename(&renamed, "x/y").is_err());
    }

    #[test]
    fn bulk_rename_swaps_and_validates() {
        let t = TempDir::new("bulk");
        for (name, body) in [("a", "A"), ("b", "B"), ("c", "C"), ("keep", "K")] {
            fs::write(t.0.join(name), body).unwrap();
        }
        let old = vec![t.0.join("a"), t.0.join("b"), t.0.join("c")];

        // Wrong number of lines, empty line, clash with a file outside the set.
        assert!(plan_bulk_rename(&old, "a\nb\n", &t.0).is_err());
        assert!(plan_bulk_rename(&old, "a\n\nc\n", &t.0).is_err());
        assert!(plan_bulk_rename(&old, "a\nb\nkeep\n", &t.0).is_err());
        assert!(plan_bulk_rename(&old, "x\nx\nc\n", &t.0).is_err());

        // Swap a <-> b, leave c alone (it is skipped, not renamed).
        let plan = plan_bulk_rename(&old, "b\na\nc\n", &t.0).unwrap();
        assert_eq!(plan.len(), 2);
        let r = execute_bulk_rename(&plan);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(fs::read_to_string(t.0.join("a")).unwrap(), "B");
        assert_eq!(fs::read_to_string(t.0.join("b")).unwrap(), "A");
        assert_eq!(fs::read_to_string(t.0.join("c")).unwrap(), "C");
    }

    #[test]
    fn delete_removes_trees() {
        let t = TempDir::new("delete");
        fs::create_dir_all(t.0.join("d/e")).unwrap();
        fs::write(t.0.join("f"), "x").unwrap();
        assert!(delete(&[t.0.join("d"), t.0.join("f")]).is_empty());
        assert!(!t.0.join("d").exists() && !t.0.join("f").exists());
    }
}
