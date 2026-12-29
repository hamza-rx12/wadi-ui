//! Motion on a clock that only the test moves.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/motions.rs"]
mod motions;
#[path = "../../../tests/support/random.rs"]
mod random;
#[path = "../../../tests/support/styles.rs"]
mod styles;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use motions::move_somehow;
use random::Random;
use styles::{random_style, random_text};
use wadi_ui_core::{
    BoxStyle, Button, Color, Command, Curve, Direction, ElementId, Event, Fonts, Image, ImageLoad,
    Input, Length, Motion, Offset, Property, Raster, Reply, Runtime, Shape, TextStyle, Tree,
    TreeError, View, Viewport,
};

const RED: Color = Color::rgb(200, 30, 20);
const BLUE: Color = Color::rgb(20, 30, 200);
const LINEAR: Motion = Motion::over(ms(200), Curve::Linear);
const SPRING: Motion = Motion::spring(ms(300), 0.0);

const fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

/// A view of 200 to 200 pixels with its own clock.
struct Stage {
    view: View,
    fonts: Fonts,
    now: Duration,
}

impl Stage {
    fn new() -> Self {
        Self::with(&Runtime::new())
    }

    fn with(runtime: &Runtime) -> Self {
        let mut fonts = Fonts::without_system();
        for file in fonts::FONTS {
            fonts.add(file.to_vec()).unwrap();
        }
        let mut view = View::new(Viewport::new(200, 200, 1.0).unwrap(), runtime);
        let tree = view.tree_mut();
        let column = BoxStyle {
            direction: Direction::Column,
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), column).unwrap();
        // An application does not start at zero.
        let now = Duration::from_secs(50);
        Self { view, fonts, now }
    }

    fn tree(&mut self) -> &mut Tree {
        self.view.tree_mut()
    }

    /// Adds a red box.
    fn add(&mut self, width: f32, height: f32) -> ElementId {
        let tree = self.view.tree_mut();
        tree.add(tree.root(), boxed(width, height)).unwrap()
    }

    /// The next frame, after some time. Returns whether anything looks different.
    fn after(&mut self, time: Duration) -> bool {
        self.now += time;
        self.view.frame(self.now, &mut self.fonts).is_some()
    }

    /// The left and the top of an element.
    fn at(&self, element: ElementId) -> (f32, f32) {
        let bounds = self.view.bounds(element).unwrap();
        (bounds.x, bounds.y)
    }

    /// Lets everything arrive.
    fn rest(&mut self) {
        for _ in 0..1000 {
            if !self.view.is_moving() {
                return;
            }
            self.after(ms(16));
        }
        panic!("it never ends");
    }

    fn input(&mut self, input: Input) {
        self.view.input(input);
        while let Some(call) = self.view.next_call(true, &mut Fonts::without_system()) {
            let answer = call.run();
            self.view.answer(answer);
        }
    }
}

fn boxed(width: f32, height: f32) -> BoxStyle {
    BoxStyle {
        width: Length::Px(width),
        height: Length::Px(height),
        shrink: 0.0,
        background: RED,
        ..BoxStyle::default()
    }
}

#[test]
fn a_property_moves_and_then_sleeps() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    stage
        .tree()
        .animate(card, Property::Offset, LINEAR)
        .unwrap();
    assert!(stage.after(ms(0)));
    assert!(!stage.view.is_moving() && stage.view.next_frame().is_none());
    let before = stage.view.counters();

    let there = Offset::new(100.0, 40.0);
    stage.tree().set(card, Property::Offset, there).unwrap();
    // The application sees the end at once.
    assert_eq!(stage.tree().style(card).unwrap().offset, there);
    assert!(stage.view.is_moving());
    // The first frame starts the motion, however long nothing happened before.
    assert!(!stage.after(ms(9000)));
    assert_eq!(stage.view.next_frame(), Some(stage.now));
    for (time, at) in [(50, (25.0, 10.0)), (50, (50.0, 20.0)), (1, (50.5, 20.2))] {
        assert!(stage.after(ms(time)));
        let is = stage.at(card);
        assert!(
            (is.0 - at.0).abs() < 0.01 && (is.1 - at.1).abs() < 0.01,
            "{is:?}"
        );
    }
    assert!(stage.after(ms(97)) && stage.view.is_moving());
    assert!(stage.after(ms(2)) && !stage.view.is_moving());
    assert_eq!(stage.at(card), (100.0, 40.0));
    assert_eq!(stage.view.next_frame(), None);
    assert!(!stage.after(ms(16)));
    // Nothing was laid out for any of this.
    let after = stage.view.counters();
    assert_eq!(
        (after.layouts, after.placed),
        (before.layouts, before.placed)
    );
}

