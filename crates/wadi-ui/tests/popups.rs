//! Popups, windows with a shadow, and monitors, on a compositor that lives in the test.

#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;
#[path = "../../../tests/support/session.rs"]
mod session;

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Duration;

use compositor::{ACTIVATED, EVERYTHING, FULLSCREEN, Offer, Screen};
use random::Random;
use session::{Session, options};
use wadi_ui::{
    Align, App, BoxStyle, Color, ElementId, Headless, Insets, KeyCode, Length, Menu, PopupOptions,
    Property, Shadow, Shortcut, Side, TextStyle, Theme, Tree, Window, WindowOptions,
};

const PAPER: Color = Color::rgb(244, 241, 234);
const INK: Color = Color::rgb(20, 20, 30);
const SHADOW: Shadow = Shadow {
    x: 0.0,
    y: 4.0,
    blur: 16.0,
    color: Color::rgba(0, 0, 0, 90),
};

const ESCAPE: u32 = 1;
const ENTER: u32 = 28;

/// A window of 200 times 100 pixels with a button of 40 times 20 at a chosen place.
fn with_button(session: &mut Session, x: f32, y: f32) -> (Window, ElementId) {
    let window = session.open(&options(200, 100));
    let button = window.tree(|tree| {
        let page = BoxStyle {
            background: PAPER,
            align: Align::Start,
            padding: Insets {
                left: x,
                top: y,
                ..Insets::default()
            },
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), page).unwrap();
        tree.add(tree.root(), fixed(40.0, 20.0, INK)).unwrap()
    });
    session.settle();
    (window, button)
}

fn fixed(width: f32, height: f32, background: Color) -> BoxStyle {
    BoxStyle {
        width: Length::Px(width),
        height: Length::Px(height),
        shrink: 0.0,
        background,
        ..BoxStyle::default()
    }
}

fn content(tree: &mut Tree) {
    let card = BoxStyle {
        padding: Insets::symmetric(9.0, 5.0),
        radius: 6.0,
        background: PAPER,
        shadow: SHADOW,
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), card).unwrap();
    tree.add_label(tree.root(), "Rename the note", TextStyle::default())
        .unwrap();
}

/// Somebody clicks in a window, which gives the right to open a menu.
fn click(session: &mut Session, index: usize, x: f64, y: f64) {
    let desk = &mut session.compositor.desk;
    desk.point_at(index, x, y);
    desk.button(true);
    desk.button(false);
    session.settle();
}

fn press_key(session: &mut Session, key: u32) {
    session.compositor.desk.key(key, true);
    session.compositor.desk.key(key, false);
    session.settle();
}

/// The left, top, right and bottom sides.
fn sides([x, y, width, height]: [i32; 4]) -> [i32; 4] {
    [x, y, x + width, y + height]
}

#[test]
fn a_popup_shows_its_content_and_a_shadow_around_it() {
    for (scale, fractional) in [(120, true), (150, true), (192, true), (240, false)] {
        let mut session = Session::new(Offer {
            fractional,
            ..EVERYTHING
        });
        let (window, button) = with_button(&mut session, 50.0, 40.0);
        session.compositor.desk.rescale(0, scale);
        click(&mut session, 0, 5.0, 5.0);
        let popup = window.open_popup(PopupOptions::beside(button));
        popup.tree(content);
        session.settle();
        let sheet = &session.compositor.desk.surfaces[1];
        assert_eq!(popup.counters().frames, 1);

        // The same as without a compositor, at its natural size.
        let viewport = popup.viewport();
        assert_eq!(viewport.scale(), f64::from(scale) / 120.0);
        let mut ui = Headless::new(&session.app, viewport);
        content(ui.tree_mut());
        ui.show_shadow(true);
        ui.draw().unwrap();
        let mut pixels = ui.picture().pixels.to_vec();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        assert!(sheet.screen == pixels);

        // 20 pixels for the blur, moved by 4.
        let (width, height) = viewport.logical_size();
        let window = [20, 16, width as i32, height as i32];
        assert_eq!(sheet.geometry, Some(window));
        assert_eq!(sheet.input, Some(vec![window]));
        assert!(!sheet.is_opaque && sheet.has_grab);
        let beside = session.compositor.desk.window_of(1);
        assert_eq!(beside[..2], [50, 60]);
    }
}

