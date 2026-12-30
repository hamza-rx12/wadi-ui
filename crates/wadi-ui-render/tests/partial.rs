//! Drawing only what changed has to give the same pixels as drawing everything.
//!
//! A failure prints the seed. `WADI_UI_SEEDS=500 cargo test --release --test partial` runs more.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/motions.rs"]
mod motions;
#[path = "../../../tests/support/random.rs"]
mod random;
#[path = "../../../tests/support/styles.rs"]
mod styles;

use std::time::Duration;
use wadi_ui_core::{Image, ImageLoad};

use motions::{move_somehow, random_motion};
use random::Random;
use styles::{random_style, random_text};
use wadi_ui_core::{
    Areas, BoxShape, BoxStyle, Button, ClipShape, Color, Command, Composition, Derived, ElementId,
    Field, Fonts, Frame, Input, Insets, Key, KeyCode, Length, MAX_DEPTH, Margin, Modifiers, Offset,
    PixelRect, Property, Runtime, Scroll, Shadow, Shape, TextStyle, Tree, TreeError, View,
    Viewport,
};
use wadi_ui_render::{Painter, PixelOrder};

const SCALES: [f64; 3] = [1.0, 1.25, 1.6];
const STEPS: usize = 150;

/// Every third size never loads. So a picture that had another size before keeps it.
fn pictures() -> impl FnMut(&Image, (u32, u32)) -> ImageLoad {
    let mut cache = std::collections::HashMap::new();
    move |_, size| {
        let load = cache.entry(size).or_insert_with(ImageLoad::default);
        if (size.0 + size.1).is_multiple_of(3) {
            return load.clone();
        }
        load.get_or_init(|| {
            let count = size.0 as usize * size.1 as usize;
            let bytes = (0..count).flat_map(|at| [70, at as u8, 150, 255]).collect();
            wadi_ui_render::raster(size, bytes)
        });
        load.clone()
    }
}

fn test_fonts() -> Fonts {
    let mut fonts = Fonts::without_system();
    for file in fonts::FONTS {
        fonts.add(file.to_vec()).unwrap();
    }
    fonts
}

/// A picture that is kept from frame to frame, and what it lacks.
struct Buffer {
    pixels: Vec<u8>,
    lacks: Areas,
}

fn seeds() -> u64 {
    let seeds = std::env::var("WADI_UI_SEEDS").ok();
    seeds.map_or(36, |seeds| seeds.parse().expect("a number of seeds"))
}

/// Runs a test with all seeds, on all processors.
fn each_seed<T: Send>(test: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(4, usize::from) as u64;
    std::thread::scope(|scope| {
        let start = |thread| {
            let seeds = (thread..seeds()).step_by(threads as usize);
            let test = &test;
            scope.spawn(move || seeds.map(test).collect::<Vec<_>>())
        };
        let running: Vec<_> = (0..threads).map(start).collect();
        let done = running
            .into_iter()
            .flat_map(|thread| thread.join().unwrap());
        done.collect()
    })
}

/// The first place at which two pictures differ.
fn difference(is: &[u8], should: &[u8], width: u32) -> Option<String> {
    let at = (0..should.len()).find(|at| is[*at] != should[*at])?;
    let (x, y) = (at / 4 % width as usize, at / 4 / width as usize);
    let (is, should) = (is[at], should[at]);
    Some(format!("byte {at} at {x}, {y} is {is}, not {should}"))
}

#[test]
fn a_partial_picture_equals_a_full_one() {
    let results = each_seed(|seed| {
        // Every combination of scale, number of buffers and background.
        let [scale, buffers] = [seed, seed / 3].map(|part| part as usize % 3);
        let order = [PixelOrder::Rgba, PixelOrder::Bgra][seed as usize / 18 % 2];
        compare(
            seed,
            SCALES[scale],
            1 + buffers,
            seed / 9 % 2 == 0,
            order,
            false,
        )
    });
    // Some seeds hide everything early, so only all of them together say something.
    let sum = |part: usize| results.iter().map(|result| result[part]).sum::<u64>();
    let [frames, rings, drawn, all] = [0, 1, 2, 3].map(sum);
    let steps = (results.len() * STEPS) as u64;
    assert!(frames > steps / 2, "{frames} frames in {steps} steps");
    assert!(rings > steps / 20, "{rings} rings in {steps} steps");
    // Shadows are often larger than what throws them, and some elements are three times as large. The
    // tests of the core say how much one motion draws.
    assert!(drawn < all * 9 / 10, "{drawn} of {all} pixels");
    #[cfg(feature = "gpu")]
    gpu::assert_many_were_compared(steps);
}

