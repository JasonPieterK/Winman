//! Values saved for an app, and putting them on by themselves.

use super::widgets::Mirror as _;
use conn_core::saved::{self, Saved};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};

use super::widgets::{Look, Press as _, button, icon, text};
use super::{Conn, OTHERS};

impl Conn {
    fn store_saved(&mut self) {
        if !self.demo
            && saved::write(&saved::apps_file(), &saved::apps_to_text(&self.saved)).is_err()
        {
            self.notice = Some("The saved values could not be written.".to_owned());
        }
    }

    fn save_values(&mut self, key: &str) {
        let mut limits = self.limits(key);
        limits.paused = false;
        if limits.is_neutral() {
            return;
        }
        let at_start = self.saved.get(key).is_some_and(|s| s.at_start);
        self.saved
            .insert(key.to_owned(), Saved { limits, at_start });
        // Already on, so there is nothing to put on until it starts again.
        self.applied.insert(key.to_owned());
        self.note(&format!("Saved the values for {}", self.name_of(key)));
        self.store_saved();
    }

    /// Put on the values of each app marked for it, each time the app opens.
    pub(super) fn apply_saved(&mut self) {
        // After the hang guard let go, nothing goes on by itself again, and a
        // check in progress keeps its own plan.
        if self.guard_let_go || self.check.is_some() {
            return;
        }
        let open = self
            .apps
            .iter()
            .filter(|a| !a.kind.locked())
            .map(|a| a.key.as_str())
            .collect();
        let due = saved::due(&self.saved, &mut self.applied, &open, &self.wanted);
        if due.is_empty() {
            return;
        }
        let (mut wanted, chosen) = self.plan();
        for (key, limits) in due {
            let words = format!("Put the saved values on {}", self.name_of(&key));
            self.marks.push((self.samples, words.clone()));
            self.note(&words);
            self.notice = Some(words);
            wanted.insert(key, limits);
        }
        self.set_plan((wanted, chosen));
    }

    /// The line under an app's name: what is saved for it, and the buttons.
    pub(super) fn saved_strip(&self, key: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let mut now = self.limits(key);
        now.paused = false;
        let stored = self.saved.get(key);
        let differs = !now.is_neutral() && stored.is_none_or(|s| s.limits != now);
        if stored.is_none() && !differs {
            return None;
        }
        let words = match stored {
            Some(s) => format!("Saved: {}", s.limits.summary()),
            None => "These values are not saved.".to_owned(),
        };
        let small = |id: &'static str, glyph: &str, label: &'static str| {
            button(&t, id, glyph, label, Look::Quiet)
                .h(px(32.))
                .px(px(12.))
        };
        let owned = key.to_owned();
        let mut strip = div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .pl(px(16.))
            .pr(px(4.))
            .rounded(px(14.))
            .border_1()
            .border_color(t.line)
            .bg(t.well)
            .child(icon("save", 16., t.acct))
            .child(text(words, 13., t.t2).flex_1().min_w_0().truncate());
        if differs {
            let key = owned.clone();
            strip = strip.child(small("save", "save", "Save").on_press(cx.listener(
                move |this, _, _, cx| {
                    this.save_values(&key);
                    cx.notify();
                },
            )));
        }
        if let Some(s) = stored {
            if s.limits != now {
                let key = owned.clone();
                let limits = s.limits.clone();
                strip = strip.child(small("use", "play", "Use").on_press(cx.listener(
                    move |this, _, _, cx| {
                        this.propose(&key, limits.clone());
                        cx.notify();
                    },
                )));
            }
            let at_start = s.at_start;
            // "All other apps" never opens: it goes on when Conn starts.
            let words = match (key == OTHERS, at_start) {
                (true, true) => "On at start: yes",
                (true, false) => "On at start: no",
                (false, true) => "On when it opens: yes",
                (false, false) => "On when it opens: no",
            };
            let key = owned.clone();
            strip = strip
                .child(
                    small(
                        "at-start",
                        if at_start { "check" } else { "startup" },
                        words,
                    )
                    .on_press(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = this.saved.get_mut(&key) {
                            s.at_start = !s.at_start;
                        }
                        this.applied.insert(key.clone());
                        this.store_saved();
                        cx.notify();
                    })),
                )
                .child(small("forget", "trash", "Forget").on_press(cx.listener(
                    move |this, _, _, cx| {
                        this.saved.remove(&owned);
                        this.store_saved();
                        cx.notify();
                    },
                )));
        }
        Some(strip.into_any_element())
    }
}
