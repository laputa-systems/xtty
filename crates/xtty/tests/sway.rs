//! Runs the real program under Sway, a compositor this project does not
//! control, with its headless output and a virtual keyboard.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};

const DEADLINE: Duration = Duration::from_secs(30);

/// Stops the process when a check fails.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Session {
    directory: PathBuf,
    _sway: Running,
}

impl Session {
    fn start() -> Self {
        let directory = env::temp_dir().join(format!("xtty-sway-{}", process::id()));
        fs::create_dir(&directory).unwrap();
        let config = directory.join("config");
        fs::write(&config, "xwayland disable\noutput HEADLESS-1 resolution 1280x720 scale 1.5\n").unwrap();
        let sway = Command::new("sway")
            .arg("--config")
            .arg(&config)
            .env("XDG_RUNTIME_DIR", &directory)
            .env("WLR_BACKENDS", "headless")
            .env("WLR_LIBINPUT_NO_DEVICES", "1")
            .env("WLR_RENDERER", "pixman")
            .env("SWAYSOCK", directory.join("sway.sock"))
            .stdout(Stdio::null())
            .spawn()
            .expect("sway is installed");
        let session = Self { directory, _sway: Running(sway) };
        wait("the compositor", || session.output("swaymsg", &["-t", "get_version"]).is_some());
        session
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .env("XDG_RUNTIME_DIR", &self.directory)
            .env("WAYLAND_DISPLAY", "wayland-1")
            .env("SWAYSOCK", self.directory.join("sway.sock"));
        command
    }

    fn output(&self, program: &str, args: &[&str]) -> Option<Vec<u8>> {
        let output = self.command(program).args(args).stderr(Stdio::null()).output().unwrap();
        output.status.success().then_some(output.stdout)
    }

    fn run(&self, program: &str, args: &[&str]) {
        assert!(self.output(program, args).is_some(), "{program} {args:?} failed");
    }

    /// Plugs in a keyboard, gives the window time to bind it, and types.
    fn type_keys(&self, keys: &[&str]) {
        self.run("wtype", &[&["-s", "500"], keys].concat());
    }

    /// The window's title and full-screen mode, once the compositor shows it.
    fn window(&self) -> Option<String> {
        let tree = self.directory.join("tree.json");
        fs::write(&tree, self.output("swaymsg", &["-t", "get_tree"])?).unwrap();
        let filter = r#".. | objects | select(.app_id? == "xtty") | "\(.name) \(.fullscreen_mode)""#;
        let window = self.output("jq", &["-r", filter, tree.to_str().unwrap()])?;
        Some(String::from_utf8(window).unwrap().trim().to_owned())
    }

    /// The size of the screen and how many of its pixels are green.
    fn screen(&self) -> ((usize, usize), usize) {
        let image = self.output("grim", &["-t", "ppm", "-"]).expect("a screenshot");
        let mut fields = image.splitn(4, |byte| byte.is_ascii_whitespace());
        assert_eq!(fields.next(), Some(&b"P6"[..]));
        let mut number = || std::str::from_utf8(fields.next().unwrap()).unwrap().parse().unwrap();
        let size: (usize, usize) = (number(), number());
        let pixels = &image[image.len() - size.0 * size.1 * 3..];
        let green = |p: &&[u8]| p[1] > 100 && p[0] < p[1] / 2 && p[2] < p[1] / 2;
        (size, pixels.chunks_exact(3).filter(green).count())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn received(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

#[test]
#[ignore = "needs sway, swaymsg, grim, wtype, wl-copy, wl-paste and jq"]
fn runs_under_sway() {
    let session = Session::start();
    let typed = session.directory.join("typed");
    // The title says the child is ready to read raw bytes.
    let script = r#"stty raw -echo; printf '\033[2J\033[H\033[48;2;10;200;30m          \033[0m\033]2;ready\a'; exec cat > "$0""#;
    let mut xtty = Running(
        session
            .command(env!("CARGO_BIN_EXE_xtty"))
            .args(["/bin/sh", "-c", script, typed.to_str().unwrap()])
            .spawn()
            .unwrap(),
    );
    wait("a full-screen window", || session.window().as_deref() == Some("ready 1"));
    wait("the painted cells", || session.screen().1 > 0);
    let (size, large) = session.screen();
    assert_eq!(size, (1280, 720));

    // wtype brings a keymap of its own, whose keycodes match no real keyboard.
    session.type_keys(&["h\u{e9}llo \u{20ac}"]);
    session.type_keys(&["-k", "Return"]);
    wait("the typed text", || received(&typed).ends_with('\r'));
    assert_eq!(received(&typed), "h\u{e9}llo \u{20ac}\r");

    session.run("wl-copy", &["pasted"]);
    wait("the clipboard selection", || {
        session.output("wl-paste", &["--no-newline"]).as_deref() == Some(b"pasted")
    });
    session.type_keys(&["-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"]);
    wait("the pasted text", || received(&typed).ends_with("pasted"));

    // At a smaller scale the same cells cover fewer pixels.
    session.run("swaymsg", &["output HEADLESS-1 scale 1"]);
    wait("the smaller cells", || (1..large * 3 / 4).contains(&session.screen().1));
    session.run("swaymsg", &[r#"[app_id="xtty"] fullscreen disable"#]);
    wait("an ordinary window", || session.window().as_deref() == Some("ready 0"));

    session.run("swaymsg", &[r#"[app_id="xtty"] kill"#]);
    let mut status = None;
    wait("the window to close", || {
        status = xtty.0.try_wait().unwrap();
        status.is_some()
    });
    assert!(status.unwrap().success());
}
