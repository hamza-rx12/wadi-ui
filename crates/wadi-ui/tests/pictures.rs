//! Pictures compared with stored ones, pixel by pixel.
//!
//! After an intended change, run with `WADI_UI_UPDATE=1` and look at the new files.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::cell::Cell;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use wadi_ui::{
    Align, App, BoxStyle, Button, Color, Composition, Counters, Curve, Derived, Direction, Field,
    FocusRing, Headless, Input, Insets, Justify, Key, KeyCode, Length, Motion, Offset, Picture,
    Property, Scroll, Shadow, TextAlign, TextStyle, Theme, Tree, TreeError, Viewport,
};

const PAPER: Color = Color::rgb(244, 241, 234);
const INK: Color = Color::rgb(44, 48, 60);
const BLUE: Color = Color::rgb(58, 110, 214);
const RED: Color = Color::rgb(214, 74, 58);
const YELLOW: Color = Color::rgb(238, 186, 60);

fn read(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = File::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    (info.width, info.height, pixels)
}

/// PNG files hold colours without alpha multiplied in, so that they look right when opened.
fn png_pixels(picture: Picture<'_>) -> Vec<u8> {
    let mut pixels = picture.pixels.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for color in &mut pixel[..3] {
            let divided = (u32::from(*color) * 255 + alpha / 2).checked_div(alpha);
            *color = divided.unwrap_or(0).min(255) as u8;
        }
    }
    pixels
}

fn write(path: &Path, picture: Picture<'_>) {
    let file = BufWriter::new(File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&png_pixels(picture)).unwrap();
}

fn assert_matches(name: &str, ui: &mut Headless) {
    assert_is_stored(name, ui.picture());
    #[cfg(feature = "gpu")]
    assert_gpu_looks_the_same(name, ui);
}

/// The GPU draws edges a little differently, but nobody can see it.
#[cfg(feature = "gpu")]
fn assert_gpu_looks_the_same(name: &str, ui: &mut Headless) {
    let expected = ui.picture().pixels.to_vec();
    let before = ui.counters().gpu_frames;
    if let Err(why) = ui.use_gpu(true) {
        eprintln!("the GPU is not tested: {why}");
        return;
    }
    assert_eq!(ui.draw(), Ok(true));
    assert_eq!(ui.counters().gpu_frames, before + 1);
    let picture = ui.picture();
    let mut pairs = expected.iter().zip(picture.pixels);
    let is_close = pairs.all(|(cpu, gpu)| cpu.abs_diff(*gpu) <= 4);
    assert!(is_close, "{name} looks different on the GPU");
    ui.use_gpu(false).unwrap();
    assert_eq!(ui.draw(), Ok(true));
    assert_eq!(ui.picture().pixels, expected);
}

fn assert_is_stored(name: &str, picture: Picture<'_>) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/references");
    let stored = folder.join(format!("{name}.png"));
    if std::env::var_os("WADI_UI_UPDATE").is_some() {
        write(&stored, picture);
        return;
    }
    let (width, height, pixels) = read(&stored);
    let same_size = (width, height) == (picture.width, picture.height);
    let actual = png_pixels(picture);
    let pairs = pixels.chunks(4).zip(actual.chunks(4));
    let different = pairs.filter(|(a, b)| a != b).count();
    if !same_size || different > 0 {
        let actual = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
        write(&actual, picture);
        panic!(
            "{different} pixels differ from {}, see {}",
            stored.display(),
            actual.display()
        );
    }
}

fn px(width: f32, height: f32, background: Color) -> BoxStyle {
    BoxStyle {
        width: Length::Px(width),
        height: Length::Px(height),
        background,
        ..BoxStyle::default()
    }
}

