//! Runs a command in a terminal window, or headless into an image.

use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use xtty::Placement;
use xtty_engine::{Engine, Features, Geometry};

#[cfg(target_os = "macos")]
mod shader;

const USAGE: &str = "usage: xtty [--] [COMMAND [ARG...]]
       xtty --version
       xtty --terminfo
       xtty --still [--] [COMMAND [ARG...]]
       xtty --windowed [--still] [--] [COMMAND [ARG...]]
       xtty --headless OUT.ppm [--] [COMMAND [ARG...]]

Runs COMMAND, or your login shell, in a terminal window. With
--headless, waits for it to exit and writes its last frame to OUT.ppm instead.
--still opens the window without sound or the screen effect.
--windowed opens an ordinary window instead of a full-screen one, so that a
tiling desktop can place it.
--terminfo prints the terminal description; install it with
`xtty --terminfo | tic -x -`.";

/// How long the engine gets to draw the last output after the command exits.
const SETTLE: Duration = Duration::from_secs(2);
/// The same when it has not drawn anything yet.
const FIRST_FRAME: Duration = Duration::from_secs(10);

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
            #[cfg(target_os = "macos")]
            println!(
                "\nUse {} before COMMAND, --still, --windowed or --headless.\n\
                 Supply a ShaderToy mainImage fragment in a UTF-8 file up to 4 MiB.\n\
                 Animation defaults to focused windows (true) and static captures (false).\n\
                 Use always to keep animating in the background.\n\
                 Example: xtty {} invert.glsl --headless frame.ppm ls",
                shader::usage(), shader::FILE,
            );
            return ExitCode::SUCCESS;
        }
        ["--version"] => {
            println!("xtty {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["--terminfo"] => {
            print!("{}", xtty_engine::TERMINFO);
            return ExitCode::SUCCESS;
        }
        args => launch(args),
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("xtty: {error}");
            ExitCode::FAILURE
        }
    }
}

fn launch(args: &[&str]) -> Result<ExitCode, Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    let (args, animation) = match args {
        [shader::ANIMATION, mode, rest @ ..] => {
            let Some((_, animation)) = shader::MODES.into_iter().find(|(name, _)| name == mode) else {
                eprintln!("xtty: expected {} before COMMAND, --still, --windowed or --headless", shader::usage());
                return Ok(ExitCode::from(2));
            };
            (rest, Some(animation))
        }
        _ => (args, None),
    };
    #[cfg(target_os = "macos")]
    let (args, shader) = match args {
        [shader::FILE, path, rest @ ..] => (rest, Some(*path)),
        _ => (args, None),
    };
    let (args, placement) = match args {
        ["--windowed", rest @ ..] => (rest, Placement::Windowed),
        _ => (args, Placement::FullScreen),
    };
    let (args, output, features) = match args {
        ["--headless", output, rest @ ..] if placement == Placement::FullScreen => (rest, Some(output), Features::NONE),
        ["--still", rest @ ..] => (rest, None, Features::NONE),
        _ => (args, None, Features::ALL),
    };
    let command = match args {
        ["--", command @ ..] if !command.is_empty() => command,
        [first, ..] if first.starts_with('-') => {
            eprintln!("xtty: cannot use {first} this way; see xtty --help");
            return Ok(ExitCode::from(2));
        }
        command => command,
    };
    #[cfg(target_os = "macos")]
    let features = Features {
        animation: animation.unwrap_or(features.animation),
        effect: match shader {
            Some(path) => xtty_engine::Effect::Metal(
                xtty_shader::load(xtty_engine::SHADER_PREFIX, path)
                    .map_err(|err| format!("{path}: {err}"))?,
            ),
            None => features.effect,
        },
        ..features
    };
    if let Some(path) = output {
        fs::write(path, capture(command, features)?)?;
    } else {
        window(command, features, placement)?;
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(target_os = "macos")]
fn window(command: &[&str], features: Features, placement: Placement) -> Result<(), Box<dyn std::error::Error>> {
    let mtm = objc2::MainThreadMarker::new().expect("main runs on the main thread");
    Ok(xtty::macos::run(mtm, command, features, placement)?)
}

#[cfg(target_os = "linux")]
fn window(command: &[&str], features: Features, placement: Placement) -> Result<(), Box<dyn std::error::Error>> {
    xtty::wayland::run(&wayland_client::Connection::connect_to_env()?, command, features, placement)
}

fn capture(command: &[&str], features: Features) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let main = thread::current();
    let geometry = Geometry { width: 1600, height: 1000, scale: 2.0 };
    let mut engine = Engine::new(geometry, command, xtty::terminfo().as_deref(), features, move || main.unpark())?;
    let mut ppm = Vec::new();
    let mut exited = None;
    loop {
        engine.tick()?;
        if let Some(frame) = engine.take_frame() {
            ppm = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
            ppm.extend(frame.pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        }
        if !engine.snapshot().child_exited {
            thread::park();
            continue;
        }
        let limit = if ppm.is_empty() { FIRST_FRAME } else { SETTLE };
        let Some(remaining) = limit.checked_sub(exited.get_or_insert_with(Instant::now).elapsed()) else { break };
        thread::park_timeout(remaining);
    }
    if ppm.is_empty() {
        return Err(io::Error::other("the engine drew nothing").into());
    }
    Ok(ppm)
}
