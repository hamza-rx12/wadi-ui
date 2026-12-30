//! The short way to write an interface makes the same as the functions of the tree.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use wadi_ui::{
    App, BoxStyle, Button, Color, Direction, ElementId, FocusRing, Headless, Input, Insets, Key,
    KeyCode, Length, Look, Property, Role, States, TextStyle, Theme, Tree, TreeError, Viewport,
    clone,
};

fn page() -> (App, Headless) {
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let page = Headless::new(&app, Viewport::new(300, 200, 1.6).unwrap());
    (app, page)
}

fn texts(tree: &Tree, from: ElementId) -> Vec<String> {
    let own = tree.text(from).map(str::to_owned);
    let children = tree.children(from).unwrap().iter();
    let inside = children.flat_map(|child| texts(tree, *child));
    own.into_iter().chain(inside).collect()
}

fn click(page: &mut Headless, element: ElementId) {
    let place = page.bounds(element).unwrap();
    let (x, y) = (place.x + place.width / 2.0, place.y + place.height / 2.0);
    page.input(Input::PointerMove {
        x: x.into(),
        y: y.into(),
    });
    page.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    page.input(Input::ButtonUp(Button::Primary));
    page.draw().unwrap();
}

#[test]
fn it_makes_the_same_as_the_functions_of_the_tree() -> Result<(), TreeError> {
    let (app, mut short) = page();
    let mut long = Headless::new(&app, short.viewport());
    let words = app.signal("Some words".to_owned());
    let theme = Theme::following(&app.signal(Look::dark()));
    short
        .build(&theme, |ui| {
            let row = ui.row().padding((12, 7)).gap(3).width(200).radius(8.5);
            row.border(1).border_color(Look::track).children(|ui| {
                ui.label(&words).font_size(20).max_lines(1).grow(1);
                ui.button("Press");
            });
            ui.column()
                .height(30)
                .padding(4)
                .background(Color::rgb(1, 2, 3));
        })
        .unwrap();

    let tree = long.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Direction, Direction::Column)?;
    theme.bind(tree, root, Property::Background, |look| look.surface)?;
    let ring = |look: &Look| FocusRing {
        color: look.accent,
        ..FocusRing::default()
    };
    tree.set_focus_ring(Some(theme.with(ring)));
    let style = BoxStyle {
        padding: Insets::symmetric(12.0, 7.0),
        gap: 3.0,
        width: Length::Px(200.0),
        radius: 8.5,
        border: 1.0,
        ..BoxStyle::default()
    };
    let row = tree.add(root, style)?;
    theme.bind(tree, row, Property::BorderColor, |look| look.track)?;
    let style = theme.with(|look| TextStyle {
        size: 20.0,
        weight: 400,
        ..look.text.clone()
    });
    let label = tree.add_label(row, "", style)?;
    tree.set(label, Property::Grow, 1.0)?;
    tree.bind(label, Property::Text, words.map(String::clone))?;
    theme.bind(tree, label, Property::TextColor, |look| look.on_surface)?;
    theme.button(tree, row, "Press")?;
    let style = BoxStyle {
        direction: Direction::Column,
        height: Length::Px(30.0),
        padding: Insets::all(4.0),
        background: Color::rgb(1, 2, 3),
        ..BoxStyle::default()
    };
    tree.add(root, style)?;

    for text in ["Some words", "Others"] {
        words.set(text.to_owned());
        short.draw().unwrap();
        long.draw().unwrap();
        assert!(short.picture().pixels == long.picture().pixels);
        assert_eq!(short.tree().len(), long.tree().len());
    }
    Ok(())
}

