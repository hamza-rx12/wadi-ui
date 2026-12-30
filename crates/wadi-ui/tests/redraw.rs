//! How much work a change costs. Counters decide, because times vary.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::time::Duration;

use wadi_ui::{
    App, BoxStyle, Color, Counters, Direction, ElementId, Headless, Insets, Length, TextStyle,
    Tree, Viewport,
};

const PAPER: Color = Color::rgb(244, 241, 234);
const RED: Color = Color::rgb(214, 74, 58);
const BLUE: Color = Color::rgb(58, 110, 214);

fn window(width: u32, height: u32) -> Headless {
    let app = App::without_system_fonts();
    for file in fonts::FONTS {
        app.add_font(file.to_vec()).unwrap();
    }
    let mut ui = Headless::new(&app, Viewport::new(width, height, 1.0).unwrap());
    let page = BoxStyle {
        direction: Direction::Column,
        background: PAPER,
        ..BoxStyle::default()
    };
    let tree = ui.tree_mut();
    tree.set_style(tree.root(), page).unwrap();
    ui
}

fn px(width: f32, height: f32, background: Color) -> BoxStyle {
    BoxStyle {
        width: Length::Px(width),
        height: Length::Px(height),
        shrink: 0.0,
        background,
        ..BoxStyle::default()
    }
}

/// Makes one change and returns the work for it.
fn work(ui: &mut Headless, change: impl FnOnce(&mut Tree)) -> Counters {
    let before = ui.counters();
    change(ui.tree_mut());
    ui.draw().unwrap();
    let after = ui.counters();
    Counters {
        layouts: after.layouts - before.layouts,
        placed: after.placed - before.placed,
        frames: after.frames - before.frames,
        gpu_frames: 0,
        painted_pixels: after.painted_pixels - before.painted_pixels,
        shaped: after.shaped - before.shaped,
        bindings: after.bindings - before.bindings,
        marked: after.marked - before.marked,
    }
}

/// 50 rows with a label each, in a list of a fixed size.
fn rows(tree: &mut Tree) -> Vec<ElementId> {
    let list = tree.add(tree.root(), px(400.0, 1100.0, PAPER)).unwrap();
    let column = BoxStyle {
        direction: Direction::Column,
        ..*tree.style(list).unwrap()
    };
    tree.set_style(list, column).unwrap();
    let row = |number| {
        let style = BoxStyle {
            padding: Insets::all(2.0),
            ..px(400.0, 22.0, Color::TRANSPARENT)
        };
        let row = tree.add(list, style).unwrap();
        let text = format!("Note {number}");
        tree.add_label(row, &text, TextStyle::default()).unwrap()
    };
    (10..60).map(row).collect()
}

#[test]
fn one_changed_label_costs_no_more_than_itself() {
    let mut ui = window(800, 1200);
    let labels = rows(ui.tree_mut());
    ui.draw().unwrap();
    assert_eq!(ui.tree().len(), 102);

    let changed = work(&mut ui, |tree| {
        tree.set_text(labels[20], "Note 77").unwrap();
    });
    assert_eq!((changed.frames, changed.shaped), (1, 1));
    // The row has a fixed size, so nothing outside of it is laid out: the row, and its label.
    assert!(changed.placed <= 4, "{changed:?}");
    // The text is about 45 pixels wide and 12 high.
    assert!(changed.painted_pixels < 70 * 20, "{changed:?}");

    // A colour does not even need a layout.
    let changed = work(&mut ui, |tree| {
        let red = TextStyle {
            color: RED,
            ..TextStyle::default()
        };
        tree.set_text_style(labels[20], red).unwrap();
    });
    assert_eq!((changed.layouts, changed.placed, changed.shaped), (0, 0, 0));
    assert!(changed.painted_pixels < 70 * 20, "{changed:?}");
}

