//! Pictures that keep moving are drawn by the GPU, and nobody notices.
//!
//! On a computer without a GPU only the tests without one say something.

#![cfg(feature = "gpu")]
#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/session.rs"]
mod session;

use std::process::Command;
use std::time::{Duration, Instant};

use compositor::EVERYTHING;
use session::{Session, options};
use wadi_ui::{
    App, BoxStyle, Color, ElementId, Headless, Image, Length, Property, Tree, UseGpu, Viewport,
    Window,
};

const SIZE: (u32, u32) = (900, 640);
const WHITE: Color = Color::rgb(255, 255, 255);
const BLACK: Color = Color::rgb(0, 0, 0);

fn has_gpu() -> bool {
    let mut ui = Headless::new(&App::new(), Viewport::new(8, 8, 1.0).unwrap());
    let result = ui.use_gpu(true);
    if let Err(why) = &result {
        eprintln!("not tested: {why}");
    }
    result.is_ok()
}

fn image() -> Image {
    let pixel = |at: u32| [(at % 80) as u8 * 3, (at / 80) as u8 * 3, 120, 255];
    Image::rgba(80, 60, (0..80 * 60).flat_map(pixel).collect()).unwrap()
}

/// A picture that fills most of the window, and a small box. Returns both.
fn build(tree: &mut Tree, image: &Image) -> (ElementId, ElementId) {
    let root = tree.root();
    tree.set(root, Property::Background, Color::rgb(244, 241, 234))
        .unwrap();
    let size = |width, height| BoxStyle {
        width: Length::Px(width),
        height: Length::Px(height),
        shrink: 0.0,
        ..BoxStyle::default()
    };
    let small = tree.add(root, size(20.0, 20.0)).unwrap();
    let picture = tree
        .add_image(root, image.clone(), size(840.0, 600.0))
        .unwrap();
    (picture, small)
}

/// A window with a picture, and the same without a display.
struct Pair {
    session: Session,
    window: Window,
    elements: (ElementId, ElementId),
    reference: Headless,
    copies: (ElementId, ElementId),
}

impl Pair {
    fn new() -> Self {
        let mut session = Session::new(EVERYTHING);
        let window = session.open(&options(SIZE.0, SIZE.1));
        let image = image();
        let elements = window.tree(|tree| build(tree, &image));
        let viewport = Viewport::new(SIZE.0, SIZE.1, 1.0).unwrap();
        let mut reference = Headless::new(&session.app, viewport);
        let copies = build(reference.tree_mut(), &image);
        let mut new = Self {
            session,
            window,
            elements,
            reference,
            copies,
        };
        new.session.settle();
        new.reference.draw().unwrap();
        new.session.app.wait_for_images();
        new.session.settle();
        new.compare();
        new
    }

    fn turn(&mut self, degrees: f32) {
        let turn = |tree: &mut Tree, id| tree.set(id, Property::Rotation, degrees).unwrap();
        self.window.tree(|tree| turn(tree, self.elements.0));
        turn(self.reference.tree_mut(), self.copies.0);
        self.session.settle();
    }

    fn color(&mut self, color: Color) {
        let set = |tree: &mut Tree, id| tree.set(id, Property::Background, color).unwrap();
        self.window.tree(|tree| set(tree, self.elements.1));
        set(self.reference.tree_mut(), self.copies.1);
        self.session.settle();
    }

