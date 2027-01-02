//! The egui window: path bar, three panes (parent | current | preview),
//! a vim-style status/command line, plus help and which-key popups.
//!
//! Input is keyboard-first: every key becomes a string token (see
//! `keymap.rs`) and goes through the vim key parser. The mouse still works,
//! but nothing requires it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Key, Modifiers, RichText, ScrollArea, Sense, Ui,
};

use crate::app::App;
use crate::cmdline;
use crate::config::{self, Config, ThemeConfig};
use crate::dirsize::Size as DirSize;
use crate::finder::{self, Finder};
use crate::fs::{Entry, human_size};
use crate::keymap::{Action, Confirm, Feed, KeyParser, Keymap, Mode};
use crate::line::LineEdit;
use crate::preview::Preview;
use crate::style::{self, Kind, Palette};

/// Height of the macOS title bar, where the traffic lights sit (in
/// screen points, so it is divided by the zoom factor).
const TITLEBAR_HEIGHT: f32 = 28.0;
const ROW_HEIGHT: f32 = 26.0;
/// Result rows shown in the `z` / `Z` picker.
const FINDER_ROWS: usize = 14;
/// How far J / K scroll the preview, in points.
const PREVIEW_STEP: f32 = 160.0;
/// Colors from the `[theme]` section of the config: the palette the panes
/// are drawn on, plus accent colors for folders, marks and the clipboard.
#[derive(Clone, Copy)]
struct Colors {
    palette: Palette,
    dir: Color32,
    link: Color32,
    mark: Color32,
    yank: Color32,
    cut: Color32,
    /// Icon color per file kind, indexed by `Kind as usize`.
    icons: [Color32; 9],
}

impl Colors {
    /// A theme preset's colors, before `[theme]` changes any of them.
    fn defaults(theme: &crate::themes::Theme) -> Self {
        let [dir, link, mark, yank, cut] = theme.accents;
        Self {
            palette: theme.palette,
            dir,
            link,
            mark,
            yank,
            cut,
            icons: theme.icons,
        }
    }

    fn from_config(t: &ThemeConfig, theme: &crate::themes::Theme) -> Self {
        let d = Self::defaults(theme);
        let palette = d.palette;
        let pick = |v: Option<&String>, default: Color32| {
            v.and_then(|s| config::parse_color(s).ok())
                .map_or(default, |[r, g, b]| Color32::from_rgb(r, g, b))
        };
        Self {
            palette,
            dir: pick(t.dir.as_ref(), d.dir),
            link: pick(t.link.as_ref(), d.link),
            mark: pick(t.mark.as_ref(), d.mark),
            yank: pick(t.yank.as_ref(), d.yank),
            cut: pick(t.cut.as_ref(), d.cut),
            icons: Kind::ALL.map(|k| pick(t.icons.get(k.name()), d.icons[k as usize])),
        }
        .see_through(t.opacity.unwrap_or(1.0))
    }

    /// `theme.opacity`: let the desktop show through the window's
    /// background (the panes), but keep cards, popups and text solid.
    fn see_through(mut self, opacity: f32) -> Self {
        let a = opacity.clamp(0.2, 1.0);
        if a < 1.0 {
            self.palette.bg = self.palette.bg.gamma_multiply(a);
            self.palette.side = self.palette.side.gamma_multiply(a);
        }
        self
    }

    fn icon(&self, kind: Kind) -> Color32 {
        self.icons[kind as usize]
    }
}

/// Whether the system is in dark mode (yes if it doesn't say).
fn system_dark(ctx: &Context) -> bool {
    // Asked directly: fm gives its window a fixed look to match the theme,
    // and winit then stops reporting system changes.
    #[cfg(target_os = "macos")]
    if let Some(dark) = crate::macos::system_dark() {
        return dark;
    }
    ctx.system_theme() != Some(egui::Theme::Light)
}

/// What a right-click menu item does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum MenuCmd {
    /// The same as the action's key.
    Run(Action),
    CopyPath,
    RevealInFinder,
}

/// The right-click menu of a file or folder in the current folder.
fn entry_menu(resp: &egui::Response, i: usize, e: &Entry, click: &mut Option<Click>) {
    // Like Finder, a right-click puts the cursor on the item first.
    if resp.secondary_clicked() {
        *click = Some(Click::Select(i));
    }
    resp.context_menu(|ui| {
        ui.set_min_width(190.0);
        let image = !e.is_dir && Kind::of(&e.name, false) == Kind::Image;
        let mut item = |ui: &mut Ui, label: &str, hint: &str, cmd: MenuCmd| {
            let resp = ui.add(egui::Button::new(label).shortcut_text(hint));
            if resp.clicked() {
                *click = Some(Click::Menu(i, cmd));
                ui.close();
            }
        };
        item(ui, "Open", "l", MenuCmd::Run(Action::Enter));
        if !e.is_dir {
            item(ui, "Quick Look", "Space", MenuCmd::Run(Action::QuickLook));
        }
        if image {
            item(
                ui,
                "Set as Desktop Picture",
                "",
                MenuCmd::Run(Action::SetWallpaper),
            );
        }
        ui.separator();
        item(ui, "Rename…", "r", MenuCmd::Run(Action::Rename));
        item(ui, "Copy", "y", MenuCmd::Run(Action::Yank));
        item(ui, "Cut", "x", MenuCmd::Run(Action::Cut));
        item(ui, "Compress", "gz", MenuCmd::Run(Action::Compress));
        item(ui, "Copy Path", "", MenuCmd::CopyPath);
        item(ui, "Reveal in Finder", "", MenuCmd::RevealInFinder);
        ui.separator();
        item(ui, "Move to Trash", "d", MenuCmd::Run(Action::Trash));
    });
}

/// How the middle of the window shows the current folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Parent, current (with date, size and kind) and preview side by
    /// side, like yazi / ranger.
    Columns,
    /// Big icons and thumbnails in a grid, and the preview.
    Grid,
    /// Two folders side by side, to copy and move between them.
    Split,
}

impl View {
    const ALL: [View; 3] = [View::Grid, View::Columns, View::Split];

    fn named(name: &str) -> Option<View> {
        match name {
            "columns" | "column" | "c" | "list" | "l" => Some(View::Columns),
            "grid" | "icons" | "g" => Some(View::Grid),
            "split" | "dual" | "s" => Some(View::Split),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            View::Columns => "columns",
            View::Grid => "grid",
            View::Split => "split",
        }
    }

    fn file() -> Option<PathBuf> {
        Some(crate::jump::data_dir()?.join("view"))
    }

    /// The view fm was in when it last changed, if any.
    fn load() -> Option<View> {
        View::named(std::fs::read_to_string(View::file()?).ok()?.trim())
    }

    /// Remember the view for next time. Failing to save is harmless.
    fn save(self) {
        let Some(file) = View::file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, format!("{}\n", self.name()));
    }

    fn next(self) -> View {
        match self {
            View::Columns => View::Grid,
            View::Grid => View::Split,
            View::Split => View::Columns,
        }
    }
}

/// Grid tiles, in points.
const TILE_W: f32 = 112.0;
const TILE_H: f32 = 128.0;
/// List view columns, from the right edge: kind, size, modified.
/// Width of the size column ("1.2M", "12 items").
const LIST_SIZE_W: f32 = 80.0;

/// Something the user clicked; applied after drawing so we don't mutate
/// the entry lists while iterating over them.
enum Click {
    Select(usize),
    Enter,
    Reveal(PathBuf),
    Cd(PathBuf),
    Tab(usize),
    View(View),
    Sort(crate::fs::SortBy),
    /// The empty part of the path bar: start typing a path.
    EditPath,
    /// Split view: a click on the other side moves the cursor there, onto
    /// entry `Some(i)` (or keeps its cursor for a click on its header).
    OtherSide(Option<usize>),
    /// Split view: double-click on the other side's entry `i`.
    OtherEnter(usize),
    /// The eject button of a disk in the Places sidebar.
    Eject(PathBuf),
    /// The gear button: open Settings.
    Settings,
    /// A right-click menu item on entry `i` of the current folder.
    Menu(usize, MenuCmd),
    /// Split view: a column title on the other side sorts that folder.
    OtherSort(crate::fs::SortBy),
    /// Toolbar buttons left of the path bar.
    ToggleSidebar,
    Back,
    Forward,
    Up,
}

/// State of the built-in bulk-rename editor.
struct BulkEdit {
    old: Vec<PathBuf>,
    /// The names as they were, shown next to the editor.
    original: String,
    text: String,
    /// Give the text box keyboard focus on the next frame.
    focus: bool,
}

pub struct Gui {
    app: App,
    mode: Mode,
    keys: KeyParser,
    colors: Colors,
    /// Widths of parent : current : preview.
    ratios: [f32; 3],
    /// Editor command from the config (FM_EDITOR overrides it).
    config_editor: Option<String>,
    /// Problems found in the config file, listed in the `?` help.
    config_warnings: Vec<String>,
    /// Modification time of the config file, to reload it when saved.
    config_stamp: Option<SystemTime>,
    config_checked: Instant,
    /// Text typed in Search / Command / Rename / Create mode.
    line: LineEdit,
    /// Tab completion for the `:` line.
    completion: Option<cmdline::Completion>,
    cmd_history: cmdline::History,
    search_history: cmdline::History,
    /// What `d` / `D` will act on once confirmed.
    confirm_targets: Vec<PathBuf>,
    bulk: Option<BulkEdit>,
    /// GPU texture for the image being previewed, keyed by preview id.
    preview_texture: Option<(u64, egui::TextureHandle)>,
    /// Sharper texture of the same image, for the big preview.
    large_texture: Option<(u64, egui::TextureHandle)>,
    /// When the current "Loading" preview started (spinner only if slow).
    loading_since: Option<(u64, Instant)>,
    /// Last known scroll offset of the preview, and a pending J/K jump.
    preview_offset: f32,
    preview_scroll_to: Option<f32>,
    last_search: Option<String>,
    /// Cursor before `/` started, restored if the search is cancelled.
    search_origin: usize,
    show_help: bool,
    /// The Settings window, while it's open.
    settings: Option<crate::settings::Settings>,
    /// j / k / Ctrl-d … typed in the help or Settings window: how far to
    /// scroll it on the next frame (egui's sign: positive moves up).
    overlay_scroll: f32,
    /// The `[theme]` section, to apply again when the system switches
    /// between light and dark.
    theme_config: ThemeConfig,
    /// The preset in use.
    theme: &'static crate::themes::Theme,
    /// Set after navigation so the hovered row is scrolled into view.
    scroll_to_cursor: bool,
    /// How many rows fit in the middle pane (for <C-d>, <C-f>, ...).
    page_rows: usize,
    /// The `z` / `Z` picker while it is open.
    finder: Option<Finder>,
    /// Enter was pressed before the walk found anything.
    finder_accept: bool,
    /// Parent and preview pane widths as fractions of the window, so they
    /// keep their proportions when the window is resized (e.g. tiled).
    pane_frac: [f32; 2],
    /// Window width the panes were last laid out for.
    layout_width: f32,
    /// Window decorations fm started with (they can't change while running).
    decorations: Option<config::Decorations>,
    /// Free space on the current folder's volume: (folder, when checked, bytes).
    free_space: Option<(PathBuf, Instant, Option<u64>)>,
    view: View,
    /// The view the config asked for, to notice when it changes.
    config_view: Option<View>,
    /// Tiles per row in the grid view (for j / k).
    grid_cols: usize,
    thumbs: crate::thumbs::Thumbs,
    /// Thumbnails for the folder shown in the big preview.
    ql_thumbs: crate::thumbs::Thumbs,
    /// How many items each folder in the current listing holds, counted
    /// in the background.
    dir_items: DirItems,
    /// Folder sizes, counted in the background.
    dir_sizes: crate::dirsize::DirSizes,
    /// The big preview's last size, kept while the next item loads.
    ql_size: Option<egui::Vec2>,
    /// `general.folder_sizes`: count them at all.
    folder_sizes: bool,
    /// The same for the other side of the split view.
    other_items: DirItems,
    /// The left pane shows Places instead of the parent folder.
    left_places: bool,
    /// A drag out to other apps is running (macOS has the mouse); where
    /// the pointer was when it started.
    dragging_out: Option<egui::Pos2>,
    /// `theme.blur`, and the radius last given to the window.
    blur: u32,
    blur_applied: Option<u32>,
    /// The left pane (Places or the parent folder) is shown. Remembered.
    sidebar: bool,
    /// The Places sidebar: (when it was read, the list).
    places: (Instant, Vec<crate::places::Place>),
    /// The row under the cursor while moving through Places (`gp`).
    places_cursor: usize,
    /// Where files can be dropped this frame: (area, folder). Later
    /// entries are on top (a folder row over its pane).
    drop_zones: std::cell::RefCell<Vec<(egui::Rect, PathBuf)>>,
    /// Re-reads the folders on screen when their files change.
    watcher: crate::watch::Watcher,
    /// When the folders were last re-read because of a change.
    last_auto_reload: std::time::Instant,
    /// Set by Q / :q, so the close that follows really quits.
    quitting: bool,
}

/// Item counts for the folders in a listing, counted on another thread so
/// a folder full of big folders doesn't freeze the window.
#[derive(Default)]
struct DirItems {
    /// The listing these counts are for: (folder, entries, hidden shown).
    key: Option<(PathBuf, usize, bool)>,
    counts: std::collections::HashMap<PathBuf, usize>,
    rx: Option<std::sync::mpsc::Receiver<(PathBuf, usize)>>,
}

impl DirItems {
    fn update(&mut self, dir: &Path, entries: &[Entry], hidden: bool, ctx: &Context) {
        let key = (dir.to_path_buf(), entries.len(), hidden);
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.counts.clear();
            let dirs: Vec<PathBuf> = entries
                .iter()
                .filter(|e| e.is_dir)
                .map(|e| e.path.clone())
                .collect();
            let (tx, rx) = std::sync::mpsc::channel();
            self.rx = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                for (i, dir) in dirs.into_iter().enumerate() {
                    let Ok(rd) = std::fs::read_dir(&dir) else {
                        continue;
                    };
                    let n = rd
                        .flatten()
                        .filter(|e| hidden || !e.file_name().to_string_lossy().starts_with('.'))
                        .count();
                    if tx.send((dir, n)).is_err() {
                        return; // the folder changed
                    }
                    if i % 32 == 31 {
                        ctx.request_repaint();
                    }
                }
                ctx.request_repaint();
            });
        }
        if let Some(rx) = &self.rx {
            self.counts.extend(rx.try_iter());
        }
    }
}

impl Gui {
    pub fn new(app: App, ctx: Context) -> Self {
        // Redraw as soon as a background preview is ready.
        let waker_ctx = ctx.clone();
        app.set_waker(move || waker_ctx.request_repaint());
        let sizes = crate::dirsize::DirSizes::new();
        let sizes_ctx = ctx.clone();
        sizes.set_waker(move || sizes_ctx.request_repaint());
        let mut gui = Self {
            app,
            mode: Mode::Normal,
            keys: KeyParser::default(),
            colors: Colors::defaults(&crate::themes::THEMES[0]),
            ratios: [1.0, 4.0, 3.0],
            config_editor: None,
            config_warnings: Vec::new(),
            config_stamp: config_stamp(),
            config_checked: Instant::now(),
            line: LineEdit::default(),
            completion: None,
            cmd_history: cmdline::History::load("cmd_history"),
            search_history: cmdline::History::load("search_history"),
            confirm_targets: Vec::new(),
            bulk: None,
            preview_texture: None,
            large_texture: None,
            loading_since: None,
            preview_offset: 0.0,
            preview_scroll_to: None,
            last_search: None,
            search_origin: 0,
            show_help: false,
            settings: None,
            overlay_scroll: 0.0,
            theme_config: ThemeConfig::default(),
            theme: &crate::themes::THEMES[0],
            scroll_to_cursor: true,
            page_rows: 20,
            finder: None,
            finder_accept: false,
            pane_frac: [1.0 / 8.0, 3.0 / 8.0],
            layout_width: 0.0,
            decorations: None,
            free_space: None,
            view: View::Columns,
            config_view: None,
            grid_cols: 1,
            thumbs: crate::thumbs::Thumbs::new(ctx.clone()),
            ql_thumbs: crate::thumbs::Thumbs::new(ctx.clone()),
            dir_items: DirItems::default(),
            dir_sizes: sizes,
            ql_size: None,
            folder_sizes: true,
            other_items: DirItems::default(),
            left_places: true,
            blur: 0,
            dragging_out: None,
            blur_applied: None,
            sidebar: !sidebar_file().is_some_and(|f| f.exists()),
            places: (Instant::now(), Vec::new()),
            places_cursor: 0,
            drop_zones: Default::default(),
            watcher: crate::watch::Watcher::new(ctx.clone()),
            last_auto_reload: std::time::Instant::now(),
            quitting: false,
        };
        let (cfg, warnings) = config::load();
        gui.apply_config(&ctx, cfg, warnings);
        // The view you last used beats the config's startup view.
        if let Some(view) = View::load() {
            gui.view = view;
        }
        gui
    }

    // ---- config ----------------------------------------------------------

    fn apply_config(&mut self, ctx: &Context, cfg: Config, mut warnings: Vec<String>) {
        let (keymap, keymap_warnings) = Keymap::from_config(&cfg.keymap, &cfg.run);
        warnings.extend(keymap_warnings);
        self.keys = KeyParser::new(keymap);

        self.blur = cfg.theme.blur.unwrap_or(0).min(64);
        self.theme_config = cfg.theme;
        self.apply_theme(ctx);
        ctx.set_zoom_factor(cfg.general.zoom.clamp(0.5, 3.0));
        if cfg.general.ratios.iter().all(|r| *r > 0.0) {
            self.ratios = cfg.general.ratios;
        }
        let sum: f32 = self.ratios.iter().sum();
        self.pane_frac = [self.ratios[0] / sum, self.ratios[2] / sum];
        self.layout_width = 0.0; // re-apply the ratios on the next frame
        let decorations = cfg.general.decorations();
        if self.decorations.is_some_and(|d| d != decorations) {
            warnings.push("hide_window_decorations changes apply after restarting fm".into());
        }
        self.decorations.get_or_insert(decorations);
        let view = View::named(&cfg.general.view).unwrap_or(View::Columns);
        if self.config_view != Some(view) {
            self.config_view = Some(view);
            self.view = view;
        }
        self.left_places = cfg.general.left_pane != "parent";
        self.app.openers = crate::opener::Openers::from_config(&cfg.open)
            .0
            .with_defaults();
        self.config_editor = cfg.general.editor.filter(|e| !e.trim().is_empty());
        self.app.set_show_hidden(cfg.general.show_hidden);
        self.folder_sizes = cfg.general.folder_sizes;

        if let Some(first) = warnings.first() {
            let more = if warnings.len() > 1 {
                format!(" (+{} more, see ?)", warnings.len() - 1)
            } else {
                String::new()
            };
            self.app.error = Some(format!("config: {first}{more}"));
        }
        self.config_warnings = warnings;
    }

    /// Set the colors from `[theme]`, for the system's current mode.
    fn apply_theme(&mut self, ctx: &Context) {
        let t = &self.theme_config;
        self.theme = t.preset(system_dark(ctx));
        self.colors = Colors::from_config(t, self.theme);
        // egui keeps a style for each of its two modes; fm's colors go in
        // both, so it doesn't matter which one egui thinks is on.
        let visuals = self.colors.palette.visuals();
        ctx.set_visuals_of(egui::Theme::Dark, visuals.clone());
        ctx.set_visuals_of(egui::Theme::Light, visuals);
        // egui passes this on to the window: traffic lights and system UI
        // follow fm's theme. Outside macOS a window with a fixed theme no
        // longer hears about system changes, so there it stays on "system".
        ctx.set_theme(if t.follows_system() && !cfg!(target_os = "macos") {
            egui::ThemePreference::System
        } else if self.colors.palette.dark {
            egui::ThemePreference::Dark
        } else {
            egui::ThemePreference::Light
        });
        let syntax = t.syntax.as_deref().unwrap_or(self.theme.syntax);
        self.app.set_syntax_theme(syntax);
    }

