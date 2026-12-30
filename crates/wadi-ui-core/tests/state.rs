//! Signals, derived values and bindings: what runs, how often, in which order, and what is
//! left after a mistake.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Duration;

use allocations::live_bytes;
use wadi_ui_core::{
    BoxStyle, Color, Derived, ElementId, Failure, Fonts, Length, Property, Role, Runtime, Signal,
    TextStyle, Tree, TreeError, View, Viewport,
};

fn view(state: &Runtime) -> View {
    View::new(Viewport::new(200, 150, 1.0).unwrap(), state)
}

/// Adds an element whose width is bound, and notes every value that the closure returned.
fn log(tree: &mut Tree, value: impl Fn() -> i32 + 'static) -> Rc<RefCell<Vec<i32>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&log);
    let element = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let width = move || {
        let value = value();
        seen.borrow_mut().push(value);
        Length::Px(value as f32)
    };
    tree.bind(element, Property::Width, width).unwrap();
    log
}

fn is_deaf(tree: &mut Tree, signal: &Signal<i32>, log: &RefCell<Vec<i32>>) -> bool {
    let before = log.borrow().len();
    signal.update(|n| *n += 1000);
    tree.update();
    log.borrow().len() != before + 1
}

#[test]
fn many_changes_run_a_binding_once() {
    let state = Runtime::new();
    let mut view = view(&state);
    let (a, b) = (state.signal(1), state.signal(10));
    let sum = {
        let (a, b) = (a.clone(), b.clone());
        log(view.tree_mut(), move || a.get() + b.get())
    };
    assert_eq!(*sum.borrow(), [11]);
    // Also from within other closures, as if one event caused another.
    a.set(2);
    b.update(|b| {
        a.set(3);
        *b = 20;
        a.set(4);
    });
    assert_eq!(*sum.borrow(), [11], "nothing runs before the update");
    view.tree_mut().update();
    assert_eq!(*sum.borrow(), [11, 24]);
    view.tree_mut().update();
    assert_eq!(sum.borrow().len(), 2);
}

#[test]
fn an_equal_value_runs_nothing() {
    let state = Runtime::new();
    let mut view = view(&state);
    let signal = state.signal(5);
    let seen = log(view.tree_mut(), signal.map(|n| *n));
    signal.set(5);
    signal.update(|_| {});
    view.tree_mut().update();
    // It runs if the value changed and changed back, because nobody looked in between.
    assert_eq!(*seen.borrow(), [5]);
    // A derived value stops a change that makes no difference to it.
    let is_even = state.derived(signal.map(|n| n % 2 == 0));
    let even = log(view.tree_mut(), is_even.map(|even| i32::from(*even)));
    signal.set(7);
    view.tree_mut().update();
    assert_eq!((seen.borrow().len(), even.borrow().len()), (2, 1));
    signal.set(8);
    view.tree_mut().update();
    assert_eq!(*even.borrow(), [0, 1]);
}

#[test]
fn a_diamond_never_mixes_old_and_new_values() {
    let state = Runtime::new();
    let mut view = view(&state);
    let signal = state.signal(1);
    let computed = Rc::new(Cell::new(0));
    let times = Rc::clone(&computed);
    let double = state.derived(signal.map(move |n| {
        times.set(times.get() + 1);
        n * 2
    }));
    let deeper = state.derived(double.map(|n| n * 100));
    let both = {
        let (signal, double) = (signal.clone(), double.clone());
        log(view.tree_mut(), move || {
            signal.get() + double.get() + deeper.get()
        })
    };
    signal.set(2);
    signal.set(3);
    view.tree_mut().update();
    assert_eq!(*both.borrow(), [203, 609]);
    assert_eq!(computed.get(), 2, "once for each value that somebody read");
}

