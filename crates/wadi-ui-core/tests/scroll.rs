//! Scrolling, and lists that build only what can be seen.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Duration;

use random::Random;
use wadi_ui_core::{
    BoxStyle, Button, Color, Curve, Derived, Direction, ElementId, Event, Failure, Fonts, Input,
    Insets, Justify, Key, KeyCode, Length, Modifiers, Motion, PixelRect, Property, Reply, Runtime,
    Scroll, Scrolled, Shape, Shortcut, Signal, TextStyle, Tree, TreeError, View, Viewport,
};

const QUICK: Motion = Motion::over(ms(200), Curve::Linear);

const fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

struct Stage {
    view: View,
    fonts: Fonts,
    now: Duration,
    runtime: Runtime,
}

impl Stage {
    fn new(width: u32, height: u32, scale: f64) -> Self {
        let runtime = Runtime::new();
        let mut fonts = Fonts::without_system();
        for file in fonts::FONTS {
            fonts.add(file.to_vec()).unwrap();
        }
        let viewport = Viewport::new(width, height, scale).unwrap();
        let mut view = View::new(viewport, &runtime);
        let root = view.tree().root();
        let column = BoxStyle {
            direction: Direction::Column,
            ..BoxStyle::default()
        };
        view.tree_mut().set_style(root, column).unwrap();
        let now = Duration::from_secs(50);
        Self {
            view,
            fonts,
            now,
            runtime,
        }
    }

    fn tree(&mut self) -> &mut Tree {
        self.view.tree_mut()
    }

    /// What an application does for each frame. Returns whether anything looks different.
    fn after(&mut self, time: Duration) -> bool {
        self.now += time;
        for round in 0.. {
            assert!(round < 24, "the list never has the rows that it needs");
            self.view.tree_mut().update();
            if !self.view.arrange(self.now, &mut self.fonts) {
                break;
            }
        }
        self.view.frame(self.now, &mut self.fonts).is_some()
    }

    fn draw(&mut self) {
        self.after(ms(16));
    }