#[test]
fn a_popup_stays_on_the_screen_and_beside_its_element() {
    let sides_and_aligns = [Side::Above, Side::Below, Side::Left, Side::Right].map(|side| {
        [Align::Start, Align::Center, Align::End, Align::Stretch].map(|align| (side, align))
    });
    let mut flipped = 0;
    // The button is in the middle of its window, near an edge, and in two corners.
    for (b_x, b_y) in [(50, 40), (158, 3), (0, 0), (160, 80)] {
        let mut session = Session::new(EVERYTHING);
        let (window, button) = with_button(&mut session, b_x as f32, b_y as f32);
        session.compositor.desk.screen = [100, 50, 600, 400];
        // The window is in every corner, at every edge and in the middle, and partly outside.
        for x in [40, 100, 300, 500, 560] {
            for y in [10, 50, 200, 350, 400] {
                session.compositor.desk.surfaces[0].at = (x, y);
                for (side, align) in sides_and_aligns.into_iter().flatten() {
                    let popup = window.open_popup(PopupOptions {
                        side,
                        align,
                        gap: 6,
                        ..PopupOptions::beside(button)
                    });
                    popup.tree(|tree| {
                        tree.set_style(tree.root(), fixed(90.0, 70.0, PAPER))
                            .unwrap();
                    });
                    session.settle();
                    let index = session.compositor.desk.popups()[0];
                    let [left, top, right, bottom] =
                        sides(session.compositor.desk.window_of(index));
                    let context = format!(
                        "{side:?} {align:?} of a window at {x}, {y}, button at {b_x}, {b_y}"
                    );
                    assert_eq!((right - left, bottom - top), (90, 70), "{context}");
                    assert!(left >= 100 && top >= 50, "{context}: {left}, {top}");
                    assert!(
                        right <= 700 && bottom <= 450,
                        "{context}: {right}, {bottom}"
                    );
                    // The button, with the gap around it.
                    let [b_left, b_top, b_right, b_bottom] = sides([x + b_x, y + b_y, 40, 20]);
                    let ways = [
                        b_top - bottom,
                        top - b_bottom,
                        b_left - right,
                        left - b_right,
                    ];
                    let (wanted, other) = match side {
                        Side::Above => (ways[0], ways[1]),
                        Side::Below => (ways[1], ways[0]),
                        Side::Left => (ways[2], ways[3]),
                        Side::Right => (ways[3], ways[2]),
                    };
                    let is_seen = b_left >= 100 && b_top >= 50 && b_right <= 700 && b_bottom <= 450;
                    let is_beside = wanted == 6 || other == 6;
                    assert!(is_beside || !is_seen, "{context}: {ways:?}");
                    flipped += u32::from(other == 6);
                    popup.close();
                }
            }
        }
    }
    assert!(flipped > 20, "{flipped}");
}

#[test]
fn a_popup_without_room_gets_smaller() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    session.compositor.desk.screen = [0, 0, 200, 100];
    let popup = window.open_popup(PopupOptions::beside(button));
    popup.tree(|tree| {
        tree.set_style(tree.root(), fixed(300.0, 90.0, PAPER))
            .unwrap()
    });
    session.settle();
    assert_eq!(popup.viewport().logical_size(), (200, 90));
    assert_eq!(session.compositor.desk.window_of(1), [0, 10, 200, 90]);
}

#[test]
fn a_popup_follows_its_content_and_its_element() {
    for windows in [2, 6] {
        let mut session = Session::new(Offer {
            windows,
            ..EVERYTHING
        });
        let (window, button) = with_button(&mut session, 50.0, 40.0);
        let popup = window.open_popup(PopupOptions {
            align: Align::Stretch,
            ..PopupOptions::beside(button)
        });
        let root = popup.tree(|tree| {
            tree.set_style(tree.root(), fixed(10.0, 30.0, PAPER))
                .unwrap();
            tree.root()
        });
        session.settle();
        // At least as wide as the button.
        assert_eq!(popup.viewport().logical_size(), (40, 30));
        let grow = |size: f32| {
            popup.tree(|tree| tree.set(root, Property::Width, Length::Px(size)).unwrap());
        };
        grow(70.0);
        session.settle();
        assert_eq!(popup.viewport().logical_size(), (70, 30));
        window.tree(|tree| tree.set(button, Property::Width, Length::Px(80.0)).unwrap());
        session.settle();
        assert_eq!(popup.viewport().logical_size(), (80, 30));
        // Old compositors leave it where it is.
        let moves = session.compositor.desk.surfaces[1].moves;
        assert_eq!(moves, if windows == 2 { 0 } else { 2 });

        // At rest nobody says anything.
        let (requests, wakeups) = (session.compositor.desk.requests, session.app.wakeups());
        session.app.turn(Some(Duration::from_millis(50))).unwrap();
        session.compositor.turn();
        assert_eq!(session.compositor.desk.requests, requests);
        assert_eq!(session.app.wakeups(), wakeups + 1);

        window.tree(|tree| tree.remove(button).unwrap());
        session.settle();
        assert!(!popup.is_open());
    }
}

