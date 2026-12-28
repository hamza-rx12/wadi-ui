//! Windows on a compositor that lives in the test. Counters and pixels decide.

#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;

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

use compositor::{ACTIVATED, Compositor, EVERYTHING, FULLSCREEN, Offer};
use wadi_ui::wayland_client::globals::{GlobalListContents, registry_queue_init};
use wadi_ui::wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
use wadi_ui::wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wadi_ui::{
    App, BoxStyle, Color, Direction, Headless, Insets, Justify, Length, Property, RoleEvent,
    Signal, SurfaceRole, TextStyle, Tree, Viewport, WaylandError, Window, WindowError,
    WindowOptions,
};

const PAPER: Color = Color::rgb(244, 241, 234);
const ORANGE: Color = Color::rgb(196, 98, 45);

struct Session {
    app: App,
    compositor: Compositor,
}

impl Session {
    fn new(offer: Offer) -> Self {
        Self::connect(offer).unwrap()
    }

    fn connect(offer: Offer) -> Result<Self, WindowError> {
        let app = App::without_system_fonts();
        for file in fonts::FONTS {
            app.add_font(file.to_vec()).unwrap();
        }
        let (mut compositor, socket) = Compositor::new(offer);
        compositor.during(|| app.connect_to(socket))?;
        Ok(Self { app, compositor })
    }

    /// Opens a window that has got its first size.
    fn open(&mut self, options: &WindowOptions) -> Window {
        let window = self.app.open(options).unwrap();
        let index = self.compositor.desk.surfaces.len();
        self.settle();
        self.compositor.desk.configure(index, 0, 0, &[]);
        window
    }

    /// Lets both sides work until neither has anything to say.
    fn settle(&mut self) {
        let mut quiet = 0;
        for _ in 0..1000 {
            self.app.turn(Some(Duration::ZERO)).unwrap();
            quiet = if self.compositor.turn() == 0 {
                quiet + 1
            } else {
                0
            };
            if quiet == 3 {
                assert_eq!(self.compositor.desk.mistakes, [""; 0]);
                return;
            }
        }
        panic!("the window never comes to rest");
    }
}

fn options(width: u32, height: u32) -> WindowOptions {
    WindowOptions {
        size: (width, height),
        ..WindowOptions::default()
    }
}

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
    for pixel in pixels.chunks_exact_mut(4) {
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
        windows: false,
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
