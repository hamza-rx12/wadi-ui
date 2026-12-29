//! Images through real draw and dispatch paths.

#![allow(missing_docs)]

#[path = "../../../tests/support/random.rs"]
mod random;

use std::collections::HashMap;
use std::path::PathBuf;

use random::Random;
use wadi_ui::{
    App, BoxStyle, Color, ElementId, Headless, Image, ImageError, ImageStatus, Input, Length,
    Property, TreeError, Viewport,
};

fn ui(app: &App) -> Headless {
    Headless::new(app, Viewport::new(24, 20, 1.0).unwrap())
}

fn square(side: f32) -> BoxStyle {
    BoxStyle {
        width: Length::Px(side),
        height: Length::Px(side),
        ..Default::default()
    }
}

fn put(ui: &mut Headless, image: Image) -> ElementId {
    let tree = ui.tree_mut();
    tree.add_image(tree.root(), image, square(10.0)).unwrap()
}

fn file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/images")
        .join(name)
}

fn finish(app: &App, ui: &mut Headless) {
    ui.draw().unwrap();
    app.wait_for_images();
    ui.draw().unwrap();
}

#[test]
fn files_are_shared_and_only_unseen_pixels_can_be_evicted() {
    let app = App::without_system_fonts();
    app.set_image_limit(400).unwrap();
    let mut a = ui(&app);
    let mut b = ui(&app);
    let blue = put(&mut a, Image::file(file("blue.png")));
    let same = put(&mut b, Image::file(file("blue.png")));
    assert!(a.draw().unwrap());
    assert_eq!(a.tree().image_status(blue), Ok(ImageStatus::Loading));
    assert_eq!(a.picture().pixel(5, 5).unwrap()[3], 48);
    finish(&app, &mut b);
    assert_eq!(b.tree().image_status(same), Ok(ImageStatus::Ready));
    assert_eq!(app.image_stats().started, 1);
    assert!(a.draw().unwrap());
    assert_eq!(a.picture().pixel(5, 5), Some([32, 64, 192, 255]));
    assert_eq!(a.picture().pixel(5, 0), Some([0; 4]));
    assert_eq!(a.picture(), b.picture());
    assert_eq!(a.counters().layouts, 1);
    assert_eq!(a.counters().frames, 2);
    assert_eq!(a.counters().painted_pixels, 24 * 20 + 100);
    assert_eq!(app.set_image_limit(399), Err(ImageError::NoRoom));
    let orange = Image::file(file("orange.jpg")).cover();
    a.tree_mut()
        .set(blue, Property::Image, orange.clone())
        .unwrap();
    finish(&app, &mut a);
    assert_eq!(
        a.tree().image_status(blue),
        Ok(ImageStatus::Failed(ImageError::NoRoom))
    );
    drop(b);
    a.tree_mut()
        .set(blue, Property::Background, Color::rgb(1, 2, 3))
        .unwrap();
    finish(&app, &mut a);
    assert_eq!(a.tree().image_status(blue), Ok(ImageStatus::Ready));
    let pixel = a.picture().pixel(0, 0).unwrap();
    for (v, want) in pixel.into_iter().zip([212, 96, 40, 255]) {
        assert!(v.abs_diff(want) <= 2, "{pixel:?}")
    }
    assert_eq!(app.image_stats().bytes, 400);
    assert_eq!(app.image_stats().decoded, 2);
    a.tree_mut().set(blue, Property::Image, orange).unwrap();
    assert!(!a.draw().unwrap());
    assert_eq!(a.counters().layouts, 1);
}

#[test]
fn resizing_averages_premultiplied_colours_and_cover_crops_the_middle() {
    assert_eq!(Image::rgba(0, 1, vec![]), Err(ImageError::Invalid));
    assert_eq!(
        Image::rgba(u32::MAX, u32::MAX, vec![]),
        Err(ImageError::Invalid)
    );
    assert_eq!(Image::rgba(1, 1, vec![1; 3]), Err(ImageError::Invalid));
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let image = Image::rgba(2, 1, vec![255, 0, 0, 0, 0, 0, 255, 255]).unwrap();
    let id = put(&mut ui, image);
    ui.tree_mut().set_style(id, square(1.0)).unwrap();
    finish(&app, &mut ui);
    assert_eq!(ui.picture().pixel(0, 0), Some([0, 0, 128, 128]));
    let stripe = Image::rgba(3, 1, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]).unwrap();
    ui.tree_mut()
        .set(id, Property::Image, stripe.cover())
        .unwrap();
    finish(&app, &mut ui);
    assert_eq!(ui.picture().pixel(0, 0), Some([0, 255, 0, 255]));
    ui.set_viewport(Viewport::new(24, 20, 5.0).unwrap());
    finish(&app, &mut ui);
    assert_eq!(ui.picture().pixel(2, 2), Some([0, 255, 0, 255]));
    assert_eq!(ui.picture().pixel(0, 0), Some([102, 153, 0, 255]));
    assert_eq!(app.image_stats().decoded, 3);
}

