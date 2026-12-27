//! Screenshots, as grim writes them.

use std::fmt;

pub struct Image {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 3]>,
}

impl Image {
    /// Reads a binary PPM with 8 bits for each channel.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut fields = bytes.splitn(5, |byte| byte.is_ascii_whitespace());
        if fields.next()? != b"P6" {
            return None;
        }
        let mut number = || str::from_utf8(fields.next()?).ok()?.parse::<usize>().ok();
        let (width, height, 255) = (number()?, number()?, number()?) else { return None };
        let (pixels, []) = fields.next()?.as_chunks() else { return None };
        (pixels.len() == width * height).then(|| Self { width, height, pixels: pixels.to_vec() })
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only the probe looks for a color"))]
    pub fn contains(&self, color: [u8; 3]) -> bool {
        self.pixels.contains(&color)
    }

    /// How another image differs, or None when it is the same.
    pub fn difference(&self, other: &Self) -> Option<Difference> {
        if (self.width, self.height) != (other.width, other.height) {
            return Some(Difference::Size([self.width, self.height], [other.width, other.height]));
        }
        let changed = |at: &usize| self.pixels[*at] != other.pixels[*at];
        let channels = |at: usize| self.pixels[at].iter().zip(other.pixels[at]).map(|(a, b)| a.abs_diff(b));
        let mut positions = (0..self.pixels.len()).filter(changed).peekable();
        positions.peek()?;
        let mut pixels = 0;
        let mut largest = 0;
        let (mut from, mut to) = ([usize::MAX; 2], [0; 2]);
        for at in positions {
            let place = [at % self.width, at / self.width];
            pixels += 1;
            largest = channels(at).fold(largest, u8::max);
            from = [from[0].min(place[0]), from[1].min(place[1])];
            to = [to[0].max(place[0]), to[1].max(place[1])];
        }
        Some(Difference::Pixels { pixels, largest, from, to })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Difference {
    Size([usize; 2], [usize; 2]),
    /// The corners are both inside the changed area.
    Pixels { pixels: usize, largest: u8, from: [usize; 2], to: [usize; 2] },
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Size(ours, theirs) => write!(f, "the size is {ours:?}, not {theirs:?}"),
            Self::Pixels { pixels, largest, from, to } => {
                write!(f, "{pixels} pixels differ by up to {largest} from {from:?} to {to:?}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(size: &str, pixels: &[u8]) -> Option<Image> {
        Image::parse(&[format!("P6\n{size}\n255\n").as_bytes(), pixels].concat())
    }

    #[test]
    fn one_changed_channel_is_a_difference() {
        // Pixel data may hold bytes that look like white space.
        let base = [10, 32, 9, 13, 0, 255, 1, 2, 3, 4, 5, 6];
        let ours = image("2 2", &base).unwrap();
        assert_eq!(ours.difference(&image("2 2", &base).unwrap()), None);
        for at in 0..base.len() {
            let mut changed = base;
            changed[at] ^= 1;
            let place = [at / 3 % 2, at / 6];
            let expect = Difference::Pixels { pixels: 1, largest: 1, from: place, to: place };
            assert_eq!(ours.difference(&image("2 2", &changed).unwrap()), Some(expect));
        }
        let wide = image("4 1", &base).unwrap();
        assert_eq!(ours.difference(&wide), Some(Difference::Size([2, 2], [4, 1])));
    }

    #[test]
    fn a_damaged_image_is_refused() {
        assert!(image("2 1", &[0; 5]).is_none());
        assert!(image("2 1", &[0; 7]).is_none());
        assert!(image("2", &[0; 6]).is_none());
        assert!(Image::parse(b"P5\n1 1\n255\n\0\0\0").is_none());
    }
}