/// One row for each thing that can go wrong.
fn build(tree: &mut Tree) -> Result<(), TreeError> {
    let root = tree.root();
    let page = BoxStyle {
        direction: Direction::Column,
        padding: Insets::all(9.0),
        gap: 7.0,
        background: PAPER,
        ..BoxStyle::default()
    };
    tree.set_style(root, page)?;

    // Neighbours without space between them.
    let row = tree.add(root, BoxStyle::default())?;
    for index in 0..15 {
        let color = [BLUE, RED, YELLOW][index % 3];
        tree.add(row, px(13.0, 15.0, color))?;
    }

    // Borders of several widths, with square and round corners.
    let row = BoxStyle {
        gap: 7.0,
        ..BoxStyle::default()
    };
    for radius in [0.0, 8.0] {
        let row = tree.add(root, row)?;
        for border in [0.0, 0.5, 1.0, 2.0, 5.0] {
            let style = BoxStyle {
                border,
                border_color: INK,
                radius,
                ..px(33.0, 25.0, YELLOW)
            };
            tree.add(row, style)?;
        }
    }

    // See-through colours, a radius that is too large, and a border that leaves no inside.
    let row = tree.add(root, row)?;
    let glass = BoxStyle {
        border: 4.0,
        border_color: Color::rgba(44, 48, 60, 128),
        ..px(33.0, 25.0, Color::rgba(214, 74, 58, 128))
    };
    tree.add(row, glass)?;
    tree.add(
        row,
        BoxStyle {
            radius: 8.0,
            ..glass
        },
    )?;
    let pill = BoxStyle {
        radius: 100.0,
        ..px(33.0, 25.0, BLUE)
    };
    tree.add(row, pill)?;
    let full = BoxStyle {
        border: 20.0,
        border_color: RED,
        radius: 5.0,
        ..px(33.0, 25.0, BLUE)
    };
    tree.add(row, full)?;

    // Boxes inside of boxes, placed in different ways.
    let row = BoxStyle {
        grow: 1.0,
        gap: 7.0,
        ..BoxStyle::default()
    };
    let row = tree.add(root, row)?;
    for (align, justify) in [
        (Align::Start, Justify::Start),
        (Align::Center, Justify::Center),
        (Align::End, Justify::End),
        (Align::Stretch, Justify::SpaceBetween),
    ] {
        let card = BoxStyle {
            grow: 1.0,
            align,
            justify,
            padding: Insets::symmetric(5.0, 3.0),
            gap: 3.0,
            border: 1.0,
            border_color: INK,
            radius: 6.0,
            background: Color::rgb(255, 255, 255),
            ..BoxStyle::default()
        };
        let card = tree.add(row, card)?;
        tree.add(card, px(9.0, 9.0, RED))?;
        let auto = BoxStyle {
            height: Length::Auto,
            padding: Insets::symmetric(0.0, 7.0),
            ..px(9.0, 0.0, BLUE)
        };
        tree.add(card, auto)?;
    }
    Ok(())
}

#[test]
fn boxes_look_right_at_every_scale() {
    for scale in [1.0, 1.25, 1.6, 2.0] {
        let mut ui = Headless::new(
            &App::without_system_fonts(),
            Viewport::new(213, 187, scale).unwrap(),
        );
        build(ui.tree_mut()).unwrap();
        assert_eq!(ui.draw(), Ok(true));
        assert_matches(&format!("boxes-{scale}"), &mut ui);
    }
}