#[test]
fn a_popup_can_be_at_a_point() {
    let mut session = Session::new(EVERYTHING);
    let (window, _) = with_button(&mut session, 50.0, 40.0);
    session.compositor.desk.surfaces[0].at = (300, 200);
    let root = window.tree(|tree| tree.root());
    let popup = window.open_popup(PopupOptions {
        point: Some((120.4, 33.0)),
        ..PopupOptions::beside(root)
    });
    popup.tree(content);
    session.settle();
    assert_eq!(session.compositor.desk.window_of(1)[..2], [420, 234]);
}

/// A chain of menus. Each one is beside the root of the one before.
fn chain(session: &mut Session, window: &Window, button: ElementId) -> [Window; 3] {
    click(session, 0, 60.0, 50.0);
    let open = |session: &mut Session, below: &Window, at: ElementId| {
        let popup = below.open_popup(PopupOptions {
            side: Side::Right,
            ..PopupOptions::beside(at)
        });
        popup.tree(content);
        session.settle();
        popup
    };
    let root = |window: &Window| window.tree(|tree| tree.root());
    let first = open(session, window, button);
    let second = open(session, &first, root(&first));
    let third = open(session, &second, root(&second));
    [first, second, third]
}

fn are_open(windows: &[Window]) -> Vec<bool> {
    windows.iter().map(Window::is_open).collect()
}

#[test]
fn menus_close_when_somebody_wants_something_else() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    let clicks = Rc::new(Cell::new(0));
    let count = Rc::clone(&clicks);
    window.tree(|tree| {
        tree.on_click(button, move || count.set(count.get() + 1))
            .unwrap();
    });
    session.compositor.desk.type_into(0, &[]);
    let menus = chain(&mut session, &window, button);
    assert_eq!((are_open(&menus), clicks.get()), (vec![true; 3], 1));
    assert!(
        session.compositor.desk.surfaces[1..]
            .iter()
            .all(|sheet| sheet.has_grab)
    );

    // Escape closes the last one, and the keyboard goes back by one.
    press_key(&mut session, ESCAPE);
    assert_eq!(are_open(&menus), [true, true, false]);
    // A click inside of a menu closes nothing by itself.
    click(&mut session, 1, 30.0, 25.0);
    assert_eq!(are_open(&menus), [true, true, false]);
    // A click on the window closes all, and does nothing else: the button is not used.
    click(&mut session, 0, 60.0, 50.0);
    assert_eq!((are_open(&menus), clicks.get()), (vec![false; 3], 1));
    click(&mut session, 0, 60.0, 50.0);
    assert_eq!(clicks.get(), 2);

    // Another application gets the click.
    let menus = chain(&mut session, &window, button);
    session.compositor.desk.dismiss();
    session.settle();
    assert_eq!(are_open(&menus), [false; 3]);

    // Another menu takes its place. Only what it belongs to stays.
    let menus = chain(&mut session, &window, button);
    let root = menus[0].tree(|tree| tree.root());
    let other = menus[0].open_popup(PopupOptions::beside(root));
    session.settle();
    assert_eq!(
        (are_open(&menus), other.is_open()),
        (vec![true, false, false], true)
    );

    window.close();
    assert!(!other.is_open() && !menus[0].is_open());
    session.compositor.turn();
    assert_eq!(session.compositor.desk.mistakes, [""; 0]);
    assert!(
        session
            .compositor
            .desk
            .surfaces
            .iter()
            .all(|sheet| !sheet.exists)
    );
}

#[test]
fn a_compositor_can_close_a_popup_at_any_time() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    session.settle();
    let log = Rc::new(RefCell::new(Vec::new()));
    let open = |name: &'static str| {
        let popup = window.open_popup(PopupOptions::beside(button));
        popup.tree(content);
        let log = Rc::clone(&log);
        popup.on_closed(move || log.borrow_mut().push(name));
        popup
    };
    // Its first request arrived, but it never got a size.
    let popup = open("early");
    session.app.turn(Some(Duration::ZERO)).unwrap();
    session.compositor.turn();
    session.compositor.desk.dismiss();
    session.settle();
    assert!(!popup.is_open() && *log.borrow() == ["early"]);
    // It is closed before the compositor heard of it.
    let popup = open("never");
    popup.close();
    assert_eq!(*log.borrow(), ["early"]);
    session.settle();
    assert_eq!(*log.borrow(), ["early", "never"]);
    // Both sides close it at the same time.
    let popup = open("both");
    session.settle();
    session.compositor.desk.dismiss();
    session.compositor.turn();
    popup.close();
    popup.close();
    session.settle();
    assert_eq!(*log.borrow(), ["early", "never", "both"]);
    // On a popup that is closed, everything is a popup that is closed.
    let nested = popup.open_popup(PopupOptions::beside(button));
    let late = Rc::clone(&log);
    nested.on_closed(move || late.borrow_mut().push("nested"));
    session.settle();
    assert!(!nested.is_open());
    assert_eq!(*log.borrow(), ["early", "never", "both", "nested"]);

    // The last thing that happens to an application.
    let last = open("last");
    session.settle();
    window.on_closed({
        let log = Rc::clone(&log);
        move || log.borrow_mut().push("window")
    });
    session.compositor.desk.request_close(0);
    session.compositor.turn();
    assert_eq!(session.app.run(), Ok(()));
    assert!(!last.is_open());
    assert_eq!(log.borrow()[4..], ["last", "window"]);
}

