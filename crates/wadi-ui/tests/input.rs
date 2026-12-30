//! Pointer, keyboard and focus, with input that a test writes down.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;
#[path = "../../../tests/support/styles.rs"]
mod styles;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use wadi_ui::{
    Align, App, BoxStyle, Button, Clipboard, Color, Cursor, Curve, Derived, Direction, ElementId,
    Event, Field, Headless, Input, Key, KeyCode, Length, Look, Modifiers, Motion, Property, Reply,
    Role, Scroll, Shadow, Shortcut, States, TextStyle, Theme, Tree, TreeError, Viewport,
};

const RED: Color = Color::rgb(214, 74, 58);
const BLUE: Color = Color::rgb(58, 110, 214);
const PRIMARY: Button = Button::Primary;

use random::Random;
use styles::random_style;

type Log = Rc<RefCell<Vec<String>>>;

fn window(scale: f64) -> (App, Headless) {
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let ui = Headless::new(&app, Viewport::new(300, 200, scale).unwrap());
    (app, ui)
}

fn px(width: f32, height: f32) -> BoxStyle {
    BoxStyle {
        width: Length::Px(width),
        height: Length::Px(height),
        shrink: 0.0,
        ..BoxStyle::default()
    }
}

fn to(x: f64, y: f64) -> Input {
    Input::PointerMove { x, y }
}

fn key(code: KeyCode) -> Input {
    Input::KeyDown(Key { code, latin: None })
}

fn click(ui: &mut Headless, x: f64, y: f64) {
    for input in [
        to(x, y),
        Input::ButtonDown(PRIMARY, Duration::ZERO),
        Input::ButtonUp(PRIMARY),
    ] {
        ui.input(input);
    }
}

/// Writes down every event of an element, in short words.
fn listen(ui: &mut Headless, log: &Log, element: ElementId, name: &'static str, reply: Reply) {
    let log = Rc::clone(log);
    let write = move |event: &Event| {
        let text = match event {
            Event::Move(at) => format!("move {} {}", at.x, at.y),
            Event::Press(_, at) => format!("press {} {}", at.x, at.y),
            Event::Release(_, at) => format!("release {} {}", at.x, at.y),
            Event::Scroll(scroll, _) => format!("scroll {} {}", scroll.x, scroll.y),
            Event::KeyDown(press) => format!("down {:?} {}", press.key.code, press.is_repeat),
            Event::KeyUp(press) => format!("up {:?}", press.key.code),
            other => format!("{other:?}").to_lowercase(),
        };
        log.borrow_mut().push(format!("{name} {text}"));
        reply
    };
    ui.tree_mut().on_event(element, write).unwrap();
}

/// Two boxes of 100x50 next to each other at the top, the first with a box of 40x20 in its corner.
fn boxes(ui: &mut Headless) -> [ElementId; 3] {
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Align, wadi_ui::Align::Start)
        .unwrap();
    let first = tree.add(root, px(100.0, 50.0)).unwrap();
    let style = BoxStyle {
        align: wadi_ui::Align::Start,
        ..px(100.0, 50.0)
    };
    tree.set_style(first, style).unwrap();
    let inner = tree.add(first, px(40.0, 20.0)).unwrap();
    let second = tree.add(root, px(100.0, 50.0)).unwrap();
    ui.draw().unwrap();
    [first, inner, second]
}

#[test]
fn two_clicks_on_one_element_are_a_double_click() {
    let (_, mut ui) = window(1.0);
    let [first, _, second] = boxes(&mut ui);
    let log = Log::default();
    let write = |ui: &mut Headless, element, name: &'static str| {
        let log = Rc::clone(&log);
        let write = move |event: &Event| {
            if matches!(event, Event::Click | Event::DoubleClick) {
                let times = if *event == Event::Click { "" } else { " twice" };
                log.borrow_mut().push(format!("{name}{times}"));
            }
            Reply::Pass
        };
        ui.tree_mut().on_event(element, write).unwrap();
    };
    write(&mut ui, first, "first");
    write(&mut ui, second, "second");
    let press = |ui: &mut Headless, x: f64, time: u64| {
        ui.input(to(x, 30.0));
        ui.input(Input::ButtonDown(PRIMARY, Duration::from_millis(time)));
        ui.input(Input::ButtonUp(PRIMARY));
    };
    for time in [0, 100, 200, 300] {
        press(&mut ui, 50.0, time);
    }
    let twice = ["first", "first", "first twice"];
    assert_eq!(log.take(), [twice, twice].concat());
    // Too late, and too far away.
    press(&mut ui, 50.0, 2000);
    press(&mut ui, 50.0, 4000);
    press(&mut ui, 80.0, 4100);
    assert_eq!(log.take(), ["first"; 3]);
    // Close to each other, but not on the same element.
    press(&mut ui, 99.0, 6000);
    press(&mut ui, 101.0, 6100);
    assert_eq!(log.take(), ["first", "second"]);
    press(&mut ui, 101.0, 6200);
    assert_eq!(log.take(), ["second", "second twice"]);
}

#[test]
fn events_go_from_the_inside_out_until_somebody_stops_them() {
    for scale in [1.0, 1.25, 1.6] {
        let (_, mut ui) = window(scale);
        let [first, inner, second] = boxes(&mut ui);
        let log = Log::default();
        let root = ui.tree().root();
        listen(&mut ui, &log, root, "root", Reply::Pass);
        listen(&mut ui, &log, first, "first", Reply::Stop);
        listen(&mut ui, &log, inner, "inner", Reply::Pass);
        listen(&mut ui, &log, second, "second", Reply::Pass);
        ui.input(to(110.0, 5.0));
        let expected = [
            "root enter",
            "second enter",
            "second move 10 5",
            "root move 110 5",
        ];
        assert_eq!(log.take(), expected);
        ui.input(to(10.0, 5.0));
        let expected = [
            "second leave",
            "first enter",
            "inner enter",
            "inner move 10 5",
            "first move 10 5",
        ];
        assert_eq!(log.take(), expected);
        ui.input(Input::Scroll(Scroll {
            y: 15.0,
            ..Scroll::default()
        }));
        assert_eq!(log.take(), ["inner scroll 0 15", "first scroll 0 15"]);
        ui.input(Input::PointerLeave);
        assert_eq!(log.take(), ["inner leave", "first leave", "root leave"]);
    }
}

