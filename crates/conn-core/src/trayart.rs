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
}
