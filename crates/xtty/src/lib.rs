//! Native hosts for the terminal engine.

use std::env;
use std::path::PathBuf;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("xtty supports macOS and Linux only");

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
mod keyboard;
#[cfg(target_os = "linux")]
pub mod wayland;

/// How the window first appears.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    FullScreen,
    Windowed,
}

/// The terminfo database with an entry for this terminal: the one in the
/// application bundle on macOS, the one beside the program or the system's on
/// Linux. None when nothing installed one.
pub fn terminfo() -> Option<PathBuf> {
    let installed = || {
        let program = env::current_exe().ok()?.canonicalize().ok()?;
        let resources = if cfg!(target_os = "macos") { "Resources" } else { "share" };
        Some(program.parent()?.parent()?.join(resources).join("terminfo"))
    };
    let system = cfg!(target_os = "linux").then(|| PathBuf::from("/usr/share/terminfo"));
    // tic names the directory after the letter or, on macOS, its hex code.
    let complete = |database: &PathBuf| ["x", "78"].iter().any(|letter| database.join(letter).join("xterm-ghostty").is_file());
    installed().into_iter().chain(system).find(complete)
}