/// A window that is see-through, with a panel that has all kinds of edges on it.
#[test]
fn transparent_windows_keep_their_alpha() {
    for scale in [1.0, 1.6] {
        let mut ui = Headless::new(
            &App::without_system_fonts(),
            Viewport::new(120, 60, scale).unwrap(),
        );
        let tree = ui.tree_mut();
        let window = BoxStyle {
            padding: Insets::all(6.0),
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), window).unwrap();
        let panel = BoxStyle {
            grow: 1.0,
            align: Align::Center,
            justify: Justify::SpaceBetween,
            padding: Insets::all(8.0),
            border: 1.0,
            border_color: INK,
            radius: 12.0,
            background: Color::rgba(244, 241, 234, 160),
            ..BoxStyle::default()
        };
        let panel = tree.add(tree.root(), panel).unwrap();
        let glass = BoxStyle {
            border: 3.0,
            border_color: Color::rgba(44, 48, 60, 128),
            radius: 6.0,
            ..px(22.0, 22.0, Color::rgba(214, 74, 58, 128))
        };
        let solid = BoxStyle {
            border_color: INK,
            background: YELLOW,
            ..glass
        };
        let frame = BoxStyle {
            background: Color::TRANSPARENT,
            ..solid
        };
        for style in [glass, solid, frame] {
            tree.add(panel, style).unwrap();
        }
        assert_eq!(ui.draw(), Ok(true));
        let picture = ui.picture();
        assert_eq!(picture.pixel(0, 0), Some([0; 4]));
        // Multiplied into the colours, alpha is never smaller than one of them.
        let mut pixels = picture.pixels.chunks(4);
        assert!(pixels.all(|pixel| pixel[..3].iter().all(|color| *color <= pixel[3])));
        assert_matches(&format!("transparent-{scale}"), &mut ui);
    }
}

fn app_with_fonts() -> App {
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    app
}

/// Four scripts, weights, mixed directions, wrapping, ellipsis and alignment.
fn build_text(tree: &mut Tree) -> Result<(), TreeError> {
    let root = tree.root();
    let page = BoxStyle {
        padding: Insets::all(8.0),
        gap: 8.0,
        background: PAPER,
        ..BoxStyle::default()
    };
    tree.set_style(root, page)?;
    let column = BoxStyle {
        width: Length::Px(170.0),
        direction: Direction::Column,
        gap: 5.0,
        ..BoxStyle::default()
    };
    let normal = TextStyle {
        color: INK,
        ..TextStyle::default()
    };
    let limited = |lines| TextStyle {
        max_lines: Some(lines),
        ..normal.clone()
    };

    let left = tree.add(root, column)?;
    for text in [
        "Quick naïve “notes” – 12",
        "ملاحظات جديدة",
        "今天的购物清单",
        "😀 👍🏽 👩‍🚀",
        "Notes مرحبا بالعالم 你好 😀",
        "مرحبا Notes بالعالم",
        "Unknown: aयb",
    ] {
        tree.add_label(left, text, normal.clone())?;
    }
    let row = BoxStyle {
        gap: 6.0,
        ..BoxStyle::default()
    };
    let row = tree.add(left, row)?;
    for weight in [200, 400, 700, 900] {
        let style = TextStyle {
            weight,
            ..normal.clone()
        };
        tree.add_label(row, "Note", style)?;
    }
    let bold = TextStyle {
        weight: 700,
        ..normal.clone()
    };
    tree.add_label(left, "ملاحظات 今天 bold", bold)?;
    let large = TextStyle {
        size: 25.0,
        color: Color::rgba(58, 110, 214, 150),
        ..normal.clone()
    };
    tree.add_label(left, "Large text", large)?;
    let shapes = TextStyle {
        size: 25.0,
        ..normal.clone()
    };
    tree.add_label(left, "■□▢▣▤", shapes)?;

    let right = tree.add(root, column)?;
    let paragraph = "The quick brown fox jumps over the lazy dog, twice a day.";
    let arabic = "قائمة التسوق الجديدة لهذا المقال الطويل يجب أن ينتهي بنقاط";
    let chinese = "这是一段很长的文字，需要换行显示。今天的笔记。";
    for (text, style) in [
        (paragraph, normal.clone()),
        (arabic, normal.clone()),
        (chinese, normal.clone()),
        (paragraph, limited(1)),
        (arabic, limited(1)),
        (chinese, limited(1)),
        (paragraph, limited(2)),
        ("Notes مرحبا بالعالم الطويل يجب أن", limited(1)),
    ] {
        tree.add_label(right, text, style)?;
    }
    for align in [TextAlign::Start, TextAlign::Center, TextAlign::End] {
        let style = TextStyle {
            align,
            color: RED,
            ..normal.clone()
        };
        let label = tree.add_label(right, "two\nlines", style)?;
        let frame = BoxStyle {
            border: 1.0,
            border_color: INK,
            padding: Insets::symmetric(4.0, 1.0),
            ..BoxStyle::default()
        };
        tree.set_style(label, frame)?;
    }
    Ok(())
}