    /// `theme.mode = "system"`: switch themes when the system does.
    fn follow_system_theme(&mut self, ctx: &Context) {
        if self.theme_config.follows_system()
            && self.theme_config.preset(system_dark(ctx)).name != self.theme.name
        {
            self.apply_theme(ctx);
            ctx.request_repaint(); // this frame began with the old style
        }
    }

    /// Re-read the config file and apply it.
    fn reload_config(&mut self, ctx: &Context) {
        self.config_stamp = config_stamp();
        let (cfg, warnings) = config::load();
        let ok = warnings.is_empty();
        self.apply_config(ctx, cfg, warnings);
        if ok {
            self.app.error = None;
            self.app.message = Some(format!("Config reloaded from {}", tilde(&config::path())));
        }
    }

    /// Reload the config if the file changed (checked at most once a second).
    fn watch_config(&mut self, ctx: &Context) {
        if self.config_checked.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.config_checked = Instant::now();
        if config_stamp() != self.config_stamp {
            self.reload_config(ctx);
            if let Some(s) = &mut self.settings {
                s.reload();
            }
        }
    }

    /// `:config`: open the config file, creating a commented template first.
    fn open_config(&mut self) {
        let path = config::path();
        if !path.exists() {
            let created = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| std::fs::write(&path, config::template()));
            if let Err(e) = created {
                self.app.error = Some(format!("cannot create {}: {e}", path.display()));
                return;
            }
            self.config_stamp = config_stamp();
        }
        let editor = self.editor();
        self.app.edit_file(&path, editor.as_deref());
        self.app.message = Some(format!(
            "Editing {}; changes apply when you save",
            tilde(&path)
        ));
    }

    /// `⌘,` / `:settings` / the gear: the Settings window.
    fn open_settings(&mut self) {
        if self.settings.is_none() {
            self.show_help = false;
            self.settings = Some(crate::settings::Settings::open());
        }
    }

    fn close_settings(&mut self, ctx: &Context) {
        self.settings = None;
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }

    fn settings_window(&mut self, ctx: &Context) {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            if self.settings.is_some() {
                self.close_settings(ctx);
            } else {
                self.open_settings();
            }
        }
        let Some(settings) = &mut self.settings else {
            return;
        };
        let d = Colors::defaults(self.theme);
        let defaults = crate::settings::ColorDefaults {
            accents: [d.dir, d.link, d.mark, d.yank, d.cut],
            icons: d.icons,
        };
        settings.scroll = std::mem::take(&mut self.overlay_scroll);
        let out = settings.show(
            ctx,
            &defaults,
            &self.config_warnings,
            self.colors.mark,
            self.colors.cut,
        );
        if out.saved {
            self.reload_config(ctx);
            self.app.message = Some("Settings saved".into());
        }
        match out.event {
            Some(crate::settings::Event::Close) => self.close_settings(ctx),
            Some(crate::settings::Event::EditFile) => {
                self.close_settings(ctx);
                self.open_config();
            }
            None => {}
        }
    }

    /// FM_EDITOR, else `general.editor` from the config.
    fn editor(&self) -> Option<String> {
        std::env::var("FM_EDITOR")
            .ok()
            .filter(|e| !e.trim().is_empty())
            .or_else(|| self.config_editor.clone())
    }

    // ---- keyboard ------------------------------------------------------

    fn handle_keys(&mut self, ctx: &Context) {
        // Debug builds: `FM_KEYS="zmain"` types keys once at startup, for
        // scripted screenshots.
        #[cfg(debug_assertions)]
        if let Some(keys) = std::env::var("FM_KEYS")
            .ok()
            .filter(|_| ctx.cumulative_frame_nr() == 2)
        {
            for token in crate::keymap::parse_seq(&keys) {
                self.on_token(ctx, &token);
            }
        }
        let events = ctx.input(|i| i.events.clone());
        for key in key_tokens(&events, non_latin_input) {
            // Names and searches get what was typed, shortcuts the key.
            let typing = self.mode.is_prompt() || self.mode == Mode::Finder;
            let token = if typing {
                key.typed
            } else {
                key.shortcut(|t| self.keys.keymap().uses(t))
            };
            if let Some(token) = token {
                self.on_token(ctx, &token);
            }
        }
    }

    fn on_token(&mut self, ctx: &Context, token: &str) {
        if self.settings.is_some() {
            // Keys go to the window's fields; Esc outside a field closes it.
            let typing = ctx.memory(|m| m.focused().is_some());
            if token == "<Esc>" && !typing {
                self.close_settings(ctx);
            } else if let (false, Some(dy)) = (typing, scroll_key(token, ctx)) {
                self.overlay_scroll += dy;
            }
            return;
        }
        if self.show_help {
            if matches!(token, "<Esc>" | "?" | "q") {
                self.show_help = false;
            } else if let Some(dy) = scroll_key(token, ctx) {
                self.overlay_scroll += dy;
            }
            return;
        }
        match self.mode {
            m if m.is_prompt() => self.on_line_input(ctx, token),
            Mode::Confirm(kind) => self.on_confirm(kind, token),
            Mode::Finder => self.on_finder_key(token),
            Mode::Mark { set } => self.on_mark_key(set, token),
            Mode::QuickLook => self.on_quick_look_key(ctx, token),
            Mode::Places => self.on_places_key(token),
            // The text box gets the keys itself; we only watch for apply/cancel.
            Mode::BulkRename => match token {
                "<Esc>" => self.finish_bulk(false),
                "<C-s>" | "<D-s>" => self.finish_bulk(true),
                _ => {}
            },
            _ => {
                if !self.keys.has_pending_keys() {
                    // like vim, a new command clears the previous message
                    self.app.error = None;
                    self.app.message = None;
                }
                // In the grid, h / l (and the arrows) move sideways;
                // <BS> and <CR> still go up and into folders.
                if self.view == View::Grid && !self.keys.has_pending_keys() {
                    let side = match token {
                        "h" | "<Left>" => Some(-1),
                        "l" | "<Right>" => Some(1),
                        _ => None,
                    };
                    if let Some(d) = side {
                        self.app.move_cursor(d);
                        self.scroll_to_cursor = true;
                        return;
                    }
                }
                if let Feed::Matched(action, count) = self.keys.feed(token) {
                    self.run(ctx, action, count);
                }
            }
        }
    }

    fn run(&mut self, ctx: &Context, action: Action, count: Option<usize>) {
        let n = count.unwrap_or(1);
        let step = n as isize;
        let half = (self.page_rows / 2).max(1) as isize;
        let page = self.page_rows.max(1) as isize;
        let last = self.app.entries.len().saturating_sub(1);
        let cwd_before = self.app.cwd.clone();
        let tab_before = self.app.active_tab;

        // In visual mode, file operations act on the visual range.
        if let Mode::Visual { anchor } = self.mode {
            if matches!(
                action,
                Action::Yank
                    | Action::Cut
                    | Action::Trash
                    | Action::Delete
                    | Action::Rename
                    | Action::Run(_)
            ) {
                self.app.mark_range(anchor, self.app.cursor);
                self.mode = Mode::Normal;
            }
        }
        // In the grid, j / k move a whole row.
        let row = if self.view == View::Grid {
            self.grid_cols.max(1) as isize
        } else {
            1
        };
        if action == Action::EditPath {
            self.start_goto();
            return;
        }
        if action == Action::CycleView {
            self.set_view(self.view.next());
            self.app.message = Some(format!("View: {}", self.view.name()));
            return;
        }
        let app = &mut self.app;

        match action {
            Action::Down => app.move_cursor(step * row),
            Action::Up => app.move_cursor(-step * row),
            Action::Leave => (0..n).for_each(|_| app.leave()),
            Action::Enter => app.enter(),
            Action::Top => app.select(count.map_or(0, |c| c.saturating_sub(1).min(last))),
            Action::Bottom => app.select(count.map_or(last, |c| c.saturating_sub(1).min(last))),
            Action::HalfPageDown => app.move_cursor(half * step),
            Action::HalfPageUp => app.move_cursor(-half * step),
            Action::PageDown => app.move_cursor(page * step),
            Action::PageUp => app.move_cursor(-page * step),
            Action::Back => (0..n).for_each(|_| app.back()),
            Action::Forward => (0..n).for_each(|_| app.forward()),
            Action::GoHome => app.cd_checked(home()),
            Action::GoDownloads => app.cd_checked(home().join("Downloads")),
            Action::GoDesktop => app.cd_checked(home().join("Desktop")),
            Action::GoRoot => app.cd_checked(PathBuf::from("/")),
            Action::ToggleMark => {
                for _ in 0..n {
                    app.toggle_mark();
                    app.move_cursor(1);
                }
            }
            Action::VisualMode => match self.mode {
                Mode::Visual { anchor } => {
                    app.mark_range(anchor, app.cursor);
                    self.mode = Mode::Normal;
                }
                _ => self.mode = Mode::Visual { anchor: app.cursor },
            },
            Action::SelectAll => app.mark_all(),
            Action::Escape => match self.mode {
                Mode::Visual { .. } => self.mode = Mode::Normal,
                _ => app.clear_marks(),
            },
            Action::Search => {
                self.search_origin = app.cursor;
                self.line.clear();
                self.mode = Mode::Search;
            }
            Action::SearchNext | Action::SearchPrev => {
                let forward = action == Action::SearchNext;
                match self.last_search.clone() {
                    None => app.error = Some("no previous search".into()),
                    Some(q) => {
                        for _ in 0..n {
                            let len = app.entries.len().max(1);
                            let start = if forward {
                                app.cursor + 1
                            } else {
                                app.cursor + len - 1
                            };
                            match app.find(&q, start, forward) {
                                Some(i) => app.select(i),
                                None => {
                                    app.error = Some(format!("pattern not found: {q}"));
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            Action::Command => {
                self.line.clear();
                self.mode = Mode::Command;
            }
            Action::Yank => app.yank(false),
            Action::Cut => app.yank(true),
            Action::Paste => app.paste(false),
            Action::PasteOverwrite => app.paste(true),
            Action::ClearClipboard => {
                if app.clipboard.take().is_some() {
                    app.message = Some("Clipboard cleared".into());
                }
            }
            Action::Trash | Action::Delete => {
                self.confirm_targets = app.targets();
                if !self.confirm_targets.is_empty() {
                    let kind = if action == Action::Trash {
                        Confirm::Trash
                    } else {
                        Confirm::Delete
                    };
                    self.mode = Mode::Confirm(kind);
                }
            }
            Action::Create => {
                self.line.clear();
                self.mode = Mode::Create;
            }
            Action::Rename if !app.marks.is_empty() => self.start_bulk_rename(),
            Action::Rename => {
                if let Some(e) = app.hovered() {
                    // Like yazi: cursor before the extension, ready to type.
                    let name = e.name.clone();
                    let stem_len = match name.rfind('.') {
                        Some(i) if i > 0 && !e.is_dir => name[..i].chars().count(),
                        _ => name.chars().count(),
                    };
                    self.line.set(&name, stem_len);
                    self.mode = Mode::Rename;
                }
            }
            Action::NewTab => app.new_tab(app.cwd.clone()),
            Action::NextTab => match count {
                Some(n) => app.switch_tab(n.saturating_sub(1)),
                None => app.switch_tab((app.active_tab + 1) % app.tab_count()),
            },
            Action::PrevTab => {
                let len = app.tab_count();
                app.switch_tab((app.active_tab + len - step as usize % len) % len);
            }
            Action::CloseTab => {
                if !app.close_tab() {
                    app.message = Some("Last tab: q closes the window, Q quits".into());
                }
            }
            Action::PreviewDown => {
                self.preview_scroll_to = Some(self.preview_offset + PREVIEW_STEP * n as f32);
            }
            Action::PreviewUp => {
                self.preview_scroll_to =
                    Some((self.preview_offset - PREVIEW_STEP * n as f32).max(0.0));
            }
            Action::ToggleHidden => app.toggle_hidden(),
            Action::ToggleSidebar => self.toggle_sidebar(),
            Action::Reload => {
                self.dir_sizes.clear();
                app.reload();
            }
            Action::Help => self.show_help = true,
            Action::Hide => self.close_window(ctx),
            Action::Quit => self.quit(ctx),
            Action::Places => {
                if !self.sidebar {
                    self.toggle_sidebar();
                }
                self.refresh_places(true);
                let list = &self.places.1;
                self.places_cursor = crate::places::current(list, &self.app.cwd).unwrap_or(0);
                self.mode = Mode::Places;
            }
            Action::SetMark => self.mode = Mode::Mark { set: true },
            Action::GoToMark => self.mode = Mode::Mark { set: false },
            Action::CancelTasks => app.cancel_tasks(),
            Action::Undo => (0..n).for_each(|_| app.undo()),
            Action::Redo => (0..n).for_each(|_| app.redo()),
            Action::Extract => app.extract(),
            Action::SetWallpaper => app.set_wallpaper(),
            Action::Compress => app.compress(),
            Action::CycleView => {} // handled above
            Action::SwitchSide => {
                if self.view == View::Split {
                    app.switch_side();
                    self.scroll_to_cursor = true;
                } else {
                    app.message =
                        Some("w switches sides in the split view (\\ or :view split)".into());
                }
            }
            Action::SendToOther { cut } => {
                if self.view == View::Split {
                    app.send_to_other(cut);
                } else {
                    app.error = Some("C / M copy or move to the other side of the split view (\\ or :view split)".into());
                }
            }
            Action::EditPath => {} // handled above
            Action::Sort(by) => app.sort_by(by),
            Action::SortReverse => app.sort_by(app.sort().by),
            Action::QuickLook => {
                if app.hovered().is_some() {
                    self.mode = Mode::QuickLook;
                }
            }
            Action::Find => {
                let title = format!("Find in {}", tilde(&app.cwd));
                let finder = Finder::files(title, app.cwd.clone(), app.show_hidden);
                self.open_finder(finder);
            }
            Action::Jump => {
                let items: Vec<finder::Item> = app
                    .jumps
                    .ranked()
                    .into_iter()
                    .filter(|p| *p != app.cwd)
                    .map(|p| finder::Item {
                        text: tilde(&p),
                        path: p,
                        is_dir: true,
                    })
                    .collect();
                if items.is_empty() {
                    app.message = Some("no visited folders yet".into());
                } else {
                    self.open_finder(Finder::list("Jump to folder".into(), items));
                }
            }
            Action::Run(i) => {
                if let Some(run) = self.keys.keymap().runs.get(i) {
                    app.run_shell(run.cmd.clone(), run.desc.clone());
                }
            }
        }

        // A visual range only makes sense inside the folder it started in.
        let moved = self.app.cwd != cwd_before || self.app.active_tab != tab_before;
        if moved && matches!(self.mode, Mode::Visual { .. }) {
            self.mode = Mode::Normal;
        }
        self.scroll_to_cursor = true;
    }

    /// Keys while typing in a prompt (search, command, rename, create).
    fn on_line_input(&mut self, ctx: &Context, token: &str) {
        match token {
            "<Esc>" => return self.cancel_line(),
            // Backspace on an empty search/command line leaves it, like vim.
            "<BS>" if self.line.is_empty() && matches!(self.mode, Mode::Search | Mode::Command) => {
                return self.cancel_line();
            }
            "<CR>" => return self.submit_line(ctx),
            "<Tab>" if self.mode == Mode::GoTo => return self.complete_path(),
            "<Tab>" | "<S-Tab>" if self.mode == Mode::Command => {
                return self.tab_complete(if token == "<Tab>" { 1 } else { -1 });
            }
            "<Up>" | "<C-p>" | "<Down>" | "<C-n>"
                if matches!(self.mode, Mode::Command | Mode::Search) =>
            {
                let history = if self.mode == Mode::Command {
                    &mut self.cmd_history
                } else {
                    &mut self.search_history
                };
                let recalled = if matches!(token, "<Up>" | "<C-p>") {
                    history.older(self.line.text())
                } else {
                    history.newer()
                };
                if let Some(text) = recalled {
                    let n = text.chars().count();
                    self.line.set(&text, n);
                }
                self.completion = None;
            }
            t => {
                self.line.handle(t);
                self.cmd_history.reset();
                self.search_history.reset();
                if self.mode == Mode::GoTo {
                    self.app.message = None; // old completion matches
                }
                if self.mode == Mode::Command {
                    self.update_completion(false);
                }
            }
        }
        // Incremental search: jump to the first match as you type.
        if self.mode == Mode::Search {
            let target = self.app.find(self.line.text(), self.search_origin, true);
            self.app.select(target.unwrap_or(self.search_origin));
            self.scroll_to_cursor = true;
        }
    }

    /// What can complete the `:` line now (shown as you type).
    fn update_completion(&mut self, forced: bool) {
        self.completion = cmdline::complete(
            self.line.text(),
            &self.app.cwd,
            self.app.show_hidden,
            forced,
        );
    }

    /// Tab / Shift-Tab on the `:` line: put the next match in the line. A
    /// single match is taken at once, and a folder then lists what's in it.
    fn tab_complete(&mut self, step: isize) {
        if self.completion.is_none() {
            self.update_completion(true);
        }
        let Some(c) = &mut self.completion else {
            return;
        };
        let single = c.items.len() == 1;
        if let Some(text) = c.step(self.line.text(), step) {
            let n = text.chars().count();
            self.line.set(&text, n);
        }
        if single {
            self.update_completion(false);
        }
    }

    /// Start typing a path in the path bar, beginning with the current one.
    fn start_goto(&mut self) {
        let mut text = tilde(&self.app.cwd);
        if !text.ends_with('/') {
            text.push('/');
        }
        let n = text.chars().count();
        self.line.set(&text, n);
        self.mode = Mode::GoTo;
    }

    /// Go to a typed path: a folder opens, a file is shown in its folder.
    fn go_to(&mut self, text: &str) {
        let target = self.expand_path(text);
        let target = target.canonicalize().unwrap_or(target);
        if target.is_dir() {
            self.app.cd_checked(target);
        } else if target.exists() {
            self.app.reveal(&target);
        } else {
            self.app.error = Some(format!("no such file or folder: {text}"));
        }
    }

    /// Tab in the path bar: complete the last part of the path to a folder
    /// name (as far as all the matches agree).
    fn complete_path(&mut self) {
        let text = self.line.text().to_string();
        let (dir_part, prefix) = match text.rfind('/') {
            Some(i) => (&text[..=i], &text[i + 1..]),
            None => ("", text.as_str()),
        };
        let dir = if dir_part.is_empty() {
            self.app.cwd.clone()
        } else {
            self.expand_path(dir_part)
        };
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return;
        };
        let lower = prefix.to_lowercase();
        let show_hidden = self.app.show_hidden || prefix.starts_with('.');
        // Folders end in `/`, so the next Tab goes on into them.
        let mut names: Vec<String> = rd
            .flatten()
            .map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if e.path().is_dir() {
                    format!("{name}/")
                } else {
                    name
                }
            })
            .filter(|n| {
                n.to_lowercase().starts_with(&lower) && (show_hidden || !n.starts_with('.'))
            })
            .collect();
        names.sort();
        let completed = match names.as_slice() {
            [] => return,
            [one] => one.clone(),
            many => {
                // The longest start they all share (keeping the typed case
                // when they differ only in case).
                let first: Vec<char> = many[0].chars().collect();
                let mut len = first.len();
                for n in &many[1..] {
                    len = len.min(n.chars().zip(&first).take_while(|(a, b)| a == *b).count());
                }
                let common: String = first[..len].iter().collect();
                if common.chars().count() <= prefix.chars().count() {
                    let shown: Vec<&str> = many.iter().take(8).map(String::as_str).collect();
                    let more = if many.len() > 8 { " …" } else { "" };
                    self.app.message = Some(format!("{}{more}", shown.join("  ")));
                    return;
                }
                common
            }
        };
        let new = format!("{dir_part}{completed}");
        let n = new.chars().count();
        self.line.set(&new, n);
        self.app.message = None;
    }

    fn submit_line(&mut self, ctx: &Context) {
        let text = self.line.take();
        let mode = std::mem::replace(&mut self.mode, Mode::Normal);
        self.completion = None;
        match mode {
            Mode::Command => self.cmd_history.push(&text),
            Mode::Search => self.search_history.push(&text),
            _ => {}
        }
        match mode {
            Mode::Search if !text.is_empty() => {
                if self.app.find(&text, self.search_origin, true).is_none() {
                    self.app.error = Some(format!("pattern not found: {text}"));
                }
                self.last_search = Some(text);
            }
            Mode::Command => self.exec_command(ctx, text.trim()),
            Mode::Rename => self.app.rename(&text),
            Mode::Create if !text.trim().is_empty() => self.app.create(&text),
            Mode::GoTo if !text.trim().is_empty() => self.go_to(text.trim()),
            _ => {}
        }
        self.scroll_to_cursor = true;
    }

    // ---- bookmarks -------------------------------------------------------

    /// The key after `m` or `'`.
    fn on_mark_key(&mut self, set: bool, token: &str) {
        self.mode = Mode::Normal;
        let mut chars = token.chars();
        match (chars.next(), chars.next()) {
            _ if token == "<Esc>" => {}
            (Some('\''), None) if !set => self.app.back(), // '' jumps back, like vim
            (Some(c), None) if set => self.app.set_bookmark(c),
            (Some(c), None) => self.app.goto_bookmark(c),
            _ => self.app.error = Some(format!("not a bookmark key: {token}")),
        }
        self.scroll_to_cursor = true;
    }

    /// While waiting for the key, list the bookmarks (like which-key).
    /// Keys while the big preview is open: moving keeps it open (showing
    /// the next file), Space / Esc / q close it, any other command closes
    /// it and runs.
    fn on_quick_look_key(&mut self, ctx: &Context, token: &str) {
        if matches!(token, "<Esc>" | "q") {
            self.mode = Mode::Normal;
            return;
        }
        if let Feed::Matched(action, count) = self.keys.feed(token) {
            match action {
                Action::QuickLook => self.mode = Mode::Normal,
                Action::Down
                | Action::Up
                | Action::Top
                | Action::Bottom
                | Action::HalfPageDown
                | Action::HalfPageUp
                | Action::PageDown
                | Action::PageUp
                | Action::PreviewDown
                | Action::PreviewUp
                | Action::ToggleMark => self.run(ctx, action, count),
                _ => {
                    self.mode = Mode::Normal;
                    self.run(ctx, action, count);
                }
            }
        }
    }

    /// The big preview: most of the window, over a dimmed background. A
    /// header with the name and a close button, the preview in the middle,
    /// the details card beside it (below it in a narrow window), and the
    /// keys at the bottom.
    fn quick_look(&mut self, ctx: &Context) -> Option<Click> {
        if self.mode != Mode::QuickLook {
            self.large_texture = None; // free the GPU memory
            return None;
        }
        let Some((name, kind)) = self
            .app
            .hovered()
            .map(|e| (e.name.clone(), Kind::of(&e.name, e.is_dir)))
        else {
            self.mode = Mode::Normal;
            return None;
        };
        self.app.want_large_preview();
        let p = self.colors.palette;
        let screen = ctx.content_rect();
        let dim = Color32::from_black_alpha(if p.dark { 170 } else { 110 });
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("quick_look_dim"),
        ))
        .rect_filled(screen, 0.0, dim);
        let preview = self.app.preview.clone();
        let max = egui::vec2(
            (screen.width() - 48.0).max(300.0),
            (screen.height() - 48.0).max(200.0),
        );
        // As big as what it shows (keeping the last size while loading).
        let size = match quick_look_size(&preview, max) {
            Some(s) => {
                self.ql_size = Some(s);
                s
            }
            None => self.ql_size.unwrap_or(max * 0.7),
        };
        let mut click = None;
        let mut close = false;
        egui::Area::new(egui::Id::unique("quick_look"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.center() - size / 2.0)
            .show(ctx, |ui| {
                egui::Frame::window(ui.style())
                    .inner_margin(0)
                    .show(ui, |ui| {
                        ui.set_min_size(size);
                        ui.set_max_size(size);
                        // Header: icon, name, close button.
                        egui::Panel::top("ql_header")
                            .resizable(false)
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(18, 12)))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (icon, _) = ui.allocate_exact_size(
                                        egui::vec2(18.0, 18.0),
                                        Sense::hover(),
                                    );
                                    style::paint_icon(
                                        ui.painter(),
                                        icon,
                                        kind,
                                        self.colors.icon(kind),
                                    );
                                    ui.add_space(4.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&name).strong().size(16.0).color(p.text),
                                        )
                                        .truncate(),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            // A drawn ×: the default font has no glyph for it.
                                            let (rect, x) = ui.allocate_exact_size(
                                                egui::vec2(26.0, 26.0),
                                                Sense::click(),
                                            );
                                            if x.hovered() {
                                                ui.painter().rect_filled(rect, 7.0, p.hover);
                                            }
                                            let c = rect.center();
                                            let d = 5.0;
                                            let stroke = egui::Stroke::new(
                                                1.6,
                                                if x.hovered() { p.text } else { p.weak },
                                            );
                                            ui.painter().line_segment(
                                                [c + egui::vec2(-d, -d), c + egui::vec2(d, d)],
                                                stroke,
                                            );
                                            ui.painter().line_segment(
                                                [c + egui::vec2(-d, d), c + egui::vec2(d, -d)],
                                                stroke,
                                            );
                                            close |=
                                                x.on_hover_text("Close (Space / Esc)").clicked();
                                        },
                                    );
                                });
                            });
                        // Footer: the keys that work here.
                        egui::Panel::bottom("ql_footer")
                            .resizable(false)
                            .show_separator_line(false)
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(18, 10)))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let hints = [
                                        ("j k", "next / previous"),
                                        ("J K", "scroll"),
                                        ("Space  Esc", "close"),
                                    ];
                                    let total: f32 = 330.0;
                                    ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                                    for (keys, what) in hints {
                                        key_chip(ui, keys, &p);
                                        ui.label(RichText::new(what).color(p.weak).size(12.0));
                                        ui.add_space(14.0);
                                    }
                                });
                            });
                        // Details beside the preview, or below it when narrow.
                        let wide = size.x >= QL_SIDE + 300.0;
                        let details = if wide {
                            egui::Panel::right("ql_details").exact_size(QL_SIDE)
                        } else {
                            egui::Panel::bottom("ql_details_below")
                        };
                        details
                            .resizable(false)
                            .show_separator_line(false)
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                                left: 0,
                                right: 18,
                                top: 16,
                                bottom: 16,
                            }))
                            .show(ui, |ui| self.details_card(ui, &preview));
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin::same(20)))
                            .show(ui, |ui| {
                                click = self.preview_body(ui, &preview, "quick_look", true, true);
                            });
                    });
            });
        if click.is_some() || close {
            self.mode = Mode::Normal;
        }
        click
    }

    fn marks_popup(&self, ctx: &Context) {
        let Mode::Mark { set } = self.mode else {
            return;
        };
        egui::Area::new(egui::Id::unique("marks"))
            .anchor(Align2::RIGHT_BOTTOM, [-12.0, -36.0])
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let title = if set {
                        "Set bookmark (existing ones are replaced)"
                    } else {
                        "Go to bookmark"
                    };
                    ui.label(RichText::new(title).strong());
                    if self.app.bookmarks.is_empty() {
                        ui.label(
                            RichText::new("no bookmarks yet: m then a letter sets one").weak(),
                        );
                    }
                    egui::Grid::new("marks_grid")
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            if !set {
                                ui.label(
                                    RichText::new("'")
                                        .monospace()
                                        .strong()
                                        .color(self.colors.mark),
                                );
                                ui.label(RichText::new("back to previous folder").weak());
                                ui.end_row();
                            }
                            for (c, mark) in self.app.bookmarks.iter() {
                                ui.label(
                                    RichText::new(c.to_string())
                                        .monospace()
                                        .strong()
                                        .color(self.colors.mark),
                                );
                                let name = mark
                                    .hovered
                                    .as_ref()
                                    .and_then(|h| h.file_name())
                                    .map(|n| n.to_string_lossy());
                                let mut text = tilde(&mark.dir);
                                if let Some(n) = name {
                                    text.push_str(&format!("  ›  {n}"));
                                }
                                let color = if mark.dir.is_dir() {
                                    self.colors.dir
                                } else {
                                    ui.visuals().weak_text_color()
                                };
                                ui.label(RichText::new(text).monospace().color(color));
                                ui.end_row();
                            }
                        });
                });
            });
    }

    // ---- fuzzy finder ----------------------------------------------------

    fn open_finder(&mut self, finder: Finder) {
        self.finder = Some(finder);
        self.line.clear();
        self.mode = Mode::Finder;
    }

    fn close_finder(&mut self) {
        self.finder_accept = false;
        self.finder = None; // dropping it stops the walk
        self.line.clear();
        self.mode = Mode::Normal;
    }

    fn on_finder_key(&mut self, token: &str) {
        let Some(f) = &mut self.finder else {
            return self.close_finder();
        };
        match token {
            "<Esc>" | "<C-c>" => return self.close_finder(),
            "<Down>" | "<C-n>" | "<C-j>" | "<Tab>" => f.move_selection(1),
            "<Up>" | "<C-p>" | "<C-k>" | "<S-Tab>" => f.move_selection(-1),
            "<PageDown>" | "<C-d>" => f.move_selection(FINDER_ROWS as isize / 2),
            "<PageUp>" | "<C-u>" => f.move_selection(-(FINDER_ROWS as isize / 2)),
            "<CR>" => {
                if f.is_loading() && f.matches().is_empty() {
                    // Typed faster than the walk: go as soon as it finishes.
                    self.finder_accept = true;
                    return;
                }
                self.accept_finder();
                return;
            }
            t => {
                self.finder_accept = false;
                if self.line.handle(t) {
                    f.set_query(self.line.text());
                }
            }
        }
        f.scroll_into_view(FINDER_ROWS);
    }

    fn accept_finder(&mut self) {
        let Some(f) = &mut self.finder else { return };
        let target = f.selected_item().map(|i| (i.path.clone(), i.is_dir));
        self.close_finder();
        match target {
            Some((path, true)) => self.app.cd_checked(path),
            Some((path, false)) => self.app.reveal(&path),
            None => self.app.message = Some("no match".into()),
        }
        self.scroll_to_cursor = true;
    }

    /// Centered popup near the top: query line, then the best matches with
    /// the matched characters highlighted.
    fn finder_popup(&mut self, ctx: &Context) {
        let Some(f) = &mut self.finder else { return };
        let width = (ctx.content_rect().width() - 80.0).clamp(300.0, 760.0);
        let accent = self.colors.mark;
        let dir_color = self.colors.dir;
        let (before, after) = self.line.split();
        let input = format!("> {before}▏{after}");
        egui::Area::new(egui::Id::unique("finder"))
            .anchor(Align2::CENTER_TOP, [0.0, 60.0])
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&f.title).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let total = f.total();
                            let shown = f.matches().len();
                            let more = if f.truncated() { "+" } else { "" };
                            ui.label(
                                RichText::new(format!("{shown}/{total}{more}"))
                                    .monospace()
                                    .weak(),
                            );
                            if f.is_loading() {
                                ui.spinner();
                            }
                        });
                    });
                    ui.label(RichText::new(input).monospace().size(15.0));
                    ui.separator();
                    let top = f.top;
                    let rows: Vec<usize> = f
                        .matches()
                        .iter()
                        .skip(top)
                        .take(FINDER_ROWS)
                        .map(|&(_, i)| i)
                        .collect();
                    if rows.is_empty() {
                        let text = if f.is_loading() {
                            "searching…"
                        } else {
                            "no matches"
                        };
                        ui.label(RichText::new(text).weak());
                    }
                    for (row, i) in rows.into_iter().enumerate() {
                        let selected = f.top + row == f.selected;
                        let hl: HashSet<u32> = f.highlights(i).into_iter().collect();
                        let item = f.item(i);
                        let base = if item.is_dir {
                            dir_color
                        } else {
                            ui.visuals().text_color()
                        };
                        let mut job = egui::text::LayoutJob::default();
                        let font = FontId::monospace(14.0);
                        for (ci, ch) in item.text.chars().enumerate() {
                            let matched = hl.contains(&(ci as u32));
                            let format = egui::TextFormat {
                                font_id: font.clone(),
                                color: if matched { accent } else { base },
                                underline: if matched {
                                    egui::Stroke::new(1.0, accent)
                                } else {
                                    egui::Stroke::NONE
                                },
                                ..Default::default()
                            };
                            job.append(ch.encode_utf8(&mut [0; 4]), 0.0, format);
                        }
                        job.wrap.max_rows = 1;
                        job.wrap.break_anywhere = true;
                        job.wrap.max_width = width - 12.0;
                        let fill = if selected {
                            ui.visuals().selection.bg_fill
                        } else {
                            Color32::TRANSPARENT
                        };
                        egui::Frame::new()
                            .fill(fill)
                            .inner_margin(egui::Margin::symmetric(4, 1))
                            .show(ui, |ui| {
                                ui.set_width(width - 8.0);
                                ui.label(job);
                            });
                    }
                });
            });
    }

    /// `y` confirms a pending trash / delete; any other key cancels.
    fn on_confirm(&mut self, kind: Confirm, token: &str) {
        let targets = std::mem::take(&mut self.confirm_targets);
        self.mode = Mode::Normal;
        if matches!(token, "y" | "Y") {
            match kind {
                Confirm::Trash => self.app.trash(targets),
                Confirm::Delete => self.app.delete(targets),
            }
        } else {
            self.app.message = Some("Cancelled".into());
        }
    }

    /// `r` with marked files: edit all their names at once. Uses the
    /// configured editor (FM_EDITOR or `general.editor`), else a built-in one.
    fn start_bulk_rename(&mut self) {
        let old = self.app.targets();
        let text = old
            .iter()
            .map(|p| crate::ops::display_rel(p, &self.app.cwd))
            .collect::<Vec<_>>()
            .join("\n");
        match self.editor() {
            Some(editor) => self.app.bulk_rename_external(old, text, editor),
            None => {
                self.bulk = Some(BulkEdit {
                    old,
                    original: text.clone(),
                    text,
                    focus: true,
                });
                self.mode = Mode::BulkRename;
            }
        }
    }

    fn finish_bulk(&mut self, apply: bool) {
        self.mode = Mode::Normal;
        if let Some(bulk) = self.bulk.take() {
            if apply {
                self.app.bulk_rename(&bulk.old, &bulk.text);
                self.scroll_to_cursor = true;
            } else {
                self.app.message = Some("Bulk rename cancelled".into());
            }
        }
    }

    fn cancel_line(&mut self) {
        if self.mode == Mode::Search {
            self.app.select(self.search_origin);
            self.scroll_to_cursor = true;
        }
        self.line.clear();
        self.completion = None;
        self.cmd_history.reset();
        self.search_history.reset();
        self.mode = Mode::Normal;
    }

    fn exec_command(&mut self, ctx: &Context, line: &str) {
        let (cmd, arg) = line
            .split_once(' ')
            .map_or((line, ""), |(c, a)| (c, a.trim()));
        match cmd {
            "" => {}
            "q" | "quit" | "qa" | "qall" => self.quit(ctx),
            "cd" => {
                let target = if arg.is_empty() {
                    home()
                } else {
                    self.expand_path(arg)
                };
                let target = target.canonicalize().unwrap_or(target);
                if target.is_file() {
                    self.app.reveal(&target); // its folder, with the file selected
                } else {
                    self.app.cd_checked(target);
                }
            }
            "open" | "e" | "edit" => {
                if arg.is_empty() {
                    self.app.enter();
                } else {
                    let target = self.expand_path(arg);
                    let target = target.canonicalize().unwrap_or(target);
                    if target.exists() {
                        let is_dir = target.is_dir();
                        self.app.open_path(target, is_dir);
                    } else {
                        self.app.error = Some(format!("no such file or folder: {arg}"));
                    }
                }
            }
            "hidden" => self.app.toggle_hidden(),
            "tabnew" | "tabe" => {
                let dir = if arg.is_empty() {
                    self.app.cwd.clone()
                } else {
                    self.expand_path(arg)
                };
                let dir = dir.canonicalize().unwrap_or(dir);
                if dir.is_dir() {
                    self.app.new_tab(dir);
                } else {
                    self.app.error = Some(format!("not a folder: {}", dir.display()));
                }
            }
            "tabclose" | "tabc" => {
                if !self.app.close_tab() {
                    self.app.message = Some("Last tab: use :q to quit".into());
                }
            }
            "help" | "h" => self.show_help = true,
            "marks" => self.mode = Mode::Mark { set: false },
            "delmarks!" | "delm!" => {
                let all: Vec<char> = self.app.bookmarks.iter().map(|(c, _)| c).collect();
                self.app.delete_bookmarks(&all);
            }
            "delmarks" | "delm" => {
                let keys: Vec<char> = arg.chars().filter(|c| !c.is_whitespace()).collect();
                if keys.is_empty() {
                    self.app.error =
                        Some("usage: :delmarks a b c   (or :delmarks! for all)".into());
                } else {
                    self.app.delete_bookmarks(&keys);
                }
            }
            "undo" | "u" => self.app.undo(),
            "redo" | "red" => self.app.redo(),
            "undolist" | "undol" => {
                let (undo, redo) = self.app.history.labels();
                self.app.message = Some(if undo.is_empty() && redo.is_empty() {
                    "No undo history yet".into()
                } else {
                    let list = |v: &[&str]| {
                        if v.is_empty() {
                            "—".to_string()
                        } else {
                            v.join(", ")
                        }
                    };
                    format!("Undo: {}    Redo: {}", list(&undo), list(&redo))
                });
            }
            "extract" => self.app.extract(),
            "wallpaper" | "background" => self.app.set_wallpaper(),
            "compress" | "zip" => self.app.compress(),
            "sort" => match arg {
                "reverse" | "rev" | "r" => self.app.sort_by(self.app.sort().by),
                "default" | "all" => self.app.sort_default(),
                _ => match crate::fs::SortBy::named(arg) {
                    Some(by) => self.app.sort_by(by),
                    None => {
                        self.app.error = Some(
                            "usage: :sort name | modified | size | kind | reverse | default".into(),
                        )
                    }
                },
            },
            "view" => match View::named(arg) {
                Some(v) => self.set_view(v),
                None if arg.is_empty() => self.set_view(self.view.next()),
                None => self.app.error = Some("usage: :view columns | grid | split".into()),
            },
            "config" => self.open_config(),
            "settings" | "prefs" | "preferences" => self.open_settings(),
            "source" => self.reload_config(ctx),
            _ if cmd.parse::<usize>().is_ok() => {
                let n: usize = cmd.parse().unwrap_or(1);
                self.app.select(
                    n.saturating_sub(1)
                        .min(self.app.entries.len().saturating_sub(1)),
                );
            }
            _ => self.app.error = Some(format!("unknown command: {cmd}")),
        }
        self.scroll_to_cursor = true;
    }

    /// Expand `~` and resolve relative paths against the current folder.
    fn expand_path(&self, arg: &str) -> PathBuf {
        let p = if arg == "~" {
            home()
        } else if let Some(rest) = arg.strip_prefix("~/") {
            home().join(rest)
        } else {
            PathBuf::from(arg)
        };
        if p.is_absolute() {
            p
        } else {
            self.app.cwd.join(p)
        }
    }

    // ---- mouse ---------------------------------------------------------

    fn apply(&mut self, ctx: &Context, click: Click) {
        match click {
            Click::Menu(i, cmd) => {
                // A marked entry acts on all the marks, like the keys do.
                let marked = self
                    .app
                    .entries
                    .get(i)
                    .is_some_and(|e| self.app.marks.contains(&e.path));
                if !marked {
                    self.app.marks.clear();
                    self.app.select(i);
                }
                match cmd {
                    MenuCmd::Run(action) => self.run(ctx, action, None),
                    MenuCmd::CopyPath => {
                        let paths: Vec<String> = self
                            .app
                            .targets()
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect();
                        ctx.copy_text(paths.join("\n"));
                        self.app.message = Some(match paths.as_slice() {
                            [one] => format!("Copied {one}"),
                            many => format!("Copied {} paths", many.len()),
                        });
                    }
                    MenuCmd::RevealInFinder => {
                        let targets = self.app.targets();
                        let _ = std::process::Command::new("open")
                            .arg("-R")
                            .args(&targets)
                            .spawn();
                    }
                }
            }
            Click::Select(i) => self.app.select(i),
            Click::Enter => self.app.enter(),
            Click::Reveal(p) => self.app.reveal(&p),
            Click::Cd(p) => self.app.cd(p),
            Click::Tab(i) => self.app.switch_tab(i),
            Click::View(v) => self.set_view(v),
            Click::Sort(by) => self.app.sort_by(by),
            Click::OtherSort(by) => {
                self.app.switch_side();
                self.app.sort_by(by);
            }
            Click::EditPath => self.start_goto(),
            Click::ToggleSidebar => self.toggle_sidebar(),
            Click::Settings => self.open_settings(),
            Click::Back => self.app.back(),
            Click::Forward => self.app.forward(),
            Click::Up => self.app.leave(),
            Click::OtherSide(i) => {
                self.app.switch_side();
                if let Some(i) = i {
                    self.app.select(i);
                }
            }
            Click::Eject(p) => self.app.eject(p),
            Click::OtherEnter(i) => {
                self.app.switch_side();
                self.app.select(i);
                self.app.enter();
            }
        }
        if matches!(self.mode, Mode::Visual { .. }) {
            self.mode = Mode::Normal;
        }
        self.scroll_to_cursor = true;
    }

    fn set_view(&mut self, view: View) {
        self.view = view;
        if view == View::Split {
            self.app.ensure_other();
        }
        view.save();
        self.layout_width = 0.0; // lay the panes out again
        self.scroll_to_cursor = true;
    }

    // ---- panes ---------------------------------------------------------

    /// fm draws the title bar itself (macOS, full decorations).
    fn own_titlebar(&self) -> bool {
        cfg!(target_os = "macos") && self.decorations == Some(config::Decorations::Full)
    }

    /// The title bar area under the traffic lights: the current folder's
    /// name, centered. Dragging moves the window, a double click zooms it.
    fn titlebar(&self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let resp = ui.interact(
            rect,
            egui::Id::unique("fm_titlebar"),
            egui::Sense::click_and_drag(),
        );
        if resp.drag_started() {
            ui.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let cwd = &self.app.cwd;
        let name = cwd
            .file_name()
            .map_or_else(|| cwd.to_string_lossy(), |n| n.to_string_lossy());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            name,
            egui::FontId::proportional(13.0),
            self.colors.palette.weak,
        );
    }

    /// Show or hide the left pane, and remember it.
    fn toggle_sidebar(&mut self) {
        self.sidebar = !self.sidebar;
        if !self.sidebar && self.mode == Mode::Places {
            self.mode = Mode::Normal;
        }
        if let Some(file) = sidebar_file() {
            if self.sidebar {
                let _ = std::fs::remove_file(file);
            } else {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(file, "hidden\n");
            }
        }
    }

    /// Sidebar, back, forward and up: the buttons left of the path bar.
    fn toolbar(&self, ui: &mut Ui) -> Option<Click> {
        let p = self.colors.palette;
        let mut click = None;
        let size = egui::vec2(30.0, 30.0);
        let root = self.app.cwd.parent().is_none();
        let buttons = [
            (
                Click::ToggleSidebar,
                ToolIcon::Sidebar,
                true,
                "sidebar  (Ctrl-s)",
            ),
            (
                Click::Back,
                ToolIcon::Back,
                self.app.can_go_back(),
                "back  (H)",
            ),
            (
                Click::Forward,
                ToolIcon::Forward,
                self.app.can_go_forward(),
                "forward  (L)",
            ),
            (Click::Up, ToolIcon::Up, !root, "enclosing folder  (h)"),
        ];
        for (i, (action, icon, enabled, tip)) in buttons.into_iter().enumerate() {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let sense = if enabled {
                Sense::click()
            } else {
                Sense::hover()
            };
            let mut resp = ui.interact(rect, egui::Id::unique(("toolbar", i)), sense);
            if enabled {
                resp = resp
                    .on_hover_text(tip)
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
            }
            let on = icon == ToolIcon::Sidebar && self.sidebar;
            if on {
                ui.painter().rect_filled(rect, 8.0, p.selection);
            } else if enabled && resp.hovered() {
                ui.painter().rect_filled(rect, 8.0, p.hover);
            }
            let color = if on {
                p.selection_text
            } else if enabled {
                p.text
            } else {
                p.weak.gamma_multiply(0.45)
            };
            paint_tool_icon(ui.painter(), rect.center(), icon, color);
            if enabled && resp.clicked() {
                click = Some(action);
            }
            if i == 0 {
                ui.add_space(4.0);
            }
        }
        ui.add_space(6.0);
        click
    }

    fn path_bar(&self, ui: &mut Ui) -> Option<Click> {
        let p = self.colors.palette;
        let mut click = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            click = self.toolbar(ui);
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.gear_button(ui) {
                    click = Some(Click::Settings);
                }
                if let Some(v) = self.view_switcher(ui) {
                    click = Some(Click::View(v));
                }
                ui.add_space(6.0);
                // Tabs on the right, shown once there is more than one.
                if self.app.tab_count() > 1 {
                    let titles = self.app.tab_titles();
                    for (i, title) in titles.iter().enumerate().rev() {
                        let active = i == self.app.active_tab;
                        let (fill, color) = if active {
                            (p.selection, p.selection_text)
                        } else {
                            (p.surface, p.weak)
                        };
                        let resp = egui::Frame::NONE
                            .fill(fill)
                            .stroke(egui::Stroke::new(
                                1.0,
                                if active { p.selection } else { p.border },
                            ))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{}", i + 1))
                                        .monospace()
                                        .color(color.gamma_multiply(0.7)),
                                );
                                ui.label(RichText::new(title).color(color));
                            })
                            .response
                            .interact(Sense::click());
                        if resp.clicked() {
                            click = Some(Click::Tab(i));
                        }
                    }
                    ui.add_space(4.0);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    egui::Frame::NONE
                        .fill(p.surface)
                        .stroke(egui::Stroke::new(1.0, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(12, 5))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if self.mode == Mode::GoTo {
                                // Typing a path: the text with a caret.
                                let (before, after) = self.line.split();
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.label(RichText::new(before).color(p.text));
                                let (caret, _) =
                                    ui.allocate_exact_size(egui::vec2(2.0, 16.0), Sense::hover());
                                ui.painter().rect_filled(caret, 1.0, p.accent);
                                ui.label(RichText::new(after).color(p.text));
                                return;
                            }
                            // Clicking the empty part of the bar types a path.
                            // Registered first, so the crumbs (drawn on top)
                            // keep their own clicks.
                            let field = ui
                                .interact(
                                    ui.max_rect(),
                                    egui::Id::unique("path_field"),
                                    Sense::click(),
                                )
                                .on_hover_cursor(egui::CursorIcon::Text);
                            if field.clicked() {
                                click = Some(Click::EditPath);
                            }
                            let crumbs = self.crumbs();
                            for (i, (name, dir, last)) in crumbs.iter().cloned().enumerate() {
                                // The root is shown as "/" already; no separator after it.
                                if i > 0 && crumbs[i - 1].0 != "/" {
                                    ui.label(RichText::new("/").color(p.weak.gamma_multiply(0.6)));
                                }
                                let text = if last {
                                    RichText::new(name).color(p.text).strong()
                                } else {
                                    RichText::new(name).color(p.weak)
                                };
                                let resp = ui.add(egui::Label::new(text).sense(Sense::click()));
                                if last {
                                    // The current folder: clicking it types a path too.
                                    if resp.on_hover_cursor(egui::CursorIcon::Text).clicked() {
                                        click = Some(Click::EditPath);
                                    }
                                } else if resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    click = Some(Click::Cd(dir));
                                }
                            }
                        });
                });
            });
        });
        click
    }

    /// Three buttons (grid, list, columns), the current view highlighted.
    /// The gear at the right end of the path bar.
    fn gear_button(&self, ui: &mut Ui) -> bool {
        let p = self.colors.palette;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), Sense::hover());
        let resp = ui
            .interact(rect, egui::Id::unique("settings_button"), Sense::click())
            .on_hover_text("settings  (⌘,)")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = self.settings.is_some();
        if on {
            ui.painter().rect_filled(rect, 8.0, p.selection);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 8.0, p.hover);
        }
        let color = if on { p.selection_text } else { p.text };
        paint_tool_icon(ui.painter(), rect.center(), ToolIcon::Gear, color);
        resp.clicked()
    }

    fn view_switcher(&self, ui: &mut Ui) -> Option<View> {
        let p = self.colors.palette;
        let mut picked = None;
        let seg = egui::vec2(34.0, 24.0);
        let pad = 3.0;
        let (outer, _) = ui.allocate_exact_size(
            egui::vec2(
                seg.x * View::ALL.len() as f32 + pad * 2.0,
                seg.y + pad * 2.0,
            ),
            Sense::hover(),
        );
        let painter = ui.painter();
        painter.rect(
            outer,
            9.0,
            p.surface,
            egui::Stroke::new(1.0, p.border),
            egui::StrokeKind::Inside,
        );
        for (i, view) in View::ALL.into_iter().enumerate() {
            let rect =
                egui::Rect::from_min_size(outer.min + egui::vec2(pad + seg.x * i as f32, pad), seg);
            let resp = ui
                .interact(rect, egui::Id::unique(("view_switch", i)), Sense::click())
                .on_hover_text(format!("{} view  (\\ switches)", view.name()))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let active = view == self.view;
            if active {
                ui.painter().rect_filled(rect, 7.0, p.selection);
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, 7.0, p.hover);
            }
            let color = if active { p.selection_text } else { p.weak };
            paint_view_icon(ui.painter(), rect.center(), view, color);
            if resp.clicked() {
                picked = Some(view);
            }
        }
        picked
    }

    /// Path bar segments: (label, folder, is_last). Paths in your home
    /// folder start at "~".
    fn crumbs(&self) -> Vec<(String, PathBuf, bool)> {
        let home = home();
        let cwd = &self.app.cwd;
        let base: Option<&Path> =
            (cwd.starts_with(&home) && home != Path::new("/")).then_some(home.as_path());
        let mut out: Vec<(String, PathBuf, bool)> = Vec::new();
        for dir in cwd.ancestors() {
            if base == Some(dir) {
                out.push(("~".into(), dir.to_path_buf(), false));
                break;
            }
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "/".into());
            out.push((name, dir.to_path_buf(), false));
        }
        out.reverse();
        if let Some(last) = out.last_mut() {
            last.2 = true;
        }
        out
    }

    fn parent_pane(&self, ui: &mut Ui) -> Option<Click> {
        let mut click = None;
        let entries = &self.app.parent_entries;
        let follow = self
            .scroll_to_cursor
            .then_some((self.app.parent_cursor, Some(egui::Align::Center)));
        let area = ScrollArea::vertical().id_salt("parent").auto_shrink(false);
        show_list(ui, area, ROW_HEIGHT, entries.len(), follow, |ui, range| {
            for i in range {
                let e = &entries[i];
                let style = RowStyle {
                    selected: i == self.app.parent_cursor,
                    marked: self.app.is_marked(&e.path),
                    ..Default::default()
                };
                let resp = entry_row(ui, e, style, &self.colors);
                self.drop_target(&resp, e);
                if resp.clicked() {
                    click = Some(Click::Reveal(e.path.clone()));
                }
            }
        });
        click
    }

    fn current_pane(&mut self, ui: &mut Ui) -> Option<Click> {
        self.drop_zones
            .borrow_mut()
            .push((ui.max_rect(), self.app.cwd.clone()));
        if self.app.entries.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("empty folder").weak().italics())
            });
            return None;
        }
        let visual = match self.mode {
            Mode::Visual { anchor } => {
                Some((anchor.min(self.app.cursor), anchor.max(self.app.cursor)))
            }
            _ => None,
        };
        let app = &self.app;
        let clip: Option<(HashSet<&Path>, bool)> = app
            .clipboard
            .as_ref()
            .map(|cb| (cb.paths.iter().map(PathBuf::as_path).collect(), cb.cut));
        let dir_items = &self.dir_items.counts;
        let dir_sizes = &self.dir_sizes;
        let style_of = |i: usize, e: &Entry| RowStyle {
            selected: i == app.cursor,
            active: true,
            marked: visual.is_some_and(|(a, b)| (a..=b).contains(&i)) || app.is_marked(&e.path),
            show_size: true,
            clip: clip
                .as_ref()
                .and_then(|(set, cut)| set.contains(e.path.as_path()).then_some(*cut)),
            indent: 0.0,
            list: false,
            stripe: false,
            items: e.is_dir.then(|| dir_items.get(&e.path).copied()).flatten(),
            dir_size: e.is_dir.then(|| dir_sizes.get(&e.path)).flatten(),
        };
        let mut click = None;
        if self.view == View::Grid {
            let thumbs = &mut self.thumbs;
            thumbs.set_dir(&app.cwd);
            let cols = ((ui.available_width() / TILE_W).floor() as usize).max(1);
            self.grid_cols = cols;
            // Spread the leftover width between the tiles.
            let tile_w = ui.available_width() / cols as f32;
            let rows = app.entries.len().div_ceil(cols);
            let scroll_to_cursor = self.scroll_to_cursor;
            let colors = &self.colors;
            let zones = &self.drop_zones;
            let follow = scroll_to_cursor.then_some((app.cursor / cols, None));
            let area = ScrollArea::vertical().id_salt("grid").auto_shrink(false);
            show_list(ui, area, TILE_H, rows, follow, |ui, range| {
                for r in range {
                    let (row_rect, _) = ui.allocate_exact_size(
                        egui::vec2(tile_w * cols as f32, TILE_H),
                        Sense::hover(),
                    );
                    for c in 0..cols {
                        let i = r * cols + c;
                        let Some(e) = app.entries.get(i) else { break };
                        let rect = egui::Rect::from_min_size(
                            row_rect.min + egui::vec2(c as f32 * tile_w, 0.0),
                            egui::vec2(tile_w, TILE_H),
                        );
                        let resp = ui.interact(
                            rect,
                            egui::Id::unique(("tile", i)),
                            Sense::click_and_drag(),
                        );
                        let thumb = (!e.is_dir && crate::preview::has_thumbnail(&e.path))
                            .then(|| thumbs.get(&e.path))
                            .flatten();
                        grid_tile(ui, rect, &resp, e, style_of(i, e), thumb, colors);
                        drag_source(&resp, app, &e.path);
                        if e.is_dir {
                            zones.borrow_mut().push((rect, e.path.clone()));
                        }
                        if resp.double_clicked() {
                            click = Some(Click::Enter);
                        } else if resp.clicked() {
                            click = Some(Click::Select(i));
                        }
                        entry_menu(&resp, i, e, &mut click);
                    }
                }
            });
            return click;
        }
        let list = matches!(self.view, View::Columns | View::Split);
        if list {
            if let Some(by) = list_header(ui, &self.colors, app.sort()) {
                click = Some(Click::Sort(by));
            }
        }
        let area = ScrollArea::vertical().id_salt("current").auto_shrink(false);
        let follow = self.scroll_to_cursor.then_some((app.cursor, None));
        // Only the rows on screen are built, so a huge folder costs no more
        // per frame than a small one.
        show_list(
            ui,
            area,
            ROW_HEIGHT,
            app.entries.len(),
            follow,
            |ui, range| {
                for i in range {
                    let e = &app.entries[i];
                    let style = RowStyle {
                        list,
                        stripe: list && i % 2 == 1,
                        ..style_of(i, e)
                    };
                    let resp = entry_row(ui, e, style, &self.colors);
                    drag_source(&resp, app, &e.path);
                    self.drop_target(&resp, e);
                    if resp.double_clicked() {
                        click = Some(Click::Enter);
                    } else if resp.clicked() {
                        click = Some(Click::Select(i));
                    }
                    entry_menu(&resp, i, e, &mut click);
                }
            },
        );
        click
    }

    /// A folder row is somewhere files can be dropped.
    fn drop_target(&self, resp: &egui::Response, e: &Entry) {
        if e.is_dir {
            self.drop_zones
                .borrow_mut()
                .push((resp.rect, e.path.clone()));
        }
    }

    /// The folder under the pointer that dragged files would go into.
    fn drop_zone_at(&self, pos: Option<egui::Pos2>) -> Option<(egui::Rect, PathBuf)> {
        let zones = self.drop_zones.borrow();
        match pos {
            Some(pos) => zones.iter().rev().find(|(r, _)| r.contains(pos)).cloned(),
            None => None,
        }
    }

    /// Drag and drop: files dragged inside fm (rows, tiles) or from
    /// another app, dropped on a folder row, a pane or a place.
    /// Inside fm a drop moves (hold ⌥ to copy); from other apps it copies.
    fn handle_drops(&mut self, ctx: &Context) {
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let copy_key = ctx.input(|i| i.modifiers.alt);
        let (hovered_files, dropped): (bool, Vec<PathBuf>) = ctx.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .filter(|p| !p.as_os_str().is_empty())
                    .collect(),
            )
        });
        // Files from another app: copy them where the pointer is (or into
        // the folder on screen when the pointer position isn't known).
        if !dropped.is_empty() {
            let dest = self
                .drop_zone_at(pointer)
                .map_or_else(|| self.app.cwd.clone(), |(_, d)| d);
            self.app.drop_files(dropped, dest, true);
            return;
        }
        let inside = egui::DragAndDrop::payload::<DragFiles>(ctx);
        if inside.is_none() && !hovered_files {
            return;
        }
        let zone = self.drop_zone_at(pointer);
        let p = self.colors.palette;
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop_target"));
        let painter = ctx.layer_painter(layer);
        if let Some((rect, _)) = &zone {
            painter.rect_stroke(
                rect.shrink(1.0),
                7.0,
                egui::Stroke::new(2.0, p.accent),
                egui::StrokeKind::Inside,
            );
        }
        let Some(files) = inside else { return };
        // Out of the window: macOS takes over, so other apps can take the
        // files.
        #[cfg(target_os = "macos")]
        {
            let outside = ctx.input(|i| {
                i.pointer.primary_down()
                    && i.pointer
                        .hover_pos()
                        .is_none_or(|p| !i.content_rect().contains(p))
            }) || (ctx.input(|i| i.pointer.primary_down())
                && crate::macos::pointer_over_other_window());
            if outside && crate::macos::drag_out(ctx, &files.paths) {
                egui::DragAndDrop::clear_payload(ctx);
                self.dragging_out = pointer;
                return;
            }
        }
        // What is being dragged, next to the pointer.
        if let Some(pos) = pointer {
            let what = match files.paths.as_slice() {
                [one] => one
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                many => plural_files(many.len()),
            };
            let verb = if copy_key { "Copy" } else { "Move" };
            let text = match &zone {
                Some((_, d)) => format!("{verb} {what} to {}", tilde(d)),
                None => what,
            };
            egui::Area::new(egui::Id::unique("drag_label"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos + egui::vec2(14.0, 10.0))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(RichText::new(text).size(12.5));
                    });
                });
        }
        if ctx.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ctx);
            if let Some((_, dest)) = zone {
                self.app.drop_files(files.paths.clone(), dest, copy_key);
            }
        }
    }

    /// Re-read the Places list every couple of seconds (disks come and
    /// go), or now when `force`.
    fn refresh_places(&mut self, force: bool) {
        if !force && !self.places.1.is_empty() && self.places.0.elapsed() < Duration::from_secs(2) {
            return;
        }
        let mut list = crate::places::favorites(&home());
        list.extend(crate::places::bookmarks(&self.app.bookmarks));
        list.extend(crate::places::volumes());
        self.places = (Instant::now(), list);
        self.places_cursor = self
            .places_cursor
            .min(self.places.1.len().saturating_sub(1));
    }

    fn on_places_key(&mut self, token: &str) {
        let n = self.places.1.len();
        match token {
            "j" | "<Down>" | "<C-n>" if n > 0 => {
                self.places_cursor = (self.places_cursor + 1).min(n - 1);
            }
            "k" | "<Up>" | "<C-p>" => self.places_cursor = self.places_cursor.saturating_sub(1),
            "g" | "<Home>" => self.places_cursor = 0,
            "G" | "<End>" => self.places_cursor = n.saturating_sub(1),
            "<CR>" | "l" | "<Right>" => {
                if let Some(p) = self.places.1.get(self.places_cursor) {
                    let path = p.path.clone();
                    self.mode = Mode::Normal;
                    self.app.cd(path);
                    self.scroll_to_cursor = true;
                }
            }
            "e" | "E" => match self.places.1.get(self.places_cursor) {
                Some(p) if p.ejectable => {
                    let path = p.path.clone();
                    self.mode = Mode::Normal;
                    self.app.eject(path);
                }
                Some(p) => self.app.error = Some(format!("{} can't be ejected", p.name)),
                None => {}
            },
            "<Esc>" | "h" | "<Left>" | "q" | "<C-c>" => self.mode = Mode::Normal,
            _ => {}
        }
    }

    /// The Places sidebar: favorites, bookmarks and disks.
    fn places_pane(&self, ui: &mut Ui) -> Option<Click> {
        let p = self.colors.palette;
        let list = &self.places.1;
        let focused = self.mode == Mode::Places;
        let here = crate::places::current(list, &self.app.cwd);
        let mut click = None;
        ScrollArea::vertical()
            .id_salt("places")
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut section = None;
                for (i, place) in list.iter().enumerate() {
                    if section != Some(place.section) {
                        section = Some(place.section);
                        ui.add_space(if i == 0 { 2.0 } else { 10.0 });
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(place.section.title())
                                    .size(11.0)
                                    .strong()
                                    .color(p.weak),
                            );
                        });
                        ui.add_space(2.0);
                    }
                    let (full, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), ROW_HEIGHT),
                        Sense::click(),
                    );
                    let rect = full.shrink2(egui::vec2(4.0, 1.5));
                    let selected = if focused {
                        i == self.places_cursor
                    } else {
                        Some(i) == here
                    };
                    if selected {
                        let fill = if focused { p.selection } else { p.surface };
                        ui.painter().rect_filled(rect, 7.0, fill);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 7.0, p.hover);
                    }
                    let text_color = if selected && focused {
                        p.selection_text
                    } else {
                        p.text
                    };
                    let icon = egui::Rect::from_center_size(
                        rect.left_center() + egui::vec2(14.0, 0.0),
                        egui::vec2(15.0, 15.0),
                    );
                    if place.disk {
                        paint_disk_icon(ui.painter(), icon, self.colors.icon(Kind::Other));
                    } else {
                        style::paint_icon(ui.painter(), icon, Kind::Folder, self.colors.dir);
                    }
                    // Right side: eject button, free space or bookmark key.
                    let mut right = rect.right() - 6.0;
                    if place.ejectable {
                        let b = egui::Rect::from_center_size(
                            egui::pos2(right - 9.0, rect.center().y),
                            egui::vec2(18.0, 18.0),
                        );
                        let eb = ui
                            .interact(b, ui.scope_id().with(("eject", i)), Sense::click())
                            .on_hover_text(format!("Eject {}", place.name));
                        if eb.hovered() {
                            ui.painter().rect_filled(b, 5.0, p.hover);
                        }
                        paint_eject_icon(
                            ui.painter(),
                            b.center(),
                            if eb.hovered() { p.text } else { p.weak },
                        );
                        if eb.clicked() {
                            click = Some(Click::Eject(place.path.clone()));
                        }
                        right = b.left() - 4.0;
                    }
                    let detail = match (place.key, place.free) {
                        (Some(k), _) => Some(k.to_string()),
                        (None, Some(bytes)) if !resp.hovered() || !place.ejectable => {
                            Some(format!("{} free", human_size(bytes)))
                        }
                        _ => None,
                    };
                    let name_left = icon.right() + 8.0;
                    let name_font = FontId::proportional(13.0);
                    let name_w = ui
                        .painter()
                        .layout_no_wrap(place.name.clone(), name_font.clone(), text_color)
                        .size()
                        .x;
                    // In a narrow sidebar the name comes first: free space
                    // is dropped rather than drawn over the name.
                    let detail = detail.filter(|d| {
                        place.key.is_some()
                            || name_left + name_w + 6.0 + d.len() as f32 * 6.5 <= right
                    });
                    if let Some(d) = detail {
                        let g = ui.painter().layout_no_wrap(
                            d,
                            FontId::monospace(10.5),
                            if selected && focused {
                                p.selection_text
                            } else {
                                p.weak
                            },
                        );
                        let pos =
                            egui::pos2(right - g.size().x, rect.center().y - g.size().y / 2.0);
                        right = pos.x - 6.0;
                        ui.painter().galley(pos, g, p.weak);
                    }
                    // One line, cut with "…" when it doesn't fit.
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        place.name.clone(),
                        name_font,
                        text_color,
                    );
                    job.wrap =
                        egui::text::TextWrapping::truncate_at_width((right - name_left).max(10.0));
                    let g = ui.fonts_mut(|f| f.layout_job(job));
                    let pos = egui::pos2(name_left, rect.center().y - g.size().y / 2.0);
                    ui.painter().galley(pos, g, text_color);
                    if selected && focused && self.scroll_to_cursor {
                        resp.scroll_to_me(None);
                    }
                    self.drop_zones
                        .borrow_mut()
                        .push((full, place.path.clone()));
                    if click.is_none() && resp.clicked() {
                        click = Some(Click::Cd(place.path.clone()));
                    }
                    resp.on_hover_text(tilde(&place.path));
                }
            });
        click
    }

    /// Re-read the folders on screen when files in them changed, at most
    /// a few times a second so a big copy doesn't make fm busy.
    fn auto_reload(&mut self, ctx: &Context) {
        let mut dirs: Vec<&Path> = vec![&self.app.cwd];
        if let (View::Split, Some(o)) = (self.view, &self.app.other) {
            if o.cwd() != self.app.cwd {
                dirs.push(o.cwd());
            }
        }
        self.watcher.watch(&dirs);
        let wait = Duration::from_millis(250);
        let since = self.last_auto_reload.elapsed();
        if since < wait {
            // Too soon: look again once the wait is over.
            ctx.request_repaint_after(wait - since);
            return;
        }
        if self.watcher.take_changed() {
            self.last_auto_reload = std::time::Instant::now();
            self.app.reload();
        }
    }

    /// The split view: two folders side by side. The side with the cursor
    /// is the live one (`current_pane`); `w` or a click moves to the other.
    fn split_panes(&mut self, ui: &mut Ui) -> Vec<Click> {
        let mut clicks = Vec::new();
        let gap = 10.0;
        let size = egui::vec2(
            ((ui.available_width() - gap) / 2.0).max(50.0),
            ui.available_height(),
        );
        let origin = ui.cursor().min;
        for left in [true, false] {
            let live = left == self.app.active_left;
            let x = if left { 0.0 } else { size.x + gap };
            let rect = egui::Rect::from_min_size(origin + egui::vec2(x, 0.0), size);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min))
                    .id_salt(("split", left)),
            );
            let dir = if live {
                self.app.cwd.clone()
            } else {
                self.app
                    .other
                    .as_ref()
                    .map(|o| o.cwd().to_path_buf())
                    .unwrap_or_default()
            };
            if self.split_title(&mut child, &dir, live) && !live {
                clicks.push(Click::OtherSide(None));
            }
            if live {
                clicks.extend(self.current_pane(&mut child));
            } else {
                clicks.extend(self.other_pane(&mut child));
            }
        }
        ui.advance_cursor_after_rect(egui::Rect::from_min_size(
            origin,
            egui::vec2(size.x * 2.0 + gap, size.y),
        ));
        clicks
    }

    /// The folder name above each side of the split view; the live side's
    /// is highlighted. Returns true when clicked.
    fn split_title(&self, ui: &mut Ui, dir: &Path, live: bool) -> bool {
        let p = self.colors.palette;
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
        let fill = if live {
            p.surface
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect(
            rect,
            7.0,
            fill,
            egui::Stroke::new(1.0, if live { p.accent } else { p.border }),
            egui::StrokeKind::Inside,
        );
        let color = if live { p.text } else { p.weak };
        // One line: a long path loses its start ("…/scratchpad/t").
        let font = egui::FontId::proportional(13.0);
        let max_w = rect.width() - 20.0;
        let mut name = tilde(dir);
        let mut galley = ui
            .painter()
            .layout_no_wrap(name.clone(), font.clone(), color);
        while galley.size().x > max_w && name.chars().count() > 2 {
            let rest: String = name.chars().skip(2).collect();
            name = match rest.find('/') {
                Some(i) => format!("…{}", &rest[i..]),
                None => format!("…{rest}"),
            };
            galley = ui
                .painter()
                .layout_no_wrap(name.clone(), font.clone(), color);
        }
        let pos = egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, color);
        ui.add_space(4.0);
        resp.on_hover_cursor(if live {
            egui::CursorIcon::Default
        } else {
            egui::CursorIcon::PointingHand
        })
        .clicked()
    }

    /// The split view's other side: a plain list; clicking it moves there.
    fn other_pane(&self, ui: &mut Ui) -> Option<Click> {
        let o = self.app.other.as_ref()?;
        self.drop_zones
            .borrow_mut()
            .push((ui.max_rect(), o.cwd().to_path_buf()));
        if o.entries.is_empty() {
            let text = match &o.error {
                Some(e) => e.clone(),
                None => "empty folder".into(),
            };
            ui.centered_and_justified(|ui| ui.label(RichText::new(text).weak().italics()));
            return None;
        }
        let mut click = None;
        if let Some(by) = list_header(ui, &self.colors, self.app.sorts.get(o.cwd())) {
            click = Some(Click::OtherSort(by));
        }
        let clip: Option<(HashSet<&Path>, bool)> = self
            .app
            .clipboard
            .as_ref()
            .map(|cb| (cb.paths.iter().map(PathBuf::as_path).collect(), cb.cut));
        let area = ScrollArea::vertical().id_salt("other").auto_shrink(false);
        let follow = self.scroll_to_cursor.then_some((o.cursor, None));
        show_list(
            ui,
            area,
            ROW_HEIGHT,
            o.entries.len(),
            follow,
            |ui, range| {
                for i in range {
                    let e = &o.entries[i];
                    let style = RowStyle {
                        selected: i == o.cursor,
                        active: false,
                        marked: self.app.is_marked(&e.path),
                        show_size: true,
                        clip: clip
                            .as_ref()
                            .and_then(|(set, cut)| set.contains(e.path.as_path()).then_some(*cut)),
                        indent: 0.0,
                        list: true,
                        stripe: i % 2 == 1,
                        items: e
                            .is_dir
                            .then(|| self.other_items.counts.get(&e.path).copied())
                            .flatten(),
                        dir_size: e.is_dir.then(|| self.dir_sizes.get(&e.path)).flatten(),
                    };
                    let resp = entry_row(ui, e, style, &self.colors);
                    drag_source(&resp, &self.app, &e.path);
                    self.drop_target(&resp, e);
                    if style.selected {
                        // Where the cursor lands after `w`: outlined, so it
                        // stands out from the striped rows.
                        ui.painter().rect_stroke(
                            resp.rect.shrink2(egui::vec2(4.0, 1.5)),
                            7.0,
                            egui::Stroke::new(1.0, self.colors.palette.selection),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if resp.double_clicked() {
                        click = Some(Click::OtherEnter(i));
                    } else if resp.clicked() {
                        click = Some(Click::OtherSide(Some(i)));
                    }
                }
            },
        );
        click
    }

    fn preview_pane(&mut self, ui: &mut Ui) -> Option<Click> {
        let preview = self.app.preview.clone();
        if !matches!(*preview, Preview::Image { .. }) {
            self.preview_texture = None; // free the GPU memory
        }
        if self.app.hovered().is_some() {
            egui::Panel::bottom("details")
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    top: 10,
                    ..Default::default()
                }))
                .show(ui, |ui| self.details_card(ui, &preview));
        }
        self.preview_title(ui);
        // While the big preview is open, it owns J / K scrolling.
        let take_scroll = self.mode != Mode::QuickLook;
        self.preview_body(ui, &preview, "preview", take_scroll, false)
    }

    /// The preview itself (text, image, folder, archive …), in the side
    /// pane or in the big Quick Look view.
    /// `big`: drawn in the big preview (centered, sharper images).
    fn preview_body(
        &mut self,
        ui: &mut Ui,
        preview: &Preview,
        salt: &str,
        take_scroll: bool,
        big: bool,
    ) -> Option<Click> {
        let mut click = None;
        let salt = (salt, self.app.preview_id);
        let mut area = ScrollArea::both().id_salt(salt).auto_shrink(false);
        if take_scroll {
            if let Some(y) = self.preview_scroll_to.take() {
                area = area.vertical_scroll_offset(y);
            }
        }
        match preview {
            Preview::Dir(entries) if big && !entries.is_empty() => {
                let colors = &self.colors;
                let sizes = &self.dir_sizes;
                let marks = &self.app;
                let thumbs = &mut self.ql_thumbs;
                if let Some(parent) = entries[0].path.parent() {
                    thumbs.set_dir(parent);
                }
                let cols = ((ui.available_width() / TILE_W).floor() as usize).max(1);
                let rows = entries.len().div_ceil(cols);
                let out = area.show_rows(ui, TILE_H, rows, |ui, range| {
                    let shown = range.start * cols..(range.end * cols).min(entries.len());
                    for row in entries[shown].chunks(cols) {
                        let (row_rect, _) = ui.allocate_exact_size(
                            egui::vec2(TILE_W * cols as f32, TILE_H),
                            Sense::hover(),
                        );
                        for (c, e) in row.iter().enumerate() {
                            let rect = egui::Rect::from_min_size(
                                row_rect.min + egui::vec2(c as f32 * TILE_W, 0.0),
                                egui::vec2(TILE_W, TILE_H),
                            );
                            let resp = ui.interact(
                                rect,
                                egui::Id::unique(("ql_tile", &e.path)),
                                Sense::click(),
                            );
                            let style = RowStyle {
                                marked: marks.is_marked(&e.path),
                                show_size: true,
                                dir_size: e.is_dir.then(|| sizes.get(&e.path)).flatten(),
                                ..Default::default()
                            };
                            let thumb = (!e.is_dir && crate::preview::has_thumbnail(&e.path))
                                .then(|| thumbs.get(&e.path))
                                .flatten();
                            grid_tile(ui, rect, &resp, e, style, thumb, colors);
                            if resp.clicked() {
                                click = Some(Click::Reveal(e.path.clone()));
                            }
                        }
                    }
                });
                if take_scroll {
                    self.preview_offset = out.state.clamped_offset().y;
                }
            }
            Preview::Dir(entries) => {
                let out = area.show_rows(ui, ROW_HEIGHT, entries.len(), |ui, range| {
                    for e in &entries[range] {
                        let style = RowStyle {
                            marked: self.app.is_marked(&e.path),
                            ..Default::default()
                        };
                        if entry_row(ui, e, style, &self.colors).clicked() {
                            click = Some(Click::Reveal(e.path.clone()));
                        }
                    }
                });
                if take_scroll {
                    self.preview_offset = out.state.clamped_offset().y;
                }
            }
            Preview::Text { lines, .. } if lines.is_empty() => {
                ui.label(RichText::new("empty file").weak().italics());
            }
            Preview::Text { lines, .. } => {
                let job = highlighted_job(ui, lines);
                let out = area.show(ui, |ui| ui.add(egui::Label::new(job).extend()));
                if take_scroll {
                    self.preview_offset = out.state.clamped_offset().y;
                }
            }
            Preview::Hex(dump) => {
                let out = area.show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(dump).monospace().size(12.0)).extend())
                });
                if take_scroll {
                    self.preview_offset = out.state.clamped_offset().y;
                }
            }
            Preview::Image {
                width,
                height,
                rgba,
                original,
                ..
            } => {
                let id = self.app.preview_id;
                if self.preview_texture.as_ref().map(|(i, _)| *i) != Some(id) {
                    let img = egui::ColorImage::from_rgba_unmultiplied(
                        [*width as usize, *height as usize],
                        rgba,
                    );
                    let tex = ui
                        .ctx()
                        .load_texture("preview", img, egui::TextureOptions::LINEAR);
                    self.preview_texture = Some((id, tex));
                }
                let mut tex = self.preview_texture.as_ref().map(|(_, t)| t.id());
                // The big preview swaps in a sharper copy once it is decoded.
                if big {
                    if let Some((lid, large)) = self.app.large_preview.clone() {
                        if let (
                            true,
                            Preview::Image {
                                width,
                                height,
                                rgba,
                                ..
                            },
                        ) = (lid == id, &*large)
                        {
                            if self.large_texture.as_ref().map(|(i, _)| *i) != Some(id) {
                                let img = egui::ColorImage::from_rgba_unmultiplied(
                                    [*width as usize, *height as usize],
                                    rgba,
                                );
                                let t = ui.ctx().load_texture(
                                    "preview_large",
                                    img,
                                    egui::TextureOptions::LINEAR,
                                );
                                self.large_texture = Some((id, t));
                            }
                            tex = self.large_texture.as_ref().map(|(_, t)| t.id());
                        }
                    }
                }
                if let Some(tex) = tex {
                    let natural = egui::vec2(original.0 as f32, original.1 as f32);
                    paint_image(ui, tex, natural, big, self.colors.palette.dark);
                }
            }
            Preview::Loading => {
                // Only show a spinner if loading takes a noticeable time.
                let id = self.app.preview_id;
                let since = match self.loading_since {
                    Some((i, t)) if i == id => t,
                    _ => {
                        let now = Instant::now();
                        self.loading_since = Some((id, now));
                        now
                    }
                };
                if since.elapsed() > Duration::from_millis(150) {
                    ui.centered_and_justified(|ui| ui.add(egui::Spinner::new()));
                } else {
                    ui.ctx().request_repaint_after(Duration::from_millis(150));
                }
            }
            Preview::Archive(listing) => {
                let mut summary = format!(
                    "{} · {} uncompressed",
                    plural_files(listing.files),
                    human_size(listing.size)
                );
                if listing.truncated {
                    summary.push_str(" · first 5000 entries");
                }
                ui.label(
                    RichText::new(summary)
                        .color(self.colors.palette.weak)
                        .size(12.5),
                );
                ui.add_space(4.0);
                let colors = self.colors;
                let out = area.show_rows(ui, ROW_HEIGHT, listing.items.len(), |ui, range| {
                    for item in &listing.items[range] {
                        let name = item
                            .path
                            .rsplit('/')
                            .next()
                            .unwrap_or(&item.path)
                            .to_string();
                        let e = Entry {
                            name,
                            path: PathBuf::from(&item.path),
                            is_dir: item.is_dir,
                            is_symlink: false,
                            size: item.size,
                            modified: None,
                            hidden: false,
                        };
                        let indent = item.path.matches('/').count() as f32 * 16.0;
                        entry_row(
                            ui,
                            &e,
                            RowStyle {
                                show_size: true,
                                indent,
                                ..Default::default()
                            },
                            &colors,
                        );
                    }
                });
                if take_scroll {
                    self.preview_offset = out.state.clamped_offset().y;
                }
            }
            Preview::Error(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            Preview::Empty => {}
        }
        click
    }

    /// Ask for the sizes of the folders on screen: the hovered one first,
    /// then the rest of this folder, then the other side of the split view.
    fn want_dir_sizes(&self) {
        if !self.folder_sizes {
            self.dir_sizes.want(&[]);
            return;
        }
        let mut dirs: Vec<&Path> = Vec::new();
        if let Some(e) = self.app.hovered().filter(|e| e.is_dir) {
            dirs.push(&e.path);
        }
        // In the big preview, the folders inside the hovered one.
        if let (Mode::QuickLook, Preview::Dir(inside)) = (self.mode, &*self.app.preview) {
            dirs.extend(inside.iter().filter(|e| e.is_dir).map(|e| e.path.as_path()));
        }
        dirs.extend(
            self.app
                .entries
                .iter()
                .filter(|e| e.is_dir)
                .map(|e| e.path.as_path()),
        );
        if let (View::Split, Some(o)) = (self.view, &self.app.other) {
            dirs.extend(
                o.entries
                    .iter()
                    .filter(|e| e.is_dir)
                    .map(|e| e.path.as_path()),
            );
        }
        self.dir_sizes.want(&dirs);
    }

    /// The file name above the preview.
    fn preview_title(&self, ui: &mut Ui) {
        let Some(e) = self.app.hovered() else { return };
        ui.add(
            egui::Label::new(
                RichText::new(&e.name)
                    .strong()
                    .size(15.0)
                    .color(self.colors.palette.text),
            )
            .truncate(),
        );
        ui.add_space(6.0);
    }

    /// Card under the preview: type, size, dimensions or line count, dates,
    /// permissions.
    fn details_card(&self, ui: &mut Ui, preview: &Preview) {
        let (Some(e), Some(info)) = (self.app.hovered(), &self.app.info) else {
            return;
        };
        let p = self.colors.palette;
        let kind = Kind::of(&e.name, e.is_dir);
        let mut rows: Vec<(&str, String)> = Vec::new();
        let type_name = match preview {
            Preview::Text {
                language: Some(lang),
                ..
            } if lang != "Plain Text" => lang.clone(),
            Preview::Hex(_) if kind == Kind::Other => "Binary file".into(),
            Preview::Archive(_) => match crate::archive::format_name(&e.name) {
                Some(f) => format!("{f} archive"),
                None => kind.describe(&e.name),
            },
            _ => kind.describe(&e.name),
        };
        rows.push((
            "Type",
            if e.is_symlink {
                format!("{type_name} (link)")
            } else {
                type_name
            },
        ));
        if let Some(size) = info.size {
            rows.push(("Size", human_size(size)));
        }
        if e.is_dir {
            match self.dir_sizes.get(&e.path) {
                Some(DirSize::Done(b)) => rows.push(("Size", human_size(b))),
                Some(DirSize::Counting(b)) if b > 0 => {
                    rows.push(("Size", format!("{}…  counting", human_size(b))))
                }
                _ if self.folder_sizes => rows.push(("Size", "counting…".into())),
                _ => {}
            }
        }
        match preview {
            Preview::Dir(entries) => rows.push(("Items", entries.len().to_string())),
            Preview::Image {
                original: (w, h),
                source,
                ..
            } => {
                rows.push(("Dimensions", format!("{w} × {h} px")));
                if *source != "image" {
                    rows.push(("Preview", source.to_string()));
                }
            }
            Preview::Archive(listing) => {
                let more = if listing.truncated { "+" } else { "" };
                rows.push(("Contains", format!("{}{more}", plural_files(listing.files))));
                rows.push(("Unpacked", format!("{}{more}", human_size(listing.size))));
            }
            Preview::Text {
                lines, truncated, ..
            } => {
                let n = lines.len();
                rows.push((
                    "Lines",
                    if *truncated {
                        format!("first {n} shown")
                    } else {
                        n.to_string()
                    },
                ));
            }
            _ => {}
        }
        if let Some(m) = &info.modified {
            rows.push(("Modified", m.clone()));
        }
        if !info.permissions.is_empty() {
            rows.push(("Permissions", info.permissions.clone()));
        }
        if let Some(target) = &info.link_target {
            rows.push(("Links to", target.clone()));
        }
        if let Some(parent) = e.path.parent() {
            rows.push(("Where", tilde(parent)));
        }

        egui::Frame::NONE
            .fill(p.surface)
            .stroke(egui::Stroke::new(1.0, p.border))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Details").strong().color(p.text));
                ui.add_space(4.0);
                let key_width = 84.0;
                for (key, value) in rows {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(key_width, 18.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(key_width);
                                ui.label(RichText::new(key).color(p.weak).size(12.5));
                            },
                        );
                        let mut text = RichText::new(value).color(p.text).size(12.5);
                        if key == "Permissions" {
                            text = text.monospace();
                        }
                        ui.add(egui::Label::new(text).truncate());
                    });
                }
            });
    }

    /// Re-check free disk space when the folder changes, and every few
    /// seconds (copies in progress change it).
    fn update_free_space(&mut self) {
        let stale = match &self.free_space {
            Some((dir, at, _)) => *dir != self.app.cwd || at.elapsed() > Duration::from_secs(5),
            None => true,
        };
        if stale {
            let bytes = style::free_space(&self.app.cwd);
            self.free_space = Some((self.app.cwd.clone(), Instant::now(), bytes));
        }
    }

    /// Vim-like bottom line: mode badge, then either the file info, the
    /// error message, or the `/` `:` input being typed.
    fn status_bar(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let badge_color = match self.mode {
                Mode::Normal => self.colors.dir,
                Mode::Visual { .. } => self.colors.mark,
                Mode::Search => Color32::from_rgb(120, 200, 120),
                Mode::Command => Color32::from_rgb(190, 140, 240),
                Mode::Rename | Mode::Create => self.colors.yank,
                Mode::Confirm(_) => self.colors.cut,
                Mode::BulkRename => self.colors.yank,
                Mode::Finder => Color32::from_rgb(120, 200, 120),
                Mode::Mark { .. } => self.colors.mark,
                Mode::QuickLook => self.colors.palette.accent,
                Mode::GoTo => Color32::from_rgb(190, 140, 240),
                Mode::Places => self.colors.dir,
            };
            egui::Frame::NONE
                .fill(badge_color)
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(self.mode.label())
                            .monospace()
                            .strong()
                            .size(12.0)
                            .color(Color32::BLACK),
                    );
                });
            ui.add_space(4.0);

            match self.mode {
                // The path itself is typed in the path bar above.
                Mode::GoTo => match &self.app.message {
                    // Several folders match: list them.
                    Some(m) => {
                        ui.label(RichText::new(m).monospace());
                    }
                    None => {
                        ui.label(
                            RichText::new("Enter  go    Tab  complete a name    Esc  cancel")
                                .weak(),
                        );
                    }
                },
                m if m.is_prompt() => {
                    let prefix = match m {
                        Mode::Search => "/",
                        Mode::Command => ":",
                        Mode::Rename => "Rename: ",
                        _ => "Create (end with / for a folder): ",
                    };
                    let (before, after) = self.line.split();
                    ui.label(RichText::new(format!("{prefix}{before}▏{after}")).monospace());
                }
                Mode::Confirm(_) => {
                    ui.label(RichText::new("y to confirm, any other key cancels").strong());
                }
                Mode::Finder => {
                    ui.label(RichText::new("↑↓ / C-n C-p  move    Enter  go    Esc  close").weak());
                }
                Mode::Places => {
                    ui.label(
                        RichText::new("j k  move    Enter / l  go    e  eject    Esc  back").weak(),
                    );
                }
                Mode::Mark { set } => {
                    let text = if set {
                        "press a letter to bookmark this place"
                    } else {
                        "press a bookmark letter, ' to go back"
                    };
                    ui.label(RichText::new(format!("{text}    Esc  cancel")).weak());
                }
                _ => {
                    if let Some(err) = &self.app.error {
                        ui.colored_label(ui.visuals().error_fg_color, err);
                    } else if let Some(msg) = &self.app.message {
                        ui.label(RichText::new(msg).color(self.colors.yank));
                    } else if let Some(e) = self.app.hovered() {
                        ui.label(RichText::new(&e.name).strong());
                        if !e.is_dir {
                            ui.label(RichText::new(human_size(e.size)).weak());
                        }
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let p = self.colors.palette;
                let pos = if self.app.entries.is_empty() {
                    "0/0".to_string()
                } else {
                    format!("{}/{}", self.app.cursor + 1, self.app.entries.len())
                };
                let mut facts = vec![pos];
                if let Some((_, _, Some(free))) = &self.free_space {
                    facts.push(format!("{} free", human_size(*free)));
                }
                egui::Frame::NONE
                    .fill(p.surface)
                    .stroke(egui::Stroke::new(1.0, p.border))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(10, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(facts.join("  ·  "))
                                .monospace()
                                .size(12.0)
                                .color(p.weak),
                        );
                    });
                if !self.app.marks.is_empty() {
                    ui.label(
                        RichText::new(format!("{} marked", self.app.marks.len()))
                            .color(self.colors.mark),
                    );
                }
                if let Some(cb) = &self.app.clipboard {
                    let (text, color) = if cb.cut {
                        ("cut", self.colors.cut)
                    } else {
                        ("yanked", self.colors.yank)
                    };
                    ui.label(RichText::new(format!("{} {text}", cb.paths.len())).color(color));
                }
                // Right-to-left layout: items appear in reverse order.
                for task in self.app.task_infos() {
                    match task.bytes {
                        Some((done, total, rate)) if total > 0 => {
                            let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
                            let mut text = format!("{} / {}", human_size(done), human_size(total));
                            if rate > 0.0 && done < total {
                                let eta = (total - done) as f64 / rate;
                                text.push_str(&format!(
                                    "  ·  {}/s  ·  {}",
                                    human_size(rate as u64),
                                    short_duration(eta)
                                ));
                            }
                            ui.label(RichText::new(text).monospace().weak());
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .desired_width(140.0)
                                    .desired_height(12.0)
                                    .fill(self.colors.yank)
                                    .text(
                                        RichText::new(format!("{:.0}%", frac * 100.0)).size(10.0),
                                    ),
                            );
                        }
                        _ => {
                            ui.add(egui::Spinner::new().size(12.0));
                        }
                    }
                    let label = if task.cancelling {
                        "Cancelling"
                    } else {
                        task.label
                    };
                    ui.label(RichText::new(format!("{label}…")).weak());
                }
                if self.app.show_hidden {
                    ui.label(RichText::new("hidden").weak());
                }
                // Keys typed so far (vim's showcmd).
                let pending = self.keys.display();
                if !pending.is_empty() {
                    ui.label(RichText::new(pending).monospace().strong());
                }
            });
        });
    }

    /// After a prefix like `g`, list what can follow it.
    fn which_key(&self, ctx: &Context) {
        if !self.keys.has_pending_keys() {
            return;
        }
        let options = self.keys.continuations();
        egui::Area::new(egui::Id::unique("which_key"))
            .anchor(Align2::RIGHT_BOTTOM, [-12.0, -36.0])
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    egui::Grid::new("which_key_grid")
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            for (keys, desc) in options {
                                ui.label(
                                    RichText::new(keys)
                                        .monospace()
                                        .strong()
                                        .color(self.colors.mark),
                                );
                                ui.label(desc);
                                ui.end_row();
                            }
                        });
                });
            });
    }

    /// Matches for the `:` line, above the status bar. Tab / Shift-Tab
    /// move through them.
    fn completion_popup(&self, ctx: &Context) {
        let Some(c) = self
            .completion
            .as_ref()
            .filter(|_| self.mode == Mode::Command)
        else {
            return;
        };
        const ROWS: usize = 10;
        let first = c
            .selected
            .map_or(0, |s| s.saturating_sub(ROWS - 1))
            .min(c.items.len().saturating_sub(ROWS));
        egui::Area::new(egui::Id::unique("cmd_completion"))
            .anchor(Align2::LEFT_BOTTOM, [12.0, -36.0])
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    egui::Grid::new("cmd_completion_grid")
                        .spacing([20.0, 3.0])
                        .show(ui, |ui| {
                            for (i, item) in c.items.iter().enumerate().skip(first).take(ROWS) {
                                let mut name = RichText::new(&item.label).monospace();
                                if c.selected == Some(i) {
                                    name = name
                                        .strong()
                                        .color(Color32::BLACK)
                                        .background_color(self.colors.palette.accent);
                                } else {
                                    name = name.color(self.colors.dir);
                                }
                                ui.label(name);
                                ui.label(RichText::new(item.desc).weak());
                                ui.end_row();
                            }
                        });
                    let more = c.items.len().saturating_sub(ROWS);
                    let hint = if more > 0 {
                        format!("Tab / S-Tab  choose    ({} more)", more)
                    } else {
                        "Tab / S-Tab  choose".to_string()
                    };
                    ui.label(RichText::new(hint).small().weak());
                });
            });
    }

    /// Modal listing what `d` / `D` is about to remove.
    fn confirm_dialog(&self, ctx: &Context) {
        let Mode::Confirm(kind) = self.mode else {
            return;
        };
        let n = self.confirm_targets.len();
        let what = if n == 1 {
            "1 item".to_string()
        } else {
            format!("{n} items")
        };
        let (title, color) = match kind {
            Confirm::Trash => (format!("Move {what} to Trash?"), self.colors.mark),
            Confirm::Delete => (format!("Permanently delete {what}?"), self.colors.cut),
        };
        egui::Window::new(RichText::new(title).strong().color(color))
            .id(egui::Id::unique("confirm"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(320.0);
                for p in self.confirm_targets.iter().take(10) {
                    let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
                    ui.label(RichText::new(name).monospace());
                }
                if n > 10 {
                    ui.label(RichText::new(format!("…and {} more", n - 10)).weak());
                }
                if kind == Confirm::Delete {
                    ui.add_space(6.0);
                    ui.colored_label(self.colors.cut, "This cannot be undone.");
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new("y  confirm      n / Esc  cancel")
                        .monospace()
                        .weak(),
                );
            });
    }

    /// Built-in bulk-rename editor: old names on the left, editable new
    /// names on the right, one per line.
    fn bulk_dialog(&mut self, ctx: &Context) {
        let Some(bulk) = &mut self.bulk else { return };
        let max_h = ctx.content_rect().height() - 200.0;
        let mut finish = None;
        egui::Window::new(format!("Rename {} items", bulk.old.len()))
            .id(egui::Id::unique("bulk_rename"))
            .collapsible(false)
            .resizable(true)
            .default_width(720.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Edit names on the right, one per line. Keep the line count the same.",
                    )
                    .weak(),
                );
                ui.add_space(6.0);
                ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.add_space(4.0); // line up with the text box's inner margin
                            ui.add(
                                egui::Label::new(RichText::new(&bulk.original).monospace().weak())
                                    .extend(),
                            );
                        });
                        ui.add_space(8.0);
                        let edit = egui::TextEdit::multiline(&mut bulk.text)
                            .code_editor()
                            .desired_rows(bulk.old.len().max(1))
                            .desired_width(f32::INFINITY);
                        let resp = ui.add(edit);
                        if bulk.focus {
                            resp.request_focus();
                            bulk.focus = false;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Apply  (Ctrl-S / ⌘S)").clicked() {
                        finish = Some(true);
                    }
                    if ui.button("Cancel  (Esc)").clicked() {
                        finish = Some(false);
                    }
                    ui.label(
                        RichText::new("Tip: set general.editor in :config to use your own editor.")
                            .weak(),
                    );
                });
            });
        if let Some(apply) = finish {
            self.finish_bulk(apply);
        }
    }

    fn help(&mut self, ctx: &Context) {
        if !self.show_help {
            return;
        }
        let max_h = ctx.content_rect().height() - 120.0;
        egui::Window::new("Keyboard shortcuts")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let scroll = std::mem::take(&mut self.overlay_scroll);
                ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                    if scroll != 0.0 {
                        ui.scroll_with_delta(egui::vec2(0.0, scroll));
                    }
                    egui::Grid::new("help_grid").striped(true).spacing([24.0, 6.0]).show(ui, |ui| {
                        for b in &self.keys.keymap().bindings {
                            if b.keys.is_empty() {
                                ui.label(RichText::new("(unbound)").monospace().weak());
                            } else {
                                ui.label(RichText::new(b.keys.join("  ")).monospace().color(self.colors.mark));
                            }
                            ui.label(&b.desc);
                            ui.end_row();
                        }
                        ui.end_row();
                        for (cmd, desc) in [
                            (":cd <path>", "change folder (~ and relative paths work)"),
                            (":<N>", "go to line N"),
                            (":hidden", "toggle hidden files"),
                            (":sort name|modified|size|kind|reverse", "sort the folder"),
                            (":view [columns|grid|split]", "how files are shown"),
                            (":tabnew [path]", "open a tab (here or at path)"),
                            (":tabclose", "close tab"),
                            (":settings", "settings window (also ⌘,)"),
                            (":wallpaper", "set the image as desktop picture"),
                            (":zip", "compress into <name>.zip"),
                            (":config", "edit the config file"),
                            (":source", "reload the config file"),
                            (":q", "quit"),
                        ] {
                            ui.label(RichText::new(cmd).monospace().color(self.colors.mark));
                            ui.label(desc);
                            ui.end_row();
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new("Counts work like vim: 5j, 10G, 3gg.  Here j / k, Ctrl-d / Ctrl-u, gg / G scroll; Esc or ? closes.").weak());
                    ui.label(
                        RichText::new("In prompts: ←/→, C-a/C-e home/end, C-w delete word, C-u clear to start. In : and /, ↑/↓ recall earlier lines; in :, Tab / S-Tab complete.")
                            .weak(),
                    );
                    ui.label(RichText::new(format!("Config: {}", tilde(&config::path()))).weak());
                    if !self.config_warnings.is_empty() {
                        ui.add_space(8.0);
                        ui.colored_label(self.colors.cut, "Config problems:");
                        for w in &self.config_warnings {
                            ui.label(RichText::new(format!("• {w}")).color(self.colors.cut));
                        }
                    }
                });
            });
    }
}