/// The test above has few fields, and most of them cannot be seen for long.
#[test]
fn writing_draws_all_that_it_changes() {
    let results = each_seed(|seed| {
        let scale = SCALES[seed as usize % 3];
        compare(
            seed,
            scale,
            1 + seed as usize / 3 % 3,
            false,
            PixelOrder::Rgba,
            true,
        )
    });
    let sum = |part: usize| results.iter().map(|result| result[part]).sum::<u64>();
    let steps = (results.len() * STEPS) as u64;
    // Many keys change nothing, such as those that go beyond an end.
    assert!(sum(0) > steps / 3, "{} frames in {steps} steps", sum(0));
    // The field is small, and mostly only a part of it changes.
    assert!(sum(2) < sum(3) / 5, "{} of {} pixels", sum(2), sum(3));
}

/// A field that can be seen, with room for a few letters.
fn add_visible_field(tree: &mut Tree, random: &mut Random) -> ElementId {
    let (text, style) = random_text(random);
    let text = tree.runtime().signal(text.to_owned());
    let options = Field {
        placeholder: random_text(random).0.into(),
        is_password: random.below(4) == 0,
        many_lines: random.below(2) == 0,
        ..Field::default()
    };
    let field = tree.add_field(tree.root(), &text, style, options).unwrap();
    let style = BoxStyle {
        width: Length::Px(random.pick(&[40.0, 90.5, 150.0])),
        padding: Insets::all(random.pick(&[0.0, 3.3, 6.0])),
        border: random.pick(&[0.0, 1.0]),
        radius: random.pick(&[0.0, 5.0]),
        background: Color::rgb(250, 240, 230),
        shrink: 0.0,
        ..BoxStyle::default()
    };
    tree.set_style(field, style).unwrap();
    field
}

