//! Compares terminals by what a program running in them can observe. It links no
//! terminal code, so it cannot share a mistake with one.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, error, fs};

#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only the probe reads what to send"))]
mod cases;
mod image;
mod judge;
#[cfg(target_os = "linux")]
mod capture;
#[cfg(target_os = "linux")]
mod keyboard;
#[cfg(target_os = "linux")]
mod pointer;
#[cfg(target_os = "linux")]
mod probe;
#[cfg(target_os = "linux")]
mod scenes;
#[cfg(target_os = "linux")]
mod tmux;

const USAGE: &str = "usage: qualify probe REPORT [function-key-prefix]
       qualify judge ORACLE REFERENCE CANDIDATE...

probe runs in the terminal under test, writes what it answers to REPORT and
screenshots to REPORT.frames. It needs Sway, grim and tmux, and us.xkb, de.xkb
and fr.xkb beside REPORT. With function-key-prefix it presses F12 before a tmux
command, for a terminal that sends the wrong bytes for Ctrl+b.
judge compares such reports and exits 1 when it finds a problem. The frames of
the candidates must be the oracle's.";

fn read(path: &str) -> Result<judge::Report, Box<dyn error::Error>> {
    let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    judge::Report::parse(&text).ok_or_else(|| format!("{path} is not a report").into())
}

fn frames(report: &str) -> PathBuf {
    Path::new(report).with_extension("frames")
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let problems: Result<_, Box<dyn error::Error>> = match args[..] {
        #[cfg(target_os = "linux")]
        ["probe", report] => probe::run(Path::new(report), probe::Prefix::ControlB).map(|()| Vec::new()),
        #[cfg(target_os = "linux")]
        ["probe", report, "function-key-prefix"] => {
            probe::run(Path::new(report), probe::Prefix::FunctionKey).map(|()| Vec::new())
        }
        ["judge", oracle, reference, ref candidates @ ..] if !candidates.is_empty() => candidates
            .iter()
            .map(|path| Ok((*path, read(path)?)))
            .collect::<Result<Vec<_>, Box<dyn error::Error>>>()
            .and_then(|reports| {
                let mut problems = judge::judge(&read(oracle)?, &read(reference)?, &reports);
                for candidate in candidates {
                    problems.extend(judge::compare_frames(&frames(oracle), candidate, &frames(candidate))?);
                }
                Ok(problems)
            }),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match problems {
        Ok(problems) if problems.is_empty() => ExitCode::SUCCESS,
        Ok(problems) => {
            println!("{}", problems.join("\n"));
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("qualify: {error}");
            ExitCode::from(2)
        }
    }
}
