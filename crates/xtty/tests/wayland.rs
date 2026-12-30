//! Runs the real window against a small compositor in the same process.
//! One test function, because a process holds at most one engine.
#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{process, thread};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::pipe::pipe;
use wayland_protocols::wp::cursor_shape::v1::server::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols::wp::fractional_scale::v1::server::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use wayland_protocols::wp::text_input::zv3::server::{zwp_text_input_manager_v3, zwp_text_input_v3};
use wayland_protocols::wp::viewporter::server::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::server::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_keyboard,
    wl_pointer, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource, WEnum};
use xtty::Placement;
use xtty_engine::Features;

const DEADLINE: Duration = Duration::from_secs(20);
const GREEN: [u8; 3] = [10, 200, 30];

/// Caps Lock types Escape, as in a common remapping.
const KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "test" {
    minimum = 8; maximum = 255;
    <RTRN> = 36; <LCTL> = 37; <AC01> = 38; <LFSH> = 50; <AB03> = 54; <AB04> = 55; <AB05> = 56; <AB10> = 61;
    <CAPS> = 66; <UP> = 111;
};
xkb_types "test" {
    type "ONE_LEVEL" { modifiers = none; level_name[Level1] = "Any"; };
    type "TWO_LEVEL" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Shift"; };
};
xkb_compatibility "test" {
    interpret Any + AnyOf(all) { action = SetMods(modifiers = modMapMods); };
};
xkb_symbols "test" {
    key <RTRN> { type = "ONE_LEVEL", [ Return ] };
    key <LCTL> { type = "ONE_LEVEL", [ Control_L ] };
    key <LFSH> { type = "ONE_LEVEL", [ Shift_L ] };
    key <CAPS> { type = "ONE_LEVEL", [ Escape ] };
    key <UP> { type = "ONE_LEVEL", [ Up ] };
    key <AC01> { type = "TWO_LEVEL", [ a, A ] };
    key <AB03> { type = "TWO_LEVEL", [ c, C ] };
    key <AB04> { type = "TWO_LEVEL", [ v, V ] };
    key <AB05> { type = "TWO_LEVEL", [ b, B ] };
    key <AB10> { type = "TWO_LEVEL", [ slash, question ] };
    modifier_map Shift { <LFSH> };
    modifier_map Control { <LCTL> };
};
};"#;

const SHIFT: u32 = 1;
const CONTROL: u32 = 4;

// Codes from linux/input-event-codes.h.
const KEY_ENTER: u32 = 28;
const KEY_LEFTCTRL: u32 = 29;
const KEY_A: u32 = 30;
const KEY_LEFTSHIFT: u32 = 42;
const KEY_C: u32 = 46;
const KEY_V: u32 = 47;
const KEY_B: u32 = 48;
const KEY_SLASH: u32 = 53;
const KEY_CAPSLOCK: u32 = 58;
const KEY_UP: u32 = 103;
const BTN_LEFT: u32 = 0x110;

struct Memory {
    file: Arc<File>,
    offset: u64,
    size: (i32, i32),
    format: wl_shm::Format,
}

/// What the compositor last showed, as RGB.
struct Image {
    size: (i32, i32),
    pixels: Vec<[u8; 3]>,
}

impl Image {
    fn read(memory: &Memory) -> Self {
        let mut bytes = vec![0; memory.size.0 as usize * memory.size.1 as usize * 4];
        memory.file.read_exact_at(&mut bytes, memory.offset).unwrap();
        let swapped = memory.format == wl_shm::Format::Argb8888;
        let pixels = bytes.chunks_exact(4).map(|p| if swapped { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] });
        Self { size: memory.size, pixels: pixels.collect() }
    }

    fn count(&self, color: [u8; 3]) -> usize {
        self.pixels.iter().filter(|pixel| **pixel == color).count()
    }
}

#[derive(Default)]
struct State {
    abgr: bool,
    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    toplevel: Option<xdg_toplevel::XdgToplevel>,
    title: String,
    full_screen: bool,
    committed: bool,
    attached: Option<wl_buffer::WlBuffer>,
    callbacks: Vec<wl_callback::WlCallback>,
    shown: Option<Image>,
    buffer_scale: i32,
    destination: Option<(i32, i32)>,
    fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    shape: Option<wp_cursor_shape_device_v1::Shape>,
    text_input: Option<zwp_text_input_v3::ZwpTextInputV3>,
    text_input_enabled: bool,
    cursor_rect: Option<(i32, i32, i32, i32)>,
    device: Option<wl_data_device::WlDataDevice>,
    selection: Option<wl_data_source::WlDataSource>,
}