/// Returns the number of frames, how often an element got the focus, and the pixels drawn for the
/// partial and the full pictures.
fn compare(
    seed: u64,
    scale: f64,
    buffers: usize,
    is_opaque: bool,
    order: PixelOrder,
    only_writes: bool,
) -> [u64; 4] {
    let context =
        format!("seed {seed}: scale {scale}, {buffers} buffers, opaque {is_opaque}, {order:?}");
    let mut random = Random(seed);
    let mut fonts = test_fonts();
    let mut view = View::new(Viewport::new(180, 130, scale).unwrap(), &Runtime::new());
    let root = view.tree().root();
    let mut alive = vec![root];
    let (mut painter, mut reference) = (Painter::new(), Painter::new());
    let (mut kept, mut full) = (Vec::<Buffer>::new(), Vec::new());
    let (mut frames, mut size) = (0, (0, 0));
    let mut load = pictures();
    let mut rings = 0;
    let mut now = Duration::ZERO;
    if only_writes {
        alive.push(add_visible_field(view.tree_mut(), &mut random));
    }
    for step in 0..STEPS {
        for _ in 0..random.pick(&[1, 1, 1, 4]) {
            if !only_writes {
                change(view.tree_mut(), &mut alive, &mut random);
            } else if random.below(4) == 0 {
                let part = random.below(5)..random.below(9);
                view.tree_mut().select(alive[1], part).unwrap();
            } else {
                write_somehow(&mut view, &alive, &mut random, &mut fonts, now);
            }
        }
        if is_opaque {
            let style = BoxStyle {
                background: Color::rgb(random.pick(&[250, 250, 250, 240]), 240, 230),
                opacity: 1.0,
                border: 0.0,
                shadow: Shadow::default(),
                ..*view.tree().style(root).unwrap()
            };
            view.tree_mut().set_style(root, style).unwrap();
        }
        match random.below(60) {
            _ if only_writes => {}
            0 => {
                let width = random.pick(&[180, 181, 150]);
                view.set_viewport(Viewport::new(width, 130, scale).unwrap());
            }
            1 => view.show_changes(random.below(3) == 0),
            13 => view.set_room(random.below(2) == 0),
            2..=12 => {
                // The ring goes to another element.
                for element in &alive {
                    let is_focusable = random.below(4) == 0;
                    let _ = view.tree_mut().set_focusable(*element, is_focusable);
                }
                view.input(Input::Active(random.below(8) != 0));
                let (code, latin) = (KeyCode::Tab, None);
                view.input(Input::KeyDown(Key { code, latin }));
                assert!(view.next_call(true, &mut fonts).is_none());
                rings += u64::from(view.tree().focused().is_some());
            }
            14..=34 => write_somehow(&mut view, &alive, &mut random, &mut fonts, now),
            _ => {}
        }
        match random.below(6) {
            0 => {
                let (x, y) = (random.below(180) as f64, random.below(130) as f64);
                view.input(Input::PointerMove { x, y });
                view.input(Input::Scroll(Scroll {
                    steps_y: random.pick(&[1.0, -1.0, 3.0]),
                    ..Scroll::default()
                }));
                assert!(view.next_call(true, &mut fonts).is_none());
            }
            1 => {
                for y in [13.0, 7.7] {
                    let time = now + Duration::from_millis(y as u64);
                    view.input(Input::Scroll(Scroll {
                        y,
                        time,
                        ..Scroll::default()
                    }));
                    assert!(view.next_call(true, &mut fonts).is_none());
                }
                view.input(Input::ScrollEnd(now + Duration::from_millis(14)));
                assert!(view.next_call(true, &mut fonts).is_none());
            }
            _ => {}
        }
        now += Duration::from_millis(random.pick(&[0, 7, 16, 16, 90, 400]));
        // An application does this until everything is there. Whoever does not still gets a right picture.
        for _ in 0..random.pick(&[0, 1, 8]) {
            view.tree_mut().update();
            if !view.arrange(now, &mut fonts) {
                break;
            }
        }
        let Some(frame) = view.frame_with_images(now, &mut fonts, &mut load) else {
            continue;
        };
        frames += 1;
        let whole = Areas::whole(frame.width, frame.height);
        let length = frame.width as usize * frame.height as usize * 4;
        if size != (frame.width, frame.height) {
            size = (frame.width, frame.height);
            // New buffers hold anything. Every pixel of them has to be drawn once.
            let new = || Buffer {
                pixels: vec![0x5a; length],
                lacks: whole.clone(),
            };
            kept = std::iter::repeat_with(new).take(buffers).collect();
            full = vec![0; length];
        }
        for buffer in &mut kept {
            buffer.lacks.add_all(frame.changed);
        }
        let buffer = &mut kept[frames % buffers];
        painter
            .paint(&frame, &buffer.lacks, order, &mut buffer.pixels)
            .unwrap();
        buffer.lacks.clear();
        reference
            .paint(&frame, &whole, PixelOrder::Rgba, &mut full)
            .unwrap();
        let expected = match order {
            PixelOrder::Rgba => full.clone(),
            PixelOrder::Bgra => {
                let swap = |pixel: &[u8]| [pixel[2], pixel[1], pixel[0], pixel[3]];
                full.chunks(4).flat_map(swap).collect()
            }
        };
        if let Some(difference) = difference(&buffer.pixels, &expected, size.0) {
            panic!("{context}, step {step}: {difference}");
        }
        #[cfg(feature = "gpu")]
        if step % 8 == 0 {
            gpu::assert_looks_the_same(&frame, &full, &format!("{context}, step {step}"));
        }
    }
    let (drawn, all) = (painter.painted_pixels(), reference.painted_pixels());
    [frames as u64, rings, drawn, all]
}

/// The GPU does not give exactly the same pixels, but nobody can see the difference.
#[cfg(feature = "gpu")]
mod gpu {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};

    use super::*;
    use wadi_ui_render::GpuPainter;

    static GPU: OnceLock<Option<Mutex<GpuPainter>>> = OnceLock::new();
    static DRAWN: AtomicU64 = AtomicU64::new(0);

    pub(super) fn assert_looks_the_same(frame: &Frame<'_>, expected: &[u8], context: &str) {
        let gpu = GPU.get_or_init(|| {
            let gpu = GpuPainter::open().map_err(|why| eprintln!("the GPU is not tested: {why}"));
            gpu.ok().map(Mutex::new)
        });
        let Some(gpu) = gpu else { return };
        let mut gpu = gpu.lock().unwrap_or_else(PoisonError::into_inner);
        if !gpu.fits(frame) {
            return;
        }
        let whole = Areas::whole(frame.width, frame.height);
        let mut pixels = vec![0; expected.len()];
        gpu.paint(frame, &whole, PixelOrder::Rgba, &mut pixels)
            .unwrap_or_else(|why| panic!("{context}: {why}"));
        // If a whole interface shrinks to a few pixels, what each layer rounds adds up in them.
        let pairs = || pixels.iter().zip(expected);
        let count = pairs().filter(|(is, should)| is.abs_diff(**should) > 8);
        let limit = if count.count() > 4 { 8 } else { 24 };
        let is_other = |(is, should): (&u8, &u8)| is.abs_diff(*should) > limit;
        if let Some(at) = pairs().position(is_other) {
            let (x, y) = (at / 4 % frame.width as usize, at / 4 / frame.width as usize);
            let (is, should) = (pixels[at], expected[at]);
            panic!("{context}: at {x}, {y} the GPU has {is}, not {should}");
        }
        DRAWN.fetch_add(1, Ordering::Relaxed);
    }

    /// Few frames may be too difficult for the GPU.
    pub(super) fn assert_many_were_compared(steps: u64) {
        let drawn = DRAWN.load(Ordering::Relaxed);
        let has_gpu = GPU.get().is_some_and(Option::is_some);
        assert!(!has_gpu || drawn > steps / 32, "{drawn} of {steps} steps");
    }
}

