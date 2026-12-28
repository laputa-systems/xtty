//! One Wayland window over the engine. Everything here runs on one thread;
//! engine threads only make the wakeup descriptor readable.

use std::error::Error as StdError;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fs::{MemfdFlags, memfd_create};
use rustix::pipe::{PipeFlags, pipe_with};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_keyboard,
    wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use wayland_protocols::wp::text_input::zv3::client::{zwp_text_input_manager_v3, zwp_text_input_v3};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use xtty_engine::{Action, Button, Engine, Error, Features, Frame, Geometry, Key, KeySound, Pointer, Rect};

use crate::keyboard::{Keyboard, Stroke};

type Failure = Box<dyn StdError>;

const APP_ID: &str = "xtty";
const INITIAL_SIZE: (u32, u32) = (960, 600);

/// One buffer on screen, one the compositor may still hold, one to draw into.
const MAX_BUFFERS: usize = 3;
const MAX_DAMAGE: usize = 64;

/// Scales are in this many parts per logical pixel, as wp_fractional_scale_v1
/// specifies.
const SCALE_ONE: u32 = 120;

/// The axis value compositors send for one wheel step.
const WHEEL_STEP: f64 = 15.0;

/// Programs that may read copied text at once. One more ends the oldest
/// transfer, which has most likely stalled.
const MAX_RECEIVERS: usize = 16;

const MAX_PASTE_BYTES: usize = 64 * 1024 * 1024;

/// How long a refused paste can be confirmed by pasting it again.
const CONFIRM_PASTE: Duration = Duration::from_secs(5);
const CONFIRM_TITLE: &str = "This text could run a command. Paste again to confirm.";

const TEXT_TYPES: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];

/// Runs `command` in a window until it exits or the window closes.
pub fn run(connection: &Connection, command: &[&str], features: Features) -> Result<(), Failure> {
    let (globals, mut queue) = registry_queue_init::<Window>(connection)?;
    let handle = queue.handle();
    let wakeup = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
    let mut window = Window::new(&globals, &handle, command, features, Arc::clone(&wakeup))?;
    loop {
        queue.dispatch_pending(&mut window)?;
        window.update(&handle)?;
        if window.done {
            return Ok(());
        }
        match connection.flush() {
            Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
            result => result?,
        }
        let Some(guard) = queue.prepare_read() else { continue };
        if window.wait(&guard.connection_fd(), &wakeup)? {
            match guard.read() {
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                result => {
                    result?;
                }
            }
        }
    }
}

/// The parts of a buffer that are older than the newest frame.
enum Stale {
    All,
    Parts(Vec<Rect>),
}

impl Stale {
    fn add(&mut self, damage: Option<&[Rect]>) {
        match (&mut *self, damage) {
            (Stale::Parts(parts), Some(damage)) if parts.len() + damage.len() <= MAX_DAMAGE => parts.extend(damage),
            _ => *self = Stale::All,
        }
    }
}

struct Buffer {
    size: (u32, u32),
    memory: File,
    buffer: wl_buffer::WlBuffer,
    /// Whether the compositor has given the buffer back.
    free: Arc<AtomicBool>,
    stale: Stale,
}

impl Buffer {
    fn new(
        shm: &wl_shm::WlShm,
        size: (u32, u32),
        format: wl_shm::Format,
        handle: &QueueHandle<Window>,
    ) -> Result<Self, Failure> {
        let too_large = || io::Error::other("the window is too large");
        let stride = size.0.checked_mul(4).ok_or_else(too_large)?;
        let bytes = stride.checked_mul(size.1).and_then(|bytes| i32::try_from(bytes).ok()).ok_or_else(too_large)?;
        let memory = File::from(memfd_create("xtty-frame", MemfdFlags::CLOEXEC)?);
        memory.set_len(bytes as u64)?;
        let pool = shm.create_pool(memory.as_fd(), bytes, handle, ());
        let free = Arc::new(AtomicBool::new(true));
        let buffer =
            pool.create_buffer(0, size.0 as i32, size.1 as i32, stride as i32, format, handle, Arc::clone(&free));
        pool.destroy();
        Ok(Self { size, memory, buffer, free, stale: Stale::All })
    }

    fn is_free(&self) -> bool {
        self.free.load(Ordering::Relaxed)
    }