#[test]
fn only_what_can_change_its_size_is_laid_out() {
    let mut ui = window(800, 1200);
    let labels = rows(ui.tree_mut());
    ui.draw().unwrap();
    let row = ui.tree().parent(labels[20]).unwrap().unwrap();
    let list = ui.tree().parent(row).unwrap().unwrap();

    // A row of another height moves those after it, but their size and content stay.
    let taller = work(&mut ui, |tree| {
        tree.set_style(row, px(400.0, 30.0, PAPER)).unwrap();
    });
    assert_eq!(taller.shaped, 0);
    assert!(taller.placed <= 10, "{taller:?}");
    // The upper 20 rows are not drawn again, and neither is what is beside the list.
    assert!(taller.painted_pixels < 400 * 700, "{taller:?}");

    // Everything that changes before a frame costs one layout.
    let many = work(&mut ui, |tree| {
        for label in &labels {
            tree.set_text(*label, "Another").unwrap();
        }
        tree.remove(row).unwrap();
        tree.move_to(labels[3], list, 0).unwrap();
    });
    assert_eq!((many.layouts, many.frames, many.shaped), (1, 1, 49));
}

#[test]
fn what_moves_or_goes_away_leaves_nothing_behind() {
    let mut ui = window(300, 300);
    let tree = ui.tree_mut();
    let box_of = |tree: &mut Tree, color| tree.add(tree.root(), px(20.0, 20.0, color)).unwrap();
    let red = box_of(tree, RED);
    let space = tree.add(tree.root(), px(1.0, 200.0, PAPER)).unwrap();
    let blue = box_of(tree, BLUE);
    ui.draw().unwrap();
    let pixel = |ui: &Headless, y| {
        let [r, g, b, _] = ui.picture().pixel(5, y).unwrap();
        Color::rgb(r, g, b)
    };
    assert_eq!([5, 225].map(|y| pixel(&ui, y)), [RED, BLUE]);

    // Both places of both boxes, and nothing between them.
    let swapped = work(&mut ui, |tree| {
        tree.move_to(blue, tree.root(), 0).unwrap();
        tree.move_to(red, tree.root(), 2).unwrap();
    });
    assert_eq!([5, 225].map(|y| pixel(&ui, y)), [BLUE, RED]);
    assert!(swapped.painted_pixels <= 2 * 400 + 200, "{swapped:?}");

    let removed = work(&mut ui, |tree| tree.remove(red).unwrap());
    assert_eq!([5, 225].map(|y| pixel(&ui, y)), [BLUE, PAPER]);
    assert_eq!(removed.painted_pixels, 400);

    let moved = work(&mut ui, |tree| {
        tree.set_style(space, px(1.0, 0.0, PAPER)).unwrap();
    });
    // The space itself had the colour of the page, but nobody compares colours.
    assert_eq!(moved.painted_pixels, 200);
}

#[test]
fn an_order_that_changes_is_drawn() {
    let mut ui = window(100, 100);
    let tree = ui.tree_mut();
    let stack = tree.add(tree.root(), px(20.0, 20.0, PAPER)).unwrap();
    // The second one is moved back over the first by a parent that is too small for both.
    let boxes = [RED, BLUE].map(|color| tree.add(stack, px(20.0, 20.0, color)).unwrap());
    ui.draw().unwrap();
    let changed = work(&mut ui, |tree| tree.move_to(boxes[1], stack, 0).unwrap());
    assert_eq!(changed.painted_pixels, 2 * 400);
    let [r, g, b, _] = ui.picture().pixel(5, 5).unwrap();
    assert_eq!(Color::rgb(r, g, b), BLUE);
}

#[test]
fn what_joins_a_group_fades_with_it() {
    let mut ui = window(100, 100);
    let tree = ui.tree_mut();
    let row = tree.add(tree.root(), px(100.0, 20.0, PAPER)).unwrap();
    let group = BoxStyle {
        opacity: 0.5,
        ..px(20.0, 20.0, Color::TRANSPARENT)
    };
    let group = tree.add(row, group).unwrap();
    tree.add(group, px(20.0, 20.0, RED)).unwrap();
    let blue = tree.add(row, px(20.0, 20.0, BLUE)).unwrap();
    ui.draw().unwrap();
    assert_eq!(ui.picture().pixel(30, 5), Some([58, 110, 214, 255]));

    // It reaches over the edge of the group, and so keeps its place, size and colour.
    let joined = work(&mut ui, |tree| tree.move_to(blue, group, 1).unwrap());
    assert_eq!(joined.frames, 1);
    assert_eq!(ui.picture().pixel(30, 5), Some([151, 175, 224, 255]));
    let left = work(&mut ui, |tree| tree.move_to(blue, row, 1).unwrap());
    assert_eq!(left.frames, 1);
    assert_eq!(ui.picture().pixel(30, 5), Some([58, 110, 214, 255]));
}

