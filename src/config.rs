//! The config file: `~/.config/fm/config.toml` (or `$FM_CONFIG`).
//!
//! Every setting is optional. A missing file means defaults; a broken file
//! also means defaults, plus a warning shown in the app.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Deserialize;

use crate::keymap::DEFAULTS;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    pub general: General,
    pub theme: ThemeConfig,
    /// action name → key or list of keys.
    pub keymap: HashMap<String, Keys>,
    /// Shell commands bound to keys.
    pub run: Vec<RunConfig>,
    /// Program per extension or kind: `md = "Typora"`.
    pub open: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct General {
    pub show_hidden: bool,
    /// Count the size of every folder on screen (in the background).
    pub folder_sizes: bool,
    /// Command for bulk rename and `:config`, e.g. "kitty nvim".
    pub editor: Option<String>,
    /// Widths of parent : current : preview.
    pub ratios: [f32; 3],
    /// UI scale, 1.0 = normal.
    pub zoom: f32,
    /// Like kitty's option: "no", "titlebar-only" or "yes". Read at startup.
    pub hide_window_decorations: String,
    /// How files are shown at startup: "columns", "grid" or "split".
    pub view: String,
    /// What the left pane shows: "places" (favorites, bookmarks, disks)
    /// or "parent" (the parent folder, like yazi).
    pub left_pane: String,
}

/// What `general.hide_window_decorations` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decorations {
    /// Normal title bar and border.
    Full,
    /// No title bar; the window keeps its border and can still be resized.
    NoTitlebar,
    /// No title bar and no border.
    None,
}

pub const DECORATION_VALUES: &[&str] = &["no", "titlebar-only", "yes"];

/// ("list" was a separate view for a while; it now means "columns".)
pub const VIEW_VALUES: &[&str] = &["columns", "grid", "split", "list"];

pub const LEFT_PANE_VALUES: &[&str] = &["places", "parent"];

impl General {
    pub fn decorations(&self) -> Decorations {
        match self.hide_window_decorations.as_str() {
            "titlebar-only" => Decorations::NoTitlebar,
            "yes" => Decorations::None,
            _ => Decorations::Full,
        }
    }
}

impl Default for General {
    fn default() -> Self {
        Self {
            show_hidden: false,
            folder_sizes: true,
            editor: None,
            ratios: [1.0, 4.0, 3.0],
            zoom: 1.0,
            hide_window_decorations: "no".into(),
            view: "columns".into(),
            left_pane: "places".into(),
        }
    }
}

/// `theme.mode` that follows the system's light / dark setting.
pub const SYSTEM_MODE: &str = "system";

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ThemeConfig {
    /// A theme preset, or "system" (the default) to switch between `light`
    /// and `dark`.
    pub mode: Option<String>,
    /// The preset for the system's light mode, with `mode = "system"`.
    pub light: Option<String>,
    /// The preset for the system's dark mode, with `mode = "system"`.
    pub dark: Option<String>,
    /// Syntax highlighting theme for previews.
    pub syntax: Option<String>,
    pub dir: Option<String>,
    pub link: Option<String>,
    pub mark: Option<String>,
    pub yank: Option<String>,
    pub cut: Option<String>,
    /// Icon colors by file kind: folder, code, text, image, …
    pub icons: std::collections::BTreeMap<String, String>,
    /// Window background opacity, 0.2 – 1.0.
    pub opacity: Option<f32>,
    /// Blur behind a see-through window (macOS), 0 – 64.
    pub blur: Option<u32>,
}

impl ThemeConfig {
    pub fn follows_system(&self) -> bool {
        self.mode.as_deref().is_none_or(|m| m == SYSTEM_MODE)
    }

    /// The preset to use while the system is in dark (or light) mode.
    pub fn preset(&self, system_dark: bool) -> &'static crate::themes::Theme {
        let name = match (self.follows_system(), system_dark) {
            (false, _) => self.mode.as_deref().unwrap_or("dark"),
            (true, true) => valid_or(self.dark.as_deref(), "dark"),
            (true, false) => valid_or(self.light.as_deref(), "light"),
        };
        crate::themes::get(name)
    }
}

/// `name` if there is such a preset, or `default`.
fn valid_or<'a>(name: Option<&'a str>, default: &'a str) -> &'a str {
    name.filter(|n| crate::themes::exists(n)).unwrap_or(default)
}

/// `"j"` or `["j", "<Down>"]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Keys {
    One(String),
    Many(Vec<String>),
}

