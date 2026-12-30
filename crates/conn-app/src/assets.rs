//! Icons and fonts built into the program.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

const ICONS: &[(&str, &[u8])] = &[
    ("icons/note.svg", include_bytes!("../assets/icons/note.svg")),
    ("icons/file.svg", include_bytes!("../assets/icons/file.svg")),
    ("icons/pin.svg", include_bytes!("../assets/icons/pin.svg")),
    (
        "icons/alert.svg",
        include_bytes!("../assets/icons/alert.svg"),
    ),
    (
        "icons/app_all.svg",
        include_bytes!("../assets/icons/app_all.svg"),
    ),
    (
        "icons/app_bs.svg",
        include_bytes!("../assets/icons/app_bs.svg"),
    ),
    (
        "icons/app_ch.svg",
        include_bytes!("../assets/icons/app_ch.svg"),
    ),
    (
        "icons/app_dc.svg",
        include_bytes!("../assets/icons/app_dc.svg"),
    ),
    (
        "icons/app_fn.svg",
        include_bytes!("../assets/icons/app_fn.svg"),
    ),
    (
        "icons/app_ob.svg",
        include_bytes!("../assets/icons/app_ob.svg"),
    ),
    (
        "icons/app_win.svg",
        include_bytes!("../assets/icons/app_win.svg"),
    ),
    ("icons/bolt.svg", include_bytes!("../assets/icons/bolt.svg")),
    (
        "icons/check.svg",
        include_bytes!("../assets/icons/check.svg"),
    ),
    (
        "icons/chevron.svg",
        include_bytes!("../assets/icons/chevron.svg"),
    ),
    (
        "icons/cloud.svg",
        include_bytes!("../assets/icons/cloud.svg"),
    ),
    (
        "icons/controls.svg",
        include_bytes!("../assets/icons/controls.svg"),
    ),
    (
        "icons/cores.svg",
        include_bytes!("../assets/icons/cores.svg"),
    ),
    ("icons/cpu.svg", include_bytes!("../assets/icons/cpu.svg")),
    ("icons/disk.svg", include_bytes!("../assets/icons/disk.svg")),
    ("icons/down.svg", include_bytes!("../assets/icons/down.svg")),
    (
        "icons/download.svg",
        include_bytes!("../assets/icons/download.svg"),
    ),
    ("icons/film.svg", include_bytes!("../assets/icons/film.svg")),
    (
        "icons/flame.svg",
        include_bytes!("../assets/icons/flame.svg"),
    ),
    (
        "icons/flask.svg",
        include_bytes!("../assets/icons/flask.svg"),
    ),
    ("icons/free.svg", include_bytes!("../assets/icons/free.svg")),
    (
        "icons/gauge.svg",
        include_bytes!("../assets/icons/gauge.svg"),
    ),
    ("icons/gpu.svg", include_bytes!("../assets/icons/gpu.svg")),
    (
        "icons/guard.svg",
        include_bytes!("../assets/icons/guard.svg"),
    ),
    (
        "icons/history.svg",
        include_bytes!("../assets/icons/history.svg"),
    ),
    (
        "icons/hourglass.svg",
        include_bytes!("../assets/icons/hourglass.svg"),
    ),
    (
        "icons/idcard.svg",
        include_bytes!("../assets/icons/idcard.svg"),
    ),
    ("icons/info.svg", include_bytes!("../assets/icons/info.svg")),
    (
        "icons/layers.svg",
        include_bytes!("../assets/icons/layers.svg"),
    ),
    ("icons/leaf.svg", include_bytes!("../assets/icons/leaf.svg")),
    ("icons/lock.svg", include_bytes!("../assets/icons/lock.svg")),
    ("icons/logo.svg", include_bytes!("../assets/icons/logo.svg")),
    ("icons/moon.svg", include_bytes!("../assets/icons/moon.svg")),
    ("icons/net.svg", include_bytes!("../assets/icons/net.svg")),
    (
        "icons/overview.svg",
        include_bytes!("../assets/icons/overview.svg"),
    ),
    (
        "icons/pause.svg",
        include_bytes!("../assets/icons/pause.svg"),
    ),
    ("icons/perf.svg", include_bytes!("../assets/icons/perf.svg")),
    ("icons/play.svg", include_bytes!("../assets/icons/play.svg")),
    ("icons/plug.svg", include_bytes!("../assets/icons/plug.svg")),
    (
        "icons/power.svg",
        include_bytes!("../assets/icons/power.svg"),
    ),
    ("icons/prio.svg", include_bytes!("../assets/icons/prio.svg")),
    (
        "icons/processes.svg",
        include_bytes!("../assets/icons/processes.svg"),
    ),
    ("icons/ram.svg", include_bytes!("../assets/icons/ram.svg")),
    (
        "icons/search.svg",
        include_bytes!("../assets/icons/search.svg"),
    ),
    (
        "icons/services.svg",
        include_bytes!("../assets/icons/services.svg"),
    ),
    (
        "icons/shield.svg",
        include_bytes!("../assets/icons/shield.svg"),
    ),
    (
        "icons/sliders.svg",
        include_bytes!("../assets/icons/sliders.svg"),
    ),
    ("icons/snow.svg", include_bytes!("../assets/icons/snow.svg")),
    ("icons/star.svg", include_bytes!("../assets/icons/star.svg")),
    (
        "icons/startup.svg",
        include_bytes!("../assets/icons/startup.svg"),
    ),
    ("icons/sun.svg", include_bytes!("../assets/icons/sun.svg")),
    ("icons/swap.svg", include_bytes!("../assets/icons/swap.svg")),
    ("icons/undo.svg", include_bytes!("../assets/icons/undo.svg")),
    (
        "icons/upload.svg",
        include_bytes!("../assets/icons/upload.svg"),
    ),
    ("icons/vram.svg", include_bytes!("../assets/icons/vram.svg")),
    (
        "icons/window.svg",
        include_bytes!("../assets/icons/window.svg"),
    ),
    ("icons/x.svg", include_bytes!("../assets/icons/x.svg")),
    (
        "icons/x_box.svg",
        include_bytes!("../assets/icons/x_box.svg"),
    ),
    (
        "icons/trash.svg",
        include_bytes!("../assets/icons/trash.svg"),
    ),
    ("icons/gear.svg", include_bytes!("../assets/icons/gear.svg")),
    ("icons/save.svg", include_bytes!("../assets/icons/save.svg")),
    (
        "icons/thermo.svg",
        include_bytes!("../assets/icons/thermo.svg"),
    ),
    (
        "icons/folder.svg",
        include_bytes!("../assets/icons/folder.svg"),
    ),
];

pub const FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Figtree-Regular.ttf"),
    include_bytes!("../assets/fonts/Figtree-Medium.ttf"),
    include_bytes!("../assets/fonts/Figtree-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Figtree-Bold.ttf"),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
