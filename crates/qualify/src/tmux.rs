//! Works in a real tmux in the terminal under test, as its user would: types on
//! the virtual keyboard, turns the wheel, resizes the window. tmux says what it
//! understood, and screenshots show what the terminal made of its output.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use std::{fs, thread};

use crate::capture::{Frames, run};
use crate::cases::{CTRL, Layout, SHIFT, Stroke};
use crate::keyboard::Keyboard;
use crate::pointer::Pointer;

/// Everything that depends on the time or the host is left out.
const CONFIG: &str = "\
set -g default-command 'exec /bin/sh'
set -g default-terminal tmux-256color
set -as terminal-features ',*:RGB'
set -g escape-time 0
set -g prefix2 F12
set -g copy-mode-position-format '[#{scroll_position}/#{history_size}]'
set -g mouse on
set -g mode-keys vi
set -g history-limit 5000
set -g cursor-style block
set -g status-left ''
set -g status-right ''
set -g automatic-rename off
set -g pane-border-lines heavy
";

/// A fast typist's. tmux takes keys that follow within a millisecond for pasted
/// text, which leaves the prefix without effect.
const PACE: Duration = Duration::from_millis(20);

/// How long a shell in a new pane loses keys after it shows its prompt.
const START: Duration = Duration::from_millis(500);
/// How long a terminal may take to notice a new pointer.
const NOTICE: Duration = Duration::from_millis(500);

pub const CONTROL_B: Stroke = stroke(&[CTRL], 48);
/// For a terminal that sends the wrong bytes for Ctrl+b.
pub const F12: Stroke = stroke(&[], 88);

const UP: u32 = 103;
const LEFT: u32 = 105;
const PAGE_UP: u32 = 104;

const fn stroke(modifiers: &'static [u32], key: u32) -> Stroke {
    Stroke { layout: Layout::Us, modifiers, key }
}

