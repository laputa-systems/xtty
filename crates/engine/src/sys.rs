//! Declarations for `src/main_engine.zig` in the pinned Ghostty revision.
//! The `layout_matches_engine` test compares every size and offset here with
//! the archive.

use std::ffi::{c_char, c_int, c_void};

pub const ABI_VERSION: u32 = 1;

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
pub struct State {
    pub bells: u64,
    pub columns: u32,
    pub rows: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    pub child_exited: bool,
    pub close_requested: bool,
}

#[repr(C)]
pub struct Key {
    pub key: c_int,
    pub action: c_int,
    pub mods: u16,
    pub consumed_mods: u16,
    pub unshifted_codepoint: u32,
    pub text: *const u8,
    pub text_len: usize,
    pub composing: bool,
}

unsafe extern "C" {
    pub fn ghostty_engine_new(options: *const Options, out: *mut *mut Engine) -> c_int;
    pub fn ghostty_engine_free(engine: *mut Engine);
    pub fn ghostty_engine_tick(engine: *mut Engine) -> c_int;
    pub fn ghostty_engine_take_frame(engine: *mut Engine, out: *mut Frame) -> bool;
    pub fn ghostty_engine_state(engine: *mut Engine, out: *mut State);
    pub fn ghostty_engine_resize(engine: *mut Engine, width: u32, height: u32, scale: f32) -> c_int;
    pub fn ghostty_engine_focus(engine: *mut Engine, focused: bool) -> c_int;
    pub fn ghostty_engine_key(engine: *mut Engine, key: *const Key) -> c_int;
    pub fn ghostty_engine_feed(engine: *mut Engine, bytes: *const u8, len: usize);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    unsafe extern "C" {
        fn ghostty_engine_abi_version() -> u32;
        fn ghostty_engine_layout(len: *mut usize) -> *const u32;
    }

    macro_rules! layout {
        ($($name:ident { $($field:ident),+ $(,)? })+) => {
            vec![$(size_of::<$name>(), $(offset_of!($name, $field)),+),+]
        };
    }

    #[test]
    fn layout_matches_engine() {
        let ours = layout! {
            Options { abi_version, width, height, scale, argv, argc, wakeup, userdata }
            Rect { x, y, width, height }
            Frame { pixels, pixels_len, width, height, revision, damage, damage_len }
            State { bells, columns, rows, cell_width, cell_height, child_exited, close_requested }
            Key { key, action, mods, consumed_mods, unshifted_codepoint, text, text_len, composing }
        };
        let mut len = 0;
        // SAFETY: the engine returns a pointer to `len` static values.
        let theirs = unsafe {
            let ptr = ghostty_engine_layout(&mut len);
            std::slice::from_raw_parts(ptr, len)
        };
        assert_eq!(ours, theirs.iter().map(|&v| v as usize).collect::<Vec<_>>());
        // SAFETY: no preconditions.
        assert_eq!(unsafe { ghostty_engine_abi_version() }, ABI_VERSION);
    }
}
