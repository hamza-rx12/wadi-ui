//! Windows on a real compositor. `scripts/test-sessions.sh` runs this in private sessions.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use wadi_ui::{
    Align, App, BoxStyle, Color, Direction, ElementId, Event, Headless, Input, Insets, Justify,
    KeyCode, Look, Modifiers, Property, Reply, Shortcut, Signal, TextStyle, Tree, Viewport,
    WaylandError, Window, WindowError, WindowOptions,
};

fn run(program: &str, arguments: &[&str]) -> Vec<u8> {
    let output = Command::new(program).args(arguments).output().unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program} {arguments:?}: {errors}");
    output.stdout
}

/// Lets the application work until something is as expected.
fn until(app: &App, what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        app.turn(Some(Duration::from_millis(20))).unwrap();
    }
}

/// Lets the application work for a moment.
fn work(app: &App, time: Duration) {
    let start = Instant::now();
    while let Some(left) = time.checked_sub(start.elapsed()) {
        app.turn(Some(left)).unwrap();
    }
}

/// The whole screen, with red, green and blue.
struct Screen {
    width: usize,
    pixels: Vec<u8>,
}

impl Screen {
    fn new() -> Self {
        let file = run("grim", &["-t", "ppm", "-"]);
        // "P6 width height 255", each with a line break or a space after it.
        let mut parts = file.splitn(5, |byte| byte.is_ascii_whitespace());
        let mut next = || parts.next().unwrap();
        assert_eq!(next(), b"P6");
        let width = std::str::from_utf8(next()).unwrap().parse().unwrap();
        next();
        next();
        let pixels = next().to_vec();
        Self { width, pixels }
    }

    /// Where a picture is on the screen, with every pixel.
    fn find(&self, ui: &Headless) -> Option<(usize, usize)> {
        let picture = ui.picture();
        let wanted: Vec<_> = picture.pixels.chunks_exact(4).map(|p| &p[..3]).collect();
        let wanted: Vec<_> = wanted
            .chunks_exact(picture.width as usize)
            .map(<[_]>::concat)
            .collect();
        let rows: Vec<_> = self.pixels.chunks_exact(self.width * 3).collect();
        let length = wanted[0].len();
        let mut places = rows.windows(wanted.len()).enumerate();
        places.find_map(|(y, rows)| {
            let mut columns = (0..=rows[0].len() - length).step_by(3);
            let x = columns.find(|x| {
                let mut both = rows.iter().zip(&wanted);
                both.all(|(row, wanted)| row[*x..x + length] == wanted[..])
            })?;
            Some((x / 3, y))
        })
    }
}

/// A pointer and a keyboard. They go away with this.
struct Devices {
    process: Child,
    answers: BufReader<ChildStdout>,
}

