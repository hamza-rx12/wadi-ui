//! Text and the things that windows share for it, without looking at the pictures.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;

use std::ops::Range;

use random::Random;
use wadi_ui::{
    App, BoxStyle, Color, Direction, Headless, Length, MAX_FONT_SIZE, Property, TextAlign,
    TextStyle, Viewport,
};

fn app_with_fonts() -> App {
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    app
}

#[test]
fn windows_of_one_application_share_fonts_and_glyphs() {
    let app = app_with_fonts();
    let viewport = Viewport::new(400, 30, 1.0).unwrap();
    let window = || {
        let before = allocations::live_bytes();
        let mut ui = Headless::new(&app, viewport);
        let tree = ui.tree_mut();
        for text in ["Quick brown fox", "ملاحظات جديدة", "今天的购物清单", "😀 👍🏽"]
        {
            let style = TextStyle::default();
            tree.add_label(tree.root(), text, style).unwrap();
        }
        ui.draw().unwrap();
        (allocations::live_bytes() - before, ui)
    };
    let (first, one) = window();
    let (second, two) = window();
    assert!(one.picture() == two.picture());
    // The first one also paid for what is shared.
    let picture = 400 * 30 * 4;
    assert!(
        second - picture < (first - picture) / 4,
        "{first}, {second}"
    );
}

#[test]
fn glyphs_of_many_sizes_do_not_fill_the_memory() {
    let app = app_with_fonts();
    let mut ui = Headless::new(&app, Viewport::new(300, 40, 1.0).unwrap());
    let tree = ui.tree_mut();
    let labels = [(); 10].map(|()| {
        let text = "Quick brown fox 今天的笔记";
        let label = tree.add_label(tree.root(), text, TextStyle::default());
        label.unwrap()
    });
    let before = allocations::live_bytes();
    let mut most = 0;
    // Such as text that grows in an animation. About 200 new outlines for each frame, much
    // faster than old ones would be forgotten without a limit.
    for step in 0..100 {
        for (index, label) in labels.into_iter().enumerate() {
            let style = TextStyle {
                size: 10.0 + (step * labels.len() + index) as f32 / 100.0,
                ..TextStyle::default()
            };
            ui.tree_mut().set_text_style(label, style).unwrap();
        }
        ui.draw().unwrap();
        most = most.max(allocations::live_bytes() - before);
    }
    assert!(most < 5 * 1024 * 1024, "{most} bytes");
}

/// Text that is drawn larger is not text in another size. It keeps the letters that it has.
#[test]
fn text_that_grows_by_its_scale_needs_no_new_glyphs() {
    for weight in [400, 700] {
        let app = app_with_fonts();
        let mut ui = Headless::new(&app, Viewport::new(300, 80, 1.0).unwrap());
        let tree = ui.tree_mut();
        let style = TextStyle {
            weight,
            ..TextStyle::default()
        };
        let text = "Quick brown fox 今天的笔记 😀";
        let label = tree.add_label(tree.root(), text, style).unwrap();
        let mut grow = |first: f32| {
            let before = allocations::live_bytes();
            for step in 0..100 {
                let scale = first + step as f32 / 80.0;
                ui.tree_mut().set(label, Property::Scale, scale).unwrap();
                ui.draw().unwrap();
            }
            allocations::live_bytes() - before
        };
        // The first time also makes room for the largest picture. The scales after it are all new.
        grow(0.5);
        let more = grow(0.505);
        assert_eq!((ui.counters().shaped, ui.counters().layouts), (1, 1));
        assert!(more < 1024, "{more} bytes");
    }
}

#[test]
fn extreme_sizes_can_be_drawn() {
    let app = app_with_fonts();
    for (size, scale) in [
        (MAX_FONT_SIZE, 1.0),
        (MAX_FONT_SIZE, 160.0),
        (f32::MIN_POSITIVE, 1.0),
        (0.01, 0.1),
    ] {
        let mut ui = Headless::new(&app, Viewport::new(100, 40, scale).unwrap());
        let tree = ui.tree_mut();
        let style = TextStyle {
            size,
            ..TextStyle::default()
        };
        let text = "Quick مرحبا 今天 😀";
        tree.add_label(tree.root(), text, style).unwrap();
        assert_eq!(ui.draw(), Ok(true), "size {size}, scale {scale}");
    }
}