#[test]
fn a_popup_waits_for_the_first_picture_of_its_window() {
    let mut session = Session::new(EVERYTHING);
    let window = session.app.open(&options(200, 100)).unwrap();
    let root = window.tree(|tree| tree.root());
    let popup = window.open_popup(PopupOptions::beside(root));
    popup.tree(content);
    session.settle();
    assert_eq!(session.compositor.desk.surfaces.len(), 1);
    session.compositor.desk.configure(0, 0, 0, &[]);
    session.settle();
    assert_eq!(session.compositor.desk.popups(), [1]);
    assert_eq!(popup.counters().frames, 1);
}

/// Without a click before, no compositor gives the keyboard to a popup.
#[test]
fn a_menu_that_nobody_asked_for_still_works() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    session.compositor.desk.type_into(0, &[]);
    let keys = Rc::new(Cell::new(0));
    let open = || {
        let popup = window.open_popup(PopupOptions::beside(button));
        popup.tree(|tree| {
            let item = tree.add(tree.root(), fixed(20.0, 20.0, INK)).unwrap();
            tree.set_focusable(item, true).unwrap();
            tree.focus(Some(item)).unwrap();
            let count = Rc::clone(&keys);
            tree.on_click(item, move || count.set(count.get() + 1))
                .unwrap();
        });
        popup
    };
    session.settle();
    let popup = open();
    session.settle();
    session.compositor.desk.type_elsewhere(0);
    session.settle();
    assert!(!popup.is_open());

    session.compositor.desk.type_into(0, &[]);
    session.settle();
    let popup = open();
    session.settle();
    assert!(!session.compositor.desk.surfaces[2].has_grab);
    let states = popup.tree(|tree| tree.states(tree.focused().unwrap()).unwrap());
    assert!(states.get().focused);
    press_key(&mut session, ENTER);
    assert_eq!(keys.get(), 1);
    press_key(&mut session, ESCAPE);
    assert!(!popup.is_open());
}

#[test]
fn a_hint_is_in_nobodys_way() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    let clicks = Rc::new(Cell::new(0));
    let count = Rc::clone(&clicks);
    window.tree(|tree| {
        tree.on_click(button, move || count.set(count.get() + 1))
            .unwrap();
        let count = Rc::clone(&clicks);
        let shortcut = Shortcut {
            modifiers: Default::default(),
            key: KeyCode::Escape,
        };
        tree.on_shortcut(shortcut, move || count.set(count.get() + 10));
    });
    session.compositor.desk.type_into(0, &[]);
    click(&mut session, 0, 60.0, 50.0);
    let hint = window.open_popup(PopupOptions {
        takes_input: false,
        max_width: Some(60),
        ..PopupOptions::beside(button)
    });
    hint.tree(content);
    session.settle();
    let sheet = &session.compositor.desk.surfaces[1];
    assert_eq!(
        (sheet.input.as_deref(), sheet.has_grab),
        (Some(&[][..]), false)
    );
    // Its text wraps.
    let (width, height) = hint.viewport().logical_size();
    assert!(width == 60 && height > 35, "{width} {height}");
    click(&mut session, 0, 60.0, 50.0);
    press_key(&mut session, ESCAPE);
    assert_eq!((clicks.get(), hint.is_open()), (12, true));
    // A menu has nothing to do with it.
    let menu = window.open_popup(PopupOptions::beside(button));
    session.settle();
    assert!(hint.is_open() && menu.is_open());
    click(&mut session, 0, 60.0, 50.0);
    assert!(hint.is_open() && !menu.is_open());
}

