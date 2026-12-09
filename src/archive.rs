//! Archives: list their contents for the preview, and extract them.
//!
//! Uses `bsdtar` (libarchive), which macOS ships as `/usr/bin/tar` and which
//! reads zip, tar (gz, bz2, xz, zst), 7z, rar, jar, iso and more. On Linux,
//! install it with the `libarchive-tools` / `libarchive` package; GNU tar
//! works too, but only for tar files.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Entries shown in the preview; listing stops after this many.
const MAX_ENTRIES: usize = 5000;

/// Archive suffixes, longest first, so "a.tar.gz" loses ".tar.gz".
const SUFFIXES: &[&str] = &[
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz", ".tgz", ".tbz2", ".tbz", ".txz",
    ".tzst", ".tar", ".zip", ".7z", ".rar", ".jar", ".war", ".apk", ".xpi", ".cpio", ".iso",
    ".xar", ".pkg", ".cbz", ".cbr",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Path inside the archive, without a trailing "/".
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Listing {
    /// Sorted so every folder comes right before its contents.
    pub items: Vec<Item>,
    /// Files found (folders not counted).
    pub files: usize,
    /// Total size of the files, uncompressed.
    pub size: u64,
    /// Stopped after `MAX_ENTRIES`.
    pub truncated: bool,
}

/// Does fm know how to open this file as an archive?
pub fn is_archive(name: &str) -> bool {
    suffix(name).is_some()
}

fn suffix(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    SUFFIXES
        .iter()
        .copied()
        .find(|s| lower.ends_with(s) && lower.len() > s.len())
}

/// Opening this file (Enter, double-click) unpacks it in fm instead of
/// handing it to Archive Utility, which unpacks it and jumps to Finder.
/// Installers, disk images, Java archives and comic books still open in
/// their own apps.
pub fn extracts_on_open(name: &str) -> bool {
    !matches!(
        suffix(name),
        None | Some(".pkg" | ".iso" | ".xar" | ".jar" | ".war" | ".apk" | ".xpi" | ".cbz" | ".cbr")
    )
}

/// "photos.tar.gz" → "TAR.GZ", for the details card.
pub fn format_name(name: &str) -> Option<String> {
    suffix(name).map(|s| s.trim_start_matches('.').to_ascii_uppercase())
}

/// "photos.tar.gz" → "photos".
pub fn stem(name: &str) -> &str {
    match suffix(name) {
        Some(s) => &name[..name.len() - s.len()],
        None => name,
    }
}

/// `bsdtar` if installed, otherwise `tar` (which is bsdtar on macOS).
fn tar() -> Command {
    let bsdtar = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join("bsdtar").is_file()));
    Command::new(if bsdtar { "bsdtar" } else { "tar" })
}

/// List an archive's contents.
pub fn list(path: &Path) -> Result<Listing, String> {
    let mut child = tar()
        .arg("-tvf")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    let stdout = child.stdout.take().expect("piped");
    let mut listing = Listing::default();
    let mut raw = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if let Some(item) = parse_line(&line) {
            if !item.is_dir {
                listing.files += 1;
                listing.size += item.size;
            }
            raw.push(item);
        }
        if raw.len() >= MAX_ENTRIES {
            listing.truncated = true;
            let _ = child.kill();
            break;
        }
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !listing.truncated && !output.status.success() && raw.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        let last = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("cannot read the archive");
        return Err(last
            .trim_start_matches("tar: ")
            .trim_start_matches("bsdtar: ")
            .to_string());
    }
    listing.items = tree(raw);
    Ok(listing)
}