#[test]
fn text_looks_right_at_every_scale() {
    for scale in [1.0, 1.6] {
        let mut ui = Headless::new(&app_with_fonts(), Viewport::new(364, 424, scale).unwrap());
        build_text(ui.tree_mut()).unwrap();
        assert_eq!(ui.draw(), Ok(true));
        assert_matches(&format!("text-{scale}"), &mut ui);
    }
}

#[test]
fn changing_the_scale_gives_the_same_picture_as_starting_with_it() {
    let at = |scale| Viewport::new(213, 187, scale).unwrap();
    let mut ui = Headless::new(&App::without_system_fonts(), at(2.0));
    build(ui.tree_mut()).unwrap();
    ui.draw().unwrap();
    ui.set_viewport(at(1.6));
    assert_eq!(ui.draw(), Ok(true));
    let mut fresh = Headless::new(&App::without_system_fonts(), at(1.6));
    build(fresh.tree_mut()).unwrap();
    fresh.draw().unwrap();
    assert!(ui.picture() == fresh.picture());
}

/// Clips with square and round corners, and groups that fade as a whole.
fn build_groups(tree: &mut Tree) -> Result<(), TreeError> {
    let root = tree.root();
    let page = BoxStyle {
        padding: Insets::all(9.0),
        gap: 9.0,
        background: PAPER,
        ..BoxStyle::default()
    };
    tree.set_style(root, page)?;
    for radius in [0.0, 12.0] {
        let frame = BoxStyle {
            border: 2.0,
            border_color: INK,
            radius,
            clip: true,
            direction: Direction::Column,
            ..px(50.0, 50.0, YELLOW)
        };
        let frame = tree.add(root, frame)?;
        // Larger than the frame. The part that is outside must not show.
        let content = BoxStyle {
            shrink: 0.0,
            ..px(70.0, 30.0, BLUE)
        };
        tree.add(frame, content)?;
        tree.add_label(frame, "Cut off here", TextStyle::default())?;
    }
    for opacity in [1.0, 0.5, 0.2] {
        let group = BoxStyle {
            opacity,
            ..px(40.0, 50.0, BLUE)
        };
        let group = tree.add(root, group)?;
        // The box covers the group. Nothing of the group shows through it.
        let inside = tree.add(group, px(30.0, 20.0, RED))?;
        tree.add_label(inside, "Aa", TextStyle::default())?;
    }
    // A group in a clip, and a clip in a group.
    let clip = BoxStyle {
        clip: true,
        radius: 20.0,
        opacity: 0.6,
        ..px(40.0, 40.0, RED)
    };
    let clip = tree.add(root, clip)?;
    let group = BoxStyle {
        opacity: 0.5,
        clip: true,
        ..px(30.0, 60.0, YELLOW)
    };
    let group = tree.add(clip, group)?;
    tree.add(group, px(60.0, 15.0, INK))?;
    Ok(())
}

#[test]
fn groups_match_their_pictures() {
    for (name, scale) in [("groups-1", 1.0), ("groups-1.6", 1.6)] {
        let app = App::without_system_fonts();
        for file in fonts::FONTS {
            app.add_font(file.to_vec()).unwrap();
        }
        let mut ui = Headless::new(&app, Viewport::new(340, 70, scale).unwrap());
        build_groups(ui.tree_mut()).unwrap();
        ui.draw().unwrap();
        assert_matches(name, &mut ui);
    }
}

