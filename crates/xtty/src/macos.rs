//! One AppKit window over the engine. Everything here runs on the main thread;
//! engine threads only ask the main queue to call `TerminalView::sync`.

use std::cell::{Cell, RefCell};
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibilityRole, NSAccessibilityTextAreaRole, NSAlert, NSAlertFirstButtonReturn, NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSCursor,
    NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem, NSPasteboard, NSPasteboardTypeString,
    NSSound, NSTextInputClient, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow, NSWindowDelegate, NSWindowOcclusionState,
    NSWindowStyleMask,
};
use objc2_core_foundation::CFData;
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGEvent, CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSInteger, NSNotFound, NSNotification, NSObjectProtocol, NSPoint, NSRange,
    NSRangePointer, NSRect, NSSize, NSString, NSUInteger, ns_string,
};
use objc2_quartz_core::{CALayer, CATransaction, kCAGravityTopLeft};
use xtty_engine::{Action, Button, Engine, Error, Features, Frame, Geometry, Key, KeySound, Mods, Pointer};

/// Accessibility clients ask for the same text many times in a row.
const TEXT_LIFETIME: Duration = Duration::from_millis(500);

const BELL: &str = "/System/Library/Sounds/Glass.aiff";

const INITIAL_SIZE: NSSize = NSSize::new(960.0, 600.0);

thread_local! {
    static VIEW: RefCell<Option<Retained<TerminalView>>> = const { RefCell::new(None) };
}

pub struct Ivars {
    /// Taken when the window closes, which ends the child and joins the engine.
    engine: RefCell<Option<Engine>>,
    failure: Cell<Option<Error>>,
    pasteboard: Retained<NSPasteboard>,
    /// Uncommitted input method text.
    marked: RefCell<String>,
    /// Text committed while a key press is being interpreted.
    committed: RefCell<Option<Vec<String>>>,
    pointer: Cell<Pointer>,
    /// None when the host is silent.
    bell: Option<Retained<NSSound>>,
    bells: Cell<u64>,
    screen_text: RefCell<Option<(Instant, String)>>,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond main thread use,
    // and TerminalView does not implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct TerminalView;

    unsafe impl NSObjectProtocol for TerminalView {}

