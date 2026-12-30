//! Text typed into the search box or a dialog. It comes through Windows' text
//! input, so input methods for Chinese, Japanese, Korean and others work: the
//! text being composed is shown, then replaced by what is chosen.

use std::ops::Range;

use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, IntoElement, Pixels, Point, Styled,
    UTF16Selection, Window, canvas, px, size,
};

use super::{Conn, Dialog, Page};

/// The most characters a search and a dialog's line take.
const SEARCH: usize = 40;
const LINE: usize = 400;
/// How many earlier searches Ctrl+Z goes back through.
const PAST: usize = 50;

/// Byte position of a position counted in UTF-16 units.
fn byte_at(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += c.len_utf16();
    }
    text.len()
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

impl Conn {
    fn in_dialog_line(&self) -> bool {
        matches!(
            self.dialog,
            Some(
                Dialog::Run { .. }
                    | Dialog::RunOther
                    | Dialog::FindLock
                    | Dialog::Note { .. }
                    | Dialog::Words(_)
            )
        )
    }

    /// The pages with a search box that typing goes to.
    pub(super) fn searches(&self) -> bool {
        matches!(
            self.page,
            Page::Processes | Page::Services | Page::Startup | Page::Network | Page::Settings
        )
    }

    /// The text being typed into, and its limit.
    fn field(&mut self) -> Option<(&mut String, usize)> {
        if self.in_dialog_line() {
            Some((&mut self.input, LINE))
        } else if self.dialog.is_none() && self.searches() {
            Some((&mut self.filter, SEARCH))
        } else {
            None
        }
    }

    fn field_text(&self) -> &str {
        if self.in_dialog_line() {
            &self.input
        } else {
            &self.filter
        }
    }

    /// Keep the search as it was, for Ctrl+Z.
    pub(super) fn remember_search(&mut self) {
        if self.dialog.is_none() && self.filter_past.last() != Some(&self.filter) {
            self.filter_past.push(self.filter.clone());
            if self.filter_past.len() > PAST {
                self.filter_past.remove(0);
            }
        }
    }

    /// Put `text` where the composed text is, or at the end. `composing` keeps
    /// it marked so the next change replaces it.
    fn put(&mut self, text: &str, composing: bool) {
        if self.composing.is_none() {
            self.remember_search();
        }
        let marked = self.composing.take();
        let Some((field, limit)) = self.field() else {
            return;
        };
        if let Some(start) = marked {
            field.truncate(start.min(field.len()));
        }
        let start = field.len();
        let room = limit.saturating_sub(field.chars().count());
        field.extend(text.chars().filter(|c| !c.is_control()).take(room));
        if composing && field.len() > start {
            self.composing = Some(start);
        }
    }

    /// An unseen element that takes the window's typed text while drawing.
    pub(super) fn text_input(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let root = self.focus.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                let focused = window.focused(cx).unwrap_or_else(|| root.clone());
                window.handle_input(&focused, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .absolute()
        .size_full()
    }
}

impl EntityInputHandler for Conn {
    /// Off where nothing takes text, so no input method opens there.
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.in_dialog_line() || (self.dialog.is_none() && self.searches())
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.field_text();
        let (from, to) = (byte_at(text, range.start), byte_at(text, range.end));
        Some(text[from..to.max(from)].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = units(self.field_text());
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let text = self.field_text();
        let start = self.composing.filter(|at| *at <= text.len())?;
        Some(units(&text[..start])..units(text))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.composing = None;
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Space on a button under the keys presses it; it is not typing.
        if text == " " && window.focused(cx).is_some_and(|f| f != self.focus) {
            return;
        }
        self.put(text, false);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put(text, true);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        window_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // Under the search box, where an input method can list its choices.
        Some(Bounds {
            origin: window_bounds.origin + gpui::point(px(180.), px(150.)),
            size: size(px(240.), px(24.)),
        })
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_positions_find_byte_positions() {
        let text = "a中😀b";
        assert_eq!(units(text), 5);
        assert_eq!(byte_at(text, 0), 0);
        assert_eq!(byte_at(text, 2), 4);
        assert_eq!(byte_at(text, 4), 8);
        assert_eq!(byte_at(text, 9), text.len());
    }
}
