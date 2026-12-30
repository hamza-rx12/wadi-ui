//! Windows on a compositor that lives in the test. Counters and pixels decide.

#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/session.rs"]
mod session;

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::{Duration, Instant};

use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

use compositor::{
    ACTIVATED, AxisSource, Capability, Compositor, EVERYTHING, FULLSCREEN, Offer, Shape, keymap,
};
use session::{Session, options};
use wadi_ui::wayland_client::globals::{GlobalListContents, registry_queue_init};
use wadi_ui::wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
use wadi_ui::wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wadi_ui::{
    App, BoxStyle, Color, Cursor, Curve, Derived, Direction, Event, Headless, Insets, Justify,
    Length, Modifiers, Motion, Offset, PopupOptions, Property, Reply, RoleEvent, Shortcut, Signal,
    SurfaceRole, TextStyle, Tree, Viewport, WaylandError, Window, WindowError, WindowOptions,
    XdgPopup,
};

const PAPER: Color = Color::rgb(244, 241, 234);
const ORANGE: Color = Color::rgb(196, 98, 45);

/// A page with a number in the middle of other things.
fn page(tree: &mut Tree, number: &Signal<u32>) {
    let root = tree.root();
    let style = BoxStyle {
        direction: Direction::Column,
        padding: Insets::all(9.0),
        gap: 5.0,
        background: PAPER,
        ..BoxStyle::default()
    };
    tree.set_style(root, style).unwrap();
    tree.add_label(root, "The number", TextStyle::default())
        .unwrap();
    let style = TextStyle {
        size: 30.0,
        color: ORANGE,
        ..TextStyle::default()
    };
    let label = tree.add_label(root, "", style).unwrap();
    let text = number.map(|number| format!("{number}"));
    tree.bind(label, Property::Text, text).unwrap();
    tree.add_label(root, "is large", TextStyle::default())
        .unwrap();
}

/// What a headless window shows, in the pixel order of Wayland.
fn expected(app: &App, viewport: Viewport, number: &Signal<u32>) -> Vec<u8> {
    let mut ui = Headless::new(app, viewport);
    page(ui.tree_mut(), number);
    ui.draw().unwrap();
    let mut pixels = ui.picture().pixels.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    pixels
}

#[test]
fn a_window_shows_what_a_headless_one_shows() {
    for (scale, fractional) in [(120, true), (192, true), (150, true), (240, false)] {
        for keeps in 0..=2 {
            let mut session = Session::new(Offer {
                fractional,
                ..EVERYTHING
            });
            session.compositor.desk.keeps = keeps;
            let number = session.app.signal(1);
            let window = session.open(&options(150, 100));
            window.tree(|tree| page(tree, &number));
            session.settle();
            session.compositor.desk.rescale(0, scale);
            for step in 0..12 {
                match step {
                    4 => session.compositor.desk.configure(0, 170, 90, &[ACTIVATED]),
                    8 => session.compositor.desk.configure(0, 131, 107, &[]),
                    _ => number.update(|number| *number = *number * 7 + 1),
                }
                session.settle();
                let size = [(150, 100), (170, 90), (131, 107)][step / 4];
                let viewport = Viewport::new(size.0, size.1, f64::from(scale) / 120.0).unwrap();
                assert_eq!(window.viewport(), viewport);
                let sheet = &session.compositor.desk.surfaces[0];
                let (width, height) = viewport.physical_size();
                assert_eq!(sheet.size, (width as i32, height as i32));
                if fractional {
                    assert_eq!(sheet.shown_size, (size.0 as i32, size.1 as i32));
                    assert_eq!(sheet.scale, 1);
                } else {
                    assert_eq!(sheet.scale, 2);
                }
                assert!(sheet.is_opaque);
                let expected = expected(&session.app, viewport, &number);
                assert!(sheet.screen == expected, "{scale} {keeps} {step}");
            }
            // A new number is a small part of the picture.
            number.set(3);
            session.settle();
            number.set(4);
            session.settle();
            let sheet = &session.compositor.desk.surfaces[0];
            assert!(sheet.damaged * 10 < sheet.screen.len() as i64 / 4);
        }
    }
}

#[test]
fn nothing_happens_at_rest() {
    let mut session = Session::new(EVERYTHING);
    let number = session.app.signal(1);
    let window = session.open(&options(150, 100));
    window.tree(|tree| page(tree, &number));
    session.settle();
    let (counters, requests) = (window.counters(), session.compositor.desk.requests);
    let wakeups = session.app.wakeups();
    let start = Instant::now();
    let pause = Duration::from_millis(100);
    assert_eq!(session.app.turn(Some(pause)), Ok(true));
    // It slept for the whole time, in one piece.
    assert!(start.elapsed() >= pause);
    assert_eq!(session.app.wakeups(), wakeups + 1);
    // The same value is no change either.
    number.set(1);
    session.settle();
    assert_eq!(window.counters(), counters);
    assert_eq!(session.compositor.desk.requests, requests);
}

#[test]
fn a_change_is_one_small_picture() {
    for keeps in 0..=2 {
        let mut session = Session::new(EVERYTHING);
        session.compositor.desk.keeps = keeps;
        let number = session.app.signal(1);
        let window = session.open(&options(150, 100));
        window.tree(|tree| page(tree, &number));
        session.settle();
        let sheet = &session.compositor.desk.surfaces[0];
        let (pictures, commits) = (sheet.pictures, sheet.commits);
        let painted = window.counters().painted_pixels;
        for value in 2..10 {
            number.set(value * 10);
            number.set(value);
            session.settle();
        }
        let sheet = &session.compositor.desk.surfaces[0];
        assert_eq!(sheet.pictures, pictures + 8);
        assert_eq!(sheet.commits, commits + 8);
        // Also in memory that is new or that missed some pictures.
        let painted = (window.counters().painted_pixels - painted) / 8;
        assert!(painted * 5 < 150 * 100, "{painted} pixels for a number");
    }
}

#[test]
fn several_areas_can_change_at_once() {
    let mut session = Session::new(EVERYTHING);
    let color = session.app.signal(PAPER);
    let window = session.open(&options(900, 60));
    window.tree(|tree| {
        let root = tree.root();
        tree.set(root, Property::Justify, Justify::SpaceBetween)
            .unwrap();
        for _ in 0..2 {
            let style = BoxStyle {
                width: Length::Px(60.0),
                height: Length::Px(60.0),
                ..BoxStyle::default()
            };
            let square = tree.add(root, style).unwrap();
            tree.bind(square, Property::Background, color.map(|color| *color))
                .unwrap();
        }
    });
    session.settle();
    color.set(ORANGE);
    session.settle();
    let sheet = &session.compositor.desk.surfaces[0];
    assert_eq!(sheet.damaged, 2 * 60 * 60);
    for x in [5, 895] {
        let at = (5 * 900 + x) * 4;
        assert_eq!(sheet.screen[at..at + 4], [45, 98, 196, 255]);
    }
}

