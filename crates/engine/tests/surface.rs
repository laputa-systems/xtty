//! Drives the real engine: PTY child, terminal, renderer and pixels.
//! One test function, because a process holds at most one engine.

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use xtty_engine::{Action, Engine, Error, Features, Frame, Geometry, Key, Mods, Snapshot};

const GEOMETRY: Geometry = Geometry { width: 800, height: 600, scale: 1.0 };
const DEADLINE: Duration = Duration::from_secs(20);

struct Host {
    engine: Engine,
    pixels: Vec<u8>,
    size: (u32, u32),
}

impl Host {
    fn new(argv: &[&str], terminfo: Option<&Path>, features: Features) -> Self {
        let main = thread::current();
        let engine = Engine::new(GEOMETRY, argv, terminfo, features, move || main.unpark()).unwrap();
        Self { engine, pixels: Vec::new(), size: (0, 0) }
    }

    fn pump_until(&mut self, what: &str, mut done: impl FnMut(&[u8], (u32, u32), Snapshot) -> bool) {
        let start = Instant::now();
        loop {
            self.engine.tick().unwrap();
            if let Some(frame) = self.engine.take_frame() {
                assert_eq!(frame.pixels.len(), frame.width as usize * frame.height as usize * 4);
                self.pixels.clear();
                self.pixels.extend_from_slice(frame.pixels);
                self.size = (frame.width, frame.height);
            }
            if done(&self.pixels, self.size, self.engine.snapshot()) {
                return;
            }
            assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
            thread::park_timeout(Duration::from_millis(20));
        }
    }
}

fn count(pixels: &[u8], rgb: [u8; 3]) -> usize {
    pixels.chunks_exact(4).filter(|p| p[..3] == rgb).count()
}

fn check_mute_server() -> PathBuf {
    let id = std::process::Command::new("id").arg("-u").output().unwrap();
    assert!(id.status.success());
    let uid: u32 = std::str::from_utf8(&id.stdout).unwrap().trim().parse().unwrap();
    let endpoint = PathBuf::from(format!("/tmp/ghostty-mute-{uid}/{}.sock", std::process::id()));
    // GMU1 uses one connection per command. Only address this test process.
    for (request, reply) in [
        (b"GMU1\x00", b"GMU10"),
        (b"GMU1\x02", b"GMU11"),
        (b"GMU1\x02", b"GMU11"),
        (b"GMU1\x00", b"GMU11"),
        (b"GMU1\x01", b"GMU10"),
        (b"GMU1\x03", b"GMU10"),
    ] {
        let mut stream = UnixStream::connect(&endpoint).unwrap();
        stream.set_read_timeout(Some(DEADLINE)).unwrap();
        stream.set_write_timeout(Some(DEADLINE)).unwrap();
        stream.write_all(request).unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        let mut bytes = Vec::new();
        stream.take(6).read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, reply);
    }
    endpoint
}