#[test]
fn removal_or_hiding_leaves_no_work_for_a_later_element() {
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let old = put(&mut ui, Image::file(file("orange.jpg")));
    ui.draw().unwrap();
    ui.tree_mut().remove(old).unwrap();
    let new = put(&mut ui, Image::file(file("blue.png")));
    ui.tree_mut().set(new, Property::Opacity, 0.0).unwrap();
    finish(&app, &mut ui);
    assert_eq!(ui.tree().image_status(old), Err(TreeError::Removed));
    assert_eq!(ui.tree().image_status(new), Ok(ImageStatus::Hidden));
    assert_eq!(ui.picture().pixel(4, 4), Some([0; 4]));
    assert!(!ui.draw().unwrap());
    assert!(app.image_stats().started <= 1);
    ui.tree_mut().set(new, Property::Opacity, 1.0).unwrap();
    finish(&app, &mut ui);
    assert_eq!(ui.picture().pixel(4, 4), Some([32, 64, 192, 255]));
    assert!(!app.image_stats().busy);
}

#[test]
fn hostile_files_leave_the_placeholder_and_the_next_load_works() {
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let id = put(&mut ui, Image::file(file("missing")));
    finish(&app, &mut ui);
    assert_eq!(
        ui.tree().image_status(id),
        Ok(ImageStatus::Failed(ImageError::Read))
    );
    let path = std::env::temp_dir().join(format!("wadi-images-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let mut huge = vec![];
    drop(
        png::Encoder::new(&mut huge, 65536, 65536)
            .write_header()
            .unwrap(),
    );
    let cases = [
        (&b"bad"[..], ImageError::Invalid),
        (
            &include_bytes!("../../../tests/images/blue.png")[..62],
            ImageError::Invalid,
        ),
        (
            &include_bytes!("../../../tests/images/orange.jpg")[..240],
            ImageError::Invalid,
        ),
        (&huge, ImageError::TooLarge),
    ];
    for (i, (bytes, error)) in cases.into_iter().enumerate() {
        let name = path.join(i.to_string());
        std::fs::write(&name, bytes).unwrap();
        ui.tree_mut()
            .set(id, Property::Image, Image::file(name))
            .unwrap();
        finish(&app, &mut ui);
        assert_eq!(
            ui.tree().image_status(id),
            Ok(ImageStatus::Failed(error)),
            "file {i}"
        );
    }
    assert_eq!(ui.counters().frames, 1);
    assert_eq!(app.image_stats().decoded, 0);
    ui.tree_mut()
        .set(id, Property::Image, Image::file(file("blue.png")))
        .unwrap();
    finish(&app, &mut ui);
    assert_eq!(ui.tree().image_status(id), Ok(ImageStatus::Ready));
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_sharp_mask_at_each_scale_is_shared_by_every_tint() {
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let xml = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M31 0H39V100H31Z"/></svg>"#;
    let red = Image::svg(xml, Color::rgb(200, 0, 0));
    let blue = Image::svg(xml, Color::rgba(0, 0, 200, 128));
    let id = put(&mut ui, red.clone());
    put(&mut ui, blue.clone());
    finish(&app, &mut ui);
    assert_eq!(app.image_stats().started, 1);
    ui.set_viewport(Viewport::new(24, 20, 10.0).unwrap());
    finish(&app, &mut ui);
    assert_eq!(app.image_stats().started, 2);
    // The exact vector reference at 10x. Magnifying the first mask would
    // have ten partially covered pixels instead of eight opaque ones.
    for x in 0..100 {
        let expected = if (31..39).contains(&x) {
            [200, 0, 0, 255]
        } else {
            [0; 4]
        };
        assert_eq!(ui.picture().pixel(x, 50), Some(expected), "x {x}");
    }
    assert_eq!(ui.picture().pixel(133, 50), Some([0, 0, 100, 128]));
    let layouts = ui.counters().layouts;
    ui.tree_mut().set(id, Property::Image, blue).unwrap();
    assert_eq!(ui.tree().image_status(id), Ok(ImageStatus::Ready));
    assert!(ui.draw().unwrap());
    assert_eq!(ui.picture().pixel(33, 50), Some([0, 0, 100, 128]));
    assert_eq!(app.image_stats().started, 2);
    assert_eq!(ui.counters().layouts, layouts);
}

/// What icon themes are made of: references, style sheets, transforms, gradients and opacity.
#[test]
fn an_svg_file_has_its_own_colours() {
    let app = App::without_system_fonts();
    let mut ui = Headless::new(&app, Viewport::new(40, 20, 1.0).unwrap());
    let xml = r##"<?xml version="1.0"?>
        <!DOCTYPE svg [<!ENTITY blue "#0000ff">]>
        <svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/1999/xlink" viewBox="0 0 20 20">
          <style>.paint { fill: url(#fade) } .plain { fill: currentColor }</style>
          <defs>
            <linearGradient id="fade"><stop stop-color="#ff8000"/></linearGradient>
            <rect id="square" width="5" height="5" transform="scale(2)"/>
          </defs>
          <use x:href="#square" class="paint"/>
          <use x:href="#square" x="10" fill="&blue;" opacity="0.5"/>
          <rect y="10" width="10" height="10" class="plain"/>
          <rect id="shine" x="10" y="10" width="10" height="10" fill="url(#shine)"/>
          <linearGradient id="shine"><stop stop-color="#ff00ff"/></linearGradient>
        </svg>"##;
    let path = std::env::temp_dir().join(format!("wadi-icon-{}.svg", std::process::id()));
    std::fs::write(&path, xml).unwrap();
    put(&mut ui, Image::file(&path));
    put(&mut ui, Image::svg(xml, Color::rgb(0, 200, 0)));
    finish(&app, &mut ui);
    std::fs::remove_file(path).unwrap();
    let seen = |left: u32| {
        let places = [(2, 2), (7, 2), (2, 7), (7, 7)];
        places.map(|(x, y)| ui.picture().pixel(left + x, y).unwrap())
    };
    let (orange, blue) = ([255, 128, 0, 255], [0, 0, 128, 128]);
    let pink = [255, 0, 255, 255];
    assert_eq!(seen(0), [orange, blue, [0, 0, 0, 255], pink]);
    let (green, half) = ([0, 200, 0, 255], [0, 100, 0, 128]);
    assert_eq!(seen(10), [green, half, green, green]);
}

#[test]
fn an_svg_file_cannot_ask_for_too_much() {
    // Ten copies of ten copies, and so on.
    let copies = |tag: &str, link: &dyn Fn(usize) -> String| -> String {
        let level = |n: usize| format!(r#"<{tag} id="a{}">{}</{tag}>"#, n + 1, link(n).repeat(10));
        (0..12).map(level).collect()
    };
    let use_bomb = copies("g", &|n| format!(r##"<use href="#a{n}"/>"##));
    let mask_bomb = copies("mask", &|n| {
        format!(r#"<rect width="9" height="9" mask="url(#a{n})"/>"#)
    });
    let filter = |inside: &str| {
        format!(
            r##"<filter id="f">{inside}</filter><rect width="9" height="9" filter="url(#f)"/>"##
        )
    };
    let layer = r#"<g opacity="0.9"><rect width="16" height="16"/><rect width="9" height="9"/>"#;
    let entities = r#"<!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;">
        <!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;"><!ENTITY d "&c;&c;&c;&c;&c;&c;&c;&c;">
        <!ENTITY e "&d;&d;&d;&d;&d;&d;&d;&d;"><!ENTITY f "&e;&e;&e;&e;&e;&e;&e;&e;">]>"#;
    let cases = [
        ("copies", use_bomb + r##"<use href="#a12"/>"##),
        (
            "masks",
            mask_bomb + r#"<rect width="9" height="9" mask="url(#a12)"/>"#,
        ),
        (
            "itself",
            r##"<g id="a"><use href="#a"/></g><use href="#a"/>"##.to_owned(),
        ),
        ("deep", "<g>".repeat(1000) + &"</g>".repeat(1000)),
        (
            "filter",
            filter(r#"<feTurbulence numOctaves="999999" baseFrequency="1"/>"#),
        ),
        (
            "style",
            r#"<style>rect { mask: url(#m) }</style><mask id="m"><rect/></mask>"#.to_owned(),
        ),
        (
            "pattern",
            r#"<pattern id="p" width="1e6" height="1e6"/>"#.to_owned(),
        ),
        ("arc", r#"<path d="M0 0a8 8 0 0 0-8 1e38"/>"#.to_owned()),
        (
            "corner",
            r#"<rect width="1em" height="1em" rx="1" style="font-size:9999999px"/>"#.to_owned(),
        ),
        (
            "sheet",
            "<style>rect{font-size:1e38}</style><rect width='1em' height='1em' rx='1em'/>"
                .to_owned(),
        ),
        (
            "dashes",
            r#"<path d="M0 0H16" stroke="red" stroke-dasharray=".00001"/>"#.repeat(10),
        ),
        (
            "zigzag",
            format!(r#"<path d="M0 0{}"/>"#, "V16H9V0H1".repeat(50_000)),
        ),
        ("memory", layer.repeat(40) + &"</g>".repeat(40)),
        ("time", (layer.to_owned() + "</g>").repeat(1000)),
        (
            "entities",
            "<title>&f;&f;&f;&f;&f;&f;&f;&f;&f;</title>".to_owned(),
        ),
    ];
    let app = App::without_system_fonts();
    let mut ui = Headless::new(&app, Viewport::new(1000, 1000, 1.0).unwrap());
    let color = Color::rgb(9, 9, 9);
    for (name, inside) in cases {
        let head = if name == "entities" { entities } else { "" };
        let xml = format!(
            r#"{head}<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{inside}</svg>"#
        );
        let tree = ui.tree_mut();
        let image = Image::svg(xml, color);
        let id = tree.add_image(tree.root(), image, square(1000.0)).unwrap();
        finish(&app, &mut ui);
        let status = ui.tree().image_status(id).unwrap();
        let is_refused = matches!(
            status,
            ImageStatus::Failed(ImageError::Invalid | ImageError::TooLarge)
        );
        assert!(is_refused, "{name}: {status:?}");
        ui.tree_mut().remove(id).unwrap();
    }

    // Another file is not opened, although it is there.
    let other = std::env::temp_dir().join(format!("wadi-other-{}.svg", std::process::id()));
    let square =
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><path d="M0 0H1V1H0"/></svg>"#;
    std::fs::write(&other, square).unwrap();
    let image = format!(
        r#"<image href="{}" width="16" height="16"/>"#,
        other.display()
    );
    let xml = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{image}<path d="M0 0H1V1"/></svg>"#
    );
    put(&mut ui, Image::svg(xml, color));
    finish(&app, &mut ui);
    std::fs::remove_file(other).unwrap();
    assert_eq!(ui.picture().pixel(5, 5), Some([0; 4]));
}

#[test]
fn a_wide_icon_keeps_its_shape_in_the_middle() {
    let app = App::without_system_fonts();
    let mut ui = Headless::new(&app, Viewport::new(18, 9, 1.0).unwrap());
    let part = |x, color| format!(r#"<rect x="{x}" width="3" height="3" fill="{color}"/>"#);
    let parts = part(0, "#f00") + &part(3, "#0f0") + &part(6, "#00f");
    let xml = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 3">{parts}</svg>"#);
    let path = std::env::temp_dir().join(format!("wadi-wide-{}.svg", std::process::id()));
    std::fs::write(&path, xml).unwrap();
    for image in [Image::file(&path), Image::file(&path).cover()] {
        let tree = ui.tree_mut();
        tree.add_image(tree.root(), image, square(9.0)).unwrap();
    }
    finish(&app, &mut ui);
    std::fs::remove_file(path).unwrap();
    let seen = |places: [(u32, u32); 5]| places.map(|(x, y)| ui.picture().pixel(x, y).unwrap());
    let (red, green, blue) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
    let whole = seen([(1, 4), (4, 4), (7, 4), (4, 1), (4, 7)]);
    assert_eq!(whole, [red, green, blue, [0; 4], [0; 4]]);
    let cut = seen([(10, 1), (16, 1), (13, 4), (10, 7), (16, 7)]);
    assert_eq!(cut, [green; 5]);
}

/// One pixel, which is enough to tell pictures apart.
fn color(red: u8) -> Image {
    Image::rgba(1, 1, vec![red, 0, 0, 255]).unwrap()
}

/// The red of the three squares of 10 pixels in a row.
fn reds(ui: &Headless) -> [u8; 3] {
    [5, 15, 25].map(|x| ui.picture().pixel(x, 5).unwrap()[0])
}

#[test]
fn pictures_that_stay_visible_keep_their_place_in_a_full_cache() {
    let app = App::without_system_fonts();
    app.set_image_limit(3 * 400).unwrap();
    let mut ui = Headless::new(&app, Viewport::new(30, 20, 1.0).unwrap());
    let ids = [1, 2, 3].map(|red| put(&mut ui, color(red)));
    finish(&app, &mut ui);
    assert_eq!(reds(&ui), [1, 2, 3]);

    // A new one comes in front of them, and the last one goes.
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.remove(ids[2]).unwrap();
    let new = tree.add_image(root, color(4), square(10.0)).unwrap();
    tree.move_to(new, root, 0).unwrap();
    ui.draw().unwrap();
    assert_eq!(reds(&ui)[1..], [1, 2]);
    assert_eq!(ui.tree().image_status(new), Ok(ImageStatus::Loading));
    finish(&app, &mut ui);
    assert_eq!(reds(&ui), [4, 1, 2]);
    assert_eq!(app.image_stats().decoded, 4);

    // One that can never fit does not push out others.
    ui.tree_mut().remove(new).unwrap();
    let tree = ui.tree_mut();
    let tall = BoxStyle {
        height: Length::Px(20.0),
        ..square(10.0)
    };
    let tall = tree.add_image(root, color(5), tall).unwrap();
    finish(&app, &mut ui);
    let no_room = Ok(ImageStatus::Failed(ImageError::NoRoom));
    assert_eq!(ui.tree().image_status(tall), no_room);
    assert_eq!(app.image_stats().bytes, 3 * 400);
}

#[test]
fn a_picture_without_room_comes_when_another_window_makes_some() {
    let app = App::without_system_fonts();
    app.set_image_limit(400).unwrap();
    let mut first = ui(&app);
    put(&mut first, color(1));
    finish(&app, &mut first);
    let mut second = ui(&app);
    let id = put(&mut second, color(2));
    finish(&app, &mut second);
    let no_room = Ok(ImageStatus::Failed(ImageError::NoRoom));
    assert_eq!(second.tree().image_status(id), no_room);
    drop(first);
    // Nothing changed in this one.
    finish(&app, &mut second);
    assert_eq!(second.tree().image_status(id), Ok(ImageStatus::Ready));
    assert_eq!(second.picture().pixel(5, 5), Some([2, 0, 0, 255]));
    let work = app.image_stats();
    assert!(!second.draw().unwrap());
    assert_eq!(app.image_stats(), work);
}

#[test]
fn a_file_that_failed_takes_no_room_and_gets_another_chance() {
    let app = App::without_system_fonts();
    app.set_image_limit(400).unwrap();
    let mut ui = Headless::new(&app, Viewport::new(30, 20, 1.0).unwrap());
    let path = std::env::temp_dir().join(format!("wadi-late-{}", std::process::id()));
    let old = put(&mut ui, Image::file(&path));
    let good = put(&mut ui, color(1));
    finish(&app, &mut ui);
    let failed = Ok(ImageStatus::Failed(ImageError::Read));
    assert_eq!(ui.tree().image_status(old), failed);
    finish(&app, &mut ui);
    assert_eq!(ui.tree().image_status(good), Ok(ImageStatus::Ready));
    assert_eq!(app.image_stats().bytes, 400);

    // Drawing again does not try again.
    let started = app.image_stats().started;
    let tree = ui.tree_mut();
    tree.set(old, Property::Background, Color::rgb(1, 2, 3))
        .unwrap();
    finish(&app, &mut ui);
    assert_eq!(app.image_stats().started, started);

    // Now the file is there, and somebody new asks for it.
    std::fs::copy(file("blue.png"), &path).unwrap();
    ui.tree_mut().remove(old).unwrap();
    ui.tree_mut().remove(good).unwrap();
    ui.draw().unwrap();
    let new = put(&mut ui, Image::file(&path));
    finish(&app, &mut ui);
    std::fs::remove_file(path).unwrap();
    assert_eq!(ui.tree().image_status(new), Ok(ImageStatus::Ready));
}

/// A camera takes 24 million pixels or more, and only the picture on the screen needs memory. A
/// file that needs much memory while it is read is refused before.
#[test]
fn a_file_is_too_large_if_it_needs_too_much_memory() {
    let app = App::without_system_fonts();
    let mut ui = Headless::new(&app, Viewport::new(30, 20, 1.0).unwrap());
    let path = std::env::temp_dir().join(format!("wadi-large-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let mut try_file = |name: &str, bytes: &[u8]| {
        let file = path.join(name);
        std::fs::write(&file, bytes).unwrap();
        // Very narrow, so that this is quick also without optimisation.
        let narrow = BoxStyle {
            width: Length::Px(1.0),
            ..square(20.0)
        };
        let tree = ui.tree_mut();
        let image = Image::file(file).cover();
        let id = tree.add_image(tree.root(), image, narrow).unwrap();
        finish(&app, &mut ui);
        ui.tree().image_status(id).unwrap()
    };

    let (width, height) = (9000, 2000);
    let mut photo = Vec::new();
    let mut encoder = png::Encoder::new(&mut photo, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    let mut writer = encoder.write_header().unwrap();
    let rows = vec![200; width as usize * height as usize];
    writer.write_image_data(&rows).unwrap();
    writer.finish().unwrap();
    assert_eq!(try_file("photo", &photo), ImageStatus::Ready);

    let too_large = ImageStatus::Failed(ImageError::TooLarge);
    // 9000 pixels wide and high, with rows that come in several passes.
    let interlaced = b"\x89PNG\r\n\x1a\n\
        \x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x23\x28\x00\x00\x23\x28\x08\x06\x00\x00\x01\x1a\
        \xd2\x42\x2c\x00\x00\x00\x00\x49\x44\x41\x54\x35\xaf\x06\x1e";
    assert_eq!(try_file("interlaced", interlaced), too_large);

    let mut jpeg = std::fs::read(file("orange.jpg")).unwrap();
    let start = jpeg.windows(2).position(|two| two == [0xFF, 0xC0]);
    let start = start.unwrap();
    let side = 9000_u16.to_be_bytes();
    jpeg[start + 5..start + 7].copy_from_slice(&side);
    jpeg[start + 7..start + 9].copy_from_slice(&side);
    // Progressive.
    jpeg[start + 1] = 0xC2;
    assert_eq!(try_file("progressive", &jpeg), too_large);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_picture_stays_while_the_one_for_a_new_size_loads() {
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let id = put(&mut ui, color(200));
    finish(&app, &mut ui);
    let red = Some([200, 0, 0, 255]);
    ui.tree_mut().set_style(id, square(15.0)).unwrap();
    ui.draw().unwrap();
    assert_eq!(ui.tree().image_status(id), Ok(ImageStatus::Loading));
    // As large as before, in the middle.
    let nothing = Some([0; 4]);
    let seen = [1, 2, 11, 12].map(|x| ui.picture().pixel(x, x));
    assert_eq!(seen, [nothing, red, red, nothing]);
    // Both sizes count while both are in memory.
    assert_eq!(app.image_stats().bytes, 4 * (10 * 10 + 15 * 15));
    finish(&app, &mut ui);
    assert_eq!(ui.tree().image_status(id), Ok(ImageStatus::Ready));

    // Another picture has nothing to show yet.
    ui.tree_mut().set(id, Property::Image, color(90)).unwrap();
    ui.draw().unwrap();
    assert_eq!(ui.picture().pixel(7, 7).unwrap()[3], 48);
    finish(&app, &mut ui);
    assert_eq!(ui.picture().pixel(7, 7), Some([90, 0, 0, 255]));

    // Without room for both, the old one goes first.
    app.set_image_limit(4 * 15 * 15).unwrap();
    ui.tree_mut().set_style(id, square(14.0)).unwrap();
    ui.draw().unwrap();
    assert_eq!(ui.picture().pixel(7, 7).unwrap()[3], 48);
    assert_eq!(app.image_stats().bytes, 4 * 14 * 14);
    finish(&app, &mut ui);
    assert_eq!(ui.picture().pixel(7, 7), Some([90, 0, 0, 255]));
}

/// Every picture is shown if there is room for it, and never one that somebody does not want. Run
/// more with `WADI_UI_SEEDS=5000 cargo test --release --test images`.
#[test]
fn random_pictures_keep_the_limit() {
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(60, |seeds| seeds.parse().unwrap());
    let (mut shown, mut refused) = (0, 0);
    for seed in 0..seeds {
        let (ready, no_room) = random_pictures(seed);
        shown += ready;
        refused += no_room;
    }
    assert!(shown > seeds * 20 && refused > seeds, "{shown} {refused}");
}

/// The elements from the left, each with the number of its image and its side.
type Pictures = Vec<(ElementId, usize, usize)>;

/// Returns how many pictures were shown and refused, over all steps.
fn random_pictures(seed: u64) -> (u64, u64) {
    let mut random = Random(seed);
    let app = App::without_system_fonts();
    let images: Vec<_> = (1..=6).map(color).collect();
    let mut limit = 2000;
    app.set_image_limit(limit).unwrap();
    let mut uis: Vec<(Headless, Pictures)> = Vec::new();
    let (mut shown, mut refused) = (0, 0);
    for step in 0..40 {
        let context = format!("seed {seed}, step {step}");
        match random.below(8) {
            0 if uis.len() < 3 => {
                let viewport = Viewport::new(600, 20, 1.0).unwrap();
                uis.push((Headless::new(&app, viewport), Vec::new()));
            }
            1 if uis.len() > 1 => drop(uis.swap_remove(random.below(uis.len()))),
            2 => {
                let new = 400 * random.below(12);
                limit = app.set_image_limit(new).map_or(limit, |()| new);
            }
            _ if !uis.is_empty() => {
                let at = random.below(uis.len());
                let (ui, all) = &mut uis[at];
                let (image, side) = (random.below(6), random.pick(&[8, 9, 10, 11]));
                let place = random.below(all.len() + 1);
                let tree = ui.tree_mut();
                if place == all.len() || all.is_empty() {
                    let root = tree.root();
                    let style = BoxStyle {
                        shrink: 0.0,
                        ..square(side as f32)
                    };
                    let id = tree.add_image(root, images[image].clone(), style).unwrap();
                    let first = random.below(2) == 0;
                    tree.move_to(id, root, if first { 0 } else { all.len() })
                        .unwrap();
                    all.insert(if first { 0 } else { all.len() }, (id, image, side));
                } else if random.below(3) == 0 {
                    tree.remove(all.remove(place).0).unwrap();
                } else if random.below(2) == 0 {
                    let (id, old, _) = &mut all[place];
                    tree.set(*id, Property::Image, images[image].clone())
                        .unwrap();
                    *old = image;
                } else {
                    let (id, _, old) = &mut all[place];
                    let length = Length::Px(side as f32);
                    tree.set(*id, Property::Width, length).unwrap();
                    tree.set(*id, Property::Height, length).unwrap();
                    *old = side;
                }
            }
            _ => {}
        }
        // Sometimes the next change comes while the worker is still busy.
        if random.below(3) > 0 {
            for (ui, _) in &mut uis {
                ui.draw().unwrap();
            }
            assert!(app.image_stats().bytes <= limit, "{context}");
            continue;
        }
        // The first ones can hold what the last ones still need.
        for _ in 0..3 {
            for (ui, _) in &mut uis {
                finish(&app, ui);
            }
        }
        let status = |ui: &Headless, id| ui.tree().image_status(id).unwrap();
        let mut used = HashMap::new();
        for (ui, all) in &uis {
            for &(id, image, side) in all {
                if status(ui, id) == ImageStatus::Ready {
                    used.insert((image, side), 4 * side * side);
                }
            }
        }
        let used: usize = used.values().sum();
        assert!(used <= app.image_stats().bytes, "{context}");
        assert!(app.image_stats().bytes <= limit, "{context}");
        for (ui, all) in &uis {
            let mut left = 0;
            for &(id, image, side) in all {
                let middle = ui.picture().pixel((left + side / 2) as u32, 4);
                left += side;
                match status(ui, id) {
                    ImageStatus::Ready => {
                        assert_eq!(middle, Some([image as u8 + 1, 0, 0, 255]), "{context}");
                        shown += 1;
                    }
                    ImageStatus::Failed(ImageError::NoRoom) => {
                        assert!(used + 4 * side * side > limit, "{context}: room for {side}");
                        refused += 1;
                    }
                    other => panic!("{context}: {other:?}"),
                }
            }
        }
    }
    drop(uis);
    app.wait_for_images();
    app.set_image_limit(0).unwrap();
    assert_eq!(app.image_stats().bytes, 0, "seed {seed}");
    (shown, refused)
}

#[test]
fn the_picture_that_was_not_used_for_longest_goes_first() {
    let app = App::without_system_fonts();
    app.set_image_limit(3 * 400).unwrap();
    let mut ui = ui(&app);
    let id = put(&mut ui, color(1));
    let pictures = [1, 2, 3, 4].map(color);
    let mut decoded = |at: usize| {
        let image = pictures[at].clone();
        ui.tree_mut().set(id, Property::Image, image).unwrap();
        finish(&app, &mut ui);
        app.image_stats().decoded
    };
    assert_eq!([0, 1, 2].map(&mut decoded), [1, 2, 3]);
    // The first one is used again, but it is on the screen while the second one goes.
    assert_eq!([0, 3].map(&mut decoded), [3, 4]);
    // So only here the third one goes because the first one was used later.
    assert_eq!([1, 0, 2].map(&mut decoded), [5, 5, 6]);
    // Nobody sees any of them.
    ui.tree_mut().set(id, Property::Opacity, 0.0).unwrap();
    ui.draw().unwrap();
    app.set_image_limit(0).unwrap();
}

#[test]
fn each_way_to_fit_has_its_own_pixels() {
    let app = App::without_system_fonts();
    let mut ui = Headless::new(&app, Viewport::new(20, 10, 1.0).unwrap());
    let wide = Image::rgba(2, 1, [7, 0, 0, 255].repeat(2)).unwrap();
    put(&mut ui, wide.clone());
    put(&mut ui, wide.cover());
    finish(&app, &mut ui);
    let top = [5, 15].map(|x| ui.picture().pixel(x, 0).unwrap());
    assert_eq!(top, [[0; 4], [7, 0, 0, 255]]);
}

#[test]
fn an_outline_cuts_the_picture_also_at_the_end_of_the_window() {
    let app = App::without_system_fonts();
    let slanted = [(0.3, 0.0), (1.0, 0.0), (0.7, 1.0), (0.0, 1.0)];
    for width in 5..40 {
        // The picture ends with the window, or after it.
        for (over, radius) in [(0.0, 0.0), (3.0, 0.0), (30.0, 0.0), (3.0, 4.0)] {
            let viewport = Viewport::new(width, 20, 1.6).unwrap();
            let mut ui = Headless::new(&app, viewport);
            let style = BoxStyle {
                radius,
                shrink: 0.0,
                ..square(width as f32 + over)
            };
            let tree = ui.tree_mut();
            let id = tree.add_image(tree.root(), color(9), style).unwrap();
            tree.set_outline(id, &slanted).unwrap();
            finish(&app, &mut ui);
            assert_eq!(ui.picture().pixel(0, 0), Some([0; 4]));
        }
    }

    let mut ui = ui(&app);
    let id = put(&mut ui, color(9));
    ui.tree_mut().set_outline(id, &slanted).unwrap();
    finish(&app, &mut ui);
    ui.tree_mut().set_outline(id, &slanted).unwrap();
    assert!(!ui.draw().unwrap());
    for wrong in [(1.1, 0.0), (0.0, -0.1), (f32::NAN, 0.0)] {
        let result = ui.tree_mut().set_outline(id, &[wrong, (0.0, 1.0)]);
        assert!(matches!(result, Err(TreeError::InvalidStyle { .. })));
    }
    let corners = [(0.5, 0.5); 5000];
    assert!(ui.tree_mut().set_outline(id, &corners[..4096]).is_ok());
    assert!(ui.tree_mut().set_outline(id, &corners).is_err());
}

/// Such as a label over a picture.
#[test]
fn what_is_inside_of_a_picture_ends_with_it() {
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let id = put(&mut ui, color(9));
    let tree = ui.tree_mut();
    let wide = BoxStyle {
        background: Color::rgb(0, 9, 0),
        shrink: 0.0,
        ..square(18.0)
    };
    let inside = tree.add(id, wide).unwrap();
    let states = tree.states(inside).unwrap();
    finish(&app, &mut ui);
    let mut is_hovered = |x| {
        ui.input(Input::PointerMove { x, y: 5.0 });
        ui.draw().unwrap();
        states.get().hovered
    };
    assert_eq!([5.0, 15.0].map(&mut is_hovered), [true, false]);
    assert_eq!(ui.picture().pixel(5, 5), Some([0, 9, 0, 255]));
    assert_eq!(ui.picture().pixel(15, 5), Some([0; 4]));
}

/// None of them can make the worker wait.
#[test]
fn only_real_files_of_a_sensible_size_are_read() {
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let path = std::env::temp_dir().join(format!("wadi-kinds-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let pipe = path.join("pipe");
    let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    let kind = rustix::fs::FileType::Fifo;
    rustix::fs::mknodat(rustix::fs::CWD, &pipe, kind, mode, 0).unwrap();
    let large = path.join("large");
    std::fs::copy(file("blue.png"), &large).unwrap();
    let options = std::fs::File::options().write(true).open(&large);
    options.unwrap().set_len(200 << 20).unwrap();
    // It could be an SVG.
    let text = path.join("text");
    std::fs::write(&text, "<svg>".repeat(300_000)).unwrap();
    let cases = [
        (path.clone(), ImageError::Read),
        (pipe, ImageError::Read),
        (large, ImageError::TooLarge),
        (file("cmyk.jpg"), ImageError::Invalid),
        (text, ImageError::TooLarge),
    ];
    let id = put(&mut ui, color(1));
    for (name, error) in cases {
        let image = Image::file(&name);
        ui.tree_mut().set(id, Property::Image, image).unwrap();
        finish(&app, &mut ui);
        let status = ui.tree().image_status(id);
        assert_eq!(status, Ok(ImageStatus::Failed(error)), "{name:?}");
    }
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn every_kind_of_png_has_the_right_colours() {
    use png::{BitDepth, ColorType};
    let app = App::without_system_fonts();
    let mut ui = ui(&app);
    let id = put(&mut ui, color(1));
    let path = std::env::temp_dir().join(format!("wadi-png-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let mut show = |name: &str, color, depth, pixel: &[u8], frames: u32| {
        let file = path.join(name);
        let mut encoder = png::Encoder::new(std::fs::File::create(&file).unwrap(), 1, 1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == ColorType::Indexed {
            encoder.set_palette(vec![1, 2, 3, 40, 50, 60]);
            encoder.set_trns(vec![255, 255]);
        }
        if frames > 1 {
            encoder.set_animated(frames, 0).unwrap();
        }
        let mut writer = encoder.write_header().unwrap();
        for _ in 0..frames {
            writer.write_image_data(pixel).unwrap();
        }
        writer.finish().unwrap();
        ui.tree_mut()
            .set(id, Property::Image, Image::file(file))
            .unwrap();
        finish(&app, &mut ui);
        match ui.tree().image_status(id).unwrap() {
            ImageStatus::Ready => ui.picture().pixel(5, 5),
            _ => None,
        }
    };
    let eight = BitDepth::Eight;
    let gray = show("gray", ColorType::Grayscale, eight, &[90], 1);
    assert_eq!(gray, Some([90, 90, 90, 255]));
    let alpha = show("alpha", ColorType::GrayscaleAlpha, eight, &[200, 51], 1);
    assert_eq!(alpha, Some([40, 40, 40, 51]));
    let bits = show("bits", ColorType::Indexed, BitDepth::One, &[0x80], 1);
    assert_eq!(bits, Some([40, 50, 60, 255]));
    let deep = [100, 0, 50, 0, 25, 0];
    let deep = show("deep", ColorType::Rgb, BitDepth::Sixteen, &deep, 1);
    assert_eq!(deep, Some([100, 50, 25, 255]));
    // Nothing plays it, and one frame alone can be wrong.
    assert_eq!(show("moves", ColorType::Grayscale, eight, &[90], 2), None);
    std::fs::remove_dir_all(path).unwrap();
}

/// Rounding could make it one more. Over something bright this can turn into black.
#[test]
fn no_colour_is_brighter_than_its_alpha_allows() {
    let app = App::without_system_fonts();
    let pixels = (0..=255).flat_map(|alpha| [255, 255, 255, (alpha * 91 % 256) as u8]);
    let image = Image::rgba(16, 16, pixels.collect::<Vec<_>>()).unwrap();
    for side in 1..120 {
        let mut ui = Headless::new(&app, Viewport::new(side, side, 1.0).unwrap());
        let tree = ui.tree_mut();
        let style = square(side as f32);
        tree.add_image(tree.root(), image.clone(), style).unwrap();
        finish(&app, &mut ui);
        for (x, y) in (0..side).flat_map(|y| (0..side).map(move |x| (x, y))) {
            let [r, g, b, a] = ui.picture().pixel(x, y).unwrap();
            assert!(r.max(g).max(b) <= a, "{r} {g} {b} {a} at {x} {y} of {side}");
        }
    }
}
