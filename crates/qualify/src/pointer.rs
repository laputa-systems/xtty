//! A virtual pointer on the whole screen.

use std::error::Error;
use std::time::Instant;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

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
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);

/// From linux/input-event-codes.h.
const LEFT: u32 = 0x110;
/// What one step of a wheel is in Wayland's scroll units by convention.
const STEP: f64 = 15.0;

pub struct Pointer {
    queue: EventQueue<State>,
    pointer: ZwlrVirtualPointerV1,
    start: Instant,
}

impl Pointer {
    pub fn plug_in() -> Result<Self, Box<dyn Error>> {
        let (globals, queue) = registry_queue_init::<State>(&Connection::connect_to_env()?)?;
        let handle = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ())?;
        let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&handle, 1..=1, ())?;
        let pointer = manager.create_virtual_pointer(Some(&seat), &handle, ());
        Ok(Self { queue, pointer, start: Instant::now() })
    }

    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    /// Moves to a place in percent of the screen.
    pub fn move_to(&mut self, [x, y]: [u32; 2]) -> Result<(), Box<dyn Error>> {
        self.pointer.motion_absolute(self.time(), x, y, 100, 100);
        self.finish()
    }

    pub fn click(&mut self) -> Result<(), Box<dyn Error>> {
        for state in [wl_pointer::ButtonState::Pressed, wl_pointer::ButtonState::Released] {
            self.pointer.button(self.time(), LEFT, state);
            self.finish()?;
        }
        Ok(())
    }

    /// Turns the wheel one step away from the user.
    pub fn wheel_up(&mut self) -> Result<(), Box<dyn Error>> {
        self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
        self.pointer.axis_discrete(self.time(), wl_pointer::Axis::VerticalScroll, -STEP, -1);
        self.finish()
    }

    fn finish(&mut self) -> Result<(), Box<dyn Error>> {
        self.pointer.frame();
        self.queue.roundtrip(&mut State)?;
        Ok(())
    }
}