    unsafe impl NSWindowDelegate for TerminalView {
        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _: &NSNotification) {
            self.with(|engine| engine.focus(true));
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _: &NSNotification) {
            self.with(|engine| engine.focus(false));
        }

        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn window_did_change_occlusion(&self, _: &NSNotification) {
            let visible = self
                .window()
                .is_some_and(|window| window.occlusionState().contains(NSWindowOcclusionState::Visible));
            self.with(|engine| engine.visible(visible));
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _: &NSNotification) {
            self.stop();
        }
    }

    impl TerminalView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: this is the overridden NSView method with its signature.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.geometry_changed();
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            // SAFETY: this is the overridden NSView method with its signature.
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            self.geometry_changed();
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &cursor(self.ivars().pointer.get()));
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSAccessibilityRole>> {
            // SAFETY: AppKit initialises the constant before main.
            Some(unsafe { NSAccessibilityTextAreaRole }.into())
        }

        #[unsafe(method_id(accessibilityHelp))]
        fn accessibility_help(&self) -> Option<Retained<NSString>> {
            Some(ns_string!("Terminal content area").into())
        }

        #[unsafe(method_id(accessibilityValue))]
        fn accessibility_value(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str(&self.screen_text()))
        }

        #[unsafe(method_id(accessibilitySelectedText))]
        fn accessibility_selected_text(&self) -> Option<Retained<NSString>> {
            let text = self.ivars().engine.borrow_mut().as_mut().and_then(Engine::selected_text);
            text.map(|text| NSString::from_str(&text))
        }

        #[unsafe(method(accessibilityNumberOfCharacters))]
        fn accessibility_number_of_characters(&self) -> NSInteger {
            self.screen_text().encode_utf16().count() as NSInteger
        }

        #[unsafe(method(accessibilityVisibleCharacterRange))]
        fn accessibility_visible_character_range(&self) -> NSRange {
            NSRange::new(0, self.screen_text().encode_utf16().count())
        }

        #[unsafe(method(accessibilityLineForIndex:))]
        fn accessibility_line_for_index(&self, index: NSInteger) -> NSInteger {
            let index = usize::try_from(index).unwrap_or(0);
            let text = self.screen_text();
            text.encode_utf16().take(index).filter(|unit| *unit == u16::from(b'\n')).count() as NSInteger
        }

        #[unsafe(method_id(accessibilityStringForRange:))]
        fn accessibility_string_for_range(&self, range: NSRange) -> Option<Retained<NSString>> {
            let text: Vec<u16> = self.screen_text().encode_utf16().collect();
            let end = range.location.checked_add(range.length);
            let part = end.and_then(|end| text.get(range.location..end));
            part.map(|part| NSString::from_str(&String::from_utf16_lossy(part)))
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.press(event);
            self.sync();
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            self.key(event, None, Action::Release, "", false);
            self.sync();
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            let (modifier, right) = match event.keyCode() {
                0x39 => (Mods::CAPS_LOCK, None),
                0x38 => (Mods::SHIFT, None),
                0x3C => (Mods::SHIFT, Some(Mods::RIGHT_SHIFT)),
                0x3B => (Mods::CTRL, None),
                0x3E => (Mods::CTRL, Some(Mods::RIGHT_CTRL)),
                0x3A => (Mods::ALT, None),
                0x3D => (Mods::ALT, Some(Mods::RIGHT_ALT)),
                0x37 => (Mods::SUPER, None),
                0x36 => (Mods::SUPER, Some(Mods::RIGHT_SUPER)),
                _ => return,
            };
            if self.composing() {
                return;
            }
            // Releasing the right key while the left is held clears only the
            // side bit.
            let held = mods(event.modifierFlags());
            let pressed = held.contains(modifier) && right.is_none_or(|side| held.contains(side));
            self.key(event, None, if pressed { Action::Press } else { Action::Release }, "", false);
            self.sync();
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            self.key_equivalent(event)
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.pointer(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.pointer(event);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, event: &NSEvent) {
            self.pointer(event);
        }

        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, event: &NSEvent) {
            self.pointer(event);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, event: &NSEvent) {
            self.with(|engine| engine.mouse_move(-1.0, -1.0, mods(event.modifierFlags())));
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.click(event, Button::Left, true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.click(event, Button::Left, false);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.click(event, Button::Right, true);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            self.click(event, Button::Right, false);
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, event: &NSEvent) {
            if event.buttonNumber() == 2 {
                self.click(event, Button::Middle, true);
            }
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            if event.buttonNumber() == 2 {
                self.click(event, Button::Middle, false);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let precise = event.hasPreciseScrollingDeltas();
            // The Swift application doubles trackpad deltas.
            let speed = if precise { 2.0 } else { 1.0 };
            self.with(|engine| {
                engine.scroll(event.scrollingDeltaX() * speed, event.scrollingDeltaY() * speed, precise)
            });
        }
    }

    unsafe impl NSTextInputClient for TerminalView {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, string: &AnyObject, _: NSRange) {
            let text = plain_text(string);
            self.ivars().marked.borrow_mut().clear();
            if let Some(committed) = self.ivars().committed.borrow_mut().as_mut() {
                committed.push(text);
                return;
            }
            // Dictation, the emoji picker and mouse selection in an input
            // method commit outside a key press.
            self.with(|engine| engine.preedit(""));
            self.commit(&text);
            self.sync();
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command(&self, _: Sel) {}

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(&self, string: &AnyObject, _: NSRange, _: NSRange) {
            *self.ivars().marked.borrow_mut() = plain_text(string);
            if self.ivars().committed.borrow().is_none() {
                self.show_marked();
            }
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            self.ivars().marked.borrow_mut().clear();
            if self.ivars().committed.borrow().is_none() {
                self.show_marked();
            }
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            NSRange::new(NSNotFound as usize, 0)
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            match self.ivars().marked.borrow().encode_utf16().count() {
                0 => NSRange::new(NSNotFound as usize, 0),
                length => NSRange::new(0, length),
            }
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            self.composing()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn attributed_substring(&self, _: NSRange, _: NSRangePointer) -> Option<Retained<NSAttributedString>> {
            None
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect(&self, _: NSRange, _: NSRangePointer) -> NSRect {
            let point = self.ivars().engine.borrow_mut().as_mut().map(Engine::ime_point).unwrap_or_default();
            let rect = NSRect::new(
                NSPoint::new(point.x, self.bounds().size.height - point.y),
                NSSize::new(point.width, point.height),
            );
            let rect = self.convertRect_toView(rect, None);
            self.window().map_or(rect, |window| window.convertRectToScreen(rect))
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index(&self, _: NSPoint) -> NSUInteger {
            NSNotFound as usize
        }
    }
);

impl TerminalView {
    /// Runs an engine call. A failed call other than a rejected argument is
    /// fatal, because the terminal can no longer be trusted.
    fn with(&self, call: impl FnOnce(&mut Engine) -> Result<(), Error>) {
        let result = self.ivars().engine.borrow_mut().as_mut().map_or(Ok(()), call);
        if result == Err(Error::Failed) {
            self.ivars().failure.set(Some(Error::Failed));
            self.stop();
        }
    }

    /// AppKit may send Control and Command keys to the input system without a
    /// keyDown, so they are handled here. A zero timestamp marks events AppKit
    /// made up itself.
    fn key_equivalent(&self, event: &NSEvent) -> bool {
        let flags = event.modifierFlags();
        if event.r#type() != NSEventType::KeyDown
            || event.timestamp() == 0.0
            || !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control)
            || !self.is_first_responder()
        {
            return false;
        }
        let menu = NSApplication::sharedApplication(self.mtm()).mainMenu();
        if menu.is_some_and(|menu| menu.performKeyEquivalent(event)) {
            return true;
        }
        self.press(event);
        self.sync();
        true
    }

    fn is_first_responder(&self) -> bool {
        self.window().and_then(|window| window.firstResponder()).is_some_and(|responder| {
            ptr::eq(Retained::as_ptr(&responder).cast::<AnyObject>(), ptr::from_ref(self).cast())
        })
    }

    fn screen_text(&self) -> String {
        let mut cache = self.ivars().screen_text.borrow_mut();
        if let Some((read, text)) = &*cache
            && read.elapsed() < TEXT_LIFETIME
        {
            return text.clone();
        }
        let text = self.ivars().engine.borrow_mut().as_mut().and_then(Engine::screen_text).unwrap_or_default();
        *cache = Some((Instant::now(), text.clone()));
        text
    }

    /// Reports a physical key for its sound. This runs before the event is
    /// handled, so shortcuts and menu keys sound as well.
    fn sound(&self, event: &NSEvent) {
        let transition = match event.r#type() {
            NSEventType::KeyDown => KeySound::Down { repeat: event.isARepeat() },
            NSEventType::KeyUp => KeySound::Up,
            // Unlike the event's own modifier flags, the raw ones tell left
            // from right for every key.
            NSEventType::FlagsChanged => KeySound::Flags(
                event.CGEvent().map_or(event.modifierFlags().0 as u64, |raw| CGEvent::flags(Some(&raw)).0),
            ),
            _ => return,
        };
        if let Some(engine) = self.ivars().engine.borrow_mut().as_mut() {
            engine.sound_key(event.keyCode().into(), transition);
        }
    }

    fn composing(&self) -> bool {
        !self.ivars().marked.borrow().is_empty()
    }

    fn show_marked(&self) {
        self.with(|engine| engine.preedit(&self.ivars().marked.borrow()));
    }

    fn geometry_changed(&self) {
        let geometry = self.geometry();
        if let Some(layer) = self.layer() {
            layer.setContentsScale(geometry.scale.into());
        }
        self.with(|engine| engine.resize(geometry));
    }

    fn geometry(&self) -> Geometry {
        let scale = self.window().map_or(1.0, |window| window.backingScaleFactor());
        geometry(self.bounds().size, scale)
    }

    /// Brings the window up to date with the engine.
    fn sync(&self) {
        self.with(Engine::tick);
        let (snapshot, title, copied) = {
            let mut engine = self.ivars().engine.borrow_mut();
            let Some(engine) = engine.as_mut() else { return };
            if let Some(frame) = engine.take_frame() {
                self.present(&frame);
            }
            (engine.snapshot(), engine.title(), engine.take_copied())
        };
        if snapshot.close_requested || snapshot.child_exited {
            self.stop();
            return;
        }
        if self.ivars().bells.replace(snapshot.bells) != snapshot.bells
            && let Some(bell) = &self.ivars().bell
        {
            bell.stop();
            bell.play();
        }
        if self.ivars().pointer.replace(snapshot.pointer()) != snapshot.pointer()
            && let Some(window) = self.window()
        {
            window.invalidateCursorRectsForView(self);
        }
        if let (Some(window), Some(title)) = (self.window(), title) {
            let title = NSString::from_str(&title);
            if window.title() != title {
                window.setTitle(&title);
            }
        }
        if let Some(copied) = copied {
            let pasteboard = &self.ivars().pasteboard;
            pasteboard.clearContents();
            // SAFETY: AppKit initialises the constant before main.
            pasteboard.setString_forType(&NSString::from_str(&copied), unsafe { NSPasteboardTypeString });
        }
        if snapshot.paste_requested {
            self.paste();
        }
    }

    fn present(&self, frame: &Frame<'_>) {
        let Some(layer) = self.layer() else { return };
        let data = CFData::from_bytes(frame.pixels);
        let provider = CGDataProvider::with_cf_data(Some(&data));
        // SAFETY: CoreGraphics initialises the constant before main.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        // SAFETY: the provider holds height rows of width RGBA8 pixels and a
        // null decode array means none.
        let image = unsafe {
            CGImage::new(
                frame.width as usize,
                frame.height as usize,
                8,
                32,
                frame.width as usize * 4,
                space.as_deref(),
                CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0),
                provider.as_deref(),
                ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        };
        let Some(image) = image else { return };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: a layer's contents may be a CGImage.
        unsafe { layer.setContents(Some(image.as_ref())) };
        CATransaction::commit();
    }

    fn paste(&self) {
        // SAFETY: AppKit initialises the constant before main.
        let text = self.ivars().pasteboard.stringForType(unsafe { NSPasteboardTypeString });
        let text = text.map(|text| text.to_string()).unwrap_or_default();
        let mut outcome = Ok(());
        self.with(|engine| {
            outcome = engine.paste(&text, false);
            outcome
        });
        if outcome == Err(Error::UnsafePaste) && confirm_paste(self.mtm(), &text) {
            self.with(|engine| engine.paste(&text, true));
        }
    }

    fn pointer(&self, event: &NSEvent) {
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        let scale = f64::from(self.geometry().scale);
        let y = self.bounds().size.height - point.y;
        self.with(|engine| {
            engine.mouse_move((point.x * scale) as f32, (y * scale) as f32, mods(event.modifierFlags()))
        });
    }

    fn click(&self, event: &NSEvent, button: Button, pressed: bool) {
        self.pointer(event);
        self.with(|engine| engine.mouse_button(button, pressed, mods(event.modifierFlags())));
        self.sync();
    }

    /// Lets the input method see a key press, then sends the terminal what
    /// is left of it.
    fn press(&self, event: &NSEvent) {
        let action = if event.isARepeat() { Action::Repeat } else { Action::Press };
        let translated = self.translated(event);
        let was_composing = self.composing();
        let source = || self.inputContext().and_then(|context| context.selectedKeyboardInputSource());
        let source_before = source();

        *self.ivars().committed.borrow_mut() = Some(Vec::new());
        self.interpretKeyEvents(&NSArray::from_slice(&[&*translated]));
        let committed = self.ivars().committed.borrow_mut().take().unwrap_or_default();

        // A key that switched the keyboard layout is not input.
        if !was_composing && source() != source_before {
            return;
        }
        if self.composing() || was_composing {
            self.show_marked();
        }
        let composing = self.composing() || was_composing;
        // Control characters typed while composing belong to the input method.
        let is_control = |text: &str| composing && matches!(text.as_bytes(), [0..0x20]);
        let texts = committed.iter().map(String::as_str).filter(|text| !is_control(text));

        if was_composing && !committed.is_empty() {
            for text in texts {
                self.commit(text);
            }
            if moves_after_commit(event) {
                self.key(event, Some(&translated), action, "", false);
            }
        } else if !committed.is_empty() {
            for text in texts {
                self.key(event, Some(&translated), action, text, false);
            }
        } else {
            let raw = event.characters().map(|text| text.to_string()).unwrap_or_default();
            if !is_control(&raw) {
                self.key(event, Some(&translated), action, &key_text(&translated), composing);
            }
        }
    }

    /// The event with the modifiers that take part in text translation. The
    /// original is kept when nothing changes because Korean input depends on it.
    fn translated(&self, event: &NSEvent) -> Retained<NSEvent> {
        let flags = event.modifierFlags();
        let held = mods(flags);
        let used = self.ivars().engine.borrow_mut().as_mut().map_or(held, |engine| engine.translation_mods(held));
        let mut wanted = flags;
        for (modifier, flag) in [
            (Mods::SHIFT, NSEventModifierFlags::Shift),
            (Mods::CTRL, NSEventModifierFlags::Control),
            (Mods::ALT, NSEventModifierFlags::Option),
            (Mods::SUPER, NSEventModifierFlags::Command),
        ] {
            wanted.set(flag, used.contains(modifier));
        }
        if wanted == flags {
            return event.into();
        }
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            event.r#type(),
            event.locationInWindow(),
            wanted,
            event.timestamp(),
            event.windowNumber(),
            None,
            &event.charactersByApplyingModifiers(wanted).unwrap_or_default(),
            &event.charactersIgnoringModifiers().unwrap_or_default(),
            event.isARepeat(),
            event.keyCode(),
        )
        .unwrap_or_else(|| event.into())
    }

    fn key(&self, event: &NSEvent, translated: Option<&NSEvent>, action: Action, text: &str, composing: bool) {
        // AppKit does not report which modifiers produced the text. Control
        // and Command never do; assume the rest did.
        let consumed = translated.unwrap_or(event).modifierFlags()
            & !(NSEventModifierFlags::Control | NSEventModifierFlags::Command);
        let unshifted = matches!(event.r#type(), NSEventType::KeyDown | NSEventType::KeyUp)
            .then(|| event.charactersByApplyingModifiers(NSEventModifierFlags::empty()))
            .flatten()
            .and_then(|text| text.to_string().chars().next());
        self.with(|engine| {
            engine.key(Key {
                code: Some(event.keyCode().into()),
                action,
                mods: mods(event.modifierFlags()),
                consumed_mods: mods(consumed),
                unshifted,
                text,
                composing,
            })
        });
    }

    fn commit(&self, text: &str) {
        self.with(|engine| {
            engine.key(Key {
                code: None,
                action: Action::Press,
                mods: Mods::NONE,
                consumed_mods: Mods::NONE,
                unshifted: None,
                text,
                composing: false,
            })
        });
    }

    /// Ends the run loop. `run` then tears the engine down.
    fn stop(&self) {
        let app = NSApplication::sharedApplication(self.mtm());
        app.stop(None);
        // The run loop only notices stop after it handles an event.
        let wake = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::ApplicationDefined,
            NSPoint::ZERO,
            NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            0,
            0,
        );
        if let Some(wake) = wake {
            app.postEvent_atStart(&wake, true);
        }
    }

    /// Ends the child, joins the engine and reports the first fatal error.
    pub fn close(&self) -> Result<(), Error> {
        VIEW.with_borrow_mut(Option::take);
        drop(self.ivars().engine.borrow_mut().take());
        self.ivars().failure.take().map_or(Ok(()), Err)
    }
}

