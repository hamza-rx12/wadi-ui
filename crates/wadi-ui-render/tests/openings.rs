//! Starting the GPU again and again leaves nothing behind that grows.
//!
//! This is a program of its own, because it looks at the whole process. The prompt of a milestone or a new
//! version of `wgpu` is a reason for `WADI_UI_OPENINGS=200 cargo test --release --all-features --test
//! openings`.

#![cfg(feature = "gpu")]
#![allow(missing_docs)]

use std::fs;
use std::time::Duration;

use wadi_ui_core::{Areas, BoxShape, Color, Command, Frame, Margin, PixelRect, Shape};
use wadi_ui_render::{GpuPainter, PixelOrder, raster};

const SIZE: (u32, u32) = (900, 600);

#[derive(Debug, Clone, Copy)]
struct Use {
    threads: usize,
    files: usize,
    /// In KiB, as all below.
    memory: u64,
    gpu: u64,
}

/// The sum of all numbers behind a name.
fn sum(text: &str, name: &str) -> u64 {
    let lines = text.lines().filter_map(|line| line.strip_prefix(name));
    let numbers = lines.filter_map(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    numbers.sum()
}

fn used() -> Use {
    let count = |folder: &str| fs::read_dir(folder).unwrap().count();
    let mut gpu = 0;
    for file in fs::read_dir("/proc/self/fdinfo").unwrap() {
        let info = fs::read_to_string(file.unwrap().path()).unwrap_or_default();
        gpu += sum(&info, "drm-memory-vram:") + sum(&info, "drm-memory-gtt:");
    }
    Use {
        threads: count("/proc/self/task"),
        files: count("/proc/self/fd"),
        memory: sum(
            &fs::read_to_string("/proc/self/smaps_rollup").unwrap(),
            "Pss:",
        ),
        gpu,
    }
}

/// Starts it, draws a picture twice and ends it. Returns what it used meanwhile.
fn draw_once() -> Option<Use> {
    let open = GpuPainter::open().map_err(|why| eprintln!("not tested: {why}"));
    let mut painter = open.ok()?;
    let whole = PixelRect {
        left: 0,
        top: 0,
        right: SIZE.0 as i32,
        bottom: SIZE.1 as i32,
    };
    let page = BoxShape {
        rect: whole,
        radius: 0.0,
        background: Color::rgb(24, 26, 34),
        border: 0,
        border_color: Color::TRANSPARENT,
    };
    let bytes = [200, 100, 50, 255].repeat(400 * 400);
    let picture = Shape::Image {
        rect: PixelRect {
            left: 100,
            top: 100,
            right: 500,
            bottom: 500,
        },
        raster: raster((400, 400), bytes).ok(),
        tint: None,
    };
    let commands = [Shape::Box(page), picture].map(|shape| Command::new(shape, whole));
    let areas = Areas::whole(SIZE.0, SIZE.1);
    let frame = Frame {
        width: SIZE.0,
        height: SIZE.1,
        margin: Margin::default(),
        radius: 0.0,
        time: Duration::ZERO,
        commands: &commands,
        changed: &areas,
    };
    let mut pixels = vec![0; SIZE.0 as usize * SIZE.1 as usize * 4];
    for _ in 0..2 {
        painter
            .paint(&frame, &areas, PixelOrder::Rgba, &mut pixels)
            .unwrap();
    }
    let middle = (300 * SIZE.0 as usize + 300) * 4;
    assert_eq!(pixels[middle..middle + 4], [200, 100, 50, 255]);
    Some(used())
}

#[test]
fn many_openings_leave_nothing_behind_that_grows() {
    let count = std::env::var("WADI_UI_OPENINGS").ok();
    let count = count.map_or(12, |count| count.parse().expect("a number"));
    let never = used();
    // The first ones fill the caches of the driver.
    let Some(first_open) = draw_once() else {
        return;
    };
    for _ in 0..3 {
        draw_once();
    }
    let first = used();
    let mut last_open = first_open;
    for _ in 0..count {
        last_open = draw_once().unwrap();
    }
    let last = used();
    println!("before: {never:?}\nopen: {first_open:?}, later {last_open:?}");
    println!("closed: {first:?}, after {count} more {last:?}");
    assert_eq!((last.threads, last.files), (first.threads, first.files));
    assert_eq!(last_open.threads, first_open.threads);
    assert_eq!(last_open.files, first_open.files);
    assert_eq!(last.gpu, 0);
    assert!(last_open.gpu <= first_open.gpu + 1024);
    // Less than 20 KiB each, and that is mostly the memory that the allocator does not give back.
    let limit = first.memory + 2048 + 20 * count;
    assert!(last.memory <= limit, "{} KiB, not {limit}", last.memory);
}
