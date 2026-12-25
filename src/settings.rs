//! The Settings window (`⌘,` or `:settings`): a form over the config file.
//!
//! It edits `config.toml` in place with `toml_edit`, so your comments,
//! the commented-out template lines and the order of things stay as they
//! are. Each change is written once you let go of a slider or leave a
//! text field, and fm then reloads the config as if you had saved the file
//! in an editor.

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Ui};
use toml_edit::{Array, DocumentMut, Item, Table, Value};

use crate::config;
use crate::keymap::DEFAULTS;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Appearance,
    OpenWith,
    Commands,
    Keys,
}

const TABS: [(Tab, &str); 5] = [
    (Tab::General, "General"),
    (Tab::Appearance, "Appearance"),
    (Tab::OpenWith, "Open with"),
    (Tab::Commands, "Commands"),
    (Tab::Keys, "Keys"),
];

/// Default colors for the current theme, so the pickers can show them and
/// "reset" can go back to them.
pub struct ColorDefaults {
    /// dir, link, mark, yank, cut.
    pub accents: [Color32; 5],
    /// Indexed like `style::KIND_NAMES`.
    pub icons: [Color32; 9],
}

const ACCENTS: [(&str, &str); 5] = [
    ("dir", "Folders"),
    ("link", "Links"),
    ("mark", "Marks and keys"),
    ("yank", "Yanked (copied)"),
    ("cut", "Cut"),
];

struct RunRow {
    keys: String,
    cmd: String,
    desc: String,
}

pub struct Settings {
    path: PathBuf,
    doc: Option<DocumentMut>,
    /// Why the file couldn't be read as TOML.
    broken: Option<String>,
    tab: Tab,
    /// Changed in `doc` but not yet written.
    dirty: bool,
    /// Rows being edited; written to `[open]` / `[[run]]` / `[keymap]`.
    open_rows: Vec<(String, String)>,
    run_rows: Vec<RunRow>,
    key_rows: Vec<String>,
    /// Text being typed in `general.editor`.
    editor: String,
    /// A write failed.
    error: Option<String>,
    /// Keys typed to scroll the page (j / k …), set by the caller each frame.
    pub scroll: f32,
}

/// What the window asks the rest of fm to do.
#[derive(PartialEq, Eq)]
pub enum Event {
    /// "Edit file…": open config.toml in the editor.
    EditFile,
    Close,
}

/// The result of one frame of the window.
#[derive(Default)]
pub struct Outcome {
    /// The file was written: reload it.
    pub saved: bool,
    pub event: Option<Event>,
}

impl Settings {
    /// Read the config file (or start from the commented template).
    pub fn open() -> Self {
        let path = config::path();
        let mut s = Self {
            path,
            doc: None,
            broken: None,
            tab: Tab::General,
            dirty: false,
            open_rows: Vec::new(),
            run_rows: Vec::new(),
            key_rows: Vec::new(),
            editor: String::new(),
            error: None,
            scroll: 0.0,
        };
        s.reload();
        s
    }