/// Opens a window that is not yet on screen and starts `command` in it.
/// A process can have one at a time.
pub fn open(
    mtm: MainThreadMarker,
    command: &[&str],
    features: Features,
    pasteboard: Retained<NSPasteboard>,
) -> Result<(Retained<NSWindow>, Retained<TerminalView>), Error> {
    let frame = NSRect::new(NSPoint::ZERO, INITIAL_SIZE);
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    // SAFETY: the window is not released when closed, so Retained owns it.
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    window.setTitle(ns_string!("XTTY"));

    let pending = Arc::new(AtomicBool::new(false));
    let engine = Engine::new(geometry(INITIAL_SIZE, window.backingScaleFactor()), command, features, move || {
        if pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let pending = Arc::clone(&pending);
        DispatchQueue::main().exec_async(move || {
            pending.store(false, Ordering::Release);
            if let Some(view) = VIEW.with_borrow(Clone::clone) {
                view.sync();
            }
        });
    })?;

    let view = TerminalView::alloc(mtm).set_ivars(Ivars {
        engine: RefCell::new(Some(engine)),
        failure: Cell::new(None),
        pasteboard,
        marked: RefCell::default(),
        committed: RefCell::default(),
        pointer: Cell::new(Pointer::Text),
        bell: features
            .sound
            .then(|| NSSound::initWithContentsOfFile_byReference(NSSound::alloc(), ns_string!(BELL), true))
            .flatten(),
        bells: Cell::new(0),
        screen_text: RefCell::default(),
    });
    // SAFETY: initWithFrame is NSView's designated initialiser.
    let view: Retained<TerminalView> = unsafe { msg_send![super(view), initWithFrame: frame] };

    // Setting the layer before wantsLayer makes the view host it, so AppKit
    // never draws over the frames.
    let layer = CALayer::new();
    // SAFETY: QuartzCore initialises the constant before main.
    layer.setContentsGravity(unsafe { kCAGravityTopLeft });
    layer.setContentsScale(window.backingScaleFactor());
    view.setLayer(Some(&layer));
    view.setWantsLayer(true);

    // SAFETY: the owner is the view that holds the area, and it handles the
    // events the options ask for.
    let tracking = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            NSRect::ZERO,
            NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect,
            Some(&view),
            None,
        )
    };
    view.addTrackingArea(&tracking);

    VIEW.set(Some(view.clone()));
    window.setDelegate(Some(ProtocolObject::from_ref(&*view)));
    window.setContentView(Some(&view));
    window.makeFirstResponder(Some(&view));
    Ok((window, view))
}

