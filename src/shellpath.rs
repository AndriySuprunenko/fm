//! The PATH for commands fm runs (`[[run]]`, `[open]`, the editor).
//!
//! Apps started by macOS get a minimal PATH (`/usr/bin:/bin:…`), so `kitty`,
//! `codium` or `nvim` would not be found. fm asks the user's login shell for
//! the PATH a terminal has. That can take a while (oh-my-zsh, nvm, an update
//! check), so it runs in the background, and until it answers (or if it
//! never does) commands get the usual install folders added to the PATH
//! fm started with.

use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

static PATH: Mutex<Option<String>> = Mutex::new(None);

/// How long the shell may take before fm stops waiting for it.
const TIMEOUT: Duration = Duration::from_secs(20);

/// Start working out the PATH. `from_shell`: ask the login shell (for the
/// app; a terminal already passed its PATH on).
pub fn init(from_shell: bool) {
    *PATH.lock().unwrap() = Some(with_fallbacks(&current()));
    if from_shell {
        std::thread::spawn(|| {
            if let Some(p) = login_shell_path() {
                *PATH.lock().unwrap() = Some(with_fallbacks(&p));
            }
        });
    }
}

/// The PATH to give a command.
pub fn get() -> String {
    PATH.lock().unwrap().clone().unwrap_or_else(current)
}

/// `Command::new(program)` with the PATH set.
pub fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    c.env("PATH", get());
    c
}

fn current() -> String {
    std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into())
}

/// `path` plus the folders programs are usually installed in, where they
/// exist and aren't there already.
fn with_fallbacks(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let extra = [
        "/opt/homebrew/bin".to_string(),
        "/opt/homebrew/sbin".into(),
        "/usr/local/bin".into(),
        format!("{home}/.local/bin"),
        format!("{home}/.cargo/bin"),
        format!("{home}/bin"),
        "/Applications/kitty.app/Contents/MacOS".into(),
    ];
    let mut parts: Vec<String> = path
        .split(':')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect();
    for dir in extra {
        if !parts.contains(&dir) && std::path::Path::new(&dir).is_dir() {
            parts.push(dir);
        }
    }
    parts.join(":")
}

/// Ask `$SHELL` (as a login, interactive shell, so it reads the same files a
/// terminal does) for its PATH. None if it fails or takes too long.
fn login_shell_path() -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;

    const MARK: &str = "__FM_PATH__";
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    // The markers skip anything the startup files print.
    let script = format!("printf '{MARK}%s{MARK}' \"$PATH\"");
    let mut child = Command::new(&shell)
        .args(["-ilc", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Read while it runs, so a chatty config can't fill the pipe and stall.
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        out
    });
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = reader.join().ok()?;
    out.split(MARK)
        .nth(1)
        .filter(|p| !p.is_empty())
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallbacks_are_added_once_and_only_if_they_exist() {
        let p = with_fallbacks("/usr/bin:/bin");
        assert!(p.starts_with("/usr/bin:/bin"));
        assert!(!p.contains("/definitely/not/here"));
        let again = with_fallbacks(&p);
        assert_eq!(p, again);
    }

    #[test]
    fn asks_the_shell() {
        if std::path::Path::new("/bin/sh").exists() {
            let p = login_shell_path();
            assert!(p.is_some_and(|p| p.contains("/bin")));
        }
    }
}