#[test]
fn derived_values_wait_until_somebody_reads_them() {
    let state = Runtime::new();
    let signal = state.signal(1);
    let computed = Rc::new(Cell::new(0));
    let times = Rc::clone(&computed);
    let derived = state.derived(signal.map(move |n| {
        times.set(times.get() + 1);
        n + 1
    }));
    signal.set(2);
    assert_eq!(computed.get(), 0);
    assert_eq!((derived.get(), derived.get()), (3, 3));
    assert_eq!(computed.get(), 1);
    signal.set(3);
    signal.set(4);
    assert_eq!(computed.get(), 1);
    assert_eq!(derived.get(), 5);
    assert_eq!(computed.get(), 2);
}

#[test]
fn a_value_that_is_no_longer_read_runs_nothing() {
    let state = Runtime::new();
    let mut view = view(&state);
    let (choice, a, b) = (state.signal(true), state.signal(1), state.signal(2));
    let seen = {
        let (choice, a, b) = (choice.clone(), a.clone(), b.clone());
        log(view.tree_mut(), move || {
            if choice.get() { a.get() } else { b.get() }
        })
    };
    b.set(20);
    view.tree_mut().update();
    assert_eq!(*seen.borrow(), [1]);
    choice.set(false);
    view.tree_mut().update();
    a.set(10);
    view.tree_mut().update();
    assert_eq!(*seen.borrow(), [1, 20]);
    assert!(!is_deaf(view.tree_mut(), &b, &seen));
}

#[test]
fn bindings_run_in_the_order_in_which_they_were_made() {
    let state = Runtime::new();
    let mut view = view(&state);
    let signal = state.signal(0);
    let order = Rc::new(RefCell::new(Vec::new()));
    let tree = view.tree_mut();
    let elements = [(); 20].map(|()| tree.add(tree.root(), BoxStyle::default()).unwrap());
    // Not the order of the elements, and connected again in each run.
    for (number, element) in elements.into_iter().rev().enumerate() {
        let order = Rc::clone(&order);
        let gap = signal.map(move |n| {
            order.borrow_mut().push(number);
            *n as f32
        });
        tree.bind(element, Property::Gap, gap).unwrap();
    }
    let expected: Vec<_> = (0..20).collect();
    for round in 0..3 {
        assert_eq!(*order.borrow(), expected, "round {round}");
        order.borrow_mut().clear();
        signal.update(|n| *n += 1);
        tree.update();
    }
}

#[test]
fn a_binding_that_keeps_changing_what_it_reads_ends_with_an_error() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let (endless, settles) = (state.signal(0), state.signal(0));
    {
        let endless = endless.clone();
        log(tree, move || {
            let value = endless.get();
            endless.set(value + 1);
            value
        });
        let settles = settles.clone();
        log(tree, move || {
            let value = settles.get();
            settles.set((value + 1).min(5));
            value
        });
    }
    // Two that trigger each other.
    let (a, b) = (state.signal(0), state.signal(0));
    for (from, to) in [(a.clone(), b.clone()), (b.clone(), a.clone())] {
        log(tree, move || {
            to.set(from.get() + 1);
            0
        });
    }
    let other = log(tree, a.map(|_| 0));
    tree.update();
    let errors = tree.take_errors();
    assert!((2..=3).contains(&errors.len()), "{errors:?}");
    for error in &errors {
        assert!(matches!(error.failure, Failure::Endless), "{error}");
    }
    assert_eq!(settles.get(), 5);
    assert!(other.borrow().len() > 1, "others still run");
    // The next update tries again, but only after a change.
    let before = tree_runs(&view);
    let tree = view.tree_mut();
    tree.update();
    assert!(tree.take_errors().is_empty());
    endless.set(5000);
    tree.update();
    assert_eq!(tree.take_errors().len(), 1);
    assert_eq!(tree_runs(&view), before + 100);
}

fn tree_runs(view: &View) -> u64 {
    view.counters().bindings
}