/// A page can show more glyphs than the painter wants to keep. It must not read all of them
/// again for every frame.
#[test]
fn a_page_with_very_many_glyphs_keeps_them() {
    let app = app_with_fonts();
    keeps_glyphs(&mut [window_with_sizes(&app, 0..20)]);
    // Together, windows that draw in turn show just as many.
    let app = app_with_fonts();
    let sizes = [0..7, 7..14, 14..20];
    keeps_glyphs(&mut sizes.map(|sizes| window_with_sizes(&app, sizes)));
}

/// A window that shows 91 different glyphs in each of these sizes.
fn window_with_sizes(app: &App, sizes: Range<u32>) -> Headless {
    let mut ui = Headless::new(app, Viewport::new(1200, 600, 1.0).unwrap());
    let tree = ui.tree_mut();
    let column = BoxStyle {
        direction: Direction::Column,
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), column).unwrap();
    for step in sizes {
        let style = TextStyle {
            size: 10.0 + step as f32 / 10.0,
            ..TextStyle::default()
        };
        let latin = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let chinese = "今天的笔记你好世界购物清单这是一段很长文字需要换行显示直骨";
        let text = format!("{latin}{chinese}");
        tree.add_label(tree.root(), &text, style).unwrap();
    }
    ui
}

/// Draws all of every window a few times, with a new colour each time.
fn keeps_glyphs(windows: &mut [Headless]) {
    let mut asked = Vec::new();
    for red in 0..6 {
        let before = allocations::allocations();
        for ui in &mut *windows {
            let tree = ui.tree_mut();
            // It is behind every label.
            let page = BoxStyle {
                background: Color::rgb(red, 0, 0),
                ..*tree.style(tree.root()).unwrap()
            };
            tree.set_style(tree.root(), page).unwrap();
            let before = ui.counters().painted_pixels;
            assert_eq!(ui.draw(), Ok(true));
            assert_eq!(ui.counters().painted_pixels - before, 1200 * 600);
        }
        asked.push(allocations::allocations() - before);
    }
    // Reading an outline takes at least one allocation.
    assert!(asked[0] > 1024, "{asked:?}");
    assert!(asked[2..].iter().all(|asked| *asked < 50), "{asked:?}");
}

/// Letters and emoji of a text fade together.
#[test]
fn a_see_through_color_also_applies_to_emoji() {
    let app = app_with_fonts();
    let draw = |alpha| {
        let mut ui = Headless::new(&app, Viewport::new(120, 30, 1.0).unwrap());
        let tree = ui.tree_mut();
        let white = BoxStyle {
            background: Color::rgb(255, 255, 255),
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), white).unwrap();
        let style = TextStyle {
            size: 20.0,
            color: Color::rgba(200, 0, 0, alpha),
            ..TextStyle::default()
        };
        tree.add_label(tree.root(), "ab😀■▤", style).unwrap();
        ui.draw().unwrap();
        ui.picture().pixels.to_vec()
    };
    let opaque = draw(255);
    for alpha in [0, 1, 100, 200] {
        for (at, (part, whole)) in draw(alpha).iter().zip(&opaque).enumerate() {
            let share = f32::from(alpha) / 255.0;
            let expected = 255.0 + (f32::from(*whole) - 255.0) * share;
            let error = (f32::from(*part) - expected).abs();
            assert!(
                error <= 2.0,
                "alpha {alpha}, byte {at}: {part}, not {expected}"
            );
        }
    }
}

/// Files come from the system or the user, so they can be damaged in any way.
#[test]
fn damaged_fonts_do_no_harm() {
    let count = std::env::var("WADI_UI_SEEDS").map_or(150, |seeds| seeds.parse().unwrap());
    let mut used = 0;
    for seed in 0..count {
        let mut random = Random(seed);
        let mut file = random.pick(&fonts::FONTS).to_vec();
        for _ in 0..1 + random.below(30) {
            let at = random.below(file.len());
            file[at] = random.below(256) as u8;
        }
        if random.below(4) == 0 {
            file.truncate(random.below(file.len()));
        }
        let app = App::without_system_fonts();
        let Ok(names) = app.add_font(file) else {
            continue;
        };
        used += 1;
        println!("seed {seed}: {names:?}");
        let mut ui = Headless::new(&app, Viewport::new(300, 40, 1.6).unwrap());
        let tree = ui.tree_mut();
        for weight in [400, 700] {
            let style = TextStyle {
                weight,
                size: random.pick(&[9.0, 14.0, 40.0]),
                max_lines: Some(1),
                ..TextStyle::default()
            };
            let text = "Quick naïve مرحبا بالعالم 今天的笔记 😀👍🏽 ■□▢▣▤";
            tree.add_label(tree.root(), text, style).unwrap();
        }
        ui.draw().unwrap();
    }
    assert!(used > count / 4, "only {used} files were used");
}