#[test]
fn every_kind_of_value_can_be_used() {
    let (app, mut page) = page();
    let (width, look) = (app.signal(10.0_f32), app.signal(Look::light()));
    let is_on = app.derived(width.map(|width| *width > 15.0));
    let theme = Theme::following(&look);
    let mut ids = Vec::new();
    let build = page.build(&theme, |ui| {
        ids.push(ui.row().height(9).gap(&width).disabled(&is_on).id());
        let shares = clone!(width => move || width.get() / 40.0);
        ids.push(ui.row().height(9).opacity(shares).clip(true).id());
        let hovered = |look: &Look, states: States| match states.hovered {
            true => look.accent,
            false => look.track,
        };
        ids.push(ui.row().height(9).background(hovered).id());
    });
    build.unwrap();
    page.draw().unwrap();
    let style = |page: &Headless, at: usize| *page.tree().style(ids[at]).unwrap();
    assert_eq!((style(&page, 0).gap, style(&page, 1).opacity), (10.0, 0.25));
    assert_eq!(style(&page, 2).background, Look::light().track);
    width.set(20.0);
    look.set(Look::dark());
    click(&mut page, ids[2]);
    assert_eq!((style(&page, 0).gap, style(&page, 1).opacity), (20.0, 0.5));
    assert_eq!(page.tree().is_disabled(ids[0]), Ok(true));
    assert_eq!(style(&page, 2).background, Look::dark().accent);
}

/// Ready-made elements follow the look. What somebody says about one of them has to last longer.
#[test]
fn the_last_value_stays_when_the_look_changes() {
    let (app, mut page) = page();
    let (look, red) = (app.signal(Look::light()), Color::rgb(200, 0, 0));
    let color = app.signal(red);
    let mut ids = Vec::new();
    let build = page.build(&Theme::following(&look), |ui| {
        ids.push(ui.label("fixed").color(red).id());
        ids.push(ui.label("bound").color(&color).id());
        ids.push(ui.label("the look").color(red).color(Look::accent).id());
        ids.push(ui.button("Red").background(red).id());
    });
    build.unwrap();
    for now in [Look::dark(), Look::light()] {
        look.set(now.clone());
        page.draw().unwrap();
        let text = |at: usize| page.tree().text_style(ids[at]).unwrap().color;
        assert_eq!([text(0), text(1), text(2)], [red, red, now.accent]);
        assert_eq!(page.tree().style(ids[3]).unwrap().background, red);
    }
}

#[test]
fn functions_run_and_change_signals() {
    let (app, mut page) = page();
    let (count, log) = (app.signal(1), Rc::new(RefCell::new(Vec::new())));
    let mut ids = Vec::new();
    let build = page.build(&Theme::default(), |ui| {
        ids.push(ui.button("Twice").on_click(count.updater(|n| *n *= 2)).id());
        ids.push(ui.button("Again").on_click(count.setter(1)).id());
        let keys = clone!(log => move || log.borrow_mut().push("key"));
        let field = ui.row().with(|tree, row| tree.set_focusable(row, true));
        field.on_key(KeyCode::Delete, keys).focus();
    });
    build.unwrap();
    page.draw().unwrap();
    click(&mut page, ids[0]);
    click(&mut page, ids[0]);
    assert_eq!(count.get(), 4);
    click(&mut page, ids[1]);
    assert_eq!(count.get(), 1);
    page.input(Input::Active(true));
    let press = |code| Input::KeyDown(Key { code, latin: None });
    let third = page.tree().children(page.tree().root()).unwrap()[2];
    page.tree_mut().focus(Some(third)).unwrap();
    page.input(press(KeyCode::Delete));
    page.input(press(KeyCode::Escape));
    page.draw().unwrap();
    assert_eq!(*log.borrow(), ["key"]);
}

#[test]
fn lists_and_conditions_follow() {
    let (app, mut page) = page();
    let tasks = app.signal(vec![(1, "Milk"), (2, "Bread")]);
    let is_empty = app.derived(tasks.map(Vec::is_empty));
    let built = Rc::new(Cell::new(0));
    let build = page.build(&Theme::default(), |ui| {
        let row = clone!(built => move |row: wadi_ui::Element<'_>, task: &wadi_ui::Derived<_>| {
            built.set(built.get() + 1);
            row.children(|ui| {
                ui.label(task.map(|(_, name): &(i32, &str)| (*name).to_owned()));
            });
        });
        ui.list(&tasks, |(id, _)| *id, row);
        ui.when(&is_empty, |ui| {
            ui.label("Nothing").role(Role::Label);
            ui.label("to do");
        });
    });
    build.unwrap();
    let shown = |page: &mut Headless| {
        page.draw().unwrap();
        assert!(page.tree_mut().take_errors().is_empty());
        texts(page.tree(), page.tree().root())
    };
    assert_eq!(shown(&mut page), ["Milk", "Bread"]);
    tasks.update(|tasks| tasks[0].1 = "Oat milk");
    assert_eq!(shown(&mut page), ["Oat milk", "Bread"]);
    assert_eq!(built.get(), 2);
    tasks.set(Vec::new());
    assert_eq!(shown(&mut page), ["Nothing", "to do"]);
    tasks.set(vec![(3, "Tea")]);
    assert_eq!(shown(&mut page), ["Tea"]);
}