/// Vim-style scrolling for the help and Settings windows: how far a key
/// scrolls them, in egui's sign (positive moves the content down, i.e.
/// scrolls up). `gg` / `G` go to the top / bottom.
fn scroll_key(token: &str, ctx: &Context) -> Option<f32> {
    let page = (ctx.content_rect().height() - 200.0).max(200.0);
    let far = 1.0e6;
    Some(match token {
        "j" | "<Down>" => -ROW_HEIGHT * 2.0,
        "k" | "<Up>" => ROW_HEIGHT * 2.0,
        "<C-d>" => -page / 2.0,
        "<C-u>" => page / 2.0,
        "<C-f>" | "<PageDown>" | "<Space>" => -page,
        "<C-b>" | "<PageUp>" => page,
        "g" | "<Home>" => far,
        "G" | "<End>" => -far,
        _ => return None,
    })
}

/// One key press. `typed` is what it typed in the current keyboard layout;
/// `latin` what the same key types on a US keyboard, set only when the
/// layout is not a Latin one (Ukrainian, Japanese …), so that shortcuts
/// work without switching back to English.
#[derive(Debug, Clone, PartialEq)]
struct KeyToken {
    typed: Option<String>,
    latin: Option<String>,
}

impl KeyToken {
    fn typed(token: String) -> Self {
        KeyToken {
            typed: Some(token),
            latin: None,
        }
    }