/// Shows `command` in a window until it exits or the user closes it.
pub fn run(mtm: MainThreadMarker, command: &[&str]) -> Result<(), Error> {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.setMainMenu(Some(&menu(mtm)));
    let (window, view) = open(mtm, command, Features::ALL, NSPasteboard::generalPasteboard())?;
    let listener = view.clone();
    let listen = RcBlock::new(move |event: NonNull<NSEvent>| {
        // SAFETY: AppKit passes a live event and keeps it for the call.
        listener.sound(unsafe { event.as_ref() });
        event.as_ptr()
    });
    // SAFETY: the block returns the event it was given.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::KeyDown | NSEventMask::KeyUp | NSEventMask::FlagsChanged,
            &listen,
        )
    };
    window.center();
    window.makeKeyAndOrderFront(None);
    #[expect(deprecated, reason = "activate() only asks the active app to yield, so a shell launch stays behind it")]
    app.activateIgnoringOtherApps(true);
    window.toggleFullScreen(None);
    app.run();
    if let Some(monitor) = monitor {
        // SAFETY: this is the monitor added above, removed once.
        unsafe { NSEvent::removeMonitor(&monitor) };
    }
    view.close()
}

fn menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let item = |title: &NSString, action: Sel, key: &NSString| {
        // SAFETY: both actions take one object argument and go to the
        // responder chain, where NSWindow implements them.
        unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), title, Some(action), key) }
    };
    let app_menu = NSMenu::new(mtm);
    let full_screen = item(ns_string!("Toggle Full Screen"), sel!(toggleFullScreen:), ns_string!("f"));
    full_screen.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
    app_menu.addItem(&full_screen);
    app_menu.addItem(&item(ns_string!("Quit XTTY"), sel!(performClose:), ns_string!("q")));
    let app_item = NSMenuItem::new(mtm);
    app_item.setSubmenu(Some(&app_menu));
    let bar = NSMenu::new(mtm);
    bar.addItem(&app_item);
    bar
}

