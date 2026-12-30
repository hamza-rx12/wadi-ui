//! Title bars, edges, dialogs, and windows that come forward, on a compositor that lives in the test.
//! It knows the rules of the protocol, and says who broke one.

#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;
#[path = "../../../tests/support/session.rs"]
mod session;
#[path = "../../../tests/support/stored.rs"]
mod stored;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use compositor::{
    ACTIVATED, EVERYTHING, FULLSCREEN, MAXIMIZED, Offer, ResizeEdge, Shape, TILED_LEFT,
};
use random::Random;
use session::{Session, options};
use wadi_ui::{
    BoxStyle, Color, Cursor, ElementId, Event, Field, Headless, Length, Look, Menu, Picture,
    PopupOptions, Property, Reply, Theme, Viewport, Window, WindowOptions, WindowState,
};

/// GNOME draws no title bars.
const BARE: Offer = Offer {
    title_bars: false,
    ..EVERYTHING
};

/// How high the title bar is, and how far the middle of its buttons is from the right side.
const BAR: i32 = 36;
const CLOSE: i32 = 19;
const MAXIMIZE: i32 = 47;
const MINIMIZE: i32 = 75;

const PRIMARY: u32 = 0x110;
const SECONDARY: u32 = 0x111;

struct Desk {
    session: Session,
    window: Window,
    /// What the content of the window got from the pointer.
    log: Rc<RefCell<Vec<&'static str>>>,
    content: ElementId,
}

impl Desk {
    fn new(offer: Offer) -> Self {
        Self::with(offer, &options(300, 200))
    }

    fn with(offer: Offer, options: &WindowOptions) -> Self {
        let mut session = Session::new(offer);
        let window = session.app.open(options).unwrap();
        let log: Rc<RefCell<Vec<_>>> = Rc::default();
        let content = window.tree(|tree| {
            let content = Theme::default().frame(tree, &window).unwrap();
            let log = Rc::clone(&log);
            let note = move |event: &Event| {
                log.borrow_mut().push(match event {
                    Event::Enter => "enter",
                    Event::Leave => "leave",
                    Event::Move(_) => "move",
                    Event::Press(..) => "press",
                    Event::Release(..) => "release",
                    Event::Cancel => "cancel",
                    Event::Click => "click",
                    Event::DoubleClick => "double click",
                    _ => return Reply::Pass,
                });
                Reply::Pass
            };
            tree.on_event(content, note).unwrap();
            content
        });
        session.settle();
        session.compositor.desk.configure(0, 0, 0, &[ACTIVATED]);
        session.settle();
        Self {
            session,
            window,
            log,
            content,
        }
    }

    fn told(&mut self) -> Vec<&'static str> {
        self.session.settle();
        self.log.take()
    }

    /// Moves the pointer to a place from the corner of the window. A negative one is beside it.
    fn point(&mut self, x: i32, y: i32) {
        let desk = &mut self.session.compositor.desk;
        let [left, top, ..] = desk.surfaces[0].geometry.unwrap_or_default();
        desk.point_at(0, f64::from(left + x), f64::from(top + y));
        self.session.settle();
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        let desk = &mut self.session.compositor.desk;
        let [left, top, ..] = desk.surfaces[0].geometry.unwrap_or_default();
        desk.move_to(f64::from(left + x), f64::from(top + y));
        self.session.settle();
    }

    fn button(&mut self, number: u32, is_down: bool) {
        self.session.compositor.desk.any_button(number, is_down);
        self.session.settle();
    }

    fn click(&mut self, x: i32, y: i32) {
        self.point(x, y);
        self.button(PRIMARY, true);
        self.button(PRIMARY, false);
    }

    fn configure(&mut self, width: i32, height: i32, states: &[u32]) {
        let desk = &mut self.session.compositor.desk;
        desk.configure(0, width, height, states);
        self.session.settle();
    }

    /// How large the window is, and how much of the picture is around it at the left.
    fn shown(&self) -> ((i32, i32), i32) {
        let sheet = &self.session.compositor.desk.surfaces[0];
        let (width, height) = sheet.shown_size;
        let [left, _, w, h] = sheet.geometry.unwrap_or([0, 0, width, height]);
        ((w, h), left)
    }

    fn content_height(&self) -> usize {
        let bar = self.window.tree(|tree| {
            let first = tree.children(tree.root()).unwrap()[0];
            tree.children(first).unwrap().len()
        });
        self.shown().0.1 as usize - bar * BAR as usize
    }
}

