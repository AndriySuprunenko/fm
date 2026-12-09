//! Building previews for the right-hand pane, off the UI thread.
//!
//! A single worker thread serves preview requests. Only the latest request
//! matters: if you scroll quickly past 20 files, the worker skips the ones
//! you have already left. Results come back over a channel tagged with the
//! request id, so stale results are ignored.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use syntect::easy::HighlightLines;
use syntect::highlighting::ThemeSet;
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

use crate::fs::Entry;

const MAX_BYTES: usize = 64 * 1024;
const MAX_LINES: usize = 300;
const MAX_LINE_CHARS: usize = 1000;
const HEX_BYTES: usize = 1024;
/// Longest side of decoded preview images (keeps textures small).
const MAX_IMAGE_SIDE: u32 = 1600;
/// Longest side for the big preview (`Space`), decoded on demand.
const LARGE_IMAGE_SIDE: u32 = 4096;

/// A piece of text with an optional RGB color (None = default text color).
#[derive(Debug, Clone)]
pub struct Span {
    pub text: String,
    pub color: Option<[u8; 3]>,
}

pub enum Preview {
    Empty,
    Loading,
    Dir(Vec<Entry>),
    /// One Vec<Span> per line. `language` is the detected syntax, if any.
    Text {
        lines: Vec<Vec<Span>>,
        language: Option<String>,
        truncated: bool,
    },
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        original: (u32, u32),
        source: &'static str,
    },
    Hex(String),
    /// Contents of a zip, tar, 7z … file.
    Archive(crate::archive::Listing),
    Error(String),
}

// ---- worker ---------------------------------------------------------------

struct Request {
    id: u64,
    path: PathBuf,
}

/// Waiting requests: the normal preview comes first, then a high-resolution
/// copy for the big preview.
#[derive(Default)]
struct Pending {
    normal: Option<Request>,
    large: Option<Request>,
}

/// A finished preview: (request id, path, preview, high resolution?).
pub type Done = (u64, PathBuf, Preview, bool);

type Waker = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

pub const DEFAULT_SYNTAX_THEME: &str = "base16-ocean.dark";

pub struct Previewer {
    /// The latest request, taken by the worker when it is free.
    slot: Arc<(Mutex<Pending>, Condvar)>,
    /// Syntax highlighting theme name (shared with the worker).
    theme: Arc<Mutex<String>>,
    rx: Receiver<Done>,
    waker: Waker,
}

impl Previewer {
    pub fn new() -> Self {
        let slot: Arc<(Mutex<Pending>, Condvar)> = Arc::default();
        let waker: Waker = Arc::default();
        let theme = Arc::new(Mutex::new(DEFAULT_SYNTAX_THEME.to_string()));
        let (tx, rx) = mpsc::channel();
        let (slot2, waker2, theme2) = (slot.clone(), waker.clone(), theme.clone());
        std::thread::Builder::new()
            .name("preview".into())
            .spawn(move || worker(slot2, tx, waker2, theme2))
            .expect("spawn preview thread");
        Self {
            slot,
            theme,
            rx,
            waker,
        }
    }

    pub fn set_syntax_theme(&self, name: &str) {
        *self.theme.lock().unwrap() = name.to_string();
    }

    /// Called whenever a result is ready, so the UI can redraw.
    pub fn set_waker(&self, f: impl Fn() + Send + 'static) {
        *self.waker.lock().unwrap() = Some(Box::new(f));
    }

    /// Ask for a preview of `path`; replaces any request not yet started.
    pub fn request(&self, id: u64, path: PathBuf) {
        let (lock, cvar) = &*self.slot;
        lock.lock().unwrap().normal = Some(Request { id, path });
        cvar.notify_one();
    }

    /// Ask for a high-resolution image of `path`, for the big preview.
    pub fn request_large(&self, id: u64, path: PathBuf) {
        let (lock, cvar) = &*self.slot;
        lock.lock().unwrap().large = Some(Request { id, path });
        cvar.notify_one();
    }

    /// Finished previews since the last call.
    pub fn results(&self) -> impl Iterator<Item = Done> + '_ {
        self.rx.try_iter()
    }
}

fn worker(
    slot: Arc<(Mutex<Pending>, Condvar)>,
    tx: Sender<Done>,
    waker: Waker,
    theme: Arc<Mutex<String>>,
) {
    let (lock, cvar) = &*slot;
    loop {
        let (req, large) = {
            let mut guard = lock.lock().unwrap();
            loop {
                if let Some(req) = guard.normal.take() {
                    break (req, false);
                }
                if let Some(req) = guard.large.take() {
                    break (req, true);
                }
                guard = cvar.wait(guard).unwrap();
            }
        };
        let theme_name = theme.lock().unwrap().clone();
        let side = if large {
            LARGE_IMAGE_SIDE
        } else {
            MAX_IMAGE_SIDE
        };
        let preview = build(&req.path, &theme_name, side);
        if tx.send((req.id, req.path, preview, large)).is_err() {
            return; // app is gone
        }
        if let Some(wake) = &*waker.lock().unwrap() {
            wake();
        }
    }
}

