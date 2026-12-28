//! A notes app, as far as the library can show it.
//!
//! ```sh
//! cargo run --example notes                      # a window
//! cargo run --example notes -- notes.png 1.6     # a picture of it
//! ```
//!
//! For the picture it also adds a note, as a button will do later, and prints what that updates
//! and how much of the picture it draws again.

use std::error::Error;
use std::fs::File;
use std::io::BufWriter;

use wadi_ui::{
    Align, App, BoxStyle, Color, Derived, Direction, ElementId, Headless, Insets, Length, Property,
    Role, Signal, TextStyle, Tree, TreeError, Viewport, WindowOptions,
};

const SIZE: (u32, u32) = (560, 360);

const WINDOW: Color = Color::rgb(250, 249, 246);
const SIDE: Color = Color::rgb(238, 235, 228);
const LINE: Color = Color::rgb(214, 209, 198);
const TEXT: Color = Color::rgb(92, 90, 84);
const FAINT: Color = Color::rgb(186, 182, 172);
const ACCENT: Color = Color::rgb(196, 98, 45);

const NOTES: [(&str, &str); 3] = [
    ("قائمة التسوق", "خبز، حليب، تفاح وقهوة"),
    (
        "Weekend trip",
        "Leave on Friday evening, before the traffic starts. Bring the tent, two sleeping bags \
         and the good coffee ☕.\n\nThe hut has no electricity, so charge everything first 🔋.",
    ),
    ("今天的笔记", "学习十个新的汉字，然后去公园散步。"),
];

#[derive(Clone, PartialEq)]
struct Note {
    id: usize,
    title: String,
    content: String,
}

/// The state of the app. A clone is the same state.
#[derive(Clone)]
struct Notes {
    all: Signal<Vec<Note>>,
    /// The id of the note that is open.
    open: Signal<usize>,
}

impl Notes {
    fn new(app: &App) -> Self {
        let notes = Self {
            all: app.signal(Vec::new()),
            open: app.signal(1),
        };
        for (title, content) in NOTES {
            notes.add(title, content);
        }
        notes
    }

