//! Random state, bindings and lists. After every update the tree has to be the same as one that
//! is built from scratch, and exactly those bindings ran whose sources changed.
//!
//! A failure prints the seed. It is the only input, so the same seed fails again.

#![allow(missing_docs)]

#[path = "../../../tests/support/random.rs"]
mod random;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use random::Random;
use wadi_ui_core::{
    BoxStyle, Derived, ElementId, Property, Runtime, Signal, TextStyle, Tree, View, Viewport,
};

const SIGNALS: usize = 8;
const NODES: usize = 24;

/// How a derived value follows from nodes before it.
#[derive(Clone, Copy)]
enum Rule {
    Sum(usize, usize),
    Remainder(usize),
    If(usize, usize, usize),
}

/// What an element shows: the second node if the first is even, or else the third.
type Shown = [usize; 3];

/// All state in its simplest form.
struct Model {
    signals: [i32; SIGNALS],
    rules: Rc<Vec<Rule>>,
    boxes: Vec<(ElementId, Shown)>,
    notes: Vec<(u32, i32)>,
}

impl Model {
    fn value(&self, node: usize) -> i32 {
        if node < SIGNALS {
            return self.signals[node];
        }
        match self.rules[node - SIGNALS] {
            Rule::Sum(a, b) => (self.value(a) + self.value(b)) % 100,
            Rule::Remainder(a) => self.value(a) % 3,
            Rule::If(a, b, c) => self.value(if self.value(a) % 2 == 0 { b } else { c }),
        }
    }

    /// The nodes that a closure for this reads, with their values.
    fn reads(&self, [a, b, c]: Shown) -> [(usize, i32); 2] {
        let chosen = if self.value(a) % 2 == 0 { b } else { c };
        [a, chosen].map(|node| (node, self.value(node)))
    }
}

#[derive(Clone)]
enum Node {
    Signal(Signal<i32>),
    Derived(Derived<i32>),
}

impl Node {
    fn get(&self) -> i32 {
        match self {
            Self::Signal(signal) => signal.get(),
            Self::Derived(derived) => derived.get(),
        }
    }
}

/// The same state in signals.
struct State {
    nodes: Rc<Vec<Node>>,
    notes: Signal<Vec<(u32, i32)>>,
}

impl State {
    fn new(model: &Model, runtime: &Runtime) -> Self {
        let signals = model.signals.iter();
        let mut nodes: Vec<_> = signals.map(|n| Node::Signal(runtime.signal(*n))).collect();
        for rule in model.rules.iter().copied() {
            let node = |index: usize| nodes[index].clone();
            nodes.push(Node::Derived(match rule {
                Rule::Sum(a, b) => {
                    let (a, b) = (node(a), node(b));
                    runtime.derived(move || (a.get() + b.get()) % 100)
                }
                Rule::Remainder(a) => {
                    let a = node(a);
                    runtime.derived(move || a.get() % 3)
                }
                Rule::If(a, b, c) => {
                    let (a, b, c) = (node(a), node(b), node(c));
                    runtime.derived(move || if a.get() % 2 == 0 { b.get() } else { c.get() })
                }
            }));
        }
        Self {
            nodes: Rc::new(nodes),
            notes: runtime.signal(model.notes.clone()),
        }
    }

    fn bind(&self, tree: &mut Tree, element: ElementId, [a, b, c]: Shown) {
        let nodes = Rc::clone(&self.nodes);
        let gap = move || {
            let chosen = if nodes[a].get() % 2 == 0 { b } else { c };
            nodes[chosen].get() as f32
        };
        tree.bind(element, Property::Gap, gap).unwrap();
    }

    /// Every note is a label and a list of its own, with as many rows as the note says.
    fn bind_notes(&self, tree: &mut Tree, list: ElementId) {
        let nodes = Rc::clone(&self.nodes);
        let notes = self.notes.map(Vec::clone);
        let bound = tree.bind_list(
            list,
            notes,
            |(key, _)| *key,
            move |tree, row, note| {
                let label = tree.add_label(row, "", TextStyle::default())?;
                let text = {
                    let (note, nodes) = (note.clone(), Rc::clone(&nodes));
                    move || format!("{:?} {}", note.get(), nodes[NODES - 1].get())
                };
                tree.bind(label, Property::Text, text)?;
                let inner = tree.add(row, BoxStyle::default())?;
                let node = nodes[SIGNALS].clone();
                tree.bind_list(
                    inner,
                    note.map(|(_, count)| (0..count % 4).collect()),
                    |index| *index,
                    move |tree, row, index| {
                        let (index, node) = (index.clone(), node.clone());
                        tree.bind(row, Property::Padding, move || {
                            wadi_ui_core::Insets::all((index.get() + node.get()) as f32)
                        })
                    },
                )
            },
        );
        bound.unwrap();
    }
}

fn view(runtime: &Runtime) -> View {
    View::new(Viewport::new(200, 150, 1.0).unwrap(), runtime)
}

/// Everything about an element and what is inside of it, except for its handle.
fn describe(tree: &Tree, element: ElementId) -> String {
    let children = tree.children(element).unwrap().iter();
    let children: Vec<_> = children.map(|child| describe(tree, *child)).collect();
    let (style, text) = (tree.style(element).unwrap(), tree.text(element).ok());
    format!(
        "({:?} {:?} {text:?} {})",
        style.gap,
        style.padding.top,
        children.join(" ")
    )
}