#[test]
fn a_thousand_popups_leave_nothing_behind() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    session.settle();
    let owned = Rc::new(());
    let signal = session.app.signal(0);
    let closed = Rc::new(Cell::new(0));
    for round in 0..1000 {
        let popup = window.open_popup(PopupOptions::beside(button));
        // Everything in it knows the popup itself, which is what applications write.
        let (this, held) = (popup.clone(), Rc::clone(&owned));
        popup.tree(|tree| {
            content(tree);
            let root = tree.root();
            let number = signal.clone();
            tree.bind(root, Property::Height, move || {
                Length::Px(20.0 + (number.get() % 2) as f32)
            })
            .unwrap();
            let click = move || {
                let _ = &held;
                this.close();
            };
            tree.on_click(root, click).unwrap();
        });
        let count = Rc::clone(&closed);
        popup.on_closed(move || count.set(count.get() + 1));
        if round % 10 < 8 {
            session.settle();
        }
        let index = session.compositor.desk.popups().first().copied();
        match (round % 4, index) {
            (0, Some(_)) => session.compositor.desk.dismiss(),
            (1, Some(index)) => {
                let desk = &mut session.compositor.desk;
                desk.point_at(index, 30.0, 25.0);
                desk.button(true);
                desk.button(false);
            }
            _ => popup.close(),
        }
        signal.update(|n| *n += 1);
        session.settle();
        assert!(!popup.is_open(), "round {round}");
        if round % 100 == 0 {
            // They are gone, or this test would remember them all.
            assert!(
                session.compositor.desk.surfaces[1..]
                    .iter()
                    .all(|s| !s.exists)
            );
            session.compositor.desk.surfaces.truncate(1);
        }
    }
    assert_eq!((closed.get(), Rc::strong_count(&owned)), (1000, 1));
    let wakeups = session.app.wakeups();
    let requests = session.compositor.desk.requests;
    session.app.turn(Some(Duration::from_millis(100))).unwrap();
    session.compositor.turn();
    assert_eq!(session.app.wakeups(), wakeups + 1);
    assert_eq!(session.compositor.desk.requests, requests);
}

#[test]
fn a_window_can_draw_its_own_frame() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&WindowOptions {
        own_frame: true,
        ..options(100, 60)
    });
    window.tree(|tree| {
        let card = BoxStyle {
            background: PAPER,
            shadow: SHADOW,
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), card).unwrap();
    });
    session.settle();
    let state = |session: &Session| {
        let sheet = &session.compositor.desk.surfaces[0];
        (sheet.geometry, sheet.shown_size, sheet.is_opaque)
    };
    assert_eq!(
        state(&session),
        (Some([20, 16, 100, 60]), (140, 100), false)
    );
    assert_eq!(window.viewport().logical_size(), (100, 60));
    // In a corner of the screen or as large as it, there is no room for a shadow.
    session
        .compositor
        .desk
        .configure(0, 300, 200, &[FULLSCREEN, ACTIVATED]);
    session.settle();
    assert_eq!(state(&session), (Some([0, 0, 300, 200]), (300, 200), true));
    assert_eq!(session.compositor.desk.surfaces[0].input, None);
    session.compositor.desk.configure(0, 0, 0, &[]);
    session.settle();
    assert_eq!(
        state(&session),
        (Some([20, 16, 100, 60]), (140, 100), false)
    );
}

#[test]
fn blur_is_a_wish() {
    for blur in [true, false] {
        let mut session = Session::new(Offer { blur, ..EVERYTHING });
        let (window, button) = with_button(&mut session, 50.0, 40.0);
        session.settle();
        let popup = window.open_popup(PopupOptions::beside(button));
        popup.tree(content);
        popup.set_blur(true);
        session.settle();
        let area = |session: &Session, index: usize| -> i32 {
            let rows = &session.compositor.desk.surfaces[index].blur;
            rows.iter()
                .map(|[_, _, width, height]| width * height)
                .sum()
        };
        let (width, height) = popup.viewport().logical_size();
        let whole = (width * height) as i32;
        if !blur {
            assert_eq!(area(&session, 1), 0);
            continue;
        }
        // Without the corners.
        assert!((whole - 60..whole).contains(&area(&session, 1)));
        // It also works for a window that shows nothing new.
        let frames = window.counters().frames;
        window.set_blur(true);
        session.settle();
        assert_eq!(area(&session, 0), 200 * 100);
        window.set_blur(false);
        session.settle();
        assert_eq!((area(&session, 0), window.counters().frames), (0, frames));
    }
}

const DESK: Screen = Screen {
    name: "DP-1",
    pixels: (2560, 1600),
    size: (1600, 1000),
    at: (0, 0),
    is_turned: false,
};