#[test]
fn a_hidden_window_does_not_draw() {
    let mut session = Session::new(EVERYTHING);
    let number = session.app.signal(1);
    let window = session.open(&options(150, 100));
    window.tree(|tree| page(tree, &number));
    session.settle();
    session.compositor.desk.hide(true);
    // A window that colours its changes wants to draw again soon.
    window.show_changes(true);
    number.set(2);
    session.settle();
    let frames = window.counters().frames;
    let pictures = session.compositor.desk.surfaces[0].pictures;
    for value in 3..100 {
        number.set(value);
        session.settle();
    }
    // Nobody would see that, so it does not even wake up for it.
    let (start, pause) = (Instant::now(), Duration::from_millis(700));
    session.app.turn(Some(pause)).unwrap();
    assert!(start.elapsed() >= pause);
    assert_eq!(window.counters().frames, frames);
    assert_eq!(session.compositor.desk.surfaces[0].pictures, pictures);
    window.show_changes(false);
    // It shows the newest state as soon as somebody looks, in one picture.
    session.compositor.desk.hide(false);
    session.settle();
    assert_eq!(session.compositor.desk.surfaces[0].pictures, pictures + 1);
    let expected = expected(&session.app, window.viewport(), &number);
    assert!(session.compositor.desk.surfaces[0].screen == expected);
}

#[test]
fn a_hidden_window_still_answers_to_a_new_size() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(150, 100));
    session.settle();
    session.compositor.desk.hide(true);
    window.tree(|tree| tree.set(tree.root(), Property::Background, ORANGE).unwrap());
    session.settle();
    session.compositor.desk.configure(0, 80, 60, &[]);
    session.settle();
    assert_eq!(session.compositor.desk.surfaces[0].size, (80, 60));
    // The same size again needs an answer, but no picture.
    let sheet = &session.compositor.desk.surfaces[0];
    let (pictures, commits) = (sheet.pictures, sheet.commits);
    session.compositor.desk.configure(0, 80, 60, &[ACTIVATED]);
    session.settle();
    let sheet = &session.compositor.desk.surfaces[0];
    assert_eq!(sheet.pictures, pictures);
    assert_eq!(sheet.commits, commits + 1);
}

#[test]
fn it_waits_when_the_compositor_keeps_every_buffer() {
    let mut session = Session::new(EVERYTHING);
    session.compositor.desk.keeps = usize::MAX;
    let number = session.app.signal(1);
    let window = session.open(&options(150, 100));
    window.tree(|tree| page(tree, &number));
    for value in 2..20 {
        number.set(value);
        session.settle();
    }
    assert_eq!(session.compositor.desk.held(0), 3);
    assert_eq!(session.compositor.desk.pools, 3);
    session.compositor.desk.release(0, 2);
    session.settle();
    let expected = expected(&session.app, window.viewport(), &number);
    assert!(session.compositor.desk.surfaces[0].screen == expected);
}

#[test]
fn a_window_keeps_its_own_size_in_mind() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&WindowOptions {
        title: "Notes".to_owned(),
        app_id: "org.example.Notes".to_owned(),
        size: (150, 100),
        min_size: Some((50, 40)),
        max_size: Some((500, 400)),
        fullscreen: false,
        own_frame: false,
    });
    session.settle();
    let sheet = &session.compositor.desk.surfaces[0];
    assert_eq!(sheet.title, "Notes");
    assert_eq!(sheet.app_id, "org.example.Notes");
    assert_eq!((sheet.min_size, sheet.max_size), ((50, 40), (500, 400)));
    assert!(!sheet.wants_fullscreen);
    assert_eq!(sheet.size, (150, 100));

    // The first size respects the limits too.
    for (size, expected) in [((10, 300), (50, 300)), ((900, 1), (500, 40))] {
        let small = session.open(&WindowOptions {
            size,
            min_size: Some((50, 40)),
            max_size: Some((500, 400)),
            ..WindowOptions::default()
        });
        session.settle();
        assert_eq!(small.viewport().logical_size(), expected);
        small.close();
    }

    // The person makes it larger, then it is fullscreen for a while.
    session.compositor.desk.configure(0, 200, 120, &[]);
    session.settle();
    window.set_fullscreen(true);
    session.settle();
    assert!(session.compositor.desk.surfaces[0].wants_fullscreen);
    assert!(!window.is_fullscreen());
    session
        .compositor
        .desk
        .configure(0, 640, 400, &[FULLSCREEN]);
    session.settle();
    assert!(window.is_fullscreen());
    assert_eq!(window.viewport().logical_size(), (640, 400));
    window.set_fullscreen(false);
    window.set_title("Notes, changed");
    session.settle();
    let sheet = &session.compositor.desk.surfaces[0];
    assert!(!sheet.wants_fullscreen);
    assert_eq!(sheet.title, "Notes, changed");
    session.compositor.desk.configure(0, 0, 0, &[]);
    session.settle();
    assert_eq!(window.viewport().logical_size(), (200, 120));
}

#[test]
fn text_that_wayland_cannot_carry_does_no_harm() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(20, 20));
    window.set_title("one\0two");
    session.settle();
    assert_eq!(session.compositor.desk.surfaces[0].title, "onetwo");
    window.set_title(&"ä".repeat(100_000));
    session.settle();
    let title = &session.compositor.desk.surfaces[0].title;
    assert!(title.len() > 1000 && title.chars().all(|c| c == 'ä'));
}

#[test]
fn a_compositor_can_ask_for_nonsense() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(30, 20));
    session.settle();
    for (width, height, scale) in [
        (i32::MAX, 1, 120),
        (1, i32::MAX, 120),
        (-5, -5, 120),
        (30, 20, 0),
        (30, 20, u32::MAX),
        (i32::MAX, 1, 1),
        (1, 1, 1),
        (0, 0, 120),
    ] {
        session.compositor.desk.configure(0, width, height, &[]);
        session.compositor.desk.rescale(0, scale);
        session.settle();
        assert!(window.is_open());
        let (width, height) = window.viewport().physical_size();
        let sheet = &session.compositor.desk.surfaces[0];
        assert_eq!(sheet.size, (width as i32, height as i32));
    }
}

#[test]
fn closing_is_up_to_the_application() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(20, 20));
    let other = session.open(&options(20, 20));
    session.settle();
    let asked = Rc::new(Cell::new(0));
    let counter = Rc::clone(&asked);
    let (this, second) = (window.clone(), other.clone());
    window.on_close(move || {
        counter.set(counter.get() + 1);
        if counter.get() == 2 {
            this.close();
            assert!(second.is_open());
        }
    });
    session.compositor.desk.request_close(0);
    session.settle();
    assert_eq!((asked.get(), window.is_open()), (1, true));
    session.compositor.desk.request_close(0);
    session.settle();
    assert_eq!((asked.get(), window.is_open()), (2, false));
    // The function held a clone of its window. It is gone with the window.
    assert_eq!(Rc::strong_count(&asked), 1);
    assert!(!session.compositor.desk.surfaces[0].exists);
    // A closed window can still be used.
    window.set_title("nobody sees this");
    window.set_fullscreen(true);
    window.tree(|tree| tree.set(tree.root(), Property::Background, ORANGE).unwrap());
    window.close();
    assert!(!window.is_fullscreen());
    let (third, held) = (session.open(&options(20, 20)), Rc::clone(&asked));
    let this = third.clone();
    third.on_close(move || held.set(if this.is_open() { 3 } else { 4 }));
    third.close();
    assert_eq!(Rc::strong_count(&asked), 1);
    session.settle();
    assert!(session.compositor.desk.surfaces[1].exists);
    // Without a function, the window closes at once, and the last one ends the loop.
    session.compositor.desk.request_close(1);
    session.compositor.turn();
    assert_eq!(session.app.run(), Ok(()));
    assert!(!other.is_open());
    session.compositor.turn();
    assert!(!session.compositor.desk.surfaces[1].exists);
    assert_eq!(session.compositor.desk.mistakes, [""; 0]);
}