fn change_at_random(seed: u64) {
    let mut random = Random(seed);
    let mut rules = Vec::new();
    for index in SIGNALS..NODES {
        let mut earlier = || random.below(index);
        let (a, b, c) = (earlier(), earlier(), earlier());
        rules.push(match random.below(3) {
            0 => Rule::Sum(a, b),
            1 => Rule::Remainder(a),
            _ => Rule::If(a, b, c),
        });
    }
    let mut model = Model {
        signals: [0; SIGNALS],
        rules: Rc::new(rules),
        boxes: Vec::new(),
        notes: Vec::new(),
    };
    let runtime = Runtime::new();
    let state = State::new(&model, &runtime);
    let mut view = view(&runtime);
    let tree = view.tree_mut();
    let list = tree.add(tree.root(), BoxStyle::default()).unwrap();
    state.bind_notes(tree, list);
    let ran = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&ran);
    tree.set_trace(move |run| log.borrow_mut().push(*run));
    let mut rows: HashMap<u32, ElementId> = HashMap::new();
    let mut next_key = 0;
    // What each box read when its binding ran last.
    let mut read: HashMap<ElementId, [(usize, i32); 2]> = HashMap::new();
    for step in 0..400 {
        let context = format!("seed {seed}, step {step}");
        let start: Vec<_> = (0..NODES).map(|node| model.value(node)).collect();
        // Signals that changed, and derived values that somebody saw change. They count also if
        // they changed back later.
        let mut touched = HashSet::new();
        for _ in 0..random.below(5) {
            let shown = [(); 3].map(|()| random.below(NODES));
            let place = random.below(model.notes.len() + 1);
            match random.below(12) {
                0..=4 => {
                    let (signal, value) = (random.below(SIGNALS), random.pick(&[0, 1, 2, 3, 4, 5]));
                    if model.signals[signal] != value {
                        touched.insert(signal);
                    }
                    model.signals[signal] = value;
                    let Node::Signal(signal) = &state.nodes[signal] else {
                        unreachable!("signals come first");
                    };
                    signal.set(value);
                }
                5 if model.boxes.len() < 20 => {
                    let element = tree.add(tree.root(), BoxStyle::default()).unwrap();
                    state.bind(tree, element, shown);
                    model.boxes.push((element, shown));
                    read.insert(element, model.reads(shown));
                }
                6 if !model.boxes.is_empty() => {
                    let index = random.below(model.boxes.len());
                    let (element, _) = model.boxes.remove(index);
                    tree.remove(element).unwrap();
                }
                7 if !model.boxes.is_empty() => {
                    let index = random.below(model.boxes.len());
                    let element = model.boxes[index].0;
                    state.bind(tree, element, shown);
                    model.boxes[index].1 = shown;
                    read.insert(element, model.reads(shown));
                }
                8 | 9 if model.notes.len() < 12 => {
                    next_key += 1;
                    let note = (next_key, random.below(8) as i32);
                    model.notes.insert(place, note);
                }
                10 if place < model.notes.len() => {
                    model.notes.remove(place);
                }
                _ if place < model.notes.len() => {
                    let other = random.below(model.notes.len());
                    model.notes.swap(place, other);
                    model.notes[other].1 = random.below(8) as i32;
                }
                _ => {}
            }
            // Between two changes, somebody may look at values. New bindings above do it too.
            if random.below(4) == 0 {
                let node = random.below(NODES);
                assert_eq!(state.nodes[node].get(), model.value(node), "{context}");
            }
            touched.extend((SIGNALS..NODES).filter(|node| model.value(*node) != start[*node]));
            state.notes.set(model.notes.clone());
        }
        ran.borrow_mut().clear();
        tree.update();
        assert!(tree.take_errors().is_empty(), "{context}");

        // Nothing ran twice, and of the boxes only those whose sources changed.
        let ran = ran.borrow();
        let unique: HashSet<_> = ran.iter().map(|run| (run.element, run.property)).collect();
        assert_eq!(unique.len(), ran.len(), "{context}: {ran:?}");
        for (element, shown) in &model.boxes {
            let changed = read[element]
                .iter()
                .any(|(node, value)| touched.contains(node) || model.value(*node) != *value);
            let did_run = unique.contains(&(*element, "Gap"));
            // A box that was made after the change has seen it already.
            assert!(changed || !did_run, "{context}: ran without a reason");
            if did_run {
                read.insert(*element, model.reads(*shown));
            }
            assert_eq!(read[element], model.reads(*shown), "{context}: did not run");
        }

        let fresh_runtime = Runtime::new();
        let fresh = State::new(&model, &fresh_runtime);
        let mut from_scratch = self::view(&fresh_runtime);
        let other = from_scratch.tree_mut();
        let root = other.root();
        let fresh_list = other.add(root, BoxStyle::default()).unwrap();
        fresh.bind_notes(other, fresh_list);
        for (_, shown) in &model.boxes {
            let element = other.add(root, BoxStyle::default()).unwrap();
            fresh.bind(other, element, *shown);
        }
        let expected = describe(other, root);
        assert_eq!(describe(tree, tree.root()), expected, "{context}");
        assert_eq!(tree.len(), other.len(), "{context}");

        // A row stays the same element for as long as its key is there.
        let children = tree.children(list).unwrap().iter().copied();
        let now: HashMap<_, _> = model
            .notes
            .iter()
            .map(|(key, _)| *key)
            .zip(children)
            .collect();
        for (key, row) in &now {
            assert_eq!(rows.get(key).unwrap_or(row), row, "{context}");
        }
        rows = now;
    }
}

#[test]
fn random_changes_give_the_same_tree_as_building_it_from_scratch() {
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(40, |seeds| seeds.parse().unwrap());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() as u64);
    std::thread::scope(|scope| {
        for thread in 0..threads {
            scope.spawn(move || {
                for seed in (thread..seeds).step_by(threads as usize) {
                    change_at_random(seed);
                }
            });
        }
    });
}