    /// Lets everything arrive.
    fn rest(&mut self) {
        self.draw();
        for _ in 0..1000 {
            if !self.view.is_moving() {
                return;
            }
            self.draw();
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

    fn wheel(&mut self, steps: f32) {
        self.input(Input::Scroll(Scroll {
            steps_y: steps,
            ..Scroll::default()
        }));
    }

    fn fingers(&mut self, by: f32, time: Duration) {
        self.input(Input::Scroll(Scroll {
            y: by,
            time,
            ..Scroll::default()
        }));
    }

    fn key(&mut self, code: KeyCode) {
        self.input(Input::KeyDown(Key { code, latin: None }));
    }

    #[track_caller]
    fn top(&self, element: ElementId) -> f32 {
        self.view.bounds(element).unwrap().y
    }

    /// Everything that is drawn, without the elements it belongs to.
    fn picture(&mut self) -> Vec<(Shape, PixelRect)> {
        // A frame returns only what is new.
        self.view.show_changes(false);
        let viewport = self.view.viewport();
        let (width, height) = viewport.logical_size();
        let other = Viewport::new(width, height + 1, viewport.scale()).unwrap();
        self.view.set_viewport(other);
        self.view.set_viewport(viewport);
        self.view.set_room(true);
        self.view.set_room(false);
        let root = self.view.tree().root();
        let tree = self.view.tree_mut();
        let old = tree.style(root).unwrap().background;
        tree.set(root, Property::Background, Color::rgb(1, 2, 3))
            .unwrap();
        self.after(Duration::ZERO);
        self.tree().set(root, Property::Background, old).unwrap();
        self.view.tree_mut().update();
        while self.view.arrange(self.now, &mut self.fonts) {
            self.view.tree_mut().update();
        }
        let frame = self.view.frame(self.now, &mut self.fonts).unwrap();
        let commands = frame.commands.iter();
        commands.map(|c| (c.shape.clone(), c.bounds)).collect()
    }
}

/// An item, and how high its row is.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: u32,
    height: f32,
}

/// Which row belongs to which item, and how many were ever built.
#[derive(Clone, Default)]
struct Built {
    rows: Rc<RefCell<HashMap<u32, ElementId>>>,
    count: Rc<Cell<usize>>,
}

impl Built {
    fn row(&self, id: u32) -> ElementId {
        self.rows.borrow()[&id]
    }
}

fn items(heights: impl IntoIterator<Item = f32>) -> Vec<Item> {
    let numbered = (0..).zip(heights);
    numbered.map(|(id, height)| Item { id, height }).collect()
}

/// A list that fills the view, with a number and a box of some height in every row.
fn list(stage: &mut Stage, items: &Signal<Vec<Item>>, style: BoxStyle) -> (ElementId, Built) {
    let built = Built::default();
    let tree = stage.view.tree_mut();
    let style = BoxStyle { grow: 1.0, ..style };
    let list = tree.add(tree.root(), style).unwrap();
    let known = built.clone();
    let row = move |tree: &mut Tree, row, item: &Derived<Item>| {
        let id = item.with(|item| item.id);
        known.rows.borrow_mut().insert(id, row);
        known.count.set(known.count.get() + 1);
        let color = Color::rgb((id % 251) as u8, (id / 251) as u8, 9);
        tree.set(row, Property::Background, color)?;
        tree.bind(
            row,
            Property::Height,
            item.map(|item| Length::Px(item.height)),
        )
    };
    let all = items.map(Vec::clone);
    tree.bind_long_list(list, all, |item| item.id, row).unwrap();
    (list, built)
}

fn plain(count: usize) -> Vec<Item> {
    items(std::iter::repeat_n(20.0, count))
}

/// The rows that exist, from top to bottom, with their places.
fn tops(stage: &Stage, list: ElementId) -> Vec<f32> {
    let rows = stage.view.tree().children(list).unwrap();
    rows.iter().map(|row| stage.top(*row)).collect()
}

#[test]
fn a_hundred_thousand_rows_need_one_page() {
    let mut stage = Stage::new(300, 400, 1.6);
    let all = stage.runtime.signal(plain(100_000));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    let place = stage.tree().scrolled(list).unwrap();
    stage.draw();
    // 20 of them can be seen, and a few are beside them.
    assert!(
        (20..=24).contains(&built.count.get()),
        "{}",
        built.count.get()
    );
    let page = stage.view.tree().len();
    assert_eq!(tops(&stage, list)[..3], [0.0, 20.0, 40.0]);
    stage.tree().scroll_to(list, 1.0).unwrap();
    stage.rest();
    assert_eq!(stage.top(built.row(99_999)), 380.0);
    assert_eq!(place.get().position, 1.0);
    assert!(stage.view.tree().len() <= page + 2);
    assert!(built.count.get() < 60, "{}", built.count.get());
    // It stops there.
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    stage.wheel(5.0);
    stage.rest();
    assert_eq!(stage.top(built.row(99_999)), 380.0);
    // Nor are those built that somebody only passes.
    stage.fingers(-200_000.0, Duration::ZERO);
    stage.rest();
    let first = 99_980 - 10_000;
    assert_eq!(stage.top(built.row(first)), 0.0);
    assert!(built.count.get() < 90, "{}", built.count.get());
}

#[test]
fn scrolling_to_the_end_and_back_takes_no_memory() {
    let mut stage = Stage::new(300, 400, 1.0);
    let all = stage.runtime.signal(plain(3000));
    let tree = stage.view.tree_mut();
    let list = tree
        .add(
            tree.root(),
            BoxStyle {
                grow: 1.0,
                ..BoxStyle::default()
            },
        )
        .unwrap();
    let row = |tree: &mut Tree, row, item: &Derived<Item>| {
        let label = tree.add_label(row, "", TextStyle::default())?;
        tree.bind(label, Property::Text, item.map(|item| item.id.to_string()))
    };
    let shared: Rc<[Item]> = all.get().into();
    tree.bind_long_list(list, move || Rc::clone(&shared), |item| item.id, row)
        .unwrap();
    stage.draw();
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    let place = stage.tree().scrolled(list).unwrap();
    let mut there_and_back = || {
        for way in [1.0, -1.0] {
            // A quarter of a page for each frame.
            for _ in 0..700 {
                stage.fingers(way * 97.0, Duration::ZERO);
                stage.draw();
            }
            let end = if way > 0.0 { 1.0 } else { 0.0 };
            assert_eq!(place.get().position, end);
        }
        assert_eq!(tops(&stage, list)[0], 0.0);
        allocations::live_bytes()
    };
    let first = there_and_back();
    let second = there_and_back();
    assert!(second - first < 4096, "{} bytes more", second - first);
}

/// Puts a new list where another one is, and compares what they draw.
fn compare_with_new(
    stage: &mut Stage,
    list_at: ElementId,
    all: &Signal<Vec<Item>>,
    style: BoxStyle,
    note: &str,
) {
    let viewport = stage.view.viewport();
    let (width, height) = viewport.logical_size();
    let mut new = Stage::new(width, height, viewport.scale());
    let items = new.runtime.signal(all.get());
    let (new_list, built) = list(&mut new, &items, style);
    new.draw();
    let rows = stage.view.tree().children(list_at).unwrap().to_vec();
    let seen = rows.iter().find(|row| {
        let bounds = stage.view.bounds(**row).unwrap();
        bounds.y + bounds.height > style.border + 0.01 && bounds.width > 0.0
    });
    if let Some(row) = seen {
        let color = stage.view.tree().style(*row).unwrap().background;
        let id = u32::from(color.r) + u32::from(color.g) * 251;
        let number = all
            .with(|all| all.iter().position(|item| item.id == id))
            .unwrap();
        new.tree().show_row(new_list, number).unwrap();
        new.rest();
        let by = new.top(built.row(id)) - stage.top(*row);
        new.input(Input::PointerMove { x: 9.0, y: 9.0 });
        new.fingers(by, Duration::ZERO);
        new.input(Input::PointerLeave);
        new.rest();
    }
    let (left, right) = (stage.picture(), new.picture());
    assert_eq!(left.len(), right.len(), "{note}: {left:?}\n{right:?}");
    for (left, right) in left.iter().zip(&right) {
        assert_eq!(left, right, "{note}");
    }
}

#[test]
fn whatever_happens_a_list_looks_like_a_new_one() {
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(60, |n| n.parse().unwrap());
    for seed in 0..seeds {
        let random = &mut Random(seed);
        let scale = random.pick(&[1.0, 1.25, 1.6, 2.0]);
        let mut stage = Stage::new(120, random.pick(&[30, 200, 333]), scale);
        let heights = random.pick(&[&[20.0][..], &[7.3, 21.0, 60.6], &[0.0, 3.0, 400.0]]);
        let count = random.pick(&[0, 1, 9, 40, 700]);
        let mut next = count as u32;
        let first = items((0..count).map(|_| random.pick(heights)));
        let all = stage.runtime.signal(first);
        let style = BoxStyle {
            gap: random.pick(&[0.0, 6.3]),
            border: random.pick(&[0.0, 1.0]),
            padding: Insets::all(random.pick(&[0.0, 0.0, 9.0])),
            ..BoxStyle::default()
        };
        let (list, _) = list(&mut stage, &all, style);
        let place = stage.tree().scrolled(list).unwrap();
        stage.draw();
        stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
        for step in 0..12 {
            let kind = random.below(13);
            let note = format!("seed {seed}, step {step}, kind {kind}");
            let len = all.with(Vec::len);
            match kind {
                0..=2 => stage.wheel(random.pick(&[1.0, -1.0, 7.0, -30.0])),
                3 => stage.fingers(random.pick(&[3.7, -11.2, 5000.0]), Duration::ZERO),
                4 => {
                    let position = random.below(101) as f32 / 100.0;
                    stage.tree().scroll_to(list, position).unwrap();
                }
                5 => stage.tree().show_row(list, random.below(800)).unwrap(),
                6 => all.update(|all| {
                    let at = random.below(len + 1);
                    let height = random.pick(heights);
                    all.insert(at, Item { id: next, height });
                    next += 1;
                }),
                7 => all.update(|all| {
                    let at = random.below(len + 1);
                    all.drain(at..(at + random.below(30)).min(len));
                }),
                8 => {
                    let keep = random.pick(&[2, 3, 50]);
                    all.update(|all| all.retain(|item| item.id % keep == 0));
                }
                9 => all.update(|all| all.reverse()),
                10 => all.update(|all| {
                    for item in all.iter_mut() {
                        item.height = random.pick(heights);
                    }
                }),
                11 => {
                    let size = random.pick(&[(120, 90), (80, 200)]);
                    let scale = random.pick(&[scale, 1.0, 1.6]);
                    let viewport = Viewport::new(size.0, size.1, scale).unwrap();
                    stage.view.set_viewport(viewport);
                }
                _ => {
                    for _ in 0..random.below(20) {
                        stage.draw();
                    }
                }
            }
            if random.below(2) == 0 {
                stage.rest();
                compare_with_new(&mut stage, list, &all, style, &note);
            } else {
                stage.draw();
            }
            assert!(stage.tree().take_errors().is_empty(), "{note}");
            let Scrolled { position, page, .. } = place.get();
            assert!((0.0..=1.0).contains(&position) && page > 0.0, "{note}");
            // Rows without a height count as 1 pixel, so there can be many.
            let most = 2 * stage.view.viewport().physical_size().1 as usize + 20;
            assert!(stage.view.tree().len() < most, "{note}");
        }
    }
}

#[test]
fn the_scrollbar_never_goes_back_on_the_way_down() {
    for seed in 0..20 {
        let random = &mut Random(seed);
        let mut stage = Stage::new(200, 300, 1.6);
        let count = random.pick(&[12, 60, 400]);
        let heights = (0..count).map(|_| random.pick(&[4.0, 30.0, 170.0]));
        let all = stage.runtime.signal(items(heights));
        let gap = random.pick(&[0.0, 5.0]);
        let (list, _) = list(
            &mut stage,
            &all,
            BoxStyle {
                gap,
                ..BoxStyle::default()
            },
        );
        let place = stage.tree().scrolled(list).unwrap();
        stage.rest();
        stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
        let mut last = place.get();
        assert_eq!(last.position, 0.0);
        while last.position < 1.0 {
            stage.fingers(3.0, Duration::ZERO);
            stage.draw();
            let new = place.get();
            assert!(new.position > last.position, "{last:?} {new:?}");
            // It does not jump ahead either: 3 pixels are never more than one row.
            let most = if count == 12 { 0.4 } else { 0.05 };
            assert!(new.position - last.position < most, "{last:?} {new:?}");
            last = new;
        }
        // Whoever drags it finds it where they put it.
        for part in [0.1, 0.25, 0.5, 0.77, 0.9, 0.33] {
            stage.tree().scroll_to(list, part).unwrap();
            stage.rest();
            let found = place.get().position;
            // One pixel of a low row is a lot if there are only a few.
            let most = if count == 12 { 0.1 } else { 0.03 };
            assert!((found - part).abs() < most, "{part} {found}, seed {seed}");
        }
    }
}

#[test]
fn what_can_be_seen_stays_when_other_items_change() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(1000));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    stage.draw();
    let new = |id| Item { id, height: 50.0 };
    // At the start, the new one can be seen.
    all.update(|all| all.insert(0, new(5000)));
    stage.rest();
    assert_eq!(stage.top(built.row(5000)), 0.0);
    // From below, so that it is the first one that can be seen.
    stage.tree().scroll_to(list, 1.0).unwrap();
    stage.rest();
    stage.tree().show_row(list, 501).unwrap();
    stage.rest();
    assert_eq!(stage.top(built.row(500)), 0.0);
    let row = built.row(500);
    all.update(|all| all.insert(3, new(5001)));
    stage.rest();
    assert_eq!((stage.top(row), built.row(500)), (0.0, row));
    // Those above get higher, and it stays too.
    all.update(|all| {
        all.iter_mut()
            .for_each(|item| item.height += item.id as f32 % 7.0)
    });
    stage.rest();
    assert_eq!((stage.top(row), built.row(500)), (0.0, row));
    // A filter keeps the first one that is left where it was.
    let next = stage.top(built.row(502));
    all.update(|all| all.retain(|item| item.id % 6 == 4));
    stage.rest();
    assert_eq!(stage.top(built.row(502)), next);
    // If nothing is left, what comes next takes its place.
    all.update(|all| all.retain(|item| !(400..700).contains(&item.id)));
    stage.rest();
    // 700 is the first one after the gap, and 706 the next.
    let top = stage.top(built.row(706));
    assert!((-25.0..=25.0).contains(&top), "{top}");
    // Back to everything.
    all.set(plain(1000));
    stage.rest();
    assert_eq!(stage.top(built.row(706)), top);
}

