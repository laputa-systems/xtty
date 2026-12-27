//! A virtual keyboard with real layouts, so that terminals see the same events
//! as from a physical one.

use std::error::Error;
use std::fs;
use std::io::Write;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_keyboard::KeymapFormat, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

use crate::cases::{ALT, ALT_GR, CTRL, Layout, SHIFT, Stroke};

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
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
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);

pub struct Keyboard {
    queue: EventQueue<State>,
    keyboard: ZwpVirtualKeyboardV1,
    layouts: PathBuf,
    layout: Option<Layout>,
    start: Instant,
}

/// The bit of each modifier key in the layouts' masks.
fn mask(modifiers: &[u32]) -> u32 {
    modifiers
        .iter()
        .map(|key| match *key {
            SHIFT => 1,
            CTRL => 1 << 2,
            ALT => 1 << 3,
            ALT_GR => 1 << 7,
            _ => unreachable!("the cases hold no other modifier"),
        })
        .sum()
}

impl Keyboard {
    /// Reads the layouts from files in the directory.
    pub fn plug_in(layouts: &Path) -> Result<Self, Box<dyn Error>> {
        let (globals, queue) = registry_queue_init::<State>(&Connection::connect_to_env()?)?;
        let handle = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ())?;
        let manager: ZwpVirtualKeyboardManagerV1 = globals.bind(&handle, 1..=1, ())?;
        let keyboard = manager.create_virtual_keyboard(&seat, &handle, ());
        Ok(Self { queue, keyboard, layouts: layouts.to_owned(), layout: None, start: Instant::now() })
    }

    fn set_layout(&mut self, layout: Layout) -> Result<(), Box<dyn Error>> {
        if self.layout == Some(layout) {
            return Ok(());
        }
        let mut text = match layout {
            Layout::Loose => LOOSE.as_bytes().to_vec(),
            Layout::Us => fs::read(self.layouts.join("us.xkb"))?,
            Layout::German => fs::read(self.layouts.join("de.xkb"))?,
            Layout::French => fs::read(self.layouts.join("fr.xkb"))?,
        };
        text.push(0);
        let mut file = fs::File::from(memfd_create("keymap", MemfdFlags::CLOEXEC)?);
        file.write_all(&text)?;
        self.keyboard.keymap(KeymapFormat::XkbV1.into(), file.as_fd(), text.len().try_into()?);
        self.layout = Some(layout);
        Ok(())
    }

    pub fn press(&mut self, stroke: &Stroke) -> Result<(), Box<dyn Error>> {
        self.set_layout(stroke.layout)?;
        // The loose layout has modifiers but no keys for them.
        let keys = if stroke.layout == Layout::Loose { &[] } else { stroke.modifiers };
        let time = || self.start.elapsed().as_millis() as u32;
        for (count, key) in keys.iter().enumerate() {
            self.keyboard.key(time(), *key, 1);
            self.keyboard.modifiers(mask(&keys[..=count]), 0, 0, 0);
        }
        self.keyboard.modifiers(mask(stroke.modifiers), 0, 0, 0);
        self.keyboard.key(time(), stroke.key, 1);
        self.keyboard.key(time(), stroke.key, 0);
        for (count, key) in keys.iter().enumerate().rev() {
            self.keyboard.key(time(), *key, 0);
            self.keyboard.modifiers(mask(&keys[..count]), 0, 0, 0);
        }
        self.keyboard.modifiers(0, 0, 0, 0);
        self.queue.roundtrip(&mut State)?;
        Ok(())
    }
}

/// Numbers its keys freely, as wtype and some on-screen keyboards do.
const LOOSE: &str = r#"xkb_keymap {
xkb_keycodes "loose" { minimum = 8; maximum = 255; <K1> = 9; <K2> = 10; <K3> = 11; <K4> = 12; <K5> = 13; <K6> = 14; };
xkb_types "loose" { include "complete" };
xkb_compat "loose" { include "complete" };
xkb_symbols "loose" {
    key <K1> { [ a ] };
    key <K2> { [ Up ] };
    key <K3> { [ F1 ] };
    key <K4> { [ Delete ] };
    key <K5> { [ EuroSign ] };
    key <K6> { [ Return ] };
};
};
"#;
