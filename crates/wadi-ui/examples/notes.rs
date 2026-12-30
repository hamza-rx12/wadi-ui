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
//! once. Ctrl+F looks for a word, and Escape shows all notes again. Files can be dragged from a file
//! manager onto the page or pasted into it, and from there into other applications. Delete takes
//! them away again. Selected text can be dragged too. The menu of the page changes the
//! text or removes the note, and a right click on a note does too. A dialog asks before a note is
//! gone. The colours follow the desktop, and where that draws no title bar, the app does. Whoever
//! rests on the button for a new note sees its shortcut. Notes fade and grow when they come, shrink
//! when they go, and the others make room. If there are more than fit, the list scrolls.
//!
//! For the picture it also presses the button for a new note, and prints what that updates and
//! how much of the picture it draws again.

use std::cell::Cell;
use std::error::Error;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use wadi_ui::{
    Align, App, Button, Color, Content, Cursor, Curve, Derived, Direction, Element, Event, Field,
    Headless, Image, Input, Insets, Justify, Key, KeyCode, Kinds, Look, Menu, Modifiers, Motion,
    PopupOptions, Property, Reply, Role, Setting, Shortcut, Signal, States, TextStyle, Theme, Ui,
    Viewport, Window, WindowOptions, clone,
};

const SIZE: (u32, u32) = (560, 360);

fn light() -> Look {
    Look {
        accent: Color::rgb(196, 98, 45),
        on_accent: Color::rgb(250, 249, 246),
        track: Color::rgb(186, 182, 172),
        surface: Color::rgb(250, 249, 246),
        on_surface: Color::rgb(92, 90, 84),
        ..Look::light()
    }
}

fn dark() -> Look {
    Look {
        accent: Color::rgb(204, 106, 52),
        on_accent: Color::rgb(255, 252, 247),
        track: Color::rgb(112, 107, 98),
        surface: Color::rgb(43, 41, 38),
        on_surface: Color::rgb(222, 217, 207),
        ..Look::dark()
    }
}

/// The text over a surface, but so weak that it is only a shade of it.
fn shade(look: &Look, a: u8) -> Color {
    Color {
        a,
        ..look.on_surface
    }
}

/// The lines between things and around them.
fn line(look: &Look) -> Color {
    shade(look, 50)
}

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

#[derive(Clone, PartialEq)]
struct Note {
    id: usize,
    /// Somebody can write both, and everything that shows them follows.
    title: Signal<String>,
    content: Signal<String>,
    files: Signal<Vec<PathBuf>>,
}

impl Note {
    fn contains(&self, word: &str) -> bool {
        let is_in = |text: &String| text.to_lowercase().contains(word);
        self.title.with(is_in) || self.content.with(is_in)
    }

    /// Each file is there once.
    fn add_files(&self, paths: &[PathBuf]) {
        self.files.update(|files| {
            for path in paths {
                if !files.contains(path) {
                    files.push(path.clone());
                }
            }
        });
    }
}

/// The state of the app. A clone is the same state.
#[derive(Clone)]
struct Notes {
    app: App,
    theme: Theme,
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
    fn new(app: &App, theme: Theme) -> Self {
        let notes = Self {
            app: app.clone(),
            theme,
            search: app.signal(String::new()),
            is_new: Rc::default(),
            all: app.signal(Vec::new()),
            open: app.signal(Some(1)),
            next: app.signal(0),
            size: app.signal(14.0),
            bold: app.signal(false),
        };
        for (title, content) in NOTES {
            notes.add(title, content, &[]);
        }
        notes
    }

    fn add(&self, title: &str, content: &str, files: &[PathBuf]) -> usize {
        let id = self.next.get();
        self.next.set(id + 1);
        let note = Note {
            id,
            title: self.app.signal(title.into()),
            content: self.app.signal(content.into()),
            files: self.app.signal(files.to_vec()),
        };
        self.all.update(|all| all.push(note));
        id
    }