    /// The token to look up in the keymap. A letter of another alphabet
    /// that the config binds itself (`down = "о"`) stays as typed.
    fn shortcut(self, bound: impl Fn(&str) -> bool) -> Option<String> {
        match &self.typed {
            Some(t) if !t.is_ascii() && bound(t) => self.typed,
            _ => self.latin.or(self.typed),
        }
    }
}

/// Turn a frame's input events into key tokens: printable characters come
/// from Text events (so `G`, `?`, `:` respect the keyboard layout),
/// everything else from Key events. `non_latin` tells whether the keyboard
/// is set to a layout or input method without Latin letters.
fn key_tokens(events: &[egui::Event], non_latin: impl Fn() -> bool) -> Vec<KeyToken> {
    let mut out = Vec::new();
    // The key a Text event comes from is the Key event just before it.
    let mut last: Option<(Key, Modifiers)> = None;
    for (i, ev) in events.iter().enumerate() {
        match ev {
            egui::Event::Text(t) => {
                let key = last.take().filter(|(_, m)| !m.alt);
                let mut chars = t.chars();
                let single = chars.next().filter(|_| chars.next().is_none());
                let latin = match (key, single) {
                    (Some((key, m)), Some(c)) if is_foreign(c) || non_latin() => {
                        us_key(key, c.is_uppercase() || (m.shift && !c.is_lowercase()))
                    }
                    _ => None,
                };
                for c in t.chars() {
                    out.push(KeyToken {
                        typed: Some(char_token(c)),
                        latin: latin.map(char_token),
                    });
                }
            }
            egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } => {
                last = physical_key.map(|k| (k, *modifiers));
                if let Some(token) = special_key(*key, *modifiers) {
                    out.push(KeyToken::typed(token));
                    continue;
                }
                // An input method may keep the text to itself.
                let silent = !matches!(events.get(i + 1), Some(egui::Event::Text(_)));
                let plain = !modifiers.alt && !modifiers.ctrl && !modifiers.command;
                if silent && plain {
                    let latin = physical_key.and_then(|k| us_key(k, modifiers.shift));
                    if let Some(c) = latin.filter(|_| non_latin()) {
                        out.push(KeyToken {
                            typed: None,
                            latin: Some(char_token(c)),
                        });
                    }
                }
            }
            _ => last = None,
        }
    }
    out
}