impl Devices {
    fn new() -> Self {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/virtual-input.py"
        );
        let mut command = Command::new(script);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut process = command.spawn().unwrap();
        let answers = BufReader::new(process.stdout.take().unwrap());
        let mut devices = Self { process, answers };
        devices.answer();
        devices
    }

    fn answer(&mut self) {
        let mut line = String::new();
        self.answers.read_line(&mut line).unwrap();
        assert_eq!(line, "ok\n");
    }

    /// Returns when the compositor has handled it, which is before the window does.
    fn send(&mut self, command: &str) {
        let input = self.process.stdin.as_mut().unwrap();
        writeln!(input, "{command}").unwrap();
        self.answer();
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// What the page with the controls changes.
struct Controls {
    presses: Signal<u32>,
    shortcuts: Signal<u32>,
    arrows: Signal<u32>,
    is_on: Signal<bool>,
    volume: Signal<f64>,
    scrolled: Signal<f32>,
    /// The button, the switch and the slider.
    elements: Cell<Option<[ElementId; 3]>>,
}

impl Controls {
    fn new(app: &App) -> Self {
        Self {
            presses: app.signal(0),
            shortcuts: app.signal(0),
            arrows: app.signal(0),
            is_on: app.signal(false),
            volume: app.signal(0.5),
            scrolled: app.signal(0.0),
            elements: Cell::new(None),
        }
    }

    fn build(&self, tree: &mut Tree) {
        let root = tree.root();
        let style = BoxStyle {
            direction: Direction::Column,
            align: Align::Start,
            padding: Insets::all(20.0),
            gap: 20.0,
            background: Color::rgb(244, 241, 234),
            ..BoxStyle::default()
        };
        tree.set_style(root, style).unwrap();
        let look = Look::default();
        let button = look.button(tree, root, "Press").unwrap();
        let presses = self.presses.clone();
        tree.on_click(button, move || presses.update(|n| *n += 1))
            .unwrap();
        let switch = look.switch(tree, root, "Switch", &self.is_on).unwrap();
        let slider = look
            .slider(tree, root, "Volume", &self.volume, 0.0..=1.0)
            .unwrap();
        let shortcuts = self.shortcuts.clone();
        let shortcut = Shortcut::new(Modifiers::CTRL, 'n');
        tree.on_shortcut(shortcut, move || shortcuts.update(|n| *n += 1));
        let (scrolled, arrows) = (self.scrolled.clone(), self.arrows.clone());
        tree.on_event(root, move |event| {
            match event {
                Event::Scroll(scroll, _) => scrolled.update(|y| *y += scroll.y),
                Event::KeyDown(press) if press.key.code == KeyCode::Down => {
                    arrows.update(|n| *n += 1);
                }
                _ => {}
            }
            Reply::Pass
        })
        .unwrap();
        self.elements.set(Some([button, switch, slider]));
    }
}

/// Uses everything with a virtual pointer and a virtual keyboard.
fn use_controls(app: &App, open: impl Fn(&dyn Fn(&mut Tree)) -> Window) {
    let controls = Controls::new(app);
    let window = open(&|tree| controls.build(tree));
    // The same page without a screen, which gets the same input.
    let shadow = Controls::new(app);
    let mut ui = Headless::new(app, window.viewport());
    shadow.build(ui.tree_mut());
    ui.draw().unwrap();
    let elements = shadow.elements.get().unwrap();
    let bounds = elements.map(|element| ui.bounds(element).unwrap());
    let mut place = None;
    until(app, "the window on the screen", || {
        ui.set_viewport(window.viewport());
        ui.draw().unwrap();
        place = Screen::new().find(&ui);
        place.is_some()
    });
    let (left, top) = place.unwrap();
    let mut devices = Devices::new();
    let to = |devices: &mut Devices, ui: &mut Headless, (x, y): (f32, f32)| {
        let (x, y) = (x.round(), y.round());
        ui.input(Input::PointerMove {
            x: x.into(),
            y: y.into(),
        });
        let (x, y) = (left + x as usize, top + y as usize);
        devices.send(&format!("move {x} {y} 1280 720"));
    };
    let middle = |index: usize| {
        let place = bounds[index];
        (place.x + place.width / 2.0, place.y + place.height / 2.0)
    };

    to(&mut devices, &mut ui, middle(0));
    ui.draw().unwrap();
    until(app, "the look under the pointer", || {
        Screen::new().find(&ui).is_some()
    });
    devices.send("button 1");
    devices.send("button 0");
    until(app, "a click", || controls.presses.get() == 1);
    to(&mut devices, &mut ui, middle(1));
    devices.send("button 1");
    devices.send("button 0");
    until(app, "the switch", || controls.is_on.get());
    let (x, y) = middle(2);
    to(&mut devices, &mut ui, (x, y));
    devices.send("button 1");
    // Far outside of the slider, and then back to a quarter of its way.
    to(&mut devices, &mut ui, (x, y + 60.0));
    to(&mut devices, &mut ui, (x - 36.0, y + 60.0));
    until(app, "dragging", || {
        (controls.volume.get() - 0.25).abs() < 0.01
    });
    devices.send("button 0");
    to(&mut devices, &mut ui, (x, y + 60.0));
    work(app, Duration::from_millis(100));
    assert!((controls.volume.get() - 0.25).abs() < 0.01);
    devices.send("wheel 2");
    until(app, "the wheel", || controls.scrolled.get() == 30.0);
    devices.send("fingers -12.5");
    until(app, "the touchpad", || controls.scrolled.get() == 17.5);

    println!("  the keyboard");
    let mut key = |code: u32| {
        devices.send(&format!("key {code} 1"));
        devices.send(&format!("key {code} 0"));
    };
    let (tab, enter, space) = (15, 28, 57);
    // The slider had the focus, so this goes back to the first element.
    key(tab);
    key(enter);
    until(app, "Enter", || controls.presses.get() == 2);
    key(tab);
    key(space);
    until(app, "the space bar", || !controls.is_on.get());
    let focused = window.tree(|tree| tree.focused());
    assert_eq!(focused, Some(controls.elements.get().unwrap()[1]));
    for layout in 0..2 {
        devices.send(&format!("modifiers 4 {layout}"));
        devices.send("key 49 1");
        devices.send("key 49 0");
        devices.send(&format!("modifiers 0 {layout}"));
        until(app, "Ctrl+N", || controls.shortcuts.get() == layout + 1);
    }

    println!("  a key that is held");
    let held = |app: &App, time| {
        let before = controls.arrows.get();
        work(app, Duration::from_millis(time));
        controls.arrows.get() - before
    };
    devices.send("key 108 1");
    until(app, "repetitions", || controls.arrows.get() > 5);
    devices.send("key 108 0");
    work(app, Duration::from_millis(100));
    assert_eq!(held(app, 700), 0);
    // The keyboard goes away with the key held down.
    devices.send("key 108 1");
    until(app, "repetitions", || held(app, 100) > 1);
    drop(devices);
    work(app, Duration::from_millis(100));
    assert_eq!(held(app, 700), 0);
    window.close();
}

fn page(tree: &mut Tree, number: &Signal<u32>, color: Color) {
    let style = BoxStyle {
        direction: Direction::Column,
        align: Align::Center,
        justify: Justify::Center,
        padding: Insets::all(9.0),
        gap: 5.0,
        background: color,
        ..BoxStyle::default()
    };
    let root = tree.root();
    tree.set_style(root, style).unwrap();
    let style = TextStyle {
        size: 40.0,
        color: Color::rgb(196, 98, 45),
        ..TextStyle::default()
    };
    let label = tree.add_label(root, "", style).unwrap();
    let text = number.map(|number| format!("{number}"));
    tree.bind(label, Property::Text, text).unwrap();
    tree.add_label(root, "seconds, خبز", TextStyle::default())
        .unwrap();
}

/// Waits until the screen shows exactly what a headless window shows.
fn compare(app: &App, window: &Window, number: &Signal<u32>, color: Color) {
    let mut size = window.viewport();
    let start = Instant::now();
    loop {
        work(app, Duration::from_millis(100));
        let mut ui = Headless::new(app, window.viewport());
        page(ui.tree_mut(), number, color);
        ui.draw().unwrap();
        if Screen::new().find(&ui).is_some() {
            println!("  the same pixels at {:?}", window.viewport());
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5) || size != window.viewport(),
            "the screen shows something else at {:?}",
            window.viewport()
        );
        size = window.viewport();
    }
}