#[test]
fn windows_share_state_but_not_work() {
    let mut session = Session::new(EVERYTHING);
    let number = session.app.signal(1);
    let windows = [(150, 100), (90, 80)].map(|(width, height)| {
        let window = session.open(&options(width, height));
        window.tree(|tree| page(tree, &number));
        window
    });
    session.settle();
    number.set(5);
    session.settle();
    for (index, window) in windows.iter().enumerate() {
        let expected = expected(&session.app, window.viewport(), &number);
        let sheet = &session.compositor.desk.surfaces[index];
        assert!(sheet.screen == expected);
    }
    let before = windows[1].counters();
    windows[0].tree(|tree| tree.set(tree.root(), Property::Background, ORANGE).unwrap());
    session.settle();
    assert_eq!(windows[1].counters(), before);
    windows[0].close();
    number.set(6);
    session.settle();
    let expected = expected(&session.app, windows[1].viewport(), &number);
    assert!(session.compositor.desk.surfaces[1].screen == expected);
}

#[test]
fn a_compositor_that_goes_away_ends_the_application() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(20, 20));
    session.settle();
    drop(session.compositor);
    let error = session.app.run().unwrap_err();
    assert!(
        matches!(error, WindowError::Wayland(WaylandError::Lost(_))),
        "{error:?}"
    );
    assert!(!window.is_open());
    // Nothing is left to wait for.
    window.set_title("still harmless");
    assert_eq!(session.app.run(), Ok(()));

    // It said why. We may notice the end first, while there is something to send.
    for title in [None, Some("too late")] {
        let mut session = Session::new(EVERYTHING);
        let window = session.open(&options(20, 20));
        session.settle();
        session.compositor.accuse("a reason that helps");
        session.compositor.turn();
        drop(session.compositor);
        if let Some(title) = title {
            window.set_title(title);
        }
        let error = session.app.run().unwrap_err().to_string();
        assert!(error.contains("a reason that helps"), "{error}");
    }
}

#[test]
fn what_is_missing_has_a_name() {
    for (offer, name) in [
        (
            Offer {
                compositor: 3,
                ..EVERYTHING
            },
            "wl_compositor",
        ),
        (
            Offer {
                shm: false,
                ..EVERYTHING
            },
            "wl_shm",
        ),
    ] {
        let error = Session::connect(offer).err().unwrap().to_string();
        assert!(error.contains(name), "{error}");
    }
    let session = Session::new(Offer {
        windows: 0,
        ..EVERYTHING
    });
    let error = session.app.open(&options(20, 20)).unwrap_err().to_string();
    assert!(error.contains("xdg_wm_base"), "{error}");
}

#[test]
fn messages_files_and_timers_reach_a_sleeping_application() {
    let mut session = Session::new(EVERYTHING);
    let app = session.app.clone();
    session.open(&options(20, 20));
    session.settle();
    let log = Rc::new(RefCell::new(Vec::new()));
    let write = |log: &Rc<RefCell<Vec<String>>>| {
        let log = Rc::clone(log);
        move |text: String| log.borrow_mut().push(text)
    };

    let sender = app.receive(write(&log)).unwrap();
    let second = sender.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        for index in 0..2500 {
            second.send(format!("message {index}")).unwrap();
        }
    });
    while log.borrow().len() < 2500 {
        app.turn(None).unwrap();
    }
    thread.join().unwrap();
    assert_eq!(log.take()[2499], "message 2499");

    let (mut ours, theirs) = UnixStream::pair().unwrap();
    let note = write(&log);
    app.watch(theirs, move |mut file: &UnixStream| {
        let mut bytes = [0; 100];
        match file.read(&mut bytes) {
            Ok(0) | Err(_) => {
                note("end".to_owned());
                ControlFlow::Break(())
            }
            Ok(length) => {
                note(String::from_utf8_lossy(&bytes[..length]).into_owned());
                ControlFlow::Continue(())
            }
        }
    });
    ours.write_all(b"hello").unwrap();
    while log.borrow().is_empty() {
        app.turn(None).unwrap();
    }
    drop(ours);
    while log.borrow().len() < 2 {
        app.turn(None).unwrap();
    }
    assert_eq!(log.take(), ["hello", "end"]);

    let note = write(&log);
    let start = Instant::now();
    app.after(Duration::from_millis(15), move || note("once".to_owned()));
    let stopped = app.after(Duration::from_millis(5), || panic!("it was stopped"));
    stopped.stop();
    let note = write(&log);
    let ticks = app.every(Duration::from_millis(10), move || note("tick".to_owned()));
    let wakeups = app.wakeups();
    while log.borrow().len() < 4 {
        app.turn(None).unwrap();
    }
    assert!(start.elapsed() >= Duration::from_millis(30));
    let mut names = log.take();
    names.sort_unstable();
    assert_eq!(names, ["once", "tick", "tick", "tick"]);
    assert!(app.wakeups() <= wakeups + 4);
    ticks.stop();

    // Nothing of all this is left.
    drop(sender);
    session.settle();
    let (start, pause) = (Instant::now(), Duration::from_millis(50));
    app.turn(Some(pause)).unwrap();
    assert!(start.elapsed() >= pause);
    assert_eq!(log.take(), [""; 0]);
    assert_eq!(Rc::strong_count(&log), 1);
}

