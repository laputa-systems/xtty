//! Runs inside the terminal under test: sends each case over the PTY and
//! records the bytes that come back.

use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};
use std::{fs, thread};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::stdio::{stdin, stdout};
use rustix::termios::{OptionalActions, tcgetattr, tcgetwinsize, tcsetattr};

use crate::cases::{Layout, Size, Stroke, cases};
use crate::keyboard::Keyboard;

/// Emulated containers on a busy host stall for seconds.
const DEADLINE: Duration = Duration::from_secs(30);
/// How long the keyboard must be silent before a key's bytes are complete.
const SILENCE: Duration = Duration::from_millis(400);
/// Every terminal answers this status report with READY, after everything sent
/// before it.
const STATUS: &[u8] = b"\x1b[5n";
const READY: &[u8] = b"\x1b[0n";
/// Leaves the alternate screen, then resets everything (RIS). The engine keeps
/// LNM for the Return key over a RIS.
const RESET: &[u8] = b"\x1b[?1049l\x1b[20l\x1bc";

fn send(bytes: &[u8]) -> io::Result<()> {
    let mut output = io::stdout().lock();
    output.write_all(bytes)?;
    output.flush()
}

/// Adds what arrives within the limit. Returns false when nothing does.
fn receive(reply: &mut Vec<u8>, limit: Duration) -> io::Result<bool> {
    let limit = Timespec::try_from(limit).expect("the limits are short");
    let descriptor = stdin();
    if poll(&mut [PollFd::new(&descriptor, PollFlags::IN)], Some(&limit))? == 0 {
        return Ok(false);
    }
    let mut buffer = [0; 4096];
    let count = rustix::io::read(descriptor, &mut buffer)?;
    reply.extend_from_slice(&buffer[..count]);
    Ok(count > 0)
}

/// Everything the terminal replies to bytes.
fn ask(bytes: &[u8]) -> io::Result<Vec<u8>> {
    send(bytes)?;
    send(STATUS)?;
    let mut reply = Vec::new();
    while !reply.ends_with(READY) {
        if !receive(&mut reply, DEADLINE)? {
            let text = reply.escape_ascii();
            return Err(io::Error::other(format!("no status report after {}, only {text}", bytes.escape_ascii())));
        }
    }
    reply.truncate(reply.len() - READY.len());
    Ok(reply)
}

/// What the terminal sends for a key.
fn press(keyboard: &mut Keyboard, stroke: &Stroke) -> Result<Vec<u8>, Box<dyn Error>> {
    keyboard.press(stroke)?;
    let mut reply = Vec::new();
    receive(&mut reply, DEADLINE)?;
    while receive(&mut reply, SILENCE)? {}
    Ok(reply)
}

/// Types until the terminal has noticed the new keyboard.
fn plug_in(layouts: &Path) -> Result<Keyboard, Box<dyn Error>> {
    let mut keyboard = Keyboard::plug_in(layouts)?;
    let mut reply = Vec::new();
    let start = Instant::now();
    while reply.is_empty() {
        if start.elapsed() > DEADLINE {
            return Err("the terminal ignores the keyboard".into());
        }
        keyboard.press(&Stroke { layout: Layout::Us, modifiers: &[], key: 30 })?;
        receive(&mut reply, SILENCE)?;
    }
    while receive(&mut reply, SILENCE)? {}
    Ok(keyboard)
}

/// The size, once the window has stopped changing it.
fn settled_size() -> io::Result<Size> {
    let start = Instant::now();
    let mut size = tcgetwinsize(stdout())?;
    let mut since = start;
    while since.elapsed() < Duration::from_secs(1) {
        thread::sleep(Duration::from_millis(50));
        let now = tcgetwinsize(stdout())?;
        if (now.ws_row, now.ws_col) != (size.ws_row, size.ws_col) {
            (size, since) = (now, Instant::now());
        }
        if start.elapsed() > DEADLINE {
            return Err(io::Error::other("the window keeps changing its size"));
        }
    }
    Ok(Size { rows: size.ws_row, columns: size.ws_col })
}

pub fn run(output: &Path) -> Result<(), Box<dyn Error>> {
    let mut mode = tcgetattr(stdin())?;
    mode.make_raw();
    tcsetattr(stdin(), OptionalActions::Now, &mode)?;

    let size = settled_size()?;
    let mut keyboard = plug_in(output.parent().ok_or("the report needs a directory")?)?;
    let mut report = format!("{} {}\n", size.rows, size.columns);
    for case in cases(&size) {
        let asked = ask(RESET).and_then(|_| ask(&case.send));
        let mut reply = asked.map_err(|error| format!("{}: {error}", case.name))?;
        if let Some(stroke) = &case.stroke {
            reply.extend(press(&mut keyboard, stroke)?);
        }
        report += &format!("{}\t{}\n", case.name, reply.escape_ascii());
    }
    // A reader must not see half a report.
    let partial = output.with_extension("partial");
    fs::write(&partial, report)?;
    fs::rename(partial, output)?;
    Ok(())
}
