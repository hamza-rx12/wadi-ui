//! The window of a notes app, as far as the library can draw it.
//!
//! ```sh
//! cargo run --example notes -- notes.png 1.6
//! ```

use std::error::Error;
use std::fs::File;
use std::io::BufWriter;

use wadi_ui::{
    Align, App, BoxStyle, Color, Direction, Headless, Insets, Length, Role, TextStyle, Tree,
    TreeError, Viewport,
};

const WINDOW: Color = Color::rgb(250, 249, 246);
const SIDE: Color = Color::rgb(238, 235, 228);
const LINE: Color = Color::rgb(214, 209, 198);
const TEXT: Color = Color::rgb(92, 90, 84);
const FAINT: Color = Color::rgb(186, 182, 172);
const ACCENT: Color = Color::rgb(196, 98, 45);

const NOTES: [(&str, &str); 4] = [
    ("قائمة التسوق", "خبز، حليب، تفاح وقهوة"),
    (
        "Weekend trip",
        "Leave on Friday evening, before the traffic starts. Bring the tent, two sleeping bags \
         and the good coffee ☕.\n\nThe hut has no electricity, so charge everything first 🔋.",
    ),
    ("今天的笔记", "学习十个新的汉字，然后去公园散步。"),
    ("Ideas", "Paint the door"),
];

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().unwrap_or_else(|| "notes.png".into());
    let scale = arguments.next().map_or(Ok(1.0), |scale| scale.parse())?;

    let app = App::new();
    let mut ui = Headless::new(&app, Viewport::new(560, 360, scale)?);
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
        shrink: 0.0,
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
    let bold = TextStyle {
        weight: 600,
        ..text(13.0, WINDOW)
    };
    tree.add_label(new_note, "New note", bold)?;

    let list = BoxStyle {
        direction: Direction::Column,
        gap: 6.0,
        ..BoxStyle::default()
    };
    let list = tree.add(side, list)?;
    tree.set_role(list, Role::List)?;
    for (index, (title, content)) in NOTES.into_iter().enumerate() {
        let selected = index == 1;
        let note = BoxStyle {
            direction: Direction::Column,
            padding: Insets::symmetric(12.0, 7.0),
            gap: 2.0,
            border: 1.0,
            border_color: if selected { ACCENT } else { LINE },
            radius: 8.0,
            background: WINDOW,
            ..BoxStyle::default()
        };
        let note = tree.add(list, note)?;
        tree.set_role(note, Role::ListItem)?;
        let one_line = |style| TextStyle {
            max_lines: Some(1),
            ..style
        };
        tree.add_label(note, title, one_line(text(13.0, TEXT)))?;
        tree.add_label(note, content, one_line(text(11.0, FAINT)))?;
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
        padding: Insets::all(28.0),
        gap: 12.0,
        ..BoxStyle::default()
    };
    let page = tree.add(root, page)?;
    tree.set_role(page, Role::Group)?;
    tree.set_name(page, Some("Note"))?;
    let (title, content) = NOTES[1];
    let heading = TextStyle {
        weight: 700,
        ..text(22.0, ACCENT)
    };
    tree.add_label(page, title, heading)?;
    tree.add_label(page, content, text(14.0, TEXT))?;
    Ok(())
}

fn text(size: f32, color: Color) -> TextStyle {
    TextStyle {
        size,
        color,
        ..TextStyle::default()
    }
}