    /// Re-read the file, e.g. after it was saved from an editor.
    pub fn reload(&mut self) {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => config::template(),
            Err(e) => {
                self.doc = None;
                self.broken = Some(format!("cannot read {}: {e}", self.path.display()));
                return;
            }
        };
        match text.parse::<DocumentMut>() {
            Ok(doc) => {
                self.doc = Some(doc);
                self.broken = None;
                self.dirty = false;
                self.load_rows();
            }
            Err(e) => {
                self.doc = None;
                self.broken = Some(e.message().to_string());
            }
        }
    }

    fn load_rows(&mut self) {
        let Some(doc) = &self.doc else { return };
        self.open_rows = doc
            .get("open")
            .and_then(Item::as_table_like)
            .map(|t| {
                t.iter()
                    .map(|(k, v)| (k.to_string(), v.as_str().unwrap_or_default().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        self.run_rows = doc
            .get("run")
            .and_then(Item::as_array_of_tables)
            .map(|a| {
                a.iter()
                    .map(|t| RunRow {
                        keys: t.get("keys").map(keys_text).unwrap_or_default(),
                        cmd: str_of(t.get("cmd")),
                        desc: str_of(t.get("desc")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let keymap = doc.get("keymap").and_then(Item::as_table_like);
        self.key_rows = DEFAULTS
            .iter()
            .map(|d| {
                keymap
                    .and_then(|t| t.get(d.name))
                    .map(keys_text)
                    .unwrap_or_default()
            })
            .collect();
        self.editor = str_of(general(doc).and_then(|g| g.get("editor")));
    }

    /// Draw the window. `warnings` are the current config's problems.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        defaults: &ColorDefaults,
        warnings: &[String],
        accent: Color32,
        bad: Color32,
    ) -> Outcome {
        let mut event = None;
        let mut open = true;
        // One height for every tab, so the window doesn't jump around.
        let body_h = (ctx.content_rect().height() - 220.0).clamp(200.0, 430.0);
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.spacing_mut().slider_width = 220.0;
                // fm's theme draws idle controls flat on the window's own
                // color; a form needs to show where its fields are.
                let w = &mut ui.visuals_mut().widgets;
                let border = w.noninteractive.bg_stroke;
                // (bg_fill is also the slider's rail.)
                w.inactive.bg_fill = border.color;
                w.inactive.weak_bg_fill = w.hovered.weak_bg_fill;
                w.inactive.bg_stroke = border;
                ui.visuals_mut().slider_trailing_fill = true;
                ui.horizontal(|ui| {
                    for (tab, name) in TABS {
                        ui.selectable_value(&mut self.tab, tab, name);
                    }
                });
                ui.separator();
                if let Some(why) = &self.broken {
                    ui.colored_label(
                        bad,
                        "The config file has an error, so it can't be edited here:",
                    );
                    ui.label(RichText::new(why).monospace());
                    ui.add_space(6.0);
                    if ui.button("Edit file…").clicked() {
                        event = Some(Event::EditFile);
                    }
                    return;
                }
                egui::ScrollArea::vertical()
                    .min_scrolled_height(body_h)
                    .max_height(body_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.scroll != 0.0 {
                            ui.scroll_with_delta(egui::vec2(0.0, self.scroll));
                        }
                        match self.tab {
                            Tab::General => self.general_tab(ui),
                            Tab::Appearance => self.appearance_tab(ui, defaults),
                            Tab::OpenWith => self.open_tab(ui),
                            Tab::Commands => self.commands_tab(ui),
                            Tab::Keys => self.keys_tab(ui, accent),
                        }
                    });
                ui.separator();
                if let Some(e) = &self.error {
                    ui.colored_label(bad, e);
                }
                for w in warnings.iter().take(3) {
                    ui.colored_label(bad, format!("• {w}"));
                }
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Saved to {} as you go", tilde(&self.path))).weak(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Done").clicked() {
                            event = Some(Event::Close);
                        }
                        if ui.button("Edit file…").clicked() {
                            event = Some(Event::EditFile);
                        }
                    });
                });
            });
        if !open {
            event = Some(Event::Close);
        }
        // Write once nothing is being dragged or typed, so a slider or a
        // half-typed key doesn't reload the config on every frame.
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.memory(|m| m.focused().is_some());
        let mut saved = false;
        if self.dirty && (!busy || event.is_some()) {
            match self.save() {
                Ok(()) => saved = true,
                Err(e) => self.error = Some(e),
            }
        }
        Outcome { saved, event }
    }

    fn save(&mut self) -> Result<(), String> {
        let Some(doc) = &self.doc else { return Ok(()) };
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot save: {e}"))?;
        }
        std::fs::write(&self.path, doc.to_string()).map_err(|e| format!("cannot save: {e}"))?;
        self.dirty = false;
        self.error = None;
        Ok(())
    }

    // ---- tabs ------------------------------------------------------------

    fn general_tab(&mut self, ui: &mut Ui) {
        let Some(doc) = self.doc.as_mut() else { return };
        let mut changed = false;
        let g = table(doc, "general");
        form(ui, "general_form", |ui| {
            let mut hidden = g
                .get("show_hidden")
                .and_then(Item::as_bool)
                .unwrap_or(false);
            row(ui, "Hidden files", |ui| {
                if ui.checkbox(&mut hidden, "Show hidden files").changed() {
                    set(g, "show_hidden", hidden.into());
                    changed = true;
                }
            });

            let mut sizes = g
                .get("folder_sizes")
                .and_then(Item::as_bool)
                .unwrap_or(true);
            row(ui, "Folder sizes", |ui| {
                if ui
                    .checkbox(&mut sizes, "Count the size of folders")
                    .on_hover_text("Adds up everything inside each folder in the background. Off: folders show how many items they hold.")
                    .changed()
                {
                    set(g, "folder_sizes", sizes.into());
                    changed = true;
                }
            });

            let view = str_of(g.get("view"));
            let view = if view.is_empty() || view == "list" {
                "columns".into()
            } else {
                view
            };
            row(ui, "Start in", |ui| {
                if let Some(v) = choice(
                    ui,
                    "view",
                    &view,
                    &[
                        ("columns", "Columns"),
                        ("grid", "Grid"),
                        ("split", "Split view"),
                    ],
                ) {
                    set(g, "view", v.into());
                    changed = true;
                }
            });

            let left = str_of(g.get("left_pane"));
            let left = if left.is_empty() {
                "places".into()
            } else {
                left
            };
            row(ui, "Left pane", |ui| {
                if let Some(v) = choice(
                    ui,
                    "left_pane",
                    &left,
                    &[
                        ("places", "Places (favorites, disks)"),
                        ("parent", "Parent folder"),
                    ],
                ) {
                    set(g, "left_pane", v.into());
                    changed = true;
                }
            });

            let mut ratios = [1.0, 4.0, 3.0];
            if let Some(a) = g.get("ratios").and_then(Item::as_array) {
                for (r, v) in ratios.iter_mut().zip(a.iter()) {
                    *r = num(v).unwrap_or(*r);
                }
            }
            row(ui, "Pane widths", |ui| {
                let mut any = false;
                for (r, name) in ratios.iter_mut().zip(["parent", "current", "preview"]) {
                    any |= ui
                        .add(
                            egui::DragValue::new(r)
                                .range(0.5..=10.0)
                                .speed(0.05)
                                .max_decimals(1),
                        )
                        .on_hover_text(name)
                        .changed();
                }
                ui.label(RichText::new("parent : current : preview").weak());
                if any {
                    let mut arr = Array::new();
                    for r in ratios {
                        arr.push(number(r));
                    }
                    set(g, "ratios", Value::Array(arr));
                    changed = true;
                }
            });

            let mut zoom = g
                .get("zoom")
                .and_then(|v| v.as_value())
                .and_then(num)
                .unwrap_or(1.0);
            row(ui, "Zoom", |ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut zoom, 0.5..=3.0)
                            .step_by(0.05)
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    set(g, "zoom", number(zoom));
                    changed = true;
                }
            });

            let deco = str_of(g.get("hide_window_decorations"));
            let deco = if deco.is_empty() { "no".into() } else { deco };
            row(ui, "Title bar", |ui| {
                if let Some(v) = choice(
                    ui,
                    "decorations",
                    &deco,
                    &[
                        ("no", "Show"),
                        ("titlebar-only", "Hide (keep the border)"),
                        ("yes", "Hide title bar and border"),
                    ],
                ) {
                    set(g, "hide_window_decorations", v.into());
                    changed = true;
                }
                ui.label(RichText::new("after restart").weak());
            });

            row(ui, "Editor", |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.editor)
                        .hint_text("system text editor")
                        .desired_width(260.0),
                );
                if r.changed() {
                    if self.editor.trim().is_empty() {
                        remove(g, "editor");
                    } else {
                        set(g, "editor", self.editor.trim().into());
                    }
                    changed = true;
                }
            });
        });
        hint(
            ui,
            "Editor is a command for bulk rename and the config file. A terminal \
             editor needs its terminal: kitty nvim. GUI editors need their wait flag \
             for bulk rename: code --wait.",
        );
        self.dirty |= changed;
    }

    fn appearance_tab(&mut self, ui: &mut Ui, defaults: &ColorDefaults) {
        let Some(doc) = self.doc.as_mut() else { return };
        let mut changed = false;
        let t = table(doc, "theme");
        form(ui, "theme_form", |ui| {
            let mode = str_of(t.get("mode"));
            let system = mode.is_empty() || mode == config::SYSTEM_MODE;
            let theme = crate::themes::get(&mode);
            row(ui, "Theme", |ui| {
                let current = (!system).then_some(theme);
                match theme_picker(ui, "mode", current, true) {
                    Some(Picked::System) => {
                        follow_system(t, theme);
                        changed = true;
                    }
                    Some(Picked::Preset(name)) => {
                        set(t, "mode", name.into());
                        // The preset's code colors come with it.
                        remove(t, "syntax");
                        changed = true;
                    }
                    None => {}
                }
                if !system {
                    swatch(ui, theme);
                }
            });
            if system {
                for (key, label) in [("light", "In light mode"), ("dark", "In dark mode")] {
                    let name = str_of(t.get(key));
                    let name = if crate::themes::exists(&name) {
                        name.as_str()
                    } else {
                        key // the default presets are called "light" and "dark"
                    };
                    let theme = crate::themes::get(name);
                    row(ui, label, |ui| {
                        if let Some(Picked::Preset(name)) =
                            theme_picker(ui, key, Some(theme), false)
                        {
                            set(t, key, name.into());
                            remove(t, "syntax");
                            changed = true;
                        }
                        swatch(ui, theme);
                    });
                }
            }

            let syntax = str_of(t.get("syntax"));
            row(ui, "Code previews", |ui| {
                let same = if system {
                    "Same as theme".to_string()
                } else {
                    format!("Same as theme ({})", theme.syntax)
                };
                let shown = if syntax.is_empty() {
                    same.as_str()
                } else {
                    syntax.as_str()
                };
                egui::ComboBox::from_id_salt("syntax")
                    .selected_text(shown)
                    .width(220.0)
                    .height(420.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(syntax.is_empty(), same.as_str())
                            .clicked()
                        {
                            remove(t, "syntax");
                            changed = true;
                        }
                        ui.separator();
                        for name in config::SYNTAX_THEMES {
                            if ui.selectable_label(syntax == *name, *name).clicked() {
                                set(t, "syntax", (*name).into());
                                changed = true;
                            }
                        }
                    });
            });

            let mut opacity = t
                .get("opacity")
                .and_then(|v| v.as_value())
                .and_then(num)
                .unwrap_or(1.0);
            row(ui, "Opacity", |ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut opacity, 0.2..=1.0)
                            .step_by(0.01)
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    set(t, "opacity", number(opacity));
                    changed = true;
                }
            });

            let mut blur = t.get("blur").and_then(|v| v.as_integer()).unwrap_or(0);
            row(ui, "Blur", |ui| {
                if ui.add(egui::Slider::new(&mut blur, 0..=64)).changed() {
                    set(t, "blur", blur.into());
                    changed = true;
                }
                if opacity >= 1.0 {
                    ui.label(RichText::new("needs opacity below 1").weak());
                }
            });
        });

        ui.add_space(12.0);
        // Taken out while the accent colors are edited next to it.
        let mut icons = t.remove("icons").unwrap_or_else(|| {
            let mut tb = Table::new();
            tb.set_implicit(true);
            Item::Table(tb)
        });
        ui.columns(2, |cols| {
            cols[0].label(RichText::new("Colors").strong());
            form(&mut cols[0], "accent_form", |ui| {
                for ((key, label), default) in ACCENTS.iter().zip(defaults.accents) {
                    changed |= color_row(ui, t, key, label, default);
                }
            });
            cols[1].label(RichText::new("Icon colors").strong());
            if let Some(icons) = icons.as_table_like_mut() {
                form(&mut cols[1], "icon_form", |ui| {
                    for (name, default) in crate::style::KIND_NAMES.iter().zip(defaults.icons) {
                        changed |= color_row(ui, icons, name, &capitalize(name), default);
                    }
                });
            }
        });
        t.insert("icons", icons);
        self.dirty |= changed;
    }

    fn open_tab(&mut self, ui: &mut Ui) {
        hint(
            ui,
            "Which program opens a file. Match an extension (md, or several: jpg, png) \
             or a kind (image, video, audio, text, code, archive, data). The program is \
             an app's name (Typora) or a shell command (kitty nvim, or 'kitty less \"$1\"'). \
             Word, Excel and PowerPoint files open in Microsoft Office when it's installed.",
        );
        ui.add_space(6.0);
        let mut changed = false;
        let mut delete = None;
        ui.horizontal(|ui| {
            let left = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(egui::vec2(140.0, 16.0), left, |ui| {
                ui.set_width(140.0);
                ui.label(RichText::new("Files").weak());
            });
            ui.label(RichText::new("Open with").weak());
        });
        for (i, (key, prog)) in self.open_rows.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let key_field = egui::TextEdit::singleline(key).hint_text("md");
                changed |= ui.add_sized([140.0, 20.0], key_field).changed();
                let prog_field = egui::TextEdit::singleline(prog).hint_text("Typora");
                changed |= ui.add_sized([320.0, 20.0], prog_field).changed();
                if ui.small_button("×").on_hover_text("remove").clicked() {
                    delete = Some(i);
                }
            });
        }
        if let Some(i) = delete {
            self.open_rows.remove(i);
            changed = true;
        }
        if ui.button("+ Add").clicked() {
            self.open_rows.push(Default::default());
        }
        if changed {
            self.write_open();
        }
    }

    fn write_open(&mut self) {
        let Some(doc) = self.doc.as_mut() else { return };
        let rows: Vec<_> = self
            .open_rows
            .iter()
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .collect();
        if rows.is_empty() && doc.get("open").is_none() {
            return;
        }
        let t = table(doc, "open");
        let old: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
        for k in old {
            if !rows.iter().any(|(r, _)| *r == k) {
                remove(t, &k);
            }
        }
        for (k, v) in rows {
            set(t, &k, v.as_str().into());
        }
        self.dirty = true;
    }

    fn commands_tab(&mut self, ui: &mut Ui) {
        hint(
            ui,
            "Shell commands bound to keys. They run in the current folder with the \
             marked (or hovered) files as \"$@\" (\"$1\" is the first). Keys are \
             separated by spaces: <C-o> or gz.",
        );
        ui.add_space(6.0);
        let mut changed = false;
        let mut delete = None;
        for (i, r) in self.run_rows.iter_mut().enumerate() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Grid::new(("run", i))
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Keys");
                        ui.horizontal(|ui| {
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut r.keys)
                                        .hint_text("<C-o>")
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(120.0),
                                )
                                .changed();
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("×").on_hover_text("remove").clicked() {
                                        delete = Some(i);
                                    }
                                },
                            );
                        });
                        ui.end_row();
                        ui.label("Command");
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut r.cmd)
                                    .hint_text("code \"$@\"")
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(440.0),
                            )
                            .changed();
                        ui.end_row();
                        ui.label("Description");
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut r.desc)
                                    .hint_text("open in VS Code")
                                    .desired_width(440.0),
                            )
                            .changed();
                        ui.end_row();
                    });
            });
        }
        if let Some(i) = delete {
            self.run_rows.remove(i);
            changed = true;
        }
        if ui.button("+ Add command").clicked() {
            self.run_rows.push(RunRow {
                keys: String::new(),
                cmd: String::new(),
                desc: String::new(),
            });
        }
        if changed {
            self.write_run();
        }
    }

    fn write_run(&mut self) {
        let Some(doc) = self.doc.as_mut() else { return };
        // Half-filled rows wait until they have keys and a command.
        let rows: Vec<&RunRow> = self
            .run_rows
            .iter()
            .filter(|r| !r.keys.trim().is_empty() && !r.cmd.trim().is_empty())
            .collect();
        if rows.is_empty() && doc.get("run").is_none() {
            return;
        }
        let arr = doc
            .entry("run")
            .or_insert(Item::ArrayOfTables(Default::default()));
        let Some(arr) = arr.as_array_of_tables_mut() else {
            return;
        };
        // Reuse the existing tables so comments around them stay.
        while arr.len() > rows.len() {
            arr.remove(arr.len() - 1);
        }
        for (i, r) in rows.iter().enumerate() {
            if i == arr.len() {
                arr.push(Table::new());
            }
            let t = arr.get_mut(i).expect("pushed above");
            set(t, "keys", keys_value(&r.keys));
            set(t, "cmd", r.cmd.trim().into());
            if r.desc.trim().is_empty() {
                remove(t, "desc");
            } else {
                set(t, "desc", r.desc.trim().into());
            }
        }
        if arr.is_empty() {
            doc.remove("run");
        }
        self.dirty = true;
    }

    fn keys_tab(&mut self, ui: &mut Ui, accent: Color32) {
        hint(
            ui,
            "Leave a field empty to keep the default keys. Several keys are separated \
             by spaces. Key names: a G gg <C-d> (Ctrl) <D-s> (Cmd) <Esc> <CR> <Space> \
             <Tab> <BS> <Up>. Write none to unbind.",
        );
        ui.add_space(6.0);
        let mut changed = false;
        egui::Grid::new("key_rows")
            .num_columns(2)
            .striped(true)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                for (d, text) in DEFAULTS.iter().zip(self.key_rows.iter_mut()) {
                    ui.label(d.desc);
                    let default = d.keys.join(" ");
                    let r = ui.add(
                        egui::TextEdit::singleline(text)
                            .hint_text(RichText::new(default).color(accent.gamma_multiply(0.6)))
                            .font(egui::TextStyle::Monospace)
                            .desired_width(170.0),
                    );
                    changed |= r.changed();
                    ui.end_row();
                }
            });
        if changed {
            self.write_keys();
        }
    }

    fn write_keys(&mut self) {
        let Some(doc) = self.doc.as_mut() else { return };
        let any = self.key_rows.iter().any(|k| !k.trim().is_empty());
        if !any && doc.get("keymap").is_none() {
            return;
        }
        let t = table(doc, "keymap");
        for (d, text) in DEFAULTS.iter().zip(&self.key_rows) {
            let text = text.trim();
            if text.is_empty() || text == d.keys.join(" ") {
                remove(t, d.name);
            } else if text == "none" {
                set(t, d.name, Value::Array(Array::new()));
            } else {
                set(t, d.name, keys_value(text));
            }
        }
        self.dirty = true;
    }
}