fn cursor(pointer: Pointer) -> Retained<NSCursor> {
    match pointer {
        Pointer::Arrow => NSCursor::arrowCursor(),
        Pointer::ContextMenu => NSCursor::contextualMenuCursor(),
        Pointer::Hand => NSCursor::pointingHandCursor(),
        Pointer::Crosshair => NSCursor::crosshairCursor(),
        Pointer::Text => NSCursor::IBeamCursor(),
        Pointer::VerticalText => NSCursor::IBeamCursorForVerticalLayout(),
        Pointer::NotAllowed => NSCursor::operationNotAllowedCursor(),
        Pointer::Grab => NSCursor::openHandCursor(),
        Pointer::Grabbing => NSCursor::closedHandCursor(),
        #[expect(deprecated, reason = "the replacement needs macOS 15")]
        Pointer::ResizeHorizontal => NSCursor::resizeLeftRightCursor(),
        #[expect(deprecated, reason = "the replacement needs macOS 15")]
        Pointer::ResizeVertical => NSCursor::resizeUpDownCursor(),
    }
}

fn confirm_paste(mtm: MainThreadMarker, text: &str) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(ns_string!("Paste text that could run a command?"));
    alert.setInformativeText(&NSString::from_str(&text.chars().take(500).collect::<String>()));
    alert.addButtonWithTitle(ns_string!("Cancel"));
    alert.addButtonWithTitle(ns_string!("Paste"));
    alert.runModal() == NSAlertFirstButtonReturn + 1
}

