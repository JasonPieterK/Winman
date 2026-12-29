//! Conn's words in other languages. The English words are the keys: what a
//! table does not have stays English. You can change or add words with a file
//! in Conn's folder, `lang\<code>.txt`, one `English|yours` pair to a line.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{PoisonError, RwLock};

use gpui::SharedString;

const TABLE: &str = include_str!("../../lang/words.txt");

/// Code and the name each language calls itself, in the table's column order.
pub const LANGUAGES: [(&str, &str); 15] = [
    ("en", "English"),
    ("id", "Bahasa Indonesia"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("es", "Español"),
    ("pt-BR", "Português"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("ru", "Русский"),
    ("ar", "العربية"),
    ("hi", "हिन्दी"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
];

/// A language file larger than this is not read.
const LARGEST: u64 = 256 * 1024;
/// Neither is a longer translation used, so that a file cannot flood a page.
const LONGEST: usize = 300;

static RIGHT_TO_LEFT: AtomicBool = AtomicBool::new(false);

/// Whether the chosen language is read from the right.
pub fn right_to_left() -> bool {
    RIGHT_TO_LEFT.load(Ordering::Relaxed)
}

static WORDS: RwLock<Option<HashMap<String, SharedString>>> = RwLock::new(None);

/// The language Windows shows, as one of the codes above.
pub fn from_locale(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    let traditional = ["zh-tw", "zh-hk", "zh-mo", "zh-hant"]
        .iter()
        .any(|p| name.starts_with(p));
    if traditional {
        return "zh-TW";
    }
    let start = name.split(['-', '_']).next().unwrap_or("");
    LANGUAGES
        .iter()
        .map(|(code, _)| *code)
        .find(|code| code.split('-').next() == Some(start))
        .unwrap_or("en")
}

fn table(code: &str) -> HashMap<String, SharedString> {
    let mut words = HashMap::new();
    let Some(column) = LANGUAGES.iter().position(|(c, _)| *c == code) else {
        return words;
    };
    if column == 0 {
        return words;
    }
    for line in TABLE.lines().skip(1) {
        let mut cells = line.split('|');
        if let Some(english) = cells.next()
            && let Some(other) = cells.nth(column - 1)
        {
            words.insert(english.to_owned(), SharedString::from(other.to_owned()));
        }
    }
    words
}

fn add_own(words: &mut HashMap<String, SharedString>, text: &str) {
    for line in text.lines() {
        if let Some((english, other)) = line.split_once('|')
            && !other.trim().is_empty()
            && other.len() <= LONGEST
        {
            words.insert(english.to_owned(), SharedString::from(other.to_owned()));
        }
    }
}

/// Choose the language for everything drawn from now on.
pub fn set(code: &str) {
    RIGHT_TO_LEFT.store(code == "ar", Ordering::Relaxed);
    let mut words = table(code);
    let file = conn_core::journal::data_dir()
        .join("lang")
        .join(format!("{code}.txt"));
    if LANGUAGES.iter().any(|(c, _)| *c == code)
        && std::fs::metadata(&file).is_ok_and(|m| m.len() <= LARGEST)
        && let Ok(text) = std::fs::read_to_string(&file)
    {
        add_own(&mut words, &text);
    }
    *WORDS.write().unwrap_or_else(PoisonError::into_inner) = Some(words);
}

/// The words in the chosen language, or as they are.
pub fn tr(english: SharedString) -> SharedString {
    WORDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|words| words.get(english.as_ref()).cloned())
        .unwrap_or(english)
}

/// Every English phrase with its words in `code`, to translate from.
pub fn template(code: &str) -> String {
    let words = table(code);
    TABLE
        .lines()
        .skip(1)
        .filter_map(|line| line.split('|').next())
        .map(|english| {
            let other = words.get(english).map_or(english, |w| w.as_ref());
            format!("{english}|{other}\r\n")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_has_every_language() {
        for line in TABLE.lines() {
            assert_eq!(line.split('|').count(), LANGUAGES.len(), "{line}");
            assert!(line.split('|').all(|c| !c.trim().is_empty()), "{line}");
        }
        assert_eq!(table("id")["Settings"].as_ref(), "Pengaturan");
        assert_eq!(table("vi")["Pause"].as_ref(), "Tạm dừng");
    }

    #[test]
    fn locales_map_to_tables() {
        for (name, code) in [
            ("id-ID", "id"),
            ("zh-TW", "zh-TW"),
            ("zh-Hant-HK", "zh-TW"),
            ("zh-CN", "zh-CN"),
            ("pt-PT", "pt-BR"),
            ("sv-SE", "en"),
        ] {
            assert_eq!(from_locale(name), code, "{name}");
        }
    }

    #[test]
    fn a_users_file_wins_and_long_lines_are_left_out() {
        let mut words = table("id");
        add_own(
            &mut words,
            &format!("Settings|Setelan\nPause|{}", "x".repeat(400)),
        );
        assert_eq!(words["Settings"].as_ref(), "Setelan");
        assert_eq!(words["Pause"].as_ref(), "Jeda");
    }
}
