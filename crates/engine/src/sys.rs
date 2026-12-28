//! Declarations for `src/main_engine.zig` in the pinned Ghostty revision.
//! The `layout_matches_engine` test compares every size and offset here with
//! the archive.

use std::ffi::{c_char, c_int, c_void};

pub const ABI_VERSION: u32 = 7;

#[repr(C)]
pub struct Engine {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct Options {
    pub abi_version: u32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub argv: *const *const c_char,
    pub argc: usize,
    pub terminfo: *const c_char,
    pub sound: bool,
    pub crt_effect: bool,
    pub metal_source: *const c_char,
    pub native_layer: bool,
    pub shader_animation: u8,
    pub wakeup: Option<unsafe extern "C" fn(*mut c_void)>,
    pub userdata: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
pub struct Frame {
    pub pixels: *const u8,
    pub pixels_len: usize,
    pub width: u32,
    pub height: u32,
    pub revision: u64,
    pub damage: *const Rect,
    pub damage_len: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub bells: u64,
    pub columns: u32,
    pub rows: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    pub child_exited: bool,
    pub close_requested: bool,
    /// Answer with [`Engine::paste`](crate::Engine::paste), using empty text
    /// when the clipboard has none.
    pub paste_requested: bool,
    pub(crate) mouse_shape: c_int,
}

/// The middle of the bottom edge of the cursor's cell, in logical pixels from
/// the top left corner, and the size of the uncommitted text there.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImePoint {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
pub struct Bytes {
    pub ptr: *const u8,
    pub len: usize,
}

#[repr(C)]
pub struct Key {
    pub keycode: u32,
    pub action: c_int,
    pub mods: u16,
    pub consumed_mods: u16,
    pub unshifted_codepoint: u32,
    pub text: *const u8,
    pub text_len: usize,
    pub composing: bool,
    pub text_only: bool,
}

unsafe extern "C" {
    pub unsafe fn ghostty_engine_new(options: *const Options, out: *mut *mut Engine) -> c_int;
    pub unsafe fn ghostty_engine_free(engine: *mut Engine);
    pub unsafe fn ghostty_engine_tick(engine: *mut Engine) -> c_int;
    #[cfg(target_os = "macos")]
    pub unsafe fn ghostty_engine_layer(engine: *mut Engine) -> *mut c_void;
    #[cfg(target_os = "macos")]
    pub unsafe fn ghostty_engine_display(engine: *mut Engine, display: u32);
    pub unsafe fn ghostty_engine_take_frame(engine: *mut Engine, out: *mut Frame) -> bool;
    pub unsafe fn ghostty_engine_snapshot(engine: *mut Engine, out: *mut Snapshot);
    pub unsafe fn ghostty_engine_resize(engine: *mut Engine, width: u32, height: u32, scale: f32) -> c_int;
    pub unsafe fn ghostty_engine_focus(engine: *mut Engine, focused: bool) -> c_int;
    pub unsafe fn ghostty_engine_key(engine: *mut Engine, key: *const Key) -> c_int;
    pub unsafe fn ghostty_engine_translation_mods(engine: *mut Engine, mods: u16) -> u16;
    pub unsafe fn ghostty_engine_preedit(engine: *mut Engine, text: *const u8, len: usize) -> c_int;
    pub unsafe fn ghostty_engine_ime_point(engine: *mut Engine, out: *mut ImePoint);
    pub unsafe fn ghostty_engine_mouse_move(engine: *mut Engine, x: f32, y: f32, mods: u16) -> c_int;
    pub unsafe fn ghostty_engine_mouse_button(engine: *mut Engine, button: c_int, pressed: bool, mods: u16) -> c_int;
    pub unsafe fn ghostty_engine_scroll(engine: *mut Engine, x: f64, y: f64, precise: bool) -> c_int;
    pub unsafe fn ghostty_engine_paste(engine: *mut Engine, text: *const u8, len: usize, confirmed: bool) -> c_int;
    pub unsafe fn ghostty_engine_take_copied(engine: *mut Engine) -> Bytes;
    pub unsafe fn ghostty_engine_title(engine: *mut Engine) -> Bytes;
    pub unsafe fn ghostty_engine_text(engine: *mut Engine, kind: c_int) -> Bytes;
    pub unsafe fn ghostty_engine_sound_key(engine: *mut Engine, keycode: u32, action: c_int, repeat: bool, flags: u64);
    pub unsafe fn ghostty_engine_visible(engine: *mut Engine, visible: bool) -> c_int;
    pub unsafe fn ghostty_engine_feed(engine: *mut Engine, bytes: *const u8, len: usize);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    unsafe extern "C" {
        safe fn ghostty_engine_abi_version() -> u32;
        unsafe fn ghostty_engine_layout(len: *mut usize) -> *const u32;
    }

    macro_rules! layout {
        ($($name:ident { $($field:ident),+ $(,)? })+) => {
            vec![$(size_of::<$name>(), $(offset_of!($name, $field)),+),+]
        };
    }

    #[test]
    fn layout_matches_engine() {
        let ours = layout! {
            Options { abi_version, width, height, scale, argv, argc, terminfo, sound, crt_effect, metal_source, native_layer, shader_animation, wakeup, userdata }
            Rect { x, y, width, height }
            Frame { pixels, pixels_len, width, height, revision, damage, damage_len }
            Snapshot { bells, columns, rows, cell_width, cell_height, child_exited, close_requested, paste_requested, mouse_shape }
            ImePoint { x, y, width, height }
            Bytes { ptr, len }
            Key { keycode, action, mods, consumed_mods, unshifted_codepoint, text, text_len, composing, text_only }
        };
        let mut len = 0;
        // SAFETY: the engine returns a pointer to `len` static values.
        let theirs = unsafe {
            let ptr = ghostty_engine_layout(&mut len);
            std::slice::from_raw_parts(ptr, len)
        };
        assert_eq!(ours, theirs.iter().map(|&v| v as usize).collect::<Vec<_>>());
        assert_eq!(ghostty_engine_abi_version(), ABI_VERSION);
    }
}
