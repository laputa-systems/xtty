//! Takes screenshots once a terminal has drawn everything it was sent.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use std::{fs, thread};

use crate::image::Image;

/// A color that only the last cell sent has, so a frame that shows it is
/// complete. Each one is new, so an older frame cannot show it.
#[derive(Clone, Copy)]
pub struct Marker(u8);

impl Marker {
    pub fn color(self) -> [u8; 3] {
        [17, self.0, 239]
    }
}

pub struct Frames {
    directory: PathBuf,
    used: u8,
}

impl Frames {
    pub fn new(directory: PathBuf) -> Result<Self, Box<dyn Error>> {
        fs::create_dir(&directory)?;
        Ok(Self { directory, used: 0 })
    }

    pub fn marker(&mut self) -> Marker {
        self.used = self.used.checked_add(1).expect("fewer than 256 frames");
        Marker(self.used)
    }

    /// Saves what the screen shows, to explain a failure.
    pub fn give_up(&self) -> Result<(), Box<dyn Error>> {
        screenshot(&self.directory.join("failure.ppm"))
    }

    /// Saves the first screenshot that shows the marker.
    pub fn capture(&self, name: &str, marker: Marker, deadline: Duration) -> Result<(), Box<dyn Error>> {
        let path = self.directory.join(format!("{name}.ppm"));
        let start = Instant::now();
        loop {
            screenshot(&path)?;
            let image = Image::parse(&fs::read(&path)?).ok_or("grim wrote no image")?;
            if image.contains(marker.color()) {
                return Ok(());
            }
            if start.elapsed() > deadline {
                return Err(format!("the terminal did not finish drawing {name}; {} shows it", path.display()).into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn screenshot(path: &Path) -> Result<(), Box<dyn Error>> {
    run(Command::new("grim").args(["-t", "ppm"]).arg(path)).map(drop)
}

/// What the program prints.
pub fn run(command: &mut Command) -> Result<String, Box<dyn Error>> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(format!("{command:?}: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}
