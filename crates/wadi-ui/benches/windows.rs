//! Time from a change to its pixels, in a bar and in two windows, with the fonts of the system.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench windows
//! ```

#![allow(missing_docs)]

use std::time::{Duration, Instant};

use wadi_ui_core::{
    Areas, BoxStyle, Color, Direction, ElementId, Fonts, Insets, Length, Runtime, TextStyle, View,
    Viewport,
};
use wadi_ui_render::{Painter, PixelOrder};

const RUNS: usize = 400;

fn main() {
    let mut fonts = Fonts::with_system();
    // Elements are half boxes and half labels.
    for (width, height, elements) in [
        (2880, 51, 12),
        (1440, 900, 75),
        (1440, 900, 100),
        (2880, 1800, 200),
    ] {
        measure(width, height, elements, &mut fonts);
    }
}

/// Rows of small cards with a label each.
fn build(view: &mut View, elements: usize, width: u32, height: u32) -> Vec<ElementId> {
    let labels = elements / 2;
    // A card needs 150 pixels.
    let columns = (width as usize / 160).min(labels);
    let tree = view.tree_mut();
    let page = BoxStyle {
        direction: Direction::Column,
        background: Color::rgb(28, 29, 36),
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), page).unwrap();
    let row = BoxStyle {
        height: Length::Px((height as usize / labels.div_ceil(columns)) as f32),
        padding: Insets::all(6.0),
        gap: 10.0,
        ..BoxStyle::default()
    };
    let card = BoxStyle {
        width: Length::Px(150.0),
        shrink: 0.0,
        padding: Insets::all(6.0),
        radius: 6.0,
        border: 1.0,
        border_color: Color::rgb(80, 84, 100),
        background: Color::rgb(44, 46, 56),
        ..BoxStyle::default()
    };
    let mut all = Vec::new();
    while all.len() < labels {
        let row = tree.add(tree.root(), row).unwrap();
        for _ in 0..columns.min(labels - all.len()) {
            let card = tree.add(row, card).unwrap();
            all.push(tree.add_label(card, "Note 12:34", light(240)).unwrap());
        }
    }
    all
}

fn light(level: u8) -> TextStyle {
    TextStyle {
        color: Color::rgb(level, level, level),
        ..TextStyle::default()
    }
}

fn measure(width: u32, height: u32, elements: usize, fonts: &mut Fonts) {
    let viewport = Viewport::new(width, height, 1.0).unwrap();
    let whole = Areas::whole(width, height);
    let mut buffer = vec![0; width as usize * height as usize * 4];
    let mut view = View::new(viewport, &Runtime::new());
    let labels = build(&mut view, elements, width, height);
    let mut painter = Painter::new();
    let frame = view.frame(Duration::ZERO, fonts).unwrap();
    println!("{width}x{height}, {} elements", labels.len() * 2);
    // The processor needs a moment to reach its full speed.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        painter
            .paint(&frame, &whole, PixelOrder::Rgba, &mut buffer)
            .unwrap();
    }
    let mut all = Vec::new();
    for _ in 0..RUNS / 4 {
        let start = Instant::now();
        painter
            .paint(&frame, &whole, PixelOrder::Rgba, &mut buffer)
            .unwrap();
        all.push(start.elapsed());
    }
    show("paint everything", all);

    let middle = labels[labels.len() / 2];
    let texts = ["Note 12:34", "Note 12:35"];
    let mut run = |what: &str, change: &dyn Fn(&mut View, usize)| {
        let (mut commands, mut total) = (Vec::new(), Vec::new());
        let before = painter.painted_pixels();
        for run in 0..RUNS {
            let start = Instant::now();
            change(&mut view, run + 1);
            let frame = view.frame(Duration::ZERO, fonts).unwrap();
            commands.push(start.elapsed());
            painter
                .paint(&frame, frame.changed, PixelOrder::Rgba, &mut buffer)
                .unwrap();
            total.push(start.elapsed());
        }
        let pixels = (painter.painted_pixels() - before) / RUNS as u64;
        show(&format!("{what}, commands"), commands);
        show(&format!("{what}, {pixels} pixels"), total);
    };
    run("one text", &|view, run| {
        view.tree_mut().set_text(middle, texts[run % 2]).unwrap();
    });
    run("one colour", &|view, run| {
        let style = light(200 + (run % 2) as u8);
        view.tree_mut().set_text_style(middle, style).unwrap();
    });
    run("first and last text", &|view, run| {
        for label in [labels[0], labels[labels.len() - 1]] {
            view.tree_mut().set_text(label, texts[run % 2]).unwrap();
        }
    });
}

fn show(what: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |percent: usize| times[(times.len() - 1) * percent / 100].as_secs_f64() * 1e6;
    let (low, middle, high) = (at(10), at(50), at(90));
    println!("  {what:<34} {middle:>8.1} us   {low:.1} to {high:.1}");
}
