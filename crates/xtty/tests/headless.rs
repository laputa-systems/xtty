//! Runs the program without a window.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::{env, fs, process};

fn count(ppm: &[u8], rgb: [u8; 3]) -> usize {
    let pixels = ppm.strip_prefix(b"P6\n1600 1000\n255\n").unwrap();
    pixels.chunks_exact(3).filter(|pixel| *pixel == rgb).count()
}

fn capture(output: &Path, command: &[&str], shell: &Path) -> Vec<u8> {
    let status = Command::new(env!("CARGO_BIN_EXE_xtty"))
        .arg("--headless")
        .arg(output)
        .args(command)
        // The engine uses SHELL only when another terminal started it.
        .env("SHELL", shell)
        .env("TERM_PROGRAM", "test")
        .status()
        .unwrap();
    assert!(status.success());
    fs::read(output).unwrap()
}

/// Nothing installed a terminfo database for the program here, so the child
/// must see a terminal that every system knows.
#[test]
fn a_command_or_the_login_shell_draws_a_frame() {
    let directory = env::temp_dir().join(format!("xtty-headless-{}", process::id()));
    fs::create_dir(&directory).unwrap();
    let output = directory.join("frame.ppm");
    let shell = directory.join("shell");
    fs::write(&shell, "#!/bin/sh\nprintf '\\033[48;2;10;200;30m    \\033[0m'\n").unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();

    let green = count(&capture(&output, &[], &shell), [10, 200, 30]);
    let script = r#"[ "$TERM" = xterm-256color ] && printf '\033[48;2;30;10;200m    \033[0m'"#;
    let blue = count(&capture(&output, &["/bin/sh", "-c", script], &shell), [30, 10, 200]);
    fs::remove_dir_all(&directory).unwrap();
    assert!(green > 0);
    assert_eq!(green, blue);
}
