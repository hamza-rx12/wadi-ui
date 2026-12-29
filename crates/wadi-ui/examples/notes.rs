//! A notes app, as far as the library can show it.
//!
//! ```sh
//! cargo run --example notes                      # a window
//! cargo run --example notes -- notes.png 1.6     # a picture of it
//! ```
//!
//! Everything works with the pointer and with the keyboard: Tab goes from one thing to the next, and
//! Enter and the space bar use it. In the list, the arrow keys open another note, and Delete
//! removes the one that is open. Ctrl+N adds one from everywhere, and its title can be written at
//! once. Ctrl+F looks for a word, and Escape shows all notes again. The menu of the page changes the
//! text or removes the note, and a right click on a note does too. Whoever rests on the button for a
//! new note sees its shortcut. Notes fade and grow when they come, shrink when they go, and the
//! others make room. If there are more than fit, the list scrolls.
//!
//! For the picture it also presses the button for a new note, and prints what that updates and
//! how much of the picture it draws again.

use std::cell::Cell;
use std::error::Error;
use std::fs::File;
use std::io::BufWriter;
use std::rc::Rc;
use std::time::Duration;

use wadi_ui::{
    Align, App, BoxStyle, Button, Color, Cursor, Curve, Derived, Direction, ElementId, Event,
    Field, FocusRing, Headless, Image, Input, Insets, Key, KeyCode, Length, Look, Menu, Modifiers,
    Motion, PopupOptions, Property, Reply, Role, Shortcut, Signal, TextStyle, Tree, TreeError,
    Viewport, Window, WindowOptions,
};

const SIZE: (u32, u32) = (560, 360);

const WINDOW: Color = Color::rgb(250, 249, 246);
const SIDE: Color = Color::rgb(238, 235, 228);
const LINE: Color = Color::rgb(214, 209, 198);
const TEXT: Color = Color::rgb(92, 90, 84);
const FAINT: Color = Color::rgb(186, 182, 172);
const ACCENT: Color = Color::rgb(196, 98, 45);
const HOVER: Color = Color::rgb(245, 243, 238);

/// How a note comes and goes, and how the others make room.
const COME_AND_GO: Motion = Motion::over(Duration::from_millis(180), Curve::EaseOut);
const MAKE_ROOM: Motion = Motion::spring(Duration::from_millis(300), 0.0);

const NOTES: [(&str, &str); 3] = [
    ("قائمة التسوق", "خبز، حليب، تفاح وقهوة"),
    (
        "Weekend trip",
        "Leave on Friday evening, before the traffic starts. Bring the tent, two sleeping bags \
         and the good coffee ☕.\n\nThe hut has no electricity, so charge everything first 🔋.",
    ),
    ("今天的笔记", "学习十个新的汉字，然后去公园散步。"),
];

#[derive(Clone)]
struct Note {
    id: usize,
    /// Somebody can write it, and everything that shows it follows.
    title: Signal<String>,
    content: String,
}

/// Nothing else about a note changes without its signal.
impl PartialEq for Note {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Note {
    fn contains(&self, word: &str) -> bool {
        let is_in = |text: &String| text.to_lowercase().contains(word);
        self.title.with(is_in) || is_in(&self.content)
    }
}

/// The state of the app. A clone is the same state.
#[derive(Clone)]
struct Notes {
    app: App,
    all: Signal<Vec<Note>>,
    /// What somebody looks for.
    search: Signal<String>,
    /// The next title that appears is there to be written.
    is_new: Rc<Cell<bool>>,
    /// The id of the note that is open.
    open: Signal<Option<usize>>,
    /// The id of the next note.
    next: Signal<usize>,
    size: Signal<f64>,
    bold: Signal<bool>,
}

impl Notes {
    fn new(app: &App) -> Self {
        let notes = Self {
            app: app.clone(),
            search: app.signal(String::new()),
            is_new: Rc::default(),
            all: app.signal(Vec::new()),
            open: app.signal(Some(1)),
            next: app.signal(0),
            size: app.signal(14.0),
            bold: app.signal(false),
        };
        for (title, content) in NOTES {
            notes.add(title, content);
        }
        notes
    }

    fn add(&self, title: &str, content: &str) -> usize {
        let id = self.next.get();
        self.next.set(id + 1);
        let (title, content) = (self.app.signal(title.into()), content.into());
        self.all.update(|all| all.push(Note { id, title, content }));
        id
    }

    /// What the button does.
    fn add_and_open(&self) {
        self.search.set(String::new());
        self.is_new.set(true);
        self.open
            .set(Some(self.add("", "Only the title can be written yet.")));
    }

