//! Compares terminals by what a program running in them can observe. It links no
//! terminal code, so it cannot share a mistake with one.

#[cfg(target_os = "linux")]
use std::path::Path;
use std::process::ExitCode;
use std::{env, error, fs};

#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only the probe reads what to send"))]
mod cases;
mod judge;
#[cfg(target_os = "linux")]
mod keyboard;
#[cfg(target_os = "linux")]
mod probe;

const USAGE: &str = "usage: qualify probe REPORT
       qualify judge ORACLE REFERENCE CANDIDATE...

probe runs in the terminal under test and writes what it answers to REPORT. It
needs Wayland, and us.xkb, de.xkb and fr.xkb beside REPORT.
judge compares such reports and exits 1 when it finds a problem.";

fn read(path: &str) -> Result<judge::Report, Box<dyn error::Error>> {
    let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    judge::Report::parse(&text).ok_or_else(|| format!("{path} is not a report").into())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let problems: Result<_, Box<dyn error::Error>> = match args[..] {
        #[cfg(target_os = "linux")]
        ["probe", report] => probe::run(Path::new(report)).map(|()| Vec::new()),
        ["judge", oracle, reference, ref candidates @ ..] if !candidates.is_empty() => candidates
            .iter()
            .map(|path| Ok((*path, read(path)?)))
            .collect::<Result<Vec<_>, Box<dyn error::Error>>>()
            .and_then(|candidates| Ok(judge::judge(&read(oracle)?, &read(reference)?, &candidates))),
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
