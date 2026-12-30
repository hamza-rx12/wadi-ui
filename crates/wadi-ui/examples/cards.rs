//! Fifteen slanted pictures that slide, in a window of their own.
//!
//! ```sh
//! cargo run --release --package wadi-ui --features gpu --example cards
//! ```
//!
//! While they move, the GPU draws them. Some seconds after their window is closed it is gone, as the
//! first window shows. Without the feature the processor draws. It looks the same, but a large window is
//! not smooth.

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::time::Duration;

use wadi_ui::{
    Align, App, BoxStyle, Color, Curve, Direction, Image, ImageError, Insets, Justify, Length,
    Motion, Offset, Property, Shadow, TextStyle, Theme, TreeError, Window, WindowOptions,
};

const NIGHT: Color = Color::rgb(24, 26, 34);
const PAPER: Color = Color::rgb(244, 241, 234);
const CARD: (f32, f32) = (190.0, 380.0);
const STEP: f32 = 120.0;
const COUNT: u32 = 15;
const WAY: Duration = Duration::from_secs(4);

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let window = app.open(&WindowOptions {
        title: "Cards".to_owned(),
        size: (420, 150),
        ..WindowOptions::default()
    })?;
    let painter = app.signal(String::new());
    let show = window.tree(|tree| {
        let root = tree.root();
        let style = BoxStyle {
            direction: Direction::Column,
            align: Align::Center,
            justify: Justify::Center,
            gap: 14.0,
            background: PAPER,
            ..BoxStyle::default()
        };
        tree.set_style(root, style)?;
        let label = tree.add_label(root, "", TextStyle::default())?;
        tree.bind(label, Property::Text, painter.map(String::clone))?;
        Theme::default().button(tree, root, "Show the pictures")
    })?;

    let cards: Rc<RefCell<Option<Window>>> = Rc::default();
    let count = app.signal(0);
    {
        // The window with the pictures, if it is open.
        let (app, cards) = (app.clone(), Rc::clone(&cards));
        let click = move || {
            let is_open = cards.borrow().as_ref().is_some_and(Window::is_open);
            if !is_open {
                match open_cards(&app) {
                    Ok(window) => *cards.borrow_mut() = Some(window),
                    Err(error) => eprintln!("no pictures: {error}"),
                }
            }
        };
        window.tree(|tree| tree.on_click(show, click))?;
    }

    // Once per second it says who draws. Other applications have no use for this.
    let known = app.clone();
    app.every(Duration::from_secs(1), move || {
        let frames = cards.borrow().as_ref().map(|window| window.counters());
        let frames = frames.map_or(0, |counters| counters.frames);
        let now = frames - count.get().min(frames);
        count.set(frames);
        let gpu = if has_gpu(&known) { "running" } else { "off" };
        painter.set(format!("GPU {gpu}, {now} pictures in the last second"));
    });
    app.run()?;
    Ok(())
}

#[cfg(feature = "gpu")]
fn has_gpu(app: &App) -> bool {
    app.has_gpu()
}

#[cfg(not(feature = "gpu"))]
fn has_gpu(_: &App) -> bool {
    false
}

fn open_cards(app: &App) -> Result<Window, Box<dyn Error>> {
    // They move from the first moment on.
    #[cfg(feature = "gpu")]
    app.prepare_gpu();
    let window = app.open(&WindowOptions {
        title: "Fifteen pictures".to_owned(),
        size: (900, 560),
        ..WindowOptions::default()
    })?;
    let pictures = (0..COUNT).map(picture).collect::<Result<Vec<_>, _>>()?;
    let is_left = app.signal(false);
    window.tree(|tree| -> Result<(), TreeError> {
        let root = tree.root();
        let style = BoxStyle {
            align: Align::Center,
            background: NIGHT,
            clip: true,
            ..BoxStyle::default()
        };
        tree.set_style(root, style)?;
        let row = BoxStyle {
            padding: Insets::symmetric(40.0, 0.0),
            shrink: 0.0,
            ..BoxStyle::default()
        };
        let row = tree.add(root, row)?;
        for picture in pictures {
            // The pictures are wider, so they cover each other.
            let place = BoxStyle {
                width: Length::Px(STEP),
                shrink: 0.0,
                ..BoxStyle::default()
            };
            let place = tree.add(row, place)?;
            let card = BoxStyle {
                width: Length::Px(CARD.0),
                height: Length::Px(CARD.1),
                shrink: 0.0,
                radius: 14.0,
                shadow: Shadow {
                    blur: 24.0,
                    color: Color::rgba(0, 0, 0, 120),
                    ..Shadow::default()
                },
                ..BoxStyle::default()
            };
            let card = tree.add_image(place, picture, card)?;
            tree.set(card, Property::Rotation, 9.0)?;
        }
        let way = STEP * (COUNT - 7) as f32;
        let offset = move |left: &bool| Offset::new(if *left { -way } else { 0.0 }, 0.0);
        tree.bind(row, Property::Offset, is_left.map(offset))?;
        tree.animate(row, Property::Offset, Motion::over(WAY, Curve::EaseInOut))
    })?;
    is_left.set(true);
    let timer = app.every(WAY, move || is_left.update(|left| *left = !*left));
    window.on_closed(move || timer.stop());
    Ok(window)
}

/// A landscape at one time of the day.
fn picture(number: u32) -> Result<Image, ImageError> {
    const SIZE: (u32, u32) = (285, 570);
    let time = number as f32 / (COUNT - 1) as f32;
    let mix = |a: [f32; 3], b: [f32; 3], part: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * part);
    let sky = mix([250.0, 170.0, 110.0], [40.0, 60.0, 130.0], time);
    let ground = mix([120.0, 70.0, 80.0], [16.0, 24.0, 50.0], time);
    let mut pixels = Vec::with_capacity((SIZE.0 * SIZE.1 * 4) as usize);
    for y in 0..SIZE.1 {
        for x in 0..SIZE.0 {
            let (x, y) = (x as f32 / SIZE.0 as f32, y as f32 / SIZE.1 as f32);
            let mut color = mix(sky, [255.0, 235.0, 205.0], y * 0.8);
            let (dx, dy) = (x - 0.6, (y - 0.2 - time * 0.2) * 2.0);
            if dx * dx + dy * dy < 0.02 {
                color = [255.0, 246.0, 220.0];
            }
            // Three chains of hills, the darkest in front.
            for hill in 1..4 {
                let hill = hill as f32;
                let phase = number as f32 + hill * 2.0;
                let top = 0.4 + hill * 0.13 + (x * 5.0 / hill + phase).sin() * 0.05;
                if y > top {
                    color = mix(color, ground, 0.55);
                }
            }
            pixels.extend(color.map(|part| part as u8));
            pixels.push(255);
        }
    }
    Image::rgba(SIZE.0, SIZE.1, pixels)
}