#[test]
fn a_window_draws_a_title_bar_only_if_nobody_else_does() {
    let mut desk = Desk::new(EVERYTHING);
    assert_eq!(desk.shown(), ((300, 200), 0));
    assert_eq!(desk.content_height(), 200);
    assert!(!desk.window.state().with(|state| state.needs_frame));
    let input = |desk: &Desk| desk.session.compositor.desk.surfaces[0].input.clone();
    assert_eq!(input(&desk), None);

    // Somebody changes this in the settings of the desktop.
    desk.session.compositor.desk.decorate(0, false);
    desk.configure(300, 200, &[ACTIVATED]);
    let ((width, height), margin) = desk.shown();
    assert_eq!((width, height, desk.content_height()), (300, 200, 164));
    assert!(margin > 8);
    // The window can be held at the first pixels of its shadow.
    let grip = [margin - 8, margin - 4 - 8, 316, 216];
    let top = desk.session.compositor.desk.surfaces[0].geometry.unwrap()[1];
    assert_eq!(
        input(&desk),
        Some(vec![[grip[0], top - 8, grip[2], grip[3]]])
    );

    desk.session.compositor.desk.decorate(0, true);
    desk.configure(300, 200, &[ACTIVATED]);
    assert_eq!(
        (desk.shown(), desk.content_height()),
        (((300, 200), 0), 200)
    );
    assert_eq!(input(&desk), None);

    // Without the protocol, everybody draws their own.
    let mut desk = Desk::new(BARE);
    assert_eq!(desk.content_height(), 164);
    for states in [&[MAXIMIZED][..], &[TILED_LEFT], &[FULLSCREEN]] {
        desk.configure(500, 400, states);
        assert_eq!(desk.shown(), ((500, 400), 0), "{states:?}");
        assert_eq!(input(&desk), None);
        let has_bar = states != [FULLSCREEN];
        assert_eq!(desk.content_height(), if has_bar { 364 } else { 400 });
    }
    desk.configure(0, 0, &[ACTIVATED]);
    assert_eq!(desk.shown().0, (300, 200));

    // An application can want it everywhere.
    let own_frame = WindowOptions {
        own_frame: true,
        ..options(300, 200)
    };
    assert_eq!(Desk::with(EVERYTHING, &own_frame).content_height(), 164);
}

#[test]
fn the_title_bar_moves_the_window() {
    let mut desk = Desk::new(BARE);
    let dragged = |desk: &Desk| desk.session.compositor.desk.dragged;
    desk.point(100, 15);
    desk.button(PRIMARY, true);
    // A hand is not so still that this means anything.
    desk.drag_to(102, 17);
    assert_eq!(dragged(&desk), None);
    desk.drag_to(105, 17);
    assert_eq!(dragged(&desk), Some((0, None)));
    // Afterwards everything is as before, and nothing hangs at the pointer.
    desk.session.compositor.desk.dragged = None;
    desk.point(100, 15);
    desk.drag_to(150, 20);
    assert_eq!(dragged(&desk), None);
    desk.click(150, 100);
    assert_eq!(desk.told(), ["enter", "move", "press", "release", "click"]);
    assert_eq!(dragged(&desk), None);

    // The content and the buttons do not move it.
    desk.point(150, 100);
    desk.button(PRIMARY, true);
    desk.drag_to(250, 10);
    desk.button(PRIMARY, false);
    desk.point(300 - CLOSE, 15);
    desk.button(PRIMARY, true);
    desk.drag_to(100, 15);
    desk.button(PRIMARY, false);
    assert_eq!(dragged(&desk), None);
    assert!(desk.window.is_open());

    desk.point(80, 12);
    desk.button(SECONDARY, true);
    desk.button(SECONDARY, false);
    assert_eq!(desk.session.compositor.desk.menus, [(0, (80, 12))]);
}