#[test]
fn a_row_with_the_focus_stays_and_the_others_go() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(1000));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    stage.draw();
    stage.input(Input::Active(true));
    let row = built.row(4);
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    stage.tree().set_focusable(row, true).unwrap();
    stage
        .tree()
        .on_click(row, move || count.set(count.get() + 1))
        .unwrap();
    stage.key(KeyCode::Tab);
    assert_eq!(stage.view.tree().focused(), Some(row));
    stage.tree().scroll_to(list, 0.5).unwrap();
    stage.rest();
    assert_eq!(stage.view.tree().focused(), Some(row));
    assert!(!stage.view.tree().contains(built.row(5)));
    let picture = stage.picture();
    let row_color = Color::rgb(4, 0, 9);
    let is_drawn = |shape: &Shape| matches!(shape, Shape::Box(b) if b.background == row_color);
    assert!(!picture.iter().any(|(shape, _)| is_drawn(shape)));
    // It still gets the keys.
    stage.key(KeyCode::Enter);
    assert_eq!(pressed.get(), 1);
    // A change of the items does not take it away either, if its own is still there.
    all.update(|all| all.retain(|item| item.id % 2 == 0));
    stage.rest();
    assert_eq!(stage.view.tree().focused(), Some(row));
    // It is the same one when it comes back.
    stage.tree().focus(Some(row)).unwrap();
    stage.rest();
    assert_eq!((built.row(4), stage.top(row)), (row, 0.0));
    stage.tree().scroll_to(list, 0.5).unwrap();
    stage.rest();
    stage.tree().focus(None).unwrap();
    stage.rest();
    assert!(!stage.view.tree().contains(row));
}

#[test]
fn tab_goes_through_rows_that_cannot_be_seen_yet() {
    let mut stage = Stage::new(200, 100, 1.0);
    let all = stage.runtime.signal(plain(40));
    let tree = stage.view.tree_mut();
    let list = tree
        .add(
            tree.root(),
            BoxStyle {
                grow: 1.0,
                ..BoxStyle::default()
            },
        )
        .unwrap();
    let row = |tree: &mut Tree, row, item: &Derived<Item>| {
        tree.set_focusable(row, true)?;
        tree.set(row, Property::Height, Length::Px(20.0))?;
        tree.set_name(row, Some(&item.with(|item| item.id.to_string())))
    };
    tree.bind_long_list(list, all.map(Vec::clone), |item| item.id, row)
        .unwrap();
    stage.draw();
    stage.input(Input::Active(true));
    for wanted in 0..40 {
        stage.key(KeyCode::Tab);
        stage.rest();
        let focused = stage.view.tree().focused().unwrap();
        let name = stage.view.tree().name(focused).unwrap();
        assert_eq!(name, Some(&*wanted.to_string()));
        let top = stage.top(focused);
        assert!((0.0..=80.0).contains(&top), "row {wanted} is at {top}");
    }
    stage.input(Input::Modifiers(Modifiers::SHIFT));
    for wanted in (0..39).rev() {
        stage.key(KeyCode::Tab);
        stage.rest();
        let focused = stage.view.tree().focused().unwrap();
        let name = stage.view.tree().name(focused).unwrap();
        assert_eq!(name, Some(&*wanted.to_string()));
    }
}

#[test]
fn rows_that_scroll_in_and_out_do_not_move() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(100));
    let tree = stage.view.tree_mut();
    let list = tree
        .add(
            tree.root(),
            BoxStyle {
                grow: 1.0,
                ..BoxStyle::default()
            },
        )
        .unwrap();
    let rows = Rc::new(RefCell::new(HashMap::new()));
    let known = Rc::clone(&rows);
    let row = move |tree: &mut Tree, row, item: &Derived<Item>| {
        known.borrow_mut().insert(item.with(|item| item.id), row);
        tree.set(row, Property::Height, Length::Px(20.0))?;
        tree.enter_from(row, Property::Opacity, 0.0, QUICK)?;
        tree.leave_to(row, Property::Opacity, 0.0, QUICK)?;
        tree.animate_place(row, QUICK)
    };
    tree.bind_long_list(list, all.map(Vec::clone), |item| item.id, row)
        .unwrap();
    stage.draw();
    assert!(!stage.view.is_moving(), "nothing is new when a list opens");
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    let count = stage.view.tree().len();
    stage.fingers(100.0, Duration::ZERO);
    stage.draw();
    assert!(
        !stage.view.is_moving(),
        "scrolling is no motion of the rows"
    );
    // Those above are gone, and nothing of them can be seen.
    assert!(stage.view.tree().len() <= count + 2);
    // One that is new moves in, and the others make room.
    all.update(|all| {
        all.insert(
            7,
            Item {
                id: 500,
                height: 20.0,
            },
        )
    });
    stage.draw();
    assert!(stage.view.is_moving());
    let (new, next) = (rows.borrow()[&500], rows.borrow()[&7]);
    assert_eq!((stage.top(new), stage.top(next)), (40.0, 40.0));
    stage.after(ms(100));
    assert_eq!(stage.top(next), 50.0);
    stage.rest();
    assert_eq!(stage.top(next), 60.0);
    // One that is removed fades out.
    all.update(|all| all.retain(|item| item.id != 500));
    stage.draw();
    assert!(!stage.view.tree().contains(new));
    assert!(stage.view.is_moving());
    // Everything ends when it scrolls away.
    stage.fingers(900.0, Duration::ZERO);
    stage.draw();
    stage.after(ms(200));
    stage.draw();
    assert!(!stage.view.is_moving());
}

