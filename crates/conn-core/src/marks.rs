//! Small labels beside a process or an app: what a browser's process is for,
//! and memory that keeps growing.

use std::collections::{HashMap, HashSet, VecDeque};

/// What one process of a browser or of an app built like one is for, from the
/// switches it was started with.
pub fn role(command: &str) -> Option<&'static str> {
    let kind = command.split("--type=").nth(1)?;
    let kind = kind.split([' ', '"']).next().unwrap_or("");
    Some(match kind {
        "gpu-process" => "graphics",
        "renderer" if command.contains("--extension-process") => "extension",
        "renderer" => "tab",
        "utility" if command.contains("network.mojom") => "network",
        "utility" if command.contains("audio.mojom") => "audio",
        "utility" => "helper",
        "crashpad-handler" => "crash reports",
        _ => return None,
    })
}

/// How long memory is watched before it is called growing, in seconds.
const WINDOW: u64 = 10 * 60;
/// One reading is kept for each of these many seconds.
const STEP: u64 = 30;

/// Watches one amount of each app, such as its memory, for steady growth.
#[derive(Debug, Default)]
pub struct Trend {
    seen: HashMap<String, VecDeque<(u64, u64)>>,
    /// The least growth that counts. 0 means 200 MB, for memory.
    least: u64,
}

impl Trend {
    /// For counts rather than bytes: growth of less than `least` is left alone.
    pub fn counting(least: u64) -> Self {
        Self {
            least,
            ..Self::default()
        }
    }

    /// Take this moment's memory of every app. Returns those that grew by a
    /// quarter and by 200 MB or more over ten minutes, seldom falling back.
    pub fn growing<'a>(
        &mut self,
        now: u64,
        apps: impl Iterator<Item = (&'a str, u64)>,
    ) -> HashSet<String> {
        let mut present = HashSet::new();
        let mut growing = HashSet::new();
        for (key, ram) in apps {
            present.insert(key.to_owned());
            let past = self.seen.entry(key.to_owned()).or_default();
            if past.back().is_none_or(|(t, _)| now >= t + STEP) {
                past.push_back((now, ram));
            }
            while past.front().is_some_and(|(t, _)| *t + WINDOW + STEP < now) {
                past.pop_front();
            }
            let (Some(&(since, first)), Some(&(_, last))) = (past.front(), past.back()) else {
                continue;
            };
            let falls = past
                .iter()
                .zip(past.iter().skip(1))
                .filter(|(a, b)| b.1 < a.1)
                .count();
            if now >= since + WINDOW
                && last > first + first / 4
                && last
                    >= first
                        + if self.least == 0 {
                            200 << 20
                        } else {
                            self.least
                        }
                && falls * 5 <= past.len()
            {
                growing.insert(key.to_owned());
            }
        }
        self.seen.retain(|key, _| present.contains(key));
        growing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browsers_processes_are_named() {
        let exe = r#""C:\Program Files\Google\Chrome\chrome.exe""#;
        for (switches, name) in [
            (" --type=gpu-process --x", Some("graphics")),
            (" --type=renderer --lang=id", Some("tab")),
            (" --type=renderer --extension-process", Some("extension")),
            (
                " --type=utility --utility-sub-type=network.mojom.NetworkService",
                Some("network"),
            ),
            (" --restore-last-session", None),
        ] {
            assert_eq!(role(&format!("{exe}{switches}")), name, "{switches}");
        }
    }

    #[test]
    fn steady_growth_is_marked_and_a_busy_app_is_not() {
        let mb = 1024 * 1024;
        let mut trend = Trend::default();
        let mut last = HashSet::new();
        for second in (0..=900).step_by(30) {
            let leak = 500 * mb + second * mb;
            let busy = 800 * mb + if (second / 30) % 2 == 0 { 0 } else { 600 * mb };
            last = trend.growing(second, [("leak", leak), ("busy", busy)].into_iter());
            assert!(second >= 600 || last.is_empty(), "{second}");
        }
        assert_eq!(last, HashSet::from(["leak".to_owned()]));
        assert!(trend.growing(930, std::iter::empty()).is_empty());
        assert!(trend.seen.is_empty());
    }
}
