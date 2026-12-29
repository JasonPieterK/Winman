//! The result of each check, on screen and in a text file.

use std::fmt;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The control worked and was restored.
    Pass,
    /// It did not work, or was not restored.
    Fail,
    /// Windows gives no usable way to do it.
    Dropped,
    /// Not tried on this PC.
    Skipped,
    /// The measurement could not tell.
    Unclear,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Dropped => "DROPPED",
            Self::Skipped => "SKIPPED",
            Self::Unclear => "UNCLEAR",
        })
    }
}

#[derive(Debug, Default)]
pub struct Report {
    lines: Vec<String>,
    failed: bool,
}

impl Report {
    /// A plain information line.
    pub fn note(&mut self, text: impl Into<String>) {
        let text = text.into();
        println!("{text}");
        self.lines.push(text);
    }

    pub fn result(&mut self, name: &str, outcome: Outcome, detail: &str) {
        self.failed |= outcome == Outcome::Fail;
        self.note(format!("{name:<26} {outcome:<8} {detail}"));
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        std::fs::write(path, self.lines.join("\r\n") + "\r\n")
    }

    /// The whole report as one GitHub Actions notice.
    pub fn annotation(&self) -> String {
        format!(
            "::notice title=conn-proof::{}",
            self.lines
                .join("\n")
                .replace('%', "%25")
                .replace('\n', "%0A")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fail_fails_the_run() {
        let mut r = Report::default();
        r.result("a", Outcome::Pass, "");
        r.result("b", Outcome::Dropped, "");
        r.result("c", Outcome::Skipped, "");
        assert!(!r.failed());
        r.result("d", Outcome::Fail, "");
        assert!(r.failed());
    }

    #[test]
    fn annotation_escapes_lines_and_percent() {
        let mut r = Report::default();
        r.note("50%");
        r.note("next");
        assert_eq!(r.annotation(), "::notice title=conn-proof::50%25%0Anext");
    }
}