#[test]
fn an_application_sees_the_monitors() {
    let app = App::without_system_fonts();
    let (mut compositor, socket) = compositor::Compositor::new(EVERYTHING);
    compositor.plug_monitor(DESK);
    compositor.during(|| app.connect_to(socket)).unwrap();
    let mut session = Session { app, compositor };
    // They are known before the first window.
    let monitors = session.app.monitors().unwrap();
    let first = monitors.get();
    assert_eq!(first.len(), 1);
    assert_eq!(
        (first[0].name.as_str(), first[0].size),
        ("DP-1", (1600, 1000))
    );
    assert_eq!((first[0].scale, first[0].position), (1.6, (0, 0)));
    assert_eq!(first[0].description, "The monitor DP-1");

    let window = session.open(&options(200, 100));
    window.tree(|tree| {
        let label = tree
            .add_label(tree.root(), "", TextStyle::default())
            .unwrap();
        let names = monitors.map(|all| {
            let names: Vec<_> = all.iter().map(|monitor| monitor.name.clone()).collect();
            names.join(", ")
        });
        tree.bind(label, Property::Text, names).unwrap();
    });
    let text = || {
        window.tree(|tree| {
            let label = tree.children(tree.root()).unwrap()[0];
            tree.text(label).unwrap().to_owned()
        })
    };
    session.settle();
    assert_eq!(text(), "DP-1");
    session.compositor.plug_monitor(Screen {
        name: "HDMI-A-1",
        pixels: (1920, 1080),
        size: (1920, 1080),
        at: (1600, 0),
        is_turned: false,
    });
    session.settle();
    assert_eq!(text(), "DP-1, HDMI-A-1");

    // The sizes are whole numbers, so 768 / 614 is not quite the scale.
    session.compositor.plug_monitor(Screen {
        name: "eDP-1",
        pixels: (1366, 768),
        size: (614, 1093),
        at: (3520, 0),
        is_turned: true,
    });
    session.settle();
    let turned = monitors.get()[2].clone();
    assert_eq!((turned.size, turned.scale), ((614, 1093), 1.25));
    session.compositor.unplug_monitor(2);
    session.settle();

    let projector = monitors.get()[1].id;
    window.set_fullscreen_on(projector);
    session.settle();
    let wish = |session: &Session| {
        let sheet = &session.compositor.desk.surfaces[0];
        (sheet.wants_fullscreen, sheet.wanted_monitor.clone())
    };
    assert_eq!(wish(&session), (true, Some("HDMI-A-1".to_owned())));

    // Somebody pulls the cable. The number is of no use any more, and does no harm.
    session.compositor.unplug_monitor(1);
    session.settle();
    assert_eq!(text(), "DP-1");
    window.set_fullscreen_on(projector);
    session.settle();
    assert_eq!(wish(&session), (true, None));
    session.compositor.unplug_monitor(0);
    session.settle();
    assert_eq!((text().as_str(), monitors.get().len()), ("", 0));
}

/// A function that runs while windows are drawn can close others.
#[test]
fn closing_a_window_does_not_make_another_one_wait() {
    let mut session = Session::new(EVERYTHING);
    let windows: Vec<_> = (0..4).map(|_| session.open(&options(20, 20))).collect();
    session.settle();
    let signal = session.app.signal(0);
    // Two before it, and itself.
    let old = windows[..3].to_vec();
    windows[2].tree(|tree| {
        let number = signal.clone();
        tree.bind(tree.root(), Property::Background, move || {
            if number.get() > 0 {
                old.iter().for_each(Window::close);
            }
            PAPER
        })
        .unwrap();
    });
    session.settle();
    let frames = windows[3].counters().frames;
    signal.set(1);
    let paint = |tree: &mut Tree| tree.set(tree.root(), Property::Background, INK).unwrap();
    windows[3].tree(paint);
    // A turn draws before it waits, and again after that. The wait can be long, so the first one
    // counts. A timer runs between them.
    let seen = Rc::new(Cell::new(0));
    let (last, now) = (windows[3].clone(), seen.clone());
    let look = move || now.set(last.counters().frames);
    session.app.after(Duration::ZERO, look);
    session.app.turn(Some(Duration::ZERO)).unwrap();
    assert_eq!(seen.get(), frames + 1);
    assert_eq!(are_open(&windows), [false, false, false, true]);
    session.settle();
}

