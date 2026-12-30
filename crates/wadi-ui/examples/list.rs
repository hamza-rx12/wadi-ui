//! A list with 100,000 rows that opens at once.
//!
//! ```sh
//! cargo run --release --example list
//! ```
//!
//! The wheel, the touchpad, the scrollbar and the keys go through it: the arrow keys, Page Up, Page
//! Down, Home and End choose a row. The switches filter it, and what somebody looks at stays where it
//! is as long as it passes. Only the rows that can be seen exist, as the line at the bottom shows.

use std::error::Error;
use std::rc::Rc;

use wadi_ui::{
    Align, App, BoxStyle, Color, Derived, Direction, ElementId, FocusRing, Insets, Look, Property,
    Role, Setting, Signal, TextStyle, Theme, Tree, TreeError, WindowOptions,
};

const COUNT: usize = 100_000;

const PAPER: Color = Color::rgb(250, 249, 246);
const INK: Color = Color::rgb(60, 58, 54);
const FAINT: Color = Color::rgb(140, 136, 126);
const HOVER: Color = Color::rgb(238, 235, 228);
const CHOSEN: Color = Color::rgb(248, 222, 204);
const ACCENT: Color = Color::rgb(196, 98, 45);

const PLACES: [&str; 7] = [
    "Harbour", "Mountain", "Library", "Bakery", "Station", "Island", "Garden",
];

/// What the list shows. The items are only numbers, because everything else follows from them.
struct State {
    is_even: Signal<bool>,
    is_long: Signal<bool>,
    chosen: Signal<Option<usize>>,
    items: Derived<Rc<[usize]>>,
}

/// Every seventh one has a second line.
fn has_note(number: usize) -> bool {
    number.is_multiple_of(7)
}

impl State {
    fn new(app: &App) -> Self {
        let (is_even, is_long) = (app.signal(false), app.signal(false));
        let items = {
            let (is_even, is_long) = (is_even.clone(), is_long.clone());
            app.derived(move || {
                let (even, long) = (is_even.get(), is_long.get());
                let passes = |n: &usize| (!even || n.is_multiple_of(2)) && (!long || has_note(*n));
                (0..COUNT).filter(passes).collect()
            })
        };
        Self {
            is_even,
            is_long,
            chosen: app.signal(None),
            items,
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let state = State::new(&app);
    let window = app.open(&WindowOptions {
        title: "100,000 rows".to_owned(),
        app_id: "wadi-ui.list".to_owned(),
        size: (480, 600),
        min_size: Some((300, 200)),
        ..WindowOptions::default()
    })?;
    window.tree(|tree| build(&app, tree, &state))?;
    Ok(app.run()?)
}

fn build(app: &App, tree: &mut Tree, state: &State) -> Result<(), TreeError> {
    let theme = Theme::new(Look {
        accent: ACCENT,
        ..Look::default()
    });
    let root = tree.root();
    tree.set(root, Property::Background, PAPER)?;
    tree.set(root, Property::Direction, Direction::Column)?;
    tree.set_focus_ring(Some(FocusRing {
        color: ACCENT,
        ..FocusRing::default()
    }));
    let bar = BoxStyle {
        align: Align::Center,
        gap: 10.0,
        padding: Insets::all(12.0),
        shrink: 0.0,
        ..BoxStyle::default()
    };
    let head = tree.add(root, bar)?;
    for (name, value) in [("Even", &state.is_even), ("With a note", &state.is_long)] {
        theme.switch(tree, head, name, value)?;
        tree.add_label(head, name, text(13.0, INK))?;
    }

    let area = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let area = tree.add(root, area)?;
    let list = BoxStyle {
        grow: 1.0,
        padding: Insets::symmetric(8.0, 0.0),
        ..BoxStyle::default()
    };
    let list = tree.add(area, list)?;
    tree.set_role(list, Role::List)?;
    tree.set_name(list, Some("Places"))?;
    let built = app.signal(0);
    let (items, chosen) = (state.items.clone(), state.chosen.clone());
    let count = built.clone();
    tree.bind_long_list(
        list,
        move || items.get(),
        |number| *number,
        move |tree, row, number| {
            count.update(|count| *count += 1);
            entry(tree, row, number.get(), &chosen)
        },
    )?;
    let items = state.items.clone();
    tree.choose_with_keys(list, move || items.get(), |number| *number, &state.chosen)?;
    theme.scrollbar(tree, area, list)?;

    let foot = tree.add(root, bar)?;
    let words = tree.add_label(foot, "", text(12.0, FAINT))?;
    let items = state.items.clone();
    tree.bind(words, Property::Text, move || {
        let (count, built) = (items.with(|items| items.len()), built.get());
        format!("{count} rows, {built} built so far")
    })
}

fn entry(
    tree: &mut Tree,
    row: ElementId,
    number: usize,
    chosen: &Signal<Option<usize>>,
) -> Result<(), TreeError> {
    let style = BoxStyle {
        direction: Direction::Column,
        padding: Insets::symmetric(10.0, 5.0),
        gap: 2.0,
        radius: 6.0,
        ..BoxStyle::default()
    };
    tree.set_style(row, style)?;
    tree.set_role(row, Role::ListItem)?;
    let states = tree.states(row)?;
    let this = chosen.clone();
    tree.bind(row, Property::Background, move || {
        match (this.get() == Some(number), states.get().hovered) {
            (true, _) => CHOSEN,
            (_, true) => HOVER,
            _ => Color::TRANSPARENT,
        }
    })?;
    let is_chosen = chosen.map(move |chosen| Setting::Chosen(*chosen == Some(number)));
    tree.bind(row, Property::Setting, is_chosen)?;
    let chosen = chosen.clone();
    tree.on_click(row, move || chosen.set(Some(number)))?;
    let title = format!("{} {number}", PLACES[number % PLACES.len()]);
    tree.add_label(row, &title, text(14.0, INK))?;
    if has_note(number) {
        let note = "This one has a second line, so its row is higher than the others.";
        tree.add_label(row, note, text(11.0, FAINT))?;
    }
    Ok(())
}

fn text(size: f32, color: Color) -> TextStyle {
    TextStyle {
        size,
        color,
        max_lines: Some(1),
        ..TextStyle::default()
    }
}
