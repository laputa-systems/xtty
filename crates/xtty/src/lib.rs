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

/// The terminfo database installed with the program: in the application bundle
/// on macOS, in `share` beside `bin` on Linux. None when run uninstalled.
pub fn terminfo() -> Option<PathBuf> {
    let program = env::current_exe().ok()?.canonicalize().ok()?;
    let resources = if cfg!(target_os = "macos") { "Resources" } else { "share" };
    let database = program.parent()?.parent()?.join(resources).join("terminfo");
    // tic names the directory after the letter or, on macOS, its hex code.
    ["x", "78"].iter().any(|letter| database.join(letter).join("xterm-ghostty").is_file()).then_some(database)
}