#[test]
fn trees_that_change_places_are_drawn_right() {
    // The physical size is the same, so old results of layout would seem to fit.
    let [mut a, mut b] = [(200, 100, 1.0), (100, 50, 2.0)].map(|(width, height, scale)| {
        let mut ui = Headless::new(
            &App::without_system_fonts(),
            Viewport::new(width, height, scale).unwrap(),
        );
        let tree = ui.tree_mut();
        tree.add(tree.root(), px(20.0, 20.0, RED)).unwrap();
        ui.draw().unwrap();
        ui
    });
    let blue = b.tree().children(b.tree().root()).unwrap()[0];
    b.tree_mut().set_style(blue, px(20.0, 20.0, BLUE)).unwrap();
    b.draw().unwrap();

    std::mem::swap(a.tree_mut(), b.tree_mut());
    assert_eq!((a.draw(), b.draw()), (Ok(true), Ok(true)));
    let (red, blue) = (Some([214, 74, 58, 255]), Some([58, 110, 214, 255]));
    let nothing = Some([0; 4]);
    let edge = |ui: &Headless, x| (ui.picture().pixel(x - 1, 0), ui.picture().pixel(x, 0));
    assert_eq!(edge(&a, 20), (blue, nothing));
    assert_eq!(edge(&b, 40), (red, nothing));
    assert_eq!((a.draw(), b.draw()), (Ok(false), Ok(false)));
}

#[test]
fn nothing_is_drawn_until_something_visible_changes() {
    let mut ui = Headless::new(
        &App::without_system_fonts(),
        Viewport::new(100, 50, 1.6).unwrap(),
    );
    let tree = ui.tree_mut();
    let child = tree.add(tree.root(), px(10.0, 10.0, RED)).unwrap();
    assert_eq!(ui.draw(), Ok(true));
    let once = Counters {
        layouts: 1,
        placed: ui.counters().placed,
        frames: 1,
        gpu_frames: 0,
        painted_pixels: 160 * 80,
        marked: 1,
        ..Counters::default()
    };
    assert_eq!(ui.counters(), once);
    ui.advance(Duration::from_secs(3600));
    assert_eq!(ui.now(), Duration::from_secs(3600));
    assert_eq!(ui.draw(), Ok(false));
    assert_eq!(ui.counters(), once);

    ui.tree_mut()
        .set_style(child, px(10.0, 10.0, BLUE))
        .unwrap();
    assert_eq!(ui.draw(), Ok(true));
    let twice = Counters {
        frames: 2,
        gpu_frames: 0,
        painted_pixels: 160 * 80 + 16 * 16,
        marked: 2,
        ..once
    };
    assert_eq!(ui.counters(), twice);
    assert_eq!(ui.picture().pixel(15, 15), Some([58, 110, 214, 255]));
    assert_eq!(ui.picture().pixel(16, 15), Some([0, 0, 0, 0]));
}

#[test]
fn shadows() {
    let build = |tree: &mut Tree| -> Result<(), TreeError> {
        let root = tree.root();
        let page = BoxStyle {
            padding: Insets::all(20.0),
            gap: 28.0,
            background: PAPER,
            ..BoxStyle::default()
        };
        tree.set_style(root, page)?;
        let soft = Shadow {
            y: 4.0,
            blur: 16.0,
            color: Color::rgba(0, 0, 0, 90),
            ..Shadow::default()
        };
        let sharp = Shadow {
            x: 5.0,
            y: 5.0,
            blur: 0.0,
            color: BLUE,
        };
        let glass = Color::rgba(255, 255, 255, 60);
        for (background, radius, border, shadow) in [
            (Color::rgb(255, 255, 255), 10.0, 0.0, soft),
            (Color::rgb(255, 255, 255), 0.0, 2.0, soft),
            // Nothing gets darker behind it.
            (glass, 10.0, 1.0, soft),
            (YELLOW, 10.0, 0.0, sharp),
        ] {
            let card = BoxStyle {
                radius,
                border,
                border_color: INK,
                shadow,
                ..px(48.0, 48.0, background)
            };
            tree.add(root, card)?;
        }
        Ok(())
    };
    for (name, scale) in [("shadows-1.00", 1.0), ("shadows-1.60", 1.6)] {
        let mut ui = window(316, 88, scale);
        build(ui.tree_mut()).unwrap();
        ui.draw().unwrap();
        assert_matches(name, &mut ui);
    }
}

