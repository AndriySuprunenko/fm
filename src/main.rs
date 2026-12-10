mod app;
mod archive;
mod bookmarks;
mod cmdline;
mod config;
mod dirsize;
mod finder;
mod fs;
mod gui;
mod jump;
mod keymap;
mod line;
#[cfg(target_os = "macos")]
mod macos;
mod opener;
mod ops;
mod places;
mod preview;
mod settings;
mod style;
mod themes;
mod thumbs;
mod undo;
mod watch;

use std::path::PathBuf;

use anyhow::Result;
use eframe::egui;

use app::App;
use config::Decorations;
use gui::Gui;

fn main() -> Result<()> {
    let as_app = launched_as_app();
    if as_app {
        import_login_path();
    }
    // Old macOS versions pass a "-psn_…" argument to apps opened from Finder.
    let arg = std::env::args().skip(1).find(|a| !a.starts_with("-psn_"));
    let cwd = std::env::current_dir().ok();
    let start = match (arg, cwd) {
        (Some(a), _) => PathBuf::from(a),
        // Opened from Finder, the Dock or Spotlight, the working folder is
        // "/", which is not a useful place to start.
        (None, Some(c)) if !(as_app && c == std::path::Path::new("/")) => c,
        _ => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/")),
    };
    let start = start.canonicalize()?;
    // `fm some/file.rs` opens its folder with the file under the cursor.
    let (start, select) = if start.is_dir() {
        (start, None)
    } else {
        let parent = start
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| "/".into());
        (parent, Some(start))
    };

    let (cfg, _) = config::load(); // warnings are shown once the window is up
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("fm")
        .with_inner_size([1100.0, 700.0])
        .with_min_inner_size([500.0, 300.0])
        .with_icon(app_icon(as_app))
        // See-through backgrounds (`theme.opacity`); fm paints every pixel
        // itself, so this changes nothing at full opacity.
        .with_transparent(true);
    viewport = match cfg.general.decorations() {
        // Like Ghostty: keep the traffic lights, but let fm paint the title
        // bar in its own background color instead of the system gray.
        Decorations::Full if cfg!(target_os = "macos") => viewport
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_fullsize_content_view(true),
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
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "fm",
        options,
        Box::new(move |cc| {
            let mut app = App::new(start);
            if let Some(file) = select {
                app.reveal(&file);
            }
            Ok(Box::new(Gui::new(app, cc.egui_ctx.clone())))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// The Dock icon. Without one, eframe swaps in its own egui logo once the
/// window opens. Inside `fm.app` an empty icon makes eframe leave the
/// bundle's `.icns` alone; a bare binary (`cargo run`, `cargo install`)
/// gets fm's icon from `assets/icon.png`.
fn app_icon(as_app: bool) -> egui::IconData {
    if as_app {
        return egui::IconData::default();
    }
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default()
}

/// Running from inside `fm.app` (Finder, Dock, Spotlight, `open -a fm`)?
pub fn launched_as_app() -> bool {
    std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"))
}

/// Apps started by macOS get a minimal PATH (`/usr/bin:/bin:…`), so commands
/// from the config like `kitty`, `code` or `nvim` would not be found. Ask the
/// user's shell for the PATH a terminal would have, and use that.
fn import_login_path() {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const MARK: &str = "__FM_PATH__";
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    // -i -l: read the same startup files as a terminal (PATH is often set in
    // ~/.zshrc). The markers skip anything those files print.
    let script = format!("printf '{MARK}%s{MARK}' \"$PATH\"");
    let Ok(mut child) = Command::new(&shell)
        .args(["-ilc", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    // A slow or stuck shell config must not keep fm from starting.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                return;
            }
        }
    }
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut out);
    }
    if let Some(path) = out.split(MARK).nth(1).filter(|p| !p.is_empty()) {
        // SAFETY: called at the very start of main, before any other thread exists.
        unsafe { std::env::set_var("PATH", path) };
    }
}
