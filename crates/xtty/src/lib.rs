//! Native hosts for the terminal engine.

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("xtty supports macOS and Linux only");

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
mod keyboard;
#[cfg(target_os = "linux")]
pub mod wayland;