#[test]
fn a_derived_value_that_needs_itself_is_noticed() {
    let state = Runtime::new();
    let itself: Rc<RefCell<Option<Derived<i32>>>> = Rc::default();
    let inside = Rc::clone(&itself);
    let derived = state.derived(move || {
        let itself = inside.borrow().clone();
        itself.and_then(|itself| itself.try_get()).unwrap_or(-1)
    });
    itself.replace(Some(derived.clone()));
    assert_eq!(derived.try_get(), Some(-1));

    // Two that need each other only later on.
    let circle = state.signal(false);
    let second: Rc<RefCell<Option<Derived<i32>>>> = Rc::default();
    let inside = (circle.clone(), Rc::clone(&second));
    let first = state.derived(move || {
        let second = inside.1.borrow().clone();
        match second.filter(|_| inside.0.get()) {
            Some(second) => second.try_get().map_or(-1, |n| n + 1),
            None => 0,
        }
    });
    second.replace(Some(state.derived(first.map(|n| *n + 1))));
    let last = second.borrow().clone().unwrap();
    assert_eq!(last.get(), 1);
    circle.set(true);
    let panicked = catch_unwind(AssertUnwindSafe(|| (first.try_get(), last.try_get())));
    assert!(panicked.is_err(), "`map` cannot answer without a value");
    circle.set(false);
    assert_eq!((first.get(), last.get()), (0, 1));
    itself.take();
    second.take();
}

#[test]
fn a_derived_value_that_changes_what_it_reads_settles_or_ends() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    for (limit, errors) in [(3, 0), (i32::MAX, 1)] {
        let signal = state.signal(0);
        let inside = signal.clone();
        let derived = state.derived(move || {
            let value = inside.get();
            inside.set((value + 1).min(limit));
            value
        });
        let seen = log(tree, derived.map(|n| *n));
        assert_eq!(*seen.borrow(), [0]);
        tree.update();
        assert_eq!(tree.take_errors().len(), errors);
        if errors == 0 {
            assert_eq!(seen.borrow().last(), Some(&3));
            signal.set(-1);
            tree.update();
            assert_eq!(seen.borrow().last(), Some(&3));
        }
    }
}

#[test]
fn nothing_is_deaf_after_a_panic() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let (signal, other) = (state.signal(1), state.signal(1));
    let breaks = |n: &i32| {
        assert!(*n != 2, "a mistake of the application");
        *n
    };
    let direct = log(tree, signal.map(breaks));
    let first = state.derived(signal.map(breaks));
    let through = log(tree, first.map(|n| *n));
    let second = state.derived(first.map(|n| *n));
    let further = log(tree, second.map(|n| *n));
    let catches = {
        let first = first.clone();
        log(tree, move || {
            catch_unwind(AssertUnwindSafe(|| first.get())).unwrap_or(0)
        })
    };
    let unrelated = log(tree, other.map(|n| *n));

    signal.set(2);
    other.set(2);
    let mut panics = 0;
    while catch_unwind(AssertUnwindSafe(|| tree.update())).is_err() {
        panics += 1;
        assert!(panics < 10);
    }
    // Also for the one that would catch it, because the value is computed before that one runs.
    assert_eq!(panics, 4);
    assert_eq!(*catches.borrow(), [1]);
    assert_eq!(*unrelated.borrow(), [1, 2]);

    let late = log(tree, move || {
        catch_unwind(AssertUnwindSafe(|| first.get())).unwrap_or(0)
    });
    assert_eq!(*late.borrow(), [0]);

    signal.set(3);
    tree.update();
    for log in [&direct, &through, &further, &catches] {
        assert_eq!(*log.borrow(), [1, 3]);
    }
    assert_eq!(*late.borrow(), [0, 3]);
    for log in [&direct, &through, &further, &catches, &late] {
        assert!(!is_deaf(tree, &signal, log));
    }
    // What the closure read before it panicked can also repair it.
    signal.set(2);
    let bound = catch_unwind(AssertUnwindSafe(|| log(tree, signal.map(breaks))));
    assert!(bound.is_err());
    while catch_unwind(AssertUnwindSafe(|| tree.update())).is_err() {}
    signal.set(3);
    tree.update();
    assert!(tree.take_errors().is_empty());
}