/// Somebody has to find the line, although nothing returns a `Result` on the way.
#[test]
fn the_first_error_names_its_line_and_ends_everything() {
    let (_, mut page) = page();
    let mut wanted = 0;
    let build = page.build(&Theme::default(), |ui| {
        ui.row().children(|ui| {
            ui.label("before");
            wanted = line!() + 1;
            ui.column().gap(-1.0).padding(f32::NAN);
            ui.label("after").on_click(|| {});
        });
        ui.shortcut(wadi_ui::Shortcut::new(wadi_ui::Modifiers::CTRL, 'x'), || {});
    });
    let error = build.unwrap_err();
    assert_eq!(error.why, TreeError::InvalidStyle { property: "gap" });
    assert_eq!((error.at.file(), error.at.line()), (file!(), wanted));
    assert!(error.to_string().contains(&format!("ui.rs:{wanted}:")));
    assert_eq!(texts(page.tree(), page.tree().root()), ["before"]);
}

/// The same for bindings, which say later what they do and why.
#[test]
fn the_trace_names_the_lines_of_the_application() {
    let (app, mut page) = page();
    let items = app.signal(vec![1]);
    let word = app.signal("a".to_owned());
    let mut bound = Vec::new();
    let theme = Theme::following(&app.signal(Look::light()));
    let runs = Rc::new(RefCell::new(Vec::new()));
    let log = clone!(runs => move |run: &wadi_ui::Run| {
        assert_eq!(run.bound_at.file(), file!(), "{run}");
        runs.borrow_mut().push((run.bound_at.line(), run.cause.map(|at| at.line())));
    });
    let build = page.build(&theme, |ui| {
        ui.row().with(|tree, _| {
            tree.set_trace(log);
            Ok(())
        });
        bound.push(line!() + 1);
        ui.label(&word);
        bound.push(line!() + 1);
        ui.label("fixed").opacity(word.map(|_| 1.0));
        bound.push(line!() + 1);
        ui.list(&items, |n| *n, |_, _| {});
    });
    build.unwrap();
    runs.borrow_mut().clear();
    let first = Some(line!() + 1);
    word.set("b".to_owned());
    let second = Some(line!() + 1);
    let more = items.updater(|items| items.push(2));
    more();
    page.draw().unwrap();
    let wanted = [(bound[0], first), (bound[1], first), (bound[2], second)];
    assert_eq!(*runs.borrow(), wanted);
}

/// What the notes example does: a shortcut adds an item, and its row takes the focus.
#[test]
fn a_new_row_can_take_the_focus() {
    let (app, mut page) = page();
    let titles = app.signal(vec![(0, app.signal("old".to_owned()))]);
    let new = app.signal(String::new());
    let build = page.build(&Theme::default(), |ui| {
        ui.list(
            &titles,
            |(id, _)| *id,
            |row, title| {
                let (id, title) = title.with(Clone::clone);
                row.children(|ui| {
                    let field = ui.field("Title", &title, "Title");
                    if id > 0 {
                        field.focus();
                    }
                });
            },
        );
        let add = clone!(titles, new => move || titles.set(vec![(1, new.clone())]));
        ui.shortcut(wadi_ui::Shortcut::new(wadi_ui::Modifiers::CTRL, 'n'), add);
    });
    build.unwrap();
    page.draw().unwrap();
    page.input(Input::Active(true));
    let key = |letter| Key {
        code: KeyCode::Character(letter),
        latin: Some(letter),
    };
    page.input(Input::Modifiers(wadi_ui::Modifiers::CTRL));
    page.input(Input::KeyDown(key('n')));
    page.input(Input::Modifiers(wadi_ui::Modifiers::NONE));
    page.input(Input::KeyDown(key('a')));
    page.draw().unwrap();
    page.input(Input::KeyDown(key('e')));
    page.draw().unwrap();
    assert_eq!(new.get(), "ae");
}
