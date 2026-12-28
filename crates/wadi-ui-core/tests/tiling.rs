//! Boxes that fill a view without space between them must cover each pixel exactly once.

#![allow(missing_docs)]

#[path = "../../../tests/support/random.rs"]
mod random;

use std::time::Duration;

use random::Random;
use wadi_ui_core::{
    BoxStyle, Color, Command, Direction, ElementId, PixelRect, Tree, View, Viewport,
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
    for Command::Box(shape) in commands {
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

#[test]
fn neighbours_meet_without_gaps_or_overlaps() {
    // `WADI_UI_SEEDS` runs more of them.
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(400, |seeds| seeds.parse().unwrap());
    let mut wrong = Vec::new();
    for seed in 0..seeds {
        let mut random = Random(seed);
        let (width, height) = (150 + random.below(90), 150 + random.below(90));
        let scale = random.pick(&[1.0, 1.25, 1.5, 1.6, 1.75, 2.0]);
        let viewport = Viewport::new(width as u32, height as u32, scale).unwrap();
        let mut view = View::new(viewport);
        let tree = view.tree_mut();
        split(tree, tree.root(), &mut random, 2);
        let frame = view.frame(Duration::ZERO).unwrap();
        let covered = coverage(frame.width, frame.height, frame.commands);
        if covered.iter().any(|times| *times != 1) {
            wrong.push(seed);
        }
    }
    let count = wrong.len();
    wrong.truncate(10);
    assert_eq!(count, 0, "of {seeds} seeds, starting with {wrong:?}");
}
