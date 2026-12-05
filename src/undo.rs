//! Undo and redo for trash, move, rename, copy, create and extract.
//!
//! Every undoable action is recorded as an [`Op`]: a list of [`Step`]s.
//! Undo walks the steps backwards (restore from the Trash, move back, move
//! new items to the Trash); redo walks them forwards again. Nothing is ever
//! deleted permanently by undo or redo: whatever gets removed goes to the
//! Trash. History lives in memory, for the current session.

use std::path::PathBuf;

use crate::ops::{self, Step};

/// How many actions are remembered.
const LIMIT: usize = 200;

#[derive(Debug, Clone)]
pub struct Op {
    /// "trash 3 items", "rename a → b" …
    pub label: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Op>,
    redo: Vec<Op>,
}

impl History {
    /// A new action: it can be undone, and anything undone before it can
    /// no longer be redone.
    pub fn record(&mut self, op: Op) {
        if op.steps.is_empty() {
            return;
        }
        self.redo.clear();
        self.push_undo(op);
    }

    pub fn push_undo(&mut self, op: Op) {
        if op.steps.is_empty() {
            return;
        }
        self.undo.push(op);
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
    }

    pub fn push_redo(&mut self, op: Op) {
        if !op.steps.is_empty() {
            self.redo.push(op);
        }
    }

    pub fn pop_undo(&mut self) -> Option<Op> {
        self.undo.pop()
    }

    pub fn pop_redo(&mut self) -> Option<Op> {
        self.redo.pop()
    }