/// This finds what depends on the place of an area much sooner than the test above.
#[test]
fn any_area_can_be_drawn_alone() {
    each_seed(|seed| {
        let mut random = Random(seed);
        let mut fonts = test_fonts();
        let scale = random.pick(&SCALES);
        let mut view = View::new(Viewport::new(180, 130, scale).unwrap(), &Runtime::new());
        let mut alive = vec![view.tree().root()];
        for _ in 0..80 {
            change(view.tree_mut(), &mut alive, &mut random);
        }
        let Some(frame) = view.frame_with_images(Duration::ZERO, &mut fonts, pictures()) else {
            return;
        };
        let (width, height) = (frame.width as usize, frame.height as usize);
        let mut painter = Painter::new();
        let mut full = vec![0; width * height * 4];
        let whole = Areas::whole(frame.width, frame.height);
        painter
            .paint(&frame, &whole, PixelOrder::Rgba, &mut full)
            .unwrap();
        for _ in 0..200 {
            let (left, top) = (random.below(width), random.below(height));
            let right = left + 1 + random.below((width - left).min(40));
            let bottom = top + 1 + random.below((height - top).min(20));
            let mut pixels = full.clone();
            for row in top..bottom {
                pixels[(row * width + left) * 4..(row * width + right) * 4].fill(0x5a);
            }
            let area = PixelRect {
                left: left as i32,
                top: top as i32,
                right: right as i32,
                bottom: bottom as i32,
            };
            let mut areas = Areas::new();
            areas.add(area);
            painter
                .paint(&frame, &areas, PixelOrder::Rgba, &mut pixels)
                .unwrap();
            if let Some(difference) = difference(&pixels, &full, frame.width) {
                panic!("seed {seed}, scale {scale}, {area:?}: {difference}");
            }
        }
    });
}

/// The painter sums up the colours of such a glyph from the first pixel that it draws.
#[test]
fn a_glyph_with_colours_can_be_drawn_from_its_middle() {
    let mut fonts = test_fonts();
    let mut painter = Painter::new();
    for (scale, size) in SCALES
        .iter()
        .flat_map(|scale| [9.0, 14.0, 21.5, 30.0].map(|size| (*scale, size)))
    {
        let mut view = View::new(Viewport::new(260, 40, scale).unwrap(), &Runtime::new());
        let root = view.tree().root();
        let style = TextStyle {
            size,
            ..TextStyle::default()
        };
        view.tree_mut().add_label(root, "😀■□▢▣▤", style).unwrap();
        let frame = view.frame(Duration::ZERO, &mut fonts).unwrap();
        let whole = Areas::whole(frame.width, frame.height);
        let mut full = vec![0; frame.width as usize * frame.height as usize * 4];
        painter
            .paint(&frame, &whole, PixelOrder::Rgba, &mut full)
            .unwrap();
        assert!(full.iter().any(|byte| *byte > 0));
        for left in 0..frame.width as i32 {
            let mut areas = Areas::new();
            areas.add(PixelRect {
                left,
                top: 0,
                right: frame.width as i32,
                bottom: frame.height as i32,
            });
            let mut pixels = full.clone();
            painter
                .paint(&frame, &areas, PixelOrder::Rgba, &mut pixels)
                .unwrap();
            if let Some(difference) = difference(&pixels, &full, frame.width) {
                panic!("scale {scale}, size {size}, from {left}: {difference}");
            }
        }
    }
}