#[test]
fn a_pressed_element_keeps_the_pointer() {
    let (_, mut ui) = window(1.0);
    let [first, inner, second] = boxes(&mut ui);
    let log = Log::default();
    listen(&mut ui, &log, inner, "inner", Reply::Pass);
    listen(&mut ui, &log, second, "second", Reply::Pass);
    ui.input(to(10.0, 5.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    ui.input(to(150.0, 5.0));
    ui.input(to(-20.0, 500.0));
    // Another button changes nothing about that.
    ui.input(Input::ButtonDown(Button::Secondary, Duration::ZERO));
    ui.input(Input::ButtonUp(PRIMARY));
    ui.input(to(150.0, 6.0));
    ui.input(Input::ButtonUp(Button::Secondary));
    let expected = [
        "inner enter",
        "inner move 10 5",
        "inner press 10 5",
        "inner leave",
        "inner move 150 5",
        "inner move -20 500",
        "inner press -20 500",
        "inner release -20 500",
        "inner move 150 6",
        "inner release 150 6",
        "second enter",
    ];
    assert_eq!(log.take(), expected);
    // The compositor can take the pointer away.
    ui.input(to(10.0, 5.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    log.take();
    ui.input(Input::PointerLeave);
    ui.input(Input::ButtonUp(PRIMARY));
    assert_eq!(log.take(), ["inner cancel", "inner leave"]);
    // So can the application.
    ui.input(to(10.0, 5.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    log.take();
    ui.tree_mut().set_disabled(first, true).unwrap();
    ui.input(to(11.0, 5.0));
    ui.input(Input::ButtonUp(PRIMARY));
    assert_eq!(log.take(), ["inner cancel"]);
}

#[test]
fn a_click_needs_both_halves_on_the_same_element() {
    let (_, mut ui) = window(1.0);
    let [first, inner, second] = boxes(&mut ui);
    let clicks = Rc::new(RefCell::new(String::new()));
    for (element, name) in [(first, 'f'), (second, 's')] {
        let clicks = Rc::clone(&clicks);
        let click = move || clicks.borrow_mut().push(name);
        ui.tree_mut().on_click(element, click).unwrap();
    }
    click(&mut ui, 10.0, 5.0);
    click(&mut ui, 90.0, 5.0);
    click(&mut ui, 190.0, 5.0);
    click(&mut ui, 290.0, 5.0);
    assert_eq!(clicks.take(), "ffs");
    // From one part of it to another counts. To another element does not.
    for (x, expected) in [(90.0, "f"), (110.0, "")] {
        ui.input(to(10.0, 5.0));
        ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
        ui.input(to(x, 5.0));
        ui.input(Input::ButtonUp(PRIMARY));
        assert_eq!(clicks.take(), expected);
    }
    // The part on which it began may be gone.
    ui.input(to(10.0, 5.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    ui.tree_mut().remove(inner).unwrap();
    ui.draw().unwrap();
    ui.input(Input::ButtonUp(PRIMARY));
    assert_eq!(clicks.take(), "f");
    ui.input(to(10.0, 5.0));
    ui.input(Input::ButtonDown(Button::Secondary, Duration::ZERO));
    ui.input(Input::ButtonUp(Button::Secondary));
    assert_eq!(clicks.take(), "");
}

#[test]
fn the_pointer_only_finds_what_is_drawn() {
    let (_, mut ui) = window(1.0);
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Align, wadi_ui::Align::Start)
        .unwrap();
    let round = BoxStyle {
        radius: 20.0,
        clip: true,
        align: wadi_ui::Align::Start,
        ..px(100.0, 60.0)
    };
    let card = tree.add(root, round).unwrap();
    let wide = tree.add(card, px(200.0, 30.0)).unwrap();
    let after = tree.add(root, px(50.0, 60.0)).unwrap();
    ui.draw().unwrap();
    let log = Log::default();
    for (element, name) in [
        (root, "root"),
        (card, "card"),
        (wide, "wide"),
        (after, "after"),
    ] {
        listen(&mut ui, &log, element, name, Reply::Stop);
    }
    let at = |ui: &mut Headless, x, y| {
        ui.input(to(x, y));
        let last = log.take().pop().unwrap();
        last.split(' ').next().unwrap().to_owned()
    };
    // The round corner belongs to what is behind it, and so does the part that is cut off.
    assert_eq!(at(&mut ui, 1.0, 1.0), "root");
    assert_eq!(at(&mut ui, 6.0, 6.0), "wide");
    assert_eq!(at(&mut ui, 50.0, 0.0), "wide");
    assert_eq!(at(&mut ui, 50.0, 40.0), "card");
    assert_eq!(at(&mut ui, 110.0, 10.0), "after");
    assert_eq!(at(&mut ui, 160.0, 10.0), "root");
    // Without the clip it lies below its neighbour, which is drawn later, and shows after it.
    ui.tree_mut().set(card, Property::Clip, false).unwrap();
    ui.draw().unwrap();
    assert_eq!(at(&mut ui, 110.0, 10.0), "after");
    assert_eq!(at(&mut ui, 160.0, 10.0), "wide");
    // What cannot be seen is not there.
    ui.tree_mut().set(after, Property::Opacity, 0.0).unwrap();
    ui.draw().unwrap();
    assert_eq!(at(&mut ui, 110.0, 10.0), "wide");
    // A slanted card: its corner is where the next one shows.
    ui.tree_mut().set(after, Property::Opacity, 1.0).unwrap();
    let slanted = [(0.5, 0.0), (1.0, 0.0), (0.5, 1.0), (0.0, 1.0)];
    ui.tree_mut().set_outline(after, &slanted).unwrap();
    ui.draw().unwrap();
    assert_eq!(at(&mut ui, 105.0, 10.0), "wide");
    assert_eq!(at(&mut ui, 105.0, 55.0), "after");
    assert_eq!(at(&mut ui, 145.0, 5.0), "after");
    assert_eq!(at(&mut ui, 145.0, 55.0), "root");
}

#[test]
fn elements_react_without_work_for_the_others() {
    let (_, mut ui) = window(1.0);
    let [first, inner, second] = boxes(&mut ui);
    let states = ui.tree_mut().states(first).unwrap();
    let color = states.map(|states| match (states.pressed, states.hovered) {
        (true, true) => RED,
        (false, true) => BLUE,
        _ => Color::TRANSPARENT,
    });
    ui.tree_mut()
        .bind(first, Property::Background, color)
        .unwrap();
    ui.tree_mut().on_click(first, || ()).unwrap();
    ui.draw().unwrap();
    // A thousand movements over what does not react.
    let before = ui.counters();
    for step in 0..1000 {
        ui.input(to(110.0 + f64::from(step % 80), 5.0 + f64::from(step % 7)));
        assert_eq!(ui.draw(), Ok(false));
    }
    assert_eq!(ui.counters(), before);
    // And a thousand over what does. It changes once.
    for step in 0..1000 {
        ui.input(to(f64::from(step % 100), 5.0));
        ui.draw().unwrap();
    }
    let after = ui.counters();
    assert_eq!(after.frames, before.frames + 1);
    assert_eq!(after.bindings, before.bindings + 1);
    assert_eq!(after.painted_pixels - before.painted_pixels, 100 * 50);
    assert_eq!(after.layouts, before.layouts);
    let color = |ui: &mut Headless, input| {
        ui.input(input);
        ui.draw().unwrap();
        let [r, g, b, _] = ui.picture().pixel(50, 40).unwrap();
        Color::rgb(r, g, b)
    };
    assert_eq!(
        color(&mut ui, Input::ButtonDown(PRIMARY, Duration::ZERO)),
        RED
    );
    let nothing = Color::rgb(0, 0, 0);
    assert_eq!(color(&mut ui, to(150.0, 5.0)), nothing);
    assert_eq!(color(&mut ui, to(5.0, 5.0)), RED);
    assert_eq!(color(&mut ui, Input::ButtonUp(PRIMARY)), BLUE);
    assert!(ui.tree().contains(inner) && ui.tree().contains(second));
}

#[test]
fn elements_can_move_under_a_pointer_that_stands_still() {
    let (_, mut ui) = window(1.0);
    let [first, _, second] = boxes(&mut ui);
    let log = Log::default();
    listen(&mut ui, &log, first, "first", Reply::Pass);
    listen(&mut ui, &log, second, "second", Reply::Pass);
    let states = ui.tree_mut().states(second).unwrap();
    let color = states.map(|states| if states.hovered { RED } else { BLUE });
    ui.tree_mut()
        .bind(second, Property::Background, color)
        .unwrap();
    ui.draw().unwrap();
    ui.input(to(50.0, 30.0));
    log.take();
    ui.tree_mut()
        .set(first, Property::Width, Length::Px(20.0))
        .unwrap();
    let frames = ui.counters().frames;
    ui.draw().unwrap();
    // The same picture shows the new place and the new colour.
    assert_eq!(ui.counters().frames, frames + 1);
    assert_eq!(ui.picture().pixel(50, 30), Some([214, 74, 58, 255]));
    assert_eq!(log.take(), ["first leave", "second enter"]);
    ui.tree_mut().remove(second).unwrap();
    ui.draw().unwrap();
    assert_eq!(log.take(), [""; 0]);
    click(&mut ui, 50.0, 30.0);
}

#[test]
fn something_that_flees_from_the_pointer_does_not_hang() {
    let (_, mut ui) = window(1.0);
    let [first, _, _] = boxes(&mut ui);
    let states = ui.tree_mut().states(first).unwrap();
    let width = states.map(|states| Length::Px(if states.hovered { 10.0 } else { 100.0 }));
    ui.tree_mut().bind(first, Property::Width, width).unwrap();
    ui.draw().unwrap();
    for _ in 0..10 {
        ui.input(to(50.0, 30.0));
        ui.draw().unwrap();
    }
    assert!(ui.counters().frames <= 11);
}

#[test]
fn the_focus_goes_through_everything_in_order() {
    let (_, mut ui) = window(1.0);
    let [first, inner, second] = boxes(&mut ui);
    let root = ui.tree().root();
    let last = ui.tree_mut().add(root, px(20.0, 20.0)).unwrap();
    for element in [first, inner, second, last] {
        ui.tree_mut().set_focusable(element, true).unwrap();
    }
    ui.input(Input::Active(true));
    let mut order = Vec::new();
    for _ in 0..5 {
        ui.input(key(KeyCode::Tab));
        order.push(ui.tree().focused().unwrap());
    }
    assert_eq!(order, [first, inner, second, last, first]);
    ui.input(Input::Modifiers(Modifiers::SHIFT));
    ui.input(key(KeyCode::Tab));
    assert_eq!(ui.tree().focused(), Some(last));
    ui.input(Input::KeyRepeat(Key {
        code: KeyCode::Tab,
        latin: None,
    }));
    assert_eq!(ui.tree().focused(), Some(second));
    // Disabled elements and invisible ones are left out, with everything in them.
    ui.input(Input::Modifiers(Modifiers::NONE));
    ui.tree_mut().set_disabled(first, true).unwrap();
    ui.tree_mut().set(last, Property::Opacity, 0.0).unwrap();
    ui.input(key(KeyCode::Tab));
    assert_eq!(ui.tree().focused(), Some(second));
    assert!(ui.tree_mut().focus(Some(inner)).is_err());
    assert!(ui.tree_mut().focus(Some(root)).is_err());
    ui.tree_mut().focus(None).unwrap();
    assert_eq!(ui.tree().focused(), None);
}

#[test]
fn the_focus_finds_a_place_when_its_element_goes() {
    let (_, mut ui) = window(1.0);
    let root = ui.tree().root();
    let rows: Vec<_> = (0..6)
        .map(|_| {
            let tree = ui.tree_mut();
            let row = tree.add(root, px(20.0, 20.0)).unwrap();
            let button = tree.add(row, px(10.0, 10.0)).unwrap();
            tree.set_focusable(button, true).unwrap();
            (row, button)
        })
        .collect();
    ui.tree_mut().focus(Some(rows[2].1)).unwrap();
    ui.tree_mut().remove(rows[2].0).unwrap();
    assert_eq!(ui.tree().focused(), Some(rows[3].1));
    ui.tree_mut().set_disabled(rows[3].0, true).unwrap();
    assert_eq!(ui.tree().focused(), Some(rows[4].1));
    ui.tree_mut().focus(Some(rows[5].1)).unwrap();
    ui.tree_mut().remove(rows[5].0).unwrap();
    assert_eq!(ui.tree().focused(), Some(rows[4].1));
    for (row, _) in [rows[0], rows[1], rows[4]] {
        ui.tree_mut().remove(row).unwrap();
    }
    // The only one left is disabled.
    assert_eq!(ui.tree().focused(), None);
}

#[test]
fn a_list_hands_the_focus_on_when_rows_go() {
    let (app, mut ui) = window(1.0);
    let items = app.signal(vec![1, 2, 3, 4, 5]);
    let root = ui.tree().root();
    let build =
        |tree: &mut wadi_ui::Tree, row, _: &wadi_ui::Derived<i32>| tree.set_focusable(row, true);
    let tree = ui.tree_mut();
    tree.bind_list(root, items.map(Vec::clone), |item| *item, build)
        .unwrap();
    ui.draw().unwrap();
    let rows = ui.tree().children(root).unwrap().to_vec();
    ui.tree_mut().focus(Some(rows[1])).unwrap();
    // Several go at once, also the next one.
    items.set(vec![1, 4, 5]);
    ui.draw().unwrap();
    assert_eq!(ui.tree().focused(), Some(rows[3]));
    items.set(vec![5, 4, 1]);
    ui.draw().unwrap();
    assert_eq!(ui.tree().focused(), Some(rows[3]));
}

#[test]
fn the_ring_is_only_there_for_the_keyboard() {
    let (_, mut ui) = window(1.0);
    let tree = ui.tree_mut();
    let root = tree.root();
    let style = BoxStyle {
        padding: wadi_ui::Insets::all(20.0),
        align: wadi_ui::Align::Start,
        background: Color::rgb(255, 255, 255),
        ..BoxStyle::default()
    };
    tree.set_style(root, style).unwrap();
    let button = tree.add(root, px(40.0, 20.0)).unwrap();
    tree.set_focusable(button, true).unwrap();
    tree.on_click(button, || ()).unwrap();
    let states = tree.states(button).unwrap();
    ui.input(Input::Active(true));
    ui.draw().unwrap();
    let white = Some([255, 255, 255, 255]);
    let ring = Some([38, 110, 230, 255]);
    // 2 pixels of space, and a line of 2 pixels.
    let look = |ui: &Headless| [17, 19].map(|x| ui.picture().pixel(x, 30));
    click(&mut ui, 30.0, 30.0);
    ui.draw().unwrap();
    assert_eq!(ui.tree().focused(), Some(button));
    assert_eq!(look(&ui), [white, white]);
    let before = ui.counters();
    ui.input(key(KeyCode::Tab));
    ui.draw().unwrap();
    assert_eq!(look(&ui), [ring, white]);
    let expected = States {
        hovered: true,
        focused: true,
        ring: true,
        ..States::default()
    };
    assert_eq!(states.get(), expected);
    let after = ui.counters();
    assert_eq!(after.layouts, before.layouts);
    assert_eq!(after.painted_pixels - before.painted_pixels, 48 * 28);
    // Neither without the keyboard, nor after a click.
    ui.input(Input::Active(false));
    ui.draw().unwrap();
    assert_eq!(look(&ui), [white, white]);
    assert!(!states.get().focused);
    ui.input(Input::Active(true));
    ui.draw().unwrap();
    assert_eq!(look(&ui), [ring, white]);
    click(&mut ui, 30.0, 30.0);
    ui.draw().unwrap();
    assert_eq!(look(&ui), [white, white]);
    // A click beside of everything does not take the focus away, and neither does a shortcut
    // mean that somebody moves it.
    click(&mut ui, 5.0, 5.0);
    ui.input(Input::Modifiers(Modifiers::CTRL));
    ui.input(key(KeyCode::Character('s')));
    ui.input(Input::Modifiers(Modifiers::NONE));
    ui.draw().unwrap();
    assert_eq!(ui.tree().focused(), Some(button));
    assert_eq!(look(&ui), [white, white]);
    ui.input(key(KeyCode::Tab));
    ui.tree_mut().set_focus_ring(None);
    ui.draw().unwrap();
    assert_eq!(look(&ui), [white, white]);
}

#[test]
fn the_keyboard_uses_elements_and_shortcuts() {
    let (_, mut ui) = window(1.0);
    let [first, _, second] = boxes(&mut ui);
    let log = Log::default();
    let write = |name: &'static str| {
        let log = Rc::clone(&log);
        move || log.borrow_mut().push(name.to_owned())
    };
    let tree = ui.tree_mut();
    tree.set_focusable(first, true).unwrap();
    tree.set_focusable(second, true).unwrap();
    tree.on_click(first, write("first")).unwrap();
    tree.on_shortcut(Shortcut::new(Modifiers::CTRL, 'n'), write("never"));
    tree.on_shortcut(Shortcut::new(Modifiers::CTRL, 'n'), write("new"));
    tree.on_shortcut(Shortcut::new(Modifiers::NONE, '?'), write("help"));
    let enter = Shortcut {
        modifiers: Modifiers::NONE,
        key: KeyCode::Enter,
    };
    tree.on_shortcut(enter, write("enter"));
    ui.input(Input::Active(true));
    ui.input(key(KeyCode::Enter));
    assert_eq!(log.take(), ["enter"]);
    ui.input(key(KeyCode::Tab));
    ui.input(key(KeyCode::Enter));
    ui.input(key(KeyCode::Character(' ')));
    // Holding a key does it once.
    ui.input(Input::KeyRepeat(Key {
        code: KeyCode::Enter,
        latin: None,
    }));
    assert_eq!(log.take(), ["first", "first"]);
    // The second one has no use for it, so the shortcut gets it.
    ui.input(key(KeyCode::Tab));
    ui.input(key(KeyCode::Enter));
    assert_eq!(log.take(), ["enter"]);
    ui.tree_mut().set_disabled(first, true).unwrap();
    click(&mut ui, 90.0, 5.0);
    assert_eq!(log.take(), [""; 0]);

    // The same key in a Latin and an Arabic layout, and with other modifiers.
    let n = |code| {
        Input::KeyDown(Key {
            code,
            latin: Some('n'),
        })
    };
    ui.input(Input::Modifiers(Modifiers::CTRL));
    ui.input(n(KeyCode::Character('n')));
    ui.input(n(KeyCode::Character('ى')));
    assert_eq!(log.take(), ["new", "new"]);
    ui.input(Input::Modifiers(Modifiers {
        shift: true,
        ..Modifiers::CTRL
    }));
    ui.input(n(KeyCode::Character('N')));
    ui.input(Input::Modifiers(Modifiers::NONE));
    ui.input(n(KeyCode::Character('n')));
    assert_eq!(log.take(), [""; 0]);
    // This one needs Shift in most layouts.
    ui.input(Input::Modifiers(Modifiers::SHIFT));
    ui.input(Input::KeyDown(Key {
        code: KeyCode::Character('?'),
        latin: Some('/'),
    }));
    assert_eq!(log.take(), ["help"]);

    // Who stops a key keeps it, also Tab.
    ui.input(Input::Modifiers(Modifiers::NONE));
    listen(&mut ui, &log, second, "second", Reply::Stop);
    ui.input(key(KeyCode::Tab));
    assert_eq!(ui.tree().focused(), Some(second));
    ui.input(Input::KeyUp(Key {
        code: KeyCode::Tab,
        latin: None,
    }));
    assert_eq!(log.take(), ["second down Tab false", "second up Tab"]);
    // Tab with Ctrl changes tabs in many applications, not the focus.
    ui.tree_mut().set_disabled(first, false).unwrap();
    ui.tree_mut().focus(Some(first)).unwrap();
    ui.input(Input::Modifiers(Modifiers::CTRL));
    ui.input(key(KeyCode::Tab));
    assert_eq!(ui.tree().focused(), Some(first));
}

#[test]
fn the_cursor_follows_what_is_under_it() {
    let (_, mut ui) = window(1.0);
    let [first, inner, second] = boxes(&mut ui);
    ui.tree_mut()
        .set_cursor(first, Some(Cursor::Pointer))
        .unwrap();
    ui.tree_mut()
        .set_cursor(second, Some(Cursor::Text))
        .unwrap();
    assert_eq!(ui.cursor(), Cursor::Default);
    ui.input(to(10.0, 5.0));
    assert_eq!(ui.cursor(), Cursor::Pointer);
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    ui.input(to(150.0, 5.0));
    assert_eq!(ui.cursor(), Cursor::Pointer);
    ui.input(Input::ButtonUp(PRIMARY));
    assert_eq!(ui.cursor(), Cursor::Text);
    ui.tree_mut().set_disabled(second, true).unwrap();
    assert_eq!(ui.cursor(), Cursor::Default);
    assert!(ui.tree().contains(inner));
}

#[test]
fn a_disabled_part_lets_only_scrolling_through() {
    let (_, mut ui) = window(1.0);
    let [first, inner, _] = boxes(&mut ui);
    let log = Log::default();
    let root = ui.tree().root();
    listen(&mut ui, &log, root, "root", Reply::Pass);
    listen(&mut ui, &log, first, "first", Reply::Pass);
    listen(&mut ui, &log, inner, "inner", Reply::Pass);
    ui.tree_mut().set(inner, Property::Disabled, true).unwrap();
    let states = ui.tree_mut().states(inner).unwrap();
    assert!(states.get().disabled);
    ui.input(to(10.0, 5.0));
    assert!(states.get().hovered);
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    ui.input(Input::ButtonUp(PRIMARY));
    assert_eq!(log.take(), ["root enter", "first enter", "inner enter"]);
    ui.input(Input::Scroll(Scroll {
        x: 1.0,
        ..Scroll::default()
    }));
    assert_eq!(log.take(), ["first scroll 1 0", "root scroll 1 0"]);
    ui.tree_mut().set(first, Property::Disabled, true).unwrap();
    ui.tree_mut().set(inner, Property::Disabled, false).unwrap();
    assert!(states.get().disabled);
    ui.tree_mut().set(first, Property::Disabled, false).unwrap();
    assert!(!states.get().disabled);
    let clicked = Rc::new(Cell::new(false));
    let set = Rc::clone(&clicked);
    ui.tree_mut()
        .on_click(first, move || set.set(true))
        .unwrap();
    click(&mut ui, 10.0, 5.0);
    assert!(clicked.get());
}

#[test]
fn a_direction_does_not_matter_for_finding_children() {
    let (_, mut ui) = window(1.6);
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Direction, Direction::Column)
        .unwrap();
    let labels = ["one", "two", "three"].map(|text| {
        let label = tree.add_label(root, text, TextStyle::default()).unwrap();
        tree.set_focusable(label, true).unwrap();
        label
    });
    ui.draw().unwrap();
    for label in labels {
        let bounds = ui.bounds(label).unwrap();
        let middle = |start: f32, length: f32| f64::from(start + length / 2.0);
        click(
            &mut ui,
            middle(bounds.x, bounds.width),
            middle(bounds.y, bounds.height),
        );
        assert_eq!(ui.tree().focused(), Some(label));
    }
}

#[test]
fn the_knob_of_a_switch_glides_to_its_other_side() {
    let app = App::without_system_fonts();
    let is_on = app.signal(true);
    let mut ui = Headless::new(&app, Viewport::new(100, 40, 1.0).unwrap());
    let tree = ui.tree_mut();
    let motion = Motion::over(Duration::from_millis(100), Curve::Linear);
    let theme = Theme::new(Look {
        motion,
        ..Look::default()
    });
    let switch = theme.switch(tree, tree.root(), "Sound", &is_on).unwrap();
    let knob = ui.tree().children(switch).unwrap()[0];
    ui.draw().unwrap();
    // It does not move when it appears.
    assert_eq!((ui.bounds(knob).unwrap().x, ui.next_frame()), (19.0, None));
    is_on.set(false);
    ui.draw().unwrap();
    let layouts = ui.counters().layouts;
    let mut places = Vec::new();
    while ui.next_frame().is_some() {
        ui.advance(Duration::from_millis(25));
        ui.draw().unwrap();
        places.push(ui.bounds(knob).unwrap().x);
    }
    assert_eq!(places, [15.0, 11.0, 7.0, 3.0]);
    assert_eq!(ui.counters().layouts, layouts);
    assert_eq!(ui.picture().pixel(30, 20), Some([176, 178, 184, 255]));
}

#[test]
fn a_button_a_switch_and_a_slider_work_without_a_pointer() {
    let (app, mut ui) = window(1.0);
    let presses = app.signal(0);
    let is_on = app.signal(false);
    let volume = app.signal(5.0);
    let theme = Theme::default();
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Align, wadi_ui::Align::Start)
        .unwrap();
    let button = theme.button(tree, root, "Add").unwrap();
    let add = presses.clone();
    tree.on_click(button, move || add.update(|n| *n += 1))
        .unwrap();
    let switch = theme.switch(tree, root, "Sound", &is_on).unwrap();
    let slider = theme
        .slider(tree, root, "Volume", &volume, 0.0..=10.0)
        .unwrap();
    ui.input(Input::Active(true));
    ui.draw().unwrap();
    ui.input(key(KeyCode::Tab));
    ui.input(key(KeyCode::Enter));
    ui.input(key(KeyCode::Character(' ')));
    assert_eq!(presses.get(), 2);
    ui.input(key(KeyCode::Tab));
    assert_eq!(ui.tree().focused(), Some(switch));
    ui.input(key(KeyCode::Character(' ')));
    assert!(is_on.get());
    ui.input(key(KeyCode::Tab));
    assert_eq!(ui.tree().focused(), Some(slider));
    ui.input(key(KeyCode::Right));
    assert_eq!(volume.get(), 5.5);
    for (code, expected) in [
        (KeyCode::PageUp, 7.5),
        (KeyCode::End, 10.0),
        (KeyCode::Up, 10.0),
        (KeyCode::Home, 0.0),
        (KeyCode::Left, 0.0),
    ] {
        ui.input(key(code));
        assert!(
            (volume.get() - expected).abs() < 1e-6,
            "{code:?}: {}",
            volume.get()
        );
    }
    // With a modifier these keys mean something else.
    ui.input(Input::Modifiers(Modifiers::CTRL));
    ui.input(key(KeyCode::End));
    assert_eq!(volume.get(), 0.0);
}

#[test]
fn a_slider_can_be_dragged() {
    let (app, mut ui) = window(1.0);
    let volume = app.signal(5.0);
    let theme = Theme::default();
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Align, wadi_ui::Align::Start)
        .unwrap();
    let slider = theme
        .slider(tree, root, "Volume", &volume, 0.0..=10.0)
        .unwrap();
    tree.set(slider, Property::Width, Length::Px(116.0))
        .unwrap();
    ui.draw().unwrap();
    // The middle of the knob goes from 8 to 108. Holding it beside its middle moves nothing.
    ui.input(to(62.0, 11.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    assert!((volume.get() - 5.0).abs() < 1e-5);
    ui.input(to(72.0, 90.0));
    ui.draw().unwrap();
    assert!((volume.get() - 6.0).abs() < 1e-5);
    let knob = ui.tree().children(slider).unwrap()[1];
    let bounds = ui.bounds(knob).unwrap();
    assert!((bounds.x - 60.0).abs() < 1.0, "{bounds:?}");
    ui.input(to(900.0, 11.0));
    assert_eq!(volume.get(), 10.0);
    ui.input(to(-900.0, 11.0));
    assert_eq!(volume.get(), 0.0);
    ui.input(Input::ButtonUp(PRIMARY));
    ui.input(to(50.0, 11.0));
    assert_eq!(volume.get(), 0.0);
    // Beside the knob, it jumps there.
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    assert!((volume.get() - 4.2).abs() < 1e-5);
    ui.input(Input::PointerLeave);
    ui.input(to(100.0, 11.0));
    assert!((volume.get() - 4.2).abs() < 1e-5);
}

/// A page that is five times as high as its place, with a scrollbar beside it.
fn page_with_bar(ui: &mut Headless) -> (ElementId, ElementId, ElementId) {
    let tree = ui.tree_mut();
    let root = tree.root();
    let page = BoxStyle {
        grow: 1.0,
        direction: Direction::Column,
        ..BoxStyle::default()
    };
    let page = tree.add(root, page).unwrap();
    tree.set_scrollable(page, true).unwrap();
    let content = tree.add(page, px(50.0, 1000.0)).unwrap();
    let bar = Theme::default().scrollbar(tree, root, page).unwrap();
    (page, content, bar)
}

#[test]
fn a_scrollbar_can_be_dragged() {
    let (_, mut ui) = window(1.0);
    let (_, content, bar) = page_with_bar(&mut ui);
    ui.draw().unwrap();
    let thumb = ui.tree().children(bar).unwrap()[0];
    let place = |ui: &Headless| {
        let bounds = ui.bounds(thumb).unwrap();
        let content = ui.bounds(content).unwrap();
        (bounds.y, bounds.height, content.y)
    };
    let x = f64::from(ui.bounds(thumb).unwrap().x) + 3.0;
    assert_eq!(place(&ui), (0.0, 40.0, 0.0));
    // The wheel moves it, and does so over the bar too.
    ui.input(to(20.0, 20.0));
    ui.input(Input::Scroll(Scroll {
        y: 400.0,
        ..Scroll::default()
    }));
    ui.draw().unwrap();
    assert_eq!(place(&ui), (80.0, 40.0, -400.0));
    // Whoever holds it does not move it yet.
    ui.input(to(x, 90.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    ui.draw().unwrap();
    assert_eq!(place(&ui), (80.0, 40.0, -400.0));
    ui.input(to(x + 90.0, 110.0));
    ui.draw().unwrap();
    assert_eq!(place(&ui), (100.0, 40.0, -500.0));
    ui.input(to(x, 1000.0));
    ui.draw().unwrap();
    assert_eq!(place(&ui), (160.0, 40.0, -800.0));
    ui.input(Input::ButtonUp(PRIMARY));
    ui.input(to(x, 20.0));
    ui.draw().unwrap();
    assert_eq!(place(&ui), (160.0, 40.0, -800.0));
    // Beside the thumb, its middle goes there.
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    ui.input(Input::ButtonUp(PRIMARY));
    ui.draw().unwrap();
    assert_eq!(place(&ui), (0.0, 40.0, 0.0));
    // The same place again, after somebody scrolled away.
    ui.input(to(20.0, 20.0));
    ui.input(Input::Scroll(Scroll {
        y: 400.0,
        ..Scroll::default()
    }));
    ui.input(to(x, 20.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    ui.input(Input::ButtonUp(PRIMARY));
    ui.draw().unwrap();
    assert_eq!(place(&ui), (0.0, 40.0, 0.0));
    // It follows the content again.
    ui.input(Input::Scroll(Scroll {
        y: 200.0,
        ..Scroll::default()
    }));
    ui.input(to(20.0, 20.0));
    ui.input(Input::Scroll(Scroll {
        y: 200.0,
        ..Scroll::default()
    }));
    ui.draw().unwrap();
    let (y, _, content) = place(&ui);
    assert!(y > 0.0 && content <= -200.0, "{y} {content}");
}

#[test]
fn a_jump_in_a_list_of_mixed_heights_takes_one_picture() {
    let (_, mut ui) = window(1.0);
    let tree = ui.tree_mut();
    let style = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let list = tree.add(tree.root(), style).unwrap();
    let items: std::rc::Rc<[usize]> = (0..100_000).collect();
    let row = |tree: &mut Tree, row, number: &Derived<usize>| {
        let high = [4.0, 30.0, 170.0][number.get() * 7919 % 101 % 3];
        tree.set(row, Property::Height, Length::Px(high))
    };
    tree.bind_long_list(list, move || items.clone(), |number| *number, row)
        .unwrap();
    let place = tree.scrolled(list).unwrap();
    ui.draw().unwrap();
    let mut late = Vec::new();
    for step in 0..100 {
        let position = (step * 37 % 100) as f32 / 100.0 + 0.003;
        ui.tree_mut().scroll_to(list, position).unwrap();
        ui.draw().unwrap();
        if (place.get().position - position).abs() > 0.00002 {
            late.push(position);
        }
    }
    assert!(late.len() <= 2, "{late:?}");
}

#[test]
fn the_thumb_stays_with_the_pointer_while_a_list_looks_for_the_place() {
    let (_, mut ui) = window(1.0);
    let tree = ui.tree_mut();
    let root = tree.root();
    let style = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let list = tree.add(root, style).unwrap();
    let items: std::rc::Rc<[usize]> = (0..60_000).collect();
    let row = |tree: &mut Tree, row, number: &Derived<usize>| {
        // An estimate from the rows of one part is wrong in the next one.
        let high = [2.0, 500.0, 30.0][number.get() / 5000 % 3];
        tree.set(row, Property::Height, Length::Px(high))
    };
    tree.bind_long_list(list, move || items.clone(), |number| *number, row)
        .unwrap();
    let bar = Theme::default().scrollbar(tree, root, list).unwrap();
    ui.draw().unwrap();
    let thumb = ui.tree().children(bar).unwrap()[0];
    let bounds = ui.bounds(thumb).unwrap();
    let x = f64::from(bounds.x) + 3.0;
    ui.input(to(x, f64::from(bounds.height) / 2.0));
    ui.input(Input::ButtonDown(PRIMARY, Duration::ZERO));
    for step in 0..40 {
        let y = 20.0 + f64::from(step * 13 % 40) * 4.0;
        ui.input(to(x, y));
        // Only one picture, although the list can need more to get there.
        ui.draw().unwrap();
        let bounds = ui.bounds(thumb).unwrap();
        let middle = f64::from(bounds.y + bounds.height / 2.0);
        assert!((middle - y).abs() <= 1.0, "{middle}, not {y}");
    }
}

#[test]
fn a_scrollbar_with_nothing_to_do_cannot_be_seen() {
    let (_, mut ui) = window(1.0);
    let (page, content, bar) = page_with_bar(&mut ui);
    let height = Property::Height;
    ui.tree_mut()
        .set(content, height, Length::Px(200.0))
        .unwrap();
    ui.draw().unwrap();
    let thumb = ui.tree().children(bar).unwrap()[0];
    let opacity = |ui: &Headless| ui.tree().style(thumb).unwrap().opacity;
    assert_eq!(opacity(&ui), 0.0);
    let bounds = ui.bounds(bar).unwrap();
    click(&mut ui, f64::from(bounds.x) + 5.0, 150.0);
    ui.draw().unwrap();
    assert_eq!(ui.bounds(content).unwrap().y, 0.0);
    ui.tree_mut()
        .set(content, height, Length::Px(100_000.0))
        .unwrap();
    ui.draw().unwrap();
    assert_eq!(opacity(&ui), 1.0);
    assert_eq!(ui.bounds(thumb).unwrap().height, 24.0);
    // Without something that scrolls, there is none.
    let tree = ui.tree_mut();
    let root = tree.root();
    let count = tree.len();
    let refused = Theme::default().scrollbar(tree, page, root);
    assert_eq!(refused, Err(TreeError::CannotScroll));
    assert_eq!(tree.len(), count);
}

#[test]
fn a_disabled_button_does_nothing() {
    let (app, mut ui) = window(1.0);
    let is_locked = app.signal(false);
    let tree = ui.tree_mut();
    let button = Theme::default().button(tree, tree.root(), "Lock").unwrap();
    tree.bind(
        button,
        Property::Disabled,
        is_locked.map(|is_locked| *is_locked),
    )
    .unwrap();
    let lock = is_locked.clone();
    tree.on_click(button, move || {
        lock.update(|is_locked| *is_locked = !*is_locked)
    })
    .unwrap();
    ui.draw().unwrap();
    click(&mut ui, 10.0, 10.0);
    assert!(is_locked.get());
    ui.draw().unwrap();
    assert_eq!(ui.tree().focused(), None);
    assert_eq!(ui.tree().style(button).unwrap().opacity, 0.45);
    click(&mut ui, 10.0, 10.0);
    assert!(is_locked.get());
}

#[test]
fn an_element_that_does_not_fit_leaves_nothing() {
    let (_, mut ui) = window(1.0);
    let tree = ui.tree_mut();
    let mut parent = tree.root();
    while let Ok(child) = tree.add(parent, BoxStyle::default()) {
        parent = child;
    }
    let parent = tree.parent(parent).unwrap().unwrap();
    let before = tree.len();
    assert!(Theme::default().button(tree, parent, "Deep").is_err());
    assert_eq!(tree.len(), before);
}

#[test]
fn the_ring_stays_inside_of_a_clip() {
    let (_, mut ui) = window(1.0);
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Align, wadi_ui::Align::Start)
        .unwrap();
    let list = BoxStyle {
        clip: true,
        direction: Direction::Column,
        ..px(100.0, 50.0)
    };
    let list = tree.add(root, list).unwrap();
    let rows = [(); 3].map(|()| {
        let row = tree.add(list, px(100.0, 30.0)).unwrap();
        tree.set_focusable(row, true).unwrap();
        row
    });
    ui.input(Input::Active(true));
    ui.input(key(KeyCode::Tab));
    ui.draw().unwrap();
    let ring = Some([38, 110, 230, 255]);
    let nothing = Some([0, 0, 0, 0]);
    let look = |ui: &Headless, points: &[(u32, u32)]| -> Vec<_> {
        points
            .iter()
            .map(|(x, y)| ui.picture().pixel(*x, *y))
            .collect()
    };
    // All four sides, although there is no room beside the row and above it.
    let sides = [(0, 15), (99, 15), (50, 0), (50, 33)];
    assert_eq!(look(&ui, &sides), [ring; 4]);
    assert_eq!(look(&ui, &[(50, 15), (101, 15), (50, 34)]), [nothing; 3]);
    // A row that can be seen in part has one around this part.
    ui.input(key(KeyCode::Tab));
    ui.draw().unwrap();
    let sides = [(0, 40), (99, 40), (50, 27), (50, 49)];
    assert_eq!(look(&ui, &sides), [ring; 4]);
    // The last one cannot be seen at all.
    ui.input(key(KeyCode::Tab));
    ui.draw().unwrap();
    assert_eq!(ui.tree().focused(), Some(rows[2]));
    assert_eq!(look(&ui, &sides), [nothing; 4]);
}

#[test]
fn the_focus_leaves_what_becomes_invisible() {
    let (_, mut ui) = window(1.0);
    let [first, inner, second] = boxes(&mut ui);
    let log = Log::default();
    for (element, name) in [(inner, "inner"), (second, "second")] {
        ui.tree_mut().set_focusable(element, true).unwrap();
        listen(&mut ui, &log, element, name, Reply::Pass);
    }
    ui.input(Input::Active(true));
    ui.tree_mut().focus(Some(inner)).unwrap();
    ui.tree_mut().set(first, Property::Opacity, 0.0).unwrap();
    // Before the next frame somebody can still see it, but the key comes after the change.
    ui.input(key(KeyCode::Enter));
    assert_eq!(log.take(), ["second down Enter false", "second click"]);
    assert_eq!(ui.tree().focused(), Some(second));
    assert!(ui.tree_mut().focus(Some(inner)).is_err());
    // Without a key, a frame is enough.
    ui.tree_mut().set(first, Property::Opacity, 1.0).unwrap();
    ui.tree_mut().set(second, Property::Opacity, 0.0).unwrap();
    ui.draw().unwrap();
    assert_eq!(ui.tree().focused(), Some(inner));
}

#[test]
fn a_new_outline_counts_for_a_pointer_that_stands_still() {
    let (_, mut ui) = window(1.0);
    let [_, _, second] = boxes(&mut ui);
    let log = Log::default();
    listen(&mut ui, &log, second, "second", Reply::Pass);
    ui.input(to(101.0, 1.0));
    assert_eq!(ui.draw(), Ok(false));
    log.take();
    let slanted = [(0.5, 0.0), (1.0, 0.0), (0.5, 1.0), (0.0, 1.0)];
    ui.tree_mut().set_outline(second, &slanted).unwrap();
    assert_eq!(ui.draw(), Ok(false));
    assert_eq!(log.take(), ["second leave"]);
}

/// Scattered, so that a mixture of two of these does not look like a third one.
fn color_of(index: usize) -> Color {
    let mut random = Random(index as u64);
    let [r, g, b] = [(); 3].map(|()| random.below(256) as u8);
    Color::rgb(r, g, b)
}

/// Every element has a colour of its own, so the picture says who is where.
#[test]
fn what_can_be_seen_is_what_the_pointer_finds() {
    let seeds = std::env::var("WADI_UI_SEEDS").ok();
    let seeds = seeds.map_or(60, |seeds| seeds.parse().expect("a number of seeds"));
    let mut compared = 0;
    for seed in 0..seeds {
        let mut random = Random(seed);
        let scale = random.pick(&[1.0, 1.25, 1.6]);
        let (_, mut ui) = window(scale);
        let found = Rc::new(Cell::new(None));
        let mut elements = vec![ui.tree().root()];
        while elements.len() < 40 {
            let parent = random.pick(&elements);
            let color = color_of(elements.len());
            let style = random_style(&mut random);
            let style = BoxStyle {
                background: color,
                border_color: color,
                shadow: Shadow::default(),
                opacity: if style.opacity > 0.0 { 1.0 } else { 0.0 },
                ..style
            };
            if let Ok(element) = ui.tree_mut().add(parent, style) {
                elements.push(element);
            }
        }
        for (index, element) in elements.iter().enumerate() {
            let found = Rc::clone(&found);
            let find = move |event: &Event| {
                if matches!(event, Event::Move(_)) {
                    found.set(Some(index));
                }
                Reply::Stop
            };
            ui.tree_mut().on_event(*element, find).unwrap();
        }
        ui.draw().unwrap();
        if seed % 2 == 0 {
            for element in &elements {
                if random.below(3) == 0 {
                    ui.tree_mut().set_scrollable(*element, true).unwrap();
                }
            }
            ui.draw().unwrap();
            for element in &elements {
                // Refused if it does not scroll.
                let position = random.below(101) as f32 / 100.0;
                let _ = ui.tree_mut().scroll_to(*element, position);
            }
            ui.draw().unwrap();
        }
        let (width, height) = ui.viewport().physical_size();
        for _ in 0..500 {
            let (x, y) = (random.below(width as usize), random.below(height as usize));
            let [r, g, b, a] = ui.picture().pixel(x as u32, y as u32).unwrap();
            // The root is transparent, and the edges of round corners are a mixture.
            let is_it = |index: &usize| color_of(*index) == Color::rgba(r, g, b, a);
            let shown = match a {
                0 => Some(0),
                _ => (1..elements.len()).find(is_it),
            };
            let Some(shown) = shown else {
                continue;
            };
            // The middle of the pixel.
            let logical = |at: usize| (at as f64 + 0.5) / scale;
            ui.input(to(logical(x), logical(y)));
            assert_eq!(
                found.take(),
                Some(shown),
                "seed {seed}, scale {scale}, pixel {x}, {y}"
            );
            compared += usize::from(shown > 0);
        }
    }
    assert!(compared > seeds as usize * 25, "only {compared} pixels");
}

#[test]
fn a_field_shows_the_focus_with_its_border() {
    let (app, mut ui) = window(1.0);
    let text = app.signal("one two".to_owned());
    let look = Look::default();
    let theme = Theme::default();
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Align, Align::Start).unwrap();
    let field = theme.field(tree, root, "Title", &text, Field::default());
    let field = field.unwrap();
    assert_eq!(tree.role(field), Ok(Role::TextField));
    assert_eq!(tree.name(field), Ok(Some("Title")));
    ui.draw().unwrap();
    let border = |ui: &Headless| ui.tree().style(field).unwrap().border_color;
    assert_eq!(border(&ui), look.track);
    ui.input(Input::Active(true));
    ui.input(Input::PointerMove { x: 30.0, y: 10.0 });
    for _ in 0..2 {
        ui.input(Input::ButtonDown(Button::Primary, ui.now()));
        ui.input(Input::ButtonUp(Button::Primary));
    }
    ui.draw().unwrap();
    assert_eq!(border(&ui), look.accent);
    assert_eq!(ui.cursor(), Cursor::Text);
    // Tests of applications can look at what was copied, and paste something else.
    assert_eq!(ui.clipboard(Clipboard::Selected), Some(&"one".into()));
    assert_eq!(ui.clipboard(Clipboard::Copied), None);
    ui.set_clipboard(Clipboard::Copied, "three\n");
    ui.input(Input::Modifiers(Modifiers::CTRL));
    for letter in ['v', 'a', 'x'] {
        let (code, latin) = (KeyCode::Character(letter), Some(letter));
        ui.input(Input::KeyDown(Key { code, latin }));
    }
    assert_eq!(ui.clipboard(Clipboard::Copied), Some(&"three two".into()));
    assert_eq!(text.get(), "");
}
