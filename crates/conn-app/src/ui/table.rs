//! The search box, heading row and list that the table pages share.

use super::widgets::Mirror as _;
use gpui::{AnyElement, Div, IntoElement, ParentElement, Styled, div, px};

use super::Conn;
use super::theme::Theme;
use super::widgets::{card, icon, strong, text};

/// A column: its heading and width. A width of 0 takes what is left.
pub type Column = (&'static str, f32);

impl Conn {
    pub(super) fn search_box(&self, hint: &'static str) -> Div {
        let t = self.theme;
        div()
            .flex_rtl()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .w(px(340.))
            .h(px(40.))
            .px(px(16.))
            .rounded(px(20.))
            .bg(t.well)
            .border_1()
            .border_color(if self.filter.is_empty() {
                t.line
            } else {
                t.acc
            })
            .child(icon("search", 16., t.t3))
            .child(if self.filter.is_empty() {
                text(hint, 13.5, t.t3)
            } else {
                strong(self.filter.clone(), 13.5, t.t1)
            })
    }
}

/// One cell of a row, sized like its column.
pub fn cell(column: Column) -> Div {
    let base = div().flex_rtl().items_center().gap(px(8.)).pr(px(10.));
    if column.1 == 0.0 {
        base.flex_1().min_w_0()
    } else {
        base.w(px(column.1)).flex_none()
    }
}

pub fn row(t: &Theme) -> Div {
    div()
        .flex_rtl()
        .items_center()
        .w_full()
        .h(px(44.))
        .px(px(10.))
        .border_b_1()
        .border_color(t.line)
}

/// The card around a heading row and its list.
pub fn frame(t: &Theme, columns: &[Column], list: AnyElement) -> Div {
    let heading = row(t).h(px(34.)).flex_none().children(
        columns
            .iter()
            .map(|c| cell(*c).child(strong(c.0, 12., t.t3))),
    );
    card(t)
        .flex_1()
        .min_h_0()
        .px(px(10.))
        .py(px(6.))
        .child(heading)
        .child(div().flex_1().min_h_0().child(list))
}

/// Shown where a list has nothing to say.
pub fn empty(t: &Theme, words: String) -> AnyElement {
    div()
        .p(px(18.))
        .child(text(words, 13.5, t.t3))
        .into_any_element()
}