impl Keys {
    pub fn list(&self) -> Vec<&str> {
        match self {
            Keys::One(k) => vec![k.as_str()],
            Keys::Many(ks) => ks.iter().map(String::as_str).collect(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunConfig {
    pub keys: Keys,
    /// Run with `sh -c`; the marked (or hovered) files are `"$@"`.
    pub cmd: String,
    #[serde(default)]
    pub desc: Option<String>,
}

/// Syntax themes for code previews: syntect's own, bat's (via two-face)
/// and the ones fm builds for its theme presets (see `themes`).
pub const SYNTAX_THEMES: &[&str] = &[
    "base16-ocean.dark",
    "base16-eighties.dark",
    "base16-mocha.dark",
    "base16-ocean.light",
    "InspiredGitHub",
    "GitHub",
    "Mono",
    "Tokyo Night",
    "Catppuccin Mocha",
    "Catppuccin Macchiato",
    "Catppuccin Frappe",
    "Catppuccin Latte",
    "Kanagawa",
    "Rosé Pine",
    "Rosé Pine Dawn",
    "gruvbox-dark",
    "gruvbox-light",
    "Nord",
    "Dracula",
    "OneHalfDark",
    "OneHalfLight",
    "TwoDark",
    "Monokai Extended",
    "Monokai Extended Light",
    "Sublime Snazzy",
    "Coldark-Dark",
    "Coldark-Cold",
    "DarkNeon",
    "zenburn",
    "Solarized (dark)",
    "Solarized (light)",
];

pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("FM_CONFIG") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("fm").join("config.toml")
}

/// Read and parse the config. Returns defaults plus a warning on errors.
pub fn load() -> (Config, Vec<String>) {
    let path = path();
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), Vec::new()),
        Err(e) => (
            Config::default(),
            vec![format!("cannot read {}: {e}", path.display())],
        ),
        Ok(text) => parse(&text),
    }
}

pub fn parse(text: &str) -> (Config, Vec<String>) {
    match toml::from_str::<Config>(text) {
        Ok(cfg) => {
            let warnings = cfg.check();
            (cfg, warnings)
        }
        // toml errors are multi-line with a source snippet; keep it short.
        Err(e) => (
            Config::default(),
            vec![format!("config ignored: {}", e.message())],
        ),
    }
}

impl Config {
    /// Problems the TOML parser can't see.
    fn check(&self) -> Vec<String> {
        let mut w = Vec::new();
        let t = &self.theme;
        for (name, value) in [
            ("dir", &t.dir),
            ("link", &t.link),
            ("mark", &t.mark),
            ("yank", &t.yank),
            ("cut", &t.cut),
        ] {
            if let Some(v) = value {
                if let Err(e) = parse_color(v) {
                    w.push(format!("theme.{name}: {e}"));
                }
            }
        }
        for (key, value) in [("mode", &t.mode), ("light", &t.light), ("dark", &t.dark)] {
            let Some(name) = value else { continue };
            let system = key == "mode" && name == SYSTEM_MODE;
            if !system && !crate::themes::exists(name) {
                let mut names: Vec<&str> = crate::themes::THEMES.iter().map(|t| t.name).collect();
                if key == "mode" {
                    names.insert(0, SYSTEM_MODE);
                }
                w.push(format!(
                    "theme.{key}: expected one of {}, got {name:?}",
                    names.join(", ")
                ));
            }
        }
        for (kind, color) in &t.icons {
            if !crate::style::KIND_NAMES.contains(&kind.as_str()) {
                w.push(format!(
                    "theme.icons: unknown kind {kind:?} (choose from: {})",
                    crate::style::KIND_NAMES.join(", ")
                ));
            } else if let Err(e) = parse_color(color) {
                w.push(format!("theme.icons.{kind}: {e}"));
            }
        }
        if let Some(o) = t.opacity {
            if !(0.2..=1.0).contains(&o) {
                w.push("theme.opacity: must be between 0.2 and 1.0".into());
            }
        }
        if let Some(b) = t.blur {
            if b > 64 {
                w.push("theme.blur: must be between 0 and 64".into());
            }
        }
        w.extend(crate::opener::Openers::from_config(&self.open).1);
        if let Some(s) = &t.syntax {
            if !SYNTAX_THEMES.contains(&s.as_str()) {
                w.push(format!(
                    "theme.syntax: unknown theme {s:?} (choose one of: {})",
                    SYNTAX_THEMES.join(", ")
                ));
            }
        }
        let g = &self.general;
        if g.ratios.iter().any(|r| *r <= 0.0) {
            w.push("general.ratios: all three must be positive".into());
        }
        if !(0.5..=3.0).contains(&g.zoom) {
            w.push("general.zoom: must be between 0.5 and 3.0".into());
        }
        if !DECORATION_VALUES.contains(&g.hide_window_decorations.as_str()) {
            w.push(format!(
                "general.hide_window_decorations: expected one of {}, got {:?}",
                DECORATION_VALUES.join(", "),
                g.hide_window_decorations
            ));
        }
        if !VIEW_VALUES.contains(&g.view.as_str()) {
            w.push(format!(
                "general.view: expected one of {}, got {:?}",
                VIEW_VALUES.join(", "),
                g.view
            ));
        }
        if !LEFT_PANE_VALUES.contains(&g.left_pane.as_str()) {
            w.push(format!(
                "general.left_pane: expected one of {}, got {:?}",
                LEFT_PANE_VALUES.join(", "),
                g.left_pane
            ));
        }
        w
    }
}

