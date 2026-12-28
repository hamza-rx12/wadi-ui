//! Time and memory of bindings, among 100 and 2000 labels. Nothing here shapes or paints.
//!
//! ```sh
//! taskset -c 0 cargo bench --bench state
//! ```

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;

use std::hint::black_box;
use std::time::Instant;

use allocations::{allocations, live_bytes};
use wadi_ui_core::{
    BoxStyle, Color, ElementId, Property, Runtime, Signal, TextStyle, Tree, View, Viewport,
};

/// Each time is the median of so many batches.
const BATCHES: usize = 400;
const PER_BATCH: usize = 200;

fn main() {
    for count in [100, 2000] {
        println!("{count} labels");
        measure(count);
    }
}

fn view(runtime: &Runtime) -> View {
    View::new(Viewport::new(900, 562, 1.6).unwrap(), runtime)
}

fn labels(tree: &mut Tree, count: usize) -> Vec<ElementId> {
    let root = tree.root();
    let label = |_| tree.add_label(root, "", TextStyle::default()).unwrap();
    (0..count).map(label).collect()
}

fn measure(count: usize) {
    let runtime = Runtime::new();
    let mut view = view(&runtime);
    let tree = view.tree_mut();

    let direct = labels(tree, count);
    time("direct handle, a text", |round| {
        let label = direct[round * 7 % count];
        tree.set_text(label, &format!("item {round}")).unwrap();
    });
    time("direct handle, a colour", |round| {
        let color = Color::rgb(round as u8, 0, 0);
        let label = direct[round * 7 % count];
        tree.set(label, Property::Background, color).unwrap();
    });

    // The same labels, each with a signal and a binding of its own.
    let signals: Vec<Signal<usize>> = (0..count).map(|_| runtime.signal(0)).collect();
    let before = live_bytes();
    for (label, signal) in direct.iter().zip(&signals) {
        let text = signal.map(|n| format!("item {n}"));
        tree.bind(*label, Property::Text, text).unwrap();
    }
    let texts: i64 = direct
        .iter()
        .map(|l| tree.text(*l).unwrap().len() as i64)
        .sum();
    let bytes = (live_bytes() - before - texts) / count as i64;
    println!("  bytes for each binding         {bytes:>8}");
    time("one signal, a text", |round| {
        signals[round * 7 % count].set(round);
        tree.update();
    });
    let before = live_bytes();
    let more: Vec<Signal<usize>> = (0..count).map(|_| runtime.signal(0)).collect();
    let bytes = (live_bytes() - before) / count as i64 - 8;
    println!("  bytes for each signal          {bytes:>8}");
    for (label, signal) in direct.iter().zip(&more) {
        let color = signal.map(|n| Color::rgb(*n as u8, 0, 0));
        tree.bind(*label, Property::Background, color).unwrap();
    }
    let before = allocations();
    more[0].set(1);
    tree.update();
    println!(
        "  allocations for one colour     {:>8}",
        allocations() - before
    );
    time("one signal, a colour", |round| {
        more[round * 7 % count].set(round);
        tree.update();
    });
    let first = runtime.signal(0);
    let last = runtime.derived(first.map(|n| n * 2));
    let end = runtime.derived(last.map(|n| Color::rgb(*n as u8, 0, 0)));
    tree.bind(direct[0], Property::BorderColor, end.map(|color| *color))
        .unwrap();
    time("through 2 derived values", |round| {
        first.set(round);
        tree.update();
    });
    time("a signal that nobody reads", |round| {
        black_box(runtime.signal(round)).set(1);
        tree.update();
    });
    time("nothing to do", |_| tree.update());

    let shared = runtime.signal(0);
    for label in &direct {
        tree.bind(*label, Property::Gap, shared.map(|n| *n as f32))
            .unwrap();
    }
    let start = Instant::now();
    for round in 1..=100 {
        shared.set(round);
        tree.update();
    }
    let each = start.elapsed().as_secs_f64() * 1e6 / 100.0;
    println!("  one signal for all {:>20.1} us", each);

    let items = runtime.signal((0..count).collect::<Vec<_>>());
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let start = Instant::now();
    tree.bind_list(
        list,
        items.map(Vec::clone),
        |item| *item,
        |tree, row, item| {
            let label = tree.add_label(row, "", TextStyle::default())?;
            tree.bind(
                label,
                Property::Text,
                item.map(|item| format!("item {item}")),
            )
        },
    )
    .unwrap();
    let time = start.elapsed().as_secs_f64() * 1e6;
    println!("  build a list {time:>26.1} us");
    let mut times = Vec::new();
    for _ in 0..200 {
        let start = Instant::now();
        items.update(|items| items.rotate_left(1));
        tree.update();
        times.push(start.elapsed().as_secs_f64() * 1e6);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "  move one row of the list {:>14.1} us",
        times[times.len() / 2]
    );
}

fn time(what: &str, mut run: impl FnMut(usize)) {
    let mut round = 0;
    let mut times: Vec<f64> = (0..BATCHES)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..PER_BATCH {
                round += 1;
                run(round);
            }
            start.elapsed().as_secs_f64() * 1e6 / PER_BATCH as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let at = |percent: usize| times[(times.len() - 1) * percent / 100];
    let (low, middle, high) = (at(10), at(50), at(90));
    println!("  {what:<30} {middle:>8.3} us   {low:.3} to {high:.3}");
}
