//! Boxes that fill a view without space between them must cover each pixel exactly once.

#![allow(missing_docs)]

#[path = "../../../tests/support/random.rs"]
mod random;

use std::time::Duration;

use random::Random;
use wadi_ui_core::{
    BoxStyle, Color, Command, Direction, ElementId, Fonts, Insets, Justify, Length, PixelRect,
    Runtime, Shape, Tree, View, Viewport,
};

const COLOR: Color = Color::rgb(255, 0, 0);

/// Splits an element at random into parts that share its whole space.
fn split(tree: &mut Tree, element: ElementId, random: &mut Random, levels: usize) {
    let parts = random.below(4) + 1;
    for _ in 0..parts {
        let direction = random.pick(&[Direction::Row, Direction::Column]);
        let grow = random.pick(&[1.0, 1.0, 1.0, 1.7, 2.3]);
        let leaf = levels == 0 || random.below(3) == 0;
        let style = BoxStyle {
            direction,
            grow,
            border: random.pick(&[0.0, 0.0, 1.0]),
            border_color: COLOR,
            // Only what has no children is filled, so the inside of all others stays open.
            background: if leaf { COLOR } else { Color::TRANSPARENT },
            ..BoxStyle::default()
        };
        let part = tree.add(element, style).unwrap();
        if !leaf {
            split(tree, part, random, levels - 1);
        }
    }
}

/// How often each pixel is covered. Everything has to stay inside of the view.
fn rect(command: &Command) -> Option<PixelRect> {
    match &command.shape {
        Shape::Box(shape) => Some(shape.rect),
        _ => None,
    }
}

fn coverage(width: u32, height: u32, commands: &[Command]) -> Vec<u8> {
    let mut covered = vec![0; (width * height) as usize];
    let mut add = |rect: PixelRect, by: i8| {
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                let at = y as usize * width as usize + x as usize;
                covered[at] = u8::wrapping_add_signed(covered[at], by);
            }
        }
    };
    for command in commands {
        let Shape::Box(shape) = &command.shape else {
            continue;
        };
        let rect = shape.rect;
        assert!(rect.left >= 0 && rect.right <= width as i32);
        assert!(rect.top >= 0 && rect.bottom <= height as i32);
        add(rect, 1);
        if shape.background.a == 0 {
            let inside = PixelRect {
                left: rect.left + shape.border,
                top: rect.top + shape.border,
                right: rect.right - shape.border,
                bottom: rect.bottom - shape.border,
            };
            add(inside, -1);
        }
    }
    covered
}

/// `WADI_UI_SEEDS` runs more of them.
fn seeds(usual: u64) -> u64 {
    std::env::var("WADI_UI_SEEDS").map_or(usual, |seeds| seeds.parse().unwrap())
}

#[test]
fn neighbours_meet_without_gaps_or_overlaps() {
    let seeds = seeds(400);
    let mut wrong = Vec::new();
    for seed in 0..seeds {
        let mut random = Random(seed);
        let (width, height) = (150 + random.below(90), 150 + random.below(90));
        let scale = random.pick(&[1.0, 1.25, 1.5, 1.6, 1.75, 2.0]);
        let viewport = Viewport::new(width as u32, height as u32, scale).unwrap();
        let mut view = View::new(viewport, &Runtime::new());
        let tree = view.tree_mut();
        split(tree, tree.root(), &mut random, 2);
        let frame = view
            .frame(Duration::ZERO, &mut Fonts::without_system())
            .unwrap();
        let covered = coverage(frame.width, frame.height, frame.commands);
        if covered.iter().any(|times| *times != 1) {
            wrong.push(seed);
        }
    }
    let count = wrong.len();
    wrong.truncate(10);
    assert_eq!(count, 0, "of {seeds} seeds, starting with {wrong:?}");
}

/// Boxes of a fixed size that touch each other. Returns the two pixels of every shared edge.
fn shared_edges(seed: u64, justify: Justify) -> Vec<(i32, i32)> {
    let mut random = Random(seed);
    let direction = random.pick(&[Direction::Row, Direction::Column]);
    let scale = random.pick(&[1.0, 1.25, 1.5, 1.6, 1.75, 2.0]);
    let side = 300 + random.below(200) as u32;
    let mut view = View::new(Viewport::new(side, side, scale).unwrap(), &Runtime::new());
    let tree = view.tree_mut();
    let row = BoxStyle {
        direction,
        justify,
        padding: Insets::all(random.pick(&[0.0, 3.0, 5.5, 7.3])),
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), row).unwrap();
    for _ in 0..random.below(6) + 2 {
        let length = Length::Px(random.pick(&[13.0, 12.5, 20.0, 33.3, 7.7, 9.1]));
        let style = BoxStyle {
            width: length,
            height: length,
            background: COLOR,
            ..BoxStyle::default()
        };
        tree.add(tree.root(), style).unwrap();
    }
    let commands = view
        .frame(Duration::ZERO, &mut Fonts::without_system())
        .unwrap()
        .commands;
    let rects: Vec<PixelRect> = commands.iter().filter_map(rect).collect();
    let pairs = rects.windows(2).map(|pair| match direction {
        Direction::Row => (pair[0].right, pair[1].left),
        Direction::Column => (pair[0].bottom, pair[1].top),
    });
    pairs.collect()
}

#[test]
fn neighbours_meet_wherever_they_are_placed() {
    // These failed for `Center` or `End` when only the edges of the parent were shared. It is
    // rare, about one edge in 50,000, so the usual number of seeds would not find it.
    let known = [10_645, 19_271, 23_491, 172_622, 271_629];
    for justify in [Justify::Start, Justify::Center, Justify::End] {
        let differ = |seed: &u64| shared_edges(*seed, justify).iter().any(|(a, b)| a != b);
        let wrong: Vec<u64> = known
            .into_iter()
            .chain(0..seeds(500))
            .filter(differ)
            .collect();
        let first = &wrong[..wrong.len().min(20)];
        assert!(
            wrong.is_empty(),
            "{justify:?}: {} seeds, {first:?}",
            wrong.len()
        );
    }
}