/// The same is true for places in a stretched picture, and along edges that are not between pixels.
/// Few shapes show it. These were found among 6000.
#[test]
fn what_is_scaled_or_turned_can_be_drawn_from_its_middle() {
    let mut fonts = test_fonts();
    let mut painter = Painter::new();
    for (is_picture, (width, height), (x, y), scale) in [
        (true, (25.0, 30.0), (0.0, -15.0), 1.0),
        (true, (15.0, 27.0), (3.0, -3.0), 1.0),
        (false, (26.0, 32.0), (-3.0, -17.0), 1.0),
        (false, (21.0, 28.0), (1.0, 7.0), 1.0),
        (false, (17.0, 27.0), (-2.0, 19.0), 1.0),
        (false, (32.0, 25.0), (-11.0, 10.0), 0.83),
    ] {
        let mut view = View::new(Viewport::new(60, 60, 1.25).unwrap(), &Runtime::new());
        let tree = view.tree_mut();
        let page = Color::rgb(250, 240, 230);
        tree.set(tree.root(), Property::Background, page).unwrap();
        let style = BoxStyle {
            width: Length::Px(width),
            height: Length::Px(height),
            shrink: 0.0,
            background: Color::rgba(0, 18, 0, 128),
            border: 2.0,
            border_color: Color::rgb(51, 0, 90),
            radius: 7.0,
            offset: Offset::new(x, y),
            scale,
            rotation: 90.0,
            ..BoxStyle::default()
        };
        if is_picture {
            let image = Image::rgba(1, 1, vec![255; 4]).unwrap();
            tree.add_image(tree.root(), image, style).unwrap();
        } else {
            tree.add(tree.root(), style).unwrap();
        }
        let frame = view.frame_with_images(Duration::ZERO, &mut fonts, pictures());
        let frame = frame.unwrap();
        let mut full = vec![0; frame.width as usize * frame.height as usize * 4];
        painter
            .paint(&frame, frame.changed, PixelOrder::Rgba, &mut full)
            .unwrap();
        for left in 0..40 {
            let mut areas = Areas::new();
            areas.add(PixelRect {
                left,
                top: 0,
                right: frame.width as i32,
                bottom: frame.height as i32,
            });
            let mut pixels = full.clone();
            painter
                .paint(&frame, &areas, PixelOrder::Rgba, &mut pixels)
                .unwrap();
            if let Some(difference) = difference(&pixels, &full, frame.width) {
                panic!("{width}x{height}, from {left}: {difference}");
            }
        }
    }
}

/// `vello_cpu` can draw a faint pixel beside an edge that is almost upright. It would stay behind.
#[test]
fn nothing_is_drawn_outside_of_the_bounds_of_what_is_turned() {
    let mut fonts = test_fonts();
    let mut painter = Painter::new();
    let mut view = View::new(Viewport::new(180, 160, 1.6).unwrap(), &Runtime::new());
    let tree = view.tree_mut();
    let style = BoxStyle {
        width: Length::Px(150.0),
        height: Length::Px(110.0),
        shrink: 0.0,
        background: Color::rgb(0, 200, 0),
        border: 1.0,
        border_color: Color::rgb(255, 0, 0),
        radius: 3.0,
        offset: Offset::new(15.0, 25.0),
        ..BoxStyle::default()
    };
    let turned = tree.add(tree.root(), style).unwrap();
    for step in 0..100 {
        let rotation = 90.0 - step as f32 * 0.0009;
        let tree = view.tree_mut();
        tree.set(turned, Property::Rotation, rotation).unwrap();
        let Some(frame) = view.frame(Duration::ZERO, &mut fonts) else {
            continue;
        };
        let bounds = frame.commands[0].bounds;
        let whole = Areas::whole(frame.width, frame.height);
        let mut pixels = vec![0; frame.width as usize * frame.height as usize * 4];
        painter
            .paint(&frame, &whole, PixelOrder::Rgba, &mut pixels)
            .unwrap();
        for (at, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (
                at as i32 % frame.width as i32,
                at as i32 / frame.width as i32,
            );
            let is_inside = (bounds.left..bounds.right).contains(&x)
                && (bounds.top..bounds.bottom).contains(&y);
            assert!(
                is_inside || *pixel == [0; 4],
                "{rotation}: {pixel:?} at {x}, {y}"
            );
        }
    }
}