struct Connected(Arc<AtomicBool>);

impl ClientData for Connected {
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {
        self.0.store(false, Ordering::Relaxed);
    }
}

struct Compositor {
    display: Display<State>,
    state: State,
    client: Client,
    connected: Arc<AtomicBool>,
    serial: u32,
}

impl Compositor {
    fn new(stream: UnixStream, abgr: bool, fractional: bool) -> Self {
        let display = Display::<State>::new().unwrap();
        let mut handle = display.handle();
        handle.create_global::<State, wl_compositor::WlCompositor, ()>(6, ());
        handle.create_global::<State, wl_shm::WlShm, ()>(1, ());
        handle.create_global::<State, wl_seat::WlSeat, ()>(7, ());
        handle.create_global::<State, xdg_wm_base::XdgWmBase, ()>(6, ());
        handle.create_global::<State, wl_data_device_manager::WlDataDeviceManager, ()>(3, ());
        handle.create_global::<State, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, ()>(1, ());
        handle.create_global::<State, zwp_text_input_manager_v3::ZwpTextInputManagerV3, ()>(1, ());
        if fractional {
            handle.create_global::<State, wp_viewporter::WpViewporter, ()>(1, ());
            handle.create_global::<State, wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, ()>(1, ());
        }
        let connected = Arc::new(AtomicBool::new(true));
        let client = handle.insert_client(stream, Arc::new(Connected(Arc::clone(&connected)))).unwrap();
        Self { display, state: State { abgr, buffer_scale: 1, ..State::default() }, client, connected, serial: 0 }
    }

    fn turn(&mut self) {
        self.display.flush_clients().unwrap();
        let descriptor = self.display.backend().poll_fd().try_clone_to_owned().unwrap();
        let limit = Timespec { tv_sec: 0, tv_nsec: 20_000_000 };
        match poll(&mut [PollFd::new(&descriptor, PollFlags::IN)], Some(&limit)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => panic!("poll: {error}"),
        }
        self.display.dispatch_clients(&mut self.state).unwrap();
        self.display.flush_clients().unwrap();
    }

    fn wait(&mut self, what: &str, done: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !done(&self.state) {
            assert!(self.connected.load(Ordering::Relaxed), "the window disconnected before {what}");
            assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}, title {:?}", self.state.title);
            self.turn();
        }
    }

    fn wait_for_exit(&mut self) {
        let start = Instant::now();
        while self.connected.load(Ordering::Relaxed) {
            assert!(start.elapsed() < DEADLINE, "the window did not close");
            self.turn();
        }
    }

    fn serial(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }

    fn configure(&mut self, width: i32, height: i32) {
        self.state.toplevel.as_ref().unwrap().configure(width, height, Vec::new());
        let serial = self.serial();
        self.state.xdg_surface.as_ref().unwrap().configure(serial);
    }

    fn modifiers(&mut self, mask: u32) {
        let serial = self.serial();
        self.state.keyboard.as_ref().unwrap().modifiers(serial, mask, 0, 0, 0);
    }

    fn key(&mut self, key: u32, state: wl_keyboard::KeyState) {
        let serial = self.serial();
        self.state.keyboard.as_ref().unwrap().key(serial, 0, key, state);
    }

    fn tap(&mut self, key: u32) {
        self.key(key, wl_keyboard::KeyState::Pressed);
        self.key(key, wl_keyboard::KeyState::Released);
    }

    /// Presses a key while others are held, with the modifiers reported after
    /// the keys that change them, as compositors do.
    fn chord(&mut self, held: &[(u32, u32)], key: u32) {
        let mut mask = 0;
        for (modifier, bit) in held {
            self.key(*modifier, wl_keyboard::KeyState::Pressed);
            mask |= bit;
            self.modifiers(mask);
        }
        self.tap(key);
        for (modifier, bit) in held {
            self.key(*modifier, wl_keyboard::KeyState::Released);
            mask &= !bit;
            self.modifiers(mask);
        }
    }

    fn button(&mut self, state: wl_pointer::ButtonState) {
        let serial = self.serial();
        self.state.pointer.as_ref().unwrap().button(serial, 0, BTN_LEFT, state);
    }

    fn offer(&mut self, text: &str) {
        let device = self.state.device.as_ref().unwrap();
        let offer = self
            .client
            .create_resource::<wl_data_offer::WlDataOffer, String, State>(
                &self.display.handle(),
                device.version(),
                text.to_owned(),
            )
            .unwrap();
        device.data_offer(&offer);
        offer.offer("text/html".into());
        offer.offer("text/plain;charset=utf-8".into());
        device.selection(Some(&offer));
    }
}

