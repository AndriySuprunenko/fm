//! The look of the window: color palettes, egui visuals, file-type icons.

use std::path::Path;

use eframe::egui::{self, Color32, CornerRadius, Painter, Pos2, Rect, Shadow, Stroke, Vec2};

/// Base colors of a theme. Accent colors for folders, marks etc. live in
/// `gui::Colors`; these are the surfaces they are drawn on.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Middle pane, path bar and status bar.
    pub bg: Color32,
    /// Parent and preview panes, slightly set back from the middle one.
    pub side: Color32,
    /// Cards, pills, popups.
    pub surface: Color32,
    pub border: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    /// Row under the cursor in the focused pane, and its text.
    pub selection: Color32,
    pub selection_text: Color32,
    pub hover: Color32,
}

pub const THEMES: [&str; 3] = ["dark", "light", "classic"];

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

impl Palette {
    pub fn named(name: &str) -> Self {
        match name {
            "light" => Self::LIGHT,
            "classic" => Self::CLASSIC,
            _ => Self::DARK,
        }
    }

    /// Ink blue with a periwinkle accent (the default).
    pub const DARK: Self = Self {
        dark: true,
        bg: hex(0x171a26),
        side: hex(0x131520),
        surface: hex(0x1f2334),
        border: hex(0x2a2f44),
        text: hex(0xd9ddeb),
        weak: hex(0x8a90a8),
        accent: hex(0x8fa8ff),
        selection: hex(0x2c3762),
        selection_text: hex(0xffffff),
        hover: hex(0x1f2333),
    };

    pub const LIGHT: Self = Self {
        dark: false,
        bg: hex(0xf7f7fa),
        side: hex(0xeeeff4),
        surface: hex(0xffffff),
        border: hex(0xdcdee7),
        text: hex(0x23263a),
        weak: hex(0x6c7189),
        accent: hex(0x4b63d8),
        selection: hex(0xdbe2fb),
        selection_text: hex(0x17204d),
        hover: hex(0xe7e9f1),
    };

    /// The grey look fm had before themes (egui's own dark colors).
    pub const CLASSIC: Self = Self {
        dark: true,
        bg: hex(0x1b1b1b),
        side: hex(0x1b1b1b),
        surface: hex(0x262626),
        border: hex(0x3c3c3c),
        text: hex(0xc8c8c8),
        weak: hex(0x8c8c8c),
        accent: hex(0x6ea0ff),
        selection: hex(0x005c80),
        selection_text: hex(0xffffff),
        hover: hex(0x2a2a2a),
    };

    /// egui visuals built from this palette, so popups, scroll bars and the
    /// built-in widgets match the panes.
    pub fn visuals(&self) -> egui::Visuals {
        let mut v = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.override_text_color = Some(self.text);
        v.weak_text_color = Some(self.weak);
        v.panel_fill = self.bg;
        v.window_fill = self.surface;
        v.window_stroke = Stroke::new(1.0, self.border);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        let shadow_alpha = if self.dark { 110 } else { 40 };
        v.window_shadow = Shadow {
            offset: [0, 8],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(shadow_alpha),
        };
        v.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(shadow_alpha),
        };
        v.extreme_bg_color = self.side;
        v.faint_bg_color = self.surface;
        v.hyperlink_color = self.accent;
        v.selection.bg_fill = self.selection;
        v.selection.stroke = Stroke::new(1.0, self.selection_text);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.surface;
        w.noninteractive.weak_bg_fill = self.surface;
        w.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        for (state, fill) in [
            (&mut w.inactive, self.surface),
            (&mut w.hovered, self.hover),
            (&mut w.active, self.selection),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.corner_radius = CornerRadius::same(7);
        }
        w.inactive.fg_stroke = Stroke::new(1.0, self.text);
        w.hovered.fg_stroke = Stroke::new(1.0, self.text);
        w.hovered.bg_stroke = Stroke::new(1.0, self.border);
        w.active.fg_stroke = Stroke::new(1.0, self.selection_text);
        v
    }
}

// ---- file kinds and icons --------------------------------------------------

/// Broad file type, used for the icon color and the "Type" line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    Code,
    Text,
    Image,
    Video,
    Audio,
    Archive,
    Data,
    Other,
}