/// A page of 1000 pixels in a view of 200.
fn page(stage: &mut Stage) -> (ElementId, Vec<ElementId>) {
    let tree = stage.view.tree_mut();
    let style = BoxStyle {
        grow: 1.0,
        height: Length::Px(0.0),
        direction: Direction::Column,
        ..BoxStyle::default()
    };
    let page = tree.add(tree.root(), style).unwrap();
    tree.set_scrollable(page, true).unwrap();
    let part = BoxStyle {
        height: Length::Px(100.0),
        ..BoxStyle::default()
    };
    let parts = (0..10).map(|_| tree.add(page, part).unwrap()).collect();
    stage.draw();
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    stage.input(Input::Active(true));
    (page, parts)
}

#[test]
fn a_page_scrolls_without_a_layout() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (area, parts) = page(&mut stage);
    let place = stage.tree().scrolled(area).unwrap();
    stage.draw();
    assert_eq!(stage.top(parts[9]), 900.0, "nothing gives way");
    let expected = Scrolled {
        position: 0.0,
        page: 0.2,
        height: 200.0,
    };
    assert_eq!(place.get(), expected);
    let before = stage.view.counters();
    stage.wheel(2.0);
    stage.rest();
    assert_eq!(stage.top(parts[0]), -120.0);
    assert_eq!(stage.view.counters().layouts, before.layouts);
    assert_eq!(place.get().position, 0.15);
    // What is under the pointer is what can be seen there.
    let clicked = Rc::new(Cell::new(false));
    let click = Rc::clone(&clicked);
    stage
        .tree()
        .on_click(parts[1], move || click.set(true))
        .unwrap();
    stage.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    stage.input(Input::ButtonUp(Button::Primary));
    assert!(clicked.get());
    // It ends where the content does, and follows when there is less of it.
    stage.wheel(100.0);
    stage.rest();
    assert_eq!((stage.top(parts[9]), place.get().position), (100.0, 1.0));
    for part in &parts[5..] {
        stage.tree().remove(*part).unwrap();
    }
    stage.rest();
    assert_eq!(stage.top(parts[4]), 100.0);
    for part in &parts[1..5] {
        stage.tree().remove(*part).unwrap();
    }
    stage.rest();
    assert_eq!(stage.top(parts[0]), 0.0);
    assert_eq!((place.get().position, place.get().page), (0.0, 1.0));
}

#[test]
fn a_place_can_be_chosen_before_the_layout() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (area, parts) = page(&mut stage);
    let part = *stage.view.tree().style(parts[0]).unwrap();
    // As in a conversation: a new part, and it can be seen.
    let new = stage.tree().add(area, part).unwrap();
    stage.tree().scroll_to(area, 1.0).unwrap();
    stage.draw();
    assert_eq!(stage.top(new), 100.0);
    assert!(!stage.after(ms(16)));
    // What somebody does later counts.
    stage.tree().scroll_to(area, 1.0).unwrap();
    stage.wheel(-1.0);
    stage.rest();
    assert_eq!(stage.top(new), 160.0);
    // Also in an area that nobody has seen yet.
    let mut stage = Stage::new(200, 200, 1.0);
    let root = stage.view.tree().root();
    let tree = stage.tree();
    let column = BoxStyle {
        direction: Direction::Column,
        grow: 1.0,
        ..BoxStyle::default()
    };
    let area = tree.add(root, column).unwrap();
    tree.set_scrollable(area, true).unwrap();
    tree.scroll_to(area, 0.5).unwrap();
    let parts: Vec<_> = (0..10).map(|_| tree.add(area, part).unwrap()).collect();
    stage.draw();
    assert_eq!(stage.top(parts[4]), 0.0);
}

#[test]
fn the_start_can_be_reached_wherever_the_content_is() {
    for justify in [
        Justify::Start,
        Justify::Center,
        Justify::End,
        Justify::SpaceBetween,
    ] {
        let mut stage = Stage::new(200, 200, 1.6);
        let (area, parts) = page(&mut stage);
        let place = stage.tree().scrolled(area).unwrap();
        stage.tree().set(area, Property::Justify, justify).unwrap();
        stage.draw();
        assert_eq!(stage.top(parts[0]), 0.0, "{justify:?} shows the start");
        assert_eq!((place.get().position, place.get().page), (0.0, 0.2));
        stage.tree().scroll_to(area, 0.5).unwrap();
        stage.draw();
        assert_eq!(stage.top(parts[4]), 0.0, "{justify:?}");
        stage.wheel(1000.0);
        stage.rest();
        assert_eq!((stage.top(parts[9]), place.get().position), (100.0, 1.0));
        stage.wheel(-1000.0);
        stage.rest();
        assert_eq!((stage.top(parts[0]), place.get().position), (0.0, 0.0));
        // Content that fits is where it should be.
        for part in &parts[1..] {
            stage.tree().remove(*part).unwrap();
        }
        stage.rest();
        let top = match justify {
            Justify::Center => 50.0,
            Justify::End => 100.0,
            _ => 0.0,
        };
        assert_eq!((stage.top(parts[0]), place.get().page), (top, 1.0));
    }
}

#[test]
fn whoever_sees_the_start_sees_it_at_every_scale() {
    let mut stage = Stage::new(200, 200, 1.6);
    let (area, parts) = page(&mut stage);
    let tree = stage.tree();
    tree.set(area, Property::Justify, Justify::End).unwrap();
    for part in &parts {
        let height = Length::Px(77.7);
        tree.set(*part, Property::Height, height).unwrap();
    }
    for step in 0..40 {
        let scale = 1.0 + f64::from(step * 13 % 40) / 17.0;
        stage
            .view
            .set_viewport(Viewport::new(200, 200, scale).unwrap());
        stage.draw();
        let top = stage.top(parts[0]);
        assert!((0.0..1.0).contains(&(top + 0.01)), "{top} at scale {scale}");
    }
}

#[test]
fn a_row_scrolls_too() {
    let mut stage = Stage::new(200, 200, 1.0);
    let root = stage.view.tree().root();
    let tree = stage.tree();
    let style = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let area = tree.add(root, style).unwrap();
    tree.set_scrollable(area, true).unwrap();
    let column = BoxStyle {
        direction: Direction::Column,
        width: Length::Px(200.0),
        shrink: 0.0,
        ..BoxStyle::default()
    };
    let column = tree.add(area, column).unwrap();
    let text = "What is too wide for the area goes on in the next line.";
    let label = tree.add_label(column, text, TextStyle::default()).unwrap();
    let part = BoxStyle {
        height: Length::Px(100.0),
        ..BoxStyle::default()
    };
    let last = (0..7).map(|_| tree.add(column, part).unwrap()).last();
    stage.draw();
    let bounds = stage.view.bounds(label).unwrap();
    assert!(bounds.width <= 200.0 && bounds.height > 30.0, "{bounds:?}");
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    stage.wheel(1000.0);
    stage.rest();
    assert_eq!(stage.top(last.unwrap()), 100.0);
    assert_eq!(stage.top(label), 200.0 - 700.0 - bounds.height);
    // It follows when the content gets higher.
    stage.tree().set(column, Property::Gap, 10.0).unwrap();
    stage.rest();
    stage.wheel(1000.0);
    stage.rest();
    assert_eq!(stage.top(last.unwrap()), 100.0);
    assert_eq!(stage.top(label), 200.0 - 770.0 - bounds.height);
}

