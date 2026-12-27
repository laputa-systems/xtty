//! The terminal window without sound or the CRT effect, whose animation would
//! make frames depend on the time.
//! Usage: still COMMAND [ARG...]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    {
        let command: Vec<String> = std::env::args().skip(1).collect();
        let command: Vec<&str> = command.iter().map(String::as_str).collect();
        let connection = wayland_client::Connection::connect_to_env()?;
        xtty::wayland::run(&connection, &command, xtty_engine::Features::NONE)?;
    }
    Ok(())
}
