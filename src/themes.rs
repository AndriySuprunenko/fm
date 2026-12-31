//! Theme presets: `theme.mode = "tokyo-night"`.
//!
//! A preset sets everything that has a color: the window (`Palette`), the
//! accent colors for folders, links, marks and the clipboard, the file-type
//! icon colors, and the code preview's syntax theme. Each of those can still
//! be changed on its own in `[theme]`.
//!
//! Code previews use bat's theme of the same name where there is one
//! (Catppuccin, Dracula, Gruvbox, Nord, Solarized …). Tokyo Night, Kanagawa
//! and Rosé Pine have none, so their syntax theme is built here from the
//! preset's own colors (`Code`).

use eframe::egui::Color32;

use crate::style::Palette;

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Five accents, in this order: folders, links, marks (and key hints),
/// yanked, cut.
type Accents = [Color32; 5];

/// Icon colors by kind, in `style::KIND_NAMES` order: folder, code, text,
/// image, video, audio, archive, data, other.
type Icons = [Color32; 9];

pub struct Theme {
    /// What `theme.mode` says: "tokyo-night".
    pub name: &'static str,
    /// What the Settings window shows: "Tokyo Night".
    pub label: &'static str,
    pub palette: Palette,
    pub accents: Accents,
    pub icons: Icons,
    /// The code preview's syntax theme, by name.
    pub syntax: &'static str,
    /// Colors for a syntax theme fm builds itself, named `syntax`.
    pub code: Option<Code>,
}

/// Token colors for a generated syntax theme.
pub struct Code {
    pub fg: Color32,
    pub comment: Color32,
    pub keyword: Color32,
    pub string: Color32,
    pub number: Color32,
    pub constant: Color32,
    pub function: Color32,
    pub kind: Color32,
    pub operator: Color32,
    pub tag: Color32,
    pub param: Color32,
}

const fn palette(
    dark: bool,
    [
        bg,
        side,
        surface,
        border,
        text,
        weak,
        accent,
        selection,
        selection_text,
        hover,
    ]: [u32; 10],
) -> Palette {
    Palette {
        dark,
        bg: hex(bg),
        side: hex(side),
        surface: hex(surface),
        border: hex(border),
        text: hex(text),
        weak: hex(weak),
        accent: hex(accent),
        selection: hex(selection),
        selection_text: hex(selection_text),
        hover: hex(hover),
    }
}

const fn accents(c: [u32; 5]) -> Accents {
    [hex(c[0]), hex(c[1]), hex(c[2]), hex(c[3]), hex(c[4])]
}

const fn icons(c: [u32; 9]) -> Icons {
    [
        hex(c[0]),
        hex(c[1]),
        hex(c[2]),
        hex(c[3]),
        hex(c[4]),
        hex(c[5]),
        hex(c[6]),
        hex(c[7]),
        hex(c[8]),
    ]
}

/// fg, comment, keyword, string, number, constant, function, type,
/// operator, tag, parameter.
const fn code(c: [u32; 11]) -> Option<Code> {
    Some(Code {
        fg: hex(c[0]),
        comment: hex(c[1]),
        keyword: hex(c[2]),
        string: hex(c[3]),
        number: hex(c[4]),
        constant: hex(c[5]),
        function: hex(c[6]),
        kind: hex(c[7]),
        operator: hex(c[8]),
        tag: hex(c[9]),
        param: hex(c[10]),
    })
}

/// fm's own icon colors for its three original themes.
const FM_DARK_ICONS: [u32; 9] = [
    0x8fa8ff, 0xf0a35e, 0xc5cbe0, 0xd38be3, 0xec8585, 0x6fd3c9, 0xe6c66a, 0x8fd19e, 0x7d849c,
];
const FM_LIGHT_ICONS: [u32; 9] = [
    0x4b63d8, 0xc8691a, 0x6c7189, 0x9b46b0, 0xc23d3d, 0x14897d, 0xa88310, 0x2f8a46, 0x8a90a8,
];