    /// Turns the picture a little for each frame, until something is true.
    fn turn_until(&mut self, what: &str, is_done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !is_done(self) {
            assert!(start.elapsed() < Duration::from_secs(20), "never {what}");
            self.turn(start.elapsed().as_secs_f32() * 10.0 % 30.0 + 1.0);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The compositor shows what the CPU would have drawn. It only takes over what the window said that
    /// it changed.
    fn compare(&mut self) {
        self.reference.draw().unwrap();
        let screen = &self.session.compositor.desk.surfaces[0].screen;
        let expected = self.reference.picture().pixels;
        assert_eq!(screen.len(), expected.len());
        let pairs = screen
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.as_chunks::<4>().0);
        for (at, ([b, g, r, a], other)) in pairs.enumerate() {
            let is_close = [r, g, b, a]
                .iter()
                .zip(other)
                .all(|(a, b)| a.abs_diff(*b) <= 8);
            assert!(is_close, "pixel {at}: {:?} is not {other:?}", [r, g, b, a]);
        }
    }

    fn gpu_frames(&self) -> u64 {
        self.window.counters().gpu_frames
    }

    /// Lets time pass. Returns how often the application woke up.
    fn rest(&mut self, time: Duration) -> u64 {
        let (start, before) = (Instant::now(), self.session.app.wakeups());
        while let Some(left) = time.checked_sub(start.elapsed()) {
            self.session.app.turn(Some(left)).unwrap();
            self.session.compositor.turn();
        }
        // The end of the time is one too.
        self.session.app.wakeups() - before - 1
    }
}

#[test]
fn a_lasting_motion_goes_to_the_gpu_and_leaves_it_at_the_end() {
    if !has_gpu() {
        return;
    }
    let mut pair = Pair::new();
    pair.session.app.keep_gpu(Duration::from_secs(60));
    let start = Instant::now();
    pair.turn_until("on the GPU", |pair| pair.gpu_frames() > 0);
    assert!(start.elapsed() >= Duration::from_millis(250));
    assert!(pair.session.app.has_gpu());
    pair.compare();
    pair.turn_until("far", |pair| pair.gpu_frames() > 5);
    let last_motion = Instant::now();
    pair.compare();

    // Another change comes some time after the motion. All is drawn again once, and then only what
    // changes.
    std::thread::sleep(Duration::from_millis(600));
    let before = pair.window.counters();
    pair.color(Color::rgb(200, 20, 20));
    let after = pair.window.counters();
    assert_eq!(after.gpu_frames, before.gpu_frames);
    let all = u64::from(SIZE.0 * SIZE.1);
    assert_eq!(after.painted_pixels - before.painted_pixels, all);
    pair.compare();
    for color in [Color::rgb(20, 200, 20), Color::rgb(20, 20, 200), WHITE] {
        pair.color(color);
    }
    let last = pair.window.counters();
    assert_eq!(last.gpu_frames, before.gpu_frames);
    // The second buffer comes from the GPU too.
    assert!(last.painted_pixels - after.painted_pixels <= all + 3 * 2 * 400);
    pair.compare();

    // It goes away with one wakeup, and does not come back by itself.
    assert!(pair.session.app.has_gpu());
    // However long all of this took.
    let kept = last_motion.elapsed() + Duration::from_millis(500);
    pair.session.app.keep_gpu(kept);
    let (start, wakeups) = (Instant::now(), pair.session.app.wakeups());
    let long = Duration::from_secs(4);
    pair.session.app.turn(Some(long)).unwrap();
    assert!(start.elapsed() < long / 2);
    assert!(!pair.session.app.has_gpu());
    assert_eq!(pair.session.app.wakeups(), wakeups + 1);
    assert_eq!(pair.rest(Duration::from_millis(300)), 0);
    pair.compare();

    pair.turn_until("again on the GPU", |pair| {
        pair.gpu_frames() > last.gpu_frames
    });
    pair.compare();
}

#[test]
fn an_application_can_choose() {
    if !has_gpu() {
        return;
    }
    let mut pair = Pair::new();
    let app = pair.session.app.clone();
    app.keep_gpu(Duration::from_millis(100));
    pair.window.use_gpu(UseGpu::Never);
    let start = Instant::now();
    pair.turn_until("late", |_| start.elapsed() > Duration::from_millis(500));
    assert!(!app.has_gpu());
    assert_eq!(pair.gpu_frames(), 0);

    // Even the smallest change, and it stays while the window is open.
    pair.window.use_gpu(UseGpu::Always);
    pair.color(BLACK);
    let start = Instant::now();
    while !app.has_gpu() {
        assert!(start.elapsed() < Duration::from_secs(20));
        pair.rest(Duration::from_millis(20));
    }
    assert_eq!(pair.gpu_frames(), 0);
    pair.color(WHITE);
    assert_eq!(pair.gpu_frames(), 1);
    pair.compare();
    assert_eq!(pair.rest(Duration::from_millis(400)), 0);
    assert!(app.has_gpu());
    pair.window.use_gpu(UseGpu::WhenNeeded);
    pair.rest(Duration::from_millis(200));
    assert!(!app.has_gpu());
}

#[test]
fn an_announced_motion_is_on_the_gpu_from_its_first_frame() {
    if !has_gpu() {
        return;
    }
    let mut pair = Pair::new();
    let app = pair.session.app.clone();
    app.prepare_gpu();
    let start = Instant::now();
    while !app.has_gpu() {
        assert!(start.elapsed() < Duration::from_secs(4));
        pair.rest(Duration::from_millis(20));
    }
    assert_eq!(pair.gpu_frames(), 0);
    pair.turn(3.0);
    assert_eq!(pair.gpu_frames(), 1);
    pair.compare();
    // Small changes do not count as motion.
    std::thread::sleep(Duration::from_millis(600));
    pair.color(WHITE);
    assert_eq!(pair.gpu_frames(), 1);
    // If nothing moves, it goes away too.
    app.keep_gpu(Duration::ZERO);
    pair.rest(Duration::from_millis(150));
    assert!(!app.has_gpu());
    // But it stays from one frame to the next.
    let before = pair.gpu_frames();
    pair.turn_until("on the GPU", |pair| pair.gpu_frames() > before);
    for degrees in 0..5 {
        pair.turn(degrees as f32);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(pair.gpu_frames(), before + 6);
}

/// Runs itself again with settings that make the loader of Vulkan find nothing, or a driver that is no
/// library.
#[test]
fn without_a_gpu_that_works_the_cpu_draws() {
    if std::env::var_os("WADI_UI_WITHOUT_GPU").is_some() {
        assert!(!has_gpu());
        let mut pair = Pair::new();
        pair.window.use_gpu(UseGpu::Always);
        for step in 1..20 {
            pair.turn(step as f32);
            pair.rest(Duration::from_millis(20));
        }
        pair.compare();
        assert_eq!(pair.gpu_frames(), 0);
        assert!(!pair.session.app.has_gpu());
        return;
    }
    let folder = env!("CARGO_TARGET_TMPDIR");
    let driver = format!("{folder}/broken-driver.json");
    let library = format!("{folder}/broken-driver.so");
    std::fs::write(&library, "not a library").unwrap();
    let text = format!(
        r#"{{"file_format_version": "1.0.0", "ICD": {{"library_path": "{library}", "api_version": "1.3.0"}}}}"#
    );
    std::fs::write(&driver, text).unwrap();
    for drivers in ["/nonexistent.json", &driver] {
        let name = "without_a_gpu_that_works_the_cpu_draws";
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("WADI_UI_WITHOUT_GPU", "1")
            .env("VK_DRIVER_FILES", drivers)
            .env("VK_LOADER_LAYERS_DISABLE", "~all~")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&child.stderr);
        assert!(child.status.success(), "{said}");
        // Once, and not for every frame.
        let reason = "the processor draws everything, because the GPU failed";
        assert_eq!(said.matches(reason).count(), 1, "{said}");
    }
}