#[test]
fn a_failed_binding_keeps_the_old_value_and_tries_again() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let name = state.signal("7".to_string());
    let label = tree
        .add_label(tree.root(), "old", TextStyle::default())
        .unwrap();
    let parsed = {
        let name = name.clone();
        move || Ok(format!("{} notes", name.get().parse::<u32>()?))
    };
    name.set("many".into());
    let line = line!() + 1;
    tree.try_bind(label, Property::Text, parsed).unwrap();
    assert_eq!(tree.text(label), Ok("old"));
    let [error] = &tree.take_errors()[..] else {
        panic!("one error for the first run");
    };
    assert_eq!((error.run.element, error.run.property), (label, "Text"));
    assert_eq!((error.run.bound_at.line(), error.run.cause), (line, None));

    name.set("8".into());
    tree.update();
    assert_eq!(tree.text(label), Ok("8 notes"));
    let line = line!() + 1;
    name.set("few".into());
    tree.update();
    assert_eq!(tree.text(label), Ok("8 notes"));
    let errors = tree.take_errors();
    assert_eq!(errors.len(), 1);
    let cause = errors[0].run.cause.unwrap();
    assert_eq!((cause.file(), cause.line()), (file!(), line));
    let text = errors[0].to_string();
    assert!(
        text.contains("state.rs") && text.contains("invalid digit"),
        "{text}"
    );

    // A value that the element refuses.
    let gap = state.signal(1.0);
    tree.bind(label, Property::Gap, gap.map(|gap| *gap))
        .unwrap();
    gap.set(f32::NAN);
    tree.update();
    let refused = TreeError::InvalidStyle { property: "gap" };
    let errors = tree.take_errors();
    assert!(matches!(errors[0].failure, Failure::Refused(error) if error == refused));
    assert_eq!(tree.style(label).unwrap().gap, 1.0);
    gap.set(2.0);
    tree.update();
    assert_eq!(tree.style(label).unwrap().gap, 2.0);

    // Errors that nobody takes do not fill the memory.
    for number in 0..1000 {
        name.set(format!("wrong {number}"));
        tree.update();
    }
    assert_eq!(tree.take_errors().len(), 100);
}

#[test]
fn an_element_owns_its_bindings() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let signal = state.signal(1.0);
    let root = tree.root();
    let element = tree.add(root, BoxStyle::default()).unwrap();
    let inside = tree.add(element, BoxStyle::default()).unwrap();
    let alive = Rc::new(());
    let ran = Rc::new(Cell::new(0));
    let gap = |alive: &Rc<()>| {
        let (alive, ran) = (Rc::clone(alive), Rc::clone(&ran));
        signal.map(move |gap| {
            let _ = &alive;
            ran.set(ran.get() + 1);
            *gap
        })
    };
    tree.bind(inside, Property::Gap, gap(&alive)).unwrap();
    assert_eq!((Rc::strong_count(&alive), ran.get()), (2, 1));
    // A second binding for the same property replaces the first, but not if it is refused.
    tree.bind(inside, Property::Gap, gap(&alive)).unwrap();
    assert_eq!((Rc::strong_count(&alive), ran.get()), (2, 2));
    let refused = TreeError::InvalidStyle { property: "gap" };
    assert_eq!(tree.bind(inside, Property::Gap, || -1.0), Err(refused));
    signal.set(2.0);
    tree.update();
    assert_eq!(ran.get(), 3);
    assert_eq!(tree.style(inside).unwrap().gap, 2.0);
    // Two properties with a similar name are not the same.
    let label = tree.add_label(root, "", TextStyle::default()).unwrap();
    tree.bind(label, Property::Align, Default::default).unwrap();
    tree.bind(label, Property::TextAlign, Default::default)
        .unwrap();

    // It waits when its element goes away, and so does the one of the label.
    signal.set(3.0);
    tree.remove(element).unwrap();
    assert_eq!(Rc::strong_count(&alive), 1);
    tree.update();
    assert_eq!(ran.get(), 3);
    let bind = tree.bind(inside, Property::Gap, gap(&alive));
    assert_eq!(bind, Err(TreeError::Removed));
    assert_eq!(
        tree.bind(root, Property::FontSize, || 9.0),
        Err(TreeError::NotALabel)
    );
    assert_eq!(Rc::strong_count(&alive), 1);
    assert!(tree.take_errors().is_empty());
}