// ---- toml helpers ----------------------------------------------------------

fn general(doc: &DocumentMut) -> Option<&dyn toml_edit::TableLike> {
    doc.get("general").and_then(Item::as_table_like)
}

/// The `[name]` table, created at the end of the file if it's missing.
fn table<'a>(doc: &'a mut DocumentMut, name: &str) -> &'a mut dyn toml_edit::TableLike {
    let item = doc.entry(name).or_insert(Item::Table(Table::new()));
    if item.as_table_like().is_none() {
        *item = Item::Table(Table::new());
    }
    item.as_table_like_mut().expect("made a table above")
}

/// Set `key`, keeping the comment after an existing value.
fn set(t: &mut dyn toml_edit::TableLike, key: &str, mut value: Value) {
    match t.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            let decor = old.decor().clone();
            *value.decor_mut() = decor;
            *old = value;
        }
        None => {
            t.insert(key, Item::Value(value));
        }
    }
}

/// Remove `key`, moving the comments above it to the next line so the
/// commented-out template lines aren't lost with it.
fn remove(t: &mut dyn toml_edit::TableLike, key: &str) {
    let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
    let Some(pos) = keys.iter().position(|k| k == key) else {
        return;
    };
    let prefix = t
        .key(key)
        .and_then(|k| k.leaf_decor().prefix())
        .and_then(|p| p.as_str())
        .unwrap_or("")
        .to_string();
    t.remove(key);
    if prefix.trim().is_empty() {
        return;
    }
    if let Some(next) = keys.get(pos + 1) {
        if let Some(mut k) = t.key_mut(next) {
            let old = k
                .leaf_decor()
                .prefix()
                .and_then(|p| p.as_str())
                .unwrap_or("")
                .to_string();
            k.leaf_decor_mut().set_prefix(format!("{prefix}{old}"));
        }
    }
}