/// Every theme; the first is the default. Order is the Settings menu's.
pub const THEMES: &[Theme] = &[
    Theme {
        name: "dark",
        label: "fm Dark",
        palette: Palette::DARK,
        accents: accents([0x9fb4ff, 0x6fd3c9, 0xf0b866, 0x8fd19e, 0xf08484]),
        icons: icons(FM_DARK_ICONS),
        syntax: "base16-ocean.dark",
        code: None,
    },
    Theme {
        name: "light",
        label: "fm Light",
        palette: Palette::LIGHT,
        accents: accents([0x2846be, 0x00828c, 0xbe7800, 0x288c3c, 0xc83232]),
        icons: icons(FM_LIGHT_ICONS),
        syntax: "InspiredGitHub",
        code: None,
    },
    Theme {
        name: "classic",
        label: "fm Classic",
        palette: Palette::CLASSIC,
        accents: accents([0x6ea0ff, 0x5ac8c8, 0xebaf46, 0x78c878, 0xe66464]),
        icons: icons(FM_DARK_ICONS),
        syntax: "base16-ocean.dark",
        code: None,
    },
    // Charcoal, white text and soft muted colors: the same look as a plain
    // black-and-white kitty / Neovim setup.
    Theme {
        name: "mono",
        label: "Mono",
        palette: palette(
            true,
            [
                0x262626, 0x212121, 0x303030, 0x444444, 0xe6e6e6, 0x9a9a9a, 0xffffff, 0x4a4a4a,
                0xffffff, 0x303030,
            ],
        ),
        accents: accents([0xffffff, 0x8cbcbc, 0xd9c080, 0x9dbf8e, 0xd98080]),
        icons: icons([
            0xe6e6e6, 0x8caad0, 0xc8c8c8, 0xb89ac4, 0xd98080, 0x8cbcbc, 0xd9c080, 0x9dbf8e,
            0x808080,
        ]),
        syntax: "Mono",
        code: code([
            0xe6e6e6, 0x8a8a8a, 0xffffff, 0xb3c2a8, 0xe6e6e6, 0xe6e6e6, 0xffffff, 0xa9b8cc,
            0xb4b4b4, 0xffffff, 0xe6e6e6,
        ]),
    },
    Theme {
        name: "tokyo-night",
        label: "Tokyo Night",
        palette: palette(
            true,
            [
                0x1a1b26, 0x16161e, 0x24283b, 0x292e42, 0xc0caf5, 0x737aa2, 0x7aa2f7, 0x283457,
                0xc0caf5, 0x1f2335,
            ],
        ),
        accents: accents([0x7aa2f7, 0x7dcfff, 0xe0af68, 0x9ece6a, 0xf7768e]),
        icons: icons([
            0x7aa2f7, 0xff9e64, 0xa9b1d6, 0xbb9af7, 0xf7768e, 0x73daca, 0xe0af68, 0x9ece6a,
            0x565f89,
        ]),
        syntax: "Tokyo Night",
        code: code([
            0xc0caf5, 0x565f89, 0xbb9af7, 0x9ece6a, 0xff9e64, 0xff9e64, 0x7aa2f7, 0x2ac3de,
            0x89ddff, 0xf7768e, 0xe0af68,
        ]),
    },
    Theme {
        name: "catppuccin-mocha",
        label: "Catppuccin Mocha",
        palette: palette(
            true,
            [
                0x1e1e2e, 0x181825, 0x313244, 0x45475a, 0xcdd6f4, 0x9399b2, 0x89b4fa, 0x45475a,
                0xcdd6f4, 0x292a3c,
            ],
        ),
        accents: accents([0x89b4fa, 0x94e2d5, 0xf9e2af, 0xa6e3a1, 0xf38ba8]),
        icons: icons([
            0x89b4fa, 0xfab387, 0xbac2de, 0xcba6f7, 0xf38ba8, 0x94e2d5, 0xf9e2af, 0xa6e3a1,
            0x7f849c,
        ]),
        syntax: "Catppuccin Mocha",
        code: None,
    },
    Theme {
        name: "catppuccin-macchiato",
        label: "Catppuccin Macchiato",
        palette: palette(
            true,
            [
                0x24273a, 0x1e2030, 0x363a4f, 0x494d64, 0xcad3f5, 0x939ab7, 0x8aadf4, 0x494d64,
                0xcad3f5, 0x2e3248,
            ],
        ),
        accents: accents([0x8aadf4, 0x8bd5ca, 0xeed49f, 0xa6da95, 0xed8796]),
        icons: icons([
            0x8aadf4, 0xf5a97f, 0xb8c0e0, 0xc6a0f6, 0xed8796, 0x8bd5ca, 0xeed49f, 0xa6da95,
            0x8087a2,
        ]),
        syntax: "Catppuccin Macchiato",
        code: None,
    },
    Theme {
        name: "catppuccin-latte",
        label: "Catppuccin Latte",
        palette: palette(
            false,
            [
                0xeff1f5, 0xe6e9ef, 0xf8f9fb, 0xccd0da, 0x4c4f69, 0x7c7f93, 0x1e66f5, 0xc5d0f5,
                0x4c4f69, 0xdce0e8,
            ],
        ),
        accents: accents([0x1e66f5, 0x179299, 0xdf8e1d, 0x40a02b, 0xd20f39]),
        icons: icons([
            0x1e66f5, 0xfe640b, 0x5c5f77, 0x8839ef, 0xd20f39, 0x179299, 0xdf8e1d, 0x40a02b,
            0x8c8fa1,
        ]),
        syntax: "Catppuccin Latte",
        code: None,
    },
    Theme {
        name: "kanagawa",
        label: "Kanagawa",
        palette: palette(
            true,
            [
                0x1f1f28, 0x1a1a22, 0x2a2a37, 0x363646, 0xdcd7ba, 0x9e9b88, 0x7e9cd8, 0x2d4f67,
                0xdcd7ba, 0x25252f,
            ],
        ),
        accents: accents([0x7e9cd8, 0x7fb4ca, 0xe6c384, 0x98bb6c, 0xe46876]),
        icons: icons([
            0x7e9cd8, 0xffa066, 0xc8c093, 0x957fb8, 0xe46876, 0x7aa89f, 0xe6c384, 0x98bb6c,
            0x727169,
        ]),
        syntax: "Kanagawa",
        code: code([
            0xdcd7ba, 0x727169, 0x957fb8, 0x98bb6c, 0xd27e99, 0xffa066, 0x7e9cd8, 0x7aa89f,
            0xc0a36e, 0xe6c384, 0xb8b4d0,
        ]),
    },
    Theme {
        name: "rose-pine",
        label: "Rosé Pine",
        palette: palette(
            true,
            [
                0x191724, 0x16141f, 0x1f1d2e, 0x2a273f, 0xe0def4, 0x908caa, 0xc4a7e7, 0x403d52,
                0xe0def4, 0x26233a,
            ],
        ),
        accents: accents([0x9ccfd8, 0xc4a7e7, 0xf6c177, 0x3e8fb0, 0xeb6f92]),
        icons: icons([
            0x9ccfd8, 0xf6c177, 0xc0bdd8, 0xc4a7e7, 0xeb6f92, 0xebbcba, 0xf6c177, 0x3e8fb0,
            0x6e6a86,
        ]),
        syntax: "Rosé Pine",
        code: code([
            0xe0def4, 0x6e6a86, 0x3e8fb0, 0xf6c177, 0xf6c177, 0xebbcba, 0xebbcba, 0x9ccfd8,
            0x908caa, 0x9ccfd8, 0xc4a7e7,
        ]),
    },
    Theme {
        name: "rose-pine-dawn",
        label: "Rosé Pine Dawn",
        palette: palette(
            false,
            [
                0xfaf4ed, 0xf2e9e1, 0xfffaf3, 0xdfdad9, 0x575279, 0x797593, 0x907aa9, 0xdfdad9,
                0x575279, 0xf4ede8,
            ],
        ),
        accents: accents([0x56949f, 0x907aa9, 0xea9d34, 0x286983, 0xb4637a]),
        icons: icons([
            0x56949f, 0xea9d34, 0x797593, 0x907aa9, 0xb4637a, 0xd7827e, 0xea9d34, 0x286983,
            0x9893a5,
        ]),
        syntax: "Rosé Pine Dawn",
        code: code([
            0x575279, 0x9893a5, 0x286983, 0xea9d34, 0xea9d34, 0xd7827e, 0xd7827e, 0x56949f,
            0x797593, 0x56949f, 0x907aa9,
        ]),
    },
    Theme {
        name: "gruvbox-dark",
        label: "Gruvbox Dark",
        palette: palette(
            true,
            [
                0x282828, 0x1d2021, 0x32302f, 0x3c3836, 0xebdbb2, 0xa89984, 0x83a598, 0x504945,
                0xfbf1c7, 0x32302f,
            ],
        ),
        accents: accents([0x83a598, 0x8ec07c, 0xfabd2f, 0xb8bb26, 0xfb4934]),
        icons: icons([
            0x83a598, 0xfe8019, 0xd5c4a1, 0xd3869b, 0xfb4934, 0x8ec07c, 0xfabd2f, 0xb8bb26,
            0x928374,
        ]),
        syntax: "gruvbox-dark",
        code: None,
    },
    Theme {
        name: "gruvbox-light",
        label: "Gruvbox Light",
        palette: palette(
            false,
            [
                0xfbf1c7, 0xf2e5bc, 0xf9f5d7, 0xebdbb2, 0x3c3836, 0x7c6f64, 0x076678, 0xd5c4a1,
                0x282828, 0xf2e5bc,
            ],
        ),
        accents: accents([0x076678, 0x427b58, 0xb57614, 0x79740e, 0x9d0006]),
        icons: icons([
            0x076678, 0xaf3a03, 0x504945, 0x8f3f71, 0x9d0006, 0x427b58, 0xb57614, 0x79740e,
            0x928374,
        ]),
        syntax: "gruvbox-light",
        code: None,
    },
    Theme {
        name: "nord",
        label: "Nord",
        palette: palette(
            true,
            [
                0x2e3440, 0x292e39, 0x3b4252, 0x434c5e, 0xd8dee9, 0x929cb0, 0x88c0d0, 0x434c5e,
                0xeceff4, 0x353b49,
            ],
        ),
        accents: accents([0x88c0d0, 0x8fbcbb, 0xebcb8b, 0xa3be8c, 0xbf616a]),
        icons: icons([
            0x81a1c1, 0xd08770, 0xd8dee9, 0xb48ead, 0xbf616a, 0x8fbcbb, 0xebcb8b, 0xa3be8c,
            0x616e88,
        ]),
        syntax: "Nord",
        code: None,
    },
    Theme {
        name: "dracula",
        label: "Dracula",
        palette: palette(
            true,
            [
                0x282a36, 0x21222c, 0x343746, 0x44475a, 0xf8f8f2, 0x8e96c0, 0xbd93f9, 0x44475a,
                0xf8f8f2, 0x303241,
            ],
        ),
        accents: accents([0xbd93f9, 0x8be9fd, 0xf1fa8c, 0x50fa7b, 0xff5555]),
        icons: icons([
            0xbd93f9, 0xffb86c, 0xe0e0da, 0xff79c6, 0xff5555, 0x8be9fd, 0xf1fa8c, 0x50fa7b,
            0x6272a4,
        ]),
        syntax: "Dracula",
        code: None,
    },
    Theme {
        name: "one-dark",
        label: "One Dark",
        palette: palette(
            true,
            [
                0x282c34, 0x21252b, 0x2c313a, 0x3a404b, 0xabb2bf, 0x7f848e, 0x61afef, 0x3e4451,
                0xe6e6e6, 0x2c313a,
            ],
        ),
        accents: accents([0x61afef, 0x56b6c2, 0xe5c07b, 0x98c379, 0xe06c75]),
        icons: icons([
            0x61afef, 0xd19a66, 0xabb2bf, 0xc678dd, 0xe06c75, 0x56b6c2, 0xe5c07b, 0x98c379,
            0x5c6370,
        ]),
        syntax: "OneHalfDark",
        code: None,
    },
    Theme {
        name: "solarized-dark",
        label: "Solarized Dark",
        palette: palette(
            true,
            [
                0x002b36, 0x00252f, 0x073642, 0x0a3d4a, 0x93a1a1, 0x657b83, 0x268bd2, 0x0f4b5b,
                0xeee8d5, 0x073642,
            ],
        ),
        accents: accents([0x268bd2, 0x2aa198, 0xb58900, 0x859900, 0xdc322f]),
        icons: icons([
            0x268bd2, 0xcb4b16, 0x93a1a1, 0xd33682, 0xdc322f, 0x2aa198, 0xb58900, 0x859900,
            0x586e75,
        ]),
        syntax: "Solarized (dark)",
        code: None,
    },
    Theme {
        name: "solarized-light",
        label: "Solarized Light",
        palette: palette(
            false,
            [
                0xfdf6e3, 0xeee8d5, 0xfffbee, 0xe0d9c3, 0x586e75, 0x93a1a1, 0x268bd2, 0xe3dcc6,
                0x073642, 0xf5efdc,
            ],
        ),
        accents: accents([0x268bd2, 0x2aa198, 0xb58900, 0x859900, 0xdc322f]),
        icons: icons([
            0x268bd2, 0xcb4b16, 0x657b83, 0xd33682, 0xdc322f, 0x2aa198, 0xb58900, 0x859900,
            0x93a1a1,
        ]),
        syntax: "Solarized (light)",
        code: None,
    },
];

