//! Colours, the warm background and the motion curves.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Animation, Hsla, RenderImage, Rgba, SpringAnimation, SpringConfig, ease_out_quint, rgb, rgba,
};

#[derive(Clone, Copy)]
pub struct Theme {
    pub light: bool,
    pub bg: u32,
    pub blobs: [u32; 3],
    pub glass: Rgba,
    pub line: Rgba,
    pub solid: Rgba,
    /// Raised pill: the chosen nav item and segment.
    pub pill: Rgba,
    pub pill_ink: Rgba,
    pub t1: Rgba,
    pub t2: Rgba,
    pub t3: Rgba,
    pub acc: Rgba,
    pub acct: Rgba,
    pub accink: Rgba,
    pub c2: Rgba,
    pub c3: Rgba,
    pub well: Rgba,
    pub ok: Rgba,
    pub bad: Rgba,
    pub badbg: Rgba,
    pub veil: Rgba,
}

pub fn dark() -> Theme {
    Theme {
        light: false,
        bg: 0x15100d,
        blobs: [0x8a3d12, 0x5a2a1a, 0x3d3324],
        glass: rgba(0xffecdc13),
        line: rgba(0xffe8d621),
        solid: rgb(0x231a15),
        pill: rgb(0xfbf5ef),
        pill_ink: rgb(0x15161d),
        t1: rgb(0xfbf5ef),
        t2: rgb(0xd9cbbe),
        t3: rgb(0xb8a797),
        acc: rgb(0xffa54a),
        acct: rgb(0xffb76b),
        accink: rgb(0x241407),
        c2: rgb(0xd9b48f),
        c3: rgb(0x7d6a5b),
        well: rgba(0x00000042),
        ok: rgb(0x86d8a4),
        bad: rgb(0xff8373),
        badbg: rgba(0xd63c2838),
        veil: rgba(0x0c0806b0),
    }
}

pub fn light() -> Theme {
    Theme {
        light: true,
        bg: 0xe8e9f1,
        blobs: [0xffc9a8, 0xd8c2ee, 0xbfd6f4],
        glass: rgba(0xffffffa3),
        line: rgba(0x2828461c),
        solid: rgb(0xffffff),
        pill: rgb(0x15161d),
        pill_ink: rgb(0xffffff),
        t1: rgb(0x15161d),
        t2: rgb(0x3d404d),
        t3: rgb(0x555968),
        acc: rgb(0xff9d42),
        acct: rgb(0x9a4504),
        accink: rgb(0x241407),
        c2: rgb(0x565a6e),
        c3: rgb(0xa9adbf),
        well: rgba(0x1e203c0e),
        ok: rgb(0x17693a),
        bad: rgb(0xa8231a),
        badbg: rgba(0xd2362422),
        veil: rgba(0x2a2c3c66),
    }
}

impl Theme {
    pub fn alpha(color: Rgba, a: f32) -> Hsla {
        Rgba { a, ..color }.into()
    }
}

/// The soft colour blobs behind the glass, drawn once and stretched.
pub fn background(theme: &Theme) -> Arc<RenderImage> {
    const W: u32 = 360;
    const H: u32 = 225;
    // Centre x, centre y (0..1), radius (share of width), strength.
    let spots = [
        (0.92, -0.02, 0.55, 1.0),
        (0.02, 0.72, 0.42, 0.9),
        (0.62, 1.05, 0.48, 0.85),
    ];
    let channels = |c: u32| {
        [
            (c >> 16 & 255) as f32,
            (c >> 8 & 255) as f32,
            (c & 255) as f32,
        ]
    };
    let base = channels(theme.bg);
    let mut image = image::RgbaImage::new(W, H);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let (fx, fy) = (x as f32 / W as f32, y as f32 / H as f32);
        let mut color = base;
        for ((cx, cy, radius, strength), blob) in spots.iter().zip(theme.blobs) {
            let dx = fx - cx;
            let dy = (fy - cy) * H as f32 / W as f32;
            let d = (dx * dx + dy * dy).sqrt() / radius;
            let amount = (1.0 - d).clamp(0.0, 1.0);
            let amount = amount * amount * (3.0 - 2.0 * amount) * strength;
            let blob = channels(blob);
            for i in 0..3 {
                color[i] += (blob[i] - color[i]) * amount;
            }
        }
        // A little noise stops the soft edges from banding.
        let noise = ((x * 7 + y * 13 + x * y) % 3) as f32 - 1.0;
        let [r, g, b] = color.map(|c| (c + noise).clamp(0.0, 255.0) as u8);
        // GPUI reads blue first.
        *pixel = image::Rgba([b, g, r, 255]);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
}

/// A spring with no bounce, for things that move from place to place.
pub fn glide() -> SpringAnimation {
    // Damping of 2·√stiffness is exactly critical: no overshoot.
    SpringAnimation::new(SpringConfig::new(320.0, 35.8, 1.0))
}

/// For pages and dialogs that arrive.
pub fn enter(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint())
}
