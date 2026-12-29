//! A grid, with pointer input while the worker reads 200 different 4K files.
//! See docs/performance.md for preparing the directory.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use wadi_ui::{
    App, BoxStyle, Color, Direction, Headless, Image, ImageStatus, Input, Length, Property,
    Viewport,
};

fn memory() -> [u64; 3] {
    let mut values = [0; 3];
    for line in fs::read_to_string("/proc/self/smaps_rollup")
        .unwrap()
        .lines()
    {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let index = match name {
            "Pss" => 0,
            "Private_Clean" | "Private_Dirty" | "Private_Hugetlb" => 1,
            _ => continue,
        };
        values[index] += rest
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap();
    }
    for file in fs::read_dir("/proc/self/fdinfo").unwrap().flatten() {
        for line in fs::read_to_string(file.path()).unwrap_or_default().lines() {
            if line.starts_with("drm-total-vram:") || line.starts_with("drm-total-gtt:") {
                values[2] += line
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
            }
        }
    }
    values
}

fn main() {
    let dir = PathBuf::from(std::env::var_os("WADI_UI_PICTURES").expect("see docs/performance.md"));
    let app = App::without_system_fonts();
    let limit = 200 * 64 * 36 * 4;
    app.set_image_limit(limit).unwrap();
    let mut ui = Headless::new(&app, Viewport::new(1280, 380, 1.0).unwrap());
    let tree = ui.tree_mut();
    let root = tree.root();
    tree.set(root, Property::Direction, Direction::Column)
        .unwrap();
    let button = tree
        .add(
            root,
            BoxStyle {
                height: Length::Px(20.0),
                ..Default::default()
            },
        )
        .unwrap();
    let states = tree.states(button).unwrap();
    tree.bind(
        button,
        Property::Background,
        states.map(|s| Color::rgb(if s.hovered { 255 } else { 0 }, 0, 0)),
    )
    .unwrap();
    ui.draw().unwrap();
    let tree = ui.tree_mut();
    let mut ids = Vec::new();
    for row in 0..10 {
        let parent = tree
            .add(
                root,
                BoxStyle {
                    height: Length::Px(36.0),
                    ..Default::default()
                },
            )
            .unwrap();
        for i in 0..20 {
            let image = Image::file(dir.join(format!("{}.jpg", row * 20 + i)));
            let style = BoxStyle {
                width: Length::Px(64.0),
                ..Default::default()
            };
            ids.push(tree.add_image(parent, image, style).unwrap());
        }
    }
    let before = memory();
    let mut peak = before;
    let mut times = vec![];
    let started = Instant::now();
    ui.draw().unwrap();
    while app.image_stats().busy {
        let over = times.len().is_multiple_of(2);
        let time = Instant::now();
        ui.input(Input::PointerMove {
            x: 10.0,
            y: if over { 5.0 } else { 25.0 },
        });
        assert!(ui.draw().unwrap());
        times.push(time.elapsed());
        assert_eq!(
            ui.picture().pixel(0, 0).unwrap()[0],
            if over { 255 } else { 0 }
        );
        assert!(app.image_stats().bytes <= limit);
        for (max, now) in peak.iter_mut().zip(memory()) {
            *max = now.max(*max)
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    ui.draw().unwrap();
    assert_eq!(app.image_stats().decoded, 200);
    assert_eq!(app.image_stats().bytes, limit);
    for id in ids {
        assert_eq!(ui.tree().image_status(id), Ok(ImageStatus::Ready));
    }
    times.sort();
    println!(
        "Loaded in {:?}, {:?}, {} changes, median {:?}, worst {:?}",
        started.elapsed(),
        app.image_stats(),
        times.len(),
        times[times.len() / 2],
        times.last()
    );
    let counters = ui.counters();
    std::thread::sleep(Duration::from_secs(10));
    assert!(!ui.draw().unwrap());
    assert_eq!(ui.counters(), counters);
    println!(
        "PSS, private and GPU KiB before {before:?}, peak {peak:?}, after 10 s {:?}, threads {}",
        memory(),
        fs::read_dir("/proc/self/task").unwrap().count()
    );
}