/// While something moves, the compositor has answered before each turn of the loop. Everybody else has to get
/// their turn too, and not only when the motion ends.
#[test]
fn a_busy_compositor_does_not_hold_up_anybody_else() {
    let mut session = Session::new(EVERYTHING);
    let app = session.app.clone();
    session.open(&options(20, 20));
    session.settle();
    session.compositor.desk.point_at(0, 5.0, 5.0);
    let heard = Rc::new(Cell::new((0, 0)));
    let messages = Rc::clone(&heard);
    let count = move |by: u32| messages.set((messages.get().0 + by, messages.get().1));
    let sender = app.receive(count).unwrap();
    let (mut ours, theirs) = UnixStream::pair().unwrap();
    let files = Rc::clone(&heard);
    app.watch(theirs, move |mut file: &UnixStream| {
        let read = file.read(&mut [0; 1]).unwrap() as u32;
        files.set((files.get().0, files.get().1 + read));
        ControlFlow::Continue(())
    });
    for turn in 1..=20 {
        sender.send(1).unwrap();
        ours.write_all(b"x").unwrap();
        session
            .compositor
            .desk
            .move_to(5.0 + f64::from(turn % 2), 5.0);
        session.compositor.turn();
        let wakeups = app.wakeups();
        app.turn(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(heard.get(), (turn, turn));
        // It did not sleep.
        assert_eq!(app.wakeups(), wakeups);
    }
}

#[test]
fn functions_can_use_the_application() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(20, 20));
    let app = session.app.clone();
    let opened = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&opened);
    session.app.after(Duration::ZERO, move || {
        *slot.borrow_mut() = Some(app.open(&options(30, 30)).unwrap());
        app.after(Duration::ZERO, || ());
        // Even let the loop turn, for a question that cannot wait.
        assert_eq!(app.turn(Some(Duration::ZERO)), Ok(true));
        window.close();
    });
    session.settle();
    assert!(opened.borrow().as_ref().is_some_and(Window::is_open));
    assert!(!session.compositor.desk.surfaces[0].exists);
    assert!(session.compositor.desk.surfaces[1].exists);

    // Also while the elements of a window are in use. That window has to wait.
    let window = opened.take().unwrap();
    let app = session.app.clone();
    window.tree(|_| assert_eq!(app.turn(Some(Duration::ZERO)), Ok(true)));
    session.app.quit();
    assert_eq!(session.app.run(), Ok(()));
}

#[test]
fn mistakes_in_bindings_are_reported() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(20, 20));
    let errors = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&errors);
    session
        .app
        .on_error(move |error| log.borrow_mut().push(error.to_string()));
    let number = session.app.signal(1);
    window.tree(|tree| {
        let read = number.clone();
        let half = move || match read.get() {
            1 => Ok(1.0),
            _ => Err("no number".into()),
        };
        tree.try_bind(tree.root(), Property::Gap, half).unwrap();
    });
    session.settle();
    assert!(errors.borrow().is_empty());
    number.set(2);
    session.settle();
    let errors = errors.borrow();
    assert!(
        errors.len() == 1 && errors[0].contains("no number"),
        "{errors:?}"
    );
}

/// A role that the library does not know, with an event queue of its own, as an add-on has one.
struct OwnRole {
    queue: Option<EventQueue<OwnState>>,
    state: OwnState,
    /// How many popups it had.
    popups: Option<Rc<Cell<usize>>>,
}

#[derive(Default)]
struct OwnState {
    objects: Option<(XdgSurface, XdgToplevel)>,
    size: (i32, i32),
    events: Vec<RoleEvent>,
}

impl SurfaceRole for OwnRole {
    fn attach(
        &mut self,
        connection: &Connection,
        surface: &WlSurface,
    ) -> Result<(), Box<dyn Error>> {
        let (globals, queue) = registry_queue_init::<OwnState>(connection)?;
        let handle = queue.handle();
        let shell: XdgWmBase = globals.bind(&handle, 1..=1, ())?;
        let xdg = shell.get_xdg_surface(surface, &handle, ());
        let toplevel = xdg.get_toplevel(&handle, ());
        self.state.objects = Some((xdg, toplevel));
        self.queue = Some(queue);
        Ok(())
    }

    fn dispatch(&mut self) -> Result<Vec<RoleEvent>, Box<dyn Error>> {
        if let Some(queue) = &mut self.queue {
            queue.dispatch_pending(&mut self.state)?;
        }
        Ok(std::mem::take(&mut self.state.events))
    }

    fn adopt_popup(&mut self, popup: &XdgPopup) -> Result<(), Box<dyn Error>> {
        assert!(popup.is_alive());
        let popups = self.popups.as_ref().ok_or("not this one")?;
        popups.set(popups.get() + 1);
        Ok(())
    }
}

impl Drop for OwnState {
    fn drop(&mut self) {
        if let Some((xdg, toplevel)) = &self.objects {
            toplevel.destroy();
            xdg.destroy();
        }
    }
}

impl Dispatch<XdgSurface, ()> for OwnState {
    fn event(
        state: &mut Self,
        xdg: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            let side = |side: i32| u32::try_from(side).ok().and_then(std::num::NonZeroU32::new);
            state.events.push(RoleEvent::Configured {
                width: side(state.size.0),
                height: side(state.size.1),
            });
        }
    }
}

impl Dispatch<XdgToplevel, ()> for OwnState {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => state.size = (width, height),
            xdg_toplevel::Event::Close => state.events.push(RoleEvent::Closed),
            _ => {}
        }
    }
}

impl Dispatch<XdgWmBase, ()> for OwnState {
    fn event(
        _: &mut Self,
        _: &XdgWmBase,
        _: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for OwnState {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[test]
fn a_surface_can_have_a_role_from_outside() {
    let mut session = Session::new(EVERYTHING);
    let number = session.app.signal(1);
    let role = || OwnRole {
        queue: None,
        state: OwnState::default(),
        popups: None,
    };
    let app = session.app.clone();
    let open = || app.open_with_role(role(), (150, 100)).unwrap();
    let panel = session.compositor.during(open);
    panel.tree(|tree| page(tree, &number));
    session.settle();
    assert_eq!(session.compositor.desk.surfaces[0].pictures, 0);
    session.compositor.desk.configure(0, 0, 0, &[]);
    session.settle();
    assert_eq!(session.compositor.desk.surfaces[0].size, (150, 100));
    session.compositor.desk.configure(0, 200, 0, &[]);
    session.compositor.desk.rescale(0, 180);
    number.set(2);
    session.settle();
    assert_eq!(panel.viewport(), Viewport::new(200, 100, 1.5).unwrap());
    let expected = expected(&session.app, panel.viewport(), &number);
    assert!(session.compositor.desk.surfaces[0].screen == expected);
    // Its events arrive on their own queue. They end the sleep too.
    session.compositor.desk.request_close(0);
    session.compositor.turn();
    assert_eq!(session.app.run(), Ok(()));
    assert!(!panel.is_open());
    session.compositor.turn();
    assert!(!session.compositor.desk.surfaces[0].exists);
    assert_eq!(session.compositor.desk.mistakes, [""; 0]);
}

#[test]
fn opening_a_role_leaves_no_event_behind() {
    let mut session = Session::new(EVERYTHING);
    let app = session.app.clone();
    let open = |compositor: &mut Compositor| {
        let role = OwnRole {
            queue: None,
            state: OwnState::default(),
            popups: None,
        };
        compositor.during(|| app.open_with_role(role, (50, 40)).unwrap())
    };
    let first = open(&mut session.compositor);
    app.turn(Some(Duration::ZERO)).unwrap();
    session.compositor.turn();
    session.compositor.desk.configure(0, 0, 0, &[]);
    session.compositor.turn();
    // While the second one gets ready, it also reads the event for the first.
    let _second = open(&mut session.compositor);
    let (start, pause) = (Instant::now(), Duration::from_secs(3));
    app.turn(Some(pause)).unwrap();
    assert!(start.elapsed() < pause);
    assert_eq!(first.counters().frames, 1);
}

#[test]
fn a_function_that_panics_is_not_lost() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(20, 20));
    session.settle();
    let app = session.app.clone();
    let turn = || {
        let turn = || app.turn(Some(Duration::from_millis(50)));
        catch_unwind(AssertUnwindSafe(turn)).is_ok()
    };
    let count = Rc::new(Cell::new(0));
    let counter = Rc::clone(&count);
    window.on_close(move || {
        counter.set(counter.get() + 1);
        assert!(counter.get() > 1, "on purpose, the first time");
    });
    for expected in [(false, 1), (true, 2)] {
        session.compositor.desk.request_close(0);
        session.compositor.turn();
        assert_eq!((turn(), count.get()), expected);
        assert!(window.is_open());
    }

    count.set(0);
    let counter = Rc::clone(&count);
    let ticks = app.every(Duration::from_millis(1), move || {
        counter.set(counter.get() + 1);
        assert!(counter.get() > 1, "on purpose, the first time");
    });
    while turn() {}
    assert_eq!(count.get(), 1);
    assert!(turn());
    assert_eq!(count.get(), 2);
    ticks.stop();
}

#[test]
fn a_compositor_can_be_slow_to_read() {
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(20, 20));
    session.settle();
    // More than fits into the socket.
    for number in 0..1000 {
        window.set_title(&format!("{number} {}", "x".repeat(1000)));
    }
    let wakeups = session.app.wakeups();
    let (start, pause) = (Instant::now(), Duration::from_millis(50));
    session.app.turn(Some(pause)).unwrap();
    assert!(start.elapsed() >= pause);
    assert_eq!(session.app.wakeups(), wakeups + 1);
    // As soon as there is space, the rest follows by itself.
    let app = session.app.clone();
    let start = Instant::now();
    session
        .compositor
        .during(|| app.turn(Some(Duration::from_secs(5))).unwrap());
    assert!(start.elapsed() < Duration::from_secs(5));
    session.settle();
    let title = &session.compositor.desk.surfaces[0].title;
    assert!(title.starts_with("999 "));
}