const COPY: [(u32, u32); 2] = [(KEY_LEFTCTRL, CONTROL), (KEY_LEFTSHIFT, SHIFT)];

#[test]
fn a_window_shows_the_terminal_and_feeds_it() {
    input_reaches_the_child();
    a_plain_compositor_is_enough();
}

fn input_reaches_the_child() {
    let output = std::env::temp_dir().join(format!("xtty-wayland-{}", process::id()));
    let received = {
        let output = output.clone();
        move || fs::read(&output).unwrap_or_default()
    };
    let (client, server) = UnixStream::pair().unwrap();
    let compositor = move || {
        let mut compositor = Compositor::new(server, true, true);
        compositor.wait("a window", |state| state.committed && state.fractional.is_some());
        assert!(compositor.state.full_screen);
        compositor.state.fractional.as_ref().unwrap().preferred_scale(180);
        compositor.configure(800, 600);
        compositor.wait("the painted cells", |state| {
            state.title == "ready" && state.shown.as_ref().is_some_and(|shown| shown.count(GREEN) > 0)
        });
        let first = compositor.state.shown.as_ref().unwrap();
        assert_eq!((first.size, compositor.state.destination), ((1200, 900), Some((800, 600))));
        let painted = first.count(GREEN);

        // A later frame is assembled from damage, so the old cells must stay.
        compositor.configure(700, 500);
        compositor.wait("the new size", |state| state.shown.as_ref().is_some_and(|shown| shown.size == (1050, 750)));
        compositor.wait("the cells again", |state| state.shown.as_ref().unwrap().count(GREEN) == painted);
        assert_eq!(compositor.state.destination, Some((700, 500)));

        // A keyboard that is unplugged and plugged in again still types.
        let seat = compositor.state.seat.clone().unwrap();
        let unplugged = compositor.state.keyboard.take().unwrap();
        seat.capabilities(wl_seat::Capability::Pointer);
        compositor.wait("the release", |_| !unplugged.is_alive());
        seat.capabilities(wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer);
        compositor.wait("a new keyboard", |state| state.keyboard.is_some());

        let surface = compositor.state.surface.clone().unwrap();
        let serial = compositor.serial();
        compositor.state.keyboard.as_ref().unwrap().enter(serial, &surface, Vec::new());
        compositor.modifiers(0);
        compositor.tap(KEY_A);
        compositor.chord(&[(KEY_LEFTSHIFT, SHIFT)], KEY_A);
        compositor.tap(KEY_UP);
        compositor.tap(KEY_ENTER);
        compositor.chord(&[(KEY_LEFTCTRL, CONTROL)], KEY_C);
        compositor.chord(&[(KEY_LEFTCTRL, CONTROL)], KEY_SLASH);
        compositor.tap(KEY_CAPSLOCK);

        // Uncommitted text must not reach the child.
        let text_input = compositor.state.text_input.clone().unwrap();
        text_input.enter(&surface);
        compositor.wait("the input method", |state| state.text_input_enabled && state.cursor_rect.is_some());
        let (_, y, _, height) = compositor.state.cursor_rect.unwrap();
        assert!(y >= 0 && height > 0 && y + height <= 500, "cursor at {y} with height {height}");
        text_input.preedit_string(Some("に".into()), 0, 0);
        text_input.done(1);
        text_input.commit_string(Some("日本".into()));
        text_input.done(1);

        // Selecting the first row and copying it proves pointer positions
        // follow the scale.
        let pointer = compositor.state.pointer.clone().unwrap();
        let serial = compositor.serial();
        pointer.enter(serial, &surface, 4.0, 10.0);
        compositor.wait("a pointer shape", |state| state.shape == Some(wp_cursor_shape_device_v1::Shape::Text));
        compositor.button(wl_pointer::ButtonState::Pressed);
        pointer.motion(0, 400.0, 10.0);
        compositor.button(wl_pointer::ButtonState::Released);
        compositor.state.selection = None;
        compositor.chord(&COPY, KEY_C);
        compositor.wait("a copy", |state| state.selection.is_some());
        let (mut read, write) = pipe().map(|(read, write)| (File::from(read), write)).unwrap();
        compositor.state.selection.as_ref().unwrap().send("text/plain;charset=utf-8".into(), write.as_fd());
        compositor.display.flush_clients().unwrap();
        drop(write);
        let mut copied = String::new();
        read.read_to_string(&mut copied).unwrap();
        assert_eq!(copied, "copy me");

        compositor.offer("pasted");
        compositor.chord(&COPY, KEY_V);
        let expected = "aA\x1b[A\r\x03\x1f\x1b日本pasted".as_bytes();
        compositor.wait("the bytes", |_| received().len() >= expected.len());
        assert_eq!(received(), expected, "{:?}", String::from_utf8_lossy(&received()));

        // Text with a newline could run a command, so it needs a second paste.
        compositor.offer("x\ny");
        compositor.key(KEY_LEFTCTRL, wl_keyboard::KeyState::Pressed);
        compositor.key(KEY_LEFTSHIFT, wl_keyboard::KeyState::Pressed);
        compositor.modifiers(CONTROL | SHIFT);
        compositor.key(KEY_V, wl_keyboard::KeyState::Pressed);
        compositor.wait("a warning", |state| state.title.contains("Paste again"));
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(500) {
            compositor.turn();
        }
        compositor.key(KEY_V, wl_keyboard::KeyState::Released);
        compositor.key(KEY_LEFTSHIFT, wl_keyboard::KeyState::Released);
        compositor.key(KEY_LEFTCTRL, wl_keyboard::KeyState::Released);
        compositor.modifiers(0);
        assert_eq!(received(), expected);
        assert!(compositor.state.title.contains("Paste again"));
        compositor.chord(&COPY, KEY_V);
        compositor.wait("the confirmed paste", |_| received().len() >= expected.len() + 3);
        assert_eq!(&received()[expected.len()..], b"x\ry");
        compositor.wait("the title", |state| state.title == "ready");

        let before = received().len();
        compositor.key(KEY_B, wl_keyboard::KeyState::Pressed);
        compositor.wait("key repeat", |_| received().len() >= before + 3);
        compositor.key(KEY_B, wl_keyboard::KeyState::Released);
        assert!(received()[before..].iter().all(|byte| *byte == b'b'));

        compositor.state.toplevel.as_ref().unwrap().close();
        compositor.wait_for_exit();
    };

    // The title says the child is ready to read raw bytes.
    let script = r#"stty raw -echo; printf '\033[2J\033[Hcopy me\r\n\033[48;2;10;200;30m    \033[0m\033]2;ready\a'; exec cat > "$0""#;
    run(client, &["/bin/sh", "-c", script, output.to_str().unwrap()], Placement::FullScreen, compositor);
    fs::remove_file(&output).unwrap();
}

