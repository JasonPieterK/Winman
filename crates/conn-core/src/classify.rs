//! Which programs Conn may change, and what to call them.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An ordinary program. Conn may change it.
    App,
    /// Part of Windows, or a program Windows will not show us.
    Windows,
    /// Antivirus or anti-cheat.
    Shield,
    /// A game guarded by anti-cheat. Conn turns down other apps, not the game.
    Game,
    /// Conn itself.
    Conn,
}

impl Kind {
    pub fn locked(self) -> bool {
        self != Kind::App
    }

    pub fn why_locked(self) -> &'static str {
        match self {
            Kind::App => "",
            Kind::Windows => "Part of Windows. Conn never changes it.",
            Kind::Shield => "Security software. Conn never changes it.",
            Kind::Game => "Anti-cheat protects this game. Turn down other apps instead.",
            Kind::Conn => "This is Conn.",
        }
    }
}

const WINDOWS: &[&str] = &[
    "audiodg.exe",
    "conhost.exe",
    "csrss.exe",
    "ctfmon.exe",
    "dwm.exe",
    "explorer.exe",
    "fontdrvhost.exe",
    "lsass.exe",
    "memory compression",
    "registry",
    "secure system",
    "services.exe",
    "sihost.exe",
    "smss.exe",
    "svchost.exe",
    "system",
    "system idle process",
    "wininit.exe",
    "winlogon.exe",
];

const SHIELD: &[&str] = &[
    "beservice.exe",
    "beservice_x64.exe",
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "msmpeng.exe",
    "mssense.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "vgc.exe",
    "vgtray.exe",
];

const GAMES: &[&str] = &[
    "fortniteclient-win64-shipping",
    "valorant",
    "r5apex",
    "tslgame",
    "destiny2",
    "rainbowsix",
];

const NAMES: &[(&str, &str)] = &[
    ("applicationframehost.exe", "App frame"),
    ("chrome.exe", "Chrome"),
    ("code.exe", "VS Code"),
    ("discord.exe", "Discord"),
    ("epicgameslauncher.exe", "Epic Games"),
    ("firefox.exe", "Firefox"),
    ("fortniteclient-win64-shipping.exe", "Fortnite"),
    ("hd-player.exe", "BlueStacks"),
    ("msedge.exe", "Edge"),
    ("msedgewebview2.exe", "WebView2"),
    ("obs64.exe", "OBS Studio"),
    ("spotify.exe", "Spotify"),
    ("steam.exe", "Steam"),
    ("steamwebhelper.exe", "Steam web helper"),
    ("windowsterminal.exe", "Terminal"),
];

/// `exe` is the full path, when Windows shows it.
pub fn kind(file: &str, exe: Option<&Path>) -> Kind {
    let file = file.to_ascii_lowercase();
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    if stem == "conn" {
        return Kind::Conn;
    }
    if SHIELD.contains(&file.as_str()) {
        return Kind::Shield;
    }
    if GAMES.iter().any(|g| stem.starts_with(g)) {
        return Kind::Game;
    }
    if WINDOWS.contains(&file.as_str()) {
        return Kind::Windows;
    }
    match exe {
        // No path means Windows will not let us look, so we will not touch it.
        None => Kind::Windows,
        Some(path) => {
            let path = path.to_string_lossy().to_ascii_lowercase();
            if path.starts_with(r"c:\windows\") {
                Kind::Windows
            } else {
                Kind::App
            }
        }
    }
}

pub fn display_name(file: &str) -> String {
    let lower = file.to_ascii_lowercase();
    if let Some((_, name)) = NAMES.iter().find(|(f, _)| *f == lower) {
        return (*name).to_owned();
    }
    let stem = if lower.ends_with(".exe") {
        &file[..file.len() - 4]
    } else {
        file
    };
    let mut chars = stem.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_and_shields_are_locked() {
        let path = Path::new(r"C:\Games\x.exe");
        assert_eq!(
            kind("FortniteClient-Win64-Shipping.exe", Some(path)),
            Kind::Game
        );
        assert_eq!(kind("MsMpEng.exe", Some(path)), Kind::Shield);
        assert_eq!(kind("chrome.exe", Some(path)), Kind::App);
    }

    #[test]
    fn windows_is_locked_by_name_folder_or_no_path() {
        assert_eq!(kind("svchost.exe", None), Kind::Windows);
        assert_eq!(
            kind("x.exe", Some(Path::new(r"C:\Windows\System32\x.exe"))),
            Kind::Windows
        );
        assert_eq!(kind("unknown.exe", None), Kind::Windows);
    }

    #[test]
    fn names_are_readable() {
        assert_eq!(display_name("HD-Player.exe"), "BlueStacks");
        assert_eq!(display_name("notepad.exe"), "Notepad");
    }
}