#[test]
fn scrolling_ends_at_the_same_place_at_every_rate() {
    let run = |steps: &[u64], start: &dyn Fn(&mut Stage)| {
        let mut stage = Stage::new(200, 200, 1.6);
        let (_, parts) = page(&mut stage);
        start(&mut stage);
        let mut frames = 0;
        let mut last = 0.0;
        while stage.view.is_moving() {
            stage.after(ms(steps[frames % steps.len()]));
            let top = stage.top(parts[0]);
            assert!(top <= last, "it never goes back");
            (last, frames) = (top, frames + 1);
            assert!(frames < 3000);
        }
        assert!(!stage.after(ms(500)), "it sleeps afterwards");
        last
    };
    let wheel = |stage: &mut Stage| {
        for _ in 0..3 {
            stage.wheel(1.0);
            stage.after(ms(48));
        }
    };
    let fingers = |stage: &mut Stage| {
        for time in 1..=6 {
            stage.fingers(9.0, ms(time * 8));
        }
        stage.input(Input::ScrollEnd(ms(56)));
    };
    for start in [&wheel as &dyn Fn(&mut Stage), &fingers] {
        let expected = run(&[16], start);
        for steps in [&[8][..], &[1], &[100], &[3, 70, 16, 5000]] {
            assert_eq!(run(steps, start), expected);
        }
    }
    // Three steps of 60 pixels, however quickly they follow each other.
    assert_eq!(run(&[16], &wheel), -180.0);
    // 9 pixels in 8 ms are 1125 in a second, for about a third of one.
    let way = run(&[16], &fingers) + 54.0;
    assert!((way + 1125.0 * 0.325).abs() < 1.0, "{way}");
}

#[test]
fn fingers_that_rest_or_come_back_stop_it() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (_, parts) = page(&mut stage);
    let fling = |stage: &mut Stage, end: u64| {
        for time in 1..=6 {
            stage.fingers(9.0, ms(time * 8));
        }
        stage.input(Input::ScrollEnd(ms(end)));
        stage.draw();
    };
    fling(&mut stage, 200);
    assert!(!stage.view.is_moving(), "they rested before");
    assert_eq!(stage.top(parts[0]), -54.0);
    fling(&mut stage, 50);
    stage.draw();
    assert!(stage.view.is_moving());
    stage.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    let top = stage.top(parts[0]);
    stage.draw();
    assert!(!stage.view.is_moving());
    assert_eq!(stage.top(parts[0]), top);
    stage.input(Input::ButtonUp(Button::Primary));
    // It ends at once at the end of the content.
    for _ in 0..8 {
        fling(&mut stage, 50);
    }
    stage.after(ms(200));
    stage.after(ms(200));
    stage.after(ms(200));
    assert_eq!(stage.top(parts[9]), 100.0);
    assert!(!stage.view.is_moving());
    // A slow movement does not go on.
    stage.fingers(-0.2, ms(1000));
    stage.fingers(-0.2, ms(1020));
    stage.input(Input::ScrollEnd(ms(1025)));
    stage.draw();
    assert!(!stage.view.is_moving());
}

#[test]
fn low_rows_after_high_ones_come_in_few_rounds() {
    let mut stage = Stage::new(200, 330, 1.0);
    let heights = std::iter::repeat_n(900.0, 60).chain(std::iter::repeat_n(1.0, 3000));
    let all = stage.runtime.signal(items(heights));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    // So it expects others to be high too.
    for row in 0..60 {
        stage.tree().show_row(list, row).unwrap();
        stage.draw();
    }
    // More than 24 rounds for one frame would fail here.
    stage.tree().show_row(list, 2000).unwrap();
    stage.draw();
    assert_eq!(stage.top(built.row(1999)), 329.0 - 1.0);
}

#[test]
fn a_position_is_found_whatever_the_heights_are() {
    let mut stage = Stage::new(200, 300, 1.0);
    let random = &mut Random(4);
    // Whole parts of the list are high or low, so an estimate can be far off.
    let heights = (0..60_000).map(|row| match row / 5000 % 3 {
        0 => 2.0,
        1 => 500.0,
        _ => random.pick(&[4.0, 30.0, 170.0]),
    });
    let all = stage.runtime.signal(items(heights));
    let (list, _) = list(&mut stage, &all, BoxStyle::default());
    let place = stage.tree().scrolled(list).unwrap();
    stage.draw();
    for step in 0..100 {
        let position = (step * 37 % 100) as f32 / 100.0 + 0.003;
        stage.tree().scroll_to(list, position).unwrap();
        // An application shows a frame after some of these rounds, and goes on with the next one.
        let mut rounds = 0;
        while stage.view.arrange(stage.now, &mut stage.fonts) {
            stage.view.tree_mut().update();
            rounds += 1;
            assert!(rounds < 45, "{position}");
        }
        let found = place.get().position;
        assert!((found - position).abs() < 0.0001, "{found}, not {position}");
    }
}

#[test]
fn a_short_list_that_is_turned_around_has_all_its_rows() {
    let style = BoxStyle {
        gap: 6.3,
        padding: Insets::all(9.0),
        ..BoxStyle::default()
    };
    for count in 6..14 {
        for at in 0..count {
            let mut stage = Stage::new(120, 200, 1.6);
            let all = stage.runtime.signal(plain(count));
            let (list, _) = list(&mut stage, &all, style);
            stage.tree().scroll_to(list, 1.0).unwrap();
            stage.rest();
            let new = Item {
                id: 99,
                height: 20.0,
            };
            all.update(|all| all.insert(at, new));
            stage.rest();
            // The same numbers are wanted as before, but the rows are others.
            all.update(|all| all.reverse());
            stage.rest();
            stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
            stage.wheel(-1.0);
            stage.rest();
            compare_with_new(&mut stage, list, &all, style, &format!("{count} {at}"));
        }
    }
}

#[test]
fn a_row_that_is_held_stays() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(1000));
    let (_, built) = list(&mut stage, &all, BoxStyle::default());
    stage.draw();
    let row = built.row(2);
    let presses = Rc::new(RefCell::new(Vec::new()));
    let known = Rc::clone(&presses);
    let note = move |event: &Event| {
        if let Event::Press(..) | Event::Release(..) | Event::Cancel = event {
            known.borrow_mut().push(*event);
        }
        Reply::Pass
    };
    stage.tree().on_event(row, note).unwrap();
    stage.input(Input::PointerMove { x: 9.0, y: 45.0 });
    stage.input(Input::ButtonDown(Button::Primary, Duration::ZERO));
    stage.fingers(5000.0, Duration::ZERO);
    stage.rest();
    assert!(stage.view.tree().contains(row));
    assert_eq!(stage.top(built.row(250)), 0.0);
    // So it learns that the button is up, and can go.
    stage.input(Input::ButtonUp(Button::Primary));
    assert!(matches!(
        presses.borrow()[..],
        [Event::Press(..), Event::Release(..)]
    ));
    stage.fingers(1.0, Duration::ZERO);
    stage.rest();
    assert!(!stage.view.tree().contains(row));
}

#[test]
fn no_distance_is_too_far() {
    let far = [f32::MAX, 1e18, 1e10, f32::INFINITY, f32::NAN];
    for by in far.into_iter().flat_map(|by| [by, -by]) {
        for has_steps in [false, true] {
            for is_list in [false, true] {
                let mut stage = Stage::new(200, 200, 1.0);
                let all = stage.runtime.signal(plain(100_000));
                let (area, _) = match is_list {
                    true => list(&mut stage, &all, BoxStyle::default()),
                    false => (page(&mut stage).0, Built::default()),
                };
                let place = stage.tree().scrolled(area).unwrap();
                stage.draw();
                stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
                // From the start and from the middle.
                for position in [0.0, 0.5] {
                    stage.tree().scroll_to(area, position).unwrap();
                    stage.rest();
                    match has_steps {
                        true => stage.wheel(by),
                        false => {
                            stage.fingers(by, ms(8));
                            stage.fingers(by, ms(16));
                            stage.input(Input::ScrollEnd(ms(17)));
                        }
                    }
                    stage.rest();
                    let at = place.get().position;
                    let to = match by {
                        by if !by.is_finite() => position,
                        by if by > 0.0 => 1.0,
                        _ => 0.0,
                    };
                    let context = format!("{by} {has_steps} {is_list} {position}");
                    assert!((at - to).abs() < 0.001, "{at}, not {to}: {context}");
                }
            }
        }
    }
}

