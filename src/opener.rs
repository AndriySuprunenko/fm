//! `[open]` in the config: which program opens which files.
//!
//! ```toml
//! [open]
//! md = "Typora"                # an app: opened with `open -a Typora`
//! "jpg,png,heic" = "Pixelmator Pro"
//! image = "Preview"            # a kind: folder names from [theme.icons]
//! code = "kitty nvim"          # a command; the file is added at the end
//! log = 'kitty less +G "$1"'   # "$1" / "$@" put the file(s) where you want
//! ```
//!
//! An extension wins over a kind. Anything not listed opens in the
//! system's default app.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::style::{KIND_NAMES, Kind};

#[derive(Debug, Clone, Default)]
pub struct Openers {
    /// Lowercase extension → program.
    by_ext: HashMap<String, String>,
    /// Kind name → program.
    by_kind: HashMap<String, String>,
}

impl Openers {
    /// From the `[open]` table, with warnings for entries that make no sense.
    pub fn from_config(table: &HashMap<String, String>) -> (Self, Vec<String>) {
        let mut o = Openers::default();
        let mut warnings = Vec::new();
        let mut keys: Vec<&String> = table.keys().collect();
        keys.sort();
        for key in keys {
            let program = table[key].trim();
            if program.is_empty() {
                warnings.push(format!("open.{key}: empty program"));
                continue;
            }
            for name in key.split(',').map(|s| s.trim().trim_start_matches('.')) {
                if name.is_empty() {
                    continue;
                }
                let name = name.to_ascii_lowercase();
                if KIND_NAMES.contains(&name.as_str()) && name != "folder" {
                    o.by_kind.insert(name, program.to_string());
                } else if name == "folder" {
                    warnings.push(format!("open.{key}: folders always open in fm"));
                } else {
                    o.by_ext.insert(name, program.to_string());
                }
            }
        }
        (o, warnings)
    }

    /// Add fm's own defaults under the config's entries: Office documents
    /// open in Microsoft Office when it's installed (macOS often hands
    /// .docx to Pages or TextEdit otherwise).
    pub fn with_defaults(mut self) -> Self {
        for (exts, app) in OFFICE {
            if !is_app(app) {
                continue;
            }
            for ext in exts {
                self.by_ext
                    .entry(ext.to_string())
                    .or_insert_with(|| app.to_string());
            }
        }
        self
    }

    /// The program for this file, if the config names one.
    pub fn program_for(&self, path: &Path) -> Option<&str> {
        let name = path.file_name()?.to_string_lossy();
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        if let Some(p) = ext.and_then(|e| self.by_ext.get(&e)) {
            return Some(p);
        }
        self.by_kind
            .get(Kind::of(&name, false).name())
            .map(String::as_str)
    }
}

/// Extensions fm opens in Microsoft Office when it's installed, unless
/// `[open]` says otherwise.
pub const OFFICE: [(&[&str], &str); 3] = [
    (&["doc", "docx", "docm", "dot", "dotx"], "Microsoft Word"),
    (
        &["xls", "xlsx", "xlsm", "xlsb", "xlt", "xltx"],
        "Microsoft Excel",
    ),
    (
        &["ppt", "pptx", "pptm", "pps", "ppsx", "pot", "potx"],
        "Microsoft PowerPoint",
    ),
];

/// Open `files` with `program`: an installed app's name, or a shell command.
pub fn open_with(program: &str, files: &[PathBuf]) -> std::io::Result<()> {
    let mut cmd = if is_app(program) {
        let mut c = Command::new("open");
        c.arg("-a").arg(program).args(files);
        c
    } else {
        // Without "$@" / "$1" the files go at the end, like `kitty nvim file`.
        let script = if program.contains("$@") || program.contains("$1") {
            program.to_string()
        } else {
            format!("{program} \"$@\"")
        };
        let mut c = crate::shellpath::command("sh");
        c.arg("-c").arg(script).arg("sh").args(files);
        if let Some(dir) = files.first().and_then(|f| f.parent()) {
            c.current_dir(dir);
        }
        c
    };
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Is `name` an app, as `open -a` understands it ("Preview", "Visual Studio
/// Code", or a path to an .app)?
fn is_app(name: &str) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    if name.ends_with(".app") {
        return true;
    }
    let bundle = format!("{name}.app");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    if let Some(h) = home {
        dirs.push(h.join("Applications"));
    }
    dirs.iter().any(|d| d.join(&bundle).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_beats_kind() {
        let table: HashMap<String, String> = [
            ("image", "Preview"),
            ("PNG, .jpg", "Pixelmator Pro"),
            ("code", "kitty nvim"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let (o, w) = Openers::from_config(&table);
        assert!(w.is_empty(), "{w:?}");
        let p = |f: &str| o.program_for(Path::new(f));
        assert_eq!(p("/a/b.png"), Some("Pixelmator Pro"));
        assert_eq!(p("/a/b.JPG"), Some("Pixelmator Pro"));
        assert_eq!(p("/a/b.gif"), Some("Preview"));
        assert_eq!(p("/a/main.rs"), Some("kitty nvim"));
        assert_eq!(p("/a/notes.zzz"), None);
    }

    #[test]
    fn apps_and_commands() {
        #[cfg(target_os = "macos")]
        assert!(is_app("Preview"));
        assert!(!is_app("kitty nvim"));
    }

    #[test]
    fn config_beats_the_office_defaults() {
        let table = HashMap::from([("docx".to_string(), "TextEdit".to_string())]);
        let o = Openers::from_config(&table).0.with_defaults();
        assert_eq!(o.program_for(Path::new("a.docx")), Some("TextEdit"));
        // Only installed apps become defaults.
        let excel = is_app("Microsoft Excel").then_some("Microsoft Excel");
        assert_eq!(o.program_for(Path::new("b.XLSX")), excel);
    }
}