/// Without optional protocols the window falls back to whole scales and the
/// pixel format every compositor supports. It closes with its child, and asks
/// for full screen only when told to.
fn a_plain_compositor_is_enough() {
    let (client, server) = UnixStream::pair().unwrap();
    let compositor = move || {
        let mut compositor = Compositor::new(server, false, false);
        compositor.wait("a window", |state| state.committed);
        assert!(!compositor.state.full_screen);
        compositor.state.surface.as_ref().unwrap().preferred_buffer_scale(2);
        compositor.configure(400, 300);
        compositor.wait("the painted cells", |state| state.shown.as_ref().is_some_and(|shown| shown.count(GREEN) > 0));
        assert_eq!((compositor.state.shown.as_ref().unwrap().size, compositor.state.buffer_scale), ((800, 600), 2));
        compositor.modifiers(0);
        compositor.tap(KEY_A);
        compositor.wait_for_exit();
    };
    let script = r"stty raw -echo; printf '\033[48;2;10;200;30m    \033[0m'; dd bs=1 count=1 >/dev/null 2>&1";
    run(client, &["/bin/sh", "-c", script], Placement::Windowed, compositor);
}

fn run(stream: UnixStream, command: &[&str], placement: Placement, compositor: impl FnOnce() + Send) {
    thread::scope(|scope| {
        let compositor = scope.spawn(compositor);
        let connection = wayland_client::Connection::from_socket(stream).unwrap();
        let result = xtty::wayland::run(&connection, command, Features::NONE, placement);
        drop(connection);
        if let Err(error) = &result {
            eprintln!("the window failed: {error}");
        }
        compositor.join().unwrap();
        result.unwrap();
    });
}