#[test]
fn a_binding_can_end_before_its_element() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let signal = state.signal(1.0);
    let element = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let alive = Rc::new(());
    let of_binding = Rc::clone(&alive);
    let gap = signal.map(move |gap| {
        let _ = &of_binding;
        *gap
    });
    tree.bind(element, Property::Gap, gap).unwrap();
    tree.bind(element, Property::Grow, signal.map(|n| *n))
        .unwrap();
    // It already waits, and does not run any more. The other one does.
    signal.set(2.0);
    tree.unbind(element, Property::Gap).unwrap();
    assert_eq!(Rc::strong_count(&alive), 1);
    tree.update();
    let style = tree.style(element).unwrap();
    assert_eq!((style.gap, style.grow), (1.0, 2.0));
    // Nothing is left to end, also on an element that never had a binding.
    tree.unbind(element, Property::Gap).unwrap();
    tree.unbind(tree.root(), Property::Gap).unwrap();
    tree.remove(element).unwrap();
    let removed = tree.unbind(element, Property::Grow);
    assert_eq!(removed, Err(TreeError::Removed));
}

#[test]
fn the_trace_says_what_ran_and_why() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let signal = state.signal(1);
    let doubled = state.derived(signal.map(|n| n * 2));
    let runs = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&runs);
    tree.set_trace(move |run| log.borrow_mut().push(*run));
    let element = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let bound = line!() + 1;
    tree.bind(element, Property::Gap, doubled.map(|n| *n as f32))
        .unwrap();
    let changed = line!() + 1;
    signal.set(2);
    signal.set(3);
    tree.update();
    tree.set_trace(|_| {});
    signal.set(4);
    tree.update();
    let runs = runs.borrow();
    assert_eq!(runs.len(), 2);
    assert_eq!((runs[0].element, runs[0].property), (element, "Gap"));
    assert_eq!((runs[0].bound_at.line(), runs[0].cause), (bound, None));
    assert_eq!(runs[1].cause.unwrap().line(), changed);
}

#[test]
fn signals_that_disappear_leave_no_trace() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    // The closure holds signals in a signal, reads them all, and most are dropped.
    let all = state.signal(Vec::<Kept>::new());
    let choice = state.signal(0);
    let sum = {
        let (all, choice) = (all.clone(), choice.clone());
        log(tree, move || {
            let sum: i32 = all.with(|all| all.iter().map(|kept| kept.0.get()).sum());
            sum + choice.get()
        })
    };
    let kept: Vec<_> = (0..5).map(|n| Kept(state.signal(n))).collect();
    let last = kept[4].0.clone();
    all.set(kept);
    tree.update();
    all.update(|all| {
        all.drain(1..4);
    });
    choice.set(100);
    tree.update();
    last.set(50);
    tree.update();
    assert_eq!(*sum.borrow(), [0, 10, 104, 150]);
    drop(last);
    assert!(!is_deaf(tree, &choice, &sum));
}

/// A signal has no value to compare without connecting to it, so its place decides.
#[derive(Clone)]
struct Kept(Signal<i32>);

impl PartialEq for Kept {
    fn eq(&self, other: &Self) -> bool {
        format!("{:?}", self.0) == format!("{:?}", other.0)
    }
}

#[test]
fn ten_thousand_bound_elements_give_their_memory_back() {
    let start = live_bytes();
    {
        let state = Runtime::new();
        let mut view = view(&state);
        let color = state.signal(Color::rgb(1, 2, 3));
        let mut settled = Vec::new();
        for round in 0..4 {
            let tree = view.tree_mut();
            let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
            let notes = state.signal((0..5000).collect::<Vec<i32>>());
            let background = color.clone();
            let rows = tree.bind_list(
                list,
                notes.map(Vec::clone),
                |note| *note,
                move |tree, row, note| {
                    tree.bind(row, Property::Background, background.map(|color| *color))?;
                    let label = tree.add_label(row, "", TextStyle::default())?;
                    tree.bind(label, Property::Text, note.map(i32::to_string))
                },
            );
            rows.unwrap();
            assert_eq!(tree.len(), 10_002);
            notes.update(|notes| notes.truncate(2500));
            color.update(|color| color.r = 9 + round);
            tree.update();
            assert_eq!(tree.len(), 5_002);
            tree.remove(list).unwrap();
            assert_eq!(tree.len(), 1);
            drop(notes);
            settled.push(live_bytes() - settled.capacity() as i64 * 8);
        }
        // The first round brings the memory that is kept for reuse to its largest size.
        assert_eq!(settled[1..], [settled[1]; 3]);
        assert_eq!(
            format!("{state:?}"),
            "Runtime { nodes: 1, .. }",
            "the colour"
        );
    }
    assert_eq!(live_bytes(), start);
}