/// Not every compositor says "leave" when a window begins to follow the pointer.
#[test]
fn nothing_stays_pressed_when_a_compositor_is_quiet_about_a_move() {
    for hears_the_end in [true, false] {
        let mut desk = Desk::new(BARE);
        desk.session.compositor.desk.is_quiet = true;
        desk.point(100, 15);
        desk.button(PRIMARY, true);
        desk.drag_to(120, 15);
        assert_eq!(desk.session.compositor.desk.dragged, Some((0, None)));
        if hears_the_end {
            desk.button(PRIMARY, false);
        }
        desk.session.compositor.desk.dragged = None;
        desk.told();
        // The content reacts to the pointer again, and so do the edges.
        desk.drag_to(150, 100);
        assert_eq!(desk.told(), ["enter", "move"]);
        desk.drag_to(303, 100);
        assert_eq!(desk.told(), ["leave"]);
    }
}

#[test]
fn the_title_bar_changes_and_closes_the_window() {
    let mut desk = Desk::new(BARE);
    let wants = |desk: &Desk| desk.session.compositor.desk.surfaces[0].wants_maximized;
    desk.click(100, 15);
    assert!(!wants(&desk));
    desk.click(100, 15);
    assert!(wants(&desk));
    desk.configure(800, 600, &[ACTIVATED, MAXIMIZED]);
    desk.click(800 - MAXIMIZE, 15);
    assert!(!wants(&desk));
    // Two clicks on a button are two clicks, and no double click on the bar.
    desk.configure(300, 200, &[ACTIVATED]);
    desk.click(300 - MINIMIZE, 15);
    desk.click(300 - MINIMIZE, 15);
    assert!(!wants(&desk));
    assert_eq!(desk.session.compositor.desk.surfaces[0].minimized, 2);

    let asked = Rc::new(Cell::new(0));
    let count = Rc::clone(&asked);
    desk.window.on_close(move || count.set(count.get() + 1));
    desk.click(300 - CLOSE, 15);
    assert!(desk.window.is_open());
    assert_eq!(asked.get(), 1);

    let mut desk = Desk::new(BARE);
    desk.click(300 - CLOSE, 15);
    assert!(!desk.window.is_open());

    // What is not possible has no button.
    let fixed = WindowOptions {
        min_size: Some((300, 200)),
        max_size: Some((300, 200)),
        ..options(300, 200)
    };
    let mut desk = Desk::with(BARE, &fixed);
    desk.click(300 - MAXIMIZE, 15);
    assert_eq!(desk.session.compositor.desk.surfaces[0].minimized, 1);
    desk.click(100, 15);
    desk.click(100, 15);
    assert!(!desk.session.compositor.desk.surfaces[0].wants_maximized);
}

#[test]
fn the_title_follows() {
    let mut desk = Desk::new(BARE);
    desk.window.set_title("Another one");
    desk.session.settle();
    assert_eq!(
        desk.session.compositor.desk.surfaces[0].title,
        "Another one"
    );
    let title = desk.window.tree(|tree| {
        let bar = tree.children(tree.root()).unwrap()[0];
        let bar = tree.children(bar).unwrap()[0];
        let title = tree.children(bar).unwrap()[0];
        tree.text(title).unwrap().to_owned()
    });
    assert_eq!(title, "Another one");
    assert_eq!(desk.window.title().get(), "Another one");
}