/// Such as a menu that a timer opens. Some compositors would close it at once.
#[test]
fn a_press_on_another_window_does_not_help_a_menu() {
    let mut session = Session::new(EVERYTHING);
    let (first, button) = with_button(&mut session, 50.0, 40.0);
    let (_second, _) = with_button(&mut session, 50.0, 40.0);
    session.compositor.desk.type_into(1, &[]);
    for press in 0..2 {
        match press {
            0 => click(&mut session, 1, 5.0, 5.0),
            _ => press_key(&mut session, ENTER),
        }
        let menu = first.open_popup(PopupOptions::beside(button));
        menu.tree(content);
        session.settle();
        let index = session.compositor.desk.popups()[0];
        assert!(menu.is_open() && !session.compositor.desk.surfaces[index].has_grab);
        menu.close();
    }
    // A press in a menu is one on its window.
    click(&mut session, 0, 60.0, 50.0);
    let menu = first.open_popup(PopupOptions::beside(button));
    menu.tree(content);
    session.settle();
    let index = session.compositor.desk.popups()[0];
    click(&mut session, index, 30.0, 25.0);
    let more = menu.open_popup(PopupOptions::beside(menu.tree(|tree| tree.root())));
    session.settle();
    let index = session.compositor.desk.popups()[0];
    assert!(more.is_open() && session.compositor.desk.surfaces[index].has_grab);
    // But it is used up when they are closed. The next menu opens without it, and stays.
    menu.close();
    for press in [false, true] {
        if press {
            click(&mut session, 0, 60.0, 50.0);
        }
        let next = first.open_popup(PopupOptions::beside(button));
        session.settle();
        let index = session.compositor.desk.popups()[0];
        let has_grab = session.compositor.desk.surfaces[index].has_grab;
        assert_eq!((next.is_open(), has_grab), (true, press));
        next.close();
        session.settle();
    }
}

/// The first one takes the keyboard while the others still wait for their turn.
#[test]
fn a_chain_of_menus_can_open_at_once() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    session.compositor.desk.type_into(0, &[]);
    click(&mut session, 0, 60.0, 50.0);
    let mut menus = vec![window.open_popup(PopupOptions::beside(button))];
    for _ in 0..2 {
        let below = menus.last().unwrap();
        let root = below.tree(|tree| tree.root());
        menus.push(below.open_popup(PopupOptions::beside(root)));
    }
    session.settle();
    assert_eq!(are_open(&menus), [true; 3]);
    assert_eq!(session.compositor.desk.popups(), [3, 2, 1]);
    press_key(&mut session, ESCAPE);
    assert_eq!(are_open(&menus), [true, true, false]);
}

#[test]
fn a_panic_after_closing_does_not_stop_the_others() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    let popup = window.open_popup(PopupOptions::beside(button));
    let log = Rc::new(RefCell::new(Vec::new()));
    let (first, second) = (Rc::clone(&log), Rc::clone(&log));
    popup.on_closed(move || first.borrow_mut().push("popup"));
    popup.on_closed(|| panic!("on purpose"));
    window.on_closed(move || second.borrow_mut().push("window"));
    window.close();
    let app = session.app.clone();
    let turn = || app.turn(Some(Duration::ZERO)).map(drop);
    assert!(catch_unwind(AssertUnwindSafe(turn)).is_err());
    assert_eq!(*log.borrow(), ["popup"]);
    turn().unwrap();
    assert_eq!(*log.borrow(), ["popup", "window"]);
}

/// Somebody is faster than the compositor.
#[test]
fn a_menu_can_close_before_it_shows_up() {
    let mut session = Session::new(EVERYTHING);
    let (window, button) = with_button(&mut session, 50.0, 40.0);
    session.compositor.desk.type_into(0, &[]);
    session.settle();
    let first = window.open_popup(PopupOptions::beside(button));
    first.tree(content);
    let second = first.open_popup(PopupOptions::beside(first.tree(|tree| tree.root())));
    second.tree(content);
    session.compositor.desk.key(ESCAPE, true);
    session.compositor.desk.key(ESCAPE, false);
    session.settle();
    assert_eq!(are_open(&[first, second]), [true, false]);
    assert_eq!(session.compositor.desk.popups().len(), 1);
}

fn random_one<'a>(popups: &'a [Window], random: &mut Random) -> &'a Window {
    &popups[random.below(popups.len())]
}