    fn add(&self, title: &str, content: &str) -> usize {
        let id = self.all.with(Vec::len);
        let (title, content) = (title.into(), content.into());
        self.all.update(|all| all.push(Note { id, title, content }));
        id
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let app = App::new();
    let notes = Notes::new(&app);
    match arguments.next() {
        Some(path) => {
            let scale = arguments.next().map_or(Ok(1.0), |scale| scale.parse())?;
            picture(&app, &notes, &path, scale)
        }
        None => {
            let window = app.open(&WindowOptions {
                title: "Notes".to_owned(),
                app_id: "wadi-ui.notes".to_owned(),
                size: SIZE,
                min_size: Some((360, 240)),
                ..WindowOptions::default()
            })?;
            window.tree(|tree| build(&app, tree, &notes))?;
            Ok(app.run()?)
        }
    }
}

/// Everything in the window.
fn build(app: &App, tree: &mut Tree, notes: &Notes) -> Result<(), TreeError> {
    let root = tree.root();
    let window = BoxStyle {
        background: WINDOW,
        ..BoxStyle::default()
    };
    tree.set_style(root, window)?;
    sidebar(tree, root, notes)?;
    let separator = BoxStyle {
        width: Length::Px(1.0),
        background: LINE,
        ..BoxStyle::default()
    };
    tree.add(root, separator)?;
    page(app, tree, root, notes)
}

/// Writes a picture without a window.
fn picture(app: &App, notes: &Notes, path: &str, scale: f64) -> Result<(), Box<dyn Error>> {
    let mut ui = Headless::new(app, Viewport::new(SIZE.0, SIZE.1, scale)?);
    build(app, ui.tree_mut(), notes)?;
    ui.draw()?;

    // What the button will do as soon as there is a pointer.
    println!("a new note updates:");
    ui.tree_mut().set_trace(|run| println!("  {run}"));
    notes.open.set(notes.add("Ideas", "Paint the door"));
    let before = ui.counters().painted_pixels;
    ui.draw()?;
    let drawn = ui.counters().painted_pixels - before;
    for error in ui.tree_mut().take_errors() {
        eprintln!("{error}");
    }

    let picture = ui.picture();
    let file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(file, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(picture.pixels)?;
    let all = u64::from(picture.width) * u64::from(picture.height);
    println!("it draws {}% of the picture again", drawn * 100 / all);
    println!("{path}: {}x{} pixels", picture.width, picture.height);
    println!("{} elements, {:?}", ui.tree().len(), ui.counters());
    Ok(())
}

fn sidebar(tree: &mut Tree, parent: ElementId, notes: &Notes) -> Result<(), TreeError> {
    let side = BoxStyle {
        width: Length::Px(180.0),
        shrink: 0.0,
        direction: Direction::Column,
        padding: Insets::all(12.0),
        gap: 8.0,
        background: SIDE,
        ..BoxStyle::default()
    };
    let side = tree.add(parent, side)?;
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

    // It takes the rest of the window and hides the notes that do not fit.
    let list = BoxStyle {
        grow: 1.0,
        clip: true,
        direction: Direction::Column,
        gap: 6.0,
        ..BoxStyle::default()
    };
    let list = tree.add(side, list)?;
    tree.set_role(list, Role::List)?;
    let open = notes.open.clone();
    tree.bind_list(
        list,
        notes.all.map(Vec::clone),
        |note| note.id,
        move |tree, row, note| entry(tree, row, note, &open),
    )
}

/// One note in the sidebar.
fn entry(
    tree: &mut Tree,
    row: ElementId,
    note: &Derived<Note>,
    open: &Signal<usize>,
) -> Result<(), TreeError> {
    let style = BoxStyle {
        direction: Direction::Column,
        padding: Insets::symmetric(12.0, 7.0),
        gap: 2.0,
        border: 1.0,
        radius: 8.0,
        background: WINDOW,
        ..BoxStyle::default()
    };
    tree.set_style(row, style)?;
    tree.set_role(row, Role::ListItem)?;
    let (open, id) = (open.clone(), note.map(|note| note.id));
    tree.bind(row, Property::BorderColor, move || {
        if open.get() == id() { ACCENT } else { LINE }
    })?;
    let one_line = |style| TextStyle {
        max_lines: Some(1),
        ..style
    };
    let title = tree.add_label(row, "", one_line(text(13.0, TEXT)))?;
    tree.bind(title, Property::Text, note.map(|note| note.title.clone()))?;
    let content = tree.add_label(row, "", one_line(text(11.0, FAINT)))?;
    tree.bind(
        content,
        Property::Text,
        note.map(|note| note.content.clone()),
    )
}

/// The note that is open.
fn page(app: &App, tree: &mut Tree, parent: ElementId, notes: &Notes) -> Result<(), TreeError> {
    let page = BoxStyle {
        grow: 1.0,
        direction: Direction::Column,
        padding: Insets::all(28.0),
        gap: 12.0,
        ..BoxStyle::default()
    };
    let page = tree.add(parent, page)?;
    tree.set_role(page, Role::Group)?;
    tree.set_name(page, Some("Note"))?;
    let (all, open) = (notes.all.clone(), notes.open.clone());
    let note = app.derived(move || {
        let id = open.get();
        all.with(|all| all.iter().find(|note| note.id == id).cloned())
    });
    let part = |part: fn(&Note) -> &String| {
        note.map(move |note| note.as_ref().map(part).cloned().unwrap_or_default())
    };
    let heading = TextStyle {
        weight: 700,
        ..text(22.0, ACCENT)
    };
    let title = tree.add_label(page, "", heading)?;
    tree.bind(title, Property::Text, part(|note| &note.title))?;
    let content = tree.add_label(page, "", text(14.0, TEXT))?;
    tree.bind(content, Property::Text, part(|note| &note.content))
}

fn text(size: f32, color: Color) -> TextStyle {
    TextStyle {
        size,
        color,
        ..TextStyle::default()
    }
}