#[test]
fn the_edges_change_the_size() {
    let mut desk = Desk::new(BARE);
    desk.point(150, 100);
    assert_eq!(desk.told(), ["enter", "move"]);
    let places = [
        (-3, -3, ResizeEdge::TopLeft, Shape::NwResize),
        (10, -1, ResizeEdge::TopLeft, Shape::NwResize),
        (150, -8, ResizeEdge::Top, Shape::NResize),
        (303, 5, ResizeEdge::TopRight, Shape::NeResize),
        (300, 100, ResizeEdge::Right, Shape::EResize),
        (302, 203, ResizeEdge::BottomRight, Shape::SeResize),
        (150, 200, ResizeEdge::Bottom, Shape::SResize),
        (-1, 190, ResizeEdge::BottomLeft, Shape::SwResize),
        (-8, 100, ResizeEdge::Left, Shape::WResize),
    ];
    for (x, y, edge, shape) in places {
        desk.drag_to(x, y);
        // The content only sees that the pointer goes.
        assert_eq!(desk.told(), ["leave"], "{edge:?}");
        assert_eq!(desk.session.compositor.desk.cursors.last(), Some(&shape));
        desk.button(PRIMARY, true);
        let desktop = &mut desk.session.compositor.desk;
        assert_eq!(desktop.dragged.take(), Some((0, Some(edge))));
        // The compositor lets go, and the window has the pointer again.
        desk.point(150, 100);
        assert_eq!(desk.told(), ["enter", "move"]);
        let cursors = &desk.session.compositor.desk.cursors;
        assert_eq!(cursors.last(), Some(&Shape::Default));
    }
    // Other buttons mean nothing there.
    desk.point(-3, 100);
    desk.button(SECONDARY, true);
    desk.button(SECONDARY, false);
    assert_eq!(desk.session.compositor.desk.dragged, None);
    assert_eq!(desk.told(), ["leave"]);

    // What began inside stays inside.
    desk.point(150, 100);
    desk.button(PRIMARY, true);
    desk.drag_to(-3, 100);
    desk.button(PRIMARY, false);
    assert_eq!(desk.session.compositor.desk.dragged, None);
    let told = desk.told();
    let wanted = ["enter", "move", "press", "leave", "move", "release"];
    assert_eq!(told, wanted);
    desk.drag_to(-4, 100);
    let cursors = &desk.session.compositor.desk.cursors;
    assert_eq!(cursors.last(), Some(&Shape::WResize));
}

#[test]
fn the_shape_of_the_pointer_comes_back() {
    let mut desk = Desk::new(BARE);
    let content = desk.content;
    let shape = |tree: &mut wadi_ui::Tree| tree.set_cursor(content, Some(Cursor::Text));
    desk.window.tree(shape).unwrap();
    desk.point(150, 100);
    desk.drag_to(150, 203);
    // A frame meanwhile does not take the shape of the edge away.
    let red = Color::rgb(200, 0, 0);
    let paint = |tree: &mut wadi_ui::Tree| tree.set(content, Property::Background, red);
    desk.window.tree(paint).unwrap();
    desk.session.settle();
    desk.drag_to(150, 150);
    let wanted = [Shape::Text, Shape::SResize, Shape::Text];
    assert_eq!(desk.session.compositor.desk.cursors, wanted);
}

#[test]
fn some_windows_have_no_edges() {
    let fixed = WindowOptions {
        min_size: Some((300, 200)),
        max_size: Some((300, 200)),
        ..options(300, 200)
    };
    let desk = Desk::with(BARE, &fixed);
    let sheet = &desk.session.compositor.desk.surfaces[0];
    // It has a shadow, but the pointer goes through all of it.
    let geometry = sheet.geometry.unwrap();
    assert!(geometry[0] > 8);
    assert_eq!(sheet.input, Some(vec![geometry]));

    // Neither do popups, which have a shadow too.
    let mut desk = Desk::new(BARE);
    desk.session.compositor.desk.type_into(0, &[]);
    let popup = desk.window.open_popup(PopupOptions::beside(desk.content));
    popup.tree(|tree| {
        let style = BoxStyle {
            width: Length::Px(50.0),
            height: Length::Px(30.0),
            shadow: Look::default().shadow,
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), style).unwrap();
    });
    desk.session.settle();
    let sheet = &desk.session.compositor.desk.surfaces[1];
    assert_eq!(sheet.input, Some(vec![sheet.geometry.unwrap()]));
}