/// Names accepted in `[theme.icons]`.
pub const KIND_NAMES: [&str; 9] = [
    "folder", "code", "text", "image", "video", "audio", "archive", "data", "other",
];

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Folder,
        Kind::Code,
        Kind::Text,
        Kind::Image,
        Kind::Video,
        Kind::Audio,
        Kind::Archive,
        Kind::Data,
        Kind::Other,
    ];

    pub fn of(name: &str, is_dir: bool) -> Kind {
        if is_dir {
            return Kind::Folder;
        }
        let lower = name.to_ascii_lowercase();
        let ext = Path::new(&lower)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        match ext {
            "rs" | "py" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "go" | "c" | "h" | "cc" | "cpp"
            | "hpp" | "m" | "mm" | "swift" | "java" | "kt" | "rb" | "php" | "sh" | "bash"
            | "zsh" | "fish" | "lua" | "vim" | "zig" | "hs" | "ex" | "exs" | "erl" | "cs"
            | "scala" | "dart" | "r" | "sql" | "html" | "css" | "scss" | "vue" | "svelte"
            | "nix" | "pl" => Kind::Code,
            "md" | "markdown" | "txt" | "rst" | "org" | "tex" | "pdf" | "doc" | "docx" | "rtf"
            | "pages" | "epub" | "log" => Kind::Text,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "icns" | "tif" | "tiff"
            | "heic" | "heif" | "svg" | "avif" | "psd" | "raw" => Kind::Image,
            "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "wmv" | "flv" => Kind::Video,
            "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "aiff" => Kind::Audio,
            "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "dmg" | "iso"
            | "pkg" | "deb" | "rpm" | "jar" => Kind::Archive,
            "json" | "toml" | "yaml" | "yml" | "xml" | "csv" | "tsv" | "ini" | "conf" | "cfg"
            | "lock" | "env" | "plist" | "db" | "sqlite" | "xls" | "xlsx" | "numbers" => Kind::Data,
            _ if matches!(
                lower.as_str(),
                "makefile" | "dockerfile" | "justfile" | "rakefile"
            ) =>
            {
                Kind::Code
            }
            _ if lower.starts_with("readme")
                || lower.starts_with("license")
                || lower.starts_with("changelog") =>
            {
                Kind::Text
            }
            _ => Kind::Other,
        }
    }

    pub fn name(self) -> &'static str {
        KIND_NAMES[self as usize]
    }

    /// Default icon colors, chosen to read well on the theme's background.
    pub fn default_color(self, dark: bool) -> Color32 {
        let (d, l) = match self {
            Kind::Folder => (0x8fa8ff, 0x4b63d8),
            Kind::Code => (0xf0a35e, 0xc8691a),
            Kind::Text => (0xc5cbe0, 0x6c7189),
            Kind::Image => (0xd38be3, 0x9b46b0),
            Kind::Video => (0xec8585, 0xc23d3d),
            Kind::Audio => (0x6fd3c9, 0x14897d),
            Kind::Archive => (0xe6c66a, 0xa88310),
            Kind::Data => (0x8fd19e, 0x2f8a46),
            Kind::Other => (0x7d849c, 0x8a90a8),
        };
        hex(if dark { d } else { l })
    }

    /// For the details card: "Folder", "PNG image", "ZIP archive" …
    pub fn describe(self, name: &str) -> String {
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_uppercase);
        if let Some(name) = ext.as_deref().and_then(well_known) {
            return name.into();
        }
        let noun = match self {
            Kind::Folder => return "Folder".into(),
            Kind::Image => "image",
            Kind::Video => "video",
            Kind::Audio => "audio",
            Kind::Archive => "archive",
            Kind::Text | Kind::Code => "document",
            Kind::Data => "data",
            Kind::Other => "file",
        };
        match ext {
            Some(ext) => format!("{ext} {noun}"),
            None => "File".into(),
        }
    }
}