/// One line of `tar -tv`: bsdtar prints ls-style lines
/// (`-rw-r--r--  0 me staff 1234 Dec  3 12:00 dir/file`), GNU tar
/// (`-rw-r--r-- me/staff 1234 2024-12-03 12:00 dir/file`).
fn parse_line(line: &str) -> Option<Item> {
    let mode = line.split_whitespace().next()?;
    let gnu = line
        .split_whitespace()
        .nth(1)
        .is_some_and(|f| f.contains('/'));
    let (size_field, name_field) = if gnu { (2, 5) } else { (4, 8) };
    let size = line.split_whitespace().nth(size_field)?.parse().ok()?;
    let name = rest_after_fields(line, name_field)?;
    // Links show as "name -> target".
    let name = if mode.starts_with('l') || mode.starts_with('h') {
        name.split(" -> ")
            .next()
            .unwrap_or(name)
            .split(" link to ")
            .next()
            .unwrap_or(name)
    } else {
        name
    };
    let is_dir = mode.starts_with('d') || name.ends_with('/');
    let path = name
        .trim_end_matches('/')
        .trim_start_matches("./")
        .to_string();
    (!path.is_empty() && path != ".").then_some(Item { path, size, is_dir })
}

/// The text after the first `n` whitespace-separated fields.
fn rest_after_fields(line: &str, n: usize) -> Option<&str> {
    let mut rest = line;
    for _ in 0..n {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace)?;
        rest = &rest[end..];
    }
    let rest = rest.trim_start();
    (!rest.is_empty()).then_some(rest)
}

/// Add folders that zip files often leave out, and sort as a tree.
fn tree(mut items: Vec<Item>) -> Vec<Item> {
    let mut dirs: std::collections::HashSet<String> = items
        .iter()
        .filter(|i| i.is_dir)
        .map(|i| i.path.clone())
        .collect();
    let mut missing = Vec::new();
    for item in &items {
        let mut p = item.path.as_str();
        while let Some(i) = p.rfind('/') {
            p = &p[..i];
            if dirs.insert(p.to_string()) {
                missing.push(Item {
                    path: p.to_string(),
                    size: 0,
                    is_dir: true,
                });
            }
        }
    }
    items.extend(missing);
    // "a/" sorts before "a/b" and after "a-b", which keeps a folder's
    // contents right after it.
    items.sort_by_key(key);
    items.dedup_by(|a, b| a.path == b.path);
    items
}

fn key(i: &Item) -> String {
    if i.is_dir {
        format!("{}/", i.path)
    } else {
        i.path.clone()
    }
}