#[test]
fn nothing_flies_past_its_end() {
    // A page that loses its lower half while it glides.
    for wait in 1..8 {
        let mut stage = Stage::new(200, 200, 1.0);
        let (_, parts) = page(&mut stage);
        stage.draw();
        stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
        stage.wheel(13.0);
        (0..wait).for_each(|_| stage.draw());
        for part in &parts[5..] {
            stage.tree().remove(*part).unwrap();
        }
        while {
            stage.draw();
            stage.view.is_moving()
        } {
            assert!(stage.top(parts[4]) >= 100.0, "{wait}");
        }
        assert_eq!(stage.top(parts[4]), 100.0);
    }
    // A list that finds its end while it glides.
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(1000));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    stage.tree().scroll_to(list, 0.95).unwrap();
    stage.rest();
    stage.wheel(30.0);
    while {
        stage.draw();
        stage.view.is_moving()
    } {
        let last = built.rows.borrow().get(&999).copied();
        assert!(last.is_none_or(|last| stage.top(last) >= 180.0));
    }
    assert_eq!(stage.top(built.row(999)), 180.0);
}

#[test]
fn a_quick_wheel_stops_at_the_end() {
    for steps in [20.0, 50.0, 100.0, 400.0, 1000.0, 30_000.0] {
        for (from, to) in [(0.0, 1.0), (0.9, 1.0), (1.0, 0.0), (0.1, 0.0)] {
            let mut stage = Stage::new(200, 200, 1.0);
            let all = stage.runtime.signal(plain(1000));
            let (list, _) = list(&mut stage, &all, BoxStyle::default());
            let place = stage.tree().scrolled(list).unwrap();
            stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
            stage.tree().scroll_to(list, from).unwrap();
            stage.rest();
            stage.wheel(if from < to { steps } else { -steps });
            let mut before = place.get().position;
            while {
                stage.draw();
                stage.view.is_moving()
            } {
                let now = place.get().position;
                let is_back = if from < to {
                    now < before
                } else {
                    now > before
                };
                // Heights are not known yet there, so a little is fine.
                assert!(
                    !is_back || (now - before).abs() < 0.002,
                    "{steps} {from}: {before} {now}"
                );
                before = now;
            }
            // 19,800 pixels in all.
            let can_reach = steps * 60.0 > (from - to).abs() * 19_800.0 + 500.0;
            assert!(
                !can_reach || place.get().position == to,
                "{steps} {from}: {before}"
            );
        }
    }
}

#[test]
fn a_row_can_replace_the_list() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(50));
    let tree = stage.view.tree_mut();
    let style = BoxStyle {
        grow: 1.0,
        ..BoxStyle::default()
    };
    let list = tree.add(tree.root(), style).unwrap();
    let others = all.map(Vec::clone);
    let others = Rc::new(others);
    let row = move |tree: &mut Tree, row, item: &Derived<Item>| {
        if item.with(|item| item.id) == 3 {
            let others = Rc::clone(&others);
            let high = |tree: &mut Tree, row, _: &Derived<Item>| {
                tree.set(row, Property::Height, Length::Px(50.0))
            };
            return tree.bind_long_list(list, move || others(), |item| item.id, high);
        }
        tree.set(row, Property::Height, Length::Px(20.0))
    };
    tree.bind_long_list(list, all.map(Vec::clone), |item| item.id, row)
        .unwrap();
    stage.rest();
    assert_eq!(tops(&stage, list)[..5], [0.0, 50.0, 100.0, 150.0, 200.0]);
    assert_eq!(stage.view.tree().children(list).unwrap().len(), 6);
}

#[test]
fn nothing_glides_if_motion_is_reduced() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (_, parts) = page(&mut stage);
    // It can be turned off while something moves.
    stage.wheel(1.0);
    stage.draw();
    stage.draw();
    assert!(stage.view.is_moving());
    stage.runtime.reduce_motion(true);
    stage.draw();
    assert!(!stage.view.is_moving());
    assert_eq!(stage.top(parts[0]), -60.0);
    stage.wheel(1.0);
    stage.draw();
    assert!(!stage.view.is_moving());
    assert_eq!(stage.top(parts[0]), -120.0);
    // Fingers move it, and nothing follows when they are lifted.
    for time in 1..=6 {
        stage.fingers(9.0, ms(time * 8));
    }
    stage.input(Input::ScrollEnd(ms(50)));
    stage.draw();
    assert!(!stage.view.is_moving());
    assert_eq!(stage.top(parts[0]), -174.0);
    // What gets the focus is there at once too.
    stage.input(Input::PointerLeave);
    stage.tree().set_focusable(parts[6], true).unwrap();
    stage.key(KeyCode::Tab);
    stage.draw();
    assert!(!stage.view.is_moving());
    assert_eq!(stage.top(parts[6]), 96.0);
    // The row of a list too, although it does not exist before the layout.
    let mut stage = Stage::new(200, 200, 1.0);
    stage.runtime.reduce_motion(true);
    let all = stage.runtime.signal(plain(1000));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    let chosen = stage.runtime.signal(None);
    let items = all.clone();
    let tree = stage.tree();
    tree.choose_with_keys(list, move || items.get(), |item: &Item| item.id, &chosen)
        .unwrap();
    stage.draw();
    stage.key(KeyCode::Tab);
    for _ in 0..12 {
        stage.key(KeyCode::Down);
    }
    stage.draw();
    assert!(!stage.view.is_moving());
    let row = built.row(chosen.get().unwrap());
    assert_eq!(stage.top(row), 180.0);
}

#[test]
fn only_the_last_movements_of_fingers_count() {
    let far = |before: &[(u64, f32)], by: f32| {
        let mut stage = Stage::new(200, 200, 1.0);
        let all = stage.runtime.signal(plain(1000));
        let (_, built) = list(&mut stage, &all, BoxStyle::default());
        stage.draw();
        stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
        for (time, by) in before {
            stage.fingers(*by, ms(*time));
        }
        for time in 0..=5 {
            stage.fingers(by, ms(1000 + time * 8));
        }
        stage.draw();
        let place = |stage: &Stage| {
            let rows = built.rows.borrow();
            let row = |id: &u32| rows.get(id).filter(|row| stage.view.tree().contains(**row));
            let first = (0..1000).find(|id| row(id).is_some()).unwrap();
            first as f32 * 20.0 - stage.top(rows[&first])
        };
        let start = place(&stage);
        stage.input(Input::ScrollEnd(ms(1045)));
        stage.rest();
        place(&stage) - start
    };
    let way = far(&[], 9.0);
    assert!((way - 1125.0 * 0.325).abs() < 1.5, "{way}");
    // Slow ones before, without a pause that is long enough to forget them all.
    let slow: Vec<_> = (0..50).map(|step| (500 + step * 10, 0.1)).collect();
    assert!(far(&slow, 9.0) > way / 3.0);
    // Nobody can follow what is faster than 8000 pixels in a second.
    let way = far(&[], 300.0);
    assert!((way - 8000.0 * 0.325).abs() < 1.5, "{way}");
}