#[test]
fn what_cannot_be_seen_makes_no_frame() {
    let mut ui = window(100, 100);
    let tree = ui.tree_mut();
    let clip = BoxStyle {
        clip: true,
        ..px(50.0, 20.0, PAPER)
    };
    let clip = tree.add(tree.root(), clip).unwrap();
    tree.add(clip, px(50.0, 20.0, RED)).unwrap();
    let outside = tree.add(clip, px(30.0, 20.0, RED)).unwrap();
    let hidden = BoxStyle {
        opacity: 0.0,
        ..px(50.0, 20.0, RED)
    };
    let hidden = tree.add(tree.root(), hidden).unwrap();
    let inside = tree.add(hidden, px(30.0, 20.0, RED)).unwrap();
    ui.draw().unwrap();
    for element in [outside, inside] {
        let changed = work(&mut ui, |tree| {
            tree.set_style(element, px(30.0, 20.0, BLUE)).unwrap();
        });
        assert_eq!((changed.frames, changed.painted_pixels), (0, 0));
    }

    // Both show up as soon as they can be seen.
    let changed = work(&mut ui, |tree| {
        let shown = BoxStyle {
            opacity: 0.5,
            ..*tree.style(hidden).unwrap()
        };
        tree.set_style(hidden, shown).unwrap();
        let shown = BoxStyle {
            clip: false,
            ..*tree.style(clip).unwrap()
        };
        tree.set_style(clip, shown).unwrap();
    });
    assert_eq!(changed.frames, 1);
    assert_eq!(ui.picture().pixel(60, 5), Some([58, 110, 214, 255]));
    // Half of blue, over the page and not over the red of the group.
    assert_eq!(ui.picture().pixel(5, 25), Some([151, 175, 224, 255]));
}

#[test]
fn changes_can_be_shown_for_a_moment() {
    let mut ui = window(200, 200);
    let tree = ui.tree_mut();
    let element = tree.add(tree.root(), px(20.0, 20.0, RED)).unwrap();
    ui.draw().unwrap();
    assert_eq!(ui.next_frame(), None);

    ui.show_changes(true);
    assert_eq!(ui.draw(), Ok(false), "nothing changed yet");
    ui.advance(Duration::from_secs(1));
    ui.tree_mut()
        .set_style(element, px(20.0, 20.0, BLUE))
        .unwrap();
    assert_eq!(ui.draw(), Ok(true));
    let blue = Some([58, 110, 214, 255]);
    let paper = Some([244, 241, 234, 255]);
    assert_ne!(ui.picture().pixel(5, 5), blue);
    assert_eq!(ui.picture().pixel(20, 5), paper);

    // It ends by itself, and the interface sleeps again.
    let end = ui.next_frame().unwrap();
    assert_eq!(end, Duration::from_millis(1300));
    assert_eq!(ui.draw(), Ok(false));
    ui.advance(end - ui.now());
    let before = ui.counters().painted_pixels;
    assert_eq!(ui.draw(), Ok(true));
    assert_eq!(ui.counters().painted_pixels - before, 400);
    assert_eq!(ui.picture().pixel(5, 5), blue);
    assert_eq!((ui.next_frame(), ui.draw()), (None, Ok(false)));

    // Switched off in the middle, it ends with the next frame.
    ui.tree_mut()
        .set_style(element, px(20.0, 20.0, RED))
        .unwrap();
    ui.draw().unwrap();
    ui.show_changes(false);
    assert_eq!(ui.draw(), Ok(true));
    assert_eq!(ui.picture().pixel(5, 5), Some([214, 74, 58, 255]));
    assert_eq!((ui.next_frame(), ui.draw()), (None, Ok(false)));
}