/// A window with a button of 60x20 at the top left, and what happened to it.
fn button(session: &mut Session, options: &WindowOptions) -> (Window, Rc<RefCell<Vec<String>>>) {
    let window = session.open(options);
    let log = Rc::new(RefCell::new(Vec::new()));
    window.tree(|tree| {
        let root = tree.root();
        let style = BoxStyle {
            align: wadi_ui::Align::Start,
            background: PAPER,
            ..BoxStyle::default()
        };
        tree.set_style(root, style).unwrap();
        let style = BoxStyle {
            width: Length::Px(60.0),
            height: Length::Px(20.0),
            ..BoxStyle::default()
        };
        let button = tree.add(root, style).unwrap();
        tree.set_focusable(button, true).unwrap();
        tree.set_cursor(button, Some(Cursor::Pointer)).unwrap();
        let states = tree.states(button).unwrap();
        let color = states.map(|states| if states.hovered { ORANGE } else { PAPER });
        tree.bind(button, Property::Background, color).unwrap();
        let log = Rc::clone(&log);
        let write = move |event: &Event| {
            let text = match event {
                Event::Move(at) => format!("move {}", at.x),
                Event::Press(_, at) => format!("press {}", at.x),
                Event::Release(_, at) => format!("release {}", at.x),
                Event::KeyDown(press) => format!("{:?} {}", press.key.code, press.is_repeat),
                Event::KeyUp(press) => format!("up {:?}", press.key.code),
                other => format!("{other:?}").to_lowercase(),
            };
            log.borrow_mut().push(text);
            Reply::Pass
        };
        tree.on_event(button, write).unwrap();
    });
    session.settle();
    (window, log)
}

#[test]
fn the_pointer_reaches_elements() {
    for shapes in [true, false] {
        let mut session = Session::new(Offer {
            shapes,
            ..EVERYTHING
        });
        let (window, log) = button(&mut session, &options(200, 100));
        session.compositor.desk.point_at(0, 10.0, 5.0);
        session.compositor.desk.button(true);
        session.compositor.desk.button(false);
        session.settle();
        assert_eq!(
            log.take(),
            ["enter", "move 10", "press 10", "release 10", "click"]
        );
        if shapes {
            assert_eq!(session.compositor.desk.cursors, [Shape::Pointer]);
        }
        // Leaving and coming back needs the shape again, even if it is the same.
        session.compositor.desk.point_away(0);
        session.settle();
        session.compositor.desk.point_at(0, 11.0, 5.0);
        session.settle();
        session.compositor.desk.move_to(100.0, 5.0);
        session.settle();
        assert_eq!(log.take(), ["leave", "enter", "move 11", "leave"]);
        if shapes {
            let expected = [Shape::Pointer, Shape::Pointer, Shape::Default];
            assert_eq!(session.compositor.desk.cursors, expected);
        }
        assert!(window.is_open());
    }
}

#[test]
fn movements_wait_for_the_next_picture_and_presses_do_not() {
    let mut session = Session::new(EVERYTHING);
    let (window, log) = button(&mut session, &options(200, 100));
    // The compositor does not show the next picture yet.
    session.compositor.desk.is_hidden = true;
    session.compositor.desk.point_at(0, 10.0, 5.0);
    session.settle();
    assert_eq!(log.take(), ["enter", "move 10"]);
    let frames = window.counters().frames;
    for step in 0..1000 {
        session.compositor.desk.move_to(f64::from(step % 50), 5.0);
        if step % 100 == 0 {
            session.settle();
        }
    }
    session.settle();
    assert_eq!(log.take(), [""; 0]);
    // The press is where it was, and the movement after it still waits.
    session.compositor.desk.move_to(33.0, 5.0);
    session.compositor.desk.button(true);
    session.compositor.desk.move_to(44.0, 5.0);
    session.settle();
    assert_eq!(log.take(), ["move 33", "press 33"]);
    session.compositor.desk.hide(false);
    session.settle();
    assert_eq!(log.take(), ["move 44"]);
    assert_eq!(window.counters().frames, frames);
}

#[test]
fn keys_reach_the_window_that_has_the_keyboard() {
    let mut session = Session::new(EVERYTHING);
    let (first, log) = button(&mut session, &options(200, 100));
    let (_second, other) = button(&mut session, &options(200, 100));
    let shortcuts = Rc::new(Cell::new(0));
    let count = Rc::clone(&shortcuts);
    let shortcut = Shortcut::new(Modifiers::CTRL, 'n');
    first.tree(|tree| tree.on_shortcut(shortcut, move || count.set(count.get() + 1)));
    let desk = &mut session.compositor.desk;
    // Enter opened this window, and is still held.
    desk.type_into(0, &[keymap::ENTER]);
    desk.key(keymap::ENTER, false);
    desk.key(keymap::TAB, true);
    desk.key(keymap::TAB, false);
    desk.key(keymap::ENTER, true);
    desk.key(keymap::ENTER, false);
    session.settle();
    assert_eq!(log.take(), ["up Tab", "Enter false", "click", "up Enter"]);
    // Ctrl+N in both layouts. The second one is Arabic.
    for layout in 0..2 {
        let desk = &mut session.compositor.desk;
        desk.modifiers(keymap::CTRL_MASK, layout);
        desk.key(keymap::N, true);
        desk.key(keymap::N, false);
        session.settle();
        let letter = ['n', 'ى'][layout as usize];
        let expected = [
            format!("Character({letter:?}) false"),
            format!("up Character({letter:?})"),
        ];
        assert_eq!(log.take(), expected);
    }
    assert_eq!(shortcuts.get(), 2);
    // Both windows have a ring only while they have the keyboard.
    let frames = first.counters().frames;
    session.compositor.desk.type_elsewhere(0);
    session.compositor.desk.type_into(1, &[]);
    session.compositor.desk.key(keymap::N, true);
    session.settle();
    assert_eq!(first.counters().frames, frames + 1);
    assert_eq!((log.take().len(), other.take().len()), (0, 0));
}