#[test]
fn only_the_way_is_drawn_again() {
    let mut stage = Stage::new();
    stage.add(200.0, 30.0);
    let card = stage.add(20.0, 20.0);
    stage
        .tree()
        .animate(card, Property::Offset, LINEAR)
        .unwrap();
    stage.after(ms(0));
    let there = Offset::new(100.0, 0.0);
    stage.tree().set(card, Property::Offset, there).unwrap();
    stage.after(ms(0));
    for step in 0..20 {
        stage.now += ms(10);
        let frame = stage.view.frame(stage.now, &mut stage.fonts).unwrap();
        let areas = frame.changed.as_slice();
        let (left, right) = (step * 5, step * 5 + 25);
        for area in areas {
            assert!(area.left >= left && area.right <= right, "{step}: {area:?}");
            assert!(area.top == 30 && area.bottom == 50);
        }
        let pixels: u64 = areas.iter().map(|area| area.pixels()).sum();
        assert_eq!(pixels, 25 * 20);
    }
}

/// Everything that a motion can do, in one scene: turned around on the way, a list that changes, and
/// something that leaves.
fn play(times: impl IntoIterator<Item = u64>) -> Vec<Vec<Command>> {
    let mut stage = Stage::new();
    let cards = [10.0, 20.0, 30.0].map(|height| stage.add(40.0, height));
    let bouncy = Motion::spring(ms(250), 0.5);
    let tree = stage.tree();
    tree.animate(cards[0], Property::Offset, bouncy).unwrap();
    tree.animate(cards[0], Property::Background, LINEAR)
        .unwrap();
    tree.animate(cards[1], Property::Width, SPRING).unwrap();
    tree.animate(cards[2], Property::Scale, bouncy).unwrap();
    tree.animate_place(cards[2], SPRING).unwrap();
    tree.leave_to(cards[1], Property::Opacity, 0.0, LINEAR)
        .unwrap();
    stage.after(ms(0));
    let mut seen = Vec::new();
    let mut commands = Vec::new();
    let mut last = 0;
    for time in times {
        stage.now += ms(time - last);
        last = time;
        if let Some(frame) = stage.view.frame(stage.now, &mut stage.fonts) {
            commands = frame.commands.to_vec();
        }
        let tree = stage.tree();
        match time {
            0 => {
                tree.set(cards[0], Property::Offset, Offset::new(90.0, 0.0))
                    .unwrap();
                tree.set(cards[0], Property::Background, BLUE).unwrap();
                tree.set(cards[1], Property::Width, Length::Px(150.0))
                    .unwrap();
                tree.set(cards[2], Property::Scale, 1.7).unwrap();
            }
            100 => tree
                .set(cards[0], Property::Offset, Offset::new(0.0, 50.0))
                .unwrap(),
            200 => tree.remove(cards[1]).unwrap(),
            _ => {}
        }
        if time % 100 == 0 {
            // The first frame after a change starts the motion.
            seen.push(commands.clone());
            if let Some(frame) = stage.view.frame(stage.now, &mut stage.fonts) {
                commands = frame.commands.to_vec();
            }
        }
    }
    assert!(!stage.view.is_moving());
    assert_eq!(stage.tree().len(), 3);
    seen
}

#[test]
fn the_way_is_the_same_at_every_rate() {
    let mut random = Random(7);
    let uneven: Vec<u64> = (0..=4000)
        .filter(|time| time % 100 == 0 || random.below(15) == 0)
        .collect();
    let slow = play((0..=4000).step_by(100));
    // At 1000 Hz, at 100 Hz, and with frames that come whenever they like.
    assert!(play(0..=4000) == slow);
    assert!(play((0..=4000).step_by(10)) == slow);
    assert!(play(uneven) == slow);
}

#[test]
fn a_late_frame_ends_everything() {
    for motion in [LINEAR, SPRING, Motion::spring(ms(300), 0.8)] {
        let mut stage = Stage::new();
        let card = stage.add(20.0, 20.0);
        stage
            .tree()
            .animate(card, Property::Offset, motion)
            .unwrap();
        stage.after(ms(0));
        let there = Offset::new(100.0, 0.0);
        stage.tree().set(card, Property::Offset, there).unwrap();
        stage.after(ms(0));
        stage.after(ms(40));
        // The window was hidden for a day.
        assert!(stage.after(Duration::from_secs(86_400)));
        assert_eq!(stage.at(card), (100.0, 0.0));
        assert!(!stage.view.is_moving());
    }
}

#[test]
fn a_new_end_goes_on_with_the_same_speed() {
    for motion in [LINEAR, SPRING] {
        let mut stage = Stage::new();
        let card = stage.add(20.0, 20.0);
        stage
            .tree()
            .animate(card, Property::Offset, motion)
            .unwrap();
        stage.after(ms(0));
        let there = Offset::new(100.0, 0.0);
        stage.tree().set(card, Property::Offset, there).unwrap();
        stage.after(ms(0));
        stage.after(ms(59));
        let before = stage.at(card).0;
        stage.after(ms(1));
        let here = stage.at(card).0;
        // Back, although it is quick by now.
        stage
            .tree()
            .set(card, Property::Offset, Offset::default())
            .unwrap();
        stage.after(ms(1));
        let after = stage.at(card).0;
        let (old, new) = (here - before, after - here);
        assert!(
            old > 0.3 && (old - new).abs() < 0.05,
            "{motion:?}: {old} {new}"
        );
        stage.rest();
        assert_eq!(stage.at(card), (0.0, 0.0));
    }
}

