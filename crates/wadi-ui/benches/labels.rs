//! Time and memory of 1, 100 and 2000 labels, with the fonts of the system.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench labels
//! ```
//!
//! Each number of labels runs in a process of its own, so the start is measured each time.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;

use std::process::Command;
use std::time::{Duration, Instant};

use allocations::{allocations, live_bytes};
use wadi_ui_core::{
    Areas, BoxStyle, Color, Direction, ElementId, Fonts, Insets, Length, Runtime, TextStyle, View,
    Viewport,
};
use wadi_ui_render::{Painter, PixelOrder};

const RUNS: usize = 300;
/// So many fit next to each other. One more, and the text of a whole row wraps.
const COLUMNS: usize = 7;
const SHORT: [&str; 2] = ["New note", "Old note"];
const MIXED: [&str; 2] = ["مرحبا 你好 😀 notes", "مرحبا 你好 😀 today"];

fn main() {
    // `cargo bench` adds arguments of its own.
    if let Some(count) = std::env::args().find_map(|a| a.strip_prefix("labels=")?.parse().ok()) {
        measure(count);
        return;
    }
    let program = std::env::current_exe().expect("this program has a path");
    for count in [1, 100, 2000] {
        let status = Command::new(&program)
            .arg(format!("labels={count}"))
            .status();
        assert!(status.is_ok_and(|status| status.success()));
    }
}

/// Every fourth label is in three scripts. The sizes are those of an ordinary interface.
fn build(view: &mut View, count: usize) -> Vec<ElementId> {
    let tree = view.tree_mut();
    let column = BoxStyle {
        direction: Direction::Column,
        padding: Insets::all(4.0),
        background: Color::rgb(28, 29, 36),
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), column).unwrap();
    // Rows overlap if there are many, so that every label is inside of the picture.
    let row = BoxStyle {
        height: Length::Px(530.0 / count.div_ceil(COLUMNS) as f32),
        ..BoxStyle::default()
    };
    let mut labels = Vec::with_capacity(count);
    while labels.len() < count {
        let row = tree.add(tree.root(), row).unwrap();
        for _ in 0..COLUMNS.min(count - labels.len()) {
            let index = labels.len();
            let text = match index % 4 {
                3 => format!("مرحبا {index} 你好"),
                _ => format!("Item number {index}"),
            };
            let style = TextStyle {
                size: [12.0, 14.0, 14.0, 18.0][index % 4],
                color: Color::rgb(240, 240, 244),
                ..TextStyle::default()
            };
            labels.push(tree.add_label(row, &text, style).unwrap());
        }
    }
    labels
}

fn measure(count: usize) {
    let viewport = Viewport::new(900, 562, 1.6).unwrap();
    let (width, height) = viewport.physical_size();
    let mut buffer = vec![0; width as usize * height as usize * 4];
    let whole = Areas::whole(width, height);
    println!("{count} labels in {width}x{height} pixels");

    let start = Instant::now();
    let mut fonts = Fonts::with_system();
    once("open the fonts", start);
    let mut view = View::new(viewport, &Runtime::new());
    let root = view.tree().root();
    let start = Instant::now();
    assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
    once("a frame without text", start);
    let style = TextStyle::default();
    let start = Instant::now();
    let label = view.tree_mut().add_label(root, SHORT[0], style).unwrap();
    assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
    once("first label", start);
    let start = Instant::now();
    view.tree_mut().set_text(label, MIXED[0]).unwrap();
    assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
    once("first label in four scripts", start);
    for (name, texts) in [("short text", SHORT), ("mixed text", MIXED)] {
        // The first runs bring the processor to its full speed.
        let mut times = Vec::new();
        for run in 0..RUNS * 10 {
            let start = Instant::now();
            view.tree_mut().set_text(label, texts[run % 2]).unwrap();
            view.frame(Duration::ZERO, &mut fonts);
            times.push(start.elapsed());
        }
        show(name, times.split_off(RUNS * 5));
    }
    drop(view);

    let before = live_bytes();
    let mut view = View::new(viewport, &Runtime::new());
    let start = Instant::now();
    let labels = build(&mut view, count);
    assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
    once("create, shape and place all", start);
    let handles = size_of_val(&labels[..]) as i64;
    let tree_bytes = live_bytes() - before - handles;

    let mut painter = Painter::new();
    let before = live_bytes();
    let changed = labels[labels.len() / 2];
    let (mut change, mut paint) = (Vec::new(), Vec::new());
    let mut paint_change = Vec::new();
    let mut paint_allocations = 0;
    for run in 0..RUNS {
        let start = Instant::now();
        view.tree_mut().set_text(changed, SHORT[run % 2]).unwrap();
        let frame = view.frame(Duration::ZERO, &mut fonts).unwrap();
        change.push(start.elapsed());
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
    let first = paint[0].as_secs_f64() * 1e6;
    println!("  {:<30} {first:>8.1} us", "paint all for the first time");
    show("one text, commands", change);
    let mut wrapped = Vec::new();
    for run in 0..RUNS {
        // The wide label takes room from its row, whose other labels then wrap differently.
        let text = [
            "New note",
            "A long note that fills nearly the whole row, and then even more of it, so that no other label keeps its width",
        ][run % 2];
        let start = Instant::now();
        view.tree_mut().set_text(changed, text).unwrap();
        view.frame(Duration::ZERO, &mut fonts);
        wrapped.push(start.elapsed());
    }
    show("one text, row wraps", wrapped);
    show("paint everything", paint);
    show("paint what changed", paint_change);
    println!("  allocations to paint once      {paint_allocations:>8}");
    let each = tree_bytes / labels.len() as i64;
    println!("  tree, bytes for each label     {each:>8}");
    let painter_bytes = (live_bytes() - before) as f64 / 1024.0;
    println!("  painter, KiB                   {painter_bytes:>8.1}");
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

fn once(what: &str, start: Instant) {
    let time = start.elapsed().as_secs_f64() * 1e6;
    println!("  {what:<30} {time:>8.1} us");
}

fn show(what: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |percent: usize| times[(times.len() - 1) * percent / 100].as_secs_f64() * 1e6;
    let (low, middle, high) = (at(10), at(50), at(90));
    println!("  {what:<30} {middle:>8.1} us   {low:.1} to {high:.1}");
}