fn sway(command: &str) {
    run("swaymsg", &[command]);
}

fn set_scale(scale: &str) {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/set-output.py");
    run(script, &["HEADLESS-1", "scale", scale]);
}

#[test]
#[ignore = "needs a private session, see scripts/test-sessions.sh"]
fn windows_on_a_real_compositor() {
    let compositor = std::env::var("WADI_UI_PRIVATE_SESSION")
        .expect("only for private sessions: run scripts/test-sessions.sh");
    let is_sway = compositor == "sway";
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let number = app.signal(7);
    let [paper, blue] = [Color::rgb(244, 241, 234), Color::rgb(200, 220, 250)];
    let show = |title: &str, build: &dyn Fn(&mut Tree)| {
        let window = app
            .open(&WindowOptions {
                title: title.to_owned(),
                app_id: "wadi-ui.test".to_owned(),
                size: (400, 250),
                min_size: Some((100, 80)),
                ..WindowOptions::default()
            })
            .unwrap();
        window.tree(build);
        until(&app, "the first picture", || window.counters().frames > 0);
        window
    };
    let open = |title: &str, color| show(title, &|tree| page(tree, &number, color));

    println!("open");
    let first = open("first", paper);
    compare(&app, &first, &number, paper);
    println!("change");
    number.set(8);
    compare(&app, &first, &number, paper);

    println!("another scale");
    for scale in ["2", "1.25", "1.6", "1"] {
        set_scale(scale);
        let wanted: f64 = scale.parse().unwrap();
        until(&app, scale, || first.viewport().scale() == wanted);
        if is_sway {
            // Whole pixels at every scale. Elsewhere the picture would have to be stretched.
            sway("[title=first] move absolute position 100 100");
            compare(&app, &first, &number, paper);
        }
    }

    println!("another size, and fullscreen");
    if is_sway {
        sway("[title=first] resize set 500 333");
        until(&app, "the new size", || {
            first.viewport().logical_size() == (500, 333)
        });
        compare(&app, &first, &number, paper);
    }
    let before = first.viewport().logical_size();
    first.set_fullscreen(true);
    until(&app, "fullscreen", || {
        first.is_fullscreen() && first.viewport().logical_size() == (1280, 720)
    });
    compare(&app, &first, &number, paper);
    first.set_fullscreen(false);
    until(&app, "the old size", || {
        first.viewport().logical_size() == before
    });

    println!("two windows");
    let second = open("second", blue);
    number.set(9);
    compare(&app, &second, &number, blue);
    let counters = first.counters();
    second.tree(|tree| tree.set(tree.root(), Property::Background, paper).unwrap());
    work(&app, Duration::from_millis(300));
    assert_eq!(first.counters(), counters);
    second.close();
    work(&app, Duration::from_millis(300));
    compare(&app, &first, &number, paper);

    if is_sway {
        println!("hidden");
        sway("workspace 2");
        work(&app, Duration::from_millis(500));
        let frames = first.counters().frames;
        for value in 10..60 {
            number.set(value);
            work(&app, Duration::from_millis(10));
        }
        let drawn = first.counters().frames - frames;
        // The one that was on its way when the window vanished.
        assert!(drawn <= 1, "{drawn} pictures that nobody saw");
        sway("workspace 1");
        compare(&app, &first, &number, paper);
    }

    println!("a pointer and a keyboard");
    use_controls(&app, |build| show("controls", build));

    println!("ten quiet seconds");
    // Long enough for the memory of the last changes to go back.
    work(&app, Duration::from_secs(6));
    let (counters, wakeups) = (first.counters(), app.wakeups());
    let start = Instant::now();
    app.turn(Some(Duration::from_secs(10))).unwrap();
    assert!(
        start.elapsed() >= Duration::from_secs(10),
        "something woke it"
    );
    // This one is the end of the ten seconds.
    assert_eq!(app.wakeups(), wakeups + 1);
    assert_eq!(first.counters(), counters);

    println!("closed from outside");
    let third = open("third", blue);
    compare(&app, &third, &number, blue);
    if is_sway {
        sway("[title=third] kill");
    } else {
        run("wtype", &["-M", "logo", "-k", "q", "-m", "logo"]);
    }
    until(&app, "closed", || !third.is_open());
    assert!(first.is_open());

    println!("the compositor goes away");
    run("kill", &[&std::env::var("WADI_UI_COMPOSITOR_PID").unwrap()]);
    let start = Instant::now();
    let error = app.run().unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(5));
    println!("  {error}");
    assert!(matches!(error, WindowError::Wayland(WaylandError::Lost(_))));
    assert!(!first.is_open());
    let _: Viewport = first.viewport();
}
