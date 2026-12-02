mod app;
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
use gui::Gui;

fn main() -> Result<()> {
    let start = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir()?);
    let start = start.canonicalize()?;

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("fm")
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([500.0, 300.0]),
        ..Default::default()
    };

    eframe::run_native(
        "fm",
        options,
        Box::new(move |cc| Ok(Box::new(Gui::new(App::new(start), cc.egui_ctx.clone())))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