    fn draw(&mut self, frame: &Frame<'_>, swap_red_and_blue: bool) -> io::Result<()> {
        let whole = [Rect { x: 0, y: 0, width: frame.width, height: frame.height }];
        let parts = match &self.stale {
            Stale::All => &whole[..],
            Stale::Parts(parts) => parts,
        };
        let stride = frame.width as usize * 4;
        for part in parts {
            let right = part.x.saturating_add(part.width).min(frame.width);
            let bottom = part.y.saturating_add(part.height).min(frame.height);
            let (x, y) = (part.x as usize * 4, part.y as usize);
            let (width, rows) = (right.saturating_sub(part.x) as usize * 4, bottom.saturating_sub(part.y) as usize);
            if width == 0 || rows == 0 {
                continue;
            }
            // Whole rows are contiguous, so they need only one write.
            let (length, count) = if width == stride { (stride * rows, 1) } else { (width, rows) };
            for row in 0..count {
                let start = (y + row) * stride + x;
                let pixels = &frame.pixels[start..start + length];
                if swap_red_and_blue {
                    let swapped: Vec<u8> = pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
                    self.memory.write_all_at(&swapped, start as u64)?;
                } else {
                    self.memory.write_all_at(pixels, start as u64)?;
                }
            }
        }
        self.stale = Stale::Parts(Vec::new());
        Ok(())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

struct Output {
    output: wl_output::WlOutput,
    scale: u32,
    entered: bool,
}

/// Clipboard text on its way to another program.
struct Outgoing {
    file: File,
    text: Arc<str>,
    written: usize,
}

/// Clipboard text on its way here.
struct Incoming {
    file: File,
    bytes: Vec<u8>,
}

/// An input method applies its changes together when it is done.
#[derive(Default)]
struct Composition {
    preedit: String,
    commit: String,
    shown: bool,
}

struct Window {
    engine: Option<Engine>,
    command: Vec<String>,
    features: Features,
    wakeup: Arc<OwnedFd>,
    failure: Option<Failure>,
    done: bool,

    surface: wl_surface::WlSurface,
    toplevel: xdg_toplevel::XdgToplevel,
    viewport: Option<wp_viewport::WpViewport>,
    title: String,
    /// In logical pixels. The compositor's wish applies once it configures
    /// the surface.
    size: (u32, u32),
    wanted: (u32, u32),
    configured: bool,

    fractional: bool,
    fractional_scale: u32,
    preferred_scale: Option<u32>,
    outputs: Vec<Output>,

    shm: wl_shm::WlShm,
    has_abgr: bool,
    buffers: Vec<Buffer>,
    revision: Option<u64>,
    /// The compositor has not shown the last frame yet.
    frame_pending: bool,

    keyboard_device: Option<wl_keyboard::WlKeyboard>,
    pointer_device: Option<wl_pointer::WlPointer>,
    keyboard: Keyboard,
    /// The newest input event, which proves the user's intent.
    serial: u32,
    wheel: (f64, f64),
    cursor_shape: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    cursor: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    /// The serial of the pointer's entry while it is over the window.
    pointer_entered: Option<u32>,
    pointer: Pointer,

    text_input: Option<zwp_text_input_v3::ZwpTextInputV3>,
    text_input_active: bool,
    composition: Composition,
    cursor_rect: Option<[i32; 4]>,

    clipboard: Option<(wl_data_device_manager::WlDataDeviceManager, wl_data_device::WlDataDevice)>,
    selection: Option<wl_data_offer::WlDataOffer>,
    outgoing: Vec<Outgoing>,
    incoming: Option<Incoming>,
    refused_paste: Option<(String, Instant)>,
}

impl Window {
    fn new(
        globals: &GlobalList,
        handle: &QueueHandle<Self>,
        command: &[&str],
        features: Features,
        wakeup: Arc<OwnedFd>,
    ) -> Result<Self, Failure> {
        let compositor: wl_compositor::WlCompositor = globals.bind(handle, 4..=6, ())?;
        let shell: xdg_wm_base::XdgWmBase = globals.bind(handle, 1..=6, ())?;
        let shm = globals.bind(handle, 1..=1, ())?;
        let seat: wl_seat::WlSeat = globals.bind(handle, 4..=7, ())?;
        // The rest is optional. A compositor without it loses that feature.
        let viewporter: Option<wp_viewporter::WpViewporter> = globals.bind(handle, 1..=1, ()).ok();
        let fractional: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1> =
            globals.bind(handle, 1..=1, ()).ok();
        let text_inputs: Option<zwp_text_input_manager_v3::ZwpTextInputManagerV3> =
            globals.bind(handle, 1..=1, ()).ok();
        let clipboard: Option<wl_data_device_manager::WlDataDeviceManager> = globals.bind(handle, 1..=3, ()).ok();
        let outputs = globals.contents().with_list(|list| {
            list.iter().filter(|global| global.interface == "wl_output" && global.version >= 2).map(|global| global.name).collect::<Vec<_>>()
        });
        let outputs = outputs.into_iter().map(|name| Output {
            output: globals.registry().bind(name, 2, handle, ()),
            scale: 1,
            entered: false,
        });

        let surface = compositor.create_surface(handle, ());
        let toplevel = shell.get_xdg_surface(&surface, handle, ()).get_toplevel(handle, ());
        toplevel.set_app_id(APP_ID.into());
        toplevel.set_title(APP_ID.into());
        toplevel.set_fullscreen(None);
        let viewport = viewporter.map(|viewporter| viewporter.get_viewport(&surface, handle, ()));
        // A fractional buffer needs a viewport to map it onto the surface.
        let fractional = fractional.filter(|_| viewport.is_some());
        if let Some(manager) = &fractional {
            manager.get_fractional_scale(&surface, handle, ());
        }
        surface.commit();

        Ok(Self {
            engine: None,
            command: command.iter().map(|part| part.to_string()).collect(),
            features,
            wakeup,
            failure: None,
            done: false,
            surface,
            toplevel,
            viewport,
            title: APP_ID.into(),
            size: INITIAL_SIZE,
            wanted: INITIAL_SIZE,
            configured: false,
            fractional: fractional.is_some(),
            fractional_scale: SCALE_ONE,
            preferred_scale: None,
            outputs: outputs.collect(),
            shm,
            has_abgr: false,
            buffers: Vec::new(),
            revision: None,
            frame_pending: false,
            keyboard_device: None,
            pointer_device: None,
            keyboard: Keyboard::default(),
            serial: 0,
            wheel: (0.0, 0.0),
            cursor_shape: globals.bind(handle, 1..=1, ()).ok(),
            cursor: None,
            pointer_entered: None,
            pointer: Pointer::Arrow,
            text_input: text_inputs.map(|manager| manager.get_text_input(&seat, handle, ())),
            text_input_active: false,
            composition: Composition::default(),
            cursor_rect: None,
            clipboard: clipboard.map(|manager| {
                let device = manager.get_data_device(&seat, handle, ());
                (manager, device)
            }),
            selection: None,
            outgoing: Vec::new(),
            incoming: None,
            refused_paste: None,
        })
    }

    /// Runs an engine call. A failed call other than a rejected argument is
    /// fatal, because the terminal can no longer be trusted.
    fn with(&mut self, call: impl FnOnce(&mut Engine) -> Result<(), Error>) {
        if let Some(engine) = &mut self.engine
            && call(engine) == Err(Error::Failed)
        {
            self.fail(Error::Failed);
        }
    }

    fn fail(&mut self, failure: impl Into<Failure>) {
        self.failure.get_or_insert_with(|| failure.into());
    }

    fn scale(&self) -> u32 {
        if self.fractional {
            return self.fractional_scale;
        }
        let entered = self.outputs.iter().filter(|output| output.entered).map(|output| output.scale).max();
        self.preferred_scale.or(entered).unwrap_or(1).max(1) * SCALE_ONE
    }

    fn geometry(&self) -> Geometry {
        let scale = self.scale();
        let pixels = |logical: u32| {
            let scaled = (u64::from(logical) * u64::from(scale) + u64::from(SCALE_ONE / 2)) / u64::from(SCALE_ONE);
            scaled.clamp(1, i32::MAX as u64) as u32
        };
        Geometry { width: pixels(self.size.0), height: pixels(self.size.1), scale: scale as f32 / SCALE_ONE as f32 }
    }

    fn geometry_changed(&mut self) {
        let geometry = self.geometry();
        self.with(|engine| engine.resize(geometry));
    }

    /// Applies the size the compositor asked for. The first time, this starts
    /// the terminal, so the child never sees a size the window does not have.
    fn configure(&mut self) {
        self.configured = true;
        self.size = self.wanted;
        if self.engine.is_some() {
            self.geometry_changed();
            return;
        }
        let command: Vec<&str> = self.command.iter().map(String::as_str).collect();
        let wakeup = Arc::clone(&self.wakeup);
        // A full counter means that a wakeup is already waiting.
        let wake = move || {
            let _ = rustix::io::write(&wakeup, &1u64.to_ne_bytes());
        };
        match Engine::new(self.geometry(), &command, crate::terminfo().as_deref(), self.features, wake) {
            Ok(engine) => self.engine = Some(engine),
            Err(error) => self.fail(error),
        }
    }

    /// Brings the window up to date with the engine.
    fn update(&mut self, handle: &QueueHandle<Self>) -> Result<(), Failure> {
        let now = Instant::now();
        if let Some(stroke) = self.keyboard.repeated(now) {
            self.key(&stroke);
        }
        self.transfer();
        self.with(Engine::tick);
        self.present(handle)?;
        if let Some(failure) = self.failure.take() {
            return Err(failure);
        }
        let Some(engine) = &mut self.engine else { return Ok(()) };
        let (snapshot, title, copied) = (engine.snapshot(), engine.title(), engine.take_copied());
        if snapshot.close_requested || snapshot.child_exited {
            self.done = true;
            return Ok(());
        }
        if snapshot.pointer() != self.pointer {
            self.pointer = snapshot.pointer();
            self.show_pointer();
        }
        self.refused_paste.take_if(|(_, until)| *until <= now);
        let title = match self.refused_paste {
            Some(_) => Some(CONFIRM_TITLE.to_owned()),
            None => title,
        };
        let title = title.unwrap_or_else(|| APP_ID.to_owned());
        if title != self.title {
            self.toplevel.set_title(title.clone());
            self.title = title;
        }
        if let (Some(text), Some((manager, device))) = (copied, &self.clipboard) {
            let source = manager.create_data_source(handle, Arc::from(text));
            for kind in TEXT_TYPES {
                source.offer(kind.into());
            }
            device.set_selection(Some(&source), self.serial);
        }
        if snapshot.paste_requested && self.incoming.is_none() {
            self.request_paste()?;
        }
        Ok(())
    }

    /// Sleeps until there is something to do. Says whether the compositor
    /// sent something.
    fn wait(&self, compositor: &impl AsFd, wakeup: &OwnedFd) -> Result<bool, Failure> {
        let refused = self.refused_paste.as_ref().map(|(_, until)| *until);
        let next = self.keyboard.next_repeat().into_iter().chain(refused).min();
        let limit = next.map(|next| next.saturating_duration_since(Instant::now()));
        let limit = limit.map(Timespec::try_from).transpose()?;
        let mut polled = vec![PollFd::new(compositor, PollFlags::IN), PollFd::new(wakeup, PollFlags::IN)];
        polled.extend(self.incoming.iter().map(|incoming| PollFd::new(&incoming.file, PollFlags::IN)));
        polled.extend(self.outgoing.iter().map(|outgoing| PollFd::new(&outgoing.file, PollFlags::OUT)));
        match poll(&mut polled, limit.as_ref()) {
            Err(rustix::io::Errno::INTR) => return Ok(false),
            result => result?,
        };
        if !polled[1].revents().is_empty() {
            // Reading resets the counter. It can only fail when it is zero.
            let _ = rustix::io::read(wakeup, &mut [0; 8]);
        }
        Ok(!polled[0].revents().is_empty())
    }

    fn present(&mut self, handle: &QueueHandle<Self>) -> Result<(), Failure> {
        if self.frame_pending || !self.configured {
            return Ok(());
        }
        let geometry = self.geometry();
        let size = (geometry.width, geometry.height);
        // Destroying a buffer that the compositor still reads would leave its
        // contents undefined.
        self.buffers.retain(|buffer| buffer.size == size || !buffer.is_free());
        let free = self.buffers.iter().position(Buffer::is_free);
        if free.is_none() && self.buffers.len() == MAX_BUFFERS {
            return Ok(());
        }
        let Some(frame) = self.engine.as_mut().and_then(Engine::take_frame) else { return Ok(()) };
        // A frame from before a resize is dropped. One of the right size follows.
        if (frame.width, frame.height) != size {
            return Ok(());
        }
        let follows = self.revision.is_some_and(|revision| revision + 1 == frame.revision);
        let damage = frame.damage.filter(|_| follows);
        for buffer in &mut self.buffers {
            buffer.stale.add(damage);
        }
        self.revision = Some(frame.revision);
        let index = match free {
            Some(index) => index,
            None => {
                let format = if self.has_abgr { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };
                self.buffers.push(Buffer::new(&self.shm, size, format, handle)?);
                self.buffers.len() - 1
            }
        };
        let buffer = &mut self.buffers[index];
        buffer.draw(&frame, !self.has_abgr)?;
        buffer.free.store(false, Ordering::Relaxed);

        let whole = [Rect { x: 0, y: 0, width: size.0, height: size.1 }];
        for rect in damage.unwrap_or(&whole) {
            self.surface.damage_buffer(rect.x as i32, rect.y as i32, rect.width as i32, rect.height as i32);
        }
        self.surface.attach(Some(&buffer.buffer), 0, 0);
        if let Some(viewport) = &self.viewport {
            viewport.set_destination(self.size.0 as i32, self.size.1 as i32);
        } else {
            self.surface.set_buffer_scale((self.scale() / SCALE_ONE) as i32);
        }
        self.surface.frame(handle, ());
        self.surface.commit();
        self.frame_pending = true;
        self.place_input_method();
        Ok(())
    }

    fn key(&mut self, stroke: &Stroke) {
        let key = stroke.key();
        let transition = match key.action {
            Action::Release => KeySound::Up,
            action => KeySound::Down { repeat: action == Action::Repeat },
        };
        if let Some(engine) = &mut self.engine {
            engine.sound_key(stroke.physical, transition);
        }
        self.with(|engine| engine.key(key));
    }

    fn show_pointer(&self) {
        use wp_cursor_shape_device_v1::Shape;
        let (Some(cursor), Some(serial)) = (&self.cursor, self.pointer_entered) else { return };
        cursor.set_shape(
            serial,
            match self.pointer {
                Pointer::Arrow => Shape::Default,
                Pointer::ContextMenu => Shape::ContextMenu,
                Pointer::Hand => Shape::Pointer,
                Pointer::Crosshair => Shape::Crosshair,
                Pointer::Text => Shape::Text,
                Pointer::VerticalText => Shape::VerticalText,
                Pointer::NotAllowed => Shape::NotAllowed,
                Pointer::Grab => Shape::Grab,
                Pointer::Grabbing => Shape::Grabbing,
                Pointer::ResizeHorizontal => Shape::EwResize,
                Pointer::ResizeVertical => Shape::NsResize,
            },
        );
    }

    fn pointer_moved(&mut self, x: f64, y: f64) {
        let scale = f64::from(self.scale()) / f64::from(SCALE_ONE);
        let mods = self.keyboard.mods();
        self.with(|engine| engine.mouse_move((x * scale) as f32, (y * scale) as f32, mods));
    }

    fn scroll(&mut self, axis: wl_pointer::Axis, value: f64) {
        let total = match axis {
            wl_pointer::Axis::HorizontalScroll => &mut self.wheel.0,
            _ => &mut self.wheel.1,
        };
        *total += value / WHEEL_STEP;
        let steps = total.trunc();
        *total -= steps;
        if steps == 0.0 {
            return;
        }
        self.with(|engine| match axis {
            wl_pointer::Axis::HorizontalScroll => engine.scroll(-steps, 0.0, false),
            _ => engine.scroll(0.0, -steps, false),
        });
    }

    /// Tells the input method where the cursor is, for its candidate window.
    fn place_input_method(&mut self) {
        let (Some(text_input), Some(engine), true) = (&self.text_input, &mut self.engine, self.text_input_active) else {
            return;
        };
        let point = engine.ime_point();
        let rect = [point.x, point.y - point.height, point.width.max(1.0), point.height].map(|value| value.round() as i32);
        if self.cursor_rect.replace(rect) != Some(rect) {
            let [x, y, width, height] = rect;
            text_input.set_cursor_rectangle(x, y, width, height);
            text_input.commit();
        }
    }

    fn composed(&mut self) {
        let Composition { preedit, commit, shown } = std::mem::take(&mut self.composition);
        if shown && (preedit.is_empty() || !commit.is_empty()) {
            self.with(|engine| engine.preedit(""));
        }
        if !commit.is_empty() {
            self.with(|engine| {
                engine.key(Key {
                    code: None,
                    action: Action::Press,
                    mods: Default::default(),
                    consumed_mods: Default::default(),
                    unshifted: None,
                    text: &commit,
                    composing: false,
                })
            });
        }
        if !preedit.is_empty() {
            self.composition.shown = true;
            self.with(|engine| engine.preedit(&preedit));
        }
    }

    fn request_paste(&mut self) -> Result<(), Failure> {
        // Holding a paste binding must never confirm its own warning.
        self.keyboard.cancel_repeat();
        let kinds = self.selection.as_ref().and_then(|offer| offer.data::<Mutex<Vec<String>>>());
        let kind = kinds.and_then(|kinds| {
            let kinds = kinds.lock().expect("no holder panics");
            TEXT_TYPES.into_iter().find(|kind| kinds.iter().any(|offered| offered == kind))
        });
        let (Some(offer), Some(kind)) = (&self.selection, kind) else {
            self.with(|engine| engine.paste("", false));
            return Ok(());
        };
        let (read, write) = pipe_with(PipeFlags::CLOEXEC)?;
        rustix::io::ioctl_fionbio(&read, true)?;
        offer.receive(kind.into(), write.as_fd());
        self.incoming = Some(Incoming { file: File::from(read), bytes: Vec::new() });
        Ok(())
    }

    fn paste(&mut self, text: String) {
        let confirmed = self.refused_paste.take().is_some_and(|(refused, until)| {
            Instant::now() < until && refused == text
        });
        let Some(engine) = &mut self.engine else { return };
        match engine.paste(&text, confirmed) {
            Err(Error::UnsafePaste) => self.refused_paste = Some((text, Instant::now() + CONFIRM_PASTE)),
            Err(Error::Failed) => self.fail(Error::Failed),
            _ => {}
        }
    }

    /// Moves clipboard text as far as the pipes allow.
    fn transfer(&mut self) {
        self.outgoing.retain_mut(|Outgoing { file, text, written }| {
            while *written < text.len() {
                match file.write(&text.as_bytes()[*written..]) {
                    Ok(0) => return false,
                    Ok(count) => *written += count,
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => return error.kind() == ErrorKind::WouldBlock,
                }
            }
            false
        });
        let Some(incoming) = &mut self.incoming else { return };
        let limit = (MAX_PASTE_BYTES + 1 - incoming.bytes.len()) as u64;
        match (&incoming.file).take(limit).read_to_end(&mut incoming.bytes) {
            Err(error) if error.kind() == ErrorKind::WouldBlock => return,
            Ok(_) if incoming.bytes.len() <= MAX_PASTE_BYTES => {}
            // Part of a text must not look like all of it.
            result => {
                let reason = result.err().map_or("it is too long".to_owned(), |error| error.to_string());
                eprintln!("xtty: ignored the pasted text: {reason}");
                incoming.bytes.clear();
            }
        }
        let bytes = std::mem::take(&mut incoming.bytes);
        self.incoming = None;
        self.paste(String::from_utf8_lossy(&bytes).into_owned());
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Window {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Window: wl_compositor::WlCompositor);
delegate_noop!(Window: wl_shm_pool::WlShmPool);
delegate_noop!(Window: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Window: wp_viewporter::WpViewporter);
delegate_noop!(Window: wp_viewport::WpViewport);
delegate_noop!(Window: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Window: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Window: wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
delegate_noop!(Window: zwp_text_input_manager_v3::ZwpTextInputManagerV3);

/// Handles the events of one protocol object without user data.
macro_rules! on {
    ($proxy:ty, |$window:ident, $object:ident, $handle:ident, $event:ident| $body:expr) => {
        impl Dispatch<$proxy, ()> for Window {
            fn event(
                $window: &mut Self,
                $object: &$proxy,
                $event: <$proxy as Proxy>::Event,
                _: &(),
                _: &Connection,
                $handle: &QueueHandle<Self>,
            ) {
                $body
            }
        }
    };
}

on!(wl_shm::WlShm, |window, _shm, _handle, event| {
    if let wl_shm::Event::Format { format: WEnum::Value(wl_shm::Format::Abgr8888) } = event {
        window.has_abgr = true;
    }
});

on!(xdg_wm_base::XdgWmBase, |_window, shell, _handle, event| {
    if let xdg_wm_base::Event::Ping { serial } = event {
        shell.pong(serial);
    }
});

on!(xdg_surface::XdgSurface, |window, surface, _handle, event| {
    if let xdg_surface::Event::Configure { serial } = event {
        surface.ack_configure(serial);
        window.configure();
    }
});

on!(xdg_toplevel::XdgToplevel, |window, _toplevel, _handle, event| match event {
    xdg_toplevel::Event::Configure { width, height, states } => {
        // Zero leaves the choice to the window.
        window.wanted = (
            u32::try_from(width).ok().filter(|width| *width > 0).unwrap_or(window.size.0),
            u32::try_from(height).ok().filter(|height| *height > 0).unwrap_or(window.size.1),
        );
        let suspended = (xdg_toplevel::State::Suspended as u32).to_ne_bytes();
        let visible = !states.chunks_exact(4).any(|state| state == suspended);
        window.with(|engine| engine.visible(visible));
    }
    xdg_toplevel::Event::Close => window.done = true,
    _ => {}
});

on!(wl_surface::WlSurface, |window, _surface, _handle, event| {
    match event {
        wl_surface::Event::PreferredBufferScale { factor } => window.preferred_scale = u32::try_from(factor).ok(),
        wl_surface::Event::Enter { output } => {
            window.outputs.iter_mut().filter(|known| known.output == output).for_each(|known| known.entered = true);
        }
        wl_surface::Event::Leave { output } => {
            window.outputs.iter_mut().filter(|known| known.output == output).for_each(|known| known.entered = false);
        }
        _ => return,
    }
    window.geometry_changed();
});

on!(wl_output::WlOutput, |window, output, _handle, event| {
    if let wl_output::Event::Scale { factor } = event {
        let scale = u32::try_from(factor).unwrap_or(1);
        window.outputs.iter_mut().filter(|known| known.output == *output).for_each(|known| known.scale = scale);
        window.geometry_changed();
    }
});

on!(wp_fractional_scale_v1::WpFractionalScaleV1, |window, _object, _handle, event| {
    if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
        && scale > 0
    {
        window.fractional_scale = scale;
        window.geometry_changed();
    }
});

on!(wl_callback::WlCallback, |window, _callback, _handle, event| {
    if let wl_callback::Event::Done { .. } = event {
        window.frame_pending = false;
    }
});

impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for Window {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        free: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            free.store(true, Ordering::Relaxed);
        }
    }
}

on!(wl_seat::WlSeat, |window, seat, handle, event| {
    let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event else { return };
    // Unplugging a device ends its object, and plugging it in needs a new one.
    if !capabilities.contains(wl_seat::Capability::Keyboard) {
        window.keyboard.release_all();
        if let Some(keyboard) = window.keyboard_device.take() {
            keyboard.release();
        }
    } else if window.keyboard_device.is_none() {
        window.keyboard_device = Some(seat.get_keyboard(handle, ()));
    }
    if !capabilities.contains(wl_seat::Capability::Pointer) {
        window.pointer_entered = None;
        if let Some(cursor) = window.cursor.take() {
            cursor.destroy();
        }
        if let Some(pointer) = window.pointer_device.take() {
            pointer.release();
        }
    } else if window.pointer_device.is_none() {
        let pointer = seat.get_pointer(handle, ());
        window.cursor = window.cursor_shape.as_ref().map(|manager| manager.get_pointer(&pointer, handle, ()));
        window.pointer_device = Some(pointer);
    }
});

on!(wl_keyboard::WlKeyboard, |window, _keyboard, _handle, event| match event {
    wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
        if let Err(error) = window.keyboard.set_keymap(&File::from(fd), size) {
            window.fail(format!("cannot use the compositor's keymap: {error}"));
        }
    }
    wl_keyboard::Event::Enter { serial, .. } => {
        window.serial = serial;
        window.with(|engine| engine.focus(true));
    }
    wl_keyboard::Event::Leave { .. } => {
        window.keyboard.release_all();
        window.refused_paste = None;
        if window.incoming.take().is_some() {
            window.with(|engine| engine.paste("", false));
        }
        window.with(|engine| engine.focus(false));
    }
    wl_keyboard::Event::Key { serial, key, state: WEnum::Value(state), .. } => {
        window.serial = serial;
        let stroke = match state {
            wl_keyboard::KeyState::Pressed => window.keyboard.press(key, Instant::now()),
            wl_keyboard::KeyState::Released => window.keyboard.release(key),
            _ => return,
        };
        if let Some(stroke) = stroke {
            window.key(&stroke);
        }
    }
    wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
        window.keyboard.set_modifiers(mods_depressed | mods_latched | mods_locked, group);
    }
    wl_keyboard::Event::RepeatInfo { rate, delay } => window.keyboard.set_pace(rate, delay),
    _ => {}
});

on!(wl_pointer::WlPointer, |window, _pointer, _handle, event| match event {
    wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => {
        window.pointer_entered = Some(serial);
        window.show_pointer();
        window.pointer_moved(surface_x, surface_y);
    }
    wl_pointer::Event::Leave { .. } => {
        window.pointer_entered = None;
        let mods = window.keyboard.mods();
        window.with(|engine| engine.mouse_move(-1.0, -1.0, mods));
    }
    wl_pointer::Event::Motion { surface_x, surface_y, .. } => window.pointer_moved(surface_x, surface_y),
    wl_pointer::Event::Button { serial, button, state: WEnum::Value(state), .. } => {
        window.serial = serial;
        // Codes from linux/input-event-codes.h.
        let button = match button {
            0x110 => Button::Left,
            0x111 => Button::Right,
            0x112 => Button::Middle,
            _ => return,
        };
        let mods = window.keyboard.mods();
        window.with(|engine| engine.mouse_button(button, state == wl_pointer::ButtonState::Pressed, mods));
    }
    wl_pointer::Event::Axis { axis: WEnum::Value(axis), value, .. } => window.scroll(axis, value),
    _ => {}
});

on!(zwp_text_input_v3::ZwpTextInputV3, |window, text_input, _handle, event| match event {
    zwp_text_input_v3::Event::Enter { .. } => {
        window.text_input_active = true;
        window.cursor_rect = None;
        text_input.enable();
        text_input.set_content_type(
            zwp_text_input_v3::ContentHint::None,
            zwp_text_input_v3::ContentPurpose::Terminal,
        );
        text_input.commit();
        window.place_input_method();
    }
    zwp_text_input_v3::Event::Leave { .. } => {
        window.text_input_active = false;
        text_input.disable();
        text_input.commit();
        window.composition = Composition { shown: window.composition.shown, ..Composition::default() };
        window.composed();
    }
    zwp_text_input_v3::Event::PreeditString { text, .. } => window.composition.preedit = text.unwrap_or_default(),
    zwp_text_input_v3::Event::CommitString { text } => window.composition.commit = text.unwrap_or_default(),
    zwp_text_input_v3::Event::Done { .. } => window.composed(),
    _ => {}
});

impl Dispatch<wl_data_device::WlDataDevice, ()> for Window {
    fn event(
        window: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut window.selection, id) {
                    old.destroy();
                }
            }
            // Dropping onto the terminal is not supported.
            wl_data_device::Event::Enter { id: Some(offer), .. } => offer.destroy(),
            _ => {}
        }
    }

    event_created_child!(Window, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Mutex::default()),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, Mutex<Vec<String>>> for Window {
    fn event(
        _: &mut Self,
        _: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        kinds: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            kinds.lock().expect("no holder panics").push(mime_type);
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Arc<str>> for Window {
    fn event(
        window: &mut Self,
        source: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        text: &Arc<str>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // The receiver's end of the pipe must not block this thread.
            wl_data_source::Event::Send { fd, .. } if rustix::io::ioctl_fionbio(&fd, true).is_ok() => {
                if window.outgoing.len() == MAX_RECEIVERS {
                    window.outgoing.remove(0);
                }
                window.outgoing.push(Outgoing { file: File::from(fd), text: Arc::clone(text), written: 0 });
            }
            wl_data_source::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}