#[test]
fn a_held_key_repeats_until_something_ends_it() {
    let mut session = Session::new(EVERYTHING);
    let (window, log) = button(&mut session, &options(200, 100));
    let hold = |session: &mut Session| {
        session.compositor.desk.type_into(0, &[]);
        session.compositor.desk.key(keymap::TAB, true);
        session.compositor.desk.key(keymap::TAB, false);
        session.compositor.desk.key(keymap::RIGHT, true);
        session.settle();
        log.take();
    };
    let wait = |session: &mut Session| {
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end && log.borrow().len() < 3 {
            session.app.turn(Some(Duration::from_millis(20))).unwrap();
            session.compositor.turn();
        }
        log.take()
    };
    hold(&mut session);
    // The key is reason enough to wake up.
    let start = Instant::now();
    session.app.turn(Some(Duration::from_secs(20))).unwrap();
    assert!(start.elapsed() < Duration::from_secs(10));
    log.take();
    let wakeups = session.app.wakeups();
    assert_eq!(wait(&mut session), ["Right true"; 3]);
    assert!(session.app.wakeups() - wakeups < 40);
    session.compositor.desk.key(keymap::RIGHT, false);
    session.compositor.turn();
    assert_eq!(wait(&mut session), ["up Right"]);
    // Keys that were pressed for somebody else are of no interest when they go up.
    session.compositor.desk.type_into(0, &[keymap::N]);
    session.compositor.desk.key(keymap::N, false);
    session.settle();
    assert_eq!(log.take(), [""; 0]);
    // The window loses the keyboard.
    hold(&mut session);
    session.compositor.desk.type_elsewhere(0);
    session.compositor.turn();
    assert_eq!(wait(&mut session), [""; 0]);
    // The keyboard is gone.
    hold(&mut session);
    session.compositor.desk.plug(Capability::Pointer);
    session.compositor.turn();
    assert_eq!(wait(&mut session), [""; 0]);
    assert!(session.compositor.desk.keyboards.is_empty());
    // It comes back, and then the window goes.
    let both = Capability::Pointer | Capability::Keyboard;
    session.compositor.desk.plug(both);
    session.settle();
    let _other = session.open(&options(50, 50));
    hold(&mut session);
    window.close();
    assert_eq!(wait(&mut session), [""; 0]);
    // Nobody wakes up for the key either.
    session.settle();
    let start = Instant::now();
    session.app.turn(Some(Duration::from_millis(200))).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(200));
    // The compositor may still talk about a window that is gone.
    session.compositor.desk.key(keymap::RIGHT, false);
    session.settle();
}

#[test]
fn a_pointer_can_go_away() {
    let mut session = Session::new(EVERYTHING);
    let (_window, log) = button(&mut session, &options(200, 100));
    session.compositor.desk.point_at(0, 10.0, 5.0);
    session.compositor.desk.button(true);
    session.settle();
    log.take();
    session.compositor.desk.plug(Capability::Keyboard);
    session.settle();
    assert_eq!(log.take(), ["cancel", "leave"]);
    assert!(session.compositor.desk.pointers.is_empty());
}

#[test]
fn a_function_of_an_element_can_do_anything() {
    let mut session = Session::new(EVERYTHING);
    let (window, log) = button(&mut session, &options(200, 100));
    let other = session.open(&options(50, 50));
    session.settle();
    let turns = Rc::new(Cell::new(0));
    let (app, this, count) = (session.app.clone(), window.clone(), Rc::clone(&turns));
    window.tree(|tree| {
        let button = tree.children(tree.root()).unwrap()[0];
        let click = move || {
            // It shows a new page, lets the loop turn inside of it, and closes the window.
            count.set(count.get() + 1);
            this.tree(|tree| tree.remove(button).unwrap());
            app.turn(Some(Duration::ZERO)).unwrap();
            this.close();
            assert!(app.turn(Some(Duration::ZERO)).unwrap());
        };
        tree.on_click(button, click).unwrap();
    });
    session.compositor.desk.point_at(0, 10.0, 5.0);
    session.compositor.desk.button(true);
    session.compositor.desk.button(false);
    session.compositor.desk.button(true);
    session.settle();
    assert_eq!(turns.get(), 1);
    assert!(!window.is_open() && other.is_open());
    assert_eq!(log.take().last().unwrap(), "click");
}

#[test]
fn a_function_of_an_element_that_panics_is_not_lost() {
    let mut session = Session::new(EVERYTHING);
    let (window, log) = button(&mut session, &options(200, 100));
    window.tree(|tree| {
        let button = tree.children(tree.root()).unwrap()[0];
        tree.on_click(button, || panic!("this is a test")).unwrap();
    });
    for _ in 0..2 {
        session.compositor.desk.point_at(0, 10.0, 5.0);
        session.compositor.desk.button(true);
        session.compositor.desk.button(false);
        session.compositor.turn();
        let turn = || session.app.turn(None);
        assert!(catch_unwind(AssertUnwindSafe(turn)).is_err());
        session.settle();
        session.compositor.desk.point_away(0);
        session.settle();
        let log = log.take();
        assert!(log.iter().any(|event| event == "click"), "{log:?}");
        assert_eq!(log.last().unwrap(), "leave");
    }
}

#[test]
fn a_role_from_outside_can_have_popups() {
    for adopts in [true, false] {
        let mut session = Session::new(EVERYTHING);
        let app = session.app.clone();
        let count = Rc::new(Cell::new(0));
        let role = OwnRole {
            queue: None,
            state: OwnState::default(),
            popups: adopts.then(|| Rc::clone(&count)),
        };
        let open = || app.open_with_role(role, (150, 100)).unwrap();
        let panel = session.compositor.during(open);
        session.settle();
        session.compositor.desk.configure(0, 0, 0, &[]);
        session.compositor.desk.adopts = Some(0);
        session.compositor.desk.surfaces[0].at = (300, 40);
        let root = panel.tree(|tree| tree.root());
        let popup = panel.open_popup(PopupOptions::beside(root));
        let nested = popup.open_popup(PopupOptions::beside(popup.tree(|tree| tree.root())));
        session.settle();
        // Only the panel itself has to know the role. One that does not is no reason to stop.
        assert_eq!(count.get(), usize::from(adopts));
        assert_eq!([popup.is_open(), nested.is_open()], [adopts; 2]);
        assert!(panel.is_open());
        if adopts {
            assert_eq!(session.compositor.desk.window_of(1)[..2], [300, 140]);
        }
        panel.close();
        session.compositor.turn();
        assert_eq!(session.compositor.desk.mistakes, [""; 0]);
    }
}

