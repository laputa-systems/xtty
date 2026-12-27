//! Runs a command in a terminal window, or headless into an image.

use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use xtty_engine::{Engine, Features, Geometry};

const USAGE: &str = "usage: xtty [--] [COMMAND [ARG...]]
       xtty --version
       xtty --headless OUT.ppm COMMAND [ARG...]

Runs COMMAND, or $SHELL, in a terminal window. With --headless, writes the
last frame COMMAND drew to OUT.ppm instead.";

/// A frame counts as final once the engine has been quiet this long.
const SETTLE: Duration = Duration::from_millis(500);

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let mut texts = Vec::with_capacity(args.len());
    for arg in &args {
        let Some(text) = arg.to_str() else {
            eprintln!("xtty: argument {arg:?} is not valid UTF-8; see xtty --help");
            return ExitCode::from(2);
        };
        texts.push(text);
    }
    let result = match texts.as_slice() {
        ["-h" | "--help"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        ["--version"] => {
            println!("xtty {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["--headless", output, command @ ..] if !command.is_empty() => {
            capture(command).and_then(|ppm| Ok(fs::write(output, ppm)?))
        }
        ["--", command @ ..] if !command.is_empty() => window(command),
        [first, ..] if first.starts_with('-') => {
            eprintln!("xtty: cannot use {first} this way; see xtty --help");
            return ExitCode::from(2);
        }
        [] => env::var("SHELL").map_err(Into::into).and_then(|shell| window(&[&shell])),
        command => window(command),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtty: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_os = "macos")]
fn window(command: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let mtm = objc2::MainThreadMarker::new().expect("main runs on the main thread");
    Ok(xtty::macos::run(mtm, command)?)
}

#[cfg(target_os = "linux")]
fn window(command: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    xtty::wayland::run(&wayland_client::Connection::connect_to_env()?, command, Features::ALL)
}

fn capture(command: &[&str]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let main = thread::current();
    let geometry = Geometry { width: 1600, height: 1000, scale: 2.0 };
    let mut engine = Engine::new(geometry, command, Features::NONE, move || main.unpark())?;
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