#[test]
fn a_value_without_motion_ends_what_was_on_its_way() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    stage.after(ms(0));
    let tree = stage.tree();
    tree.enter_from(card, Property::Opacity, 0.0, LINEAR)
        .unwrap();
    stage.after(ms(0));
    stage.after(ms(50));
    // The same value is no new one.
    stage.tree().set(card, Property::Opacity, 1.0).unwrap();
    stage.tree().set(card, Property::Background, BLUE).unwrap();
    stage.after(ms(50));
    assert!(stage.view.is_moving());
    stage.tree().set(card, Property::Opacity, 0.7).unwrap();
    assert!(!stage.view.is_moving() || !stage.after(ms(1)) || !stage.view.is_moving());
    assert_eq!(stage.tree().style(card).unwrap().opacity, 0.7);
}

#[test]
fn a_removed_element_is_gone_for_the_application_but_not_for_the_eye() {
    let runtime = Runtime::new();
    let mut stage = Stage::with(&runtime);
    let color = runtime.signal(RED);
    let runs = Rc::new(Cell::new(0));
    let (above, card, below) = (
        stage.add(20.0, 20.0),
        stage.add(20.0, 20.0),
        stage.add(20.0, 20.0),
    );
    let tree = stage.view.tree_mut();
    let inner = tree.add(card, boxed(5.0, 5.0)).unwrap();
    let (value, count) = (color.clone(), Rc::clone(&runs));
    let bound = move || {
        count.set(count.get() + 1);
        value.get()
    };
    tree.bind(inner, Property::Background, bound).unwrap();
    tree.set_focusable(card, true).unwrap();
    tree.focus(Some(card)).unwrap();
    let clicks = Rc::new(Cell::new(0));
    let count = Rc::clone(&clicks);
    tree.on_click(card, move || count.set(count.get() + 1))
        .unwrap();
    tree.leave_to(card, Property::Opacity, 0.0, LINEAR).unwrap();
    tree.leave_to(card, Property::Offset, Offset::new(50.0, 0.0), LINEAR)
        .unwrap();
    stage.after(ms(0));

    stage.tree().remove(card).unwrap();
    let root = stage.tree().root();
    assert_eq!(stage.tree().children(root).unwrap(), [above, below]);
    assert!(!stage.tree().contains(card) && !stage.tree().contains(inner));
    assert_eq!(stage.tree().focused(), None);
    assert_eq!(stage.tree().remove(card), Err(TreeError::Removed));
    let halfway = |stage: &mut Stage| {
        stage.after(ms(0));
        stage.now += ms(100);
        let frame = stage.view.frame(stage.now, &mut stage.fonts).unwrap();
        let mut found = Vec::new();
        for command in frame.commands {
            match &command.shape {
                Shape::Fade(opacity) => found.push((*opacity, command.bounds.left)),
                Shape::Box(shape) => found.push((0.0, shape.rect.top * 1000 + shape.rect.left)),
                _ => {}
            }
        }
        found
    };
    // The one below took its place, and is drawn over it because it was behind it before.
    let seen = halfway(&mut stage);
    let expected = [
        (0.0, 0),
        (0.5, 25),
        (0.0, 20_025),
        (0.0, 20_025),
        (0.0, 20_000),
    ];
    assert_eq!(seen, expected);
    // Nothing of the application reaches it.
    assert_eq!(runs.get(), 1);
    color.set(BLUE);
    stage.input(Input::PointerMove { x: 30.0, y: 25.0 });
    stage.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    stage.input(Input::ButtonUp(Button::Primary));
    stage.after(ms(10));
    assert_eq!((runs.get(), clicks.get()), (1, 0));
    assert_eq!(stage.tree().len(), 5);
    assert!(stage.after(ms(100)));
    assert_eq!(stage.tree().len(), 3);
    assert!(!stage.view.is_moving());
}

/// What the application gave to an element ends with it, and not when it cannot be seen any more.
#[test]
fn functions_of_a_removed_element_are_dropped_at_once() {
    let runtime = Runtime::new();
    let mut stage = Stage::with(&runtime);
    let card = stage.add(20.0, 20.0);
    let tree = stage.view.tree_mut();
    let inner = tree.add(card, boxed(5.0, 5.0)).unwrap();
    let held = Rc::new(());
    for element in [card, inner] {
        let [one, two] = [(); 2].map(|()| Rc::clone(&held));
        let color = move || match Rc::strong_count(&one) {
            0 => BLUE,
            _ => RED,
        };
        tree.bind(element, Property::Background, color).unwrap();
        tree.on_click(element, move || drop(Rc::clone(&two)))
            .unwrap();
    }
    tree.leave_to(card, Property::Opacity, 0.0, LINEAR).unwrap();
    stage.after(ms(0));
    assert_eq!(Rc::strong_count(&held), 5);
    stage.tree().remove(card).unwrap();
    assert_eq!((Rc::strong_count(&held), stage.tree().len()), (1, 3));
}

