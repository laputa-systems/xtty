//! Headless host: runs a command and writes the last frame it drew.

use std::{
    env, fs, io, process::ExitCode, thread,
    time::{Duration, Instant},
};
use xtty_engine::{Engine, Geometry};

const USAGE: &str = "usage: xtty --headless OUT.ppm COMMAND [ARG...]";

/// A frame counts as final once the engine has been quiet this long.
const SETTLE: Duration = Duration::from_millis(500);

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ["--headless", output, command @ ..] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if command.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    match capture(command).and_then(|ppm| Ok(fs::write(output, ppm)?)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtty: {error}");
            ExitCode::FAILURE
        }
    }
}

fn capture(command: &[&str]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let main = thread::current();
    let geometry = Geometry { width: 1600, height: 1000, scale: 2.0 };
    let mut engine = Engine::new(geometry, command, move || main.unpark())?;
    let mut ppm = Vec::new();
    let mut last_frame = Instant::now();
    loop {
        engine.tick()?;
        if let Some(frame) = engine.take_frame() {
            ppm = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
            ppm.extend(frame.pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            last_frame = Instant::now();
        }
        let Some(remaining) = SETTLE.checked_sub(last_frame.elapsed()) else { break };
        thread::park_timeout(remaining);
    }
    if ppm.is_empty() {
        return Err(io::Error::other("the engine drew nothing").into());
    }
    Ok(ppm)
}