#[test]
fn what_ends_while_it_waits_leaves_nothing_in_the_queue() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let gap = state.signal(0.0);
    let mut come_and_go = |times: usize| {
        for _ in 0..times {
            let element = tree.add(tree.root(), BoxStyle::default()).unwrap();
            tree.bind(element, Property::Gap, gap.map(|gap| *gap))
                .unwrap();
            gap.update(|gap| *gap = 1.0 - *gap);
            tree.remove(element).unwrap();
        }
        live_bytes()
    };
    // As in a hidden window, which is never updated.
    let settled = come_and_go(10);
    assert_eq!(come_and_go(10_000), settled);
}

#[test]
fn one_change_among_2000_labels_touches_one() {
    let state = Runtime::new();
    let mut view = view(&state);
    let mut fonts = Fonts::without_system();
    for file in fonts::FONTS {
        fonts.add(file.to_vec()).unwrap();
    }
    let tree = view.tree_mut();
    let signals = [(); 2000].map(|()| state.signal(0));
    for signal in &signals {
        let label = tree
            .add_label(tree.root(), "", TextStyle::default())
            .unwrap();
        tree.set(label, Property::Shrink, 0.0).unwrap();
        tree.bind(label, Property::Text, signal.map(i32::to_string))
            .unwrap();
    }
    view.frame(Duration::ZERO, &mut fonts);
    let before = view.counters();
    signals[7].set(1);
    assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
    let after = view.counters();
    assert_eq!(after.bindings - before.bindings, 1);
    assert_eq!(after.marked - before.marked, 1);
    assert_eq!(after.shaped - before.shaped, 1);
    // And nothing at all without a change.
    signals[7].set(1);
    let allocations = allocations::allocations();
    assert!(view.frame(Duration::ZERO, &mut fonts).is_none());
    assert_eq!(allocations::allocations(), allocations);
    assert_eq!(view.counters(), after);
}

type Notes = Signal<Vec<(i32, &'static str)>>;

/// The labels of all rows, and the elements that hold them.
fn rows(tree: &Tree, list: ElementId) -> (String, Vec<ElementId>) {
    let rows = tree.children(list).unwrap().to_vec();
    let text = |row: &ElementId| match tree.children(*row).unwrap() {
        [label, ..] => tree.text(*label).unwrap().to_owned(),
        [] => "-".to_owned(),
    };
    (rows.iter().map(text).collect::<Vec<_>>().join(" "), rows)
}

fn note_list(tree: &mut Tree, notes: &Notes) -> (ElementId, Rc<Cell<usize>>) {
    let built = Rc::new(Cell::new(0));
    let count = Rc::clone(&built);
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let bound = tree.bind_list(
        list,
        notes.map(Vec::clone),
        |(id, _)| *id,
        move |tree, row, note| {
            count.set(count.get() + 1);
            let label = tree.add_label(row, "", TextStyle::default())?;
            tree.bind(label, Property::Text, note.map(|(_, text)| (*text).into()))
        },
    );
    bound.unwrap();
    (list, built)
}

#[test]
fn rows_with_the_same_key_stay_the_same_elements() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let notes = state.signal(vec![(1, "a"), (2, "b"), (3, "c"), (4, "d")]);
    let (list, built) = note_list(tree, &notes);
    let (text, old) = rows(tree, list);
    assert_eq!((&*text, built.get()), ("a b c d", 4));
    // State that only the row has, and an element of the application after the rows.
    tree.set_role(old[2], Role::Button).unwrap();
    let last = tree.add(list, BoxStyle::default()).unwrap();

    let before = view.counters().bindings;
    notes.set(vec![(3, "c"), (5, "e"), (1, "A"), (4, "d")]);
    let tree = view.tree_mut();
    tree.update();
    let (text, new) = rows(tree, list);
    assert_eq!(text, "c e A d -");
    assert_eq!(
        [new[0], new[2], new[3], new[4]],
        [old[2], old[0], old[3], last]
    );
    assert_eq!(tree.role(new[0]), Ok(Role::Button));
    assert!(!tree.contains(old[1]));
    assert_eq!(built.get(), 5);
    // The list, the label of the new row, and the one label whose text changed.
    assert_eq!(view.counters().bindings - before, 3);

    // The same key twice changes nothing and says so.
    let tree = view.tree_mut();
    notes.set(vec![(1, "x"), (2, "y"), (1, "z")]);
    tree.update();
    assert_eq!(rows(tree, list).0, "c e A d -");
    let errors = tree.take_errors();
    assert!(
        matches!(errors[..], [ref e] if matches!(e.failure, Failure::Refused(TreeError::SameKey)))
    );
    notes.set(Vec::new());
    tree.update();
    assert_eq!(rows(tree, list).1, [last]);
}