#[test]
fn a_dialog_has_to_be_answered_first() {
    let mut desk = Desk::new(BARE);
    desk.point(150, 100);
    desk.told();
    let dialog = desk.window.open_dialog(&options(200, 100)).unwrap();
    desk.session.settle();
    desk.session
        .compositor
        .desk
        .configure(1, 0, 0, &[ACTIVATED]);
    desk.session.settle();
    let sheets = &desk.session.compositor.desk.surfaces;
    assert_eq!(sheets[1].owner.as_ref(), Some(&sheets[0].wl));
    assert!(sheets[1].is_modal);
    // The window looks as if nobody could use it, and nobody can.
    assert_eq!(desk.told(), ["leave"]);
    desk.click(120, 100);
    assert_eq!(desk.told(), [""; 0]);
    let forward = &desk.session.compositor.desk.forward;
    assert_eq!(forward.len(), 1);
    assert_eq!(
        (forward[0].0, forward[0].1.as_str()),
        (1, "after a press 1")
    );
    let state = |desk: &Desk| desk.session.compositor.desk.dragged;
    desk.point(100, 15);
    desk.button(PRIMARY, true);
    desk.drag_to(140, 15);
    desk.button(PRIMARY, false);
    assert_eq!(state(&desk), None);

    // A dialog of the dialog.
    let second = dialog.open_dialog(&options(100, 50)).unwrap();
    desk.session.settle();
    desk.session.compositor.desk.configure(2, 0, 0, &[]);
    desk.session.settle();
    second.close();
    dialog.close();
    desk.session.settle();
    desk.click(120, 100);
    assert_eq!(desk.told(), ["enter", "move", "press", "release", "click"]);

    // They go together.
    let dialog = desk.window.open_dialog(&options(200, 100)).unwrap();
    let second = dialog.open_dialog(&options(100, 50)).unwrap();
    desk.session.settle();
    desk.window.close();
    desk.session.settle();
    assert!(!dialog.is_open() && !second.is_open());
    assert!(desk.window.open_dialog(&options(200, 100)).is_err());
}

/// The key that removes a note goes up after the dialog is there.
#[test]
fn what_began_before_a_dialog_ends() {
    let mut desk = Desk::new(BARE);
    desk.point(150, 100);
    desk.button(PRIMARY, true);
    desk.told();
    let dialog = desk.window.open_dialog(&options(200, 100)).unwrap();
    desk.button(PRIMARY, false);
    dialog.close();
    desk.told();
    // The button is not held any more, so the pointer can go somewhere else.
    desk.drag_to(150, 110);
    desk.drag_to(150, 5);
    assert_eq!(desk.told(), ["enter", "move", "leave"]);
}

#[test]
fn windows_come_forward() {
    let mut desk = Desk::new(EVERYTHING);
    // Nobody did anything, so the compositor will not follow this.
    desk.window.activate();
    desk.session.settle();
    desk.click(150, 100);
    desk.window.activate();
    // It can close while the answer is on its way.
    let other = desk.session.open(&options(100, 100));
    other.activate();
    other.close();
    desk.session.settle();
    let forward = &desk.session.compositor.desk.forward;
    let wanted = [(0, "from nobody 1"), (0, "after a press 2")];
    let forward: Vec<_> = forward
        .iter()
        .map(|(at, token)| (*at, token.as_str()))
        .collect();
    assert_eq!(forward, wanted);

    // Without the protocol nothing happens.
    let mut desk = Desk::new(Offer {
        dialogs: false,
        ..EVERYTHING
    });
    desk.window.activate();
    let dialog = desk.window.open_dialog(&options(100, 100)).unwrap();
    desk.session.settle();
    assert!(dialog.is_open());
}