#[test]
fn a_loaded_picture_is_drawn_before_the_wait_and_scales_with_the_window() {
    use wadi_ui::{Image, ImageStatus};
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(40, 40));
    session.settle();
    let image = Image::rgba(1, 1, vec![100, 30, 5, 255]).unwrap();
    let style = BoxStyle {
        width: Length::Px(20.0),
        height: Length::Px(20.0),
        ..Default::default()
    };
    // Prime the shared cache in a different view.
    let mut first = Headless::new(&session.app, Viewport::new(20, 20, 1.0).unwrap());
    let tree = first.tree_mut();
    tree.add_image(tree.root(), image.clone(), style).unwrap();
    first.draw().unwrap();
    session.app.wait_for_images();
    let id = window.tree(|tree| tree.add_image(tree.root(), image, style).unwrap());
    let seen = Rc::new(Cell::new(None));
    let observed = seen.clone();
    let shown = window.clone();
    session.app.after(Duration::ZERO, move || {
        observed.set(shown.tree(|tree| tree.image_status(id).ok()))
    });
    session.app.turn(Some(Duration::ZERO)).unwrap();
    assert_eq!(seen.get(), Some(ImageStatus::Ready));
    session.settle();
    assert_eq!(session.app.image_stats().decoded, 1);
    session.compositor.desk.rescale(0, 192);
    session.settle();
    session.app.wait_for_images();
    session.settle();
    assert_eq!(session.app.image_stats().decoded, 2);
    let screen = &session.compositor.desk.surfaces[0].screen;
    assert_eq!(screen.as_chunks::<4>().0[31 * 64 + 31], [5, 30, 100, 255]);
    assert_eq!(screen.as_chunks::<4>().0[31 * 64 + 32], [0; 4]);
    window.close();
    drop(first);
    session.app.set_image_limit(0).unwrap();
    assert_eq!(session.app.image_stats().bytes, 0);
}

#[test]
fn a_closed_window_does_not_keep_an_image_queue_alive() {
    use wadi_ui::Image;
    let mut session = Session::new(EVERYTHING);
    let window = session.open(&options(200, 80));
    session.settle();
    window.tree(|tree| {
        for n in 0..20 {
            let pixels = [n, 0, 0, 255].repeat(512 * 512);
            let style = BoxStyle {
                width: Length::Px(10.0),
                ..Default::default()
            };
            tree.add_image(tree.root(), Image::rgba(512, 512, pixels).unwrap(), style)
                .unwrap();
        }
    });
    session.app.turn(Some(Duration::ZERO)).unwrap();
    assert_eq!(session.app.image_stats().bytes, 20 * 10 * 80 * 4);
    window.close();
    session.app.wait_for_images();
    session.app.set_image_limit(0).unwrap();
    assert_eq!(session.app.image_stats().bytes, 0);
    assert!(!session.app.image_stats().busy);
    assert_eq!(window.tree(|t| t.len()), 1);
}

/// The loop can sleep for hours, and nothing else says that the picture is there.
#[test]
fn a_picture_that_is_there_wakes_the_loop() {
    use wadi_ui::Image;
    let mut session = Session::new(EVERYTHING);
    let _window = session.open(&options(40, 40));
    session.settle();
    let mut other = Headless::new(&session.app, Viewport::new(20, 20, 1.0).unwrap());
    let tree = other.tree_mut();
    let style = BoxStyle {
        width: Length::Px(20.0),
        ..Default::default()
    };
    let image = Image::rgba(1, 1, vec![9; 4]).unwrap();
    tree.add_image(tree.root(), image, style).unwrap();
    other.draw().unwrap();
    session.app.wait_for_images();
    let is_late = Rc::new(Cell::new(false));
    let late = is_late.clone();
    let after = Duration::from_secs(5);
    let _timer = session.app.after(after, move || late.set(true));
    session.app.turn(Some(2 * after)).unwrap();
    assert!(!is_late.get());
}

/// A window with a card that moves when `there` changes.
fn moving_card(session: &mut Session, motion: Motion) -> (Window, Signal<bool>) {
    let there = session.app.signal(false);
    let window = session.open(&options(150, 100));
    window.tree(|tree| {
        let style = BoxStyle {
            width: Length::Px(20.0),
            height: Length::Px(20.0),
            background: ORANGE,
            ..BoxStyle::default()
        };
        let card = tree.add(tree.root(), style).unwrap();
        let offset = |there: &bool| Offset::new(if *there { 100.0 } else { 0.0 }, 0.0);
        tree.bind(card, Property::Offset, there.map(offset))
            .unwrap();
        tree.animate(card, Property::Offset, motion).unwrap();
    });
    session.settle();
    (window, there)
}

/// Lets both sides work until this time is over, with a compositor that shows a picture every
/// `rate`.
fn watch(session: &mut Session, time: Duration, rate: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        session.app.turn(Some(rate)).unwrap();
        std::thread::sleep(rate);
        session.compositor.desk.hide(false);
        session.compositor.desk.is_hidden = true;
        session.compositor.turn();
    }
    session.compositor.desk.hide(false);
    assert_eq!(session.compositor.desk.mistakes, [""; 0]);
}

/// The first column of the picture that has something orange in it.
fn left_of_card(session: &Session) -> Option<usize> {
    let sheet = &session.compositor.desk.surfaces[0];
    let row = &sheet.screen[..sheet.size.0 as usize * 4];
    row.as_chunks::<4>()
        .0
        .iter()
        .position(|p| *p == [45, 98, 196, 255])
}

#[test]
fn the_compositor_drives_the_motion_and_then_everything_sleeps() {
    let mut session = Session::new(EVERYTHING);
    let time = Duration::from_millis(120);
    let (window, there) = moving_card(&mut session, Motion::over(time, Curve::Linear));
    let before = window.counters();
    there.set(true);
    watch(&mut session, time * 2, Duration::from_millis(8));
    let after = window.counters();
    assert_eq!(left_of_card(&session), Some(100));
    let frames = after.frames - before.frames;
    // How many depends on how busy the computer is, but there are some, and never more than asked for.
    assert!((2..=16).contains(&frames), "{frames} frames");
    assert_eq!(after.layouts, before.layouts);
    // Nothing is left of it, not even a commit.
    session.settle();
    let (wakeups, requests) = (session.app.wakeups(), session.compositor.desk.requests);
    let (start, pause) = (Instant::now(), Duration::from_millis(100));
    session.app.turn(Some(pause)).unwrap();
    assert!(start.elapsed() >= pause);
    assert_eq!(session.app.wakeups(), wakeups + 1);
    assert_eq!(session.compositor.desk.requests, requests);
}