#[test]
fn rows_survive_what_the_application_does_to_them() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let notes = state.signal(vec![(1, "a"), (2, "b"), (3, "c")]);
    let (list, built) = note_list(tree, &notes);
    let (_, old) = rows(tree, list);
    // One removed, and one moved out of the list. The list makes new ones for both.
    tree.remove(old[0]).unwrap();
    tree.move_to(old[1], tree.root(), 0).unwrap();
    notes.update(|notes| notes.push((4, "d")));
    tree.update();
    let (text, new) = rows(tree, list);
    assert_eq!((&*text, built.get()), ("a b c d", 6));
    assert_eq!(new[2], old[2]);
    assert_eq!(tree.parent(old[1]), Ok(Some(tree.root())));
    // The one that was moved out belongs to the application now.
    notes.set(Vec::new());
    tree.update();
    assert_eq!(rows(tree, list).0, "");
    assert!(tree.contains(old[1]) && !tree.contains(old[2]));

    // A second list takes the place of the first.
    notes.set(vec![(1, "a"), (2, "b")]);
    tree.update();
    let first = rows(tree, list).1;
    let items = notes.map(|notes| notes[1..].to_vec());
    tree.bind_list(list, items, |(id, _)| *id, |_, _, _| Ok(()))
        .unwrap();
    assert_eq!(tree.children(list).unwrap().len(), 1);
    assert!(first.iter().all(|row| !tree.contains(*row)));
    let label = tree
        .add_label(tree.root(), "", TextStyle::default())
        .unwrap();
    let inside = tree.bind_list(label, Vec::<i32>::new, |n| *n, |_, _, _| Ok(()));
    assert_eq!(inside, Err(TreeError::InsideLabel));
}

#[test]
fn a_row_that_cannot_be_built_leaves_nothing_behind() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let items = state.signal(vec![1, 2, 3]);
    let build = |tree: &mut Tree, row, item: &Derived<i32>| {
        tree.add(row, BoxStyle::default())?;
        match item.get() {
            10.. => panic!("a mistake of the application"),
            // More than there is.
            5..10 => tree.move_to(row, tree.root(), 100),
            _ => Ok(()),
        }
    };
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    // The first time, nothing stays at all.
    items.set(vec![1, 5]);
    let refused = tree.bind_list(list, items.map(Vec::clone), |n| *n, build);
    assert!(
        matches!(refused, Err(TreeError::NoSuchPlace { .. })),
        "{refused:?}"
    );
    assert_eq!(tree.len(), 2);

    items.set(vec![1, 2]);
    tree.bind_list(list, items.map(Vec::clone), |n| *n, build)
        .unwrap();
    items.set(vec![1, 5, 3]);
    tree.update();
    assert_eq!(tree.children(list).unwrap().len(), 2);
    assert_eq!(tree.take_errors().len(), 1);

    items.set(vec![4, 10, 3]);
    let panicked = catch_unwind(AssertUnwindSafe(|| tree.update()));
    assert!(panicked.is_err());
    // Also not of the rows before it, if the list is new.
    let new = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        tree.bind_list(new, items.map(Vec::clone), |n| *n, build)
    }));
    assert!(panicked.is_err());
    assert_eq!(tree.children(new), Ok(&[][..]));
    tree.remove(new).unwrap();
    items.set(vec![2, 4, 3]);
    tree.update();
    assert_eq!(tree.children(list).unwrap().len(), 3);
    assert_eq!(tree.len(), 2 + 3 * 2);
}

