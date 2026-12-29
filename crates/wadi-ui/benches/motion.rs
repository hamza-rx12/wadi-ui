//! Processor time for each frame of a panel that moves, on a screen of 2880x1800 at scale 1.6.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench motion
//! ```

#![allow(missing_docs)]

use std::time::{Duration, Instant};

use wadi_ui_core::{
    Areas, BoxStyle, Color, Curve, Direction, ElementId, Fonts, Insets, Length, Motion, Offset,
    Property, Runtime, Shadow, TextStyle, Tree, View, Viewport,
};
use wadi_ui_render::{Painter, PixelOrder};

/// 60 pictures in a second, for half a second.
const FRAME: Duration = Duration::from_micros(16_667);
const MOTION: Motion = Motion::over(Duration::from_millis(500), Curve::EaseInOut);
const ROUNDS: usize = 16;

type Change = fn(&mut Tree, ElementId, bool);

fn main() {
    let mut fonts = Fonts::with_system();
    for (width, height, labels) in [(420.0, 120.0, 3), (900.0, 600.0, 20)] {
        println!("{width}x{height}, {labels} labels");
        let kinds: [(&str, Change); 5] = [
            ("slides", |tree, panel, there| {
                let offset = Offset::new(if there { 400.0 } else { 0.0 }, 0.0);
                tree.set(panel, Property::Offset, offset).unwrap();
            }),
            ("fades", |tree, panel, there| {
                let opacity = if there { 0.1 } else { 1.0 };
                tree.set(panel, Property::Opacity, opacity).unwrap();
            }),
            ("changes its colour", |tree, panel, there| {
                let color = Color::rgb(if there { 90 } else { 20 }, 46, 56);
                tree.set(panel, Property::Background, color).unwrap();
            }),
            ("is scaled", |tree, panel, there| {
                let scale = if there { 0.8 } else { 1.0 };
                tree.set(panel, Property::Scale, scale).unwrap();
            }),
            ("grows, with layout", |tree, panel, there| {
                let width = Length::Px(if there { 300.0 } else { 420.0 });
                tree.set(panel, Property::Width, width).unwrap();
            }),
        ];
        for (what, change) in kinds {
            measure(what, change, (width, height, labels), &mut fonts);
        }
    }
}

fn build(tree: &mut Tree, (width, height, labels): (f32, f32, usize)) -> ElementId {
    let page = BoxStyle {
        padding: Insets::all(100.0),
        background: Color::rgb(28, 29, 36),
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), page).unwrap();
    let panel = BoxStyle {
        direction: Direction::Column,
        width: Length::Px(width),
        height: Length::Px(height),
        padding: Insets::all(16.0),
        gap: 8.0,
        radius: 12.0,
        background: Color::rgb(44, 46, 56),
        shadow: Shadow {
            y: 8.0,
            blur: 24.0,
            color: Color::rgba(0, 0, 0, 90),
            ..Shadow::default()
        },
        ..BoxStyle::default()
    };
    let panel = tree.add(tree.root(), panel).unwrap();
    for _ in 0..labels {
        let style = TextStyle {
            color: Color::rgb(230, 230, 230),
            ..TextStyle::default()
        };
        let text = "Battery 82 %, two hours left";
        tree.add_label(panel, text, style).unwrap();
    }
    for property in [Property::Opacity, Property::Scale] {
        tree.animate(panel, property, MOTION).unwrap();
    }
    tree.animate(panel, Property::Offset, MOTION).unwrap();
    tree.animate(panel, Property::Background, MOTION).unwrap();
    tree.animate(panel, Property::Width, MOTION).unwrap();
    panel
}

fn measure(what: &str, change: Change, panel: (f32, f32, usize), fonts: &mut Fonts) {
    let (width, height) = (2880, 1800);
    let mut view = View::new(Viewport::new(1800, 1125, 1.6).unwrap(), &Runtime::new());
    let panel = build(view.tree_mut(), panel);
    let mut buffer = vec![0; width as usize * height as usize * 4];
    let mut painter = Painter::new();
    let mut now = Duration::ZERO;
    let frame = view.frame(now, fonts).unwrap();
    let whole = Areas::whole(width, height);
    painter
        .paint(&frame, &whole, PixelOrder::Bgra, &mut buffer)
        .unwrap();
    let (mut commands, mut total) = (Vec::new(), Vec::new());
    let mut before = 0;
    for round in 0..ROUNDS {
        change(view.tree_mut(), panel, round % 2 == 0);
        // The processor needs a moment to reach its full speed.
        if round == 2 {
            (commands, total) = (Vec::new(), Vec::new());
            before = painter.painted_pixels();
        }
        while view.is_moving() {
            now += FRAME;
            let start = Instant::now();
            let Some(frame) = view.frame(now, fonts) else {
                continue;
            };
            commands.push(start.elapsed());
            painter
                .paint(&frame, frame.changed, PixelOrder::Bgra, &mut buffer)
                .unwrap();
            total.push(start.elapsed());
        }
    }
    let pixels = (painter.painted_pixels() - before) / total.len() as u64;
    let [commands, total] = [commands, total].map(|mut times| {
        times.sort_unstable();
        [50, 99].map(|percent| times[(times.len() - 1) * percent / 100].as_secs_f64() * 1e3)
    });
    println!(
        "  {what:20} {:6.3} ms, 99% below {:6.3} ms, of that commands {:.3} ms, {pixels} pixels",
        total[0], total[1], commands[0]
    );
}
