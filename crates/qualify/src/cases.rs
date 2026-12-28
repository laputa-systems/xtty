//! What a terminal must answer, written from the specifications and never from
//! the output of a terminal under test.

#[derive(PartialEq, Eq)]
pub struct Size {
    pub rows: u16,
    pub columns: u16,
}

/// Modifier keys, from linux/input-event-codes.h like every key here.
pub const CTRL: u32 = 29;
pub const SHIFT: u32 = 42;
pub const ALT: u32 = 56;
pub const ALT_GR: u32 = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Us,
    German,
    French,
    /// Gives no key its usual number.
    Loose,
}

pub struct Stroke {
    pub layout: Layout,
    pub modifiers: &'static [u32],
    pub key: u32,
}

pub struct Case {
    pub name: &'static str,
    pub send: Vec<u8>,
    /// Pressed and released after the bytes are sent.
    pub stroke: Option<Stroke>,
    pub expect: Vec<u8>,
}

/// The replies to these end with the cursor position report (CPR).
const POSITION: &str = "\x1b[6n";

/// Cursor movement, from ECMA-48 and the DEC and xterm documents, observed
/// through the position it leaves the cursor at.
fn moves(size: &Size) -> Vec<(&'static str, String, u16, u16)> {
    let (rows, columns) = (size.rows, size.columns);
    let line = "x".repeat(columns.into());
    let sent = |bytes: &str| bytes.to_owned();
    vec![
        ("CUP", sent("\x1b[5;10H"), 5, 10),
        ("CUP without parameters", sent("\x1b[5;10H\x1b[H"), 1, 1),
        ("CUP with zeros", sent("\x1b[5;10H\x1b[0;0H"), 1, 1),
        ("CUP stops at the corner", sent("\x1b[9999;9999H"), rows, columns),
        ("HVP", sent("\x1b[5;10f"), 5, 10),
        ("CUU stops at the top", sent("\x1b[5;5H\x1b[99A"), 1, 5),
        ("CUD stops at the bottom", sent("\x1b[5;5H\x1b[9999B"), rows, 5),
        ("CUF stops at the right", sent("\x1b[5;5H\x1b[9999C"), 5, columns),
        ("CUB stops at the left", sent("\x1b[5;5H\x1b[99D"), 5, 1),
        ("CUU with zero moves one", sent("\x1b[5;5H\x1b[0A"), 4, 5),
        ("CNL", sent("\x1b[5;5H\x1b[2E"), 7, 1),
        ("CPL", sent("\x1b[5;5H\x1b[2F"), 3, 1),
        ("CHA", sent("\x1b[5;5H\x1b[9G"), 5, 9),
        ("HPA", sent("\x1b[5;5H\x1b[9`"), 5, 9),
        ("HPR", sent("\x1b[5;5H\x1b[3a"), 5, 8),
        ("VPA", sent("\x1b[5;5H\x1b[9d"), 9, 5),
        ("VPR", sent("\x1b[5;5H\x1b[3e"), 8, 5),
        ("HT", sent("\t"), 1, 9),
        ("HT stops at the right", sent("\x1b[1;9999H\t"), 1, columns),
        ("CHT", sent("\x1b[2I"), 1, 17),
        ("CBT", sent("\x1b[1;20H\x1b[Z"), 1, 17),
        ("HTS after TBC", sent("\x1b[3g\x1b[1;5H\x1bH\r\t"), 1, 5),
        ("BS", sent("ab\x08"), 1, 2),
        ("LF keeps the column", sent("ab\n"), 2, 3),
        ("LF with LNM returns", sent("\x1b[20hab\n"), 2, 1),
        ("VT and FF act as LF", sent("a\x0b\x0c"), 3, 2),
        ("IND", sent("\x1b[5;5H\x1bD"), 6, 5),
        ("NEL", sent("\x1b[5;5H\x1bE"), 6, 1),
        ("RI", sent("\x1b[5;5H\x1bM"), 4, 5),
        ("a full line waits to wrap", line.clone(), 1, columns),
        ("the next character wraps", format!("{line}y"), 2, 2),
        ("CR cancels the wrap", format!("{line}\ry"), 1, 2),
        ("no wrap without DECAWM", format!("\x1b[?7l{line}yyy"), 1, columns),
        ("DECSTBM homes the cursor", sent("\x1b[5;5H\x1b[3;10r"), 1, 1),
        ("LF scrolls at the bottom margin", sent("\x1b[3;10r\x1b[10;5H\n"), 10, 5),
        ("RI scrolls at the top margin", sent("\x1b[3;10r\x1b[3;5H\x1bM"), 3, 5),
        ("CUD stops at the bottom margin", sent("\x1b[3;10r\x1b[5;5H\x1b[99B"), 10, 5),
        ("CUU stops at the top margin", sent("\x1b[3;10r\x1b[5;5H\x1b[99A"), 3, 5),
        ("DECOM reports from the margin", sent("\x1b[3;10r\x1b[?6h\x1b[2;4H"), 2, 4),
        ("DECRC restores DECSC", sent("\x1b[5;5H\x1b7\x1b[9;9H\x1b8"), 5, 5),
        ("DECRC without DECSC homes", sent("\x1b[9;9H\x1b8"), 1, 1),
        ("1049 restores the cursor", sent("\x1b[5;5H\x1b[?1049h\x1b[2;2H\x1b[?1049l"), 5, 5),
        ("DECALN homes the cursor", sent("\x1b[5;5H\x1b#8"), 1, 1),
        ("ICH, DCH, ECH, IL, DL and ED keep the row", sent("\x1b[5;5H\x1b[2@\x1b[2P\x1b[2X\x1b[2J"), 5, 5),
        ("REP", sent("a\x1b[3b"), 1, 5),
        ("CAN ends a sequence", sent("\x1b[5\x18;"), 1, 2),
        ("a control inside a sequence runs", sent("ab\x1b[2\rC"), 1, 3),
        ("an unknown sequence prints nothing", sent("\x1b[5;5H\x1b[?1;2;3$~"), 5, 5),
        ("OSC ends at BEL or ST", sent("\x1b]2;a\x07\x1b]2;b\x1b\\c"), 1, 2),
        ("APC, PM and SOS print nothing", sent("\x1b_a\x1b\\\x1b^b\x1b\\\x1bXc\x1b\\d"), 1, 2),
        ("a wide character", sent("\u{4e2d}"), 1, 3),
        ("a wide character wraps whole", format!("\x1b[1;{columns}H\u{4e2d}"), 2, 3),
        ("a combining mark", sent("e\u{301}"), 1, 2),
    ]
}