fn char_token(c: char) -> String {
    match c {
        ' ' => "<Space>".into(),
        c => c.to_string(),
    }
}

/// A character from outside the Latin alphabets: Cyrillic, kana … and the
/// yen sign Japanese input types for a backslash. `é` or `ß` are not.
fn is_foreign(c: char) -> bool {
    c > '\u{24f}' || c == '¥'
}

/// What a key types on a US keyboard.
fn us_key(key: Key, shift: bool) -> Option<char> {
    let name = key.name();
    if let (1, Some(c)) = (name.len(), name.chars().next()) {
        if c.is_ascii_alphabetic() {
            return Some(if shift {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            });
        }
    }
    let (plain, shifted) = match key {
        Key::Space => (' ', ' '),
        Key::Num0 => ('0', ')'),
        Key::Num1 => ('1', '!'),
        Key::Num2 => ('2', '@'),
        Key::Num3 => ('3', '#'),
        Key::Num4 => ('4', '$'),
        Key::Num5 => ('5', '%'),
        Key::Num6 => ('6', '^'),
        Key::Num7 => ('7', '&'),
        Key::Num8 => ('8', '*'),
        Key::Num9 => ('9', '('),
        Key::Backtick => ('`', '~'),
        Key::Minus => ('-', '_'),
        Key::Equals => ('=', '+'),
        Key::Plus => ('+', '+'),
        Key::OpenBracket => ('[', '{'),
        Key::CloseBracket => (']', '}'),
        Key::Backslash => ('\\', '|'),
        Key::Semicolon => (';', ':'),
        Key::Quote => ('\'', '"'),
        Key::Comma => (',', '<'),
        Key::Period => ('.', '>'),
        Key::Slash => ('/', '?'),
        _ => return None,
    };
    Some(if shift { shifted } else { plain })
}