/// Extract `archive` into `dir`. If everything is inside one top-level
/// folder (or it is a single file), that item lands in `dir` directly;
/// otherwise a new folder named after the archive holds it all. Never
/// overwrites: names that are taken get a `_1` suffix. Returns what was
/// created.
pub fn extract(archive: &Path, dir: &Path) -> Result<PathBuf, String> {
    let name = archive
        .file_name()
        .map(OsStr::to_string_lossy)
        .unwrap_or_default()
        .into_owned();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".fm-extract-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&tmp).map_err(|e| e.to_string())?;
    let cleanup = |e: String| {
        let _ = std::fs::remove_dir_all(&tmp);
        Err(e)
    };
    let out = match tar()
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(&tmp)
        .stdin(Stdio::null())
        .output()
    {
        Ok(o) => o,
        Err(e) => return cleanup(format!("cannot run tar: {e}")),
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("tar failed");
        return cleanup(
            last.trim_start_matches("tar: ")
                .trim_start_matches("bsdtar: ")
                .to_string(),
        );
    }
    let top: Vec<_> = match std::fs::read_dir(&tmp) {
        Ok(rd) => rd.filter_map(Result::ok).map(|e| e.path()).collect(),
        Err(e) => return cleanup(e.to_string()),
    };
    let result = if let [only] = top.as_slice() {
        let dest = crate::ops::unique_dest(dir, only.file_name().unwrap_or_default());
        std::fs::rename(only, &dest).map(|()| {
            let _ = std::fs::remove_dir(&tmp);
            dest
        })
    } else {
        let base = stem(&name);
        let base = if base.is_empty() || base == name {
            format!("{name} contents")
        } else {
            base.to_string()
        };
        let dest = crate::ops::unique_dest(dir, OsStr::new(&base));
        std::fs::rename(&tmp, &dest).map(|()| dest)
    };
    result.or_else(|e| cleanup(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bsdtar_and_gnu_lines() {
        let bsd =
            parse_line("-rw-r--r--  0 me     staff    1234 Dec  3 12:00 dir/my file.txt").unwrap();
        assert_eq!(
            bsd,
            Item {
                path: "dir/my file.txt".into(),
                size: 1234,
                is_dir: false
            }
        );
        let dir = parse_line("drwxr-xr-x  0 me     staff       0 Dec  3 12:00 dir/").unwrap();
        assert!(dir.is_dir && dir.path == "dir");
        let gnu = parse_line("-rw-r--r-- me/staff 99 2024-12-03 12:00 ./a/b.rs").unwrap();
        assert_eq!(
            gnu,
            Item {
                path: "a/b.rs".into(),
                size: 99,
                is_dir: false
            }
        );
        let link = parse_line("lrwxr-xr-x  0 me staff 0 Dec  3 12:00 l -> target").unwrap();
        assert_eq!(link.path, "l");
    }

    #[test]
    fn tree_adds_missing_folders_in_order() {
        let f = |p: &str| Item {
            path: p.into(),
            size: 1,
            is_dir: false,
        };
        let items = tree(vec![f("a/b/c.txt"), f("a-b"), f("a/z")]);
        let paths: Vec<_> = items.iter().map(|i| (i.path.as_str(), i.is_dir)).collect();
        assert_eq!(
            paths,
            [
                ("a-b", false),
                ("a", true),
                ("a/b", true),
                ("a/b/c.txt", false),
                ("a/z", false)
            ]
        );
    }

    #[test]
    fn stems() {
        assert_eq!(stem("photos.tar.gz"), "photos");
        assert_eq!(stem("A.ZIP"), "A");
        assert_eq!(stem("notes.txt"), "notes.txt");
        assert!(is_archive("x.tgz") && !is_archive(".zip") && !is_archive("log.gz"));
    }

    #[test]
    fn lists_and_extracts_a_real_archive() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("fm-archive-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(d.join("src/proj/sub")).unwrap();
        std::fs::write(d.join("src/proj/sub/a.txt"), "hello").unwrap();
        std::fs::write(d.join("src/proj/b.txt"), "hi").unwrap();
        let tgz = d.join("proj.tar.gz");
        let ok = Command::new("tar")
            .arg("-czf")
            .arg(&tgz)
            .arg("-C")
            .arg(d.join("src"))
            .arg("proj")
            .status();
        if !ok.is_ok_and(|s| s.success()) {
            return; // no tar on this machine
        }
        let l = list(&tgz).unwrap();
        assert_eq!((l.files, l.size), (2, 7));
        assert_eq!(l.items[0].path, "proj");
        // One top-level folder: it lands directly in the target folder.
        let out = d.join("out");
        std::fs::create_dir(&out).unwrap();
        let made = extract(&tgz, &out).unwrap();
        assert_eq!(made, out.join("proj"));
        assert_eq!(
            std::fs::read_to_string(out.join("proj/sub/a.txt")).unwrap(),
            "hello"
        );
        // Again: the name is taken, so it gets a suffix.
        assert_eq!(extract(&tgz, &out).unwrap(), out.join("proj_1"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_real_archives_unpack_on_open() {
        for name in ["a.zip", "b.tar.gz", "c.7z", "d.RAR", "e.tgz"] {
            assert!(extracts_on_open(name), "{name}");
        }
        for name in [
            "setup.pkg",
            "disk.iso",
            "app.jar",
            "comic.cbz",
            "notes.txt",
            "x.dmg",
        ] {
            assert!(!extracts_on_open(name), "{name}");
        }
    }
}
