//! Turns the compositor's key events into engine keys, following its keymap.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};
use std::{error, io};

use kbvm::lookup::LookupTable;
use kbvm::{GroupIndex, Keycode, Keysym, ModifierMask, syms};
use xtty_engine::{Action, Key, Mods};

const MAX_KEYMAP_BYTES: u32 = 4 * 1024 * 1024;

/// XKB keycodes are evdev codes with this offset.
const XKB_OFFSET: u32 = 8;

/// The key that a symbol is printed on. The engine encodes these keys by
/// position, so when a keymap moves one, such as Escape to Caps Lock, its
/// position has to move as well. Virtual keyboards number their keys freely.
const POSITIONS: [(Keysym, u32); 80] = [
    (syms::Escape, 1),
    (syms::BackSpace, 14),
    (syms::Tab, 15),
    (syms::ISO_Left_Tab, 15),
    (syms::Return, 28),
    (syms::Control_L, 29),
    (syms::Shift_L, 42),
    (syms::Shift_R, 54),
    (syms::Alt_L, 56),
    (syms::Caps_Lock, 58),
    (syms::F1, 59),
    (syms::F2, 60),
    (syms::F3, 61),
    (syms::F4, 62),
    (syms::F5, 63),
    (syms::F6, 64),
    (syms::F7, 65),
    (syms::F8, 66),
    (syms::F9, 67),
    (syms::F10, 68),
    (syms::F11, 87),
    (syms::F12, 88),
    (syms::F13, 183),
    (syms::F14, 184),
    (syms::F15, 185),
    (syms::F16, 186),
    (syms::F17, 187),
    (syms::F18, 188),
    (syms::F19, 189),
    (syms::F20, 190),
    (syms::F21, 191),
    (syms::F22, 192),
    (syms::F23, 193),
    (syms::F24, 194),
    (syms::Num_Lock, 69),
    (syms::Scroll_Lock, 70),
    (syms::KP_7, 71),
    (syms::KP_8, 72),
    (syms::KP_9, 73),
    (syms::KP_Subtract, 74),
    (syms::KP_4, 75),
    (syms::KP_5, 76),
    (syms::KP_6, 77),
    (syms::KP_Add, 78),
    (syms::KP_1, 79),
    (syms::KP_2, 80),
    (syms::KP_3, 81),
    (syms::KP_0, 82),
    (syms::KP_Decimal, 83),
    (syms::KP_Multiply, 55),
    (syms::KP_Enter, 96),
    (syms::Control_R, 97),
    (syms::KP_Divide, 98),
    (syms::Print, 99),
    (syms::Alt_R, 100),
    (syms::Home, 102),
    (syms::Up, 103),
    (syms::Prior, 104),
    (syms::Left, 105),
    (syms::Right, 106),
    (syms::End, 107),
    (syms::Down, 108),
    (syms::Next, 109),
    (syms::Insert, 110),
    (syms::Delete, 111),
    (syms::KP_Home, 102),
    (syms::KP_Up, 103),
    (syms::KP_Prior, 104),
    (syms::KP_Left, 105),
    (syms::KP_Right, 106),
    (syms::KP_End, 107),
    (syms::KP_Down, 108),
    (syms::KP_Next, 109),
    (syms::KP_Insert, 110),
    (syms::KP_Delete, 111),
    (syms::KP_Equal, 117),
    (syms::Pause, 119),
    (syms::Super_L, 125),
    (syms::Super_R, 126),
    (syms::Menu, 127),
];

/// Whether a character belongs on the key with this evdev code. The engine must
/// not take a letter that a virtual keyboard put elsewhere for, say, Escape.
fn types_text(key: u32) -> bool {
    matches!(key, 2..=13 | 16..=27 | 30..=41 | 43..=53 | 57 | 86 | 89 | 124)
}

/// What each modifier key holds, and the bit for its side.
const MODIFIERS: [(Keysym, Mods, Mods); 8] = [
    (syms::Shift_L, Mods::SHIFT, Mods::NONE),
    (syms::Shift_R, Mods::SHIFT, Mods::RIGHT_SHIFT),
    (syms::Control_L, Mods::CTRL, Mods::NONE),
    (syms::Control_R, Mods::CTRL, Mods::RIGHT_CTRL),
    (syms::Alt_L, Mods::ALT, Mods::NONE),
    (syms::Alt_R, Mods::ALT, Mods::RIGHT_ALT),
    (syms::Super_L, Mods::SUPER, Mods::NONE),
    (syms::Super_R, Mods::SUPER, Mods::RIGHT_SUPER),
];

fn mods(mask: ModifierMask) -> Mods {
    let mut mods = Mods::NONE;
    for (bit, modifier) in [
        (ModifierMask::SHIFT, Mods::SHIFT),
        (ModifierMask::LOCK, Mods::CAPS_LOCK),
        (ModifierMask::CONTROL, Mods::CTRL),
        (ModifierMask::MOD1, Mods::ALT),
        (ModifierMask::MOD2, Mods::NUM_LOCK),
        (ModifierMask::MOD4, Mods::SUPER),
    ] {
        if mask & bit != ModifierMask::NONE {
            mods = mods | modifier;
        }
    }
    mods
}

/// One key transition with the text it types.
#[derive(Debug, PartialEq, Eq)]
pub struct Stroke {
    /// The physical key, before the keymap moved it.
    pub physical: u32,
    /// None when only the text says which key it is.
    code: Option<u32>,
    action: Action,
    mods: Mods,
    consumed_mods: Mods,
    unshifted: Option<char>,
    text: String,
}