// ---- building previews ---------------------------------------------------

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_image(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff"
    )
}

/// Formats macOS Quick Look can thumbnail. Only these are sent to it:
/// for unknown types `qlmanage` never exits, so asking costs a timeout.
fn quicklook_supports(ext: &str) -> bool {
    matches!(
        ext,
        "pdf"
            | "svg"
            | "heic"
            | "heif"
            | "avif"
            | "psd"
            | "ai"
            | "eps"
            | "raw"
            | "cr2"
            | "nef"
            | "dng"
            | "mov"
            | "mp4"
            | "m4v"
            | "avi"
            | "3gp"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "pages"
            | "numbers"
            | "key"
            | "rtf"
            | "epub"
            | "ttf"
            | "otf"
            | "ttc"
            | "woff"
            | "woff2"
            | "usdz"
            | "stl"
            | "obj"
    )
}

/// Build the preview for a file (directories are handled by the caller).
/// Images are scaled down to `max_side` pixels.
pub fn build(path: &Path, theme: &str, max_side: u32) -> Preview {
    let ext = extension(path);
    if is_image(&ext) {
        return match image::ImageReader::open(path)
            .and_then(|r| r.with_guessed_format())
            .map_err(|e| e.to_string())
            .and_then(|r| r.decode().map_err(|e| e.to_string()))
        {
            Ok(img) => image_preview(img, "image", max_side),
            Err(e) => Preview::Error(format!("cannot decode image: {e}")),
        };
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    if crate::archive::is_archive(&name) {
        return match crate::archive::list(path) {
            Ok(listing) => Preview::Archive(listing),
            Err(e) => Preview::Error(format!("cannot read archive: {e}")),
        };
    }
    if quicklook_supports(&ext) {
        if let Some(p) = quicklook(path, max_side) {
            return p;
        }
    }

    let mut buf = Vec::new();
    if let Err(e) = File::open(path).and_then(|f| f.take(MAX_BYTES as u64).read_to_end(&mut buf)) {
        return Preview::Error(e.to_string());
    }
    if buf.is_empty() {
        return Preview::Text {
            lines: Vec::new(),
            language: None,
            truncated: false,
        };
    }
    // A NUL byte in the first chunk is a good-enough binary heuristic.
    if buf.contains(&0) {
        return Preview::Hex(hex_dump(&buf[..buf.len().min(HEX_BYTES)]));
    }
    text_preview(
        path,
        &String::from_utf8_lossy(&buf),
        buf.len() == MAX_BYTES,
        theme,
    )
}

/// Can the grid view show a thumbnail for this file?
pub fn has_thumbnail(path: &Path) -> bool {
    let ext = extension(path);
    is_image(&ext) || quicklook_supports(&ext)
}

/// A small picture of the file for the grid view: (width, height, RGBA).
pub fn thumbnail(path: &Path, side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let ext = extension(path);
    let preview = if is_image(&ext) {
        let img = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?;
        image_preview(img, "image", side)
    } else if quicklook_supports(&ext) {
        quicklook(path, side)?
    } else {
        return None;
    };
    match preview {
        Preview::Image {
            width,
            height,
            rgba,
            ..
        } => Some((width, height, rgba)),
        _ => None,
    }
}

fn image_preview(img: image::DynamicImage, source: &'static str, max_side: u32) -> Preview {
    let original = (img.width(), img.height());
    let img = if img.width() > max_side || img.height() > max_side {
        img.thumbnail(max_side, max_side)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Preview::Image {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        original,
        source,
    }
}

// ---- text and syntax highlighting -------------------------------------------

fn syntax_assets() -> &'static (SyntaxSet, ThemeSet) {
    static ASSETS: OnceLock<(SyntaxSet, ThemeSet)> = OnceLock::new();
    ASSETS.get_or_init(|| {
        (
            // syntect's own set lacks TOML, INI, .conf and more; bat's has
            // them (and everything syntect has).
            two_face::syntax::extra_newlines(),
            all_themes(),
        )
    })
}

/// syntect's themes, bat's (Catppuccin, Dracula, Nord …) and the ones fm
/// builds for its own theme presets (Tokyo Night, Kanagawa, Rosé Pine).
fn all_themes() -> ThemeSet {
    let mut set = ThemeSet::load_defaults();
    let extra: ThemeSet = two_face::theme::extra().into();
    for (name, theme) in extra.themes {
        set.themes.entry(name).or_insert(theme);
    }
    for t in crate::themes::THEMES {
        if let Some(code) = &t.code {
            let theme = crate::themes::syntect_theme(t.syntax, code, t.palette.bg);
            set.themes.insert(t.syntax.to_string(), theme);
        }
    }
    set
}

/// The syntax to highlight a file with: by extension, then by file name
/// (Makefile, .zshrc), then by its first line (`#!/bin/sh`).
fn syntax_for<'a>(
    syntaxes: &'a SyntaxSet,
    path: &Path,
    name: &str,
    lines: &[&str],
) -> Option<&'a syntect::parsing::SyntaxReference> {
    let ext = extension(path);
    let by = |n: &str| syntaxes.find_syntax_by_name(n);
    let looks_like = |needle: &str| lines.iter().take(200).any(|l| l.contains(needle));
    let special = match ext.as_str() {
        // ".conf" is every program's own format. bat's list says nginx;
        // only nginx-style files (blocks in braces) get it, the rest
        // (kitty.conf, sshd.conf …) read best as INI: comments, keys,
        // [sections].
        "conf" | "cnf" if looks_like("{") => by("nginx"),
        "conf" | "cnf" | "service" | "socket" | "timer" | "mount" | "editorconfig" => by("INI"),
        "plist" | "xib" | "storyboard" | "csproj" => by("XML"),
        "jsonc" | "json5" | "webmanifest" => by("JSON"),
        "lock"
            if lines
                .first()
                .is_some_and(|l| l.starts_with('#') || l.starts_with('[')) =>
        {
            by("TOML") // Cargo.lock, poetry.lock, uv.lock
        }
        "lock" => by("YAML"), // yarn.lock and friends
        _ => None,
    };
    let dotfile = name.strip_prefix('.').filter(|_| ext.is_empty());
    special
        .or_else(|| syntaxes.find_syntax_by_extension(&ext))
        .or_else(|| syntaxes.find_syntax_by_extension(name)) // Makefile, Dockerfile, ...
        .or_else(|| dotfile.and_then(|d| syntaxes.find_syntax_by_extension(d))) // .zshrc
        .or_else(|| syntaxes.find_syntax_by_first_line(lines.first().copied().unwrap_or("")))
        .filter(|s| s.name != "Plain Text")
}