fn geometry(size: NSSize, scale: f64) -> Geometry {
    Geometry {
        width: ((size.width * scale).round() as u32).max(1),
        height: ((size.height * scale).round() as u32).max(1),
        scale: scale as f32,
    }
}

fn mods(flags: NSEventModifierFlags) -> Mods {
    // The low bits are the device-dependent side masks from IOLLEvent.h.
    [
        (NSEventModifierFlags::Shift.0, Mods::SHIFT),
        (NSEventModifierFlags::Control.0, Mods::CTRL),
        (NSEventModifierFlags::Option.0, Mods::ALT),
        (NSEventModifierFlags::Command.0, Mods::SUPER),
        (NSEventModifierFlags::CapsLock.0, Mods::CAPS_LOCK),
        (0x0004, Mods::RIGHT_SHIFT),
        (0x2000, Mods::RIGHT_CTRL),
        (0x0040, Mods::RIGHT_ALT),
        (0x0010, Mods::RIGHT_SUPER),
    ]
    .into_iter()
    .filter(|(flag, _)| flags.0 & flag != 0)
    .fold(Mods::NONE, |all, (_, modifier)| all | modifier)
}

/// The text of a key press. The engine encodes control and function keys
/// itself, so neither is passed on as text.
fn key_text(event: &NSEvent) -> String {
    let text = event.characters().map(|text| text.to_string()).unwrap_or_default();
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some('\0'..='\u{1f}'), None) => event
            .charactersByApplyingModifiers(event.modifierFlags() & !NSEventModifierFlags::Control)
            .map(|text| text.to_string())
            .filter(|text| !text.starts_with(|c| c < ' '))
            .unwrap_or_default(),
        (Some('\u{f700}'..='\u{f8ff}'), None) => String::new(),
        _ => text,
    }
}

/// Whether an arrow key that committed text should still move the cursor.
/// AppKit leaves the caret in place for a plain left arrow after Korean input.
fn moves_after_commit(event: &NSEvent) -> bool {
    const LEFT: u16 = 0x7B;
    match event.keyCode() {
        LEFT => event.modifierFlags().intersects(
            NSEventModifierFlags::Shift
                | NSEventModifierFlags::Control
                | NSEventModifierFlags::Option
                | NSEventModifierFlags::Command,
        ),
        0x7C..=0x7E => true,
        _ => false,
    }
}

/// Input methods send either a plain or an attributed string.
fn plain_text(string: &AnyObject) -> String {
    if let Some(string) = string.downcast_ref::<NSAttributedString>() {
        return string.string().to_string();
    }
    string.downcast_ref::<NSString>().map(|string| string.to_string()).unwrap_or_default()
}
