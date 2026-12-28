//! A window that counts the seconds, and draws nothing but the number.
//!
//! ```sh
//! cargo run --example counter
//! ```
//!
//! With `--still` it does not count, to see that it needs nothing at rest.

use std::error::Error;
use std::time::Duration;

use wadi_ui::{
    Align, App, BoxStyle, Color, Direction, Justify, Property, TextStyle, WindowOptions,
};

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let window = app.open(&WindowOptions {
        title: "Counter".to_owned(),
        app_id: "wadi-ui.counter".to_owned(),
        size: (320, 200),
        min_size: Some((160, 100)),
        ..WindowOptions::default()
    })?;
    let seconds = app.signal(0_u64);
    window.tree(|tree| {
        let root = tree.root();
        let page = BoxStyle {
            direction: Direction::Column,
            align: Align::Center,
            justify: Justify::Center,
            gap: 4.0,
            background: Color::rgb(250, 249, 246),
            ..BoxStyle::default()
        };
        tree.set_style(root, page)?;
        let large = TextStyle {
            size: 48.0,
            weight: 700,
            color: Color::rgb(196, 98, 45),
            ..TextStyle::default()
        };
        let number = tree.add_label(root, "", large)?;
        tree.bind(number, Property::Text, seconds.map(u64::to_string))?;
        let small = TextStyle {
            color: Color::rgb(92, 90, 84),
            ..TextStyle::default()
        };
        tree.add_label(root, "seconds", small)
    })?;
    if std::env::args().nth(1).as_deref() != Some("--still") {
        app.every(Duration::from_secs(1), move || seconds.update(|n| *n += 1));
    }
    app.run()?;
    println!("{} wakeups, {:?}", app.wakeups(), window.counters());
    Ok(())
}