/// The key of a character on the US layout.
fn key(character: char) -> Stroke {
    const ROWS: [(u32, &str, &str); 4] = [
        (2, "1234567890-=", "!@#$%^&*()_+"),
        (16, "qwertyuiop[]\n", "QWERTYUIOP{}"),
        (30, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
        (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
    ];
    if character == ' ' {
        return stroke(&[], 57);
    }
    for (first, plain, shifted) in ROWS {
        for (modifiers, keys) in [(&[] as &[u32], plain), (&[SHIFT], shifted)] {
            if let Some(at) = keys.find(character) {
                return stroke(modifiers, first + at as u32);
            }
        }
    }
    unreachable!("no key for {character:?}")
}

pub struct Session<'a> {
    pub directory: &'a Path,
    pub keyboard: &'a mut Keyboard,
    pub frames: &'a mut Frames,
    pub deadline: Duration,
    pub prefix: Stroke,
}

impl Session<'_> {
    fn config(&self) -> PathBuf {
        self.directory.join("tmux.conf")
    }

    fn command(&self) -> Command {
        let mut command = Command::new("tmux");
        command.args(["-u", "-f"]).arg(self.config()).env("TMUX_TMPDIR", self.directory);
        command.env("TERM", "xterm-256color").env("PS1", "$ ").env("LC_ALL", "C.UTF-8").env_remove("ENV");
        command
    }

    /// What tmux says about its active pane.
    fn ask(&self, format: &str) -> Result<String, Box<dyn Error>> {
        Ok(run(self.command().args(["display-message", "-p", format]))?.trim_end().to_owned())
    }

    fn wait(&self, what: &str, mut done: impl FnMut() -> Result<bool, Box<dyn Error>>) -> Result<(), Box<dyn Error>> {
        let start = Instant::now();
        while !done()? {
            if start.elapsed() > self.deadline {
                self.frames.give_up()?;
                let screen = run(self.command().args(["capture-pane", "-p"])).unwrap_or_default();
                return Err(format!("tmux: {what} did not happen; the active pane shows\n{}", screen.trim_end()).into());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn expect(&self, format: &str, expect: &str) -> Result<(), Box<dyn Error>> {
        let mut last = String::new();
        self.wait(format, || {
            last = self.ask(format)?;
            Ok(last == expect)
        })
        .map_err(|error| format!("expected {expect:?}, got {last:?}: {error}").into())
    }

    /// Waits for the last line with text in the active pane.
    fn expect_line(&self, expect: &str) -> Result<(), Box<dyn Error>> {
        self.wait(&format!("a last line of {expect:?}"), || {
            Ok(run(self.command().args(["capture-pane", "-p"]))?.trim_end().lines().last() == Some(expect))
        })
    }

    fn expect_shell(&self) -> Result<(), Box<dyn Error>> {
        self.expect_line("$")?;
        thread::sleep(START);
        Ok(())
    }

    fn press(&mut self, key: &Stroke) -> Result<(), Box<dyn Error>> {
        thread::sleep(PACE);
        self.keyboard.press(key)
    }

    fn text(&mut self, text: &str) -> Result<(), Box<dyn Error>> {
        text.chars().try_for_each(|character| self.press(&key(character)))
    }

    /// Presses the prefix, then the key.
    fn prefixed(&mut self, key: &Stroke) -> Result<(), Box<dyn Error>> {
        thread::sleep(PACE);
        self.keyboard.press(&self.prefix)?;
        self.press(key)
    }

    /// Saves a screenshot, once the terminal shows everything until now.
    fn capture(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        let marker = self.frames.marker();
        let [red, green, blue] = marker.color();
        let status = format!("#[bg=#{red:02x}{green:02x}{blue:02x}]  ");
        run(self.command().args(["set-option", "-g", "status-right", &status]))?;
        self.frames.capture(name, marker, self.deadline)
    }

    fn attach(&self, args: &[&str]) -> Result<Child, Box<dyn Error>> {
        Ok(self.command().args(args).spawn()?)
    }

    fn output(&self, args: &[&str]) -> Result<(), Box<dyn Error>> {
        run(Command::new("swaymsg").args(["output", "HEADLESS-1"]).args(args)).map(drop)
    }

    pub fn run(mut self) -> Result<(), Box<dyn Error>> {
        fs::write(self.config(), CONFIG)?;
        let mut client = self.attach(&["new-session"])?;
        self.wait("the start", || Ok(self.ask("#{window_panes}").is_ok_and(|panes| panes == "1")))?;
        self.expect_shell()?;
        self.capture("tmux-start")?;

        self.text("seq 1 300\n")?;
        self.expect("#{history_size}", &self.ask("#{e|-:302,#{pane_height}}")?)?;
        self.expect_line("$")?;
        self.capture("tmux-output")?;

        self.prefixed(&key('%'))?;
        self.expect("#{window_panes} #{pane_index}", "2 1")?;
        self.prefixed(&key('"'))?;
        self.expect("#{window_panes} #{pane_index}", "3 2")?;
        self.expect_shell()?;
        self.text("echo third pane\n")?;
        self.expect("#{cursor_y}", "2")?;
        self.capture("tmux-panes")?;

        let height = |change: i32| self.ask(&format!("#{{e|+:#{{pane_height}},{change}}}"));
        let (one_more, two_more) = (height(1)?, height(2)?);
        self.prefixed(&stroke(&[CTRL], UP))?;
        self.expect("#{pane_height}", &one_more)?;
        self.prefixed(&stroke(&[CTRL], UP))?;
        self.expect("#{pane_height}", &two_more)?;
        self.capture("tmux-resized-pane")?;

        self.prefixed(&stroke(&[], LEFT))?;
        self.expect("#{pane_index}", "0")?;
        self.prefixed(&key('['))?;
        self.expect("#{pane_in_mode} #{scroll_position}", "1 0")?;
        self.press(&stroke(&[], PAGE_UP))?;
        self.wait("scrolling by a page", || Ok(self.ask("#{scroll_position}")? != "0"))?;
        self.capture("tmux-scrolled-back")?;
        self.text("?^142\n")?;
        self.expect("#{copy_cursor_line}", "142")?;
        self.capture("tmux-search")?;
        self.text("0 $")?;
        self.expect("#{selection_present} #{copy_cursor_x}", "1 2")?;
        self.capture("tmux-selection")?;
        self.text("\n")?;
        self.expect("#{pane_in_mode} #{buffer_sample}", "0 142")?;
        self.text("echo pasted ")?;
        self.prefixed(&key(']'))?;
        self.text("\n")?;
        self.wait("the paste", || {
            Ok(run(self.command().args(["capture-pane", "-p"]))?.lines().any(|line| line == "pasted 142"))
        })?;

        let mut pointer = Pointer::plug_in()?;
        let mut clicked: Option<Instant> = None;
        self.wait("a click", || {
            if clicked.is_none_or(|at| at.elapsed() > NOTICE) {
                pointer.move_to([75, 25])?;
                pointer.click()?;
                clicked = Some(Instant::now());
            }
            Ok(self.ask("#{pane_index}")? == "1")
        })?;
        pointer.move_to([25, 50])?;
        pointer.click()?;
        self.expect("#{pane_index}", "0")?;
        pointer.wheel_up()?;
        self.expect("#{pane_in_mode}", "1")?;
        pointer.wheel_up()?;
        self.wait("scrolling by the wheel", || Ok(self.ask("#{scroll_position}")? != "0"))?;
        self.capture("tmux-wheel")?;
        self.text("q")?;
        self.expect("#{pane_in_mode}", "0")?;
        pointer.move_to([75, 25])?;
        pointer.click()?;
        self.expect("#{pane_index}", "1")?;

        self.prefixed(&key('c'))?;
        self.expect("#{window_index}", "1")?;
        self.expect_shell()?;
        self.text("seq 1 90 >f; vi f\n")?;
        self.expect("#{alternate_on}", "1")?;
        self.wait("the editor", || Ok(run(self.command().args(["capture-pane", "-p"]))?.contains("f 1/90")))?;
        self.capture("tmux-editor")?;
        self.text(":q\n")?;
        self.expect("#{alternate_on}", "0")?;
        self.prefixed(&key('p'))?;
        self.expect("#{window_index}", "0")?;
        self.capture("tmux-first-window-again")?;

        let width = self.ask("#{client_width}")?;
        self.output(&["resolution", "900x500"])?;
        self.wait("the smaller window", || Ok(self.ask("#{client_width}")? != width))?;
        self.settle()?;
        self.capture("tmux-smaller-window")?;
        self.output(&["resolution", "1280x720"])?;
        self.expect("#{client_width}", &width)?;
        self.settle()?;
        self.capture("tmux-larger-window")?;

        self.prefixed(&key('d'))?;
        self.wait("the detaching", || Ok(client.try_wait()?.is_some()))?;
        client = self.attach(&["attach-session"])?;
        self.wait("the attaching", || Ok(!run(self.command().arg("list-clients"))?.is_empty()))?;
        self.capture("tmux-attached-again")?;
        run(self.command().arg("kill-server"))?;
        client.wait()?;
        Ok(())
    }

    /// Waits until the window has stopped changing its size.
    fn settle(&self) -> Result<(), Box<dyn Error>> {
        let mut size = String::new();
        let mut since = Instant::now();
        self.wait("the end of resizing", || {
            let now = self.ask("#{client_width} #{client_height}")?;
            if now != size {
                (size, since) = (now, Instant::now());
            }
            Ok(since.elapsed() > Duration::from_secs(1))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_have_their_key() {
        for (character, modifiers, code) in
            [('1', &[] as &[u32], 2), ('%', &[SHIFT], 6), ('[', &[], 26), ('\n', &[], 28), ('"', &[SHIFT], 40), ('z', &[], 44), ('?', &[SHIFT], 53)]
        {
            let stroke = key(character);
            assert_eq!((stroke.modifiers, stroke.key), (modifiers, code), "{character:?}");
        }
    }
}