/// `vello_cpu` panics when a round clip and something in it go on far behind the picture.
#[test]
fn clips_can_reach_over_the_picture() {
    let rect = |left, top, right, bottom| PixelRect {
        left,
        top,
        right,
        bottom,
    };
    let (outer, inner) = (rect(0, 2, 38, 26), rect(18, 24, 34, 26));
    let picture = rect(0, 0, 22, 30);
    let clip = |rect, radius| Shape::Clip(ClipShape { rect, radius });
    let red = Shape::Box(BoxShape {
        rect: inner,
        radius: 0.0,
        background: Color::rgb(255, 0, 0),
        border: 0,
        border_color: Color::TRANSPARENT,
    });
    let [outer_seen, inner_seen] = [outer, inner].map(|rect| rect.intersect(picture));
    let commands = [
        Command::new(clip(outer, 10.0), outer_seen),
        Command::new(clip(inner, 0.0), inner_seen),
        Command::new(red, inner_seen),
        Command::new(Shape::ClipEnd, inner_seen),
        Command::new(Shape::ClipEnd, outer_seen),
    ];
    let changed = Areas::whole(22, 30);
    let frame = Frame {
        width: 22,
        height: 30,
        margin: Margin::default(),
        radius: 0.0,
        time: Duration::ZERO,
        commands: &commands,
        changed: &changed,
    };
    let mut pixels = vec![0; 22 * 30 * 4];
    Painter::new()
        .paint(&frame, &changed, PixelOrder::Rgba, &mut pixels)
        .unwrap();
    let at = |x: usize, y: usize| pixels[(y * 22 + x) * 4..][..4].to_vec();
    assert_eq!(at(20, 25), [255, 0, 0, 255]);
    assert_eq!([at(17, 25), at(20, 23), at(20, 26)], [[0; 4]; 3]);
}

/// The same with a polygon. A random search found this one.
#[test]
fn a_polygon_can_reach_over_the_picture() {
    let rect = |left, top, right, bottom| PixelRect {
        left,
        top,
        right,
        bottom,
    };
    let (outer, inner) = (rect(37, 11, 51, 19), rect(22, 14, 94, 29));
    let corners = [
        (0.5, 0.24),
        (0.5, 0.39),
        (0.5, 0.52),
        (0.5, 0.01),
        (1.0, 0.5),
    ];
    let red = Shape::Box(BoxShape {
        rect: inner,
        radius: 0.0,
        background: Color::rgb(255, 0, 0),
        border: 0,
        border_color: Color::TRANSPARENT,
    });
    let whole = rect(0, 0, 39, 29);
    let [outer_seen, inner_seen] = [outer, inner].map(|rect| rect.intersect(whole));
    let clip = Shape::Clip(ClipShape {
        rect: inner,
        radius: 0.0,
    });
    let commands = [
        Command::new(Shape::Outline(outer, corners.into()), outer_seen),
        Command::new(clip, inner_seen),
        Command::new(red, inner_seen),
        Command::new(Shape::ClipEnd, inner_seen),
        Command::new(Shape::ClipEnd, outer_seen),
    ];
    let changed = Areas::whole(39, 29);
    let frame = Frame {
        width: 39,
        height: 29,
        margin: Margin::default(),
        radius: 0.0,
        time: Duration::ZERO,
        commands: &commands,
        changed: &changed,
    };
    let mut pixels = vec![0; 39 * 29 * 4];
    Painter::new()
        .paint(&frame, &changed, PixelOrder::Rgba, &mut pixels)
        .unwrap();
    // The polygon starts behind the picture.
    assert!(pixels.iter().all(|byte| *byte == 0));
}

/// Ink outside of its bounds would stay behind when the text changes.
#[test]
fn damaged_fonts_draw_nothing_outside_of_the_bounds() {
    each_seed(|seed| {
        let mut random = Random(seed);
        for _ in 0..30 {
            let mut font = random.pick(&fonts::FONTS).to_vec();
            for _ in 0..1 + random.below(12) {
                // The tables at the start decide most.
                let end = random.pick(&[3000, font.len()]).min(font.len());
                font[random.below(end)] = random.below(256) as u8;
            }
            let mut fonts = Fonts::without_system();
            if fonts.add(font).is_err() {
                continue;
            }
            let mut view = View::new(Viewport::new(300, 60, 1.25).unwrap(), &Runtime::new());
            let root = view.tree().root();
            let (text, style) = random_text(&mut random);
            view.tree_mut().add_label(root, text, style).unwrap();
            let Some(frame) = view.frame(Duration::ZERO, &mut fonts) else {
                continue;
            };
            let mut pixels = vec![0; frame.width as usize * frame.height as usize * 4];
            let whole = Areas::whole(frame.width, frame.height);
            Painter::new()
                .paint(&frame, &whole, PixelOrder::Rgba, &mut pixels)
                .unwrap();
            for (at, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (at as u32 % frame.width, at as u32 / frame.width);
                let (x, y) = (x as i32, y as i32);
                let is_inside = frame.commands.iter().any(|command| {
                    let bounds = command.bounds;
                    (bounds.left..bounds.right).contains(&x)
                        && (bounds.top..bounds.bottom).contains(&y)
                });
                assert!(is_inside || pixel[3] == 0, "seed {seed}: ink at {x}, {y}");
            }
        }
    });
}

