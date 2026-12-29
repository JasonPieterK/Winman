//! A number drawn large for the icon beside the clock.

/// Side of the icon in pixels.
pub const SIDE: usize = 32;

/// Three wide and five tall, one bit a pixel, top row first.
const DIGITS: [u16; 10] = [
    0b111_101_101_101_111,
    0b010_110_010_010_111,
    0b111_001_111_100_111,
    0b111_001_111_001_111,
    0b101_101_111_001_001,
    0b111_100_111_001_111,
    0b111_100_111_101_111,
    0b111_001_010_010_010,
    0b111_101_111_101_111,
    0b111_101_111_001_111,
];

/// `percent` in blue, green, red, alpha order, rows from the top: the colour
/// given on a dark square. 100 is shown as 99.
pub fn number(percent: f32, rgb: (u8, u8, u8)) -> Vec<u8> {
    let value = percent.clamp(0.0, 99.0).round() as usize;
    let mut pixels = [22u8, 18, 16, 255].repeat(SIDE * SIDE);
    let digits = if value < 10 {
        vec![value]
    } else {
        vec![value / 10, value % 10]
    };
    let scale = 4;
    let width = digits.len() * 3 * scale + (digits.len() - 1) * scale;
    let left = (SIDE - width) / 2;
    let top = (SIDE - 5 * scale) / 2;
    for (n, digit) in digits.iter().enumerate() {
        for row in 0..5 {
            for column in 0..3 {
                if DIGITS[*digit] >> (14 - row * 3 - column) & 1 == 0 {
                    continue;
                }
                for y in 0..scale {
                    for x in 0..scale {
                        let at = (top + row * scale + y) * SIDE
                            + left
                            + n * 4 * scale
                            + column * scale
                            + x;
                        pixels[at * 4..at * 4 + 4].copy_from_slice(&[rgb.2, rgb.1, rgb.0, 255]);
                    }
                }
            }
        }
    }
    pixels
}

/// A dark square of the icon's size.
fn blank() -> Vec<u8> {
    [22u8, 18, 16, 255].repeat(SIDE * SIDE)
}

fn block(
    pixels: &mut [u8],
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    rgb: (u8, u8, u8),
) {
    for y in top..(top + height).min(SIDE) {
        for x in left..(left + width).min(SIDE) {
            let at = (y * SIDE + x) * 4;
            pixels[at..at + 4].copy_from_slice(&[rgb.2, rgb.1, rgb.0, 255]);
        }
    }
}

/// How high a bar for this percent stands.
fn tall(percent: f32) -> usize {
    ((percent.clamp(0.0, 100.0) / 100.0 * SIDE as f32).round() as usize).clamp(2, SIDE)
}

/// The last eight readings as bars, newest on the right.
pub fn trend(percents: &[f32], rgb: (u8, u8, u8)) -> Vec<u8> {
    let mut pixels = blank();
    for (slot, percent) in percents.iter().rev().take(8).enumerate() {
        let height = tall(*percent);
        block(
            &mut pixels,
            SIDE - 4 * (slot + 1),
            SIDE - height,
            3,
            height,
            rgb,
        );
    }
    pixels
}

/// Two wide bars: the processor and the memory.
pub fn shares(cpu: f32, ram: f32, rgb: (u8, u8, u8)) -> Vec<u8> {
    let mut pixels = blank();
    for (left, percent) in [(3, cpu), (18, ram)] {
        let height = tall(percent);
        block(&mut pixels, left, SIDE - height, 11, height, rgb);
    }
    pixels
}

/// A block that runs round the edge; the caller moves it on faster when the
/// processor is busier.
pub fn runner(step: usize, rgb: (u8, u8, u8)) -> Vec<u8> {
    let mut pixels = blank();
    let side = SIDE - 8;
    for tail in 0..6 {
        let at = (step * 6 + 4 * side - tail * 4) % (4 * side);
        let (x, y) = match at / side {
            0 => (at, 0),
            1 => (side, at - side),
            2 => (3 * side - at, side),
            _ => (0, 4 * side - at),
        };
        block(&mut pixels, x, y, 8, 8, rgb);
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(pixels: &[u8]) -> usize {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[2] == 255)
            .count()
    }

    #[test]
    fn one_and_two_digits_fit() {
        let eight = number(8.0, (255, 160, 60));
        assert_eq!(eight.len(), SIDE * SIDE * 4);
        assert_eq!(lit(&eight), 13 * 16);
        assert_eq!(number(100.0, (255, 160, 60)), number(99.0, (255, 160, 60)));
        assert_eq!(lit(&number(88.0, (255, 160, 60))), 26 * 16);
    }

    #[test]
    fn pictures_fill_one_icon_and_follow_the_readings() {
        let colour = (255, 163, 61);
        for pixels in [
            trend(&[10.0; 20], colour),
            shares(0.0, 100.0, colour),
            runner(7, colour),
        ] {
            assert_eq!(pixels.len(), SIDE * SIDE * 4);
        }
        assert!(lit(&shares(90.0, 90.0, colour)) > lit(&shares(10.0, 10.0, colour)));
        assert!(lit(&trend(&[100.0; 8], colour)) > lit(&trend(&[100.0; 2], colour)));
        assert_ne!(runner(0, colour), runner(1, colour));
    }
}