#[test]
fn a_new_scale_ends_what_was_leaving() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    stage
        .tree()
        .leave_to(card, Property::Opacity, 0.0, LINEAR)
        .unwrap();
    stage.after(ms(0));
    stage.tree().remove(card).unwrap();
    stage.after(ms(0));
    stage.after(ms(50));
    assert_eq!(stage.tree().len(), 2);
    // Its place was in pixels of the old scale.
    stage
        .view
        .set_viewport(Viewport::new(200, 200, 2.0).unwrap());
    let frame = stage.view.frame(stage.now, &mut stage.fonts).unwrap();
    assert!(frame.commands.is_empty());
    assert_eq!(stage.tree().len(), 1);
    assert!(!stage.after(ms(16)) && !stage.view.is_moving());
}

#[test]
fn a_group_knows_what_leaves_in_it() {
    let mut stage = Stage::new();
    let group = BoxStyle {
        opacity: 0.5,
        ..BoxStyle::default()
    };
    let tree = stage.tree();
    let group = tree.add(tree.root(), group).unwrap();
    let card = tree.add(group, boxed(20.0, 20.0)).unwrap();
    let there = Offset::new(40.0, 0.0);
    tree.leave_to(card, Property::Offset, there, LINEAR)
        .unwrap();
    stage.after(ms(0));
    stage.tree().remove(card).unwrap();
    stage.after(ms(0));
    stage.now += ms(100);
    let frame = stage.view.frame(stage.now, &mut stage.fonts).unwrap();
    let bounds = |at: usize| {
        let bounds = frame.commands[at].bounds;
        (bounds.left, bounds.right)
    };
    // The group, the card, and the end of the group.
    assert_eq!([bounds(0), bounds(1), bounds(2)], [(20, 40); 3]);
}

#[test]
fn an_element_can_leave_while_it_still_arrives() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    let tree = stage.tree();
    tree.enter_from(card, Property::Opacity, 0.0, LINEAR)
        .unwrap();
    tree.leave_to(card, Property::Opacity, 0.0, LINEAR).unwrap();
    stage.after(ms(0));
    stage.after(ms(100));
    stage.tree().remove(card).unwrap();
    stage.now += ms(1);
    let frame = stage.view.frame(stage.now, &mut stage.fonts).unwrap();
    let Shape::Fade(opacity) = frame.commands[0].shape else {
        panic!("{:?}", frame.commands);
    };
    assert!((opacity - 0.5).abs() < 0.02, "{opacity}");
    stage.rest();
    assert_eq!(stage.tree().len(), 1);
}

#[test]
fn a_parent_takes_those_that_leave_along() {
    let mut stage = Stage::new();
    let outer = stage.add(60.0, 60.0);
    let tree = stage.tree();
    let inner = tree.add(outer, boxed(20.0, 20.0)).unwrap();
    let text = tree.add_label(inner, "gone", TextStyle::default()).unwrap();
    tree.leave_to(inner, Property::Scale, 0.0, LINEAR).unwrap();
    tree.leave_to(outer, Property::Opacity, 0.0, LINEAR)
        .unwrap();
    stage.after(ms(0));
    stage.tree().remove(inner).unwrap();
    assert!(stage.after(ms(0)) || stage.view.is_moving());
    stage.after(ms(50));
    assert_eq!(stage.tree().len(), 4);
    // They leave together, and each one at its own time.
    stage.tree().remove(outer).unwrap();
    stage.after(ms(100));
    assert_eq!(stage.tree().len(), 4);
    stage.after(ms(60));
    assert_eq!(stage.tree().len(), 2);
    stage.rest();
    assert_eq!(stage.tree().len(), 1);
    assert!(!stage.tree().contains(text));

    // Without a way of its own, it ends at once with everything in it.
    let outer = stage.add(60.0, 60.0);
    let inner = stage.tree().add(outer, boxed(20.0, 20.0)).unwrap();
    stage
        .tree()
        .leave_to(inner, Property::Scale, 0.0, LINEAR)
        .unwrap();
    stage.after(ms(0));
    stage.tree().remove(inner).unwrap();
    stage.after(ms(0));
    stage.tree().remove(outer).unwrap();
    assert_eq!(stage.tree().len(), 1);
}

#[test]
fn those_that_leave_without_a_frame_do_not_pile_up() {
    let mut stage = Stage::new();
    for _ in 0..1000 {
        let row = stage.add(10.0, 10.0);
        stage
            .tree()
            .leave_to(row, Property::Opacity, 0.0, LINEAR)
            .unwrap();
        stage.view.arrange(stage.now, &mut stage.fonts);
        stage.tree().remove(row).unwrap();
    }
    assert_eq!(stage.tree().len(), 65);
    stage.rest();
    assert_eq!(stage.tree().len(), 1);
}