    /// The notes with the word that somebody looks for.
    fn found(&self) -> Derived<Vec<Note>> {
        let (all, search) = (self.all.clone(), self.search.clone());
        self.app.derived(move || {
            let word = search.with(|word| word.trim().to_lowercase());
            let found = |all: &Vec<Note>| {
                let found = all.iter().filter(|note| note.contains(&word));
                found.cloned().collect()
            };
            all.with(found)
        })
    }

    /// If the note is open, the next one opens.
    fn remove(&self, id: usize) {
        let at = self
            .all
            .with(|all| all.iter().position(|note| note.id == id));
        self.all.update(|all| all.retain(|note| note.id != id));
        if self.open.get() == Some(id) {
            let next = |all: &Vec<Note>| all.get(at?).or(all.last()).map(|note| note.id);
            self.open.set(self.all.with(next));
        }
    }

    fn copy(&self, id: usize) {
        let note = self
            .all
            .with(|all| all.iter().find(|note| note.id == id).cloned());
        if let Some(note) = note {
            self.open
                .set(Some(self.add(&note.title.get(), &note.content)));
        }
    }

    /// What somebody can do with a note.
    fn menu(&self, id: usize) -> Menu {
        let mut sizes = Menu::new();
        for (name, size) in [("Small", 12.0), ("Normal", 14.0), ("Large", 20.0)] {
            let signal = self.size.clone();
            sizes = sizes.item(name, move || signal.set(size));
        }
        let (copy, remove) = (self.clone(), self.clone());
        let pages = r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="6" y="5" width="8" height="9" rx="1"/><path d="M4 11H2V2H10V3"/></svg>"#;
        let bin = r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M2 4H14 M6 2H10 M4 6L5 14H11L12 6 M8 6V12"/></svg>"#;
        Menu::new()
            .item_with_icon("Make a copy", Image::svg(pages, TEXT), move || {
                copy.copy(id)
            })
            .submenu("Text size", sizes)
            .separator()
            .item_with_icon("Remove", Image::svg(bin, TEXT), move || remove.remove(id))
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
            window.tree(|tree| build(&app, tree, &notes, Some(&window)))?;
            Ok(app.run()?)
        }
    }
}

/// Everything in the window. Without one, there are no menus.
fn build(
    app: &App,
    tree: &mut Tree,
    notes: &Notes,
    window: Option<&Window>,
) -> Result<(), TreeError> {
    let root = tree.root();
    tree.set(root, Property::Background, WINDOW)?;
    tree.set_focus_ring(Some(FocusRing {
        color: ACCENT,
        ..FocusRing::default()
    }));
    let add = notes.clone();
    let new_note = Shortcut::new(Modifiers::CTRL, 'n');
    tree.on_shortcut(new_note, move || add.add_and_open());
    sidebar(tree, root, notes, window)?;
    let separator = BoxStyle {
        width: Length::Px(1.0),
        background: LINE,
        ..BoxStyle::default()
    };
    tree.add(root, separator)?;
    page(app, tree, root, notes, window)
}