/// A popup is larger than its window, and nothing else changes by this.
#[test]
fn the_shadow_of_a_window_has_room_around_it() {
    let mut ui = window(40, 20, 1.25);
    let tree = ui.tree_mut();
    let style = BoxStyle {
        background: PAPER,
        radius: 4.0,
        shadow: Shadow {
            x: 1.0,
            y: 3.0,
            blur: 8.0,
            color: Color::rgba(0, 0, 0, 100),
        },
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), style).unwrap();
    ui.draw().unwrap();
    let size = |ui: &Headless| (ui.picture().width, ui.picture().height);
    assert_eq!(size(&ui), (50, 25));
    let clicks = Rc::new(Cell::new(0));
    let count = Rc::clone(&clicks);
    let root = ui.tree().root();
    let click = move || count.set(count.get() + 1);
    ui.tree_mut().on_click(root, click).unwrap();

    ui.show_shadow(true);
    ui.draw().unwrap();
    // 10 pixels of blur on each side, moved by 1 and 3: 9, 11, 7 and 13 logical pixels.
    assert_eq!(size(&ui), (75, 50));
    assert_eq!(ui.viewport().logical_size(), (40, 20));
    let alpha = |ui: &Headless, x, y| ui.picture().pixel(x, y).unwrap()[3];
    let (left, top) = (11, 9);
    assert_eq!(alpha(&ui, left + 25, top + 12), 255);
    assert!((1..100).contains(&alpha(&ui, left + 25, top - 1)));
    assert!((1..100).contains(&alpha(&ui, left + 25, top + 26)));
    assert_eq!([alpha(&ui, 0, 0), alpha(&ui, 74, 49)], [0, 0]);
    // The shadow is not a part of the window for the pointer.
    for (x, y, expected) in [
        (9.0, 17.0, 1),
        (8.0, 17.0, 1),
        (48.0, 17.0, 2),
        (49.5, 17.0, 2),
    ] {
        ui.input(Input::PointerMove { x, y });
        ui.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
        ui.input(Input::ButtonUp(Button::Primary));
        assert_eq!(clicks.get(), expected, "at {x}, {y}");
    }
    // Without a shadow there is no room either.
    let tree = ui.tree_mut();
    tree.set(root, Property::Shadow, Shadow::default()).unwrap();
    ui.draw().unwrap();
    assert_eq!(size(&ui), (50, 25));
}

fn window(width: u32, height: u32, scale: f64) -> Headless {
    let app = App::without_system_fonts();
    Headless::new(&app, Viewport::new(width, height, scale).unwrap())
}

#[test]
fn pictures_and_icons_at_fractional_scale() {
    use wadi_ui::Image;
    let app = App::without_system_fonts();
    let mut ui = Headless::new(&app, Viewport::new(226, 58, 1.6).unwrap());
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Background, PAPER).unwrap();
    tree.set(root, Property::Padding, Insets::all(8.0)).unwrap();
    tree.set(root, Property::Gap, 14.0).unwrap();
    let pixels = [BLUE, YELLOW, RED, INK, RED, PAPER, BLUE, YELLOW]
        .into_iter()
        .flat_map(|c| [c.r, c.g, c.b, 255])
        .collect();
    let image = Image::rgba(4, 2, pixels).unwrap();
    let style = BoxStyle {
        radius: 11.0,
        ..px(42.0, 42.0, Color::TRANSPARENT)
    };
    tree.add_image(root, image.clone().cover(), style).unwrap();
    let cut = tree.add_image(root, image, style).unwrap();
    tree.set_outline(cut, &[(0.0, 0.0), (1.0, 0.0), (0.75, 1.0), (0.0, 1.0)])
        .unwrap();
    let icon = r#"<svg viewBox="0 0 32 32" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"><rect x="3" y="3" width="26" height="26" rx="6"/><circle cx="11" cy="11" r="3"/><path d="M4 23L11 17L15 21L22 13L29 20"/></svg>"#;
    for tint in [BLUE, RED] {
        tree.add_image(root, Image::svg(icon, tint), style).unwrap();
    }
    ui.draw().unwrap();
    app.wait_for_images();
    ui.draw().unwrap();
    assert_eq!(app.image_stats().decoded, 3);
    assert_matches("images-1.6", &mut ui);
}