#[test]
fn neighbours_glide_to_their_new_place() {
    let mut stage = Stage::new();
    let rows = [(); 3].map(|()| stage.add(20.0, 20.0));
    for row in rows {
        stage.tree().animate_place(row, LINEAR).unwrap();
    }
    // Those that are new are there at once.
    stage.after(ms(0));
    assert_eq!(stage.at(rows[2]), (0.0, 40.0));
    assert!(!stage.view.is_moving());
    stage.tree().remove(rows[0]).unwrap();
    let layouts = stage.view.counters().layouts;
    // This frame lays out, and shows them where they were.
    stage.after(ms(500));
    assert_eq!(stage.at(rows[2]), (0.0, 40.0));
    stage.after(ms(100));
    assert_eq!(stage.at(rows[1]), (0.0, 10.0));
    assert_eq!(stage.at(rows[2]), (0.0, 30.0));
    // Another one goes. The way starts where it is now, and as fast as it is. It went 1 pixel in 10 ms.
    // From rest it would be 1.5 for the 30 that are left.
    stage.tree().remove(rows[1]).unwrap();
    stage.after(ms(0));
    stage.after(ms(10));
    let (_, y) = stage.at(rows[2]);
    assert!((y - 29.0).abs() < 0.1, "{y}");
    stage.rest();
    assert_eq!(stage.at(rows[2]), (0.0, 0.0));
    assert_eq!(stage.view.counters().layouts, layouts + 2);
}

#[test]
fn a_new_size_or_parent_is_no_reason_to_glide() {
    let mut stage = Stage::new();
    let root = stage.tree().root();
    let first = stage.add(20.0, 20.0);
    let row = stage.add(20.0, 20.0);
    stage.tree().animate_place(row, LINEAR).unwrap();
    stage
        .tree()
        .set(root, Property::Align, wadi_ui_core::Align::End)
        .unwrap();
    stage.after(ms(0));
    stage
        .view
        .set_viewport(Viewport::new(150, 200, 1.0).unwrap());
    stage.after(ms(10));
    assert_eq!(stage.at(row), (130.0, 20.0));
    stage
        .view
        .set_viewport(Viewport::new(150, 200, 2.0).unwrap());
    stage.after(ms(10));
    assert_eq!(stage.at(row), (130.0, 20.0));
    stage.tree().move_to(row, first, 0).unwrap();
    stage.after(ms(10));
    assert_eq!(stage.at(row), (130.0, 0.0));
    assert!(!stage.view.is_moving());
    // Without a motion, it is there at once too.
    stage.tree().move_to(row, root, 1).unwrap();
    stage.after(ms(10));
    stage.tree().animate_place(row, Motion::NONE).unwrap();
    stage.tree().move_to(row, root, 0).unwrap();
    stage.after(ms(10));
    assert_eq!(stage.at(row), (130.0, 0.0));
}

#[test]
fn one_switch_stops_everything() {
    let runtime = Runtime::new();
    let mut stage = Stage::with(&runtime);
    let (above, card) = (stage.add(20.0, 20.0), stage.add(20.0, 20.0));
    let tree = stage.tree();
    tree.animate(card, Property::Offset, SPRING).unwrap();
    tree.animate_place(card, SPRING).unwrap();
    tree.leave_to(card, Property::Opacity, 0.0, SPRING).unwrap();
    stage.after(ms(0));
    let there = Offset::new(100.0, 0.0);
    stage.tree().set(card, Property::Offset, there).unwrap();
    stage.after(ms(0));
    stage.tree().remove(above).unwrap();
    stage.after(ms(30));
    assert!(stage.at(card).0 < 50.0 && stage.at(card).1 > 5.0);

    // Also for what is on its way.
    runtime.reduce_motion(true);
    assert!(stage.after(ms(1)));
    assert_eq!(stage.at(card), (100.0, 0.0));
    assert!(!stage.view.is_moving());
    stage
        .tree()
        .set(card, Property::Offset, Offset::default())
        .unwrap();
    stage
        .tree()
        .enter_from(card, Property::Opacity, 0.0, SPRING)
        .unwrap();
    assert!(stage.after(ms(1)) && !stage.view.is_moving());
    assert_eq!(stage.at(card), (0.0, 0.0));
    stage.tree().remove(card).unwrap();
    assert_eq!(stage.tree().len(), 1);
    runtime.reduce_motion(false);
    let card = stage.add(20.0, 20.0);
    stage
        .tree()
        .enter_from(card, Property::Opacity, 0.0, SPRING)
        .unwrap();
    assert!(stage.view.is_moving());
}

#[test]
fn a_size_runs_layout_and_loads_no_picture_on_the_way() {
    let mut stage = Stage::new();
    let photo = Image::rgba(1, 1, vec![255; 4]).unwrap();
    let card = stage.add(20.0, 20.0);
    let below = stage.add(20.0, 20.0);
    let fill = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    stage.tree().add_image(card, photo, fill).unwrap();
    stage
        .tree()
        .animate(card, Property::Height, LINEAR)
        .unwrap();
    let asked = RefCell::new(Vec::new());
    let frame = |stage: &mut Stage, time| {
        stage.now += ms(time);
        let load = |_: &Image, size| {
            asked.borrow_mut().push(size);
            let load = ImageLoad::default();
            load.set(Ok(Raster::new(size, ()))).unwrap();
            load
        };
        let _ = stage
            .view
            .frame_with_images(stage.now, &mut stage.fonts, load);
    };
    frame(&mut stage, 0);
    let layouts = stage.view.counters().layouts;
    stage
        .tree()
        .set(card, Property::Height, Length::Px(60.0))
        .unwrap();
    for _ in 0..=20 {
        frame(&mut stage, 10);
    }
    assert_eq!(stage.at(below), (0.0, 60.0));
    assert_eq!(asked.take(), [(20, 20), (20, 60)]);
    assert_eq!(stage.view.counters().layouts, layouts + 20);
}