    /// What the button does.
    fn add_and_open(&self) {
        self.search.set(String::new());
        self.is_new.set(true);
        self.open.set(Some(self.add("", "", &[])));
    }

    /// The notes with the word that somebody looks for.
    fn found(&self) -> Derived<Vec<Note>> {
        let (all, search) = (self.all.clone(), self.search.clone());
        self.app.derived(move || {
            let word = search.with(|word| word.trim().to_lowercase());
            let found = |all: &Vec<Note>| {
                let is_right = |note: &&Note| word.is_empty() || note.contains(&word);
                let found = all.iter().filter(is_right);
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
            let (title, content) = (note.title.get(), note.content.get());
            let copy = self.add(&title, &content, &note.files.get());
            self.open.set(Some(copy));
        }
    }

    /// Asks in a dialog before a note is gone.
    fn ask_to_remove(&self, id: usize, window: Option<&Window>) {
        let find = |all: &Vec<Note>| all.iter().find(|note| note.id == id).cloned();
        let (Some(note), Some(window)) = (self.all.with(find), window) else {
            return self.remove(id);
        };
        if let Err(error) = self.question(&note, window) {
            eprintln!("no dialog: {error}");
        }
    }

    fn question(&self, note: &Note, window: &Window) -> Result<(), Box<dyn Error>> {
        let size = (300, 140);
        let dialog = window.open_dialog(&WindowOptions {
            app_id: "wadi-ui.notes".to_owned(),
            min_size: Some(size),
            max_size: Some(size),
            ..WindowOptions::new("Remove a note", size)
        })?;
        let question = match note.title.get() {
            title if title.is_empty() => "Remove this note?".to_owned(),
            title => format!("Remove \u{201c}{title}\u{201d}?"),
        };
        let (notes, id) = (self.clone(), note.id);
        dialog.build(&self.theme, |ui| {
            let page = ui.column().grow(1).padding(20);
            page.justify(Justify::SpaceBetween).children(|ui| {
                ui.label(question).font_size(14);
                ui.row().justify(Justify::End).gap(8).children(|ui| {
                    ui.button("Keep")
                        .on_click(clone!(dialog => move || dialog.close()))
                        .focus();
                    ui.button("Remove").on_click(clone!(dialog => move || {
                        dialog.close();
                        notes.remove(id);
                    }));
                });
            });
            let escape = Shortcut {
                modifiers: Modifiers::NONE,
                key: KeyCode::Escape,
            };
            ui.shortcut(escape, clone!(dialog => move || dialog.close()));
        })?;
        Ok(())
    }

    /// What somebody can do with a note.
    fn menu(&self, id: usize, window: &Window) -> Menu {
        let mut sizes = Menu::new();
        for (name, size) in [("Small", 12.0), ("Normal", 14.0), ("Large", 20.0)] {
            sizes = sizes.item(name, self.size.setter(size));
        }
        let (copy, remove, window) = (self.clone(), self.clone(), window.clone());
        let pages = r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="6" y="5" width="8" height="9" rx="1"/><path d="M4 11H2V2H10V3"/></svg>"#;
        let bin = r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M2 4H14 M6 2H10 M4 6L5 14H11L12 6 M8 6V12"/></svg>"#;
        let text = self.theme.with(Look::on_surface);
        Menu::new()
            .item_with_icon("Make a copy", Image::svg(pages, text), move || {
                copy.copy(id)
            })
            .submenu("Text size", sizes)
            .separator()
            .item_with_icon("Remove", Image::svg(bin, text), move || {
                remove.ask_to_remove(id, Some(&window));
            })
    }

    fn show_menu(&self, id: usize, window: Option<&Window>, options: PopupOptions) {
        let open = |window| self.theme.open_menu(window, options, self.menu(id, window));
        if let Some(Err(error)) = window.map(open) {
            eprintln!("no menu: {error}");
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let app = App::new();
    let notes = Notes::new(&app, Theme::light_or_dark(&app, light(), dark()));
    match arguments.next() {
        Some(path) => {
            let scale = arguments.next().map_or(Ok(1.0), |scale| scale.parse())?;
            picture(&app, &notes, &path, scale)
        }
        None => {
            let window = app.open(&WindowOptions {
                app_id: "wadi-ui.notes".to_owned(),
                min_size: Some((360, 240)),
                ..WindowOptions::new("Notes", SIZE)
            })?;
            window.build(&notes.theme, |ui| build(ui, &notes, Some(&window)))?;
            Ok(app.run()?)
        }
    }
}

/// Everything in the window. Without one, there are no menus.
fn build(ui: &mut Ui<'_>, notes: &Notes, window: Option<&Window>) {
    let new_note = Shortcut::new(Modifiers::CTRL, 'n');
    ui.shortcut(new_note, clone!(notes => move || notes.add_and_open()));
    ui.row().grow(1).children(|ui| {
        sidebar(ui, notes, window);
        ui.row().width(1).background(line);
        page(ui, notes, window);
    });
}

/// Writes a picture without a window.
fn picture(app: &App, notes: &Notes, path: &str, scale: f64) -> Result<(), Box<dyn Error>> {
    let mut ui = Headless::new(app, Viewport::new(SIZE.0, SIZE.1, scale)?);
    // It shows what is there in the end.
    app.reduce_motion(true);
    ui.build(&notes.theme, |ui| build(ui, notes, None))?;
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

fn sidebar(ui: &mut Ui<'_>, notes: &Notes, window: Option<&Window>) {
    // The scrollbar is where the space on the right would be.
    let inside = Insets {
        right: 0.0,
        ..Insets::all(12.0)
    };
    let side = ui.column().width(180).shrink(0).padding(inside).gap(8);
    side.background(|look: &Look| shade(look, 22))
        .children(|ui| {
            let beside = Insets {
                right: 12.0,
                ..Insets::default()
            };
            let head = ui.column().shrink(0).padding(beside).gap(8);
            head.children(|ui| {
                new_note(ui, notes, window);
                search(ui, notes, window);
            });
            // It takes the rest of the window, and scrolls if the notes do not fit.
            ui.row().grow(1).children(|ui| list(ui, notes, window));
        });
}

fn new_note(ui: &mut Ui<'_>, notes: &Notes, window: Option<&Window>) {
    let plus = r#"<svg viewBox="0 0 16 16"><path d="M7 2H9V7H14V9H9V14H7V9H2V7H7Z"/></svg>"#;
    let button = ui.button("New note").gap(5);
    let button = button.on_click(clone!(notes => move || notes.add_and_open()));
    let id = button.id();
    let button = button.children(|ui| {
        let icon = ui.image(Image::svg(plus, Color::default()));
        icon.width(16)
            .height(16)
            .set(Property::Image, move |look: &Look| {
                Image::svg(plus, look.on_accent)
            })
            .with(|tree, icon| tree.move_to(icon, id, 0));
    });
    if let Some(window) = window {
        button.tooltip(window, "Ctrl+N");
    }
}

fn search(ui: &mut Ui<'_>, notes: &Notes, window: Option<&Window>) {
    let field = ui.field("Search", &notes.search, "Search");
    let field = field.on_key(KeyCode::Escape, notes.search.setter(String::new()));
    let Some(window) = window else {
        return;
    };
    let id = field.tooltip(window, "Ctrl+F").id();
    let find = Shortcut::new(Modifiers::CTRL, 'f');
    ui.shortcut(
        find,
        clone!(window => move || {
            // It is there as long as the window is.
            let _ = window.tree(|tree| tree.focus(Some(id)));
        }),
    );
}

fn list(ui: &mut Ui<'_>, notes: &Notes, window: Option<&Window>) {
    let window = window.cloned();
    let found = notes.found();
    let row = clone!(notes, window => move |row: Element<'_>, note: &Derived<Note>| {
        entry(row, note, &notes, window.as_ref());
    });
    let list = ui.long_list(&found, |note: &Note| note.id, row);
    let list = list.name("Notes").gap(6);
    let list = list
        .choose_with_keys(&found, |note: &Note| note.id, &notes.open)
        .on_key(
            KeyCode::Delete,
            clone!(notes => move || {
                if let Some(id) = notes.open.get() {
                    notes.ask_to_remove(id, window.as_ref());
                }
            }),
        )
        .id();
    ui.scrollbar(list);
    let is_empty = found.map(Vec::is_empty);
    ui.when(is_empty, |ui| {
        ui.label("Nothing found")
            .color(|look: &Look| shade(look, 150));
    });
}

/// One note in the sidebar.
fn entry(row: Element<'_>, note: &Derived<Note>, notes: &Notes, window: Option<&Window>) {
    let Note {
        id, title, content, ..
    } = note.get();
    let (open, this) = (notes.open.clone(), row.id());
    let is_open = open.map(move |open| Setting::Chosen(*open == Some(id)));
    let (notes, window) = (notes.clone(), window.cloned());
    row.set(Property::Direction, Direction::Column)
        .role(Role::ListItem)
        .setting(is_open)
        .cursor(Cursor::Pointer)
        .padding((12, 7))
        .gap(2)
        .border(1)
        .radius(8)
        // Not to the side, because the list cuts off what does not fit.
        .come_and_go(Property::Opacity, 0.0, COME_AND_GO)
        .come_and_go(Property::Scale, 0.9, COME_AND_GO)
        .animate_place(MAKE_ROOM)
        .on_click(open.setter(Some(id)))
        .border_color(move |look: &Look| match open.get() == Some(id) {
            true => look.accent,
            false => line(look),
        })
        .background(|look: &Look, states: States| match states.hovered {
            true => shade(look, 12),
            false => look.surface,
        })
        .on_event(move |event| match event {
            Event::Press(Button::Secondary, at) => {
                let options = PopupOptions {
                    point: Some((at.x, at.y)),
                    ..PopupOptions::beside(this)
                };
                notes.show_menu(id, window.as_ref(), options);
                Reply::Stop
            }
            _ => Reply::Pass,
        })
        .children(|ui| {
            let title = title.map(|title| match title.as_str() {
                "" => "New note".to_owned(),
                title => title.to_owned(),
            });
            ui.label(title).max_lines(1);
            let start =
                content.map(|text| text.trim_start().lines().next().unwrap_or("").to_owned());
            let content = ui.label(start).font_size(11).max_lines(1);
            content.color(|look: &Look| shade(look, 150));
        });
}

/// The note that is open.
fn page(ui: &mut Ui<'_>, notes: &Notes, window: Option<&Window>) {
    let (all, open) = (notes.all.clone(), notes.open.clone());
    let shown = notes.app.derived(move || {
        let id = open.get();
        let is_open = |note: &&Note| Some(note.id) == id;
        all.with(|all| all.iter().filter(is_open).cloned().collect::<Vec<_>>())
    });
    ui.column().grow(1).children(|ui| {
        // Each note has fields of its own, so nothing of one can be undone in another.
        let window = window.cloned();
        let sheet = clone!(notes => move |row: Element<'_>, note: &Derived<Note>| {
            sheet(row.grow(1), &note.get(), &notes, window.as_ref());
        });
        // One note at most, so this is no list for anybody who hears it.
        let open = ui.list(&shown, |note: &Note| note.id, sheet);
        open.role(Role::Generic).grow(1);
        let settings = ui.row().align(Align::Center).gap(10).shrink(0);
        settings.padding((28, 14)).children(|ui| {
            ui.label("Size").font_size(12);
            ui.slider("Size", &notes.size, 10.0..=24.0);
            ui.label("Bold").font_size(12);
            ui.switch("Bold", &notes.bold);
        });
    });
}

/// Everything of a note: its title, its text and its files. More files can be dropped everywhere on it.
fn sheet(row: Element<'_>, note: &Note, notes: &Notes, window: Option<&Window>) {
    let take = clone!(note => move |content: &Content| {
        if let Content::Files(paths) = content {
            note.add_files(paths);
        }
    });
    let inside = Insets {
        bottom: 0.0,
        ..Insets::all(28.0)
    };
    let row = row.set(Property::Direction, Direction::Column);
    let row = row
        .role(Role::Group)
        .name("Note")
        .on_receive(Kinds::FILES, take);
    let row = row.background(|look: &Look, states: States| match states.dropping {
        true => shade(look, 30),
        false => Color::TRANSPARENT,
    });
    row.padding(inside).gap(12).children(|ui| {
        let head = ui.row().align(Align::Center).gap(12).shrink(0);
        head.children(|ui| {
            heading(ui, &note.title, notes.is_new.replace(false));
            more(ui, note.id, notes, window);
        });
        ui.row().grow(1).children(|ui| {
            let area = ui.column().grow(1).gap(10).scrollable();
            let area = area.children(|ui| {
                text(ui, &note.content, notes);
                files(ui, &note.files);
            });
            let area = area.id();
            ui.scrollbar(area);
        });
    });
}

fn more(ui: &mut Ui<'_>, note: usize, notes: &Notes, window: Option<&Window>) {
    let (notes, window) = (notes.clone(), window.cloned());
    let more = ui.button("More");
    let id = more.id();
    more.on_click(move || {
        let options = PopupOptions {
            align: Align::End,
            gap: 4,
            ..PopupOptions::beside(id)
        };
        notes.show_menu(note, window.as_ref(), options);
    });
}

/// The files of a note. They can be dragged into other applications.
fn files(ui: &mut Ui<'_>, files: &Signal<Vec<PathBuf>>) {
    let all = files.clone();
    let card = move |row: Element<'_>, path: &Derived<PathBuf>| {
        let path = path.get();
        let remove = clone!(all, path => move || all.update(|all| all.retain(|one| *one != path)));
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let given = path.clone();
        row.focusable()
            .role(Role::ListItem)
            .name(&name)
            .cursor(Cursor::Grab)
            .align(Align::Center)
            .padding(6)
            .gap(10)
            .border(1)
            .radius(8)
            .border_color(line)
            .on_give(move || Some(vec![given.clone()].into()))
            .on_key(KeyCode::Delete, remove.clone())
            .children(|ui| {
                preview(ui, &path);
                ui.label(&name).font_size(12).max_lines(1).grow(1);
                let button = ui.button("Remove").on_click(remove);
                // There can be many of them.
                button.name(format!("Remove {name}"));
            });
    };
    let list = ui.list(files, PathBuf::clone, card).name("Files");
    list.gap(6).shrink(0);
}

/// A picture shows itself, and every other file a sheet of paper.
fn preview(ui: &mut Ui<'_>, path: &Path) {
    let ending = path.extension().unwrap_or_default().to_ascii_lowercase();
    let is_picture = ["png", "jpg", "jpeg", "svg"]
        .iter()
        .any(|one| ending == *one);
    let paper = r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.2"><path d="M4 2H9L12 5V14H4ZM9 2V5H12"/></svg>"#;
    let image = match is_picture {
        true => ui.image(Image::file(path)),
        false => ui
            .image(Image::svg(paper, Color::default()))
            .set(Property::Image, move |look: &Look| {
                Image::svg(paper, shade(look, 150))
            }),
    };
    // Its name is beside it, so there is nothing to say about the picture.
    let image = image.role(Role::Generic);
    image.width(64).height(48).shrink(0).radius(4);
}

/// The text of a note. Like the title, it looks like a part of the page.
fn text(ui: &mut Ui<'_>, content: &Signal<String>, notes: &Notes) {
    let options = Field {
        many_lines: true,
        ..Field::default()
    };
    writing(
        ui,
        content,
        "Text",
        "Write something, or drop files here",
        options,
    )
    .grow(1)
    .font_size(notes.size.map(|size| *size as f32))
    .font_weight(notes.bold.map(|bold| if *bold { 700 } else { 400 }));
}

/// The title of a note. It looks like a heading until somebody writes.
fn heading(ui: &mut Ui<'_>, title: &Signal<String>, is_new: bool) {
    let field = writing(ui, title, "Title", "Title", Field::default());
    let field = field
        .grow(1)
        .color(Look::accent)
        .font_size(22)
        .font_weight(700);
    if is_new {
        field.focus();
    }
}

/// Something to write without a box around it.
fn writing<'a>(
    ui: &'a mut Ui<'_>,
    text: &Signal<String>,
    name: &str,
    hint: &'static str,
    options: Field,
) -> Element<'a> {
    let style = TextStyle::default();
    let field = ui.add(|tree, _, parent| tree.add_field(parent, text, style, options.clone()));
    field
        .name(name)
        .color(Look::on_surface)
        .set(Property::Field, move |look: &Look| Field {
            placeholder: hint.into(),
            placeholder_color: shade(look, 110),
            selection_color: Color {
                a: 70,
                ..look.accent
            },
            ..options.clone()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What somebody hears who does not see the app. With `WADI_UI_UPDATE=1` it stores that instead.
    #[test]
    fn everything_has_a_name() -> Result<(), Box<dyn Error>> {
        let app = App::without_system_fonts();
        let notes = Notes::new(&app, Theme::new(light()));
        let mut page = Headless::new(&app, Viewport::new(SIZE.0, SIZE.1, 1.0)?);
        page.build(&notes.theme, |ui| build(ui, &notes, None))?;
        let files = ["/home/a/beach.png", "/home/a/tickets.pdf"].map(PathBuf::from);
        notes.all.with(|all| all[1].add_files(&files));
        page.draw()?;
        let outline = page.describe();
        assert!(
            !outline.elements.iter().any(|one| one.lacks_name()),
            "{outline}"
        );
        let stored = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/references/notes.txt");
        if std::env::var_os("WADI_UI_UPDATE").is_some() {
            std::fs::write(stored, outline.to_string())?;
        }
        assert_eq!(outline.to_string(), std::fs::read_to_string(stored)?);
        Ok(())
    }

    /// A file that is dropped on a note belongs to it, and can be dragged from there into another application.
    #[test]
    fn files_come_and_go_by_dragging() -> Result<(), Box<dyn Error>> {
        let app = App::without_system_fonts();
        let notes = Notes::new(&app, Theme::new(light()));
        let mut page = Headless::new(&app, Viewport::new(SIZE.0, SIZE.1, 1.0)?);
        page.build(&notes.theme, |ui| build(ui, &notes, None))?;
        page.draw()?;
        let file = PathBuf::from("/home/a/tickets.pdf");
        page.drop_at((400.0, 200.0), vec![file.clone()]);
        page.draw()?;
        assert_eq!(
            notes.all.with(|all| all[1].files.get()),
            [file.as_path()],
            "the note does not have it"
        );
        let outline = page.describe();
        let mut all = outline.elements.iter();
        let row = all.find(|one| one.name == "tickets.pdf").ok_or("no row")?;
        let [x, y] = [row.bounds.x, row.bounds.y].map(|start| f64::from(start) + 5.0);
        page.input(Input::PointerMove { x, y });
        page.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
        assert_eq!(page.take_dragged(), None);
        page.input(Input::PointerMove { x: x + 40.0, y });
        assert_eq!(page.take_dragged(), Some(vec![file].into()));
        Ok(())
    }
}
