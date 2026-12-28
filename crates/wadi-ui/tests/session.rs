//! Windows on a real compositor. `scripts/test-sessions.sh` runs this in private sessions.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::process::Command;
use std::time::{Duration, Instant};

use wadi_ui::{
    Align, App, BoxStyle, Color, Direction, Headless, Insets, Justify, Property, Signal, TextStyle,
    Tree, Viewport, WaylandError, Window, WindowError, WindowOptions,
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

    /// Whether a picture is somewhere on the screen, with every pixel.
    fn shows(&self, ui: &Headless) -> bool {
        let picture = ui.picture();
        let wanted: Vec<_> = picture.pixels.chunks_exact(4).map(|p| &p[..3]).collect();
        let wanted: Vec<_> = wanted
            .chunks_exact(picture.width as usize)
            .map(<[_]>::concat)
            .collect();
        let rows: Vec<_> = self.pixels.chunks_exact(self.width * 3).collect();
        let length = wanted[0].len();
        rows.windows(wanted.len()).any(|rows| {
            (0..=rows[0].len() - length).step_by(3).any(|x| {
                let mut both = rows.iter().zip(&wanted);
                both.all(|(row, wanted)| row[x..x + length] == wanted[..])
            })
        })
    }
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
        if Screen::new().shows(&ui) {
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
    let open = |title: &str, color| {
        let window = app
            .open(&WindowOptions {
                title: title.to_owned(),
                app_id: "wadi-ui.test".to_owned(),
                size: (400, 250),
                min_size: Some((100, 80)),
                ..WindowOptions::default()
            })
            .unwrap();
        window.tree(|tree| page(tree, &number, color));
        until(&app, "the first picture", || window.counters().frames > 0);
        window
    };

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
