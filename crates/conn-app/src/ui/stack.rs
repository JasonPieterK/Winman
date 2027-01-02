//! Graphs in parts: one colour for each app, grey for the rest.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Bounds, IntoElement, Pixels, Rgba, Styled, canvas};

use super::theme::Theme;
use super::widgets::paint_area;

pub use crate::worker::Parts;

/// A part under this share of a graph's top is too small to see.
const SEEN: f64 = 0.01;

/// The apps that can be seen in any column, the biggest over all of them first.
pub fn visible<'a>(columns: impl Iterator<Item = &'a [(Arc<str>, f32)]>, top: f64) -> Vec<String> {
    let mut found: HashMap<&str, (f64, f64)> = HashMap::new();
    for (name, v) in columns.flatten() {
        let app = found.entry(name).or_default();
        app.0 += f64::from(*v);
        app.1 = app.1.max(f64::from(*v));
    }
    let mut apps: Vec<(&str, f64)> = found
        .into_iter()
        .filter(|(_, (_, most))| *most >= top * SEEN)
        .map(|(name, (sum, _))| (name, sum))
        .collect();
    apps.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    apps.into_iter().map(|a| a.0.to_owned()).collect()
}

/// Areas to draw one over the other: the total in grey, then the apps added up.
pub struct Layers {
    pub apps: Vec<String>,
    areas: Vec<(Rgba, Vec<(f32, f32)>)>,
}

/// `frames` are (age in seconds, total, each app's part), oldest first.
pub fn layers(t: &Theme, frames: &[(f32, f64, &Parts)], top: f64) -> Layers {
    let top = top.max(1.0);
    let apps = visible(frames.iter().map(|f| f.2.as_slice()), top);
    let colors: Vec<Rgba> = apps.iter().map(|a| t.app(a)).collect();
    let place: HashMap<&str, usize> = apps
        .iter()
        .enumerate()
        .map(|(i, a)| (a.as_str(), i))
        .collect();
    let mut total_line = Vec::with_capacity(frames.len());
    let mut lines = vec![Vec::with_capacity(frames.len()); apps.len()];
    let mut heights = vec![0.0f64; apps.len()];
    for &(age, total, parts) in frames {
        heights.fill(0.0);
        for (name, v) in parts {
            if let Some(&i) = place.get(&**name) {
                heights[i] += f64::from(*v);
            }
        }
        // Parts never add up to more than the total: shared memory, for one,
        // would be counted twice.
        let sum: f64 = heights.iter().sum();
        let fit = if sum > total { total / sum } else { 1.0 };
        let mut up = 0.0;
        for (line, height) in lines.iter_mut().zip(&heights) {
            up += height * fit;
            line.push((age, (up / top) as f32));
        }
        total_line.push((age, (total / top) as f32));
    }
    let mut areas = vec![(t.c3, total_line)];
    areas.extend(colors.into_iter().zip(lines).rev());
    Layers { apps, areas }
}

pub fn paint_layers(window: &mut gpui::Window, bounds: Bounds<Pixels>, layers: &Layers, span: f32) {
    for (color, points) in &layers.areas {
        paint_area(window, bounds, points, span, (*color).into(), None);
    }
}

pub fn stacked(layers: Layers, span: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| paint_layers(window, bounds, &layers, span),
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_too_small_to_see_stay_grey() {
        let parts: Parts = [("b", 5.0), ("a", 60.0), ("speck", 0.5)]
            .map(|(n, v)| (conn_core::history::intern(n), v))
            .to_vec();
        assert_eq!(visible([&parts[..]].into_iter(), 100.0), ["a", "b"]);
    }
}