/// Lets things scroll, or scrolls them. Some of this is refused, such as scrolling a label.
fn scroll_somehow(tree: &mut Tree, element: ElementId, random: &mut Random) {
    let position = random.below(101) as f32 / 100.0;
    let _ = match random.below(30) {
        0..=2 => tree.set_scrollable(element, true),
        3 => tree.set_scrollable(element, false),
        4..=8 => tree.scroll_to(element, position),
        9 => tree.scroll_into_view(element),
        10 => tree.show_row(element, random.below(300)),
        11 if tree.children(element).unwrap().is_empty() => {
            let items = || (0..300).collect::<Vec<usize>>();
            let row = |tree: &mut Tree, row, number: &Derived<usize>| {
                let random = &mut Random(number.get() as u64);
                tree.set_style(row, random_style(random))?;
                let (text, style) = random_text(random);
                tree.add_label(row, text, style).map(drop)
            };
            tree.bind_long_list(element, items, |number| *number, row)
        }
        _ => Ok(()),
    };
}

/// One change of any kind.
fn change(tree: &mut Tree, alive: &mut Vec<ElementId>, random: &mut Random) {
    let root = tree.root();
    let (element, other) = (random.pick(alive), random.pick(alive));
    if random.below(2) == 0 {
        let moved = random.pick(alive);
        move_somehow(tree, moved, random);
    }
    scroll_somehow(tree, other, random);
    match random.below(if alive.len() < 40 { 10 } else { 13 }) {
        0..=2 => {
            let result = if random.below(2) == 0 {
                let (text, style) = random_text(random);
                tree.add_label(element, text, style)
            } else if random.below(3) == 0 {
                let image = Image::rgba(1, 1, vec![255; 4]).unwrap();
                let added = tree.add_image(element, image, random_style(random));
                if let Ok(id) = added
                    && random.below(2) == 0
                {
                    tree.set_outline(id, &[(0.15, 0.0), (1.0, 0.0), (0.85, 1.0), (0.0, 1.0)])
                        .unwrap();
                }
                added
            } else if random.below(3) == 0 {
                let (text, style) = random_text(random);
                let text = tree.runtime().signal(text.to_owned());
                let options = Field {
                    placeholder: random_text(random).0.into(),
                    is_password: random.below(4) == 0,
                    many_lines: random.below(2) == 0,
                    ..Field::default()
                };
                let field = tree.add_field(element, &text, style, options);
                if let Ok(field) = field {
                    let style = random_style(random);
                    tree.set_style(field, style).unwrap();
                }
                field
            } else {
                tree.add(element, random_style(random))
            };
            match result {
                Ok(new) => alive.push(new),
                Err(TreeError::InsideLabel) => {}
                Err(error) => panic!("{error}"),
            }
        }
        3 | 4 => {
            let len = tree.children(other).unwrap().len();
            // Refused for the root, inside of itself or a label, and after the end.
            let _ = tree.move_to(element, other, random.below(len + 1));
        }
        5..=7 if tree.text(element).is_ok() => {
            let (text, style) = random_text(random);
            match tree.selection(element) {
                Ok(_) => tree.select(element, 0..random.below(9)).unwrap(),
                Err(_) => tree.set_text(element, text).unwrap(),
            }
            if random.below(2) == 0 {
                tree.set_text_style(element, style).unwrap();
            }
        }
        5..=7 => {
            // Only the look, so that everything keeps its place.
            let new = random_style(random);
            let style = BoxStyle {
                background: new.background,
                border_color: new.border_color,
                radius: new.radius,
                opacity: new.opacity,
                ..*tree.style(element).unwrap()
            };
            tree.set_style(element, style).unwrap();
        }
        8 | 9 => tree.set_style(element, random_style(random)).unwrap(),
        _ if element == root => {}
        _ => {
            if random.below(2) == 0 {
                let motion = random_motion(random);
                tree.leave_to(element, Property::Scale, 0.3, motion)
                    .unwrap();
            }
            tree.remove(element).unwrap();
            alive.retain(|id| tree.contains(*id));
        }
    }
    assert!(alive.len() < MAX_DEPTH, "no element can be too deep");
}