#[test]
fn surface_runs_a_child_and_renders_it() {
    for (geometry, argv) in [
        (Geometry { width: 0, ..GEOMETRY }, &["/bin/cat"][..]),
        (Geometry { scale: f32::NAN, ..GEOMETRY }, &["/bin/cat"]),
    ] {
        assert!(matches!(Engine::new(geometry, argv, None, Features::NONE, || {}), Err(Error::InvalidArgument)));
    }

    // A true-colour background fills exactly the cells the child painted.
    let mut host = Host::new(&["/bin/sh", "-c", r"printf '\033[48;2;10;200;30m    \033[0m\a'; exec cat"], None, Features::NONE);
    host.pump_until("the painted cells", |pixels, size, state| {
        let cells = 4 * state.cell_width as usize * state.cell_height as usize;
        size == (800, 600) && state.bells == 1 && count(pixels, [10, 200, 30]) == cells
    });
    assert!(matches!(
        Engine::new(GEOMETRY, &["/bin/cat"], None, Features::NONE, || {}),
        Err(Error::AlreadyExists)
    ));

    // Text with a newline could run a command, so it needs confirmation.
    assert_eq!(host.engine.paste("one\ntwo", false), Err(Error::UnsafePaste));
    assert_eq!(host.engine.paste("", false), Ok(()));

    // Bytes split inside an escape sequence parse the same as whole ones.
    for byte in b"\r\n\x1b[48;2;200;10;30m  \x1b[0m" {
        host.engine.feed(&[*byte]);
    }
    host.pump_until("the fed cells", |pixels, _, state| {
        count(pixels, [200, 10, 30]) == 2 * state.cell_width as usize * state.cell_height as usize
    });

    // A key reaches the child through the PTY and its echo is drawn.
    let before = host.pixels.clone();
    host.engine
        .key(Key {
            code: None,
            action: Action::Press,
            mods: Mods::NONE,
            consumed_mods: Mods::NONE,
            unshifted: Some('w'),
            text: "w",
            composing: false,
        })
        .unwrap();
    host.pump_until("the echoed key", |pixels, _, _| pixels != before);

    host.engine.resize(Geometry { width: 400, height: 300, scale: 1.0 }).unwrap();
    host.pump_until("the resized frame", |_, size, _| size == (400, 300));
    assert_eq!(
        host.engine.resize(Geometry { width: 0, height: 300, scale: 1.0 }),
        Err(Error::InvalidArgument)
    );
    drop(host);

    // The terminal's reply reaches the child byte for byte: the child paints
    // only after reading exactly that reply, then exits. It also checks the
    // terminal it was told about. Sound is on but no key or bell plays, so this
    // covers its start, its mute target and its stop.
    let script = r#"stty raw -echo; printf '\033[5n'; reply=$(dd bs=1 count=4 2>/dev/null)
        [ "$reply" = "$(printf '\033[0n')" ] && [ "$GHOSTTY_MUTE_PID" = "$1" ] &&
        [ "$TERM $TERMINFO" = "xterm-ghostty /a database" ] && printf '\033[48;2;30;10;200m \033[0m'"#;
    let mut host = Host::new(
        &["/bin/sh", "-c", script, "sh", &std::process::id().to_string()],
        Some(Path::new("/a database")),
        Features { sound: true, ..Features::NONE },
    );
    host.pump_until("the reply and the exit", |pixels, _, state| {
        state.child_exited
            && count(pixels, [30, 10, 200]) == state.cell_width as usize * state.cell_height as usize
    });
    let endpoint = check_mute_server();
    drop(host);
    assert!(!endpoint.try_exists().unwrap());

    // The engine must actually draw the uploaded RGB pixel. A successful
    // reply alone cannot distinguish a renderer that ignored its placement.
    let mut host = Host::new(
        &["/bin/sh", "-c", r"printf '\033[2J\033[H\033_Ga=T,q=2,f=24,s=1,v=1,c=8,r=4,C=1;AP8A\033\\'; exec cat"],
        None,
        Features::NONE,
    );
    host.pump_until("the Kitty image", |pixels, _, state| {
        count(pixels, [0, 255, 0]) >= 8 * state.cell_width as usize * state.cell_height as usize
    });
    drop(host);

    // With the CRT effect a highlight pulses without input until the window
    // loses focus. The software renderer redraws only the highlight.
    let mut host = Host::new(
        &["/bin/sh", "-c", r"printf '\033[2J\033[H\033[48;2;10;200;30m    \033[0m\a'; exec cat"],
        None,
        Features { sound: false, ..Features::ALL },
    );
    host.engine.focus(true).unwrap();
    host.pump_until("the highlight", |pixels, _, state| state.bells == 1 && !pixels.is_empty());
    let cell = host.engine.snapshot();
    let start = Instant::now();
    let mut pulses = 0;
    while pulses < 5 {
        host.engine.tick().unwrap();
        // Metal redraws whole frames and reports no damage.
        if let Some(Frame { damage, .. }) = host.engine.take_frame() {
            pulses += usize::from(damage.is_none_or(|damage| damage.iter().all(|rect| {
                rect.width > 0
                    && rect.x + rect.width < 8 * cell.cell_width
                    && rect.y + rect.height < 3 * cell.cell_height
            })));
        }
        assert!(start.elapsed() < DEADLINE, "timed out after {pulses} pulses");
        thread::park_timeout(Duration::from_millis(20));
    }
    host.engine.focus(false).unwrap();
    let mut last_frame = Instant::now();
    while last_frame.elapsed() < Duration::from_millis(500) {
        host.engine.tick().unwrap();
        if host.engine.take_frame().is_some() {
            last_frame = Instant::now();
        }
        assert!(start.elapsed() < 2 * DEADLINE, "an unfocused window keeps drawing");
        thread::park_timeout(Duration::from_millis(20));
    }
    #[cfg(target_os = "macos")]
    {
        drop(host);
        for animation in [xtty_engine::Animation::Off, xtty_engine::Animation::Always] {
            let mut host = Host::new(
                &["/bin/cat"],
                None,
                Features { sound: false, animation, ..Features::ALL },
            );
            host.engine.focus(false).unwrap();
            host.pump_until("the first static frame", |pixels, _, _| !pixels.is_empty());
            let start = Instant::now();
            let mut updates = 0;
            while start.elapsed() < Duration::from_secs(2) {
                host.engine.tick().unwrap();
                if host.engine.take_frame().is_some() && start.elapsed() > Duration::from_secs(1) {
                    updates += 1;
                }
                thread::park_timeout(Duration::from_millis(20));
            }
            assert_eq!(updates > 0, animation == xtty_engine::Animation::Always);
        }
        let effect = xtty_engine::Effect::Metal(std::ffi::CString::new("invalid Metal").unwrap());
        let mut host = Host::new(&["/bin/cat"], None, Features { effect, ..Features::NONE });
        let start = Instant::now();
        loop {
            match host.engine.tick() {
                Err(Error::Failed) => break,
                Ok(()) => (),
                Err(error) => panic!("unexpected shader error {error}"),
            }
            assert!(start.elapsed() < DEADLINE, "Metal failure went unreported");
            thread::park_timeout(Duration::from_millis(20));
        }
    }
}