fn str_of(item: Option<&Item>) -> String {
    item.and_then(Item::as_str).unwrap_or_default().to_string()
}

fn num(v: &Value) -> Option<f32> {
    v.as_float()
        .map(|f| f as f32)
        .or_else(|| v.as_integer().map(|i| i as f32))
}

/// Whole numbers as integers (`[1, 4, 3]`), others rounded to 2 places.
fn number(x: f32) -> Value {
    let r = (x as f64 * 100.0).round() / 100.0;
    if r.fract() == 0.0 {
        Value::from(r as i64)
    } else {
        Value::from(r)
    }
}

/// `"j"` or `["j", "<Down>"]` as the space-separated text the form shows.
fn keys_text(item: &Item) -> String {
    match item.as_value() {
        Some(Value::String(s)) => s.value().clone(),
        Some(Value::Array(a)) if a.is_empty() => "none".into(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// The form's text back as `"j"` or `["j", "<Down>"]`.
fn keys_value(text: &str) -> Value {
    let keys: Vec<&str> = text.split_whitespace().collect();
    match keys.as_slice() {
        [one] => (*one).into(),
        many => Value::Array(many.iter().copied().collect()),
    }
}

// ---- widgets ---------------------------------------------------------------

fn form(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([16.0, 8.0])
        .min_col_width(120.0)
        .show(ui, add);
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.horizontal(add);
    ui.end_row();
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

/// A drop-down of `(value, label)` options; returns the newly picked value.
fn choice<'a>(
    ui: &mut Ui,
    id: &str,
    current: &str,
    options: &[(&'a str, &str)],
) -> Option<&'a str> {
    let shown = options
        .iter()
        .find(|(v, _)| *v == current)
        .map_or(current, |(_, l)| *l);
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(220.0)
        .show_ui(ui, |ui| {
            for (v, l) in options {
                if ui.selectable_label(*v == current, *l).clicked() && *v != current {
                    picked = Some(*v);
                }
            }
        });
    picked
}

/// A color picker for `key`, with a button back to the theme's default.
fn color_row(
    ui: &mut Ui,
    t: &mut dyn toml_edit::TableLike,
    key: &str,
    label: &str,
    default: Color32,
) -> bool {
    let mut changed = false;
    let value = str_of(t.get(key));
    let custom = config::parse_color(&value).ok();
    let mut c = custom.map_or(default, |[r, g, b]| Color32::from_rgb(r, g, b));
    row(ui, label, |ui| {
        if ui.color_edit_button_srgba(&mut c).changed() {
            set(
                t,
                key,
                format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()).into(),
            );
            changed = true;
        }
        if custom.is_some() {
            ui.label(RichText::new(&value).monospace().weak());
            if ui.small_button("reset").clicked() {
                remove(t, key);
                changed = true;
            }
        }
    });
    changed
}

enum Picked {
    System,
    Preset(&'static str),
}

/// A drop-down of the theme presets, with "Same as system" on top if
/// `system`. `current` is the selected preset (`None`: the system's).
/// Returns a new choice.
fn theme_picker(
    ui: &mut Ui,
    id: &str,
    current: Option<&crate::themes::Theme>,
    system: bool,
) -> Option<Picked> {
    const SAME: &str = "Same as system";
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(current.map_or(SAME, |t| t.label))
        .width(220.0)
        .height(420.0)
        .show_ui(ui, |ui| {
            if system {
                let same = ui.selectable_label(current.is_none(), SAME);
                if same.clicked() && current.is_some() {
                    picked = Some(Picked::System);
                }
                ui.separator();
            }
            for (i, t) in crate::themes::THEMES.iter().enumerate() {
                // fm's own three first, then the presets.
                if i == 3 {
                    ui.separator();
                }
                let selected = current.is_some_and(|c| c.name == t.name);
                let button = ui
                    .add(egui::Button::selectable(selected, t.label))
                    .on_hover_ui(|ui| swatch(ui, t));
                if button.clicked() && !selected {
                    picked = Some(Picked::Preset(t.name));
                }
            }
        });
    picked
}

/// Switch to `mode = "system"`, keeping the theme in use for the mode it
/// suits (Nord stays on as the dark theme).
fn follow_system(t: &mut dyn toml_edit::TableLike, current: &crate::themes::Theme) {
    let key = if current.palette.dark {
        "dark"
    } else {
        "light"
    };
    set(t, key, current.name.into());
    set(t, "mode", config::SYSTEM_MODE.into());
    // Code colors picked for one theme would be unreadable on the other.
    remove(t, "syntax");
}

/// A theme's colors as a row of dots: background, then the accents.
fn swatch(ui: &mut Ui, theme: &crate::themes::Theme) {
    let p = &theme.palette;
    let colors = [
        p.bg,
        p.accent,
        theme.accents[0],
        theme.accents[2],
        theme.accents[3],
        theme.accents[4],
    ];
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(14.0 * colors.len() as f32, 14.0),
        egui::Sense::hover(),
    );
    for (i, c) in colors.into_iter().enumerate() {
        let center = rect.left_center() + egui::vec2(7.0 + 14.0 * i as f32, 0.0);
        ui.painter()
            .circle(center, 5.5, c, egui::Stroke::new(1.0, p.border));
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn tilde(p: &std::path::Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) => match p.strip_prefix(&home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => p.display().to_string(),
        },
        None => p.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> DocumentMut {
        text.parse().unwrap()
    }

    #[test]
    fn set_keeps_trailing_comments() {
        let mut d = doc("[theme]\nopacity = 0.85   # see-through\n");
        set(table(&mut d, "theme"), "opacity", number(0.5));
        assert_eq!(d.to_string(), "[theme]\nopacity = 0.5   # see-through\n");
    }

    #[test]
    fn remove_keeps_comments_above() {
        let mut d = doc("[theme]\n# dir = \"#fff\"\nsyntax = \"x\"\nblur = 3\n");
        remove(table(&mut d, "theme"), "syntax");
        assert_eq!(d.to_string(), "[theme]\n# dir = \"#fff\"\nblur = 3\n");
    }

    #[test]
    fn following_the_system_keeps_the_current_theme() {
        let mut d = doc("[theme]\nmode = \"nord\"\nsyntax = \"Nord\"\n");
        follow_system(table(&mut d, "theme"), crate::themes::get("nord"));
        assert_eq!(
            d.to_string(),
            "[theme]\nmode = \"system\"\ndark = \"nord\"\n"
        );
    }

    #[test]
    fn numbers_are_written_plainly() {
        assert_eq!(number(4.0).to_string(), "4");
        assert_eq!(number(0.850_000_02).to_string(), "0.85");
    }

    #[test]
    fn template_round_trips_through_the_form() {
        let mut s = Settings::open_text(&config::template());
        s.run_rows.push(RunRow {
            keys: "<C-o> go".into(),
            cmd: "code \"$@\"".into(),
            desc: String::new(),
        });
        s.write_run();
        s.open_rows.push(("md".into(), "Typora".into()));
        s.write_open();
        s.key_rows[0] = "j n".into();
        s.write_keys();
        let text = s.doc.as_ref().unwrap().to_string();
        let (cfg, warnings) = config::parse(&text);
        assert!(warnings.is_empty(), "{warnings:?}\n{text}");
        assert_eq!(cfg.run[0].keys.list(), ["<C-o>", "go"]);
        assert_eq!(cfg.open["md"], "Typora");
        assert_eq!(cfg.keymap["down"].list(), ["j", "n"]);
        // The template's comments are still there.
        assert!(text.contains("# Key names:"));
    }

    impl Settings {
        fn open_text(text: &str) -> Self {
            let mut s = Self::open();
            s.doc = Some(text.parse().unwrap());
            s.broken = None;
            s.load_rows();
            s
        }
    }
}
