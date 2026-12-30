//! Windows on a real compositor. `scripts/test-sessions.sh` runs this in private sessions.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use wadi_ui::{
    Align, App, BoxStyle, Color, Composition, Content, Curve, Derived, Direction, ElementId, Event,
    Headless, Input, Insets, Justify, KeyCode, Kinds, Length, Look, MAX_ENTERED, Menu, Modifiers,
    Motion, Offset, PopupOptions, Property, Reply, Scroll, Shadow, Shortcut, Side, Signal, States,
    TextStyle, Theme, Tree, Viewport, WaylandError, Window, WindowError, WindowOptions,
};

/// The compositor under test can show its screen in a window of another one. This one then has the
/// screen, the pointer and the keyboard.
fn on_the_screen(program: &str) -> Command {
    let mut command = Command::new(program);
    if let Ok(outer) = std::env::var("WADI_UI_SCREEN") {
        command.env("WAYLAND_DISPLAY", outer);
    }
    command
}

fn run(program: &str, arguments: &[&str]) -> Vec<u8> {
    let output = on_the_screen(program).args(arguments).output().unwrap();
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

    /// The first pixel of a colour.
    fn first(&self, color: [u8; 3]) -> Option<(usize, usize)> {
        let at = self
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .position(|p| *p == color)?;
        Some((at % self.width, at / self.width))
    }

    /// Where a picture is on the screen, with every pixel.
    fn find(&self, ui: &Headless) -> Option<(usize, usize)> {
        let picture = ui.picture();
        let pixels = picture.pixels.as_chunks::<4>().0;
        let wanted: Vec<_> = pixels.iter().map(|p| &p[..3]).collect();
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
        Self::with(&[])
    }

    fn with(arguments: &[&str]) -> Self {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/virtual-input.py"
        );
        let mut command = on_the_screen(script);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut process = command.args(arguments).spawn().unwrap();
        let answers = BufReader::new(process.stdout.take().unwrap());
        let mut devices = Self { process, answers };
        assert_eq!(devices.answer(), "ok");
        devices
    }

    fn answer(&mut self) -> String {
        let mut line = String::new();
        self.answers.read_line(&mut line).unwrap();
        line.trim_end_matches('\n').to_owned()
    }

    /// Returns when the compositor has handled it, which is before the window does.
    fn send(&mut self, command: &str) {
        assert_eq!(self.ask(command), "ok");
    }

    fn ask(&mut self, command: &str) -> String {
        let input = self.process.stdin.as_mut().unwrap();
        writeln!(input, "{command}").unwrap();
        self.answer()
    }

    fn key(&mut self, code: u32) {
        self.send(&format!("key {code} 1"));
        self.send(&format!("key {code} 0"));
    }

    /// Ctrl with a key. One compositor looks at the modifiers, and another one at the key for Ctrl.
    fn ctrl(&mut self, code: u32) {
        self.send("key 29 1");
        self.send("modifiers 4 0");
        self.key(code);
        self.send("key 29 0");
        self.send("modifiers 0 0");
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
        let theme = Theme::default();
        let button = theme.button(tree, root, "Press").unwrap();
        let presses = self.presses.clone();
        tree.on_click(button, move || presses.update(|n| *n += 1))
            .unwrap();
        let switch = theme.switch(tree, root, "Switch", &self.is_on).unwrap();
        let slider = theme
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
fn use_controls(app: &App, layouts: u32, open: impl Fn(&dyn Fn(&mut Tree)) -> Window) {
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
    for layout in 0..layouts {
        // One compositor looks at the modifiers, and another one at the key for Ctrl.
        devices.send("key 29 1");
        devices.send(&format!("modifiers 4 {layout}"));
        devices.send("key 49 1");
        devices.send("key 49 0");
        devices.send("key 29 0");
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

/// What another application pastes. This one has to work meanwhile.
fn pasted_elsewhere(app: &App, arguments: &[&str]) -> String {
    let mut command = Command::new("wl-paste");
    command.arg("--no-newline").args(arguments);
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut process = command.spawn().unwrap();
    // More than fits into the pipe would never end otherwise.
    let mut output = process.stdout.take().unwrap();
    let reader = std::thread::spawn(move || std::io::read_to_string(&mut output).unwrap());
    until(app, "wl-paste", || process.try_wait().unwrap().is_some());
    reader.join().unwrap()
}

/// Something that another application copied, for as long as this lives.
struct Copied(Child);

impl Copied {
    fn new(arguments: &[&str]) -> Self {
        let mut command = Command::new("wl-copy");
        Self(command.arg("--foreground").args(arguments).spawn().unwrap())
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Writes into a field with a keyboard, the clipboard and an input method.
fn write(
    app: &App,
    has_accents: bool,
    has_method: bool,
    open: impl Fn(&dyn Fn(&mut Tree)) -> Window,
) {
    // So that the cursor is there in every picture.
    app.reduce_motion(true);
    let build = |tree: &mut Tree, text: &Signal<String>| {
        let root = tree.root();
        let style = BoxStyle {
            direction: Direction::Column,
            padding: Insets::all(20.0),
            background: Color::rgb(244, 241, 234),
            ..BoxStyle::default()
        };
        tree.set_style(root, style).unwrap();
        let theme = Theme::default();
        theme
            .field(tree, root, "Text", text, wadi_ui::Field::default())
            .unwrap()
    };
    let text = app.signal(String::new());
    let field = Cell::new(None);
    let window = open(&|tree| field.set(Some(build(tree, &text))));
    let field = field.get().unwrap();
    // The same text in a window without a screen, with something that is not finished.
    let shown = |what: &str, unfinished: &str| {
        let copy = app.signal(text.get());
        let mut found = None;
        until(app, what, || {
            copy.set(text.get());
            let mut ui = Headless::new(app, window.viewport());
            let twin = build(ui.tree_mut(), &copy);
            let (is_focused, selection) = window.tree(|tree| {
                let is_focused = tree.focused() == Some(field);
                (is_focused, tree.selection(field).unwrap())
            });
            ui.input(Input::Active(true));
            if is_focused {
                ui.tree_mut().focus(Some(twin)).unwrap();
                ui.tree_mut().select(twin, selection).unwrap();
            }
            if !unfinished.is_empty() {
                ui.input(Input::Compose(Composition {
                    text: unfinished.to_owned(),
                    cursor: Some((unfinished.len(), unfinished.len())),
                    ..Composition::default()
                }));
            }
            ui.draw().unwrap();
            let place = Screen::new().find(&ui);
            found = place.map(|place| (place, ui.bounds(twin).unwrap()));
            found.is_some()
        });
        found.unwrap()
    };
    let ((left, top), bounds) = shown("an empty field", "");
    let mut arguments = Vec::new();
    if has_method {
        arguments.push("--method");
    }
    let mut devices = Devices::with(&arguments);
    let x = left + (bounds.x + bounds.width / 2.0) as usize;
    let y = top + (bounds.y + bounds.height / 2.0) as usize;
    devices.send(&format!("move {x} {y} 1280 720"));
    let states = window.tree(|tree| tree.states(field)).unwrap();
    until(app, "the pointer in the field", || states.get().hovered);
    devices.send("button 1");
    devices.send("button 0");
    until(app, "the focus", || {
        window.tree(|tree| tree.focused()) == Some(field)
    });
    let (a, c, v, e, n, apostrophe) = (30, 46, 47, 18, 49, 40);
    devices.key(n);
    if has_accents {
        devices.send("modifiers 0 2");
        devices.key(apostrophe);
    }
    devices.key(e);
    devices.send("modifiers 0 0");
    let word = if has_accents { "né" } else { "ne" };
    until(app, "an accent", || text.get() == word);
    shown("a letter with an accent", "");

    println!("  the clipboard");
    devices.ctrl(a);
    devices.ctrl(c);
    let paste = |more: &[&str]| pasted_elsewhere(app, more);
    until(app, "the word elsewhere", || paste(&[]) == word);
    assert_eq!(paste(&["--primary"]), word);
    shown("a selection", "");
    let long = "خبز ".repeat(4000);
    for (what, wanted) in [("你好", "你好"), (long.as_str(), &long[..MAX_ENTERED])] {
        let _copied = Copied::new(&[what]);
        until(app, "the text of another application", || {
            paste(&[]) == what
        });
        devices.ctrl(a);
        devices.ctrl(v);
        until(app, "pasting", || text.with(|text| text == wanted));
    }
    {
        // Whoever selects something here takes the selection away from the others.
        devices.ctrl(a);
        devices.key(n);
        until(app, "one letter", || text.get() == "n");
        let _copied = Copied::new(&["--primary", "one\ntwo"]);
        until(app, "the selection of another application", || {
            paste(&["--primary"]) == "one\ntwo"
        });
        devices.send("middle 1");
        devices.send("middle 0");
        until(app, "the middle button", || text.get() == "none two");
        shown("a pasted text", "");
    }

    if has_method {
        println!("  an input method");
        until(app, "the text for the method", || {
            devices.ask("field") == "ok none two"
        });
        devices.send("compose ni");
        shown("what is not finished", "ni");
        assert_eq!(text.get(), "none two");
        devices.send("enter 你好");
        until(app, "a word", || text.get() == "none two你好");
        shown("a word", "");
        until(app, "the new text", || {
            devices.ask("field") == "ok none two你好"
        });
        window.tree(|tree| tree.focus(None)).unwrap();
        until(app, "no field", || devices.ask("field") == "ok -");
    }
    window.close();
    app.reduce_motion(false);
}

/// A list with many rows that fills its window.
fn long_list(tree: &mut Tree) -> ElementId {
    let style = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let list = tree.add(tree.root(), style).unwrap();
    let numbers: Rc<[u32]> = (0..100_000).collect();
    let row = |tree: &mut Tree, row, number: &Derived<u32>| {
        let number = number.get();
        let light = 255 - (number % 5) as u8 * 20;
        let style = BoxStyle {
            padding: Insets::all(6.0),
            background: Color::rgb(light, 240, 220),
            ..BoxStyle::default()
        };
        tree.set_style(row, style)?;
        tree.add_label(row, &format!("Row {number}"), TextStyle::default())
            .map(drop)
    };
    tree.bind_long_list(list, move || Rc::clone(&numbers), |number| *number, row)
        .unwrap();
    list
}

/// Scrolls with a virtual wheel and touchpad. Not every compositor says when fingers are lifted.
fn scroll_a_list(app: &App, has_lift: bool, open: impl Fn(&dyn Fn(&mut Tree)) -> Window) {
    let list = Cell::new(None);
    let window = open(&|tree| list.set(Some(long_list(tree))));
    // The same list without a screen, which gets the same input.
    let mut ui = Headless::new(app, window.viewport());
    long_list(ui.tree_mut());
    let mut place = None;
    until(app, "the list on the screen", || {
        ui.set_viewport(window.viewport());
        ui.draw().unwrap();
        place = Screen::new().find(&ui);
        place.is_some()
    });
    let (left, top) = place.unwrap();
    let mut devices = Devices::new();
    devices.send(&format!("move {} {} 1280 720", left + 40, top + 40));
    ui.input(Input::PointerMove { x: 40.0, y: 40.0 });
    let list = list.get().unwrap();
    let states = window.tree(|tree| tree.states(list)).unwrap();
    until(app, "the pointer in the list", || states.get().hovered);
    devices.send("wheel 3");
    ui.input(Input::Scroll(Scroll {
        steps_y: 3.0,
        ..Scroll::default()
    }));
    ui.draw().unwrap();
    ui.advance(Duration::from_secs(1));
    ui.draw().unwrap();
    until(app, "the wheel in a list", || {
        Screen::new().find(&ui).is_some()
    });

    let place = window.tree(|tree| tree.scrolled(list)).unwrap();
    let start = place.get().position;
    // Fingers that rest before they are lifted.
    devices.send("swipe 40");
    work(app, Duration::from_millis(200));
    let after = place.get().position;
    assert!(after > start);
    devices.send("fingers 0");
    work(app, Duration::from_millis(200));
    assert_eq!(place.get().position, after);
    // Fingers that are lifted while they move.
    for _ in 0..6 {
        devices.send("swipe 20");
        work(app, Duration::from_millis(8));
    }
    let lifted = place.get().position;
    devices.send("fingers 20");
    let second = Duration::from_secs(1);
    let far = lifted + 3.0 * (after - start);
    if has_lift {
        until(app, "the list goes on", || place.get().position > far);
    }
    let mut last = 0.0;
    until(app, "the list stops", || {
        work(app, second / 5);
        std::mem::replace(&mut last, place.get().position) == last
    });
    let (wakeups, counters) = (app.wakeups(), window.counters());
    app.turn(Some(second)).unwrap();
    assert_eq!(app.wakeups(), wakeups + 1);
    assert_eq!(window.counters(), counters);
    window.close();
}

/// What a popup in these tests shows. It is opaque, so that the screen shows the same.
fn card(tree: &mut Tree, text: &str) {
    let style = BoxStyle {
        padding: Insets::symmetric(30.0, 20.0),
        border: 1.0,
        border_color: Color::rgb(20, 20, 30),
        background: Color::rgb(255, 236, 150),
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), style).unwrap();
    let style = TextStyle {
        color: Color::rgb(20, 20, 30),
        ..TextStyle::default()
    };
    tree.add_label(tree.root(), text, style).unwrap();
}

/// Where a popup is on the screen: left, top, right and bottom.
fn find_card(app: &App, popup: &Window, text: &str) -> [i32; 4] {
    let mut place = None;
    until(app, text, || {
        assert!(popup.is_open(), "the compositor closed {text}");
        if popup.counters().frames == 0 {
            return false;
        }
        let mut ui = Headless::new(app, popup.viewport());
        card(ui.tree_mut(), text);
        ui.draw().unwrap();
        let size = (ui.picture().width as i32, ui.picture().height as i32);
        let found = Screen::new().find(&ui);
        place = found.map(|(x, y)| [x as i32, y as i32, x as i32 + size.0, y as i32 + size.1]);
        place.is_some()
    });
    place.unwrap()
}

/// Popups beside elements in every corner, at every edge and in the middle of the screen.
fn popups_at_every_edge(app: &App, window: &Window) {
    let size = 40.0;
    let mut elements = Vec::new();
    window.tree(|tree| {
        for y in [0.0, 340.0, 680.0] {
            let row = BoxStyle {
                direction: Direction::Row,
                justify: Justify::SpaceBetween,
                height: Length::Px(size),
                ..BoxStyle::default()
            };
            let row = tree.add(tree.root(), row).unwrap();
            for x in [0.0, 620.0, 1240.0] {
                let dot = BoxStyle {
                    width: Length::Px(size),
                    height: Length::Px(size),
                    background: Color::rgb(196, 98, 45),
                    ..BoxStyle::default()
                };
                elements.push((tree.add(row, dot).unwrap(), x as i32, y as i32));
            }
        }
        let page = BoxStyle {
            direction: Direction::Column,
            justify: Justify::SpaceBetween,
            background: Color::rgb(244, 241, 234),
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), page).unwrap();
    });
    for (element, x, y) in elements {
        for side in [Side::Above, Side::Below, Side::Left, Side::Right] {
            let popup = window.open_popup(PopupOptions {
                side,
                align: Align::Center,
                gap: 7,
                ..PopupOptions::beside(element)
            });
            popup.tree(|tree| card(tree, "Beside it"));
            let place = find_card(app, &popup, "Beside it");
            let [left, top, right, bottom] = place;
            let context = format!("{side:?} of {x}, {y}: {place:?}");
            assert!(
                left >= 0 && top >= 0 && right <= 1280 && bottom <= 720,
                "{context}"
            );
            let ways = match side {
                Side::Above | Side::Below => [y - bottom, top - y - 40],
                Side::Left | Side::Right => [x - right, left - x - 40],
            };
            assert!(ways.contains(&7), "{context}");
            let wanted = usize::from(matches!(side, Side::Below | Side::Right));
            let is_in_the_middle = (x, y) == (620, 340);
            assert!(!is_in_the_middle || ways[wanted] == 7, "{context}");
            popup.close();
            work(app, Duration::from_millis(5));
        }
    }
}

/// Opens three menus by a click, each one beside the one before.
fn open_menus(
    app: &App,
    window: &Window,
    devices: &mut Devices,
    keys: &Signal<u32>,
) -> [Window; 3] {
    let menus = Rc::new(RefCell::new(Vec::new()));
    let (list, this, count) = (Rc::clone(&menus), window.clone(), keys.clone());
    window.tree(|tree| {
        let root = tree.root();
        tree.on_event(root, move |event| {
            if !matches!(event, Event::Click) || !list.borrow().is_empty() {
                return Reply::Pass;
            }
            let mut below = this.clone();
            for name in ["First", "Second", "Third"] {
                let popup = below.open_popup(PopupOptions {
                    point: Some((40.0, 25.0)),
                    ..PopupOptions::beside(below.tree(|tree| tree.root()))
                });
                popup.tree(|tree| {
                    card(tree, name);
                    let count = count.clone();
                    tree.on_event(tree.root(), move |event| {
                        if let Event::KeyDown(press) = event
                            && press.key.code == KeyCode::Down
                        {
                            count.update(|n| *n += 1);
                        }
                        Reply::Pass
                    })
                    .unwrap();
                });
                list.borrow_mut().push(popup.clone());
                below = popup;
            }
            Reply::Stop
        })
        .unwrap();
    });
    devices.send("move 300 200 1280 720");
    devices.send("button 1");
    devices.send("button 0");
    until(app, "three menus", || menus.borrow().len() == 3);
    let menus: Vec<_> = menus.borrow().clone();
    find_card(app, &menus[2], "Third");
    let [first, second, third] = &menus[..] else {
        unreachable!();
    };
    assert!(first.is_open() && second.is_open());
    [first.clone(), second.clone(), third.clone()]
}

/// Goes into a submenu and chooses its last entry, only with keys.
fn choose_with_the_keyboard(app: &App, devices: &mut Devices, window: &Window) {
    let chosen = Rc::new(Cell::new(0));
    let entry = |number| {
        let chosen = Rc::clone(&chosen);
        move || chosen.set(number)
    };
    let more = Menu::new().item("Two", entry(2)).item("Three", entry(3));
    let menu = Menu::new().item("One", entry(1)).submenu("More", more);
    let root = window.tree(|tree| tree.root());
    let options = PopupOptions {
        point: Some((40.0, 25.0)),
        ..PopupOptions::beside(root)
    };
    let menu = Theme::default().open_menu(window, options, menu).unwrap();
    until(app, "a menu", || menu.counters().frames > 0);
    work(app, Duration::from_millis(100));
    // Down, down, right, down and Enter.
    for key in [108, 108, 106, 108, 28] {
        devices.send(&format!("key {key} 1"));
        devices.send(&format!("key {key} 0"));
        work(app, Duration::from_millis(100));
    }
    assert_eq!((chosen.get(), menu.is_open()), (3, false));
}

fn popups(app: &App, show: &dyn Fn(&str) -> Window) {
    let fullscreen = |title: &str| {
        let window = show(title);
        window.set_fullscreen(true);
        until(app, "fullscreen", || {
            window.is_fullscreen() && window.viewport().logical_size() == (1280, 720)
        });
        // The compositor still has to put it there. Some do not move an open popup along.
        work(app, Duration::from_millis(200));
        window
    };
    println!("  at every edge");
    let window = fullscreen("edges");
    popups_at_every_edge(app, &window);
    window.close();

    println!("  nested menus");
    let mut devices = Devices::new();
    let keys = app.signal(0);
    let are_open = |menus: &[Window]| menus.iter().map(Window::is_open).collect::<Vec<_>>();
    let press = |devices: &mut Devices, code: u32| {
        devices.send(&format!("key {code} 1"));
        devices.send(&format!("key {code} 0"));
    };
    let (escape, down) = (1, 108);
    let window = fullscreen("menus");
    let menus = open_menus(app, &window, &mut devices, &keys);
    press(&mut devices, down);
    until(app, "a key for the menu", || keys.get() == 1);
    press(&mut devices, escape);
    until(app, "the last one closed", || !menus[2].is_open());
    work(app, Duration::from_millis(100));
    assert_eq!(are_open(&menus), [true, true, false]);
    // The keyboard is back in the one before.
    press(&mut devices, down);
    until(app, "a key for the menu", || keys.get() == 2);
    devices.send("move 900 600 1280 720");
    devices.send("button 1");
    devices.send("button 0");
    until(app, "all closed", || are_open(&menus) == [false; 3]);
    println!("  a menu with entries");
    choose_with_the_keyboard(app, &mut devices, &window);
    window.close();

    println!("  the window goes first");
    let window = fullscreen("parent");
    let menus = open_menus(app, &window, &mut devices, &keys);
    window.close();
    assert_eq!(are_open(&menus), [false; 3]);
    work(app, Duration::from_millis(100));

    println!("  a click on another application");
    // For the compositor this is somebody else, because it has a connection of its own.
    let other = App::without_system_fonts();
    let pink = Color::rgb(250, 90, 170);
    let stranger = other
        .open(&WindowOptions {
            app_id: "wadi-ui.test".to_owned(),
            size: (700, 500),
            ..WindowOptions::default()
        })
        .unwrap();
    stranger.tree(|tree| tree.set(tree.root(), Property::Background, pink).unwrap());
    until(&other, "the other application", || {
        stranger.counters().frames > 0
    });
    work(&other, Duration::from_millis(200));
    let window = show("small");
    work(app, Duration::from_millis(200));
    let mut ui = Headless::new(app, window.viewport());
    ui.draw().unwrap();
    let root = window.tree(|tree| tree.root());
    let paint = |tree: &mut Tree, color| tree.set(tree.root(), Property::Background, color);
    let green = Color::rgb(20, 200, 90);
    window.tree(|tree| paint(tree, green)).unwrap();
    paint(ui.tree_mut(), green).unwrap();
    ui.draw().unwrap();
    let mut place = None;
    until(app, "the small window", || {
        place = Screen::new().find(&ui);
        place.is_some()
    });
    let (x, y) = place.unwrap();
    let click = |devices: &mut Devices, x: usize, y: usize| {
        devices.send(&format!("move {x} {y} 1280 720"));
        devices.send("button 1");
        devices.send("button 0");
    };
    click(&mut devices, x + 5, y + 5);
    work(app, Duration::from_millis(200));
    let menu = window.open_popup(PopupOptions::beside(root));
    menu.tree(|tree| card(tree, "Outside"));
    find_card(app, &menu, "Outside");
    let screen = Screen::new();
    let (x, y) = screen.first([pink.r, pink.g, pink.b]).unwrap();
    click(&mut devices, x + 1, y + 1);
    until(app, "closed by a click", || {
        other.turn(Some(Duration::ZERO)).unwrap();
        !menu.is_open()
    });
    window.close();
    stranger.close();
    other.turn(Some(Duration::ZERO)).unwrap();

    println!("  a thousand of them");
    let window = fullscreen("many");
    let root = window.tree(|tree| tree.root());
    let start = Instant::now();
    for round in 0..1000 {
        let popup = window.open_popup(PopupOptions::beside(root));
        popup.tree(|tree| card(tree, "Again"));
        // Some never get as far as a picture.
        if round % 2 == 0 {
            until(app, "a picture", || {
                assert!(popup.is_open());
                popup.counters().frames > 0
            });
        }
        popup.close();
    }
    println!("  took {:?}", start.elapsed());
    window.close();
}

/// A monitor goes away while a window with a menu is on it.
fn a_monitor_vanishes(app: &App, is_sway: bool, show: &dyn Fn(&str) -> Window) {
    let monitors = app.monitors().unwrap();
    let names = || monitors.with(|all| all.iter().map(|m| m.name.clone()).collect::<Vec<_>>());
    assert_eq!(names(), ["HEADLESS-1"]);
    let first = monitors.get().remove(0);
    assert_eq!((first.size, first.scale), ((1280, 720), 1.0));
    let window = show("projector");
    set_output("HEADLESS-2", &["on", "1280"]);
    until(app, "another monitor", || names().len() == 2);
    set_output("HEADLESS-2", &["scale", "1.6"]);
    let second = || monitors.get().into_iter().find(|m| m.name == "HEADLESS-2");
    until(app, "its scale", || {
        second().is_some_and(|m| m.scale == 1.6)
    });
    let second = second().unwrap();
    window.set_fullscreen_on(second.id);
    until(app, "fullscreen", || window.is_fullscreen());
    work(app, Duration::from_millis(200));
    // Not every compositor does what it is asked for.
    let is_there = window.viewport().logical_size() == second.size;
    println!("  on the other monitor: {is_there}");
    assert!(is_there || !is_sway);
    let root = window.tree(|tree| tree.root());
    let menu = window.open_popup(PopupOptions {
        point: Some((50.0, 50.0)),
        ..PopupOptions::beside(root)
    });
    menu.tree(|tree| card(tree, "Projector"));
    until(app, "the menu", || menu.counters().frames > 0);
    assert_eq!(menu.viewport().scale(), window.viewport().scale());
    assert!(!is_there || menu.viewport().scale() == 1.6);
    set_output("HEADLESS-2", &["off"]);
    until(app, "only one monitor", || names() == ["HEADLESS-1"]);
    work(app, Duration::from_millis(300));
    println!(
        "  the window is open: {}, its menu: {}",
        window.is_open(),
        menu.is_open()
    );
    // Neither its number nor the window do any harm.
    window.set_fullscreen_on(second.id);
    work(app, Duration::from_millis(200));
    menu.close();
    window.close();
    work(app, Duration::from_millis(100));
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

/// Holds a window by its own title bar and by its corner, and asks a question in a dialog.
fn use_a_frame(app: &App, compositor: &str) {
    let pink = Color::rgb(250, 10, 120);
    let options = WindowOptions {
        title: "frame".to_owned(),
        app_id: "wadi-ui.test".to_owned(),
        size: (300, 200),
        min_size: Some((100, 80)),
        own_frame: true,
        ..WindowOptions::default()
    };
    let window = app.open(&options).unwrap();
    window.tree(|tree| {
        let content = Theme::default().frame(tree, &window).unwrap();
        tree.set(content, Property::Background, pink).unwrap();
    });
    let place = || {
        let mut place = None;
        until(app, "the window on the screen", || {
            place = Screen::new().first([250, 10, 120]);
            place.is_some()
        });
        let (x, y) = place.unwrap();
        (x as i32, y as i32)
    };
    place();
    if compositor == "sway" {
        // The settings of this session cut off everything around a window, with its shadow.
        sway("[title=frame] border csd");
    }
    // It may still be on its way to its place.
    work(app, Duration::from_millis(500));
    let mut devices = Devices::new();
    let drag = |devices: &mut Devices, (x, y): (i32, i32), (right, down): (i32, i32)| {
        devices.send(&format!("move {x} {y} 1280 720"));
        work(app, Duration::from_millis(100));
        devices.send("button 1");
        work(app, Duration::from_millis(100));
        // Far enough to begin, and then the rest, which the compositor handles by itself.
        devices.send(&format!("move {} {} 1280 720", x + 6, y + 6));
        work(app, Duration::from_millis(100));
        devices.send(&format!("move {} {} 1280 720", x + right, y + down));
        work(app, Duration::from_millis(100));
        devices.send("button 0");
        work(app, Duration::from_millis(300));
    };

    // The bar is 36 pixels high, above the content.
    let before = place();
    drag(&mut devices, (before.0 + 60, before.1 - 18), (90, 50));
    let after = place();
    println!("  moved from {before:?} to {after:?}");
    let moved = (after.0 - before.0, after.1 - before.1);
    assert!((80..=90).contains(&moved.0) && (40..=50).contains(&moved.1));

    // Outside of what one sees, in the shadow.
    let size = window.viewport().logical_size();
    let corner = (
        after.0 + size.0 as i32 + 3,
        after.1 - 36 + size.1 as i32 + 3,
    );
    // There the window manager has a border of its own, and cuts off the shadow.
    let has_shadow = compositor != "river";
    drag(&mut devices, corner, (60, 40));
    let larger = window.viewport().logical_size();
    println!("  from {size:?} to {larger:?}");
    let grown = (larger.0 - size.0, larger.1 - size.1);
    let is_larger = (50..=60).contains(&grown.0) && (30..=40).contains(&grown.1);
    assert!(is_larger || !has_shadow);

    let dialog = window
        .open_dialog(&WindowOptions {
            size: (200, 100),
            ..options.clone()
        })
        .unwrap();
    until(app, "the dialog", || dialog.counters().frames > 0);
    drop(devices);
    window.close();
    assert!(!dialog.is_open());
}

fn sway(command: &str) {
    run("swaymsg", &[command]);
}

fn set_output(name: &str, change: &[&str]) {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/set-output.py");
    run(script, &[&[name], change].concat());
}

/// The time that this thread had a processor.
fn worked() -> Duration {
    let line = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    let time = line.split_whitespace().next().unwrap();
    Duration::from_nanos(time.parse().unwrap())
}

/// How many pictures there are depends on the computer, so this prints them. `docs/performance.md`
/// has them for one.
#[test]
#[ignore = "needs a private session, see scripts/test-sessions.sh"]
fn a_panel_slides_at_the_rate_of_the_monitor() {
    std::env::var("WADI_UI_PRIVATE_SESSION")
        .expect("only for private sessions: run scripts/test-sessions.sh");
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let second = Duration::from_secs(1);
    for (width, height, labels) in [(420.0, 120.0, 3), (900.0, 600.0, 20)] {
        let window = app
            .open(&WindowOptions {
                app_id: "wadi-ui.test".to_owned(),
                size: (1200, 660),
                ..WindowOptions::default()
            })
            .unwrap();
        let is_right = app.signal(false);
        window.tree(|tree| {
            let panel = BoxStyle {
                direction: Direction::Column,
                width: Length::Px(width),
                height: Length::Px(height),
                shrink: 0.0,
                padding: Insets::all(16.0),
                gap: 8.0,
                radius: 12.0,
                background: Color::rgb(44, 46, 56),
                shadow: Shadow {
                    y: 8.0,
                    blur: 24.0,
                    color: Color::rgba(0, 0, 0, 90),
                    ..Shadow::default()
                },
                ..BoxStyle::default()
            };
            let root = tree.root();
            tree.set(root, Property::Background, Color::rgb(244, 241, 234))
                .unwrap();
            let panel = tree.add(root, panel).unwrap();
            for _ in 0..labels {
                let style = TextStyle {
                    color: Color::rgb(230, 230, 230),
                    ..TextStyle::default()
                };
                tree.add_label(panel, "Battery, two hours left", style)
                    .unwrap();
            }
            let offset = |right: &bool| Offset::new(if *right { 280.0 } else { 0.0 }, 0.0);
            tree.bind(panel, Property::Offset, is_right.map(offset))
                .unwrap();
            let motion = Motion::over(second, Curve::Linear);
            tree.animate(panel, Property::Offset, motion).unwrap();
        });
        // Until the compositor has finished its own motion for the new window.
        work(&app, second);
        let (before, time) = (window.counters(), worked());
        // When each picture was drawn.
        let mut times: Vec<Instant> = Vec::new();
        is_right.set(true);
        until(&app, "the other side", || {
            let frames = window.counters().frames - before.frames;
            if frames > times.len() as u64 {
                times.push(Instant::now());
            }
            times.last().is_some_and(|last| last.elapsed() > second / 5)
        });
        let after = window.counters();
        let count = times.len() as u32;
        let took = times[times.len() - 1] - times[0];
        let pause = times.windows(2).map(|pair| pair[1] - pair[0]).max();
        println!(
            "a panel of {width}x{height}: {count} pictures in {took:.0?}, at most {:.1?} apart, \
             {:.2?} of the processor for each",
            pause.unwrap(),
            (worked() - time) / count
        );
        assert!((5..=250).contains(&count));
        assert_eq!(after.layouts, before.layouts);
        let wakeups = app.wakeups();
        app.turn(Some(second)).unwrap();
        assert_eq!(app.wakeups(), wakeups + 1);
        assert_eq!(window.counters(), after);
        window.close();
    }
}

/// The GPU takes over from the CPU while a picture turns, and gives it back.
#[cfg(feature = "gpu")]
#[test]
#[ignore = "needs a compositor of its own"]
fn a_picture_turns_on_the_gpu() {
    std::env::var("WADI_UI_PRIVATE_SESSION")
        .expect("only for private sessions: run scripts/test-sessions.sh");
    let app = App::without_system_fonts();
    let mut probe = Headless::new(&App::new(), Viewport::new(8, 8, 1.0).unwrap());
    if let Err(why) = probe.use_gpu(true) {
        return println!("the GPU is not tested: {why}");
    }
    let window = app
        .open(&WindowOptions {
            app_id: "wadi-ui.test".to_owned(),
            size: (1100, 660),
            ..WindowOptions::default()
        })
        .unwrap();
    let color = [201, 77, 33];
    let pixels = [color[0], color[1], color[2], 255].repeat(64 * 64);
    let picture = wadi_ui::Image::rgba(64, 64, pixels).unwrap();
    let second = Duration::from_secs(1);
    let (picture, corner) = window.tree(|tree| {
        let root = tree.root();
        let page = BoxStyle {
            align: Align::Center,
            justify: Justify::Center,
            background: Color::rgb(244, 241, 234),
            clip: true,
            ..BoxStyle::default()
        };
        tree.set_style(root, page).unwrap();
        let size = |side| BoxStyle {
            width: Length::Px(side),
            height: Length::Px(side),
            shrink: 0.0,
            ..BoxStyle::default()
        };
        let corner = tree.add(root, size(4.0)).unwrap();
        let picture = tree.add_image(root, picture, size(760.0)).unwrap();
        let motion = Motion::over(2 * second, Curve::Linear);
        tree.animate(picture, Property::Rotation, motion).unwrap();
        (picture, corner)
    });
    app.keep_gpu(second);
    work(&app, second);
    // River makes the window so small that the GPU would not be worth it.
    let (width, height) = window.viewport().physical_size();
    if width * height < 600_000 {
        window.use_gpu(wadi_ui::UseGpu::Always);
    }
    window.tree(|tree| tree.set(picture, Property::Rotation, 45.0).unwrap());
    until(&app, "the GPU", || window.counters().gpu_frames > 0);
    let (first, mut times) = (window.counters(), vec![Instant::now()]);
    let find = || Screen::new().first(color);
    until(&app, "the end of the motion", || {
        let frames = window.counters().frames - first.frames;
        if frames >= times.len() as u64 {
            times.push(Instant::now());
        }
        times.last().is_some_and(|last| last.elapsed() > second / 5)
    });
    let last = window.counters();
    assert_eq!(
        last.gpu_frames - first.gpu_frames,
        last.frames - first.frames
    );
    let pause = times.windows(2).map(|pair| pair[1] - pair[0]).max();
    println!(
        "a picture that turns: {} pictures by the CPU, then {} by the GPU, at most {:.1?} apart",
        first.frames,
        last.gpu_frames,
        pause.unwrap()
    );
    let place = find();
    assert!(place.is_some());
    window.use_gpu(wadi_ui::UseGpu::WhenNeeded);
    until(&app, "the GPU went away", || !app.has_gpu());

    // The CPU draws the same.
    let red = Color::rgb(200, 0, 0);
    window.tree(|tree| tree.set(corner, Property::Background, red).unwrap());
    work(&app, second / 5);
    assert_eq!(window.counters().gpu_frames, last.gpu_frames);
    assert_eq!(window.counters().frames, last.frames + 1);
    let [is, was] = [find(), place].map(Option::unwrap);
    assert!(
        is.0.abs_diff(was.0) <= 1 && is.1.abs_diff(was.1) <= 1,
        "{is:?} {was:?}"
    );
    window.close();
}

#[test]
#[ignore = "needs a private session, see scripts/test-sessions.sh"]
fn somebody_writes_on_a_real_compositor() {
    let compositor = std::env::var("WADI_UI_PRIVATE_SESSION")
        .expect("only for private sessions: run scripts/test-sessions.sh");
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    // Inside of another compositor, the keyboard has only one layout.
    let has_layouts = compositor != "wadi";
    if has_layouts {
        // The pointer only knows one monitor.
        set_output("HEADLESS-2", &["off"]);
    }
    write(&app, has_layouts, compositor == "sway", |build| {
        let window = app
            .open(&WindowOptions {
                app_id: "wadi-ui.test".to_owned(),
                size: (400, 250),
                ..WindowOptions::default()
            })
            .unwrap();
        window.tree(build);
        window
    });
}

#[test]
#[ignore = "needs a private session, see scripts/test-sessions.sh"]
fn something_is_dragged_on_a_real_compositor() {
    let compositor = std::env::var("WADI_UI_PRIVATE_SESSION")
        .expect("only for private sessions: run scripts/test-sessions.sh");
    if compositor != "wadi" {
        // The pointer only knows one monitor.
        set_output("HEADLESS-2", &["off"]);
    }
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let window = app
        .open(&WindowOptions {
            app_id: "wadi-ui.test".to_owned(),
            size: (300, 240),
            ..WindowOptions::default()
        })
        .unwrap();
    // From red to green, and blue takes nothing.
    let colors = [[250, 10, 20], [10, 250, 20], [20, 10, 250]];
    let got = Rc::<RefCell<Vec<Content>>>::default();
    let (is_over, text) = (app.signal(States::default()), app.signal(String::new()));
    let files = || Content::from(vec![PathBuf::from("/tmp/a file"), "/ملاحظات".into()]);
    window
        .build(&Theme::default(), |ui| {
            let [red, green, blue] = colors.map(|[r, g, b]| Color::rgb(r, g, b));
            let source = ui.column().height(60).background(red);
            source.on_give(move || Some(files()));
            let (log, known) = (Rc::clone(&got), is_over.clone());
            let target = ui
                .column()
                .height(60)
                .background(move |_: &Look, states: States| {
                    known.set(states);
                    green
                });
            target.on_receive(Kinds::FILES, move |content| {
                log.borrow_mut().push(content.clone())
            });
            ui.column().height(60).background(blue);
            ui.field("Text", &text, "").grow(1);
        })
        .unwrap();
    let mut places = [None; 3];
    until(&app, "the window on the screen", || {
        let screen = Screen::new();
        places = colors.map(|color| screen.first(color));
        places.iter().all(Option::is_some)
    });
    let [from, green, blue] = places.map(|place| {
        let (x, y) = place.unwrap();
        (x + 100, y + 30)
    });
    let mut devices = Devices::new();
    let mut drag = |to: (usize, usize)| {
        let mut to_place = |(x, y): (usize, usize)| {
            devices.send(&format!("move {x} {y} 1280 720"));
            work(&app, Duration::from_millis(60));
        };
        to_place(from);
        devices.send("button 1");
        for step in 1..=5 {
            let part = |from: usize, to: usize| (from * (5 - step) + to * step) / 5;
            let place = (part(from.0, to.0), part(from.1, to.1));
            devices.send(&format!("move {} {} 1280 720", place.0, place.1));
            work(&app, Duration::from_millis(60));
        }
        let was_over = is_over.get().dropping;
        devices.send("button 0");
        work(&app, Duration::from_millis(100));
        was_over
    };
    for turn in 1..=2 {
        println!("files, for the {turn}. time");
        assert!(drag(green));
        until(&app, "the files", || !got.borrow().is_empty());
        assert_eq!(got.take(), [files()]);
        // Nobody takes them there.
        assert!(!drag(blue));
        assert!(got.take().is_empty());
        assert!(!is_over.get().dropping);
    }
    println!("paths as a text");
    assert!(!drag((blue.0, blue.1 + 60)));
    until(&app, "the paths", || !text.with(String::is_empty));
    assert_eq!(text.get(), "/tmp/a file /ملاحظات");
}

#[test]
#[ignore = "needs a private session, see scripts/test-sessions.sh"]
fn windows_on_a_real_compositor() {
    let compositor = std::env::var("WADI_UI_PRIVATE_SESSION")
        .expect("only for private sessions: run scripts/test-sessions.sh");
    let is_sway = compositor == "sway";
    // Wadi shows its only monitor in a window, which cannot change much.
    let has_monitors = compositor != "wadi";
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

    if has_monitors {
        // It is only there for one of the tests.
        set_output("HEADLESS-2", &["off"]);
    }

    println!("open");
    let first = open("first", paper);
    compare(&app, &first, &number, paper);
    println!("change");
    number.set(8);
    compare(&app, &first, &number, paper);

    println!("another scale");
    for scale in ["2", "1.25", "1.6", "1"].iter().filter(|_| has_monitors) {
        set_output("HEADLESS-1", &["scale", scale]);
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
        sway("workspace hidden");
        work(&app, Duration::from_millis(500));
        let frames = first.counters().frames;
        for value in 10..60 {
            number.set(value);
            work(&app, Duration::from_millis(10));
        }
        let drawn = first.counters().frames - frames;
        // The one that was on its way when the window vanished.
        assert!(drawn <= 1, "{drawn} pictures that nobody saw");
        sway("workspace back_and_forth");
        compare(&app, &first, &number, paper);
    }

    println!("a pointer and a keyboard");
    // Inside of another compositor, the keyboard has only one layout.
    let layouts = if has_monitors { 2 } else { 1 };
    use_controls(&app, layouts, |build| show("controls", build));
    println!("a title bar of its own");
    use_a_frame(&app, &compositor);
    println!("a list with 100,000 rows");
    // Inside of another compositor, Wadi hides that the device is a touchpad.
    scroll_a_list(&app, compositor != "wadi", |build| show("list", build));

    println!("popups");
    let blank = |title: &str| show(title, &|_| {});
    popups(&app, &blank);
    if has_monitors {
        println!("a monitor vanishes");
        a_monitor_vanishes(&app, is_sway, &blank);
    }
    if is_sway {
        // It was on the other monitor for a moment.
        sway("[title=first] focus");
    }
    compare(&app, &first, &number, paper);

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
        let mut devices = Devices::new();
        for command in [
            "key 125 1",
            "modifiers 64 0",
            "key 16 1",
            "key 16 0",
            "key 125 0",
            "modifiers 0 0",
        ] {
            devices.send(command);
        }
        until(&app, "closed", || !third.is_open());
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