macro_rules! global {
    ($interface:ty) => {
        global!($interface, |_state, _resource| {});
    };
    ($interface:ty, |$state:ident, $resource:ident| $body:expr) => {
        impl GlobalDispatch<$interface, ()> for State {
            fn bind(
                $state: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$interface>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                let $resource = init.init(resource, ());
                $body
            }
        }
    };
}

macro_rules! on {
    ($interface:ty) => {
        on!($interface, (), |_state, _resource, _data, _init, _request| {});
    };
    ($interface:ty, $data:ty, |$state:ident, $resource:ident, $user:ident, $init:ident, $request:ident| $body:expr) => {
        impl Dispatch<$interface, $data> for State {
            fn request(
                $state: &mut Self,
                _: &Client,
                $resource: &$interface,
                $request: <$interface as Resource>::Request,
                $user: &$data,
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) {
                $body
            }
        }
    };
}

global!(wl_compositor::WlCompositor);
global!(xdg_wm_base::XdgWmBase);
global!(wl_data_device_manager::WlDataDeviceManager);
global!(wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
global!(zwp_text_input_manager_v3::ZwpTextInputManagerV3);
global!(wp_viewporter::WpViewporter);
global!(wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
global!(wl_shm::WlShm, |state, shm| {
    shm.format(wl_shm::Format::Argb8888);
    shm.format(wl_shm::Format::Xrgb8888);
    if state.abgr {
        shm.format(wl_shm::Format::Abgr8888);
    }
});
global!(wl_seat::WlSeat, |state, seat| {
    seat.capabilities(wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer);
    state.seat = Some(seat);
});

on!(wl_callback::WlCallback);
on!(wl_keyboard::WlKeyboard);
on!(wl_pointer::WlPointer);
on!(wl_buffer::WlBuffer, Memory, |_state, _buffer, _memory, _init, _request| {});
on!(wl_data_source::WlDataSource);
on!(wp_fractional_scale_v1::WpFractionalScaleV1);

on!(wl_compositor::WlCompositor, (), |state, _compositor, _data, init, request| {
    if let wl_compositor::Request::CreateSurface { id } = request {
        state.surface = Some(init.init(id, ()));
    }
});

on!(wl_surface::WlSurface, (), |state, _surface, _data, init, request| match request {
    wl_surface::Request::Attach { buffer, .. } => state.attached = buffer,
    wl_surface::Request::Frame { callback } => state.callbacks.push(init.init(callback, ())),
    wl_surface::Request::SetBufferScale { scale } => state.buffer_scale = scale,
    wl_surface::Request::Commit => {
        state.committed = true;
        if let Some(buffer) = state.attached.take() {
            state.shown = Some(Image::read(buffer.data::<Memory>().unwrap()));
            buffer.release();
        }
        for callback in state.callbacks.drain(..) {
            callback.done(0);
        }
    }
    _ => {}
});

on!(wl_shm::WlShm, (), |_state, _shm, _data, init, request| {
    if let wl_shm::Request::CreatePool { id, fd, .. } = request {
        init.init(id, Arc::new(File::from(fd)));
    }
});

on!(wl_shm_pool::WlShmPool, Arc<File>, |_state, _pool, file, init, request| {
    if let wl_shm_pool::Request::CreateBuffer { id, offset, width, height, stride, format: WEnum::Value(format) } = request {
        assert_eq!(stride, width * 4);
        init.init(id, Memory { file: Arc::clone(file), offset: offset as u64, size: (width, height), format });
    }
});

on!(xdg_wm_base::XdgWmBase, (), |state, _shell, _data, init, request| {
    if let xdg_wm_base::Request::GetXdgSurface { id, .. } = request {
        state.xdg_surface = Some(init.init(id, ()));
    }
});

on!(xdg_surface::XdgSurface, (), |state, _surface, _data, init, request| {
    if let xdg_surface::Request::GetToplevel { id } = request {
        state.toplevel = Some(init.init(id, ()));
    }
});

on!(xdg_toplevel::XdgToplevel, (), |state, _toplevel, _data, _init, request| {
    match request {
        xdg_toplevel::Request::SetTitle { title } => state.title = title,
        xdg_toplevel::Request::SetFullscreen { .. } => state.full_screen = true,
        _ => {}
    }
});

on!(wp_viewporter::WpViewporter, (), |_state, _viewporter, _data, init, request| {
    if let wp_viewporter::Request::GetViewport { id, .. } = request {
        init.init(id, ());
    }
});

on!(wp_viewport::WpViewport, (), |state, _viewport, _data, _init, request| {
    if let wp_viewport::Request::SetDestination { width, height } = request {
        state.destination = Some((width, height));
    }
});

on!(wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, (), |state, _manager, _data, init, request| {
    if let wp_fractional_scale_manager_v1::Request::GetFractionalScale { id, .. } = request {
        state.fractional = Some(init.init(id, ()));
    }
});

on!(wl_seat::WlSeat, (), |state, _seat, _data, init, request| match request {
    wl_seat::Request::GetKeyboard { id } => {
        let keyboard = init.init(id, ());
        let mut file = File::from(rustix::fs::memfd_create("keymap", rustix::fs::MemfdFlags::CLOEXEC).unwrap());
        file.write_all(KEYMAP.as_bytes()).unwrap();
        file.write_all(&[0]).unwrap();
        keyboard.keymap(wl_keyboard::KeymapFormat::XkbV1, file.as_fd(), KEYMAP.len() as u32 + 1);
        keyboard.repeat_info(50, 200);
        state.keyboard = Some(keyboard);
    }
    wl_seat::Request::GetPointer { id } => state.pointer = Some(init.init(id, ())),
    _ => {}
});

on!(wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, (), |_state, _manager, _data, init, request| {
    if let wp_cursor_shape_manager_v1::Request::GetPointer { cursor_shape_device, .. } = request {
        init.init(cursor_shape_device, ());
    }
});

on!(wp_cursor_shape_device_v1::WpCursorShapeDeviceV1, (), |state, _device, _data, _init, request| {
    if let wp_cursor_shape_device_v1::Request::SetShape { shape: WEnum::Value(shape), .. } = request {
        state.shape = Some(shape);
    }
});

on!(zwp_text_input_manager_v3::ZwpTextInputManagerV3, (), |state, _manager, _data, init, request| {
    if let zwp_text_input_manager_v3::Request::GetTextInput { id, .. } = request {
        state.text_input = Some(init.init(id, ()));
    }
});

on!(zwp_text_input_v3::ZwpTextInputV3, (), |state, _input, _data, _init, request| match request {
    zwp_text_input_v3::Request::Enable => state.text_input_enabled = true,
    zwp_text_input_v3::Request::Disable => state.text_input_enabled = false,
    zwp_text_input_v3::Request::SetCursorRectangle { x, y, width, height } => {
        state.cursor_rect = Some((x, y, width, height));
    }
    _ => {}
});

on!(wl_data_device_manager::WlDataDeviceManager, (), |state, _manager, _data, init, request| match request {
    wl_data_device_manager::Request::CreateDataSource { id } => {
        init.init(id, ());
    }
    wl_data_device_manager::Request::GetDataDevice { id, .. } => state.device = Some(init.init(id, ())),
    _ => {}
});

on!(wl_data_device::WlDataDevice, (), |state, _device, _data, _init, request| {
    if let wl_data_device::Request::SetSelection { source, .. } = request {
        state.selection = source;
    }
});

on!(wl_data_offer::WlDataOffer, String, |_state, _offer, text, _init, request| {
    if let wl_data_offer::Request::Receive { fd, .. } = request {
        File::from(fd).write_all(text.as_bytes()).unwrap();
    }
});
