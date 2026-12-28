//! Safe ownership over the Ghostty engine: a full terminal surface with its
//! PTY, input encoder, fonts and renderer: Metal on macOS, software on Linux.
//! The host supplies the window and the event loop.

use std::ffi::{CString, c_int, c_void};
use std::marker::PhantomData;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;
use std::{fmt, ptr, slice};

mod sys;

pub use sys::{ImePoint, Rect, Snapshot};

/// Describes the terminal to programs, as source for tic.
pub const TERMINFO: &str = include_str!(env!("ENGINE_TERMINFO"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidArgument,
    /// The engine owns process-wide state, so only one may exist at a time.
    AlreadyExists,
    Failed,
    /// The text could run a command. Ask the user, then paste it as confirmed.
    UnsafePaste,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::InvalidArgument => "the engine rejected an argument",
            Error::AlreadyExists => "an engine already exists in this process",
            Error::Failed => "the engine failed; its log has the cause",
            Error::UnsafePaste => "the pasted text could run a command",
        })
    }
}

impl std::error::Error for Error {}

fn check(status: c_int) -> Result<(), Error> {
    match status {
        0 => Ok(()),
        1 => Err(Error::InvalidArgument),
        2 => Err(Error::AlreadyExists),
        4 => Err(Error::UnsafePaste),
        _ => Err(Error::Failed),
    }
}

/// # Safety
/// A non-null `bytes.ptr` must point to `bytes.len` readable bytes.
unsafe fn text(bytes: sys::Bytes) -> Option<String> {
    if bytes.ptr.is_null() {
        return None;
    }
    // SAFETY: the caller guarantees it.
    let bytes = unsafe { slice::from_raw_parts(bytes.ptr, bytes.len) };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// Surface size in physical pixels, and physical pixels per logical pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

/// Uniform layout and bindings from the same revision as the engine.
#[cfg(target_os = "macos")]
pub const SHADER_PREFIX: &str = include_str!(env!("ENGINE_SHADER_PREFIX"));

/// Exactly one post-processing pass can be active.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(target_os = "linux", derive(Copy))]
pub enum Effect {
    None,
    Crt,
    /// Metal fragment source with a main0 entry point and the engine's bindings.
    #[cfg(target_os = "macos")]
    Metal(CString),
}

/// When the effect may request frames without terminal damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Animation {
    Off = 0,
    Focused = 1,
    Always = 2,
}

/// Parts of the owner's profile that tests and captures can leave out.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(target_os = "linux", derive(Copy))]
pub struct Features {
    /// Play key sounds and answer `ghostty mute`.
    pub sound: bool,
    pub effect: Effect,
    pub animation: Animation,
}

impl Features {
    pub const NONE: Self = Self { sound: false, effect: Effect::None, animation: Animation::Off };
    pub const ALL: Self = Self { sound: true, effect: Effect::Crt, animation: Animation::Focused };
}

/// A physical key transition, for its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySound {
    Down { repeat: bool },
    Up,
    /// A modifier changed. Carries the raw macOS event flags.
    Flags(u64),
}

/// The pointer the program or the terminal asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Arrow,
    ContextMenu,
    Hand,
    Crosshair,
    Text,
    VerticalText,
    NotAllowed,
    Grab,
    Grabbing,
    ResizeHorizontal,
    ResizeVertical,
}