#[test]
fn movements_that_waited_count_as_the_last_of_them() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (_, parts) = page(&mut stage);
    for time in [8, 24, 40] {
        // The second one comes before anybody asked for the first one.
        for time in [time, time + 8] {
            stage.view.input(Input::Scroll(Scroll {
                y: 9.0,
                time: ms(time),
                ..Scroll::default()
            }));
        }
        while let Some(call) = stage.view.next_call(true, &mut Fonts::without_system()) {
            let answer = call.run();
            stage.view.answer(answer);
        }
    }
    // 47 ms after the last one, and 55 ms after the one before.
    stage.input(Input::ScrollEnd(ms(95)));
    stage.rest();
    let way = -stage.top(parts[0]) - 54.0;
    assert!((way - 1125.0 * 0.325).abs() < 1.5, "{way}");
}

#[test]
fn a_wheel_stops_what_goes_on_alone() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (_, parts) = page(&mut stage);
    for time in 1..=6 {
        stage.fingers(9.0, ms(time * 8));
    }
    stage.input(Input::ScrollEnd(ms(50)));
    stage.draw();
    stage.draw();
    let top = stage.top(parts[0]);
    assert!(top < -54.0 && stage.view.is_moving());
    // Two steps are two steps, also if the second one comes while the first one glides.
    stage.wheel(1.0);
    stage.draw();
    stage.draw();
    stage.wheel(1.0);
    stage.rest();
    assert!((stage.top(parts[0]) - (top - 120.0)).abs() <= 1.0);
}

#[test]
fn everything_around_the_focus_scrolls() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (_, parts) = page(&mut stage);
    let tree = stage.view.tree_mut();
    let inner = parts[5];
    tree.set_scrollable(inner, true).unwrap();
    tree.set(inner, Property::Direction, Direction::Column)
        .unwrap();
    let part = BoxStyle {
        height: Length::Px(50.0),
        ..BoxStyle::default()
    };
    let last = (0..6).map(|_| tree.add(inner, part).unwrap()).last();
    let last = last.unwrap();
    stage.draw();
    stage.tree().set_focusable(last, true).unwrap();
    stage.key(KeyCode::Tab);
    stage.rest();
    // At the end of the inner one, whose end is at the end of the outer one.
    assert_eq!(stage.top(last) - stage.top(inner), 50.0);
    let bottom = stage.top(last) + 50.0;
    assert!((190.0..=200.0).contains(&bottom), "{bottom}");
}

#[test]
fn what_is_higher_than_the_area_shows_its_nearest_end() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (_, parts) = page(&mut stage);
    let high = parts[4];
    stage
        .tree()
        .set(high, Property::Height, Length::Px(500.0))
        .unwrap();
    stage.draw();
    stage.tree().scroll_into_view(high).unwrap();
    stage.rest();
    let start = stage.top(high);
    assert!((0.0..10.0).contains(&start), "from above: {start}");
    // Whoever is inside of it stays there.
    stage.wheel(2.0);
    stage.rest();
    let inside = stage.top(high);
    stage.tree().scroll_into_view(high).unwrap();
    stage.rest();
    assert_eq!(stage.top(high), inside);
    stage.wheel(100.0);
    stage.rest();
    stage.tree().scroll_into_view(high).unwrap();
    stage.rest();
    let end = stage.top(high) + 500.0;
    assert!((190.0..=200.0).contains(&end), "from below: {end}");
}

#[test]
fn the_innermost_one_that_can_scrolls() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (_, parts) = page(&mut stage);
    let tree = stage.view.tree_mut();
    let inner = parts[0];
    tree.set_scrollable(inner, true).unwrap();
    tree.set(inner, Property::Direction, Direction::Column)
        .unwrap();
    let high = BoxStyle {
        height: Length::Px(130.0),
        ..BoxStyle::default()
    };
    let content = tree.add(inner, high).unwrap();
    stage.draw();
    stage.wheel(1.0);
    stage.rest();
    assert_eq!((stage.top(inner), stage.top(content)), (0.0, -30.0));
    stage.wheel(1.0);
    stage.rest();
    assert_eq!((stage.top(inner), stage.top(content)), (-60.0, -90.0));
    // A function can keep it for itself.
    stage
        .tree()
        .on_event(inner, |event| match event {
            Event::Scroll(..) => Reply::Stop,
            _ => Reply::Pass,
        })
        .unwrap();
    stage.wheel(1.0);
    stage.rest();
    assert_eq!(stage.top(inner), -60.0);
}

#[test]
fn keys_scroll_what_has_the_focus() {
    let mut stage = Stage::new(200, 200, 1.0);
    let (area, parts) = page(&mut stage);
    stage.key(KeyCode::Down);
    stage.rest();
    assert_eq!(stage.top(parts[0]), 0.0, "nothing has the focus");
    stage.tree().set_focusable(area, true).unwrap();
    stage.key(KeyCode::Tab);
    let mut press = |code| {
        stage.key(code);
        stage.rest();
        -stage.top(parts[0])
    };
    assert_eq!(press(KeyCode::Down), 40.0);
    assert_eq!(press(KeyCode::PageDown), 220.0);
    assert_eq!(press(KeyCode::Up), 180.0);
    assert_eq!(press(KeyCode::End), 800.0);
    assert_eq!(press(KeyCode::PageUp), 620.0);
    assert_eq!(press(KeyCode::Home), 0.0);
    // Keys that mean something else leave it alone.
    stage.input(Input::Modifiers(Modifiers::CTRL));
    stage.key(KeyCode::End);
    stage.input(Input::Modifiers(Modifiers::NONE));
    stage.rest();
    assert_eq!(stage.top(parts[0]), 0.0);
    // Held keys go on.
    stage.input(Input::KeyRepeat(Key {
        code: KeyCode::Down,
        latin: None,
    }));
    stage.rest();
    assert_eq!(stage.top(parts[0]), -40.0);
    // A shortcut comes first.
    let shortcut = Shortcut {
        modifiers: Modifiers::NONE,
        key: KeyCode::End,
    };
    stage.tree().on_shortcut(shortcut, || {});
    stage.key(KeyCode::End);
    stage.rest();
    assert_eq!(stage.top(parts[0]), -40.0);
    // What gets the focus can be seen, with the line around it.
    stage.tree().set_focusable(parts[6], true).unwrap();
    stage.key(KeyCode::Tab);
    stage.rest();
    assert_eq!(stage.top(parts[6]), 96.0);
}

#[test]
fn a_near_row_glides_into_view_and_a_far_one_is_there() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(1000));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    let chosen = stage.runtime.signal(None);
    let items = all.map(Vec::clone);
    let tree = stage.view.tree_mut();
    tree.choose_with_keys(list, items, |item: &Item| item.id, &chosen)
        .unwrap();
    stage.rest();
    chosen.set(Some(10));
    stage.draw();
    assert!(stage.view.is_moving());
    stage.rest();
    assert_eq!(stage.top(built.row(10)), 180.0);
    chosen.set(Some(9));
    stage.draw();
    assert!(!stage.view.is_moving(), "it can be seen already");
    chosen.set(Some(700));
    stage.draw();
    assert!(!stage.view.is_moving());
    assert_eq!(stage.top(built.row(700)), 180.0);
    chosen.set(Some(50));
    stage.draw();
    assert_eq!(stage.top(built.row(50)), 0.0);
    // Somebody who scrolls away is left alone, also when items change.
    stage.tree().scroll_to(list, 1.0).unwrap();
    stage.rest();
    all.update(|all| _ = all.remove(3));
    stage.rest();
    assert_eq!(stage.top(built.row(999)), 180.0);
    // One that does not exist yet can be chosen before.
    chosen.set(Some(5000));
    stage.rest();
    assert_eq!(stage.top(built.row(999)), 180.0);
    let new = Item {
        id: 5000,
        height: 20.0,
    };
    all.update(|all| all.insert(0, new));
    stage.rest();
    assert_eq!(stage.top(built.row(5000)), 0.0);
    // Another one with the same number is another one.
    stage.tree().scroll_to(list, 1.0).unwrap();
    stage.rest();
    all.update(|all| _ = all.remove(0));
    chosen.set(Some(0));
    stage.rest();
    assert_eq!(stage.top(built.row(0)), 0.0);
    // Only long lists have rows.
    let root = stage.view.tree().root();
    let refused = stage.tree().show_row(root, 1);
    assert_eq!(refused, Err(TreeError::CannotScroll));
    let refused = stage.tree().scroll_to(root, 1.0);
    assert_eq!(refused, Err(TreeError::CannotScroll));
}