#[test]
fn the_pointer_finds_what_is_turned_and_scaled() {
    let mut stage = Stage::new();
    let hits = Rc::new(RefCell::new(Vec::new()));
    let card = stage.add(40.0, 20.0);
    let style = BoxStyle {
        offset: Offset::new(50.0, 60.0),
        scale: 2.0,
        rotation: 90.0,
        ..boxed(40.0, 20.0)
    };
    stage.tree().set_style(card, style).unwrap();
    // In the first quarter of the card, before it is turned.
    let mark = stage.tree().add(card, boxed(10.0, 10.0)).unwrap();
    for (name, id) in [("card", card), ("mark", mark)] {
        let hits = Rc::clone(&hits);
        let press = move |event: &Event| {
            if let Event::Press(_, at) = event {
                let place = [at.x, at.y, at.width, at.height].map(f32::round);
                hits.borrow_mut().push((name, place));
            }
            Reply::Pass
        };
        stage.tree().on_event(id, press).unwrap();
    }
    stage.after(ms(0));
    // The middle stays at 70, 70. It is 40 pixels wide and 80 high now.
    let bounds = stage.view.bounds(card).unwrap();
    let [x, y, width, height] = [bounds.x, bounds.y, bounds.width, bounds.height].map(f32::round);
    assert_eq!([x, y, width, height], [50.0, 30.0, 40.0, 80.0]);
    let mut press = |x, y| {
        stage.input(Input::PointerMove { x, y });
        stage.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
        stage.input(Input::ButtonUp(Button::Primary));
        hits.take()
    };
    // Its start is at the top now, and its top at the right.
    let mark_hit = ("mark", [5.0, 5.0, 10.0, 10.0]);
    assert_eq!(
        press(80.0, 40.0),
        [mark_hit, ("card", [5.0, 5.0, 40.0, 20.0])]
    );
    assert_eq!(press(60.0, 100.0), [("card", [35.0, 15.0, 40.0, 20.0])]);
    assert_eq!(press(45.0, 70.0), []);
    assert_eq!(press(70.0, 112.0), []);
    stage.tree().set(card, Property::Scale, 0.0).unwrap();
    assert!(stage.after(ms(0)));
    stage.input(Input::PointerMove { x: 70.0, y: 70.0 });
    stage.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    assert!(hits.take().is_empty());
}

#[test]
fn what_is_under_the_pointer_follows_the_motion() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    let states = stage.tree().states(card).unwrap();
    stage
        .tree()
        .animate(card, Property::Offset, LINEAR)
        .unwrap();
    stage.after(ms(0));
    stage.input(Input::PointerMove { x: 60.0, y: 10.0 });
    stage
        .tree()
        .set(card, Property::Offset, Offset::new(100.0, 0.0))
        .unwrap();
    let mut seen = Vec::new();
    for _ in 0..=20 {
        stage.view.arrange(stage.now, &mut stage.fonts);
        seen.push(states.get().hovered);
        stage.after(ms(0));
        stage.now += ms(10);
    }
    let first = seen.iter().position(|hovered| *hovered);
    assert_eq!((first, seen.iter().filter(|h| **h).count()), (Some(9), 4));
}

#[test]
fn the_focus_does_not_wait_for_an_element_to_appear() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    let tree = stage.tree();
    tree.set_focusable(card, true).unwrap();
    tree.enter_from(card, Property::Opacity, 0.0, LINEAR)
        .unwrap();
    tree.focus(Some(card)).unwrap();
    stage.after(ms(0));
    stage.after(ms(10));
    assert_eq!(stage.tree().focused(), Some(card));
    // One that fades out has lost it already.
    stage
        .tree()
        .animate(card, Property::Opacity, LINEAR)
        .unwrap();
    stage.rest();
    stage.tree().set(card, Property::Opacity, 0.0).unwrap();
    stage.after(ms(0));
    assert_eq!(stage.tree().focused(), None);
}

