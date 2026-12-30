//! Time from a key to its pixels on the way to the compositor: reading the key, changing the text,
//! shaping it, painting the field and handing the buffer over. The compositor is part of this program
//! and does nothing meanwhile. With the fonts of the system.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench typing
//! ```

#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;

use std::time::{Duration, Instant};

use compositor::{Compositor, EVERYTHING, keymap};
use wadi_ui::{
    App, BoxStyle, Color, Direction, Field, Insets, Length, TextStyle, Theme, Window, WindowOptions,
};

const RUNS: usize = 300;

fn main() {
    println!("a window of 1800x1125 at scale 1.6, with 100 other labels");
    let words = [
        ("empty", String::new()),
        ("20 Latin letters", "Buy some milk today ".to_owned()),
        ("20 Arabic letters", "قائمة التسوق لليوم ".to_owned()),
        (
            "20 Chinese letters",
            "今天的笔记和购物清单还有牛奶面包苹果咖啡".to_owned(),
        ),
        ("1,000 letters", "some milk ".repeat(100)),
        ("16 KiB", "some milk ".repeat(1630)),
    ];
    for (what, text) in words {
        measure(what, &text, false);
    }
    println!("the same with many lines, in an area that scrolls");
    let paragraph = "some milk ".repeat(16);
    let pages = [
        ("empty", String::new()),
        ("1,000 letters", vec![paragraph.as_str(); 6].join("\n")),
        (
            "16 KiB in 100 parts",
            vec![paragraph.as_str(); 101].join("\n"),
        ),
        ("16 KiB in one part", "some milk ".repeat(1630)),
    ];
    for (what, text) in pages {
        measure(what, &text, true);
    }
}

struct Desktop {
    app: App,
    compositor: Compositor,
}

impl Desktop {
    /// Lets both sides work until neither has anything to say.
    fn settle(&mut self) {
        let mut quiet = 0;
        while quiet < 3 {
            self.app.turn(Some(Duration::ZERO)).unwrap();
            quiet = if self.compositor.turn() == 0 {
                quiet + 1
            } else {
                0
            };
        }
    }

    /// The time until the next picture is on its way.
    fn press(&mut self, window: &Window, key: u32) -> Duration {
        self.compositor.desk.key(key, true);
        self.compositor.turn();
        let frames = window.counters().frames;
        let start = Instant::now();
        while window.counters().frames == frames {
            self.app.turn(Some(Duration::ZERO)).unwrap();
        }
        let time = start.elapsed();
        self.compositor.desk.key(key, false);
        self.settle();
        time
    }
}

fn measure(what: &str, text: &str, many_lines: bool) {
    let app = App::new();
    app.reduce_motion(true);
    let (mut compositor, socket) = Compositor::new(EVERYTHING);
    compositor.during(|| app.connect_to(socket)).unwrap();
    let mut desktop = Desktop { app, compositor };
    let options = WindowOptions {
        size: (1800, 1125),
        ..WindowOptions::default()
    };
    let text = desktop.app.signal(text.to_owned());
    let window = desktop.app.open(&options).unwrap();
    window.tree(|tree| {
        let root = tree.root();
        let page = BoxStyle {
            direction: Direction::Column,
            padding: Insets::all(12.0),
            gap: 4.0,
            background: Color::rgb(244, 241, 234),
            ..BoxStyle::default()
        };
        tree.set_style(root, page).unwrap();
        let options = Field {
            many_lines,
            ..Field::default()
        };
        let area = BoxStyle {
            direction: Direction::Column,
            height: Length::Px(if many_lines { 600.0 } else { 40.0 }),
            shrink: 0.0,
            ..BoxStyle::default()
        };
        let area = tree.add(root, area).unwrap();
        tree.set_scrollable(area, many_lines).unwrap();
        let field = Theme::default().field(tree, area, "Text", &text, options);
        let field = field.unwrap();
        let mut style = *tree.style(field).unwrap();
        style.width = Length::Px(400.0);
        tree.set_style(field, style).unwrap();
        for _ in 0..10 {
            let row = BoxStyle {
                gap: 20.0,
                ..BoxStyle::default()
            };
            let row = tree.add(root, row).unwrap();
            for _ in 0..10 {
                tree.add_label(row, "Note 12:34", TextStyle::default())
                    .unwrap();
            }
        }
        tree.focus(Some(field)).unwrap();
        let end = text.with(String::len);
        tree.select(field, end..end).unwrap();
    });
    desktop.settle();
    desktop.compositor.desk.configure(0, 0, 0, &[]);
    desktop.settle();
    desktop.compositor.desk.rescale(0, 192);
    desktop.compositor.desk.type_into(0, &[]);
    desktop.settle();
    // The processor needs a moment to reach its full speed.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(300) {
        desktop.press(&window, keymap::N);
        desktop.press(&window, keymap::BACKSPACE);
    }
    let before = window.counters();
    let mut times = Vec::new();
    for _ in 0..RUNS {
        times.push(desktop.press(&window, keymap::N));
        desktop.press(&window, keymap::BACKSPACE);
    }
    let after = window.counters();
    let runs = 2 * RUNS as u64;
    let shaped = (after.shaped - before.shaped) as f64 / runs as f64;
    let pixels = (after.painted_pixels - before.painted_pixels) / runs;
    times.sort_unstable();
    let at = |percent: usize| times[(times.len() - 1) * percent / 100].as_secs_f64() * 1e6;
    println!(
        "  {what:<20} {:>7.0} us   {:.0} to {:.0}, {shaped} lines shaped, {pixels} pixels",
        at(50),
        at(10),
        at(90)
    );
}
