mod app;
mod bookmarks;
mod config;
mod finder;
mod fs;
mod gui;
mod jump;
mod keymap;
mod line;
mod ops;
mod preview;

use std::path::PathBuf;

use anyhow::Result;
use eframe::egui;

use app::App;
use config::Decorations;
use gui::Gui;

fn main() -> Result<()> {
    let start = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir()?);
    let start = start.canonicalize()?;

    let (cfg, _) = config::load(); // warnings are shown once the window is up
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("fm")
        .with_inner_size([1100.0, 700.0])
        .with_min_inner_size([500.0, 300.0]);
    viewport = match cfg.general.decorations() {
        Decorations::Full => viewport,
        // macOS can drop just the title bar and keep a normal resizable
        // window; elsewhere the closest thing is no decorations at all.
        Decorations::NoTitlebar if cfg!(target_os = "macos") => viewport
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_titlebar_buttons_shown(false)
            .with_fullsize_content_view(true),
        Decorations::NoTitlebar | Decorations::None => viewport.with_decorations(false),
    };
    let options = eframe::NativeOptions { viewport, ..Default::default() };

    eframe::run_native(
        "fm",
        options,
        Box::new(move |cc| Ok(Box::new(Gui::new(App::new(start), cc.egui_ctx.clone())))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