#[test]
fn a_motion_that_shows_nothing_new_yet_asks_for_the_next_frame() {
    let mut session = Session::new(EVERYTHING);
    let (window, there) = moving_card(&mut session, Motion::over(DAY, Curve::Linear));
    let sheet = &session.compositor.desk.surfaces[0];
    let (pictures, commits) = (sheet.pictures, sheet.commits);
    let frames = window.counters().frames;
    there.set(true);
    for _ in 0..10 {
        session.app.turn(Some(Duration::ZERO)).unwrap();
        session.compositor.turn();
    }
    // Each answer of the compositor made it look once, and there is no other reason to look.
    let sheet = &session.compositor.desk.surfaces[0];
    assert_eq!(sheet.pictures, pictures);
    let asked = sheet.commits - commits;
    assert!((4..=10).contains(&asked), "{asked} commits");
    assert_eq!(window.counters().frames, frames);
    session.compositor.desk.hide(true);
    for _ in 0..3 {
        session.app.turn(Some(Duration::ZERO)).unwrap();
        session.compositor.turn();
    }
    let commits = session.compositor.desk.surfaces[0].commits;
    let (start, pause) = (Instant::now(), Duration::from_millis(100));
    session.app.turn(Some(pause)).unwrap();
    assert!(start.elapsed() >= pause);
    session.compositor.turn();
    assert_eq!(session.compositor.desk.surfaces[0].commits, commits);
}

const DAY: Duration = Duration::from_secs(86_400);

#[test]
fn a_hidden_window_sleeps_and_its_motion_is_over_when_it_is_shown() {
    let mut session = Session::new(EVERYTHING);
    let time = Duration::from_millis(60);
    let (window, there) = moving_card(&mut session, Motion::over(time, Curve::Linear));
    // The compositor answers to the first frame of the motion, and then to nothing any more.
    there.set(true);
    session.app.turn(Some(Duration::ZERO)).unwrap();
    session.compositor.turn();
    session.compositor.desk.hide(true);
    for _ in 0..3 {
        session.app.turn(Some(Duration::ZERO)).unwrap();
        session.compositor.turn();
    }
    let (frames, wakeups) = (window.counters().frames, session.app.wakeups());
    let start = Instant::now();
    session.app.turn(Some(time * 3)).unwrap();
    assert!(start.elapsed() >= time * 3);
    assert_eq!(session.app.wakeups(), wakeups + 1);
    assert_eq!(window.counters().frames, frames);
    // One picture brings it to its end.
    session.compositor.desk.hide(false);
    session.settle();
    assert_eq!(window.counters().frames, frames + 1);
    assert_eq!(left_of_card(&session), Some(100));
}

#[test]
fn motion_can_be_turned_off_for_the_whole_application() {
    let mut session = Session::new(EVERYTHING);
    let (window, there) = moving_card(&mut session, Motion::spring(DAY, 0.0));
    session.app.reduce_motion(true);
    let frames = window.counters().frames;
    there.set(true);
    session.settle();
    assert_eq!(window.counters().frames, frames + 1);
    assert_eq!(left_of_card(&session), Some(100));
}

/// Rows of 20 pixels, one of them orange for every 1000.
fn long_list(session: &mut Session) -> Window {
    let window = session.open(&options(150, 100));
    window.tree(|tree| {
        let style = BoxStyle {
            grow: 1.0,
            ..BoxStyle::default()
        };
        let list = tree.add(tree.root(), style).unwrap();
        let items = || (0..100_000).collect::<Vec<usize>>();
        let row = |tree: &mut Tree, row, number: &Derived<usize>| {
            let (color, grey) = (ORANGE, (number.get() % 200) as u8);
            let is_orange = number.get() % 1000 == 999;
            let color = if is_orange {
                color
            } else {
                Color::rgb(grey, 0, 0)
            };
            tree.set(row, Property::Background, color)?;
            tree.set(row, Property::Height, Length::Px(20.0))
        };
        tree.bind_long_list(list, items, |number| *number, row)
            .unwrap();
        tree.choose_with_keys(
            list,
            items,
            |number| *number,
            &session.app.signal(None::<usize>),
        )
        .unwrap();
    });
    session.settle();
    window
}

#[test]
fn a_list_goes_on_after_the_fingers_and_then_everything_sleeps() {
    let mut session = Session::new(EVERYTHING);
    let window = long_list(&mut session);
    session.compositor.desk.point_at(0, 50.0, 50.0);
    let top = |session: &Session| session.compositor.desk.surfaces[0].screen[2];
    for (time, by) in [(100, 10.0), (108, 10.0), (116, 10.0)] {
        session.compositor.desk.swipe(time, by);
        session.settle();
    }
    // 30 pixels are one row and a half.
    assert_eq!(top(&session), 1);
    let before = window.counters();
    session.compositor.desk.lift(120);
    watch(
        &mut session,
        Duration::from_millis(2600),
        Duration::from_millis(16),
    );
    // 1250 pixels in a second, for about a third of one: 406 more, so 436 of them.
    assert_eq!(top(&session), 21);
    assert!(window.counters().frames - before.frames > 10);
    session.settle();
    let (wakeups, requests) = (session.app.wakeups(), session.compositor.desk.requests);
    session.app.turn(Some(Duration::from_millis(100))).unwrap();
    assert_eq!(session.app.wakeups(), wakeups + 1);
    assert_eq!(session.compositor.desk.requests, requests);
    // Fingers that rested before they left do not push it.
    session.compositor.desk.swipe(9000, 10.0);
    session.compositor.desk.swipe(9008, 10.0);
    session.settle();
    let before = top(&session);
    session.compositor.desk.lift(9200);
    session.settle();
    watch(
        &mut session,
        Duration::from_millis(100),
        Duration::from_millis(16),
    );
    assert_eq!(top(&session), before);
    // A stick between the keys stops where it is, however fast it was.
    let stick = AxisSource::Continuous;
    for time in [9300, 9308, 9316] {
        session.compositor.desk.slide(stick, time, 20.0);
        session.settle();
    }
    let before = top(&session);
    session.compositor.desk.stop_sliding(stick, 9320);
    session.settle();
    watch(
        &mut session,
        Duration::from_millis(100),
        Duration::from_millis(16),
    );
    assert_eq!(top(&session), before);
}

/// The compositor shows no picture meanwhile, so nothing may need another one.
#[test]
fn one_picture_is_enough_to_go_to_the_end_of_a_long_list() {
    let mut session = Session::new(EVERYTHING);
    let window = long_list(&mut session);
    session.compositor.desk.type_into(0, &[]);
    session.settle();
    let before = window.counters();
    session.compositor.desk.key(keymap::TAB, true);
    session.compositor.desk.key(keymap::TAB, false);
    session.compositor.desk.key(keymap::END, true);
    session.compositor.desk.key(keymap::END, false);
    session.settle();
    let after = window.counters();
    let sheet = &session.compositor.desk.surfaces[0];
    // In the last row, and not in the line around the list.
    let last = (90 * 150 + 75) * 4;
    assert_eq!(sheet.screen[last..last + 4], [45, 98, 196, 255]);
    assert_eq!(after.frames - before.frames, 1, "{before:?} {after:?}");
    // Somewhere in the middle takes more rounds, and also only one picture.
    window.tree(|tree| {
        let list = tree.children(tree.root()).unwrap()[0];
        tree.scroll_to(list, 0.37).unwrap();
    });
    session.settle();
    assert_eq!(window.counters().frames - after.frames, 1);
}