/// A row of cards in the middle of what can happen to them: standing, moved, smaller, turned, both,
/// fading, and one that was removed.
#[test]
fn cards_on_their_way() {
    let app = app_with_fonts();
    let mut ui = Headless::new(&app, Viewport::new(420, 100, 1.6).unwrap());
    let tree = ui.tree_mut();
    let root = tree.root();
    let page = BoxStyle {
        padding: Insets::all(20.0),
        gap: 12.0,
        background: PAPER,
        ..BoxStyle::default()
    };
    tree.set_style(root, page).unwrap();
    let half = Motion::over(Duration::from_millis(200), Curve::Linear);
    let cards: Vec<_> = (0..7)
        .map(|number| {
            let style = BoxStyle {
                direction: Direction::Column,
                shrink: 0.0,
                padding: Insets::all(6.0),
                radius: 8.0,
                border: 1.0,
                border_color: INK,
                shadow: Shadow {
                    y: 3.0,
                    blur: 8.0,
                    color: Color::rgba(0, 0, 0, 110),
                    ..Shadow::default()
                },
                ..px(44.0, 60.0, YELLOW)
            };
            let card = tree.add(root, style).unwrap();
            let style = TextStyle {
                color: INK,
                size: 13.0,
                ..TextStyle::default()
            };
            tree.add_label(card, &format!("No {number}"), style)
                .unwrap();
            let dot = BoxStyle {
                radius: 3.0,
                clip: true,
                ..px(20.0, 12.0, BLUE)
            };
            let dot = tree.add(card, dot).unwrap();
            tree.add(dot, px(8.0, 30.0, RED)).unwrap();
            for property in [Property::Scale, Property::Rotation, Property::Opacity] {
                tree.animate(card, property, half).unwrap();
            }
            tree.animate(card, Property::Offset, half).unwrap();
            tree.leave_to(card, Property::Scale, 0.4, half).unwrap();
            tree.leave_to(card, Property::Opacity, 0.2, half).unwrap();
            card
        })
        .collect();
    ui.draw().unwrap();
    let tree = ui.tree_mut();
    tree.set(cards[1], Property::Offset, Offset::new(0.0, -20.0))
        .unwrap();
    tree.set(cards[2], Property::Scale, 0.5).unwrap();
    tree.set(cards[3], Property::Rotation, 40.0).unwrap();
    tree.set(cards[4], Property::Rotation, -30.0).unwrap();
    tree.set(cards[4], Property::Scale, 1.4).unwrap();
    tree.set(cards[5], Property::Opacity, 0.1).unwrap();
    tree.remove(cards[6]).unwrap();
    let ring = FocusRing {
        color: RED,
        ..FocusRing::default()
    };
    tree.set_focus_ring(Some(ring));
    tree.set_focusable(cards[4], true).unwrap();
    ui.input(Input::Active(true));
    let (code, latin) = (KeyCode::Tab, None);
    ui.input(Input::KeyDown(Key { code, latin }));
    ui.draw().unwrap();
    for _ in 0..4 {
        ui.advance(Duration::from_millis(25));
        ui.draw().unwrap();
    }
    assert_matches("motion-1.6", &mut ui);
}

