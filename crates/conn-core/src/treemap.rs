//! Boxes whose areas follow the sizes given, kept as close to square as they
//! can be.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// Which of the sizes given.
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// The worst shape in a strip of these areas laid along `side`.
fn worst(row: &[f32], side: f32) -> f32 {
    let sum: f32 = row.iter().sum();
    row.iter().fold(0.0, |most, area| {
        let long = side * side * area / (sum * sum);
        most.max(long).max(1.0 / long)
    })
}

/// Lay out `sizes`, largest first, in a box of `width` by `height`.
pub fn layout(sizes: &[f32], width: f32, height: f32) -> Vec<Tile> {
    let total: f32 = sizes.iter().filter(|s| **s > 0.0).sum();
    let mut tiles = Vec::new();
    if total <= 0.0 || width <= 0.0 || height <= 0.0 {
        return tiles;
    }
    let areas: Vec<(usize, f32)> = sizes
        .iter()
        .enumerate()
        .filter(|(_, s)| **s > 0.0)
        .map(|(i, s)| (i, s / total * width * height))
        .collect();
    let (mut x, mut y, mut w, mut h) = (0.0, 0.0, width, height);
    let mut start = 0;
    while start < areas.len() {
        let side = w.min(h).max(1.0);
        let mut row = vec![areas[start].1];
        let mut end = start + 1;
        while end < areas.len() {
            let mut longer = row.clone();
            longer.push(areas[end].1);
            if worst(&longer, side) > worst(&row, side) {
                break;
            }
            row = longer;
            end += 1;
        }
        let thick = row.iter().sum::<f32>() / side;
        let mut along = 0.0;
        for (index, area) in &areas[start..end] {
            let length = area / thick;
            tiles.push(if w >= h {
                Tile {
                    index: *index,
                    x,
                    y: y + along,
                    w: thick,
                    h: length,
                }
            } else {
                Tile {
                    index: *index,
                    x: x + along,
                    y,
                    w: length,
                    h: thick,
                }
            });
            along += length;
        }
        if w >= h {
            x += thick;
            w -= thick;
        } else {
            y += thick;
            h -= thick;
        }
        start = end;
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_follow_sizes_and_stay_inside() {
        let sizes = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0, 0.0];
        let tiles = layout(&sizes, 600.0, 400.0);
        assert_eq!(tiles.len(), 7);
        for t in &tiles {
            let wanted = sizes[t.index] / 24.0 * 240_000.0;
            assert!((t.w * t.h - wanted).abs() < 1.0, "{t:?}");
            assert!(t.x >= -0.1 && t.y >= -0.1);
            assert!(t.x + t.w <= 600.1 && t.y + t.h <= 400.1, "{t:?}");
            assert!(t.w / t.h < 4.0 && t.h / t.w < 4.0, "{t:?}");
        }
        assert!(layout(&[], 600.0, 400.0).is_empty());
    }
}
