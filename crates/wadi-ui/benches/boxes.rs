//! Time and memory of trees with 100 and 2000 boxes.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench boxes
//! ```
//!
//! Each size runs in a process of its own, so memory is not mixed up. Laptops have fast and
//! slow cores, so keep it on one of them.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;

use std::process::Command;
use std::time::{Duration, Instant};

use allocations::{allocations, live_bytes};
use wadi_ui_core::{
    Areas, BoxStyle, Color, Direction, ElementId, Fonts, Insets, Length, Runtime, View, Viewport,
};
use wadi_ui_render::{Painter, PixelOrder};

const RUNS: usize = 300;
const COLUMNS: usize = 10;
/// The processor needs a moment to reach its full speed.
const WARM_UP: Duration = Duration::from_millis(700);

fn main() {
    // `cargo bench` adds arguments of its own.
    if let Some(count) = std::env::args().find_map(|a| a.strip_prefix("boxes=")?.parse().ok()) {
        measure(count);
        return;
    }
    let program = std::env::current_exe().expect("this program has a path");
    for count in [100, 2000] {
        let status = Command::new(&program)
            .arg(format!("boxes={count}"))
            .status();
        assert!(status.is_ok_and(|status| status.success()));
    }
}

fn style(red: u8) -> BoxStyle {
    BoxStyle {
        grow: 1.0,
        height: Length::Px(2.0),
        border: 1.0,
        border_color: Color::rgb(40, 40, 40),
        radius: 4.0,
        background: Color::rgb(red, 120, 200),
        ..BoxStyle::default()
    }
}

/// A column of rows. Rows count too, so there are `count` elements besides the root.
fn build(view: &mut View, count: usize) -> Vec<ElementId> {
    let tree = view.tree_mut();
    let column = BoxStyle {
        direction: Direction::Column,
        padding: Insets::all(4.0),
        gap: 1.0,
        background: Color::rgb(28, 29, 36),
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), column).unwrap();
    let row = BoxStyle {
        grow: 1.0,
        gap: 2.0,
        ..BoxStyle::default()
    };
    let mut boxes = Vec::with_capacity(count);
    while tree.len() <= count {
        let row = tree.add(tree.root(), row).unwrap();
        for _ in 0..COLUMNS.min(count + 1 - tree.len()) {
            boxes.push(tree.add(row, style(0)).unwrap());
        }
    }
    boxes
}

fn measure(count: usize) {
    let viewport = Viewport::new(900, 562, 1.6).unwrap();
    let (width, height) = viewport.physical_size();
    let mut buffer = vec![0; width as usize * height as usize * 4];
    let whole = Areas::whole(width, height);
    let mut fonts = Fonts::without_system();
    println!("{count} boxes in {width}x{height} pixels");

    let start = Instant::now();
    while start.elapsed() < WARM_UP {
        build(&mut View::new(viewport, &Runtime::new()), count);
    }
    let mut created = Vec::new();
    let mut first = Vec::new();
    for _ in 0..RUNS {
        let mut view = View::new(viewport, &Runtime::new());
        let start = Instant::now();
        build(&mut view, count);
        created.push(start.elapsed());
        let start = Instant::now();
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        first.push(start.elapsed());
    }
    show("create", created);
    show("first layout and commands", first);

    let before = live_bytes();
    let mut view = View::new(viewport, &Runtime::new());
    let boxes = build(&mut view, count);
    view.frame(Duration::ZERO, &mut fonts);
    // The returned list of handles belongs to the application.
    let handles = size_of_val(&boxes[..]) as i64;
    let tree_bytes = live_bytes() - before - handles;
    let mut painter = Painter::new();
    let changed = boxes[boxes.len() / 2];

    let mut colour = Vec::new();
    let mut paint = Vec::new();
    let before = live_bytes();
    let mut paint_change = Vec::new();
    let mut paint_allocations = 0;
    for run in 0..RUNS {
        let start = Instant::now();
        let tree = view.tree_mut();
        tree.set_style(changed, style(1 + (run % 2) as u8)).unwrap();
        let frame = view.frame(Duration::ZERO, &mut fonts).unwrap();
        colour.push(start.elapsed());
        let asked = allocations();
        let start = Instant::now();
        painter
            .paint(&frame, &whole, PixelOrder::Rgba, &mut buffer)
            .unwrap();
        paint.push(start.elapsed());
        paint_allocations = allocations() - asked;
        let start = Instant::now();
        painter
            .paint(&frame, frame.changed, PixelOrder::Rgba, &mut buffer)
            .unwrap();
        paint_change.push(start.elapsed());
    }
    let painter_bytes = live_bytes() - before;
    let mut size = Vec::new();
    for run in 0..RUNS {
        let wide = BoxStyle {
            width: Length::Px(20.0 + (run % 2) as f32),
            ..style(1)
        };
        let start = Instant::now();
        view.tree_mut().set_style(changed, wide).unwrap();
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        size.push(start.elapsed());
    }
    show("one colour, commands", colour);
    show("one size, layout and commands", size);
    show("paint everything", paint);
    show("paint what changed", paint_change);
    println!("  allocations to paint once      {paint_allocations:>8}");
    let elements = view.tree().len();
    println!("  tree, KiB                      {:>8.1}", kib(tree_bytes));
    let each = tree_bytes / elements as i64;
    println!("  tree, bytes for each element   {each:>8}");
    println!(
        "  painter, KiB                   {:>8.1}",
        kib(painter_bytes)
    );
    println!(
        "  buffer, KiB                    {:>8.1}",
        kib(buffer.len() as i64)
    );
    let memory = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    for (name, keys) in [
        ("process PSS, MiB", &["Pss:"][..]),
        (
            "process private, MiB",
            &["Private_Clean:", "Private_Dirty:"],
        ),
    ] {
        let lines = memory
            .lines()
            .filter(|l| keys.iter().any(|k| l.starts_with(k)));
        let sizes = lines.filter_map(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok());
        println!("  {name:<30} {:>8.1}", sizes.sum::<f64>() / 1024.0);
    }
}

fn kib(bytes: i64) -> f64 {
    bytes as f64 / 1024.0
}

fn show(what: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |percent: usize| times[(times.len() - 1) * percent / 100].as_secs_f64() * 1e6;
    let (low, middle, high) = (at(10), at(50), at(90));
    println!("  {what:<30} {middle:>8.1} us   {low:.1} to {high:.1}");
}
