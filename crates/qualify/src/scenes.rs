//! What the terminals draw for a comparison of their frames.

use std::fmt::Write;

use crate::cases::Size;

pub struct Scene {
    pub name: &'static str,
    pub send: String,
}

const STYLES: [&str; 4] = ["0", "1", "3", "1;3"];

/// Text in the regular, bold, italic and bold italic styles.
fn styled(text: &str) -> String {
    STYLES.map(|style| format!("\x1b[{style}m{text}\x1b[m\r\n")).concat()
}

fn range(from: char, to: char) -> String {
    (from..=to).collect()
}

fn colors() -> String {
    let mut out = String::new();
    for index in 0..256 {
        let end = if index == 15 || index > 15 && (index - 15) % 36 == 0 { "\x1b[m\r\n" } else { "" };
        write!(out, "\x1b[48;5;{index}m \x1b[38;5;{}mx{end}", 255 - index).expect("a string takes everything");
    }
    out += "\x1b[m\r\n";
    for step in 0..64 {
        let (up, down) = (step * 4, 255 - step * 4);
        write!(out, "\x1b[48;2;{up};{down};128;38;2;{down};128;{up}m+").expect("a string takes everything");
    }
    out + "\x1b[m"
}

fn decorations() -> String {
    let mut out = String::new();
    for attribute in ["4:1", "4:2", "4:3", "4:4", "4:5", "9", "53", "2", "7", "8", "1;2;4;9;53"] {
        for style in STYLES {
            write!(out, "\x1b[{style};{attribute}mgjpq \x1b[58;2;255;0;0mred\x1b[7m inverse \x1b[m ").expect("a string takes everything");
        }
        out += "\r\n";
    }
    out
}

/// Every pixel is green (AP8A). A short upload must draw no image.
fn image(pixels: usize) -> String {
    format!("\x1b[3;3H\x1b_Ga=T,q=2,f=24,s=16,v=16,c=8,r=4,C=1;{}\x1b\\over it", "AP8A".repeat(pixels))
}

/// A single green RGB pixel in a stored DEFLATE block.
const GREEN_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAAD0lEQVR4AQEEAPv/AAD/AAICAQBBFd1CAAAAAElFTkSuQmCC";

/// These draw nothing that depends on a font the system has, except the last.
pub fn scenes(size: &Size) -> Vec<Scene> {
    let line = "0123456789".repeat(usize::from(size.columns) / 10 + 2);
    let fill: String = (1..=size.rows).map(|row| format!("\x1b[{row}HRow {row}")).collect();
    let scroll: String = (1..=500).map(|row| format!("line {row}\r\n")).collect();
    let cursor = |style: u8| format!("a\x1b[{style} qbc\x1b[1;2H");
    let ascii = range(' ', '~');
    let latin = range('\u{a1}', '\u{ff}');
    vec![
        ("ascii", styled(&ascii)),
        ("latin", styled(&latin)),
        ("cyrillic", styled(&range('\u{410}', '\u{44f}'))),
        ("combining", styled("e\u{301} a\u{300} o\u{302} n\u{303} u\u{308} a\u{30a} c\u{327}")),
        ("letter-pairs", styled("fi ffl -> => != === <= |> :: ... www AVAToTa")),
        ("decorations", decorations()),
        ("colors", colors()),
        ("box-drawing", range('\u{2500}', '\u{257f}') + "\r\n" + &range('\u{2580}', '\u{259f}')),
        ("braille", range('\u{2800}', '\u{28ff}')),
        ("powerline", styled(&range('\u{e0b0}', '\u{e0bf}'))),
        ("legacy-computing", range('\u{1fb00}', '\u{1fbae}')),
        ("wrapped-line", line),
        ("scrolled-output", scroll),
        ("scroll-region", format!("{fill}\x1b[5;15r\x1b[15;1H\n\n\nend\x1b[5;1H\x1bM\x1bMtop\x1b[r")),
        ("edited-lines", format!("{fill}\x1b[4;3H\x1b[2P\x1b[6;3H\x1b[3@\x1b[8;1H\x1b[2M\x1b[10;1H\x1b[3L\x1b[1;44m\x1b[20;1H\x1b[J")),
        ("alternate-screen", format!("main{fill}\x1b[?1049h\x1b[Hother")),
        ("back-from-alternate-screen", format!("main{fill}\x1b[?1049h\x1b[Hother\x1b[?1049l")),
        ("block-cursor", cursor(2)),
        ("underline-cursor", cursor(4)),
        ("bar-cursor", cursor(6)),
        ("no-cursor", cursor(2) + "\x1b[?25l"),
        ("palette-change", "\x1b]4;1;rgb:00/80/ff\x1b\\\x1b]10;#ffcc00\x1b\\\x1b]11;#202040\x1b\\default \x1b[31mone".to_owned()),
        ("refused-image", image(255)),
        ("kitty-rgb", image(256)),
        ("kitty-png", format!("\x1b[3;3H\x1b_Ga=T,q=2,f=100,c=8,r=4,C=1;{GREEN_PNG}\x1b\\over it")),
        (
            "outside-the-font",
            styled("\u{4f60}\u{597d} \u{ff21} \u{1f600} \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{1f1fa}\u{1f1f8} \u{2764}\u{fe0f} \u{627}\u{644} \u{915}\u{94d}\u{937} \u{f120} end"),
        ),
    ]
    .into_iter()
    .map(|(name, send)| Scene { name, send })
    .collect()
}
