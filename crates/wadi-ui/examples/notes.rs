//! The window of a notes app, as far as the library can draw it.
//!
//! ```sh
//! cargo run --example notes -- notes.png 1.6
//! ```

use std::error::Error;
use std::fs::File;
use std::io::BufWriter;

use wadi_ui::{
    Align, BoxStyle, Color, Direction, ElementId, Headless, Insets, Length, Role, Tree, TreeError,
    Viewport,
};

const WINDOW: Color = Color::rgb(250, 249, 246);
const SIDE: Color = Color::rgb(238, 235, 228);
const LINE: Color = Color::rgb(214, 209, 198);
const TEXT: Color = Color::rgb(92, 90, 84);
const FAINT: Color = Color::rgb(186, 182, 172);
const ACCENT: Color = Color::rgb(196, 98, 45);

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().unwrap_or_else(|| "notes.png".into());
    let scale = arguments.next().map_or(Ok(1.0), |scale| scale.parse())?;

    let mut ui = Headless::new(Viewport::new(560, 360, scale)?);
    build(ui.tree_mut())?;
    ui.draw()?;

    let picture = ui.picture();
    let file = BufWriter::new(File::create(&path)?);
    let mut encoder = png::Encoder::new(file, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(picture.pixels)?;
    println!("{path}: {}x{} pixels", picture.width, picture.height);
    println!("{} elements, {:?}", ui.tree().len(), ui.counters());
    Ok(())
}

fn build(tree: &mut Tree) -> Result<(), TreeError> {
    let root = tree.root();
    let window = BoxStyle {
        background: WINDOW,
        ..BoxStyle::default()
    };
    tree.set_style(root, window)?;

    let side = BoxStyle {
        width: Length::Px(180.0),
        direction: Direction::Column,
        padding: Insets::all(12.0),
        gap: 8.0,
        background: SIDE,
        ..BoxStyle::default()
    };
    let side = tree.add(root, side)?;
    let new_note = BoxStyle {
        height: Length::Px(30.0),
        align: Align::Center,
        padding: Insets::symmetric(12.0, 0.0),
        radius: 8.0,
        background: ACCENT,
        ..BoxStyle::default()
    };
    let new_note = tree.add(side, new_note)?;
    tree.set_role(new_note, Role::Button)?;
    tree.set_name(new_note, Some("New note"))?;
    line(tree, new_note, 60.0, WINDOW)?;

    let list = BoxStyle {
        direction: Direction::Column,
        gap: 6.0,
        ..BoxStyle::default()
    };
    let list = tree.add(side, list)?;
    tree.set_role(list, Role::List)?;
    for (index, width) in [96.0, 72.0, 110.0, 64.0].into_iter().enumerate() {
        let selected = index == 1;
        let note = BoxStyle {
            direction: Direction::Column,
            padding: Insets::symmetric(12.0, 9.0),
            gap: 6.0,
            border: 1.0,
            border_color: if selected { ACCENT } else { LINE },
            radius: 8.0,
            background: WINDOW,
            ..BoxStyle::default()
        };
        let note = tree.add(list, note)?;
        tree.set_role(note, Role::ListItem)?;
        line(tree, note, width, TEXT)?;
        line(tree, note, width * 0.6, FAINT)?;
    }

    let separator = BoxStyle {
        width: Length::Px(1.0),
        background: LINE,
        ..BoxStyle::default()
    };
    tree.add(root, separator)?;

    let page = BoxStyle {
        grow: 1.0,
        direction: Direction::Column,
        align: Align::Start,
        padding: Insets::all(28.0),
        gap: 12.0,
        ..BoxStyle::default()
    };
    let page = tree.add(root, page)?;
    tree.set_role(page, Role::Group)?;
    tree.set_name(page, Some("Note"))?;
    line(tree, page, 150.0, ACCENT)?;
    for width in [310.0, 290.0, 304.0, 180.0] {
        line(tree, page, width, FAINT)?;
    }
    Ok(())
}

/// Stands for a line of text until there is text.
fn line(tree: &mut Tree, parent: ElementId, width: f32, color: Color) -> Result<(), TreeError> {
    let style = BoxStyle {
        width: Length::Px(width),
        height: Length::Px(8.0),
        radius: 4.0,
        background: color,
        ..BoxStyle::default()
    };
    tree.add(parent, style)?;
    Ok(())
}