/// The bar, the round corners and the shadow, for somebody who looks at the stored pictures.
#[test]
fn frames_look_right() {
    let dark = ("frame-dark", Look::dark(), vec![ACTIVATED]);
    let away = ("frame-light-inactive", Look::light(), vec![]);
    let full = (
        "frame-light-maximized",
        Look::light(),
        vec![ACTIVATED, MAXIMIZED],
    );
    for (name, look, states) in [dark, away, full] {
        let mut session = Session::new(BARE);
        let window = session.open(&WindowOptions {
            title: "Notes".to_owned(),
            ..options(200, 90)
        });
        window.tree(|tree| Theme::new(look).frame(tree, &window).unwrap());
        session.compositor.desk.rescale(0, 192);
        session.compositor.desk.configure(0, 200, 90, &states);
        session.settle();
        let surface = &session.compositor.desk.surfaces[0];
        let mut pixels = surface.screen.clone();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let (width, height) = (surface.size.0 as u32, surface.size.1 as u32);
        let picture = Picture {
            width,
            height,
            pixels: &pixels,
        };
        stored::assert_is_stored(name, picture);
    }
}

/// The colours change, and nothing else does.
#[test]
fn the_look_can_change() {
    let app = wadi_ui::App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let look = app.signal(Look::light());
    let build = |theme: &Theme| {
        let mut ui = Headless::new(&app, Viewport::new(300, 200, 1.5).unwrap());
        let tree = ui.tree_mut();
        let root = tree.root();
        theme
            .bind(tree, root, Property::Background, |look| look.surface)
            .unwrap();
        theme.button(tree, root, "Press").unwrap();
        theme.switch(tree, root, "On", &app.signal(true)).unwrap();
        theme.switch(tree, root, "Off", &app.signal(false)).unwrap();
        theme
            .slider(tree, root, "Size", &app.signal(0.3), 0.0..=1.0)
            .unwrap();
        let options = Field {
            placeholder: "Words".into(),
            ..Field::default()
        };
        let empty = app.signal(String::new());
        theme.field(tree, root, "Words", &empty, options).unwrap();
        let text = app.signal("Some".to_owned());
        theme
            .field(tree, root, "More", &text, Field::default())
            .unwrap();
        ui
    };
    app.reduce_motion(true);
    let mut ui = build(&Theme::following(&look));
    ui.draw().unwrap();
    let before = ui.counters();
    let light = ui.picture().pixels.to_vec();
    look.set(Look::dark());
    ui.draw().unwrap();
    let after = ui.counters();
    assert_eq!(after.layouts, before.layouts);
    let mut fixed = build(&Theme::new(Look::dark()));
    fixed.draw().unwrap();
    assert!(ui.picture().pixels == fixed.picture().pixels);
    assert!(ui.picture().pixels != light);
}

