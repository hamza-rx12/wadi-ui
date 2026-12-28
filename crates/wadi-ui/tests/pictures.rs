//! Pictures compared with stored ones, pixel by pixel.
//!
//! After an intended change, run with `WADI_UI_UPDATE=1` and look at the new files.

#![allow(missing_docs)]

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::time::Duration;

use wadi_ui::{
    Align, BoxStyle, Color, Counters, Direction, Headless, Insets, Justify, Length, Picture, Tree,
    TreeError, Viewport,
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

fn write(path: &Path, picture: Picture<'_>) {
    let file = BufWriter::new(File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(picture.pixels).unwrap();
}

fn assert_matches(name: &str, picture: Picture<'_>) {
    // The stored files hold colours without alpha multiplied in. Opaque ones are the same.
    assert!(picture.pixels.chunks(4).all(|pixel| pixel[3] == 255));
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/references");
    let stored = folder.join(format!("{name}.png"));
    if std::env::var_os("WADI_UI_UPDATE").is_some() {
        write(&stored, picture);
        return;
    }
    let (width, height, pixels) = read(&stored);
    let same_size = (width, height) == (picture.width, picture.height);
    let pairs = pixels.chunks(4).zip(picture.pixels.chunks(4));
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
        let mut ui = Headless::new(Viewport::new(213, 187, scale).unwrap());
        build(ui.tree_mut()).unwrap();
        assert_eq!(ui.draw(), Ok(true));
        assert_matches(&format!("boxes-{scale}"), ui.picture());
    }
}

#[test]
fn changing_the_scale_gives_the_same_picture_as_starting_with_it() {
    let at = |scale| Viewport::new(213, 187, scale).unwrap();
    let mut ui = Headless::new(at(2.0));
    build(ui.tree_mut()).unwrap();
    ui.draw().unwrap();
    ui.set_viewport(at(1.6));
    assert_eq!(ui.draw(), Ok(true));
    let mut fresh = Headless::new(at(1.6));
    build(fresh.tree_mut()).unwrap();
    fresh.draw().unwrap();
    assert!(ui.picture() == fresh.picture());
}

#[test]
fn trees_that_change_places_are_drawn_right() {
    // The physical size is the same, so old results of layout would seem to fit.
    let [mut a, mut b] = [(200, 100, 1.0), (100, 50, 2.0)].map(|(width, height, scale)| {
        let mut ui = Headless::new(Viewport::new(width, height, scale).unwrap());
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
    let mut ui = Headless::new(Viewport::new(100, 50, 1.6).unwrap());
    let tree = ui.tree_mut();
    let child = tree.add(tree.root(), px(10.0, 10.0, RED)).unwrap();
    assert_eq!(ui.draw(), Ok(true));
    let once = Counters {
        layouts: 1,
        frames: 1,
        painted_pixels: 160 * 80,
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
        layouts: 1,
        frames: 2,
        painted_pixels: 2 * 160 * 80,
    };
    assert_eq!(ui.counters(), twice);
    assert_eq!(ui.picture().pixel(15, 15), Some([58, 110, 214, 255]));
    assert_eq!(ui.picture().pixel(16, 15), Some([0, 0, 0, 0]));
}
