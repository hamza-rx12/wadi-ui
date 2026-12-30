//! Time and allocations to build 200 rows by hand with [`Tree`], and with [`Ui`]. Both make the same. The
//! last number is the time until the first picture is there.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench build
//! ```

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::hint::black_box;
use std::time::{Duration, Instant};

use wadi_ui::{
    App, BoxStyle, Color, Direction, ElementId, Headless, Insets, Look, Property, Signal,
    TextStyle, Theme, Tree, TreeError, Ui, Viewport,
};

const ROWS: usize = 200;
const RUNS: usize = 300;

fn by_hand(tree: &mut Tree, theme: &Theme, name: &Signal<String>) -> Result<(), TreeError> {
    let root = tree.root();
    for number in 0..ROWS {
        let style = BoxStyle {
            direction: Direction::Column,
            padding: Insets::symmetric(12.0, 7.0),
            gap: 2.0,
            border: 1.0,
            radius: 8.0,
            background: Color::rgb(250, 249, 246),
            ..BoxStyle::default()
        };
        let row = tree.add(root, style)?;
        theme.bind(tree, row, Property::BorderColor, |look| look.track)?;
        tree.on_click(row, name.setter(number.to_string()))?;
        let text = |theme: &Theme, size| {
            theme.with(|look| TextStyle {
                size,
                weight: 400,
                max_lines: Some(1),
                ..look.text.clone()
            })
        };
        let title = tree.add_label(row, "", text(theme, 13.0))?;
        theme.bind(tree, title, Property::TextColor, |look| look.on_surface)?;
        tree.bind(title, Property::Text, name.map(String::clone))?;
        let more = tree.add_label(row, "Something else", text(theme, 11.0))?;
        theme.bind(tree, more, Property::TextColor, |look| look.track)?;
    }
    Ok(())
}

fn with_ui(ui: &mut Ui<'_>, name: &Signal<String>) {
    for number in 0..ROWS {
        ui.column()
            .padding((12, 7))
            .gap(2)
            .border(1)
            .radius(8)
            .background(Color::rgb(250, 249, 246))
            .border_color(Look::track)
            .on_click(name.setter(number.to_string()))
            .children(|ui| {
                ui.label(name).font_size(13).max_lines(1);
                ui.label("Something else")
                    .font_size(11)
                    .max_lines(1)
                    .color(Look::track);
            });
    }
}

fn main() {
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let name = app.signal("Milk".to_owned());
    let looks = [
        ("a fixed look", Theme::default()),
        (
            "a look that can change",
            Theme::following(&app.signal(Look::light())),
        ),
    ];
    for (what, theme) in looks {
        println!("{ROWS} rows with 3 elements, {what}");
        let mut times = [Vec::new(), Vec::new()];
        let mut pictures = [Vec::new(), Vec::new()];
        let mut counts = [0; 2];
        for _ in 0..RUNS {
            for way in 0..2 {
                let mut page = Headless::new(&app, Viewport::new(600, 400, 1.0).unwrap());
                let tree = page.tree_mut();
                let root: ElementId = tree.root();
                let before = allocations::allocations();
                let start = Instant::now();
                match way {
                    0 => by_hand(tree, &theme, &name).unwrap(),
                    _ => Ui::build(tree, root, &theme, |ui| with_ui(ui, &name)).unwrap(),
                }
                times[way].push(start.elapsed());
                counts[way] = allocations::allocations() - before;
                black_box(page.draw().unwrap());
                pictures[way].push(start.elapsed());
            }
        }
        for (way, name) in ["by hand", "with Ui"].iter().enumerate() {
            let middle = |times: &mut Vec<Duration>| {
                times.sort_unstable();
                times[RUNS / 2].as_secs_f64() * 1e6
            };
            let (time, picture) = (middle(&mut times[way]), middle(&mut pictures[way]));
            let count = counts[way];
            println!(
                "  {name:10} {time:8.1} us, {count} allocations, picture after {picture:8.1} us"
            );
        }
    }
}
