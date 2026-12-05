//! The Places sidebar: your usual folders, your bookmarks and the disks
//! that are plugged in, like Finder's sidebar.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Favorites,
    Bookmarks,
    Locations,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Favorites => "Favorites",
            Section::Bookmarks => "Bookmarks",
            Section::Locations => "Locations",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub section: Section,
    pub name: String,
    pub path: PathBuf,
    /// A disk (rather than a folder): drawn with a disk icon.
    pub disk: bool,
    /// Can be ejected or unmounted (external drives, disk images, shares).
    pub ejectable: bool,
    /// For disks: bytes free.
    pub free: Option<u64>,
    /// For bookmarks: the `'` letter.
    pub key: Option<char>,
}

impl Place {
    fn folder(section: Section, name: &str, path: PathBuf) -> Place {
        Place {
            section,
            name: name.into(),
            path,
            disk: false,
            ejectable: false,
            free: None,
            key: None,
        }
    }
}

/// Favorites that exist on this Mac.
pub fn favorites(home: &Path) -> Vec<Place> {
    let mut list = vec![Place::folder(
        Section::Favorites,
        &home
            .file_name()
            .map_or("Home".into(), |n| n.to_string_lossy().into_owned()),
        home.to_path_buf(),
    )];
    let candidates = [
        ("Desktop", home.join("Desktop")),
        ("Documents", home.join("Documents")),
        ("Downloads", home.join("Downloads")),
        (
            "iCloud Drive",
            home.join("Library/Mobile Documents/com~apple~CloudDocs"),
        ),
        ("Applications", PathBuf::from("/Applications")),
    ];
    for (name, path) in candidates {
        if path.is_dir() {
            list.push(Place::folder(Section::Favorites, name, path));
        }
    }
    list
}

/// The `m` bookmarks, by letter.
pub fn bookmarks(marks: &crate::bookmarks::Bookmarks) -> Vec<Place> {
    marks
        .iter()
        .map(|(key, mark)| Place {
            key: Some(key),
            ..Place::folder(
                Section::Bookmarks,
                &mark
                    .dir
                    .file_name()
                    .map_or("/".into(), |n| n.to_string_lossy().into_owned()),
                mark.dir.clone(),
            )
        })
        .collect()
}

/// The startup disk, then every disk Finder would show: whatever is
/// mounted under /Volumes and not flagged "don't browse" (that flag hides
/// system volumes such as Recovery).
#[cfg(target_os = "macos")]
pub fn volumes() -> Vec<Place> {
    use std::ffi::CStr;

    const MNT_DONTBROWSE: u32 = 0x0010_0000;
    let mut list = Vec::new();
    let mut buf: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: getmntinfo points `buf` at a static array of `n` entries that
    // stays valid until the next call; we only read it here.
    let n = unsafe { libc::getmntinfo(&mut buf, libc::MNT_NOWAIT) };
    let mounts = if n > 0 && !buf.is_null() {
        unsafe { std::slice::from_raw_parts(buf, n as usize) }
    } else {
        &[]
    };
    for m in mounts {
        let on = unsafe { CStr::from_ptr(m.f_mntonname.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let free = Some(m.f_bavail as u64 * m.f_bsize as u64);
        if on == "/" {
            list.insert(
                0,
                Place {
                    disk: true,
                    free,
                    ..Place::folder(Section::Locations, &startup_disk_name(), "/".into())
                },
            );
            continue;
        }
        if !on.starts_with("/Volumes/") || m.f_flags & MNT_DONTBROWSE != 0 {
            continue;
        }
        let path = PathBuf::from(&on);
        let name = path
            .file_name()
            .map_or(on.clone(), |n| n.to_string_lossy().into_owned());
        list.push(Place {
            disk: true,
            ejectable: true,
            free,
            ..Place::folder(Section::Locations, &name, path)
        });
    }
    list
}

#[cfg(not(target_os = "macos"))]
pub fn volumes() -> Vec<Place> {
    vec![Place {
        disk: true,
        ..Place::folder(Section::Locations, "/", "/".into())
    }]
}

/// What Finder calls the startup disk: the /Volumes entry that links to /.
fn startup_disk_name() -> String {
    std::fs::read_dir("/Volumes")
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| std::fs::read_link(e.path()).is_ok_and(|t| t == Path::new("/")))
        .map_or("Macintosh HD".into(), |e| {
            e.file_name().to_string_lossy().into_owned()
        })
}

/// Eject a disk (or unmount a share or disk image). Blocks; run it on a
/// background thread.
pub fn eject(path: &Path) -> Result<(), String> {
    let run = |verb: &str| {
        std::process::Command::new("diskutil")
            .arg(verb)
            .arg(path)
            .output()
            .map_err(|e| e.to_string())
    };
    let out = run("eject")?;
    if out.status.success() {
        return Ok(());
    }
    // Shares and some disk images can be unmounted but not ejected.
    let again = run("unmount")?;
    if again.status.success() {
        return Ok(());
    }
    let msg = String::from_utf8_lossy(&again.stderr).trim().to_string();
    let msg = if msg.is_empty() {
        String::from_utf8_lossy(&out.stderr).trim().to_string()
    } else {
        msg
    };
    Err(if msg.is_empty() {
        "the disk is in use".into()
    } else {
        msg
    })
}

/// The place to highlight for `dir`: the one it is in, closest first
/// (a folder inside Documents highlights Documents).
pub fn current(places: &[Place], dir: &Path) -> Option<usize> {
    places
        .iter()
        .enumerate()
        .filter(|(_, p)| dir.starts_with(&p.path))
        .max_by_key(|(_, p)| p.path.components().count())
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_the_closest_place() {
        let places = vec![
            Place::folder(Section::Favorites, "home", "/Users/me".into()),
            Place::folder(
                Section::Favorites,
                "Documents",
                "/Users/me/Documents".into(),
            ),
            Place::folder(Section::Locations, "disk", "/".into()),
        ];
        let at = |p: &str| current(&places, Path::new(p));
        assert_eq!(at("/Users/me/Documents/work"), Some(1));
        assert_eq!(at("/Users/me/Music"), Some(0));
        assert_eq!(at("/tmp"), Some(2));
    }

    #[test]
    fn startup_disk_is_listed_first() {
        let v = volumes();
        assert_eq!(v[0].path, Path::new("/"));
        assert!(!v[0].ejectable);
    }
}