#[test]
fn what_cannot_move_is_refused_or_jumps() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    stage.after(ms(0));
    let tree = stage.tree();
    let no_label = Err(TreeError::NotALabel);
    assert_eq!(tree.animate(card, Property::TextColor, LINEAR), no_label);
    assert_eq!(
        tree.enter_from(card, Property::FontSize, 9.0, LINEAR),
        no_label
    );
    let property = "Width";
    let refused = tree.leave_to(card, Property::Width, Length::Px(0.0), LINEAR);
    assert_eq!(refused, Err(TreeError::NeedsLayout { property }));
    let property = "opacity";
    let invalid = Err(TreeError::InvalidStyle { property });
    assert_eq!(
        tree.enter_from(card, Property::Opacity, 2.0, LINEAR),
        invalid
    );
    assert_eq!(
        tree.leave_to(card, Property::Opacity, f32::NAN, LINEAR),
        invalid
    );
    // There is nothing between a length and no length.
    tree.animate(card, Property::Width, LINEAR).unwrap();
    tree.set(card, Property::Width, Length::Auto).unwrap();
    assert!(!stage.view.is_moving());
    let tree = stage.tree();
    tree.enter_from(card, Property::Width, Length::Px(3.0), LINEAR)
        .unwrap();
    assert!(!stage.view.is_moving());
    let gone = Err(TreeError::Removed);
    stage.tree().remove(card).unwrap();
    assert_eq!(stage.tree().animate_place(card, LINEAR), gone);
    assert_eq!(stage.tree().animate(card, Property::Width, LINEAR), gone);
}

/// The same changes with and without motion have to end in the same picture. This finds what a
/// motion leaves behind.
#[test]
fn everything_arrives_where_it_would_be_without_motion() {
    let seeds = std::env::var("WADI_UI_SEEDS").ok();
    let seeds = seeds.map_or(60, |seeds| seeds.parse().expect("a number of seeds"));
    let mut moved = 0;
    for seed in 0..seeds {
        let mut stages = [Stage::new(), Stage::new()];
        let mut alive = stages
            .each_ref()
            .map(|stage| vec![stage.view.tree().root()]);
        let mut random = Random(seed);
        for _ in 0..60 {
            let mut copies = [Random(random.0), Random(random.0)];
            for (number, stage) in stages.iter_mut().enumerate() {
                change(stage.tree(), &mut alive[number], &mut copies[number]);
            }
            random = Random(copies[0].0);
            assert_eq!(copies[1].0, random.0);
            let mover = random.below(alive[0].len());
            let root = stages[0].tree().root();
            if alive[0][mover] != root {
                move_somehow(stages[0].tree(), alive[0][mover], &mut random);
            }
            let time = ms(random.pick(&[0, 16, 16, 50, 300]));
            for stage in &mut stages {
                stage.after(time);
            }
            moved += u32::from(stages[0].view.is_moving());
        }
        let [stage, still] = &mut stages;
        stage.rest();
        assert!(still.view.next_frame().is_none());
        assert_eq!(stage.tree().len(), still.tree().len(), "seed {seed}");
        assert_eq!(alive[0].len(), alive[1].len());
        for (with, without) in alive[0].iter().zip(&alive[1]) {
            assert_eq!(stage.tree().style(*with), still.tree().style(*without));
            let bounds = [stage.view.bounds(*with), still.view.bounds(*without)];
            assert_eq!(bounds[0], bounds[1], "seed {seed}");
        }
        // A font is only the same as itself, so both use one copy for this.
        let mut fonts = Stage::new().fonts;
        let [with, without] = stages.each_mut().map(|stage| {
            // The other size makes a frame with everything in it.
            stage
                .view
                .set_viewport(Viewport::new(201, 200, 1.0).unwrap());
            let frame = stage.view.frame(stage.now, &mut fonts);
            frame.map(|frame| frame.commands.to_vec())
        });
        if with != without {
            let (with, without) = (with.unwrap_or_default(), without.unwrap_or_default());
            let at = with.iter().zip(&without).position(|(a, b)| a != b);
            let at = at.unwrap_or(with.len().min(without.len()));
            let pair = (with.get(at), without.get(at));
            panic!("seed {seed}, command {at} of {}: {pair:#?}", without.len());
        }
    }
    assert!(moved > seeds as u32 * 20, "{moved}");
}

fn change(tree: &mut Tree, alive: &mut Vec<ElementId>, random: &mut Random) {
    let root = tree.root();
    let (at, other) = (random.below(alive.len()), random.below(alive.len()));
    let (element, other) = (alive[at], alive[other]);
    let kind = random.below(if alive.len() < 30 { 8 } else { 10 });
    let style = random_style(random);
    let (text, text_style) = random_text(random);
    let index = random.below(4);
    match kind {
        0..=2 => {
            let new = match index {
                0 => tree.add_label(element, text, text_style),
                _ => tree.add(element, style),
            };
            alive.extend(new);
        }
        3 | 4 => {
            let _ = tree.move_to(element, other, index);
        }
        5 if tree.text(element).is_ok() => tree.set_text_style(element, text_style).unwrap(),
        5..=7 => tree.set_style(element, style).unwrap(),
        _ if element == root => {}
        _ => {
            tree.remove(element).unwrap();
            alive.retain(|id| tree.contains(*id));
        }
    }
}