pub fn cases(size: &Size) -> Vec<Case> {
    let mut cases: Vec<Case> = moves(size)
        .into_iter()
        .map(|(name, send, row, column)| Case {
            name,
            send: (send + POSITION).into_bytes(),
            stroke: None,
            expect: format!("\x1b[{row};{column}R").into_bytes(),
        })
        .collect();

    // Unicode 3.9: one replacement for each maximal part of a bad sequence.
    for (name, bytes, column) in [
        ("a stray byte is one replacement", &b"\xff"[..], 2),
        ("a cut sequence is one replacement", b"\xe4\xb8A", 3),
        ("an overlong form is one for each byte", b"\xc0\xaf", 3),
    ] {
        let expect = format!("\x1b[1;{column}R").into_bytes();
        cases.push(Case { name, send: [bytes, POSITION.as_bytes()].concat(), stroke: None, expect });
    }

    // Kitty graphics protocol, direct transmission. The image identifier
    // must be returned even when the data arrives in separate commands.
    for (name, send, expect) in [
        ("Kitty RGB", "\x1b_Ga=t,f=24,i=42,s=1,v=1;AP8A\x1b\\", "\x1b_Gi=42;OK\x1b\\"),
        ("Kitty chunks", "\x1b_Ga=t,f=24,i=43,s=1,v=2,m=1;AP8A\x1b\\\x1b_Gm=0;AP8A\x1b\\", "\x1b_Gi=43;OK\x1b\\"),
    ] {
        cases.push(Case { name, send: send.into(), stroke: None, expect: expect.into() });
    }

    // DECRQM and DECRQSS from the VT510 manual, OSC from the xterm control
    // sequences, the keyboard stack from the Kitty keyboard protocol.
    for (name, send, expect) in [
        ("DECRQM set", "\x1b[?7$p", "\x1b[?7;1$y"),
        ("DECRQM reset", "\x1b[?7l\x1b[?7$p", "\x1b[?7;2$y"),
        ("DECRQM unknown", "\x1b[?9999$p", "\x1b[?9999;0$y"),
        ("DECRQM synchronized output", "\x1b[?2026$p", "\x1b[?2026;2$y"),
        ("DECRQSS margins", "\x1b[3;10r\x1bP$qr\x1b\\", "\x1bP1$r3;10r\x1b\\"),
        ("DECRQSS cursor style", "\x1b[4 q\x1bP$q q\x1b\\", "\x1bP1$r4 q\x1b\\"),
        ("OSC 4 round trip", "\x1b]4;1;rgb:12/34/56\x1b\\\x1b]4;1;?\x1b\\", "\x1b]4;1;rgb:1212/3434/5656\x1b\\"),
        ("OSC 11 round trip", "\x1b]11;#123456\x1b\\\x1b]11;?\x1b\\", "\x1b]11;rgb:1212/3434/5656\x1b\\"),
        ("keyboard flags start empty", "\x1b[?u", "\x1b[?0u"),
        ("keyboard flags push", "\x1b[>5u\x1b[?u", "\x1b[?5u"),
        ("keyboard flags pop", "\x1b[>5u\x1b[>1u\x1b[<u\x1b[?u", "\x1b[?5u"),
        ("keyboard flags add and remove", "\x1b[=5u\x1b[=2;2u\x1b[=1;3u\x1b[?u", "\x1b[?6u"),
        ("keyboard flags of the other screen", "\x1b[>5u\x1b[?1049h\x1b[?u\x1b[?1049l\x1b[?u", "\x1b[?0u\x1b[?5u"),
    ] {
        cases.push(Case { name, send: send.into(), stroke: None, expect: expect.into() });
    }

    // xterm's PC-style keys, then the Kitty keyboard protocol. That lets a press
    // leave out its event type or write it as 1.
    for (name, send, layout, modifiers, key, expect) in [
        ("US text", "", Layout::Us, &[] as &[u32], 30, "a"),
        ("US Shift+a", "", Layout::Us, &[SHIFT], 30, "A"),
        ("US Shift+1", "", Layout::Us, &[SHIFT], 2, "!"),
        ("Return", "", Layout::Us, &[], 28, "\r"),
        ("BackSpace", "", Layout::Us, &[], 14, "\x7f"),
        ("Escape", "", Layout::Us, &[], 1, "\x1b"),
        ("Tab", "", Layout::Us, &[], 15, "\t"),
        ("Shift+Tab", "", Layout::Us, &[SHIFT], 15, "\x1b[Z"),
        ("Up", "", Layout::Us, &[], 103, "\x1b[A"),
        ("Up with DECCKM", "\x1b[?1h", Layout::Us, &[], 103, "\x1bOA"),
        ("Ctrl+Up", "", Layout::Us, &[CTRL], 103, "\x1b[1;5A"),
        ("Ctrl+Up with DECCKM", "\x1b[?1h", Layout::Us, &[CTRL], 103, "\x1b[1;5A"),
        ("Home", "", Layout::Us, &[], 102, "\x1b[H"),
        ("Delete", "", Layout::Us, &[], 111, "\x1b[3~"),
        ("Alt+Delete", "", Layout::Us, &[ALT], 111, "\x1b[3;3~"),
        ("Page_Up", "", Layout::Us, &[], 104, "\x1b[5~"),
        ("F1", "", Layout::Us, &[], 59, "\x1bOP"),
        ("F5", "", Layout::Us, &[], 63, "\x1b[15~"),
        ("Alt+F5", "", Layout::Us, &[ALT], 63, "\x1b[15;3~"),
        ("KP_Enter", "", Layout::Us, &[], 96, "\r"),
        ("Ctrl+a", "", Layout::Us, &[CTRL], 30, "\x01"),
        ("Ctrl+c", "", Layout::Us, &[CTRL], 46, "\x03"),
        ("Ctrl+space", "", Layout::Us, &[CTRL], 57, "\0"),
        ("Alt+a", "", Layout::Us, &[ALT], 30, "\x1ba"),
        ("Ctrl+Alt+a", "", Layout::Us, &[CTRL, ALT], 30, "\x1b\x01"),
        ("flag 1 text", "\x1b[>1u", Layout::Us, &[], 30, "a"),
        ("flag 1 Shift+a", "\x1b[>1u", Layout::Us, &[SHIFT], 30, "A"),
        ("flag 1 Shift+1", "\x1b[>1u", Layout::Us, &[SHIFT], 2, "!"),
        ("flag 1 Escape", "\x1b[>1u", Layout::Us, &[], 1, "\x1b[27u"),
        ("flag 1 Return", "\x1b[>1u", Layout::Us, &[], 28, "\r"),
        ("flag 1 Shift+Return", "\x1b[>1u", Layout::Us, &[SHIFT], 28, "\x1b[13;2u"),
        ("flag 1 Ctrl+i", "\x1b[>1u", Layout::Us, &[CTRL], 23, "\x1b[105;5u"),
        ("flag 1 Ctrl+Shift+y", "\x1b[>1u", Layout::Us, &[CTRL, SHIFT], 21, "\x1b[121;6u"),
        ("flag 1 Alt+a", "\x1b[>1u", Layout::Us, &[ALT], 30, "\x1b[97;3u"),
        ("flag 1 F1", "\x1b[>1u", Layout::Us, &[], 59, "\x1b[P"),
        ("flag 1 F3", "\x1b[>1u", Layout::Us, &[], 61, "\x1b[13~"),
        ("flag 1 KP_Enter", "\x1b[>1u", Layout::Us, &[], 96, "\x1b[57414u"),
        ("flags 3 Up and its release", "\x1b[>3u", Layout::Us, &[], 103, "\x1b[1;1:1A\x1b[1;1:3A"),
        ("flags 3 text and its release", "\x1b[>3u", Layout::Us, &[], 30, "a\x1b[97;1:3u"),
        ("flags 3 Return has no release", "\x1b[>3u", Layout::Us, &[], 28, "\r"),
        ("flags 5 Ctrl+Shift+y", "\x1b[>5u", Layout::Us, &[CTRL, SHIFT], 21, "\x1b[121:89;6u"),
        ("flags 9 text", "\x1b[>9u", Layout::Us, &[], 30, "\x1b[97u"),
        ("flags 9 Return", "\x1b[>9u", Layout::Us, &[], 28, "\x1b[13u"),
        ("flags 9 Shift+a", "\x1b[>9u", Layout::Us, &[SHIFT], 30, "\x1b[57441;2u\x1b[97;2u"),
        ("flags 25 text", "\x1b[>25u", Layout::Us, &[], 30, "\x1b[97;;97u"),
        ("German z", "", Layout::German, &[], 21, "z"),
        ("German Ctrl+z", "", Layout::German, &[CTRL], 21, "\x1a"),
        ("German \u{f6}", "", Layout::German, &[], 39, "\u{f6}"),
        ("German Alt+\u{f6}", "", Layout::German, &[ALT], 39, "\x1b\u{f6}"),
        ("German AltGr+q", "", Layout::German, &[ALT_GR], 16, "@"),
        ("flag 1 German Ctrl+z", "\x1b[>1u", Layout::German, &[CTRL], 21, "\x1b[122;5u"),
        ("flag 1 German Ctrl+\u{f6}", "\x1b[>1u", Layout::German, &[CTRL], 39, "\x1b[246;5u"),
        ("flag 1 German AltGr+q", "\x1b[>1u", Layout::German, &[ALT_GR], 16, "@"),
        ("flags 5 German Ctrl+z", "\x1b[>5u", Layout::German, &[CTRL], 21, "\x1b[122::121;5u"),
        ("flags 5 German Ctrl+\u{f6}", "\x1b[>5u", Layout::German, &[CTRL], 39, "\x1b[246::59;5u"),
        ("French a", "", Layout::French, &[], 16, "a"),
        ("French Ctrl+a", "", Layout::French, &[CTRL], 16, "\x01"),
        ("French &", "", Layout::French, &[], 2, "&"),
        ("French Shift+&", "", Layout::French, &[SHIFT], 2, "1"),
        ("flags 5 French Ctrl+a", "\x1b[>5u", Layout::French, &[CTRL], 16, "\x1b[97::113;5u"),
        ("loose text", "", Layout::Loose, &[], 1, "a"),
        ("loose Ctrl+a", "", Layout::Loose, &[CTRL], 1, "\x01"),
        ("loose Up", "", Layout::Loose, &[], 2, "\x1b[A"),
        ("loose F1", "", Layout::Loose, &[], 3, "\x1bOP"),
        ("loose Delete", "", Layout::Loose, &[], 4, "\x1b[3~"),
        ("loose euro sign", "", Layout::Loose, &[], 5, "\u{20ac}"),
        ("loose Return", "", Layout::Loose, &[], 6, "\r"),
        ("flag 1 loose Ctrl+a", "\x1b[>1u", Layout::Loose, &[CTRL], 1, "\x1b[97;5u"),
        ("flags 9 loose text", "\x1b[>9u", Layout::Loose, &[], 1, "\x1b[97u"),
    ] {
        let stroke = Some(Stroke { layout, modifiers, key });
        cases.push(Case { name, send: send.into(), stroke, expect: expect.into() });
    }
    cases
}
