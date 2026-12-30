//! A window that counts the seconds, and draws nothing but the number.
//!
//! ```sh
//! cargo run --example counter
//! ```
//!
//! With `--still` it does not count, to see that it needs nothing at rest.

use std::error::Error;
use std::time::Duration;

use wadi_ui::{Align, App, Color, Justify, Look, Theme, WindowOptions};

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let window = app.open(&WindowOptions {
        app_id: "wadi-ui.counter".to_owned(),
        min_size: Some((160, 100)),
        ..WindowOptions::new("Counter", (320, 200))
    })?;
    let seconds = app.signal(0_u64);
    let theme = Theme::new(Look {
        accent: Color::rgb(196, 98, 45),
        on_surface: Color::rgb(92, 90, 84),
        surface: Color::rgb(250, 249, 246),
        ..Look::default()
    });
    window.build(&theme, |ui| {
        let page = ui.column().grow(1).gap(4);
        page.align(Align::Center)
            .justify(Justify::Center)
            .children(|ui| {
                let number = ui.label(seconds.map(u64::to_string));
                number.font_size(48).font_weight(700).color(Look::accent);
                ui.label("seconds").font_size(16);
            });
    })?;
    if std::env::args().nth(1).as_deref() != Some("--still") {
        app.every(Duration::from_secs(1), move || seconds.update(|n| *n += 1));
    }
    app.run()?;
    println!("{} wakeups, {:?}", app.wakeups(), window.counters());
    Ok(())
}