#[test]
fn rows_of_a_list_leave_and_others_glide() {
    let runtime = Runtime::new();
    let mut stage = Stage::with(&runtime);
    let items = runtime.signal(vec![1, 2, 3, 4]);
    let builds = Rc::new(Cell::new(0));
    let (all, count) = (items.clone(), Rc::clone(&builds));
    let tree = stage.view.tree_mut();
    let list = tree.root();
    let build = move |tree: &mut Tree, row, _: &_| {
        count.set(count.get() + 1);
        tree.set_style(row, boxed(20.0, 20.0))?;
        tree.enter_from(row, Property::Opacity, 0.0, LINEAR)?;
        tree.leave_to(row, Property::Opacity, 0.0, LINEAR)?;
        tree.animate_place(row, LINEAR)
    };
    tree.bind_list(list, move || all.get(), |item| *item, build)
        .unwrap();
    stage.after(ms(0));
    stage.rest();
    let before = stage.tree().children(list).unwrap().to_vec();

    items.set(vec![4, 2, 5]);
    stage.after(ms(16));
    let after = stage.tree().children(list).unwrap().to_vec();
    assert_eq!((after[0], after[1]), (before[3], before[1]));
    assert_eq!((stage.tree().len(), builds.get()), (6, 5));
    stage.after(ms(100));
    assert_eq!(stage.at(after[0]), (0.0, 30.0));
    // The third one comes back while the old one can still be seen.
    items.set(vec![4, 2, 5, 3]);
    stage.after(ms(16));
    assert_eq!((stage.tree().len(), builds.get()), (7, 6));
    stage.rest();
    assert_eq!(stage.tree().len(), 5);
    let rows = stage.tree().children(list).unwrap().to_vec();
    let places: Vec<_> = rows.iter().map(|row| stage.at(*row).1).collect();
    assert_eq!(places, [0.0, 20.0, 40.0, 60.0]);
    // All at once.
    items.set(Vec::new());
    stage.after(ms(16));
    assert_eq!(stage.tree().len(), 5);
    stage.rest();
    assert_eq!(stage.tree().len(), 1);
}

/// A curve can be so close to its end that the numbers are the same already. The frame after it then
/// changes nothing, but it has to ask for the picture.
#[test]
fn a_picture_gets_its_last_size_even_if_the_last_frame_changes_nothing() {
    let mut stage = Stage::new();
    let photo = Image::rgba(1, 1, vec![255; 4]).unwrap();
    let style = boxed(20.0, 20.0);
    let root = stage.tree().root();
    let photo = stage.tree().add_image(root, photo, style).unwrap();
    let motion = Motion::over(ms(200), Curve::EaseOut);
    stage
        .tree()
        .animate(photo, Property::Height, motion)
        .unwrap();
    let asked = RefCell::new(Vec::new());
    let frame = |stage: &mut Stage, time| {
        stage.now += time;
        let load = |_: &Image, size| {
            asked.borrow_mut().push(size);
            let load = ImageLoad::default();
            load.set(Ok(Raster::new(size, ()))).unwrap();
            load
        };
        let _ = stage
            .view
            .frame_with_images(stage.now, &mut stage.fonts, load);
    };
    frame(&mut stage, ms(0));
    stage
        .tree()
        .set(photo, Property::Height, Length::Px(60.0))
        .unwrap();
    for time in [ms(0), ms(100), Duration::from_micros(99_900), ms(16)] {
        frame(&mut stage, time);
    }
    assert!(!stage.view.is_moving());
    assert_eq!(asked.take(), [(20, 20), (20, 60)]);
}

#[test]
fn a_slow_motion_after_a_quick_one_does_not_shoot_over_its_end() {
    let mut stage = Stage::new();
    let card = stage.add(20.0, 20.0);
    let quick = Motion::over(ms(50), Curve::Linear);
    let slow = Motion::over(ms(10_000), Curve::Linear);
    stage.tree().animate(card, Property::Offset, quick).unwrap();
    stage.after(ms(0));
    stage
        .tree()
        .set(card, Property::Offset, Offset::new(100.0, 0.0))
        .unwrap();
    stage.after(ms(0));
    stage.after(ms(25));
    stage.tree().animate(card, Property::Offset, slow).unwrap();
    stage
        .tree()
        .set(card, Property::Offset, Offset::default())
        .unwrap();
    let mut farthest = 0.0_f32;
    while stage.view.is_moving() {
        stage.after(ms(16));
        farthest = farthest.max(stage.at(card).0);
    }
    // It was at 50, and had 50 to go.
    assert!(farthest < 150.0, "{farthest}");
    assert_eq!(stage.at(card), (0.0, 0.0));
}

#[test]
fn a_held_element_that_shrinks_to_nothing_still_gets_real_positions() {
    let mut stage = Stage::new();
    let card = stage.add(40.0, 20.0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&seen);
    let follow = move |event: &Event| {
        if let Event::Move(at) = event {
            log.borrow_mut().push((at.x, at.y));
        }
        Reply::Stop
    };
    stage.tree().on_event(card, follow).unwrap();
    stage.after(ms(0));
    stage.input(Input::PointerMove { x: 10.0, y: 10.0 });
    stage.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    stage.tree().set(card, Property::Scale, 0.0).unwrap();
    stage.after(ms(16));
    stage.input(Input::PointerMove { x: 30.0, y: 10.0 });
    let seen = seen.take();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|(x, y)| x.is_finite() && y.is_finite()),
        "{seen:?}"
    );
}