/// Cut a line to `MAX_LINE_CHARS` (minified files can have huge lines).
fn clip(line: &str) -> &str {
    match line.char_indices().nth(MAX_LINE_CHARS) {
        Some((i, _)) => &line[..i],
        None => line,
    }
}

fn text_preview(path: &Path, text: &str, mut truncated: bool, theme: &str) -> Preview {
    let mut lines: Vec<&str> = text.lines().collect();
    if lines.len() > MAX_LINES {
        lines.truncate(MAX_LINES);
        truncated = true;
    }

    let (syntaxes, themes) = syntax_assets();
    let theme = themes
        .themes
        .get(theme)
        .unwrap_or(&themes.themes[DEFAULT_SYNTAX_THEME]);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let syntax = syntax_for(syntaxes, path, &name, &lines);

    let plain = |lines: &[&str]| -> Vec<Vec<Span>> {
        lines
            .iter()
            .map(|l| {
                vec![Span {
                    text: clip(l).replace('\t', "    "),
                    color: None,
                }]
            })
            .collect()
    };

    let Some(syntax) = syntax else {
        return Preview::Text {
            lines: plain(&lines),
            language: None,
            truncated,
        };
    };

    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut out = Vec::with_capacity(lines.len());
    // Feed clipped lines (with newlines, as syntect expects) to the highlighter.
    let joined: String = lines.iter().map(|l| format!("{}\n", clip(l))).collect();
    for line in LinesWithEndings::from(&joined) {
        let Ok(ranges) = highlighter.highlight_line(line, syntaxes) else {
            return Preview::Text {
                lines: plain(&lines),
                language: None,
                truncated,
            };
        };
        out.push(
            ranges
                .into_iter()
                .map(|(style, s)| Span {
                    text: s.trim_end_matches(['\n', '\r']).replace('\t', "    "),
                    color: Some([style.foreground.r, style.foreground.g, style.foreground.b]),
                })
                .filter(|s| !s.text.is_empty())
                .collect(),
        );
    }
    Preview::Text {
        lines: out,
        language: Some(syntax.name.clone()),
        truncated,
    }
}

// ---- binary files ---------------------------------------------------------

/// Classic `hexdump -C` layout: offset, 16 hex bytes, ASCII column.
pub fn hex_dump(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (row, chunk) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", row * 16));
        for i in 0..16 {
            match chunk.get(i) {
                Some(b) => out.push_str(&format!("{b:02x} ")),
                None => out.push_str("   "),
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        out.extend(chunk.iter().map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '.'
            }
        }));
        out.push_str("|\n");
    }
    out
}