/// Proper names for common file types, by upper-case extension.
fn well_known(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "RS" => "Rust source",
        "PY" => "Python script",
        "JS" | "MJS" | "CJS" => "JavaScript",
        "TS" | "TSX" => "TypeScript",
        "JSX" => "JavaScript (JSX)",
        "GO" => "Go source",
        "C" => "C source",
        "H" | "HPP" => "C header",
        "CPP" | "CC" | "CXX" => "C++ source",
        "SWIFT" => "Swift source",
        "JAVA" => "Java source",
        "KT" => "Kotlin source",
        "RB" => "Ruby script",
        "PHP" => "PHP script",
        "LUA" => "Lua script",
        "SH" | "BASH" | "ZSH" | "FISH" => "Shell script",
        "HTML" | "HTM" => "HTML page",
        "CSS" | "SCSS" => "Stylesheet",
        "MD" | "MARKDOWN" => "Markdown",
        "TXT" => "Plain text",
        "PDF" => "PDF document",
        "LOCK" => "Lock file",
        _ => return None,
    })
}

/// Paint a small folder or page icon filling `rect` (about 16 × 16 points).
pub fn paint_icon(painter: &Painter, rect: Rect, kind: Kind, color: Color32) {
    let s = rect.height().min(rect.width());
    let c = rect.center();
    if kind == Kind::Folder {
        let w = s * 1.0;
        let h = s * 0.78;
        let body = Rect::from_center_size(c + Vec2::new(0.0, s * 0.06), Vec2::new(w, h));
        let tab = Rect::from_min_size(
            body.min - Vec2::new(0.0, s * 0.12),
            Vec2::new(w * 0.45, s * 0.3),
        );
        painter.rect_filled(tab, CornerRadius::same(2), color.gamma_multiply(0.7));
        painter.rect_filled(body, CornerRadius::same(3), color);
        // A lighter front flap gives it some depth.
        let flap = Rect::from_min_max(Pos2::new(body.min.x, body.min.y + h * 0.28), body.max);
        painter.rect_filled(
            flap,
            CornerRadius::same(3),
            color.lerp_to_gamma(Color32::WHITE, 0.18),
        );
        return;
    }
    let w = s * 0.78;
    let page = Rect::from_center_size(c, Vec2::new(w, s));
    let fold = s * 0.3;
    // Page with the top-right corner cut off, then the folded corner.
    let pts = vec![
        page.left_top(),
        Pos2::new(page.right() - fold, page.top()),
        Pos2::new(page.right(), page.top() + fold),
        page.right_bottom(),
        page.left_bottom(),
    ];
    painter.add(egui::Shape::convex_polygon(
        pts,
        color.gamma_multiply(0.28),
        Stroke::new(1.2, color),
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(page.right() - fold, page.top()),
            Pos2::new(page.right(), page.top() + fold),
            Pos2::new(page.right() - fold, page.top() + fold),
        ],
        color,
        Stroke::NONE,
    ));
    // Two "text lines" for documents and code.
    if matches!(kind, Kind::Code | Kind::Text | Kind::Data) {
        for (i, len) in [0.55, 0.4].iter().enumerate() {
            let y = page.top() + s * (0.55 + 0.18 * i as f32);
            let x0 = page.left() + s * 0.14;
            painter.line_segment(
                [Pos2::new(x0, y), Pos2::new(x0 + w * len, y)],
                Stroke::new(1.2, color),
            );
        }
    }
}

// ---- disk space ------------------------------------------------------------

/// Bytes free for the user on the volume holding `path`.
#[cfg(unix)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `st` a writable statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

#[cfg(not(unix))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(Kind::of("main.rs", false), Kind::Code);
        assert_eq!(Kind::of("Photo.JPG", false), Kind::Image);
        assert_eq!(Kind::of("src", true), Kind::Folder);
        assert_eq!(Kind::of("README", false), Kind::Text);
        assert_eq!(Kind::of("a.tar.gz", false), Kind::Archive);
        assert_eq!(Kind::of("noext", false), Kind::Other);
        assert_eq!(Kind::Image.describe("a.png"), "PNG image");
        for k in Kind::ALL {
            assert_eq!(Kind::ALL[k as usize], k);
        }
    }

    #[test]
    fn free_space_of_root() {
        if cfg!(unix) {
            assert!(free_space(Path::new("/")).is_some());
        }
    }
}