/// The application, the compositor and somebody at the desk all do something at any time. The
/// compositor of the test knows the rules of the protocol, and says who broke one.
#[test]
fn random_popups_break_no_rule() {
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(60, |seeds| seeds.parse().unwrap());
    let mut most = 0;
    for seed in 0..seeds {
        let mut random = Random(seed);
        let mut session = Session::new(EVERYTHING);
        // A menu that scrolls to an entry would take longer than the session waits.
        session.app.reduce_motion(true);
        let (window, mut button) = with_button(&mut session, 50.0, 40.0);
        session.compositor.desk.type_into(0, &[]);
        session.compositor.desk.is_hasty = true;
        let owned = Rc::new(());
        let mut popups: Vec<Window> = Vec::new();
        for step in 0..80 {
            popups.retain(Window::is_open);
            if !window.is_open() {
                break; // Somebody chose that in a menu.
            }
            most = most.max(popups.len());
            let below = match random.below(popups.len() + 1) {
                0 => window.clone(),
                at => popups[at - 1].clone(),
            };
            let sheets = &session.compositor.desk.surfaces;
            let exist: Vec<_> = (0..sheets.len()).filter(|at| sheets[*at].exists).collect();
            let sheet = random.pick(&exist);
            let context = format!("seed {seed}, step {step}");
            match random.below(16) {
                0..=2 => {
                    let at = match below.tree(|tree| tree.contains(button)) {
                        true if below.viewport() == window.viewport() => button,
                        _ => below.tree(|tree| tree.root()),
                    };
                    let popup = below.open_popup(PopupOptions {
                        side: random.pick(&[Side::Above, Side::Below, Side::Left, Side::Right]),
                        align: random.pick(&[Align::Start, Align::Center, Align::Stretch]),
                        gap: random.below(9) as u32,
                        takes_input: random.below(3) > 0,
                        ..PopupOptions::beside(at)
                    });
                    let (this, held) = (popup.clone(), Rc::clone(&owned));
                    popup.tree(|tree| {
                        content(tree);
                        let click = move || {
                            let _ = &held;
                            this.close();
                        };
                        tree.on_click(tree.root(), click).unwrap();
                    });
                    popups.push(popup);
                }
                3 => {
                    let (this, held) = (below.clone(), Rc::clone(&owned));
                    let more = Menu::new().item("Close", move || {
                        let _ = &held;
                        this.close();
                    });
                    let menu = Menu::new()
                        .submenu("More", more.clone())
                        .submenu("Even", more);
                    let options = PopupOptions::beside(below.tree(|tree| tree.root()));
                    let theme = Theme::default();
                    popups.push(theme.open_menu(&below, options, menu).unwrap());
                }
                4 if !popups.is_empty() => random_one(&popups, &mut random).close(),
                5 => {
                    let desk = &mut session.compositor.desk;
                    if let Some(top) = desk.popups().first() {
                        desk.surfaces[*top].popup.as_ref().unwrap().popup_done();
                    }
                }
                6 if random.below(4) == 0 => session.compositor.desk.dismiss(),
                7 | 8 => {
                    let desk = &mut session.compositor.desk;
                    desk.point_at(sheet, random.below(90) as f64, random.below(60) as f64);
                    if random.below(2) == 0 {
                        desk.button(true);
                        desk.button(false);
                    }
                }
                9 => {
                    let key = random.pick(&[ESCAPE, ENTER, 106, 108]);
                    session.compositor.desk.key(key, true);
                    session.compositor.desk.key(key, false);
                }
                10 => below.tree(|tree| {
                    let height = Length::Px(20.0 + random.below(40) as f32);
                    tree.set(tree.root(), Property::Height, height).unwrap();
                }),
                11 => window.tree(|tree| {
                    let _ = tree.remove(button);
                    let width = 20.0 + random.below(50) as f32;
                    button = tree.add(tree.root(), fixed(width, 20.0, INK)).unwrap();
                }),
                12 => {
                    let [width, height] = [90, 60].map(|least| least + random.below(200) as i32);
                    session.compositor.desk.configure(0, width, height, &[]);
                }
                13 => {
                    let scale = random.pick(&[120, 150, 192]);
                    session.compositor.desk.rescale(sheet, scale);
                }
                // Only one side works, so that the messages of both cross.
                14 => drop(session.app.turn(Some(Duration::ZERO)).unwrap()),
                _ => drop(session.compositor.turn()),
            }
            if random.below(3) == 0 {
                println!("{context}");
                session.settle();
                let open = popups.iter().filter(|popup| popup.is_open()).count();
                let desk = &session.compositor.desk;
                // The submenus are not in our list.
                assert!(desk.popups().len() >= open, "{context}");
                let has_picture = |at: &usize| desk.surfaces[*at].pictures > 0;
                assert!(desk.popups().iter().all(has_picture), "{context}");
            }
        }
        window.close();
        assert!(!popups.iter().any(Window::is_open), "seed {seed}");
        assert_eq!(Rc::strong_count(&owned), 1, "seed {seed}");
        assert!(session.compositor.desk.mistakes.is_empty(), "seed {seed}");
    }
    assert!(most > 3, "there were never more than {most}");
}