#[test]
fn a_list_removes_rows_before_their_bindings_run() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let names = state.signal(vec!["a", "b", "c"]);
    let indexes = {
        let names = names.clone();
        move || (0..names.with(Vec::len)).collect()
    };
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let all = names.clone();
    // Rows with only the last names exist, so this panics if a removed one still runs.
    let bound = tree.bind_list(
        list,
        indexes,
        |index| *index,
        move |tree, row, index| {
            let index = index.get();
            let label = tree.add_label(row, "", TextStyle::default())?;
            tree.bind(label, Property::Text, all.map(move |all| all[index].into()))
        },
    );
    bound.unwrap();
    names.set(vec!["x"]);
    tree.update();
    assert_eq!(rows(tree, list).0, "x");
}

#[test]
fn a_row_can_change_its_own_list_and_ask_for_an_update() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let items = state.signal(vec![1]);
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let build = {
        let items = items.clone();
        move |tree: &mut Tree, _, item: &Derived<i32>| {
            if item.get() % 2 == 1 {
                items.update(|items| items.push(item.get() + 1));
                tree.update();
            }
            Ok(())
        }
    };
    // While the list is made, and while it is updated.
    tree.bind_list(list, items.map(Vec::clone), |n| *n, build)
        .unwrap();
    for (more, rows) in [(None, 2), (Some(5), 4), (Some(8), 5)] {
        items.update(|items| items.extend(more));
        tree.update();
        assert_eq!(items.with(Vec::len), rows);
        assert_eq!(tree.children(list).unwrap().len(), rows);
    }
    assert!(tree.take_errors().is_empty());
}

#[test]
fn a_row_can_give_its_list_other_rows() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let all = state.signal(vec![1, 2]);
    let row = move |tree: &mut Tree, _, item: &Derived<i32>| {
        if item.get() == 3 {
            let others = || vec![7, 8, 9];
            return tree.bind_list(list, others, |item| *item, |_, _, _| Ok(()));
        }
        Ok(())
    };
    tree.bind_list(list, all.map(Vec::clone), |item| *item, row)
        .unwrap();
    assert_eq!(tree.children(list).unwrap().len(), 2);
    all.set(vec![1, 3, 4, 5, 6, 2]);
    tree.update();
    assert!(tree.take_errors().is_empty());
    assert_eq!(tree.children(list).unwrap().len(), 3);
    all.set(vec![1]);
    tree.update();
    assert_eq!(tree.children(list).unwrap().len(), 3);
}

#[test]
fn a_row_can_ask_for_an_update_or_remove_its_list() {
    let state = Runtime::new();
    let mut view = view(&state);
    let tree = view.tree_mut();
    let items = state.signal(vec![1]);
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    let build = move |tree: &mut Tree, _, item: &Derived<i32>| {
        tree.update();
        match item.get() {
            3 => tree.remove(list),
            _ => Ok(()),
        }
    };
    tree.bind_list(list, items.map(Vec::clone), |n| *n, build)
        .unwrap();
    items.set(vec![2, 1]);
    tree.update();
    assert_eq!(tree.children(list).unwrap().len(), 2);
    items.set(vec![1, 3, 4]);
    tree.update();
    assert_eq!((tree.len(), tree.take_errors().len()), (1, 1));
    items.set(vec![5]);
    tree.update();
    assert_eq!(tree.len(), 1);
}