/// Somebody does everything at once.
#[test]
fn random_frames_break_no_rule() {
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(200, |seeds| seeds.parse().unwrap());
    let (mut moved, mut resized) = (0, 0);
    for seed in 0..seeds {
        println!("seed {seed}");
        let mut random = Random(seed);
        let offer = random.pick(&[EVERYTHING, BARE]);
        let mut desk = Desk::new(offer);
        let mut dialogs: Vec<Window> = Vec::new();
        desk.session.compositor.desk.is_hasty = true;
        let mut is_held = false;
        for _ in 0..80 {
            if !desk.window.is_open() {
                break;
            }
            dialogs.retain(Window::is_open);
            let desktop = &mut desk.session.compositor.desk;
            let sheets = &desktop.surfaces;
            let exist: Vec<_> = (0..sheets.len()).filter(|at| sheets[*at].exists).collect();
            let sheet = random.pick(&exist);
            let (width, height) = desktop.surfaces[sheet].shown_size;
            let place = |random: &mut Random| {
                let near = |random: &mut Random, length: i32| match random.below(3) {
                    0 => 20.0 + random.below(40) as f64,
                    1 => f64::from(length) - 20.0 - random.below(12) as f64,
                    _ => random.below(length.max(1) as usize) as f64,
                };
                (near(random, width), near(random, height))
            };
            let what = random.below(14);
            match what {
                0 | 1 if !is_held => {
                    let (x, y) = place(&mut random);
                    desktop.point_at(sheet, x, y);
                }
                2 | 3 => {
                    let (x, y) = place(&mut random);
                    desktop.move_to(x, y);
                }
                4..=6 => {
                    is_held = !is_held;
                    desktop.button(is_held);
                }
                7 => {
                    let states = [ACTIVATED, MAXIMIZED, FULLSCREEN, TILED_LEFT];
                    let states = [random.pick(&states), random.pick(&states)];
                    let size = [0, 1].map(|_| random.pick(&[0, 1, 20, 150, 400]));
                    desktop.configure(sheet, size[0], size[1], &states);
                }
                8 if offer.title_bars => desktop.decorate(sheet, random.below(2) == 0),
                9 if dialogs.len() < 3 => {
                    let owner = dialogs.last().unwrap_or(&desk.window).clone();
                    let dialog = owner.open_dialog(&options(150, 90)).unwrap();
                    let frame = |tree: &mut wadi_ui::Tree| Theme::default().frame(tree, &dialog);
                    dialog.tree(frame).unwrap();
                    dialogs.push(dialog);
                    desk.session.settle();
                }
                10 if !dialogs.is_empty() => dialogs[random.below(dialogs.len())].close(),
                11 => desk.window.activate(),
                12 => drop(
                    desk.session
                        .app
                        .turn(Some(std::time::Duration::ZERO))
                        .unwrap(),
                ),
                _ => drop(desk.session.compositor.turn()),
            }
            // Otherwise the button could go up while the answer to it is on its way.
            if what < 7 || random.below(3) > 0 {
                desk.session.settle();
            }
            if let Some((_, edge)) = desk.session.compositor.desk.dragged.take() {
                is_held = false;
                match edge {
                    Some(_) => resized += 1,
                    None => moved += 1,
                }
            }
        }
        desk.window.close();
        desk.session.settle();
    }
    println!("{moved} times moved, {resized} times resized");
    assert!(seeds < 200 || (moved > 0 && resized > 5));
}

#[test]
fn the_state_says_what_is_possible() {
    let mut desk = Desk::new(EVERYTHING);
    let state = WindowState {
        active: true,
        can_maximize: true,
        can_minimize: true,
        ..WindowState::default()
    };
    assert_eq!(desk.window.state().get(), state);
    desk.configure(400, 300, &[TILED_LEFT]);
    let tiled = WindowState {
        active: false,
        tiled: true,
        ..state
    };
    assert_eq!(desk.window.state().get(), tiled);
}

/// The library must not keep an application that nobody has any more, or its windows stay on the screen and
/// answer nobody.
#[test]
fn an_application_that_is_dropped_takes_its_windows_along() {
    for offer in [EVERYTHING, BARE] {
        let mut session = Session::new(offer);
        let window = session.open(&options(300, 200));
        let app = &session.app;
        let (text, is_on) = (app.signal(String::new()), app.signal(true));
        let (volume, theme) = (app.signal(0.5), Theme::default());
        let probe = Rc::new(());
        let owned = Rc::clone(&probe);
        let mut button = None;
        window
            .build(&theme, |ui| {
                let click = move || drop(Rc::clone(&owned));
                let made = ui.button("Button").tooltip(&window, "What it does");
                button = Some(made.on_click(click).id());
                ui.switch("Switch", &is_on);
                ui.slider("Slider", &volume, 0.0..=1.0);
                ui.field("Field", &text, "");
                let area = ui.column().scrollable().id();
                ui.scrollbar(area);
            })
            .unwrap();
        session.settle();
        let menu = Menu::new().item("Entry", || {});
        theme
            .open_menu(&window, PopupOptions::beside(button.unwrap()), menu)
            .unwrap();
        session.settle();
        let known = Rc::downgrade(&probe);
        drop((probe, text, is_on, volume, window));
        assert!(known.upgrade().is_some());
        drop(session);
        assert!(known.upgrade().is_none(), "somebody still has it");
    }
}