impl Snapshot {
    /// Shapes without a native equivalent become an arrow.
    pub fn pointer(&self) -> Pointer {
        match self.mouse_shape {
            1 => Pointer::ContextMenu,
            3 => Pointer::Hand,
            7 => Pointer::Crosshair,
            8 => Pointer::Text,
            9 => Pointer::VerticalText,
            14 => Pointer::NotAllowed,
            15 => Pointer::Grab,
            16 => Pointer::Grabbing,
            18 | 21 | 23 | 28 => Pointer::ResizeHorizontal,
            19 | 20 | 22 | 29 => Pointer::ResizeVertical,
            _ => Pointer::Arrow,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Release = 0,
    Press = 1,
    Repeat = 2,
}

/// Held modifiers. The right-hand bits say which side is held and only have
/// meaning together with the modifier itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods(u16);

impl Mods {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1);
    pub const CTRL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);
    pub const CAPS_LOCK: Self = Self(1 << 4);
    pub const NUM_LOCK: Self = Self(1 << 5);
    pub const RIGHT_SHIFT: Self = Self(1 << 6);
    pub const RIGHT_CTRL: Self = Self(1 << 7);
    pub const RIGHT_ALT: Self = Self(1 << 8);
    pub const RIGHT_SUPER: Self = Self(1 << 9);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl std::ops::BitOr for Mods {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left = 1,
    Right = 2,
    Middle = 3,
}

/// A key event with the text the host's layout produced for it.
#[derive(Clone, Copy, Debug)]
pub struct Key<'a> {
    /// macOS virtual keycode or XKB keycode. None is text that no single key
    /// produced, such as an input method commit.
    pub code: Option<u32>,
    pub action: Action,
    pub mods: Mods,
    /// The modifiers that went into producing `text`.
    pub consumed_mods: Mods,
    pub unshifted: Option<char>,
    pub text: &'a str,
    pub composing: bool,
}

/// RGBA8, premultiplied, sRGB encoded, top row first, tightly packed.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pub pixels: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub revision: u64,
    /// Regions changed since `revision - 1`. None means the whole frame.
    pub damage: Option<&'a [Rect]>,
}

type Wakeup = Box<dyn Fn() + Send + Sync>;

pub struct Engine {
    raw: NonNull<sys::Engine>,
    /// Engine threads call through this until `ghostty_engine_free` returns.
    _wakeup: Box<Wakeup>,
    /// The engine must stay on the thread that created it.
    _thread: PhantomData<*mut ()>,
}

unsafe extern "C" fn wake(userdata: *mut c_void) {
    // SAFETY: userdata is the Wakeup owned by the Engine, which outlives
    // every engine thread. A panic here aborts instead of unwinding into Zig.
    let wakeup = unsafe { &*userdata.cast::<Wakeup>() };
    wakeup();
}

impl Engine {
    /// Starts `argv` on a new PTY, or the user's login shell when it is empty,
    /// and draws frames for `take_frame`. `terminfo` is a compiled database
    /// that describes xterm-ghostty; programs see xterm-256color without one.
    /// `wakeup` runs on engine threads when `tick` has work; it should only
    /// signal the host's event loop.
    pub fn new(
        geometry: Geometry,
        argv: &[&str],
        terminfo: Option<&Path>,
        features: Features,
        wakeup: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        Self::start(geometry, argv, terminfo, features, false, wakeup)
    }

    /// As `new`, but draws into the layer that `layer` returns, not into frames.
    #[cfg(target_os = "macos")]
    pub fn with_layer(
        geometry: Geometry,
        argv: &[&str],
        terminfo: Option<&Path>,
        features: Features,
        wakeup: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        Self::start(geometry, argv, terminfo, features, true, wakeup)
    }

