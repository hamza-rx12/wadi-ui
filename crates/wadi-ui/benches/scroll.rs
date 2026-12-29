//! Processor time for each frame of a list that scrolls, at 900x600 and scale 1.6.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench scroll
//! ```

#![allow(missing_docs)]

use std::rc::Rc;
use std::time::{Duration, Instant};

use wadi_ui_core::{
    BoxStyle, Color, Derived, Direction, ElementId, Fonts, Input, Insets, Property, Runtime,
    Scroll, Signal, TextStyle, Tree, TreeError, View, Viewport,
};
use wadi_ui_render::{Painter, PixelOrder};

const FRAME: Duration = Duration::from_micros(16_667);

struct Stage {
    view: View,
    fonts: Fonts,
    now: Duration,
    painter: Painter,
    buffer: Vec<u8>,
    /// Those that pass a filter.
    items: Signal<Rc<[usize]>>,
    list: ElementId,
}

fn main() {
    let mut fonts = Some(Fonts::with_system());
    for count in [100, 100_000] {
        // The first one finds the fonts.
        for is_measured in [false, true] {
            let start = Instant::now();
            let mut stage = Stage::new(fonts.take().unwrap(), count);
            stage.frame();
            if is_measured {
                let elements = stage.view.tree().len();
                let time = start.elapsed().as_secs_f64() * 1e3;
                println!(
                    "a list with {count} rows opens in {time:.2} ms, with {elements} elements"
                );
            }
            fonts = Some(stage.fonts);
        }
    }
    let mut stage = Stage::new(fonts.unwrap(), 100_000);
    stage.frame();
    stage.measure("4 pixels", 600, |stage, _| stage.scroll(4.0));
    stage.measure("20 pixels", 600, |stage, _| stage.scroll(20.0));
    stage.measure("100 pixels", 600, |stage, _| stage.scroll(100.0));
    stage.measure("a page", 600, |stage, _| stage.scroll(600.0));
    stage.measure("anywhere", 600, |stage, round| {
        let position = (round * 377 % 1000) as f32 / 1000.0;
        let list = stage.list;
        stage.view.tree_mut().scroll_to(list, position).unwrap();
    });
    let even: Rc<[usize]> = (0..100_000).step_by(2).collect();
    let all = stage.items.get();
    stage.measure("a filter", 60, |stage, round| {
        let next = if round % 2 == 0 { &even } else { &all };
        stage.items.set(Rc::clone(next));
    });
}

impl Stage {
    fn new(fonts: Fonts, count: usize) -> Self {
        let runtime = Runtime::new();
        let mut view = View::new(Viewport::new(900, 600, 1.6).unwrap(), &runtime);
        let items = runtime.signal((0..count).collect::<Rc<[usize]>>());
        let tree = view.tree_mut();
        let paper = Color::rgb(250, 249, 246);
        tree.set(tree.root(), Property::Background, paper).unwrap();
        let style = BoxStyle {
            grow: 1.0,
            ..BoxStyle::default()
        };
        let list = tree.add(tree.root(), style).unwrap();
        tree.bind_long_list(list, items.map(Rc::clone), |number| *number, row)
            .unwrap();
        let mut stage = Self {
            view,
            fonts,
            now: Duration::ZERO,
            painter: Painter::new(),
            buffer: vec![0; 1440 * 960 * 4],
            items,
            list,
        };
        stage.view.input(Input::PointerMove { x: 100.0, y: 100.0 });
        assert!(
            stage
                .view
                .next_call(true, &mut Fonts::without_system())
                .is_none()
        );
        stage
    }

    fn scroll(&mut self, by: f32) {
        self.view.input(Input::Scroll(Scroll {
            y: by,
            ..Scroll::default()
        }));
        assert!(
            self.view
                .next_call(true, &mut Fonts::without_system())
                .is_none()
        );
    }

    /// Everything that a window does for a picture. Returns the time without the painter.
    fn frame(&mut self) -> Duration {
        let start = Instant::now();
        self.now += FRAME;
        loop {
            self.view.tree_mut().update();
            if !self.view.arrange(self.now, &mut self.fonts) {
                break;
            }
        }
        let Some(frame) = self.view.frame(self.now, &mut self.fonts) else {
            return start.elapsed();
        };
        let before = start.elapsed();
        self.painter
            .paint(&frame, frame.changed, PixelOrder::Bgra, &mut self.buffer)
            .unwrap();
        before
    }

    fn measure(&mut self, what: &str, rounds: usize, change: impl Fn(&mut Self, usize)) {
        self.view.tree_mut().scroll_to(self.list, 0.3).unwrap();
        self.frame();
        let mut times = Vec::new();
        // The processor needs a moment to reach its full speed.
        for round in 0..rounds + 20 {
            change(self, round);
            let start = Instant::now();
            let before = self.frame();
            if round >= 20 {
                times.push([start.elapsed(), before]);
            }
        }
        let [total, before] = [0, 1].map(|part| {
            let mut times: Vec<_> = times.iter().map(|time| time[part]).collect();
            times.sort_unstable();
            [50, 99].map(|percent| times[(times.len() - 1) * percent / 100].as_secs_f64() * 1e3)
        });
        println!(
            "  {what:12} {:6.3} ms, 99% below {:6.3} ms, of that without the painter {:.3} ms",
            total[0], total[1], before[0]
        );
    }
}

/// As in the example `list`.
fn row(tree: &mut Tree, row: ElementId, number: &Derived<usize>) -> Result<(), TreeError> {
    let number = number.get();
    let style = BoxStyle {
        direction: Direction::Column,
        padding: Insets::symmetric(10.0, 5.0),
        gap: 2.0,
        ..BoxStyle::default()
    };
    tree.set_style(row, style)?;
    let text = |size| TextStyle {
        size,
        color: Color::rgb(60, 58, 54),
        max_lines: Some(1),
        ..TextStyle::default()
    };
    tree.add_label(row, &format!("Harbour {number}"), text(14.0))?;
    if number.is_multiple_of(7) {
        let note = "This one has a second line, so its row is higher than the others.";
        tree.add_label(row, note, text(11.0))?;
    }
    Ok(())
}
