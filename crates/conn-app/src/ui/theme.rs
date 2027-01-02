//! Colours and the motion curves. Every fill is one flat colour.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gpui::{Animation, Hsla, Rgba, SpringAnimation, SpringConfig, ease_out_quint, rgb, rgba};

#[derive(Clone, Copy)]
pub struct Theme {
    pub light: bool,
    pub bg: u32,
    /// The window's own fill over the blur.
    pub tint: Rgba,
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
        tint: rgba(0x14100fa8),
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
        tint: rgba(0xf3f4f8b3),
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
        c3: rgb(0xa9adbf),
        well: rgba(0x1e203c0e),
        ok: rgb(0x17693a),
        bad: rgb(0xa8231a),
        badbg: rgba(0xd2362422),
        veil: rgba(0x2a2c3c66),
    }
}

impl Theme {
    /// An app's colour. The same app keeps it on every graph and list until
    /// Conn ends.
    pub fn app(&self, name: &str) -> Rgba {
        static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        let i = seen.iter().position(|n| n == name).unwrap_or_else(|| {
            seen.push(name.to_owned());
            seen.len() - 1
        });
        let picked: [u32; 10] = if self.light {
            [
                0x2a78d6, 0xeb6834, 0x1a9e6e, 0xc93f7a, 0x4a3aa7, 0xb58900, 0x0e8a9e, 0xc0392b,
                0x5b8c1f, 0x8e44ad,
            ]
        } else {
            [
                0x4d9bf0, 0xf0803c, 0x2fc08a, 0xe97ba6, 0xa99cf5, 0xe6c34a, 0x45c6d8, 0xef6a5f,
                0x9ccc55, 0xc78be0,
            ]
        };
        picked.get(i).map_or_else(
            // Past the picked ones, hues a golden angle apart.
            || {
                let hue = (i as f32 * 0.618_034).fract();
                let light = if self.light { 0.42 } else { 0.66 };
                gpui::hsla(hue, 0.55, light, 1.0).into()
            },
            |&c| rgb(c),
        )
    }

    pub fn alpha(color: Rgba, a: f32) -> Hsla {
        Rgba { a, ..color }.into()
    }
}

static STILL: AtomicBool = AtomicBool::new(false);

/// Switch the interface's own movement off or on.
pub fn set_motion(on: bool) {
    STILL.store(!on, Ordering::Relaxed);
}

/// A spring with no bounce, for things that move from place to place.
pub fn glide() -> SpringAnimation {
    // Damping of 2·√stiffness is exactly critical: no overshoot. Very stiff,
    // it arrives at once.
    let (stiffness, damping) = if STILL.load(Ordering::Relaxed) {
        (1_000_000.0, 2000.0)
    } else {
        (320.0, 35.8)
    };
    SpringAnimation::new(SpringConfig::new(stiffness, damping, 1.0))
}

/// For pages and dialogs that arrive.
pub fn enter(ms: u64) -> Animation {
    let ms = if STILL.load(Ordering::Relaxed) { 1 } else { ms };
    Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint())
}
