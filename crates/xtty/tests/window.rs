//! Drives the real AppKit view with synthetic events. The window is never put
//! on screen and the pasteboard is private, so a run does not disturb the
//! desktop. AppKit needs the main thread, so there is no test harness.

#[cfg(target_os = "macos")]
fn main() {
    macos::keys_text_and_paste_reach_the_child();
    println!("window: ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod macos {
    use std::time::{Duration, Instant};
    use std::{fs, process};

    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, msg_send};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSEventType, NSPasteboard,
        NSPasteboardTypeString, NSWindow,
    };
    use objc2_foundation::{NSDate, NSNotFound, NSPoint, NSRange, NSRunLoop, NSString, ns_string};
    use xtty::macos::{TerminalView, open};
    use xtty_engine::Features;

    const DEADLINE: Duration = Duration::from_secs(20);

    // The unsafe blocks below read constants AppKit initialises before main, or
    // send a documented selector with its declared argument types.

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
            NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
        }
    }

    fn press(window: &NSWindow, flags: NSEventModifierFlags, text: &str, code: u16) -> Retained<NSEvent> {
        let text = NSString::from_str(text);
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::ZERO,
            flags,
            1.0,
            window.windowNumber(),
            None,
            &text,
            &text,
            false,
            code,
        )
        .unwrap()
    }

    fn mouse(window: &NSWindow, kind: NSEventType, location: NSPoint) -> Retained<NSEvent> {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            location,
            NSEventModifierFlags::empty(),
            1.0,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
        .unwrap()
    }

    fn mark(view: &TerminalView, text: &str) {
        let none = NSRange::new(NSNotFound as usize, 0);
        let text = NSString::from_str(text);
        let _: () = unsafe { msg_send![view, setMarkedText: &*text, selectedRange: none, replacementRange: none] };
    }

    fn insert(view: &TerminalView, text: &str) {
        let text = NSString::from_str(text);
        let _: () = unsafe {
            msg_send![view, insertText: &*text, replacementRange: NSRange::new(NSNotFound as usize, 0)]
        };
    }

    pub fn keys_text_and_paste_reach_the_child() {
        let mtm = MainThreadMarker::new().unwrap();
        NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        let pasteboard = NSPasteboard::pasteboardWithUniqueName();
        let output = std::env::temp_dir().join(format!("xtty-window-{}", process::id()));

        // The title says the child is ready to read raw bytes.
        let script = r#"stty raw -echo; printf '\033[2J\033[Hcopy me\033]2;ready\a'; exec cat > "$0""#;
        let command = ["/bin/sh", "-c", script, output.to_str().unwrap()];
        let (window, view) = open(mtm, &command, Features::NONE, pasteboard.clone()).unwrap();
        wait("the child", || window.title().to_string() == "ready");
        wait("a frame", || unsafe { view.layer().unwrap().contents() }.is_some());

        // Selecting the first row and copying it proves pointer positions are
        // measured from the top.
        let row = window.contentLayoutRect().size.height - 10.0;
        view.mouseDown(&mouse(&window, NSEventType::LeftMouseDown, NSPoint::new(5.0, row)));
        view.mouseDragged(&mouse(&window, NSEventType::LeftMouseDragged, NSPoint::new(400.0, row)));
        view.mouseUp(&mouse(&window, NSEventType::LeftMouseUp, NSPoint::new(400.0, row)));
        assert!(view.performKeyEquivalent(&press(&window, NSEventModifierFlags::Command, "c", 0x08)));
        let copied = pasteboard.stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string());
        assert_eq!(copied.as_deref(), Some("copy me"));

        let screen: Option<Retained<NSString>> = unsafe { msg_send![&view, accessibilityValue] };
        assert!(screen.unwrap().to_string().starts_with("copy me"));
        let selected: Option<Retained<NSString>> = unsafe { msg_send![&view, accessibilitySelectedText] };
        assert_eq!(selected.unwrap().to_string(), "copy me");
        let part: Option<Retained<NSString>> =
            unsafe { msg_send![&view, accessibilityStringForRange: NSRange::new(5, 2)] };
        assert_eq!(part.unwrap().to_string(), "me");

        let none = NSEventModifierFlags::empty();
        let control = NSEventModifierFlags::Control;
        view.keyDown(&press(&window, none, "a", 0x00));
        view.keyDown(&press(&window, none, "\u{f700}", 0x7E));
        view.keyDown(&press(&window, none, "\r", 0x24));
        assert!(view.performKeyEquivalent(&press(&window, control, "\u{3}", 0x08)));
        assert!(view.performKeyEquivalent(&press(&window, control, "/", 0x2C)));
        // Uncommitted text must not reach the child.
        mark(&view, "に");
        mark(&view, "にほ");
        insert(&view, "日本");
        assert!(!unsafe { msg_send![&view, hasMarkedText] });

        pasteboard.clearContents();
        pasteboard.setString_forType(ns_string!("pasted"), unsafe { NSPasteboardTypeString });
        assert!(view.performKeyEquivalent(&press(&window, NSEventModifierFlags::Command, "v", 0x09)));

        let expected = "a\x1b[A\r\x03\x1f日本pasted".as_bytes();
        wait("the bytes", || fs::read(&output).is_ok_and(|bytes| bytes.len() >= expected.len()));
        let received = fs::read(&output).unwrap();
        fs::remove_file(&output).unwrap();
        assert_eq!(received, expected, "{:?}", String::from_utf8_lossy(&received));

        view.close().unwrap();
        let _: () = unsafe { msg_send![&pasteboard, releaseGlobally] };
    }
}