/// Whether the keyboard is set to a layout without Latin letters.
fn non_latin_input() -> bool {
    #[cfg(target_os = "macos")]
    return crate::macos::non_latin_layout();
    #[cfg(not(target_os = "macos"))]
    false
}

fn special_key(key: Key, m: Modifiers) -> Option<String> {
    let name = key.name();
    if name.len() == 1 && name.chars().all(|c| c.is_ascii_alphabetic()) && !m.alt {
        if m.ctrl {
            return Some(format!("<C-{}>", name.to_ascii_lowercase()));
        }
        if m.mac_cmd {
            return Some(format!("<D-{}>", name.to_ascii_lowercase()));
        }
    }
    let name = match key {
        Key::Escape => "<Esc>",
        Key::Enter => "<CR>",
        Key::Backspace => "<BS>",
        Key::Tab => "<Tab>",
        Key::Delete => "<Del>",
        Key::ArrowUp => "<Up>",
        Key::ArrowDown => "<Down>",
        Key::ArrowLeft => "<Left>",
        Key::ArrowRight => "<Right>",
        Key::PageUp => "<PageUp>",
        Key::PageDown => "<PageDown>",
        Key::Home => "<Home>",
        Key::End => "<End>",
        _ => return None,
    };
    Some(name.into())
}