/// `#rrggbb` or `#rgb`.
pub fn parse_color(s: &str) -> Result<[u8; 3], String> {
    let hex = s
        .strip_prefix('#')
        .ok_or_else(|| format!("{s:?} should look like \"#6ea0ff\""))?;
    let digits: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()
        .ok_or_else(|| format!("{s:?} is not a hex color"))?;
    match digits.as_slice() {
        [r, g, b] => Ok([r * 17, g * 17, b * 17]),
        [r1, r2, g1, g2, b1, b2] => Ok([r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2]),
        _ => Err(format!("{s:?} should have 3 or 6 hex digits")),
    }
}

fn toml_list(keys: &[&str]) -> String {
    let quoted: Vec<String> = keys.iter().map(|k| format!("{k:?}")).collect();
    if quoted.len() == 1 {
        quoted[0].clone()
    } else {
        format!("[{}]", quoted.join(", "))
    }
}

/// A fully commented config listing every option and default binding.
/// Uncommenting any line gives a valid setting.
pub fn template() -> String {
    let mut out = String::from(
        r##"# fm config. Every line is optional; remove the leading "# " to change one.
# fm reloads this file automatically when you save it.

[general]
# show_hidden = false
# folder_sizes = true       # count folder sizes in the background (off: item counts)
# editor = "kitty nvim"     # used for bulk rename and :config (FM_EDITOR wins)
# ratios = [1, 4, 3]        # widths of parent : current : preview
# zoom = 1.0                # UI scale
# hide_window_decorations = "no"   # "titlebar-only" (handy with tiling window
#                                  # managers) or "yes" (no border either);
#                                  # applies when fm starts
# left_pane = "places"             # or "parent" (the parent folder, like yazi)
# view = "columns"                 # or "grid" (icons and thumbnails) or
#                                  # "split" (two folders side by side);
#                                  # \\ switches; fm remembers the last one

[theme]
# mode = "system"           # follow the system's light / dark mode, or a theme
#                           # preset: window, folder, icon and code colors
# light = "light"           # with mode = "system": the theme for light mode…
# dark = "dark"             # …and the one for dark mode
"##,
    );
    let names: Vec<&str> = crate::themes::THEMES.iter().map(|t| t.name).collect();
    out.push_str(&format!("#   themes: {}\n", names.join(", ")));
    out.push_str(
        r##"# opacity = 1.0             # window background, 0.2 (see-through) to 1.0
# blur = 0                  # blur what's behind a see-through window, 0 - 64
# syntax = "base16-ocean.dark"  # code previews; the theme's own by default
"##,
    );
    out.push_str(&format!(
        "#   syntax themes: {}\n",
        SYNTAX_THEMES.join(", ")
    ));
    out.push_str(
        r##"# dir  = "#9fb4ff"
# link = "#6fd3c9"
# mark = "#f0b866"
# yank = "#8fd19e"
# cut  = "#f08484"
#
# [theme.icons]             # icon colors by file kind
# folder = "#8fa8ff"
# code = "#f0a35e"
# text = "#c5cbe0"
# image = "#d38be3"
# video = "#ec8585"
# audio = "#6fd3c9"
# archive = "#e6c66a"
# data = "#8fd19e"
# other = "#7d849c"

[keymap]
# Each action takes one key ("x") or a list (["x", "<C-x>"]).
# Setting an action replaces its default keys. A key you give to one action
# is taken away from any other default action that had it. Use [] to unbind.
#
# Key names: a  G  ?  gg  <C-d> (Ctrl)  <D-s> (Cmd)  <Esc>  <CR>  <Space>
#            <Tab>  <BS>  <Del>  <Up> <Down> <Left> <Right>  <PageUp> <PageDown>
#            <Home> <End>  <lt> (for "<")
"##,
    );
    let width = DEFAULTS.iter().map(|d| d.name.len()).max().unwrap_or(0);
    for d in DEFAULTS {
        out.push_str(&format!(
            "# {:width$} = {:28} # {}\n",
            d.name,
            toml_list(d.keys),
            d.desc
        ));
    }
    out.push_str(
        r##"
# Shell commands on the marked files (or the hovered one), run in the
# current folder. The files are passed as "$@" ("$1" is the first).
#
# [[run]]
# keys = "<C-o>"
# cmd  = 'code "$@"'
# desc = "open in VS Code"
#
# [[run]]
# keys = "gm"
# cmd  = 'open -a Mail "$@"'
# desc = "attach to a new email"

# Which program opens which files (Enter, l, double-click). Keys are
# extensions ("md", or several: "jpg,png") or kinds (code, text, image,
# video, audio, archive, data, other); an extension wins over a kind.
# A value is an app's name (opened with `open -a`) or a shell command; the
# file is added at the end, or goes where you write "$1" / "$@".
# Word, Excel and PowerPoint files open in Microsoft Office when it's
# installed. Anything else not listed opens in the system's default app.
#
# [open]
# md = "Typora"
# "jpg,png,heic" = "Pixelmator Pro"
# video = "IINA"
# code = "kitty nvim"
# log = 'kitty less +G "$1"'
"##,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Keymap;

    #[test]
    fn empty_and_missing_sections_are_defaults() {
        let (cfg, warnings) = parse("");
        assert!(warnings.is_empty());
        assert_eq!(cfg.general.ratios, [1.0, 4.0, 3.0]);
        assert!(cfg.keymap.is_empty());
    }

    #[test]
    fn template_uncommented_is_valid_and_equals_defaults() {
        // Uncomment every "# key = value" line of the template.
        let uncommented: String = template()
            .lines()
            .map(|l| {
                let body = l.strip_prefix("# ").unwrap_or(l);
                let is_setting = body.split_once(" = ").is_some_and(|(k, _)| {
                    !k.trim().is_empty()
                        && k.trim().chars().all(|c| c.is_ascii_lowercase() || c == '_')
                });
                if is_setting
                    || body.starts_with("[[run]]")
                    || body.starts_with("[theme.icons]")
                    || body.starts_with("[open]")
                    || body.starts_with("\"jpg")
                    || body.starts_with("keys")
                    || body.starts_with("cmd")
                    || body.starts_with("desc")
                {
                    format!("{body}\n")
                } else {
                    format!("{l}\n")
                }
            })
            .collect();
        let (cfg, warnings) = parse(&uncommented);
        assert!(warnings.is_empty(), "{warnings:?}\n{uncommented}");
        assert_eq!(cfg.keymap.len(), DEFAULTS.len());
        assert_eq!(cfg.run.len(), 2);
        assert_eq!(cfg.open.len(), 5);
        let (_, warnings) = Keymap::from_config(&cfg.keymap, &cfg.run);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn reports_problems() {
        let (_, w) = parse("[theme]\ndir = \"blue\"\nmode = \"dim\"\n");
        assert_eq!(w.len(), 2, "{w:?}");
        let (_, w) = parse("[general]\nshow_hiden = true\n");
        assert!(w[0].contains("show_hiden"), "{w:?}");
        let (cfg, w) = parse("[keymap]\ndown = \"n\"\nup = [\"e\", \"<Up>\"]\n");
        assert!(w.is_empty());
        assert_eq!(cfg.keymap["up"].list(), ["e", "<Up>"]);
    }

    #[test]
    fn system_mode_picks_a_preset_for_light_and_dark() {
        let (c, w) = parse("[theme]\nmode = \"system\"\nlight = \"rose-pine-dawn\"\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.theme.preset(false).name, "rose-pine-dawn");
        assert_eq!(c.theme.preset(true).name, "dark");
        // The default, too.
        let (c, _) = parse("[theme]\nopacity = 0.9\n");
        assert!(c.theme.follows_system());
        assert_eq!(c.theme.preset(false).name, "light");
        assert_eq!(c.theme.preset(true).name, "dark");
        // A fixed theme ignores the system, and `light` / `dark`.
        let (c, _) = parse("[theme]\nmode = \"nord\"\nlight = \"light\"\n");
        assert_eq!(c.theme.preset(false).name, "nord");
        assert_eq!(c.theme.preset(true).name, "nord");
        // An unknown name is reported, and stays light for light mode.
        let (c, w) = parse("[theme]\nmode = \"system\"\nlight = \"system\"\n");
        assert!(w[0].starts_with("theme.light"), "{w:?}");
        assert_eq!(c.theme.preset(false).name, "light");
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#6ea0ff"), Ok([0x6e, 0xa0, 0xff]));
        assert_eq!(parse_color("#fff"), Ok([255, 255, 255]));
        assert!(parse_color("6ea0ff").is_err());
        assert!(parse_color("#12345").is_err());
    }
}