/// The theme called `name`, or the default.
pub fn get(name: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.name == name).unwrap_or(&THEMES[0])
}

pub fn exists(name: &str) -> bool {
    THEMES.iter().any(|t| t.name == name)
}

/// A syntect theme from a preset's token colors.
pub fn syntect_theme(name: &str, c: &Code, bg: Color32) -> syntect::highlighting::Theme {
    use std::str::FromStr;
    use syntect::highlighting::{
        Color, FontStyle, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings,
    };
    let color = |c: Color32| Color {
        r: c.r(),
        g: c.g(),
        b: c.b(),
        a: 0xff,
    };
    let item = |scopes: &str, fg: Color32, style: Option<FontStyle>| ThemeItem {
        scope: ScopeSelectors::from_str(scopes).expect("valid scope selectors"),
        style: StyleModifier {
            foreground: Some(color(fg)),
            background: None,
            font_style: style,
        },
    };
    let italic = Some(FontStyle::ITALIC);
    let bold = Some(FontStyle::BOLD);
    Theme {
        name: Some(name.to_string()),
        author: None,
        settings: ThemeSettings {
            foreground: Some(color(c.fg)),
            background: Some(color(bg)),
            ..Default::default()
        },
        scopes: vec![
            item("comment, punctuation.definition.comment", c.comment, italic),
            item("string, punctuation.definition.string", c.string, None),
            item("constant.character.escape, string.regexp", c.operator, None),
            item("constant.numeric", c.number, None),
            item(
                "constant.language, constant.character, constant.other, support.constant",
                c.constant,
                None,
            ),
            item(
                "keyword, storage.modifier, storage.type.function",
                c.keyword,
                None,
            ),
            item("keyword.operator, punctuation.accessor", c.operator, None),
            item("storage.type, storage", c.keyword, None),
            item(
                "entity.name.function, support.function, meta.function-call variable.function",
                c.function,
                None,
            ),
            item(
                "entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, \
                 entity.other.inherited-class, support.type, support.class",
                c.kind,
                None,
            ),
            item("variable.parameter", c.param, None),
            item("variable.language", c.tag, italic),
            item("entity.name.tag", c.tag, None),
            item("entity.other.attribute-name", c.param, None),
            item("entity.name.section, markup.heading", c.function, bold),
            item("markup.bold", c.constant, bold),
            item("markup.italic", c.keyword, italic),
            item("markup.raw, markup.inline.raw", c.string, None),
            item("markup.underline.link, string.other.link", c.kind, None),
            item(
                "meta.mapping.key string, support.type.property-name",
                c.function,
                None,
            ),
            item("invalid", c.tag, None),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_kebab_case() {
        let mut seen = std::collections::HashSet::new();
        for t in THEMES {
            assert!(seen.insert(t.name), "{} twice", t.name);
            assert!(t.name.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
        }
        assert_eq!(get("nope").name, "dark");
    }
}