/// Colour glyphs refer to colours, outlines and other glyphs by number.
#[test]
fn a_color_font_with_any_wrong_byte_does_no_harm() {
    let sound = fonts::FONTS[4];
    let mut used = 0;
    for at in 0..sound.len() {
        for change in [0x01, 0x80, 0xFF] {
            let mut file = sound.to_vec();
            file[at] ^= change;
            let app = App::without_system_fonts();
            if app.add_font(file).is_err() {
                continue;
            }
            used += 1;
            println!("byte {at}, change {change}");
            let mut ui = Headless::new(&app, Viewport::new(80, 20, 1.0).unwrap());
            let tree = ui.tree_mut();
            // The font has no letter, so its replacement glyph is drawn too. That one has no
            // colours and is hinted.
            tree.add_label(tree.root(), "■□▢▣▤a", TextStyle::default())
                .unwrap();
            ui.draw().unwrap();
        }
    }
    assert!(used > sound.len(), "only {used} files were used");
}

/// Characters that text engines have stumbled over: marks without a letter, joiners, other directions, flags
/// that are cut in half, spaces of every kind, control characters, and the ends of Unicode.
const DIFFICULT: [&str; 34] = [
    "a",
    "fi",
    " ",
    "\n",
    "\r\n",
    "\t",
    "\0",
    "\u{7}",
    "\u{85}",
    "\u{ad}",
    "\u{301}",
    "\u{489}",
    "\u{200b}",
    "\u{200d}",
    "\u{200e}",
    "\u{202e}",
    "\u{202c}",
    "\u{2067}",
    "\u{2069}",
    "\u{2028}",
    "\u{2029}",
    "\u{3000}",
    "\u{fe0f}",
    "\u{20e3}",
    "\u{feff}",
    "\u{fffd}",
    "\u{1f1f2}",
    "\u{1f44d}\u{1f3fd}",
    "\u{e0067}",
    "\u{10ffff}",
    "العربية",
    "中文",
    "ﷺ",
    "\u{1f600}",
];

#[test]
fn difficult_text_does_no_harm() {
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(150, |seeds| seeds.parse().unwrap());
    let app = app_with_fonts();
    for seed in 0..seeds {
        println!("seed {seed}");
        let mut random = Random(seed);
        let scale = random.pick(&[0.5, 1.0, 1.25, 1.6, 3.0]);
        let mut page = Headless::new(&app, Viewport::new(200, 120, scale).unwrap());
        let root = page.tree().root();
        let label = page.tree_mut().add_label(root, "", TextStyle::default());
        let label = label.unwrap();
        for _ in 0..12 {
            let length = random.pick(&[0, 1, 2, 9, 60, 400]);
            let text: String = (0..length).map(|_| random.pick(&DIFFICULT)).collect();
            let style = TextStyle {
                size: random.pick(&[0.01, 1.0, 13.0, 47.5, MAX_FONT_SIZE]),
                weight: random.pick(&[1, 400, 1000]),
                max_lines: random.pick(&[None, Some(1), Some(3)]),
                align: random.pick(&[TextAlign::Start, TextAlign::Center, TextAlign::End]),
                ..TextStyle::default()
            };
            let width = random.pick(&[
                Length::Auto,
                Length::Px(0.0),
                Length::Px(1.0),
                Length::Px(90.0),
            ]);
            let tree = page.tree_mut();
            tree.set_text(label, &text).unwrap();
            // A look that is not possible is an error, and changes nothing.
            let _ = tree.set_text_style(label, style);
            tree.set(root, Property::Width, width).unwrap();
            page.draw().unwrap();
            assert_eq!(page.tree().text(label).unwrap(), text);
        }
    }
}
