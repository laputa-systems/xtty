//! Native hosts for the terminal engine.

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
mod keyboard;
#[cfg(target_os = "linux")]
pub mod wayland;