/// Writes a picture without a window.
fn picture(app: &App, notes: &Notes, path: &str, scale: f64) -> Result<(), Box<dyn Error>> {
    let mut ui = Headless::new(app, Viewport::new(SIZE.0, SIZE.1, scale)?);
    // It shows what is there in the end.
    app.reduce_motion(true);
    build(app, ui.tree_mut(), notes, None)?;
    ui.draw()?;

    app.wait_for_images();
    ui.draw()?;

    // The first one is the button for a new note.
    ui.input(Input::Active(true));
    let (code, latin) = (KeyCode::Tab, None);
    ui.input(Input::KeyDown(Key { code, latin }));
    ui.draw()?;
    let button = ui.tree().focused().ok_or("nothing has the focus")?;
    let bounds = ui.bounds(button)?;
    let [x, y] = [bounds.x, bounds.y].map(|start| f64::from(start) + 5.0);
    ui.input(Input::PointerMove { x, y });
    ui.draw()?;
    println!("a new note updates:");
    ui.tree_mut().set_trace(|run| println!("  {run}"));
    ui.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    ui.input(Input::ButtonUp(Button::Primary));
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

fn sidebar(
    tree: &mut Tree,
    parent: ElementId,
    notes: &Notes,
    window: Option<&Window>,
) -> Result<(), TreeError> {
    let side = BoxStyle {
        width: Length::Px(180.0),
        shrink: 0.0,
        direction: Direction::Column,
        // The scrollbar is where the space on the right would be.
        padding: Insets {
            right: 0.0,
            ..Insets::all(12.0)
        },
        gap: 8.0,
        background: SIDE,
        ..BoxStyle::default()
    };
    let side = tree.add(parent, side)?;
    let head = BoxStyle {
        direction: Direction::Column,
        padding: Insets {
            right: 12.0,
            ..Insets::default()
        },
        gap: 8.0,
        shrink: 0.0,
        ..BoxStyle::default()
    };
    let head = tree.add(side, head)?;
    let new_note = look().button(tree, head, "New note")?;
    let plus = r#"<svg viewBox="0 0 16 16"><path d="M7 2H9V7H14V9H9V14H7V9H2V7H7Z"/></svg>"#;
    let icon = tree.add_image(
        new_note,
        Image::svg(plus, look().on_accent),
        BoxStyle {
            width: Length::Px(16.0),
            height: Length::Px(16.0),
            ..Default::default()
        },
    )?;
    tree.move_to(icon, new_note, 0)?;
    tree.set(new_note, Property::Gap, 5.0)?;
    let add = notes.clone();
    tree.on_click(new_note, move || add.add_and_open())?;
    let options = Field {
        placeholder: "Search".into(),
        ..Field::default()
    };
    let search = look().field(tree, head, "Search", &notes.search, options)?;
    let word = notes.search.clone();
    tree.on_event(search, move |event| match event {
        Event::KeyDown(press) if press.key.code == KeyCode::Escape => {
            word.set(String::new());
            Reply::Stop
        }
        _ => Reply::Pass,
    })?;
    if let Some(window) = window {
        look().tooltip(tree, window, new_note, "Ctrl+N")?;
        look().tooltip(tree, window, search, "Ctrl+F")?;
        let window = window.clone();
        tree.on_shortcut(Shortcut::new(Modifiers::CTRL, 'f'), move || {
            // It is there as long as the window is.
            let _ = window.tree(|tree| tree.focus(Some(search)));
        });
    }

    // It takes the rest of the window, and scrolls if the notes do not fit.
    let area = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let area = tree.add(side, area)?;
    let list = BoxStyle {
        grow: 1.0,
        gap: 6.0,
        ..BoxStyle::default()
    };
    let list = tree.add(area, list)?;
    tree.set_role(list, Role::List)?;
    let found = notes.found();
    let shown = found.clone();
    let (these, window) = (notes.clone(), window.cloned());
    tree.bind_long_list(
        list,
        move || shown.get(),
        |note| note.id,
        move |tree, row, note| entry(tree, row, note, &these, window.as_ref()),
    )?;
    tree.choose_with_keys(list, move || found.get(), |note| note.id, &notes.open)?;
    let these = notes.clone();
    tree.on_event(list, move |event| match event {
        Event::KeyDown(press) if press.key.code == KeyCode::Delete => {
            these.open.get().iter().for_each(|id| these.remove(*id));
            Reply::Stop
        }
        _ => Reply::Pass,
    })?;
    look().scrollbar(tree, area, list).map(drop)
}

fn look() -> Look {
    Look {
        accent: ACCENT,
        on_accent: WINDOW,
        track: FAINT,
        surface: WINDOW,
        on_surface: TEXT,
        ..Look::default()
    }
}

/// One note in the sidebar.
fn entry(
    tree: &mut Tree,
    row: ElementId,
    note: &Derived<Note>,
    notes: &Notes,
    window: Option<&Window>,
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
    tree.set_cursor(row, Some(Cursor::Pointer))?;
    let (id, title) = note.with(|note| (note.id, note.title.clone()));
    // Not to the side, because the list cuts off what does not fit.
    tree.enter_from(row, Property::Opacity, 0.0, COME_AND_GO)?;
    tree.enter_from(row, Property::Scale, 0.9, COME_AND_GO)?;
    tree.leave_to(row, Property::Opacity, 0.0, COME_AND_GO)?;
    tree.leave_to(row, Property::Scale, 0.9, COME_AND_GO)?;
    tree.animate_place(row, MAKE_ROOM)?;
    let open = notes.open.clone();
    tree.bind(row, Property::BorderColor, move || {
        if open.get() == Some(id) { ACCENT } else { LINE }
    })?;
    let states = tree.states(row)?;
    let background = states.map(|states| if states.hovered { HOVER } else { WINDOW });
    tree.bind(row, Property::Background, background)?;
    let open = notes.open.clone();
    tree.on_click(row, move || open.set(Some(id)))?;
    let (notes, window) = (notes.clone(), window.cloned());
    tree.on_event(row, move |event| match event {
        Event::Press(Button::Secondary, at) => {
            let options = PopupOptions {
                point: Some((at.x, at.y)),
                ..PopupOptions::beside(row)
            };
            show_menu(&notes, id, window.as_ref(), options);
            Reply::Stop
        }
        _ => Reply::Pass,
    })?;
    let one_line = |style| TextStyle {
        max_lines: Some(1),
        ..style
    };
    let label = tree.add_label(row, "", one_line(text(13.0, TEXT)))?;
    tree.bind(label, Property::Text, move || match title.get() {
        title if title.is_empty() => "New note".to_owned(),
        title => title,
    })?;
    let content = tree.add_label(row, "", one_line(text(11.0, FAINT)))?;
    tree.bind(
        content,
        Property::Text,
        note.map(|note| note.content.clone()),
    )
}

fn show_menu(notes: &Notes, id: usize, window: Option<&Window>, options: PopupOptions) {
    let opened = window.map(|window| look().open_menu(window, options, notes.menu(id)));
    if let Some(Err(error)) = opened {
        eprintln!("no menu: {error}");
    }
}

/// The note that is open.
fn page(
    app: &App,
    tree: &mut Tree,
    parent: ElementId,
    notes: &Notes,
    window: Option<&Window>,
) -> Result<(), TreeError> {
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
        all.with(|all| all.iter().find(|note| Some(note.id) == id).cloned())
    });
    let head = BoxStyle {
        align: Align::Center,
        gap: 12.0,
        shrink: 0.0,
        ..BoxStyle::default()
    };
    let head = tree.add(page, head)?;
    // Each note has a field of its own, so nothing of one can be undone in another.
    let place = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let place = tree.add(head, place)?;
    let shown = note.clone();
    let is_new = Rc::clone(&notes.is_new);
    tree.bind_list(
        place,
        move || shown.get().into_iter().collect(),
        |note| note.id,
        move |tree, row, note| {
            tree.set(row, Property::Grow, 1.0)?;
            let title = note.with(|note| note.title.clone());
            heading(tree, row, &title, is_new.replace(false))
        },
    )?;
    let more = look().button(tree, head, "More")?;
    let exists = note.clone();
    tree.bind(more, Property::Disabled, move || {
        exists.with(Option::is_none)
    })?;
    let (these, window) = (notes.clone(), window.cloned());
    tree.on_click(more, move || {
        let options = PopupOptions {
            align: Align::End,
            gap: 4,
            ..PopupOptions::beside(more)
        };
        if let Some(id) = these.open.get() {
            show_menu(&these, id, window.as_ref(), options);
        }
    })?;
    let content = tree.add_label(page, "", text(14.0, TEXT))?;
    let shown = |note: &Option<Note>| note.as_ref().map(|note| note.content.clone());
    let shown = note.map(move |note| shown(note).unwrap_or_default());
    tree.bind(content, Property::Text, shown)?;
    let size = notes.size.map(|size| *size as f32);
    tree.bind(content, Property::FontSize, size)?;
    let weight = notes.bold.map(|bold| if *bold { 700 } else { 400 });
    tree.bind(content, Property::FontWeight, weight)?;

    // The rest of the page, so that the settings are at the bottom.
    let space = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    tree.add(page, space)?;
    let settings = BoxStyle {
        align: Align::Center,
        gap: 10.0,
        ..BoxStyle::default()
    };
    let settings = tree.add(page, settings)?;
    tree.add_label(settings, "Size", text(12.0, TEXT))?;
    look().slider(tree, settings, "Size", &notes.size, 10.0..=24.0)?;
    tree.add_label(settings, "Bold", text(12.0, TEXT))?;
    look().switch(tree, settings, "Bold", &notes.bold)?;
    Ok(())
}

/// The title of a note. It looks like a heading until somebody writes.
fn heading(
    tree: &mut Tree,
    parent: ElementId,
    title: &Signal<String>,
    is_new: bool,
) -> Result<(), TreeError> {
    let style = TextStyle {
        weight: 700,
        ..text(22.0, ACCENT)
    };
    let options = Field {
        placeholder: "Title".into(),
        placeholder_color: FAINT,
        selection_color: Color { a: 70, ..ACCENT },
        ..Field::default()
    };
    let field = tree.add_field(parent, title, style, options)?;
    tree.set_name(field, Some("Title"))?;
    tree.set(field, Property::Grow, 1.0)?;
    if is_new {
        tree.focus(Some(field))?;
    }
    Ok(())
}

fn text(size: f32, color: Color) -> TextStyle {
    TextStyle {
        size,
        color,
        ..TextStyle::default()
    }
}