#[test]
fn keys_choose_a_row() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(100));
    let (list, _) = list(&mut stage, &all, BoxStyle::default());
    let chosen = stage.runtime.signal(None);
    let items = all.map(Vec::clone);
    let tree = stage.view.tree_mut();
    tree.choose_with_keys(list, items, |item: &Item| item.id, &chosen)
        .unwrap();
    stage.rest();
    stage.input(Input::Active(true));
    stage.key(KeyCode::Tab);
    let mut press = |code| {
        stage.key(code);
        stage.rest();
        // It can always be seen.
        let first = tops(&stage, list);
        assert!(first.len() >= 12);
        chosen.get().unwrap()
    };
    assert_eq!(press(KeyCode::Down), 0);
    assert_eq!(press(KeyCode::Down), 1);
    assert_eq!(press(KeyCode::Up), 0);
    assert_eq!(press(KeyCode::Up), 0);
    assert_eq!(press(KeyCode::PageDown), 9);
    assert_eq!(press(KeyCode::PageDown), 18);
    assert_eq!(press(KeyCode::PageUp), 9);
    assert_eq!(press(KeyCode::End), 99);
    assert_eq!(press(KeyCode::Down), 99);
    assert_eq!(press(KeyCode::PageUp), 90);
    assert_eq!(press(KeyCode::Home), 0);
    // Who scrolled away comes back with the same key.
    stage.tree().scroll_to(list, 1.0).unwrap();
    stage.rest();
    stage.key(KeyCode::Home);
    stage.rest();
    assert_eq!(tops(&stage, list)[0], 0.0);
    // If the chosen one is gone, it starts again.
    all.update(|all| _ = all.remove(0));
    stage.key(KeyCode::Down);
    assert_eq!(chosen.get(), Some(1));
    all.set(Vec::new());
    stage.key(KeyCode::Down);
    stage.rest();
    assert_eq!(chosen.get(), Some(1));
}

#[test]
fn a_very_long_way_changes_nothing() {
    let mut stage = Stage::new(200, 200, 1.6);
    let all = stage.runtime.signal(plain(1_000_000));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    stage.draw();
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    // 1.5 million pixels without a jump: each time a bit less than two pages.
    for _ in 0..2500 {
        stage.fingers(380.0, Duration::ZERO);
        stage.draw();
    }
    // 950,000 logical pixels are 47,500 rows.
    assert_eq!(stage.top(built.row(47_500)), 0.0);
    compare_with_new(&mut stage, list, &all, BoxStyle::default(), "far away");
}

#[test]
fn rows_that_fail_leave_an_empty_place() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(30));
    let panics = Rc::new(Cell::new(false));
    let tree = stage.view.tree_mut();
    let list = tree
        .add(
            tree.root(),
            BoxStyle {
                grow: 1.0,
                ..BoxStyle::default()
            },
        )
        .unwrap();
    let is_bad = Rc::clone(&panics);
    let row = move |tree: &mut Tree, row, item: &Derived<Item>| {
        let id = item.with(|item| item.id);
        assert!(!(is_bad.get() && id == 25), "on purpose");
        let height = if id == 3 { f32::NAN } else { 20.0 };
        tree.set(row, Property::Height, Length::Px(height))
    };
    tree.bind_long_list(list, all.map(Vec::clone), |item| item.id, row)
        .unwrap();
    stage.rest();
    let errors = stage.tree().take_errors();
    assert_eq!(errors.len(), 1);
    let refused = TreeError::InvalidStyle { property: "height" };
    assert!(matches!(errors[0].failure, Failure::Refused(error) if error == refused));
    assert_eq!(tops(&stage, list)[..5], [0.0, 20.0, 40.0, 80.0, 100.0]);
    // It does not try again until the items change.
    stage.input(Input::PointerMove { x: 9.0, y: 9.0 });
    stage.fingers(20.0, Duration::ZERO);
    stage.rest();
    assert!(stage.tree().take_errors().is_empty());
    // Two with the same key: the second one stays away. The bad one is not there now.
    all.update(|all| (all[3].id, all[5].id) = (99, 4));
    stage.rest();
    let errors = stage.tree().take_errors();
    let has = |error: &TreeError| {
        let mut all = errors.iter();
        all.any(|e| matches!(&e.failure, Failure::Refused(found) if found == error))
    };
    assert!(has(&TreeError::SameKey), "{errors:?}");
    assert_eq!(errors.len(), 1, "{errors:?}");
    let expected = [-20.0, 0.0, 20.0, 40.0, 60.0, 100.0];
    assert_eq!(tops(&stage, list)[..6], expected);
    // All get another chance when the items change.
    all.set(plain(30));
    stage.rest();
    let errors = stage.tree().take_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(tops(&stage, list)[..5], [-20.0, 0.0, 20.0, 60.0, 80.0]);
    // A panic leaves a list that goes on.
    panics.set(true);
    stage.tree().scroll_to(list, 1.0).unwrap();
    let result = catch_unwind(AssertUnwindSafe(|| stage.rest()));
    assert!(result.is_err());
    panics.set(false);
    all.update(|all| all[0].height = 21.0);
    stage.rest();
    assert_eq!(tops(&stage, list).last(), Some(&180.0));
    assert!(stage.view.tree().len() < 20);
}

#[test]
fn a_list_can_get_other_rows_or_none() {
    let mut stage = Stage::new(200, 200, 1.0);
    let all = stage.runtime.signal(plain(100));
    let (list, built) = list(&mut stage, &all, BoxStyle::default());
    stage.draw();
    let old = built.row(3);
    let tree = stage.view.tree_mut();
    let row = |tree: &mut Tree, row, _: &Derived<u8>| tree.set(row, Property::Grow, 1.0);
    tree.bind_long_list(list, || vec![1, 2, 3], |id| *id, row)
        .unwrap();
    stage.rest();
    assert!(!stage.view.tree().contains(old));
    // Rows without a height of their own still have a place.
    assert_eq!(stage.view.tree().children(list).unwrap().len(), 3);
    assert_eq!(tops(&stage, list), [0.0, 1.0, 2.0]);
    let tree = stage.view.tree_mut();
    let row =
        |tree: &mut Tree, row, _: &Derived<u8>| tree.set(row, Property::Height, Length::Px(30.0));
    tree.bind_list(list, || vec![1, 2], |id| *id, row).unwrap();
    tree.set(list, Property::Direction, Direction::Column)
        .unwrap();
    stage.rest();
    assert_eq!(tops(&stage, list), [0.0, 30.0]);
    stage.tree().remove(list).unwrap();
    stage.rest();
    assert_eq!(stage.view.tree().len(), 1);
}