/// Syntax-highlighted lines (or plain ones) with a dim line-number gutter.
fn highlighted_job(ui: &Ui, lines: &[Vec<crate::preview::Span>]) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let font = FontId::monospace(12.5);
    let normal = ui.visuals().text_color();
    let gutter = ui.visuals().weak_text_color().gamma_multiply(0.6);
    let width = lines.len().to_string().len();
    let mut job = LayoutJob::default();
    for (i, line) in lines.iter().enumerate() {
        job.append(
            &format!("{:>width$}  ", i + 1),
            0.0,
            TextFormat::simple(font.clone(), gutter),
        );
        for span in line {
            let color = span
                .color
                .map_or(normal, |[r, g, b]| Color32::from_rgb(r, g, b));
            job.append(&span.text, 0.0, TextFormat::simple(font.clone(), color));
        }
        job.append("\n", 0.0, TextFormat::simple(font.clone(), normal));
    }
    job
}

fn config_stamp() -> Option<SystemTime> {
    std::fs::metadata(config::path())
        .and_then(|m| m.modified())
        .ok()
}

/// Seconds left, as "40s", "3m 05s" or "1h 12m".
fn short_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

/// Draw an image with rounded corners and a soft shadow, as large as fits
/// but never bigger than its own pixels. Centered; at the top of the space
/// unless `center_vertically`.
fn paint_image(
    ui: &mut Ui,
    tex: egui::TextureId,
    pixels: egui::Vec2,
    center_vertically: bool,
    dark: bool,
) {
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    let avail = area.shrink(8.0);
    let natural = pixels / ui.ctx().pixels_per_point();
    if natural.x <= 0.0 || natural.y <= 0.0 || avail.width() <= 0.0 || avail.height() <= 0.0 {
        return;
    }
    let scale = (avail.width() / natural.x)
        .min(avail.height() / natural.y)
        .min(1.0);
    let size = natural * scale;
    let top = if center_vertically {
        avail.center().y - size.y / 2.0
    } else {
        avail.top()
    };
    let rect = egui::Rect::from_min_size(egui::pos2(avail.center().x - size.x / 2.0, top), size);
    let radius = 10.0_f32.min(size.min_elem() / 4.0);
    let shadow = egui::Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 120 } else { 45 }),
    };
    ui.painter().add(shadow.as_shape(rect, radius));
    egui::Image::new(egui::load::SizedTexture::new(tex, size))
        .corner_radius(radius)
        .paint_at(ui, rect);
    let edge = if dark {
        Color32::from_white_alpha(14)
    } else {
        Color32::from_black_alpha(20)
    };
    ui.painter().rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );
}

/// A key name in a small rounded box, for hints.
fn key_chip(ui: &mut Ui, keys: &str, p: &Palette) {
    egui::Frame::NONE
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0, p.border))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(keys).monospace().size(11.5).color(p.text));
        });
}

fn plural_files(n: usize) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{n} files")
    }
}