    fn start(
        geometry: Geometry,
        argv: &[&str],
        terminfo: Option<&Path>,
        features: Features,
        native_layer: bool,
        wakeup: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let args = argv
            .iter()
            .map(|arg| CString::new(*arg))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::InvalidArgument)?;
        let pointers: Vec<_> = args.iter().map(|arg| arg.as_ptr()).collect();
        let terminfo = terminfo
            .map(|dir| CString::new(dir.as_os_str().as_bytes()))
            .transpose()
            .map_err(|_| Error::InvalidArgument)?;
        let wakeup: Box<Wakeup> = Box::new(Box::new(wakeup));
        let options = sys::Options {
            abi_version: sys::ABI_VERSION,
            width: geometry.width,
            height: geometry.height,
            scale: geometry.scale,
            argv: pointers.as_ptr(),
            argc: pointers.len(),
            terminfo: terminfo.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
            sound: features.sound,
            crt_effect: features.effect == Effect::Crt,
            metal_source: match &features.effect {
                #[cfg(target_os = "macos")]
                Effect::Metal(source) => source.as_ptr(),
                Effect::None | Effect::Crt => ptr::null(),
            },
            native_layer,
            shader_animation: features.animation as u8,
            wakeup: Some(wake),
            userdata: ptr::from_ref(&*wakeup).cast_mut().cast(),
        };
        let mut raw = ptr::null_mut();
        // SAFETY: options and the strings it points to outlive the call, and
        // the wakeup lives until after the engine is freed.
        check(unsafe { sys::ghostty_engine_new(&options, &mut raw) })?;
        Ok(Self {
            raw: NonNull::new(raw).ok_or(Error::Failed)?,
            _wakeup: wakeup,
            _thread: PhantomData,
        })
    }

    pub fn tick(&mut self) -> Result<(), Error> {
        // SAFETY: raw is live and Engine is not Send, so this is its thread.
        check(unsafe { sys::ghostty_engine_tick(self.raw.as_ptr()) })
    }

    /// The CALayer the engine draws into, for the host to put into a view and
    /// keep at the view's size and scale. None unless made by `with_layer`.
    /// The engine holds a reference until it is dropped.
    #[cfg(target_os = "macos")]
    pub fn layer(&mut self) -> Option<NonNull<c_void>> {
        // SAFETY: as for tick.
        NonNull::new(unsafe { sys::ghostty_engine_layer(self.raw.as_ptr()) })
    }

    /// Follows the refresh rate of the display with this CGDirectDisplayID.
    #[cfg(target_os = "macos")]
    pub fn display(&mut self, id: u32) {
        // SAFETY: as for tick.
        unsafe { sys::ghostty_engine_display(self.raw.as_ptr(), id) }
    }

    /// The newest completed frame, or None if none completed since the last call.
    pub fn take_frame(&mut self) -> Option<Frame<'_>> {
        let mut frame = std::mem::MaybeUninit::<sys::Frame>::uninit();
        // SAFETY: as for tick. The engine writes the frame when it returns
        // true and keeps its memory until the next take_frame or free, both
        // of which need the borrow this frame holds.
        unsafe {
            if !sys::ghostty_engine_take_frame(self.raw.as_ptr(), frame.as_mut_ptr()) {
                return None;
            }
            let frame = frame.assume_init();
            Some(Frame {
                pixels: slice::from_raw_parts(frame.pixels, frame.pixels_len),
                width: frame.width,
                height: frame.height,
                revision: frame.revision,
                damage: (!frame.damage.is_null())
                    .then(|| slice::from_raw_parts(frame.damage, frame.damage_len)),
            })
        }
    }

    pub fn snapshot(&mut self) -> Snapshot {
        let mut snapshot = Snapshot::default();
        // SAFETY: as for tick.
        unsafe { sys::ghostty_engine_snapshot(self.raw.as_ptr(), &mut snapshot) };
        snapshot
    }

    pub fn resize(&mut self, geometry: Geometry) -> Result<(), Error> {
        // SAFETY: as for tick.
        check(unsafe {
            sys::ghostty_engine_resize(self.raw.as_ptr(), geometry.width, geometry.height, geometry.scale)
        })
    }

    pub fn focus(&mut self, focused: bool) -> Result<(), Error> {
        // SAFETY: as for tick.
        check(unsafe { sys::ghostty_engine_focus(self.raw.as_ptr(), focused) })
    }

    pub fn key(&mut self, key: Key<'_>) -> Result<(), Error> {
        let event = sys::Key {
            keycode: key.code.unwrap_or_default(),
            text_only: key.code.is_none(),
            action: key.action as c_int,
            mods: key.mods.0,
            consumed_mods: key.consumed_mods.0,
            unshifted_codepoint: key.unshifted.map_or(0, u32::from),
            text: key.text.as_ptr(),
            text_len: key.text.len(),
            composing: key.composing,
        };
        // SAFETY: as for tick; the engine copies the event's text.
        check(unsafe { sys::ghostty_engine_key(self.raw.as_ptr(), &event) })
    }

    /// The modifiers to use when translating a key press to text. Option is
    /// removed on macOS when it acts as Alt.
    pub fn translation_mods(&mut self, mods: Mods) -> Mods {
        // SAFETY: as for tick.
        Mods(unsafe { sys::ghostty_engine_translation_mods(self.raw.as_ptr(), mods.0) })
    }

    /// Shows uncommitted input method text at the cursor. Empty text clears it.
    pub fn preedit(&mut self, text: &str) -> Result<(), Error> {
        // SAFETY: as for tick; the engine copies the text.
        check(unsafe { sys::ghostty_engine_preedit(self.raw.as_ptr(), text.as_ptr(), text.len()) })
    }

    pub fn ime_point(&mut self) -> ImePoint {
        let mut point = ImePoint::default();
        // SAFETY: as for tick.
        unsafe { sys::ghostty_engine_ime_point(self.raw.as_ptr(), &mut point) };
        point
    }

    /// Position in physical pixels from the top left corner. Negative means
    /// the pointer left the surface.
    pub fn mouse_move(&mut self, x: f32, y: f32, mods: Mods) -> Result<(), Error> {
        // SAFETY: as for tick.
        check(unsafe { sys::ghostty_engine_mouse_move(self.raw.as_ptr(), x, y, mods.0) })
    }

    pub fn mouse_button(&mut self, button: Button, pressed: bool, mods: Mods) -> Result<(), Error> {
        // SAFETY: as for tick.
        check(unsafe { sys::ghostty_engine_mouse_button(self.raw.as_ptr(), button as c_int, pressed, mods.0) })
    }

    /// Offsets are pixels when `precise` and wheel steps otherwise.
    pub fn scroll(&mut self, x: f64, y: f64, precise: bool) -> Result<(), Error> {
        // SAFETY: as for tick.
        check(unsafe { sys::ghostty_engine_scroll(self.raw.as_ptr(), x, y, precise) })
    }

    /// Sends clipboard text to the program and answers `Snapshot::paste_requested`.
    pub fn paste(&mut self, text: &str, confirmed: bool) -> Result<(), Error> {
        // SAFETY: as for tick; the engine consumes the text before returning.
        check(unsafe { sys::ghostty_engine_paste(self.raw.as_ptr(), text.as_ptr(), text.len(), confirmed) })
    }

    /// Text the terminal copied since the last call.
    pub fn take_copied(&mut self) -> Option<String> {
        // SAFETY: as for tick; the bytes are copied before the next call.
        unsafe { text(sys::ghostty_engine_take_copied(self.raw.as_ptr())) }
    }

    /// The text on screen. Reading it blocks the terminal, so do not poll it.
    pub fn screen_text(&mut self) -> Option<String> {
        // SAFETY: as for take_copied.
        unsafe { text(sys::ghostty_engine_text(self.raw.as_ptr(), 0)) }
    }

    /// The selected text. It blocks the terminal as `screen_text` does.
    pub fn selected_text(&mut self) -> Option<String> {
        // SAFETY: as for take_copied.
        unsafe { text(sys::ghostty_engine_text(self.raw.as_ptr(), 1)) }
    }

    /// Reports a physical key for its sound, before anything consumes it.
    pub fn sound_key(&mut self, code: u32, transition: KeySound) {
        let (action, repeat, flags) = match transition {
            KeySound::Down { repeat } => (1, repeat, 0),
            KeySound::Up => (2, false, 0),
            KeySound::Flags(flags) => (3, false, flags),
        };
        // SAFETY: as for tick.
        unsafe { sys::ghostty_engine_sound_key(self.raw.as_ptr(), code, action, repeat, flags) }
    }

    /// Rendering pauses while no part of the window can be seen.
    pub fn visible(&mut self, visible: bool) -> Result<(), Error> {
        // SAFETY: as for tick.
        check(unsafe { sys::ghostty_engine_visible(self.raw.as_ptr(), visible) })
    }

    /// The title the program set, once it has set one.
    pub fn title(&mut self) -> Option<String> {
        // SAFETY: as for take_copied.
        unsafe { text(sys::ghostty_engine_title(self.raw.as_ptr())) }
    }

    /// Parses bytes as if the child had written them.
    pub fn feed(&mut self, bytes: &[u8]) {
        // SAFETY: as for tick; the engine consumes the bytes before returning.
        unsafe { sys::ghostty_engine_feed(self.raw.as_ptr(), bytes.as_ptr(), bytes.len()) }
    }
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: raw is live and never used again. This joins every engine
        // thread before the wakeup is dropped.
        unsafe { sys::ghostty_engine_free(self.raw.as_ptr()) }
    }
}
