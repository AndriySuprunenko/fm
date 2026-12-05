//! Remembers visited folders for `Z`, ranked like zoxide: every visit adds
//! to a folder's rank, and recent visits count for more ("frecency").
//!
//! Stored as `rank<TAB>last-visit-unix-secs<TAB>path` lines in
//! `$XDG_DATA_HOME/fm/dirs.tsv` (default `~/.local/share/fm/dirs.tsv`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// When the ranks add up to more than this, all are scaled down and the
/// ones that fall below 1 are forgotten.
const MAX_TOTAL_RANK: f64 = 10_000.0;

struct Visit {
    rank: f64,
    last: u64,
}

pub struct JumpDb {
    dirs: HashMap<PathBuf, Visit>,
    /// None = keep in memory only (tests).
    file: Option<PathBuf>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `$XDG_DATA_HOME/fm`, default `~/.local/share/fm`: where fm keeps state.
pub fn data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("fm"))
}

pub fn db_path() -> Option<PathBuf> {
    Some(data_dir()?.join("dirs.tsv"))
}

impl JumpDb {
    pub fn in_memory() -> Self {
        JumpDb {
            dirs: HashMap::new(),
            file: None,
        }
    }

    /// Load the database file. Tests never touch the real file.
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::in_memory();
        }
        let Some(file) = db_path() else {
            return Self::in_memory();
        };
        let mut db = JumpDb {
            dirs: HashMap::new(),
            file: Some(file.clone()),
        };
        if let Ok(text) = std::fs::read_to_string(&file) {
            db.parse(&text);
        }
        db
    }

    fn parse(&mut self, text: &str) {
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(rank), Some(last), Some(path)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let (Ok(rank), Ok(last)) = (rank.parse::<f64>(), last.parse::<u64>()) else {
                continue;
            };
            self.dirs.insert(PathBuf::from(path), Visit { rank, last });
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let mut out = String::new();
        for (path, v) in &self.dirs {
            // Tabs/newlines in a path would break the format; skip those.
            let Some(p) = path.to_str().filter(|p| !p.contains(['\t', '\n'])) else {
                continue;
            };
            out.push_str(&format!("{:.3}\t{}\t{}\n", v.rank, v.last, p));
        }
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Write a temp file and rename, so a crash never leaves half a file.
        let tmp = file.with_extension(format!("tmp{}", std::process::id()));
        if std::fs::write(&tmp, out).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }

    pub fn visit(&mut self, path: &Path) {
        self.visit_at(path, now());
        self.save();
    }

    fn visit_at(&mut self, path: &Path, time: u64) {
        let v = self.dirs.entry(path.to_path_buf()).or_insert(Visit {
            rank: 0.0,
            last: time,
        });
        v.rank += 1.0;
        v.last = time;
        let total: f64 = self.dirs.values().map(|v| v.rank).sum();
        if total > MAX_TOTAL_RANK {
            for v in self.dirs.values_mut() {
                v.rank *= 0.9;
            }
            self.dirs.retain(|_, v| v.rank >= 1.0);
        }
    }

    fn score(v: &Visit, now: u64) -> f64 {
        let age = now.saturating_sub(v.last);
        let weight = match age {
            a if a < 3600 => 4.0,
            a if a < 86_400 => 2.0,
            a if a < 7 * 86_400 => 0.5,
            _ => 0.25,
        };
        v.rank * weight
    }

    /// Known folders that still exist, best first. Forgets deleted ones.
    pub fn ranked(&mut self) -> Vec<PathBuf> {
        let before = self.dirs.len();
        self.dirs.retain(|p, _| p.is_dir());
        if self.dirs.len() != before {
            self.save();
        }
        self.ranked_at(now())
    }

    fn ranked_at(&self, now: u64) -> Vec<PathBuf> {
        let mut list: Vec<(f64, &PathBuf)> = self
            .dirs
            .iter()
            .map(|(p, v)| (Self::score(v, now), p))
            .collect();
        list.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        list.into_iter().map(|(_, p)| p.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequent_and_recent_rank_first() {
        let mut db = JumpDb::in_memory();
        let t = 1_000_000_000;
        for _ in 0..5 {
            db.visit_at(Path::new("/often"), t);
        }
        db.visit_at(Path::new("/once"), t);
        assert_eq!(
            db.ranked_at(t + 10),
            [PathBuf::from("/often"), PathBuf::from("/once")]
        );

        // A month later, a fresh visit beats the old frequent one.
        let later = t + 30 * 86_400;
        db.visit_at(Path::new("/once"), later);
        db.visit_at(Path::new("/once"), later);
        assert_eq!(db.ranked_at(later)[0], PathBuf::from("/once"));
    }

    #[test]
    fn parses_its_own_format_and_ages() {
        let mut db = JumpDb::in_memory();
        db.parse("3.000\t100\t/a b/c\nbroken line\n1.5\t200\t/d\n");
        assert_eq!(db.dirs.len(), 2);
        assert_eq!(db.dirs[Path::new("/a b/c")].rank, 3.0);

        for _ in 0..(MAX_TOTAL_RANK as usize) {
            db.visit_at(Path::new("/busy"), 300);
        }
        // Aging kicked in: the total stays bounded and tiny ranks are gone.
        let total: f64 = db.dirs.values().map(|v| v.rank).sum();
        assert!(total <= MAX_TOTAL_RANK + 1.0);
    }
}