/// On macOS, ask Quick Look for a thumbnail: covers PDF, video, HEIC,
/// office documents, fonts, SVG and more. Returns None elsewhere or if
/// Quick Look has nothing for this file.
fn quicklook(path: &Path, max_side: u32) -> Option<Preview> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("fm-ql-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;

    let result = (|| {
        let mut child = Command::new("qlmanage")
            .args(["-t", "-s", &max_side.to_string(), "-o"])
            .arg(&dir)
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        // Don't let a stuck Quick Look plugin block previews forever.
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        let png = std::fs::read_dir(&dir).ok()?.flatten().next()?.path();
        let img = image::open(png).ok()?;
        Some(image_preview(img, "Quick Look", max_side))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_files_are_highlighted() {
        let (s, _) = syntax_assets();
        let pick = |file: &str, text: &str| {
            let lines: Vec<&str> = text.lines().collect();
            let path = Path::new(file);
            let name = path.file_name().unwrap().to_string_lossy();
            syntax_for(s, path, &name, &lines).map_or("-".to_string(), |x| x.name.clone())
        };
        assert_eq!(pick("/a/config.toml", "a = 1"), "TOML");
        assert_eq!(pick("/a/kitty.conf", "font_size 13"), "INI");
        assert_eq!(pick("/a/site.conf", "server {\n}"), "nginx");
        assert_eq!(pick("/a/setup.cfg", "[x]"), "INI");
        assert_eq!(pick("/a/.env", "A=1"), "DotENV");
        assert_eq!(pick("/a/Cargo.lock", "# This file"), "TOML");
        assert_eq!(pick("/a/Info.plist", "<?xml"), "XML");
        assert_eq!(pick("/a/.zshrc", "export A=1"), "Bourne Again Shell (bash)");
        assert_eq!(pick("/a/Makefile", "all:"), "Makefile");
    }

    #[test]
    fn hex_dump_layout() {
        let dump = hex_dump(b"ELF\x00\x01hello world!!!!!xyz");
        let first = dump.lines().next().unwrap();
        assert!(
            first.starts_with("00000000  45 4c 46 00 01 68 65 6c  6c 6f"),
            "{first}"
        );
        assert!(first.ends_with("|ELF..hello world|"), "{first}");
        assert!(dump.lines().nth(1).unwrap().starts_with("00000010  21"));
    }

    #[test]
    fn highlights_rust_source() {
        let p = text_preview(
            Path::new("x.rs"),
            "fn main() {\n    let x = 1;\n}\n",
            false,
            "InspiredGitHub",
        );
        let Preview::Text {
            lines, language, ..
        } = p
        else {
            panic!("not text")
        };
        assert_eq!(language.as_deref(), Some("Rust"));
        assert_eq!(lines.len(), 3);
        // `fn` keyword gets a color different from the identifier after it.
        let colors: Vec<_> = lines[0].iter().map(|s| s.color).collect();
        assert!(colors.windows(2).any(|w| w[0] != w[1]));
        let text: String = lines[1].iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "    let x = 1;");
    }

    #[test]
    fn plain_text_without_known_syntax() {
        let p = text_preview(
            Path::new("notes.unknownext"),
            "hello\tworld\n",
            false,
            DEFAULT_SYNTAX_THEME,
        );
        let Preview::Text {
            lines, language, ..
        } = p
        else {
            panic!("not text")
        };
        assert_eq!(language, None);
        assert_eq!(lines[0][0].text, "hello    world");
    }

    #[test]
    fn every_listed_syntax_theme_exists() {
        let (_, themes) = syntax_assets();
        for name in crate::config::SYNTAX_THEMES {
            assert!(themes.themes.contains_key(*name), "{name}");
        }
        for t in crate::themes::THEMES {
            assert!(
                crate::config::SYNTAX_THEMES.contains(&t.syntax),
                "{}",
                t.syntax
            );
        }
    }

    #[test]
    fn generated_themes_color_comments() {
        let tmp = std::env::temp_dir().join(format!("fm-test-hl-{}.rs", std::process::id()));
        let text = "// note\n//! doc\nfn main() {}\n";
        let Preview::Text { lines, .. } = text_preview(&tmp, text, false, "Kanagawa") else {
            panic!("not text")
        };
        let first = |l: &Vec<Span>| l.iter().find(|s| !s.text.trim().is_empty()).unwrap().color;
        assert_eq!(
            first(&lines[0]),
            Some([0x72, 0x71, 0x69]),
            "{:?}",
            lines[0]
                .iter()
                .map(|s| (&s.text, s.color))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            first(&lines[1]),
            Some([0x72, 0x71, 0x69]),
            "{:?}",
            lines[1]
                .iter()
                .map(|s| (&s.text, s.color))
                .collect::<Vec<_>>()
        );
    }
}