/// A list somewhere in its middle, with rows of different heights, a chosen one, the line around the
/// list, and a scrollbar.
#[test]
fn a_list_in_its_middle() {
    let app = app_with_fonts();
    let mut ui = Headless::new(&app, Viewport::new(220, 170, 1.6).unwrap());
    let chosen = app.signal(Some(501));
    let tree = ui.tree_mut();
    let root = tree.root();
    let page = BoxStyle {
        padding: Insets::all(8.0),
        background: PAPER,
        ..BoxStyle::default()
    };
    tree.set_style(root, page).unwrap();
    let style = BoxStyle {
        grow: 1.0,
        gap: 3.0,
        border: 1.0,
        border_color: INK,
        radius: 8.0,
        padding: Insets::all(6.0),
        ..BoxStyle::default()
    };
    let list = tree.add(root, style).unwrap();
    let items = || (0..1000).collect::<Vec<usize>>();
    let choice = chosen.clone();
    let row = move |tree: &mut Tree, row, number: &Derived<usize>| {
        let number = number.get();
        let high = if number.is_multiple_of(3) { 12.0 } else { 4.0 };
        let is_chosen = choice.get() == Some(number);
        let style = BoxStyle {
            radius: 4.0,
            background: if is_chosen {
                YELLOW
            } else {
                Color::rgb(255, 255, 255)
            },
            padding: Insets::symmetric(6.0, high),
            ..BoxStyle::default()
        };
        tree.set_style(row, style)?;
        let words = TextStyle {
            color: INK,
            size: 12.0,
            ..TextStyle::default()
        };
        tree.add_label(row, &format!("Row {number}"), words)
            .map(drop)
    };
    tree.bind_long_list(list, items, |number| *number, row)
        .unwrap();
    tree.choose_with_keys(list, items, |number| *number, &chosen)
        .unwrap();
    Theme::default().scrollbar(tree, root, list).unwrap();
    let ring = FocusRing {
        color: RED,
        ..FocusRing::default()
    };
    tree.set_focus_ring(Some(ring));
    ui.input(Input::Active(true));
    let (code, latin) = (KeyCode::Tab, None);
    ui.input(Input::KeyDown(Key { code, latin }));
    ui.draw().unwrap();
    // A place between two rows, so that both ends are cut.
    ui.input(Input::PointerMove { x: 50.0, y: 50.0 });
    ui.input(Input::Scroll(Scroll {
        y: 37.0,
        ..Scroll::default()
    }));
    ui.draw().unwrap();
    assert_matches("list-1.6", &mut ui);
}

/// Every state that a field can have, and one after the other the focus in three of them.
#[test]
fn fields_show_what_somebody_does() {
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    for scale in [1.0, 1.6] {
        let mut ui = Headless::new(&app, Viewport::new(230, 264, scale).unwrap());
        let tree = ui.tree_mut();
        let root = tree.root();
        let page = BoxStyle {
            direction: Direction::Column,
            padding: Insets::all(12.0),
            gap: 7.0,
            background: PAPER,
            ..BoxStyle::default()
        };
        tree.set_style(root, page).unwrap();
        let mut field = |text: &str, options: Field| {
            let text = app.signal(text.to_owned());
            let field = Theme::default().field(tree, root, "A field", &text, options);
            field.unwrap()
        };
        let search = Field {
            placeholder: "Search".into(),
            ..Field::default()
        };
        let secret = Field {
            is_password: true,
            ..Field::default()
        };
        field("", search.clone());
        let mixed = field("Mixed مرحبا بالعالم and more", Field::default());
        let chinese = field("一段", Field::default());
        let long = "The end of a line that is too long for its field";
        let long = field(long, Field::default());
        field("قائمة التسوق", Field::default());
        field("secret", secret);
        let disabled = field("Nobody can change this", search);
        tree.set_disabled(disabled, true).unwrap();
        ui.input(Input::Active(true));
        for (name, focused, part) in [
            // To the inside of the Arabic word, so that it has two parts on the screen.
            ("selected", mixed, 3..14),
            ("composing", chinese, 3..3),
            ("long", long, 100..100),
        ] {
            let tree = ui.tree_mut();
            tree.focus(Some(focused)).unwrap();
            tree.select(focused, part).unwrap();
            if name == "composing" {
                ui.input(Input::Compose(Composition {
                    text: "ni hao".to_owned(),
                    cursor: Some((3, 6)),
                    ..Composition::default()
                }));
            }
            ui.draw().unwrap();
            assert_matches(&format!("field-{name}-{scale:.1}"), &mut ui);
        }
    }
}