impl Stroke {
    pub fn key(&self) -> Key<'_> {
        Key {
            code: self.code,
            action: self.action,
            mods: self.mods,
            consumed_mods: self.consumed_mods,
            unshifted: self.unshifted,
            text: &self.text,
            composing: false,
        }
    }
}

struct Held {
    key: u32,
    next: Instant,
}

#[derive(Default)]
pub struct Keyboard {
    table: Option<LookupTable>,
    group: GroupIndex,
    mask: ModifierMask,
    /// Modifier keys that are down.
    down: Vec<(u32, Mods, Mods)>,
    /// The delay before a held key repeats, and the time between repeats.
    pace: Option<(Duration, Duration)>,
    held: Option<Held>,
}

impl Keyboard {
    pub fn set_keymap(&mut self, file: &File, size: u32) -> Result<(), Box<dyn error::Error>> {
        self.release_all();
        self.table = None;
        if size > MAX_KEYMAP_BYTES {
            return Err(io::Error::other("the keymap is too large").into());
        }
        let mut text = vec![0; size as usize];
        file.read_exact_at(&mut text, 0)?;
        let end = text.iter().position(|byte| *byte == 0).unwrap_or(text.len());
        let context = kbvm::xkb::Context::builder().build();
        let keymap = context
            .keymap_from_bytes(kbvm::xkb::diagnostic::WriteToLog, None, &text[..end])
            .map_err(|error| io::Error::other(error.to_string()))?;
        self.table = Some(keymap.to_builder().build_lookup_table());
        Ok(())
    }

    pub fn set_modifiers(&mut self, mask: u32, group: u32) {
        self.mask = ModifierMask(mask);
        self.group = GroupIndex(group);
    }

    /// A rate of zero turns repeat off, as the protocol specifies.
    pub fn set_pace(&mut self, rate: i32, delay: i32) {
        self.pace = u32::try_from(rate).ok().filter(|rate| *rate > 0).map(|rate| {
            (Duration::from_millis(delay.max(0) as u64), Duration::from_secs(1) / rate)
        });
        self.held = None;
    }

    pub fn mods(&self) -> Mods {
        mods(self.mask)
    }

    pub fn press(&mut self, key: u32, now: Instant) -> Option<Stroke> {
        let table = self.table.as_ref()?;
        if table.repeats(Keycode::from_evdev(key)) {
            self.held = self.pace.map(|(delay, _)| Held { key, next: now + delay });
        }
        self.stroke(key, Action::Press)
    }

    pub fn release(&mut self, key: u32) -> Option<Stroke> {
        if self.held.as_ref().is_some_and(|held| held.key == key) {
            self.held = None;
        }
        self.stroke(key, Action::Release)
    }

    pub fn release_all(&mut self) {
        self.held = None;
        self.down.clear();
    }

    pub fn cancel_repeat(&mut self) {
        self.held = None;
    }

    pub fn next_repeat(&self) -> Option<Instant> {
        self.held.as_ref().map(|held| held.next)
    }

    /// The held key, when it is due. A stalled loop gets one repeat, not a burst.
    pub fn repeated(&mut self, now: Instant) -> Option<Stroke> {
        let (_, interval) = self.pace?;
        let held = self.held.as_mut().filter(|held| held.next <= now)?;
        held.next = (held.next + interval).max(now);
        let key = held.key;
        self.stroke(key, Action::Repeat)
    }

    fn stroke(&mut self, key: u32, action: Action) -> Option<Stroke> {
        let table = self.table.as_ref()?;
        let typed = |mask| table.lookup(self.group, mask, Keycode::from_evdev(key)).with_ctrl_transform(false);
        let lookup = typed(self.mask);
        let symbol = lookup.into_iter().next().map(|found| found.keysym());
        let position = POSITIONS.iter().find(|(known, _)| Some(*known) == symbol).map(|(_, position)| *position);
        let printable = |found: kbvm::lookup::KeysymProps| found.char().filter(|c| !c.is_control());
        let text = match action {
            Action::Release => String::new(),
            _ => lookup.into_iter().filter_map(printable).collect(),
        };
        let consumed_mods = mods(self.mask & !lookup.remaining_mods());
        let unshifted = typed(ModifierMask::NONE).into_iter().find_map(printable);
        let code = position.or((unshifted.is_none() || types_text(key)).then_some(key));

        // The compositor reports new modifiers only after the key that
        // changed them.
        let mut held = mods(self.mask);
        let modifier = MODIFIERS.iter().find(|(known, ..)| Some(*known) == symbol);
        self.down.retain(|(down, ..)| *down != key);
        if let Some((_, modifier, side)) = modifier {
            if action != Action::Release {
                self.down.push((key, *modifier, *side));
                held = held | *modifier;
            } else if !self.down.iter().any(|(_, other, _)| other == modifier) {
                held = held.without(*modifier);
            }
        }
        for (_, modifier, side) in &self.down {
            if held.contains(*modifier) {
                held = held | *side;
            }
        }

        Some(Stroke {
            physical: key + XKB_OFFSET,
            code: code.map(|code| code + XKB_OFFSET),
            action,
            mods: held,
            consumed_mods,
            unshifted,
            text,
        })
    }
}