/// `/Users/me/x` → `~/x`, for display.
fn tilde(p: &Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `ScrollArea::show_rows` (only the visible rows are built), which can also
/// scroll to row `follow.0` even though that row may not be built yet.
fn show_list(
    ui: &mut Ui,
    area: ScrollArea,
    row_height: f32,
    rows: usize,
    follow: Option<(usize, Option<egui::Align>)>,
    add_rows: impl FnOnce(&mut Ui, std::ops::Range<usize>),
) {
    area.show_rows(ui, row_height, rows, |ui, range| {
        if let Some((row, align)) = follow.filter(|(row, _)| *row < rows) {
            let step = row_height + ui.spacing().item_spacing.y;
            let top = ui.max_rect().top() + (row as f32 - range.start as f32) * step;
            let rect = egui::Rect::from_min_size(
                egui::pos2(ui.max_rect().left(), top),
                egui::vec2(ui.available_width(), row_height),
            );
            ui.scroll_to_rect(rect, align);
        }
        add_rows(ui, range);
    });
}

#[derive(Default, Clone, Copy)]
struct RowStyle {
    /// Row is under the cursor.
    selected: bool,
    /// Row is in the focused (middle) pane.
    active: bool,
    marked: bool,
    show_size: bool,
    /// In the clipboard: Some(false) = yanked, Some(true) = cut.
    clip: Option<bool>,
    /// Extra left space, for nesting (archive contents).
    indent: f32,
    /// List view: date, size and kind columns on the right.
    list: bool,
    /// List view: every other row is shaded.
    stripe: bool,
    /// For folders: how many items they hold, when known.
    items: Option<usize>,
    /// For folders: the size of everything inside, when counted.
    dir_size: Option<DirSize>,
}

/// A folder's size for the Size column: "16.2G", "3.1G…" while counting.
fn dir_size_text(size: Option<DirSize>) -> Option<String> {
    match size? {
        DirSize::Done(b) => Some(human_size(b)),
        DirSize::Counting(0) => None,
        DirSize::Counting(b) => Some(format!("{}…", human_size(b))),
    }
}

/// Where the detail columns of a row go: the name, then (as width allows)
/// the date, the size and the kind.
struct ListCols {
    /// The name ends here.
    name_end: f32,
    date_x: Option<f32>,
    /// Sizes are right-aligned to this.
    size_right: f32,
    kind_x: Option<f32>,
    kind_w: f32,
}

fn list_cols(rect: egui::Rect) -> ListCols {
    let w = rect.width();
    let right = rect.right() - 10.0;
    let kind_w = if w >= 720.0 { 150.0 } else { 0.0 };
    let date_w = if w >= 500.0 { 150.0 } else { 0.0 };
    let kind_x = (kind_w > 0.0).then_some(right - kind_w);
    let size_right = kind_x.map_or(right, |x| x - 20.0);
    let size_left = size_right - LIST_SIZE_W;
    let date_x = (date_w > 0.0).then_some(size_left - date_w + 20.0);
    ListCols {
        name_end: date_x.unwrap_or(size_left) - 12.0,
        date_x,
        size_right,
        kind_x,
        kind_w,
    }
}

/// Column titles above the file list, lined up with `entry_row`. Click
/// one to sort by it (again to reverse); the current order has an arrow.
fn list_header(ui: &mut Ui, colors: &Colors, sort: crate::fs::Sort) -> Option<crate::fs::SortBy> {
    use crate::fs::SortBy;
    let (full, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::hover());
    let rect = full.shrink2(egui::vec2(4.0, 0.0));
    let c = list_cols(rect);
    let p = colors.palette;
    let font = FontId::proportional(12.5);
    let mut picked = None;
    let size_left = c.size_right - LIST_SIZE_W;
    let mut cols = vec![(
        SortBy::Name,
        "Name",
        rect.left() + 34.0,
        Align2::LEFT_CENTER,
        rect.left()..=c.name_end,
    )];
    if let Some(x) = c.date_x {
        cols.push((
            SortBy::Modified,
            "Modified",
            x,
            Align2::LEFT_CENTER,
            c.name_end..=size_left + 20.0,
        ));
    }
    let size_start = if c.date_x.is_some() {
        size_left + 20.0
    } else {
        c.name_end
    };
    cols.push((
        SortBy::Size,
        "Size",
        c.size_right,
        Align2::RIGHT_CENTER,
        size_start..=c.size_right + 8.0,
    ));
    if let Some(x) = c.kind_x {
        cols.push((
            SortBy::Kind,
            "Kind",
            x,
            Align2::LEFT_CENTER,
            c.size_right + 8.0..=rect.right(),
        ));
    }
    for (by, label, x, align, xs) in cols {
        let area = egui::Rect::from_x_y_ranges(xs, rect.y_range());
        let resp = ui
            .interact(
                area,
                ui.scope_id().with(("list_header", label)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = sort.by == by;
        let color = if active || resp.hovered() {
            p.text
        } else {
            p.weak
        };
        let text = if active {
            // The arrow shows the order on screen: ↑ = A→Z, oldest or smallest first.
            let natural_up = matches!(by, SortBy::Name | SortBy::Kind);
            let up = natural_up != sort.reverse;
            format!("{label} {}", if up { "↑" } else { "↓" })
        } else {
            label.to_string()
        };
        ui.painter().text(
            egui::pos2(x, rect.center().y),
            align,
            text,
            font.clone(),
            color,
        );
        if resp.clicked() {
            picked = Some(by);
        }
    }
    ui.painter().hline(
        full.x_range(),
        full.bottom() - 0.5,
        egui::Stroke::new(1.0, p.border),
    );
    picked
}

/// One tile of the grid view: a thumbnail (or a big icon) with the name
/// under it, up to two lines.
fn grid_tile(
    ui: &Ui,
    rect: egui::Rect,
    resp: &egui::Response,
    e: &Entry,
    style: RowStyle,
    thumb: Option<&egui::TextureHandle>,
    colors: &Colors,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = &colors.palette;
    let painter = ui.painter();
    let cell = rect.shrink(4.0);
    let radius = 10.0;
    if style.selected {
        painter.rect_filled(cell, radius, p.selection);
        if style.marked {
            painter.rect_stroke(
                cell,
                radius,
                egui::Stroke::new(1.5, colors.mark),
                egui::StrokeKind::Inside,
            );
        }
    } else if style.marked {
        painter.rect_filled(cell, radius, colors.mark.gamma_multiply(0.16));
    } else if resp.hovered() {
        painter.rect_filled(cell, radius, p.hover);
    }
    if let Some(cut) = style.clip {
        let c = if cut { colors.cut } else { colors.yank };
        painter.circle_filled(cell.right_top() + egui::vec2(-9.0, 9.0), 3.5, c);
    }
    let dim = e.is_hidden() || style.clip == Some(true);
    let fade = |c: Color32| if dim { c.gamma_multiply(0.55) } else { c };

    // Picture area: the top 60 points of the tile.
    let pic = egui::Rect::from_center_size(
        egui::pos2(cell.center().x, cell.top() + 36.0),
        egui::vec2(cell.width() - 20.0, 56.0),
    );
    let kind = Kind::of(&e.name, e.is_dir);
    if let Some(tex) = thumb {
        let size = tex.resolution_vec2();
        let scale = (pic.width() / size.x).min(pic.height() / size.y).min(1.0);
        let img = egui::Rect::from_center_size(pic.center(), size * scale);
        let tint = fade(Color32::WHITE);
        egui::Image::new((tex.id(), img.size()))
            .corner_radius(4)
            .tint(tint)
            .paint_at(ui, img);
        painter.rect_stroke(
            img,
            4.0,
            egui::Stroke::new(1.0, p.border),
            egui::StrokeKind::Outside,
        );
    } else {
        let icon = egui::Rect::from_center_size(pic.center(), egui::vec2(44.0, 44.0));
        style::paint_icon(painter, icon, kind, fade(colors.icon(kind)));
    }

    let color = if style.selected {
        p.selection_text
    } else if style.marked {
        colors.mark
    } else if e.is_dir {
        colors.dir
    } else if e.is_symlink {
        colors.link
    } else {
        p.text
    };
    let mut job = egui::text::LayoutJob::single_section(
        e.name.clone(),
        egui::TextFormat::simple(FontId::proportional(12.5), fade(color)),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: cell.width() - 12.0,
        max_rows: 2,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    job.halign = Align::Center;
    let galley = painter.layout_job(job);
    let name_bottom = cell.top() + 70.0 + galley.size().y;
    painter.galley(
        egui::pos2(cell.center().x, cell.top() + 70.0),
        galley,
        color,
    );

    // Under the name: the size (a folder's once counted, else its items).
    let caption = if !style.show_size {
        None
    } else if e.is_dir {
        dir_size_text(style.dir_size).or_else(|| style.items.map(plural_items))
    } else {
        Some(human_size(e.size))
    };
    if let Some(text) = caption {
        let weak = if style.selected {
            p.selection_text.gamma_multiply(0.7)
        } else {
            p.weak
        };
        painter.text(
            egui::pos2(cell.center().x, name_bottom + 1.0),
            Align2::CENTER_TOP,
            text,
            FontId::proportional(11.0),
            fade(weak),
        );
    }
}

/// Width of the details column in the big preview.
const QL_SIDE: f32 = 320.0;

/// The big preview's window size for `preview`, within `max`: room for the
/// content (a grid of tiles, the picture, the lines of text) plus the
/// header, footer and details. None while loading.
fn quick_look_size(preview: &Preview, max: egui::Vec2) -> Option<egui::Vec2> {
    const CHROME_H: f32 = 52.0 + 48.0; // header + footer
    const PAD: f32 = 40.0; // the content's margin
    let content = match preview {
        Preview::Loading => return None,
        Preview::Dir(entries) if !entries.is_empty() => {
            let n = entries.len() as f32;
            let fit = ((max.x - QL_SIDE - PAD) / TILE_W).floor().max(1.0);
            let cols = (n.sqrt() * 1.5).ceil().clamp(4.0, 8.0).min(fit);
            let rows = (n / cols).ceil();
            egui::vec2(cols * TILE_W, rows * TILE_H)
        }
        Preview::Image {
            original: (w, h), ..
        } => {
            let room = egui::vec2(max.x - QL_SIDE - PAD, max.y - CHROME_H - PAD);
            let (w, h) = (*w as f32, *h as f32);
            let scale = (room.x / w).min(room.y / h).min(1.0);
            egui::vec2(w * scale, h * scale)
        }
        Preview::Text { lines, .. } => {
            let longest = lines
                .iter()
                .map(|l| l.iter().map(|s| s.text.chars().count()).sum::<usize>())
                .max()
                .unwrap_or(0);
            let digits = lines.len().to_string().len();
            egui::vec2(
                ((longest + digits + 3) as f32 * 7.6).clamp(480.0, 1000.0),
                lines.len() as f32 * 17.0,
            )
        }
        Preview::Hex(dump) => egui::vec2(640.0, dump.lines().count() as f32 * 16.0),
        Preview::Archive(listing) => egui::vec2(640.0, listing.items.len() as f32 * 24.0 + 40.0),
        _ => egui::vec2(480.0, 240.0),
    };
    // The details card needs about 300 points of height beside it.
    let w = content.x + PAD + QL_SIDE;
    let h = content.y.max(300.0) + PAD + CHROME_H;
    Some(egui::vec2(w.clamp(720.0, max.x), h.clamp(420.0, max.y)))
}

/// "1 item", "12 items".
fn plural_items(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

/// "Today 14:05", "Yesterday 09:12", "3 Dec 2026 18:40".
fn list_date(t: SystemTime) -> Option<String> {
    let tz = jiff::tz::TimeZone::system();
    let when = jiff::Timestamp::try_from(t)
        .ok()?
        .to_zoned_datetime(tz.clone());
    let today = jiff::Timestamp::now().to_zoned_datetime(tz).date();
    let day = when.date();
    let time = when.strftime("%H:%M");
    Some(if day == today {
        format!("Today {time}")
    } else if today.yesterday().ok() == Some(day) {
        format!("Yesterday {time}")
    } else {
        when.strftime("%-d %b %Y %H:%M").to_string()
    })
}

/// What a drag carries: the files, by path.
struct DragFiles {
    paths: Vec<PathBuf>,
}

/// Start dragging from a row or tile: the marked files when the row is
/// one of them, otherwise just that file.
fn drag_source(resp: &egui::Response, app: &App, path: &Path) {
    if resp.drag_started() {
        let paths = if app.is_marked(path) {
            let mut v: Vec<PathBuf> = app.marks.iter().cloned().collect();
            v.sort();
            v
        } else {
            vec![path.to_path_buf()]
        };
        egui::DragAndDrop::set_payload(&resp.ctx, DragFiles { paths });
    }
}

/// A small hard-disk icon for the Places sidebar.
fn paint_disk_icon(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let body = egui::Rect::from_center_size(
        rect.center(),
        egui::vec2(rect.width(), rect.height() * 0.62),
    );
    painter.rect(
        body,
        3.0,
        color.gamma_multiply(0.25),
        egui::Stroke::new(1.3, color),
        egui::StrokeKind::Middle,
    );
    painter.circle_filled(body.right_center() - egui::vec2(3.5, 0.0), 1.4, color);
}

/// The eject symbol: a triangle over a bar.
fn paint_eject_icon(painter: &egui::Painter, c: egui::Pos2, color: Color32) {
    painter.add(egui::Shape::convex_polygon(
        vec![
            c + egui::vec2(0.0, -5.0),
            c + egui::vec2(5.0, 1.0),
            c + egui::vec2(-5.0, 1.0),
        ],
        color,
        egui::Stroke::NONE,
    ));
    painter.rect_filled(
        egui::Rect::from_min_max(c + egui::vec2(-5.0, 3.0), c + egui::vec2(5.0, 4.6)),
        0.5,
        color,
    );
}

/// The little pictures on the view switcher, drawn with lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolIcon {
    Sidebar,
    Back,
    Forward,
    Up,
    Gear,
}

/// The toolbar icons, drawn with strokes like the view icons.
fn paint_tool_icon(painter: &egui::Painter, c: egui::Pos2, icon: ToolIcon, color: Color32) {
    let stroke = egui::Stroke::new(1.6, color);
    let pt = |x: f32, y: f32| c + egui::vec2(x, y);
    match icon {
        ToolIcon::Sidebar => {
            let r = egui::Rect::from_center_size(c, egui::vec2(15.0, 13.0));
            painter.rect_stroke(r, 3.0, stroke, egui::StrokeKind::Middle);
            painter.line_segment([pt(-2.5, -6.5), pt(-2.5, 6.5)], stroke);
        }
        ToolIcon::Back | ToolIcon::Forward | ToolIcon::Up => {
            // An arrow pointing left; the others are it turned.
            let turn = |x: f32, y: f32| match icon {
                ToolIcon::Back => pt(x, y),
                ToolIcon::Forward => pt(-x, y),
                _ => pt(y, x),
            };
            painter.line_segment([turn(-6.0, 0.0), turn(6.0, 0.0)], stroke);
            painter.line_segment([turn(-6.0, 0.0), turn(-1.0, -5.0)], stroke);
            painter.line_segment([turn(-6.0, 0.0), turn(-1.0, 5.0)], stroke);
        }
        ToolIcon::Gear => {
            painter.circle_stroke(c, 4.6, stroke);
            painter.circle_stroke(c, 1.8, stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let d = egui::vec2(a.cos(), a.sin());
                painter.line_segment([c + d * 4.6, c + d * 7.2], egui::Stroke::new(2.2, color));
            }
        }
    }
}

fn paint_view_icon(painter: &egui::Painter, c: egui::Pos2, view: View, color: Color32) {
    let stroke = egui::Stroke::new(1.4, color);
    match view {
        View::Grid => {
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let r = egui::Rect::from_center_size(
                    c + egui::vec2(dx * 3.6, dy * 3.6),
                    egui::vec2(5.4, 5.4),
                );
                painter.rect_stroke(r, 1.5, stroke, egui::StrokeKind::Middle);
            }
        }
        View::Split => {
            for dx in [-4.0, 4.0] {
                let r =
                    egui::Rect::from_center_size(c + egui::vec2(dx, 0.0), egui::vec2(6.6, 12.0));
                painter.rect_stroke(r, 1.5, stroke, egui::StrokeKind::Middle);
            }
        }
        View::Columns => {
            let r = egui::Rect::from_center_size(c, egui::vec2(15.0, 12.0));
            painter.rect_stroke(r, 2.0, stroke, egui::StrokeKind::Middle);
            for dx in [-2.5, 2.5] {
                painter.line_segment(
                    [
                        egui::pos2(c.x + dx, r.top()),
                        egui::pos2(c.x + dx, r.bottom()),
                    ],
                    stroke,
                );
            }
        }
    }
}

/// One full-width, clickable row for a file or folder: a rounded pill when
/// selected, a colored icon, the name, and the size on the right.
fn entry_row(ui: &mut Ui, e: &Entry, style: RowStyle, colors: &Colors) -> egui::Response {
    let (full, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        Sense::click_and_drag(),
    );
    if !ui.is_rect_visible(full) {
        return resp;
    }
    let rect = full.shrink2(egui::vec2(4.0, 1.5));
    let p = &colors.palette;
    let painter = ui.painter();
    let radius = 7.0;
    if style.selected {
        let fill = if style.active { p.selection } else { p.surface };
        painter.rect_filled(rect, radius, fill);
        if style.marked {
            painter.rect_stroke(
                rect,
                radius,
                egui::Stroke::new(1.0, colors.mark),
                egui::StrokeKind::Inside,
            );
        }
    } else if style.marked {
        painter.rect_filled(rect, radius, colors.mark.gamma_multiply(0.16));
    } else if resp.hovered() {
        painter.rect_filled(rect, radius, p.hover);
    } else if style.stripe {
        painter.rect_filled(rect, radius, p.surface.gamma_multiply(0.55));
    }
    let bar_color = if style.marked {
        Some(colors.mark)
    } else {
        style
            .clip
            .map(|cut| if cut { colors.cut } else { colors.yank })
    };
    if let Some(c) = bar_color {
        let bar = egui::Rect::from_min_size(
            rect.min + egui::vec2(0.0, 5.0),
            egui::vec2(3.0, rect.height() - 10.0),
        );
        painter.rect_filled(bar, 1.5, c);
    }

    let mut color = if style.marked && !style.selected {
        colors.mark
    } else if e.is_dir {
        colors.dir
    } else if e.is_symlink {
        colors.link
    } else {
        p.text
    };
    if style.selected && style.active {
        color = p.selection_text;
    }
    let dim = e.is_hidden() || style.clip == Some(true);
    if dim {
        color = color.gamma_multiply(0.55);
    }

    let kind = Kind::of(&e.name, e.is_dir);
    let mut icon_color = colors.icon(kind);
    if dim {
        icon_color = icon_color.gamma_multiply(0.55);
    }
    let icon_rect = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(18.0 + style.indent, 0.0),
        egui::vec2(15.0, 15.0),
    );
    style::paint_icon(painter, icon_rect, kind, icon_color);

    let font = FontId::proportional(14.0);
    let detail_color = if style.selected && style.active {
        p.selection_text.gamma_multiply(0.7)
    } else {
        p.weak
    };
    if style.list {
        let c = list_cols(rect);
        let name_left = rect.left() + 34.0;
        let mut job = egui::text::LayoutJob::simple_singleline(e.name.clone(), font.clone(), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((c.name_end - name_left).max(10.0));
        let galley = painter.layout_job(job);
        painter.galley(
            egui::pos2(name_left, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        let y = rect.center().y;
        let small = FontId::proportional(13.0);
        if let (Some(x), Some(date)) = (c.date_x, e.modified.and_then(list_date)) {
            painter.text(
                egui::pos2(x, y),
                Align2::LEFT_CENTER,
                date,
                small.clone(),
                detail_color,
            );
        }
        let size = match (e.is_dir, style.items) {
            (true, _) if dir_size_text(style.dir_size).is_some() => {
                dir_size_text(style.dir_size).unwrap_or_default()
            }
            (true, Some(n)) => plural_items(n),
            (true, None) => "—".to_string(),
            (false, _) => human_size(e.size),
        };
        painter.text(
            egui::pos2(c.size_right, y),
            Align2::RIGHT_CENTER,
            size,
            small.clone(),
            detail_color,
        );
        if let Some(x) = c.kind_x {
            let mut job = egui::text::LayoutJob::simple_singleline(
                kind.describe(&e.name),
                small,
                detail_color,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(c.kind_w - 8.0);
            let galley = painter.layout_job(job);
            painter.galley(
                egui::pos2(x, y - galley.size().y / 2.0),
                galley,
                detail_color,
            );
        }
        return resp;
    }
    let size_text = if !style.show_size {
        None
    } else if e.is_dir {
        dir_size_text(style.dir_size)
    } else {
        Some(human_size(e.size))
    };
    let size_width = size_text.as_ref().map_or(0.0, |t| {
        painter
            .layout_no_wrap(t.clone(), font.clone(), p.weak)
            .size()
            .x
            + 20.0
    });
    // Cut long names with "…" instead of running under the size column.
    let name_left = rect.left() + 34.0 + style.indent;
    let max_width = (rect.right() - 10.0 - size_width - name_left).max(10.0);
    let mut job = egui::text::LayoutJob::simple_singleline(e.name.clone(), font.clone(), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let galley = painter.layout_job(job);
    painter.galley(
        egui::pos2(name_left, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    if let Some(t) = size_text {
        let size_color = if style.selected && style.active {
            p.selection_text.gamma_multiply(0.7)
        } else {
            p.weak
        };
        painter.text(
            rect.right_center() - egui::vec2(10.0, 0.0),
            Align2::RIGHT_CENTER,
            t,
            font,
            size_color,
        );
    }
    resp
}

/// Only the app bundle keeps running without a window: a bare binary started
/// from a terminal would otherwise keep the terminal busy with no window.
fn can_hide() -> bool {
    cfg!(target_os = "macos") && crate::launched_as_app()
}

impl Gui {
    fn close_window(&mut self, ctx: &Context) {
        if can_hide() {
            #[cfg(target_os = "macos")]
            crate::macos::close_window(ctx);
        } else {
            self.quit(ctx);
        }
    }

    fn quit(&mut self, ctx: &Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl eframe::App for Gui {
    /// After a drag out of the window, macOS keeps the mouse-up; tell egui
    /// the button is up again, or it would think the drag goes on.
    fn raw_input_hook(&mut self, ctx: &Context, raw_input: &mut egui::RawInput) {
        // Files dragged out of the window: hand them to macOS here, before
        // egui sees the pointer leave (it would cancel its own drag).
        #[cfg(target_os = "macos")]
        if self.dragging_out.is_none() {
            if let Some(files) = egui::DragAndDrop::payload::<DragFiles>(ctx) {
                let rect = raw_input.screen_rect.unwrap_or(ctx.content_rect());
                let leaving = raw_input.events.iter().any(|e| match e {
                    egui::Event::PointerGone => true,
                    egui::Event::PointerMoved(p) => !rect.contains(*p),
                    _ => false,
                });
                if leaving
                    && ctx.input(|i| i.pointer.primary_down())
                    && crate::macos::drag_out(ctx, &files.paths)
                {
                    egui::DragAndDrop::clear_payload(ctx);
                    self.dragging_out = ctx
                        .input(|i| i.pointer.latest_pos())
                        .or(Some(rect.center()));
                }
            }
        }
        #[cfg(target_os = "macos")]
        if self.dragging_out.is_some() && crate::macos::take_drag_ended() {
            let pos = self.dragging_out.take().unwrap_or_default();
            raw_input.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            });
            raw_input.events.push(egui::Event::PointerGone);
        }
        let _ = raw_input;
    }

    /// Transparent, so `theme.opacity` can show the desktop; the panels
    /// paint the background themselves.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.follow_system_theme(&ctx);
        // Applied here rather than with the config: the window has to exist.
        if self.blur_applied != Some(self.blur) {
            #[cfg(target_os = "macos")]
            crate::macos::set_blur(self.blur);
            self.blur_applied = Some(self.blur);
        }
        // Keyboard-first: never let egui widgets hold focus, otherwise
        // Space/Enter would "click" a focused widget instead of reaching us.
        // (The bulk-rename editor is the one exception: it needs typing focus.)
        if self.mode != Mode::BulkRename && self.settings.is_none() {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        if self.app.poll_tasks() {
            self.scroll_to_cursor = true;
        }
        self.app.poll_previews();
        self.thumbs.poll(&ctx);
        self.ql_thumbs.poll(&ctx);
        if self.view == View::Split {
            self.app.ensure_other();
        }
        self.auto_reload(&ctx);
        self.drop_zones.borrow_mut().clear();
        self.dir_items
            .update(&self.app.cwd, &self.app.entries, self.app.show_hidden, &ctx);
        self.want_dir_sizes();
        let sizes = self.dir_sizes.clone();
        self.app.apply_dir_sizes(|p| match sizes.get(p) {
            Some(DirSize::Done(b)) => Some(b),
            _ => None,
        });
        if let (View::Split, Some(o)) = (self.view, &self.app.other) {
            self.other_items
                .update(o.cwd(), &o.entries, self.app.show_hidden, &ctx);
        }
        self.watch_config(&ctx);
        // Wake once a second even when idle, so a saved config applies
        // while your editor is still in front.
        ctx.request_repaint_after(Duration::from_secs(1));
        if self.app.has_tasks() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(f) = &mut self.finder {
            f.poll();
            if f.is_loading() {
                ctx.request_repaint_after(Duration::from_millis(50));
            } else if self.finder_accept {
                self.accept_finder();
            }
        }
        // The red close button only closes the window, like q; Q, :q and ⌘Q quit.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && can_hide() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_window(&ctx);
        }
        self.handle_keys(&ctx);

        let mut clicks = Vec::new();
        let width = ui.available_width();

        let p = self.colors.palette;
        let frame = |fill, x, y| {
            egui::Frame::NONE
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(x, y))
        };
        if self.own_titlebar() {
            egui::Panel::top("titlebar")
                .frame(egui::Frame::NONE.fill(p.bg))
                .show_separator_line(false)
                .exact_size(TITLEBAR_HEIGHT / ctx.zoom_factor())
                .show(ui, |ui| self.titlebar(ui));
        }
        egui::Panel::top("path_bar")
            .frame(frame(p.bg, 10, 8))
            .show(ui, |ui| {
                clicks.extend(self.path_bar(ui));
            });
        self.update_free_space();
        egui::Panel::bottom("status_bar")
            .frame(frame(p.bg, 10, 6))
            .show(ui, |ui| self.status_bar(ui));
        // Same 1:4:3 proportions yazi uses by default; panes are resizable.
        // egui remembers a panel's width in points. When the window width
        // changes, forget it so the panes are laid out again from their
        // proportions; otherwise a window that opens small and is then
        // enlarged (as tiling window managers do) keeps tiny side panes.
        let resized = (width - self.layout_width).abs() > 0.5;
        if resized {
            ctx.data_mut(|d| d.remove_by_type::<egui::containers::panel::PanelState>());
            self.layout_width = width;
        }
        let [left_frac, right_frac] = self.pane_frac;
        // Places shows in every view; the parent folder pane belongs to
        // the columns view only.
        if self.left_places {
            self.refresh_places(false);
        }
        let left = (self.sidebar && (self.left_places || self.view == View::Columns)).then(|| {
            let default = if self.left_places {
                (width * left_frac).max(170.0)
            } else {
                width * left_frac
            };
            egui::Panel::left("parent")
                .resizable(true)
                .default_size(default)
                .frame(frame(p.side, 4, 6))
                .show(ui, |ui| {
                    // egui keeps a panel only as wide as what's drawn in
                    // it; claim the whole width so it never shrinks.
                    ui.set_min_width(ui.available_width());
                    if self.left_places {
                        clicks.extend(self.places_pane(ui));
                    } else {
                        clicks.extend(self.parent_pane(ui));
                    }
                })
        });
        let right = (self.view != View::Split).then(|| {
            egui::Panel::right("preview")
                .resizable(true)
                .default_size(width * right_frac)
                .frame(frame(p.side, 12, 10))
                .show(ui, |ui| {
                    // An empty folder has nothing to preview; keep the
                    // pane its width anyway.
                    ui.set_min_width(ui.available_width());
                    clicks.extend(self.preview_pane(ui))
                })
        });
        // Remember widths the user drags to, as proportions.
        if !resized && width > 0.0 {
            if let Some(left) = &left {
                self.pane_frac[0] = left.response.rect.width() / width;
            }
            if let Some(right) = &right {
                self.pane_frac[1] = right.response.rect.width() / width;
            }
        }
        let mut rows = self.page_rows;
        egui::CentralPanel::default()
            .frame(frame(p.bg, 6, 6))
            .show(ui, |ui| {
                rows = match self.view {
                    // Ctrl-d / Ctrl-f move by whole screens of tiles.
                    View::Grid => {
                        (ui.available_height() / TILE_H).max(1.0) as usize * self.grid_cols
                    }
                    // header row (split: plus the folder title)
                    View::Split => ((ui.available_height() - 60.0) / ROW_HEIGHT).max(1.0) as usize,
                    _ => (ui.available_height() / ROW_HEIGHT) as usize,
                };
                if self.view == View::Split {
                    clicks.extend(self.split_panes(ui));
                } else {
                    clicks.extend(self.current_pane(ui));
                }
            });
        self.page_rows = rows;

        self.handle_drops(&ctx);
        clicks.extend(self.quick_look(&ctx));
        self.which_key(&ctx);
        self.completion_popup(&ctx);
        self.confirm_dialog(&ctx);
        self.bulk_dialog(&ctx);
        self.finder_popup(&ctx);
        self.marks_popup(&ctx);
        self.help(&ctx);
        self.settings_window(&ctx);

        self.scroll_to_cursor = false;
        for c in clicks {
            self.apply(&ctx, c);
        }
    }
}

/// Present while the sidebar is hidden.
fn sidebar_file() -> Option<PathBuf> {
    Some(crate::jump::data_dir()?.join("sidebar-hidden"))
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn press(key: Key, text: &str, shift: bool) -> Vec<egui::Event> {
        let mut events = vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
        }];
        if !text.is_empty() {
            events.push(egui::Event::Text(text.into()));
        }
        events
    }

    /// (typed, shortcut) for one key press.
    fn token(key: Key, text: &str, shift: bool, non_latin: bool) -> (String, String) {
        let tokens = key_tokens(&press(key, text, shift), || non_latin);
        assert_eq!(tokens.len(), 1, "{key:?} {text:?}");
        let typed = tokens[0].typed.clone().unwrap_or_default();
        (typed, tokens[0].clone().shortcut(|_| false).unwrap())
    }

    #[test]
    fn shortcuts_work_in_ukrainian() {
        let shortcut = |key, text, shift| token(key, text, shift, true).1;
        assert_eq!(shortcut(Key::J, "о", false), "j");
        assert_eq!(shortcut(Key::G, "П", true), "G");
        // These keys type ASCII, only a different character.
        assert_eq!(shortcut(Key::Slash, ".", false), "/");
        assert_eq!(shortcut(Key::Slash, ",", true), "?");
        assert_eq!(shortcut(Key::Period, "ю", false), ".");
        assert_eq!(shortcut(Key::Semicolon, "Ж", true), ":");
        assert_eq!(shortcut(Key::Quote, "є", false), "'");
        // Names and searches still get the typed letter.
        assert_eq!(token(Key::J, "о", false, true).0, "о");
    }

    #[test]
    fn shortcuts_work_in_japanese() {
        // Kana, Latin letters, or no text at all from the input method.
        assert_eq!(token(Key::J, "ま", false, false).1, "j");
        assert_eq!(token(Key::J, "j", false, true).1, "j");
        assert_eq!(token(Key::J, "", false, true).1, "j");
        assert_eq!(token(Key::Backslash, "¥", false, false).1, "\\");
        assert_eq!(token(Key::Space, "\u{3000}", false, false).1, "<Space>");
    }

    #[test]
    fn latin_layouts_keep_what_they_type() {
        // AZERTY: the key at Q types "a"; é, and ":" without Shift.
        for (key, text) in [(Key::Q, "a"), (Key::Num2, "é"), (Key::Period, ":")] {
            assert_eq!(token(key, text, false, false).1, text);
        }
        assert!(key_tokens(&press(Key::J, "", false), || false).is_empty());
    }

    #[test]
    fn a_bound_foreign_letter_wins() {
        let t = key_tokens(&press(Key::J, "о", false), || true).remove(0);
        assert_eq!(t.shortcut(|t| t == "о").as_deref(), Some("о"));
    }
}
