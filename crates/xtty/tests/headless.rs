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
    let blue = count(&capture(&output, &["--", "/bin/sh", "-c", script], &shell), [30, 10, 200]);
    fs::remove_dir_all(&directory).unwrap();
    assert!(green > 0);
    assert_eq!(green, blue);
}

/// A desktop starts terminals with nothing else in the environment to say that a person asked for one here.
#[test]
fn a_command_starts_in_the_directory_of_the_terminal() {
    let directory = env::temp_dir().join(format!("xtty-directory-{}", process::id()));
    fs::create_dir(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_xtty"))
        .args(["--headless", "frame.ppm", "--", "/bin/sh", "-c", "pwd > started"])
        .current_dir(&directory)
        .env_remove("TERM_PROGRAM")
        .status()
        .unwrap();
    let started = fs::read_to_string(directory.join("started"));
    fs::remove_dir_all(&directory).unwrap();
    assert!(status.success());
    assert_eq!(Path::new(started.unwrap().trim_end()), directory);
}

#[test]
fn a_capture_has_no_window_to_place() {
    let output = env::temp_dir().join(format!("xtty-windowed-{}.ppm", process::id()));
    let refused = Command::new(env!("CARGO_BIN_EXE_xtty"))
        .args(["--windowed", "--headless"])
        .arg(&output)
        .args(["--", "/bin/true"])
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--headless"));
    assert!(!output.exists());
    let help = Command::new(env!("CARGO_BIN_EXE_xtty")).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&help.stdout).contains("--windowed"));
}

#[cfg(target_os = "macos")]
#[test]
fn runtime_shader_changes_metal_pixels_and_reports_invalid_glsl() {
    let dir = env::temp_dir().join(format!("xtty-shader-{}", process::id()));
    fs::create_dir(&dir).unwrap();
    let shader = dir.join("input.glsl");
    let frame = dir.join("output.ppm");
    let run = |source: &str| {
        fs::write(&shader, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_xtty"))
            .arg("--shader").arg(&shader)
            .arg("--headless").arg(&frame)
            .args(["/bin/sh", "-c", r"printf '\033[48;2;0;255;0m    \033[0m'"])
            .output().unwrap()
    };
    let inverted = run(r"
        vec3 invert(vec3 c) { return 1. - c; }
        void mainImage(out vec4 color, in vec2 p) {
            vec4 pixel = texture(iChannel0, p / iResolution.xy);
            color = vec4(invert(pixel.rgb), pixel.a);
        }
    ");
    assert!(inverted.status.success(), "{}", String::from_utf8_lossy(&inverted.stderr));
    let ppm = fs::read(&frame).unwrap();
    assert!(count(&ppm, [255, 0, 255]) > 0);
    assert_eq!(count(&ppm, [0, 255, 0]), 0);
    fs::remove_file(&frame).unwrap();
    let constant = run(r"
        void mainImage(out vec4 c, in vec2 p) {
            c = vec4(1, iChannelTime[3], iChannelResolution[0].x == iResolution.x ? 0. : 1., 1);
        }
    ");
    assert!(constant.status.success(), "{}", String::from_utf8_lossy(&constant.stderr));
    assert_eq!(count(&fs::read(&frame).unwrap(), [255, 0, 0]), 1600 * 1000);
    fs::remove_file(&frame).unwrap();
    let invalid = run("void mainImage(out vec4 c, in vec2 p) { c = ; }");
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("input.glsl"));
    assert!(!frame.exists());
    let invalid = Command::new(env!("CARGO_BIN_EXE_xtty"))
        .args(["--shader-animation", "sometimes", "--", "/bin/true"])
        .output().unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("--shader-animation"));
    let help = Command::new(env!("CARGO_BIN_EXE_xtty")).arg("--help").output().unwrap();
    assert!(help.status.success());
    let usage = String::from_utf8(help.stdout).unwrap();
    assert!(usage.contains("[--shader-animation false|true|always] [--shader FILE.glsl]"));
    fs::remove_dir_all(dir).unwrap();
}