/// Somebody writes into one of the fields.
fn write_somehow(
    view: &mut View,
    alive: &[ElementId],
    random: &mut Random,
    fonts: &mut Fonts,
    now: Duration,
) {
    let is_field = |id: &&ElementId| view.tree().selection(**id).is_ok();
    let fields: Vec<_> = alive.iter().filter(is_field).copied().collect();
    if fields.is_empty() {
        return;
    }
    if !view.tree().focused().is_some_and(|id| fields.contains(&id)) || random.below(5) == 0 {
        // Refused if nobody can see it.
        let _ = view.tree_mut().focus(Some(random.pick(&fields)));
    }
    let shift = Modifiers {
        shift: random.below(2) == 0,
        ..Modifiers::NONE
    };
    let key = |code| Input::KeyDown(Key { code, latin: None });
    let input = match random.below(8) {
        0..=2 => key(KeyCode::Character(
            random.pick(&['a', 'M', ' ', 'م', '你', '😀']),
        )),
        3 => key(random.pick(&[
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::Enter,
            KeyCode::Enter,
        ])),
        4 => key(random.pick(&[KeyCode::Backspace, KeyCode::Delete])),
        5 => Input::ButtonDown(Button::Primary, now),
        _ => Input::Compose(Composition {
            text: random_text(random).0.to_owned(),
            cursor: random.pick(&[None, Some((0, 0)), Some((1, 4))]),
            ..Composition::default()
        }),
    };
    for input in [
        Input::Active(true),
        Input::Modifiers(shift),
        input,
        Input::Modifiers(Modifiers::NONE),
        Input::ButtonUp(Button::Primary),
    ] {
        view.input(input);
        assert!(view.next_call(true, fonts).is_none());
    }
}

#[test]
fn a_picture_arrives_once_inside_its_outline_without_layout() {
    use wadi_ui_core::{ImageStatus, Length, Property};
    let mut view = View::new(Viewport::new(20, 20, 1.5).unwrap(), &Runtime::new());
    let tree = view.tree_mut();
    let image = Image::rgba(1, 1, vec![160, 0, 0, 128]).unwrap();
    let id = tree
        .add_image(
            tree.root(),
            image.clone(),
            BoxStyle {
                width: Length::Px(10.0),
                height: Length::Px(10.0),
                radius: 3.0,
                ..Default::default()
            },
        )
        .unwrap();
    tree.set_outline(id, &[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)])
        .unwrap();
    let load = ImageLoad::default();
    let request = |_: &Image, size| {
        assert_eq!(size, (15, 15));
        load.clone()
    };
    let mut fonts = Fonts::without_system();
    let mut pixels = vec![0; 30 * 30 * 4];
    let mut painter = Painter::new();
    let mut draw = |view: &mut View| {
        let frame = view.frame_with_images(Duration::ZERO, &mut fonts, request)?;
        painter
            .paint(&frame, frame.changed, PixelOrder::Rgba, &mut pixels)
            .unwrap();
        Some(pixels.as_chunks::<4>().0.to_vec())
    };
    let first = draw(&mut view).unwrap();
    assert!(first[5 * 30 + 5][3] > 0);
    assert_eq!(view.tree().image_status(id), Ok(ImageStatus::Loading));
    assert!(draw(&mut view).is_none());
    load.set(wadi_ui_render::raster(
        (15, 15),
        [80, 0, 0, 128].repeat(225),
    ))
    .unwrap();
    let after = draw(&mut view).unwrap();
    assert_eq!(after[5 * 30 + 5], [80, 0, 0, 128]);
    assert_eq!(
        [after[0], after[10 * 30 + 10], after[18 * 30 + 2]],
        [[0; 4]; 3]
    );
    assert_eq!(view.tree().image_status(id), Ok(ImageStatus::Ready));
    view.tree_mut().set(id, Property::Image, image).unwrap();
    assert!(draw(&mut view).is_none());
    view.tree_mut().set_outline(id, &[]).unwrap();
    assert_eq!(draw(&mut view).unwrap()[10 * 30 + 10], [80, 0, 0, 128]);
    assert_eq!(view.counters().layouts, 1);
}