    /// Labels, most recent first, for `:undolist`.
    pub fn labels(&self) -> (Vec<&str>, Vec<&str>) {
        fn rev(v: &[Op]) -> Vec<&str> {
            v.iter().rev().map(|o| o.label.as_str()).collect()
        }
        (rev(&self.undo), rev(&self.redo))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Undo,
    Redo,
}

/// Undo or redo `op`. Returns the op to put on the other stack (only the
/// steps that worked, with up-to-date Trash locations), and errors.
pub fn apply(op: Op, dir: Direction) -> (Op, Vec<String>) {
    let mut errors = Vec::new();
    let n = op.steps.len();
    let mut out: Vec<Option<Step>> = vec![None; n];
    let order: Vec<usize> = match dir {
        Direction::Undo => (0..n).rev().collect(),
        Direction::Redo => (0..n).collect(),
    };

    let mut i = 0;
    while i < order.len() {
        let idx = order[i];
        // Consecutive moves go together, so swapped names work.
        if let Step::Move { .. } = op.steps[idx] {
            let mut batch = Vec::new();
            while i < order.len() {
                let Step::Move { from, to } = &op.steps[order[i]] else {
                    break;
                };
                batch.push((order[i], from.clone(), to.clone()));
                i += 1;
            }
            let pairs: Vec<(PathBuf, PathBuf)> = batch
                .iter()
                .map(|(_, from, to)| match dir {
                    Direction::Undo => (to.clone(), from.clone()),
                    Direction::Redo => (from.clone(), to.clone()),
                })
                .collect();
            let (moved, errs) = ops::move_all(&pairs);
            errors.extend(errs);
            for (k, from, to) in batch {
                let src = if dir == Direction::Undo { &to } else { &from };
                if moved.iter().any(|(s, _)| s == src) {
                    out[k] = Some(Step::Move { from, to });
                }
            }
            continue;
        }
        out[idx] = match (&op.steps[idx], dir) {
            (
                Step::Trash {
                    path,
                    trashed: Some(t),
                },
                Direction::Undo,
            ) => match ops::restore(t, path) {
                Ok(()) => Some(Step::Trash {
                    path: path.clone(),
                    trashed: None,
                }),
                Err(e) => fail(&mut errors, path, e),
            },
            (
                Step::Trash {
                    path,
                    trashed: None,
                },
                Direction::Undo,
            ) => {
                errors.push(format!(
                    "{}: can't tell where it went in the Trash",
                    name(path)
                ));
                None
            }
            (Step::Trash { path, .. }, Direction::Redo)
            | (Step::Create { path, .. }, Direction::Undo) => {
                match ops::trash_one(path) {
                    // Without a known Trash location it can't come back again.
                    Ok(Some(t)) => Some(match &op.steps[idx] {
                        Step::Trash { .. } => Step::Trash {
                            path: path.clone(),
                            trashed: Some(t),
                        },
                        _ => Step::Create {
                            path: path.clone(),
                            trashed: Some(t),
                        },
                    }),
                    Ok(None) => None,
                    Err(e) => {
                        errors.push(format!("{}: {e}", name(path)));
                        None
                    }
                }
            }
            (
                Step::Create {
                    path,
                    trashed: Some(t),
                },
                Direction::Redo,
            ) => match ops::restore(t, path) {
                Ok(()) => Some(Step::Create {
                    path: path.clone(),
                    trashed: None,
                }),
                Err(e) => fail(&mut errors, path, e),
            },
            (
                Step::Create {
                    path,
                    trashed: None,
                },
                Direction::Redo,
            ) => {
                errors.push(format!(
                    "{}: can't tell where it went in the Trash",
                    name(path)
                ));
                None
            }
            (Step::Move { .. }, _) => unreachable!("handled above"),
        };
        i += 1;
    }
    (
        Op {
            label: op.label,
            steps: out.into_iter().flatten().collect(),
        },
        errors,
    )
}

/// A path to put the cursor on after undo / redo.
pub fn focus(op: &Op, dir: Direction) -> Option<PathBuf> {
    op.steps.iter().find_map(|s| match (s, dir) {
        (Step::Trash { path, .. }, Direction::Undo) => Some(path.clone()),
        (Step::Move { from, .. }, Direction::Undo) => Some(from.clone()),
        (Step::Move { to, .. }, Direction::Redo) => Some(to.clone()),
        (Step::Create { path, .. }, Direction::Redo) => Some(path.clone()),
        _ => None,
    })
}

fn fail(errors: &mut Vec<String>, path: &std::path::Path, e: std::io::Error) -> Option<Step> {
    errors.push(format!("{}: {e}", name(path)));
    None
}

fn name(p: &std::path::Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("fm-undo-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn moves_undo_and_redo_even_when_swapped() {
        let d = temp("swap");
        let (a, b) = (d.join("a"), d.join("b"));
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        // What a bulk rename a ↔ b records.
        let plan = vec![(a.clone(), b.clone()), (b.clone(), a.clone())];
        let r = ops::execute_bulk_rename(&plan);
        assert!(r.errors.is_empty());
        assert_eq!(fs::read_to_string(&a).unwrap(), "B");
        let op = Op {
            label: "rename".into(),
            steps: r.steps,
        };

        let (op, errs) = apply(op, Direction::Undo);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(op.steps.len(), 2);

        let (_, errs) = apply(op, Direction::Redo);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "B");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn undo_refuses_to_overwrite() {
        let d = temp("clash");
        let (a, b) = (d.join("a"), d.join("b"));
        fs::write(&a, "A").unwrap();
        fs::rename(&a, &b).unwrap();
        fs::write(&a, "new").unwrap(); // something else took the old name
        let op = Op {
            label: "rename".into(),
            steps: vec![Step::Move {
                from: a.clone(),
                to: b.clone(),
            }],
        };
        let (op, errs) = apply(op, Direction::Undo);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(op.steps.is_empty());
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        assert_eq!(fs::read_to_string(&b).unwrap(), "A");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn restore_from_a_known_place() {
        // Stands in for the Trash: undo moves the item back from `trashed`.
        let d = temp("restore");
        let (orig, gone) = (d.join("sub/file.txt"), d.join("trashed.txt"));
        fs::write(&gone, "x").unwrap();
        let op = Op {
            label: "trash".into(),
            steps: vec![Step::Trash {
                path: orig.clone(),
                trashed: Some(gone),
            }],
        };
        let (op, errs) = apply(op, Direction::Undo);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(fs::read_to_string(&orig).unwrap(), "x");
        assert_eq!(
            op.steps,
            vec![Step::Trash {
                path: orig,
                trashed: None
            }]
        );
        fs::remove_dir_all(&d).unwrap();
    }

    /// Uses the real Trash: `cargo test -- --ignored real_trash`.
    #[test]
    #[ignore]
    fn real_trash_round_trip() {
        let d = temp("real-trash");
        let f = d.join("fm-undo-test.txt");
        fs::write(&f, "x").unwrap();
        let (steps, errs) = ops::trash(std::slice::from_ref(&f));
        assert!(errs.is_empty(), "{errs:?}");
        assert!(!f.exists());
        let op = Op {
            label: "trash".into(),
            steps,
        };
        let (op, errs) = apply(op, Direction::Undo);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(fs::read_to_string(&f).unwrap(), "x");
        let (op, errs) = apply(op, Direction::Redo);
        assert!(errs.is_empty() && !f.exists(), "{errs:?}");
        let (_, errs) = apply(op, Direction::Undo);
        assert!(errs.is_empty() && f.exists(), "{errs:?}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn history_drops_redo_on_new_action() {
        let mut h = History::default();
        let op = |l: &str| Op {
            label: l.into(),
            steps: vec![Step::Create {
                path: l.into(),
                trashed: None,
            }],
        };
        h.record(op("a"));
        h.record(op("b"));
        let b = h.pop_undo().unwrap();
        h.push_redo(b);
        assert_eq!(h.labels(), (vec!["a"], vec!["b"]));
        h.record(op("c"));
        assert_eq!(h.labels(), (vec!["c", "a"], vec![]));
    }
}
