//! Long random changes, compared with a simple model of the tree.
//!
//! A failure prints the seed. It is the only input, so the same seed fails again.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;

use std::collections::HashMap;
use std::time::Duration;

use random::Random;
use wadi_ui_core::{
    Align, BoxStyle, Color, Command, Direction, ElementId, Fonts, Insets, Justify, Length,
    MAX_DEPTH, Runtime, TextAlign, TextStyle, TreeError, View, Viewport,
};

const SCALES: [f64; 4] = [1.0, 1.25, 1.6, 2.0];

struct Node {
    parent: Option<ElementId>,
    children: Vec<ElementId>,
    style: BoxStyle,
    label: Option<(&'static str, TextStyle)>,
}

fn test_fonts() -> Fonts {
    let mut fonts = Fonts::without_system();
    for file in fonts::FONTS {
        fonts.add(file.to_vec()).unwrap();
    }
    fonts
}

/// The same tree, kept in the simplest way.
struct Model(HashMap<ElementId, Node>);

impl Model {
    fn node(&mut self, id: ElementId) -> &mut Node {
        self.0.get_mut(&id).unwrap()
    }

    fn unlink(&mut self, id: ElementId) {
        let parent = self.0[&id].parent.unwrap();
        self.node(parent).children.retain(|child| *child != id);
    }

    fn remove(&mut self, id: ElementId, gone: &mut Vec<ElementId>) {
        for child in self.0.remove(&id).unwrap().children {
            self.remove(child, gone);
        }
        gone.push(id);
    }

    fn is_inside(&self, mut id: ElementId, outer: ElementId) -> bool {
        loop {
            if id == outer {
                return true;
            }
            match self.0[&id].parent {
                Some(parent) => id = parent,
                None => return false,
            }
        }
    }

    /// Builds the tree again in a new view, which has no old results to reuse.
    fn draw_from_scratch(
        &self,
        root: ElementId,
        viewport: Viewport,
        fonts: &mut Fonts,
    ) -> Vec<Command> {
        let mut view = View::new(viewport, &Runtime::new());
        let mut open = vec![(root, view.tree().root())];
        while let Some((old, new)) = open.pop() {
            let node = &self.0[&old];
            let tree = view.tree_mut();
            tree.set_style(new, node.style).unwrap();
            for child in &node.children {
                let added = match &self.0[child].label {
                    Some((text, style)) => tree.add_label(new, text, style.clone()),
                    None => tree.add(new, BoxStyle::default()),
                };
                open.push((*child, added.unwrap()));
            }
        }
        let frame = view.frame(Duration::ZERO, fonts).unwrap();
        frame.commands.to_vec()
    }
}

fn random_style(random: &mut Random) -> BoxStyle {
    let small = [0.0, 0.5, 1.0, 3.0, 7.0];
    let lengths = [
        Length::Auto,
        Length::Px(5.0),
        Length::Px(12.5),
        Length::Px(33.3),
    ];
    BoxStyle {
        width: random.pick(&lengths),
        height: random.pick(&lengths),
        grow: random.pick(&[0.0, 0.0, 1.0, 2.5]),
        shrink: random.pick(&[1.0, 1.0, 0.0]),
        direction: random.pick(&[Direction::Row, Direction::Column]),
        align: random.pick(&[Align::Stretch, Align::Start, Align::Center, Align::End]),
        justify: random.pick(&[
            Justify::Start,
            Justify::Center,
            Justify::End,
            Justify::SpaceBetween,
        ]),
        padding: Insets::symmetric(random.pick(&small), random.pick(&small)),
        gap: random.pick(&small),
        border: random.pick(&small),
        border_color: Color::rgb(random.below(256) as u8, 0, 0),
        radius: random.pick(&small),
        background: Color::rgba(0, random.below(256) as u8, 0, random.pick(&[0, 128, 255])),
    }
}

fn random_text(random: &mut Random) -> (&'static str, TextStyle) {
    let texts = [
        "",
        "Notes",
        "A longer note that has to wrap",
        "two\nlines",
        "قائمة التسوق الجديدة",
        "Mixed مرحبا بالعالم 你好 😀",
    ];
    let style = TextStyle {
        size: random.pick(&[9.0, 14.0, 21.5]),
        weight: random.pick(&[400, 700]),
        color: Color::rgb(random.below(256) as u8, 0, 0),
        align: random.pick(&[TextAlign::Start, TextAlign::Center, TextAlign::End]),
        max_lines: random.pick(&[None, None, Some(1), Some(2)]),
        ..TextStyle::default()
    };
    (random.pick(&texts), style)
}

/// Changes a view many times and checks it all the way. Returns every handle that was removed.
fn change_at_random(view: &mut View, fonts: &mut Fonts, seed: u64, steps: usize) -> Vec<ElementId> {
    let mut random = Random(seed);
    let root = view.tree().root();
    let mut alive = vec![root];
    let mut gone = Vec::new();
    let mut model = Model(HashMap::new());
    model.0.insert(
        root,
        Node {
            parent: None,
            children: Vec::new(),
            style: *view.tree().style(root).unwrap(),
            label: None,
        },
    );
    let mut picture = Vec::new();
    for step in 0..steps {
        let context = format!("seed {seed}, step {step}");
        let element = random.pick(&alive);
        let other = random.pick(&alive);
        let mut style = random_style(&mut random);
        let (text, text_style) = random_text(&mut random);
        let tree = view.tree_mut();
        // Stays around 60 elements, so slots are reused often.
        match random.below(if alive.len() < 60 { 8 } else { 10 }) {
            0..=3 => {
                let index = random.below(model.0[&element].children.len() + 1);
                let is_label = random.below(3) == 0;
                let result = if is_label {
                    style = BoxStyle::default();
                    let new = tree.add_label(element, text, text_style.clone());
                    new.inspect(|new| tree.move_to(*new, element, index).unwrap())
                } else {
                    tree.insert(element, index, style)
                };
                match result {
                    Ok(new) => {
                        assert!(!gone.contains(&new) && !alive.contains(&new), "{context}");
                        model.node(element).children.insert(index, new);
                        let node = Node {
                            parent: Some(element),
                            children: Vec::new(),
                            style,
                            label: is_label.then_some((text, text_style)),
                        };
                        model.0.insert(new, node);
                        alive.push(new);
                    }
                    Err(TreeError::InsideLabel) if model.0[&element].label.is_some() => {}
                    Err(error) => panic!("{context}: {error}"),
                }
            }
            4 | 5 => {
                let index = random.below(model.0[&other].children.len() + 1);
                let result = tree.move_to(element, other, index);
                let same = model.0[&element].parent == Some(other);
                let len = model.0[&other].children.len() - usize::from(same);
                if element == root {
                    assert_eq!(result, Err(TreeError::Root), "{context}");
                } else if index > len {
                    let error = TreeError::NoSuchPlace { index, len };
                    assert_eq!(result, Err(error), "{context}");
                } else if model.is_inside(other, element) {
                    assert_eq!(result, Err(TreeError::InsideItself), "{context}");
                } else if model.0[&other].label.is_some() {
                    assert_eq!(result, Err(TreeError::InsideLabel), "{context}");
                } else {
                    assert_eq!(result, Ok(()), "{context}");
                    model.unlink(element);
                    model.node(other).children.insert(index, element);
                    model.node(element).parent = Some(other);
                }
            }
            6 if model.0[&element].label.is_some() => {
                tree.set_text(element, text).unwrap();
                tree.set_text_style(element, text_style.clone()).unwrap();
                model.node(element).label = Some((text, text_style));
            }
            6 | 7 => {
                tree.set_style(element, style).unwrap();
                model.node(element).style = style;
            }
            _ if element == root => assert_eq!(tree.remove(root), Err(TreeError::Root)),
            _ => {
                tree.remove(element).unwrap();
                model.unlink(element);
                model.remove(element, &mut gone);
                alive.retain(|id| model.0.contains_key(id));
            }
        }

        assert_eq!(view.tree().len(), model.0.len(), "{context}");
        if step % 10 == 0 {
            let tree = view.tree();
            for (id, node) in &model.0 {
                assert_eq!(tree.children(*id).unwrap(), node.children, "{context}");
                assert_eq!(tree.parent(*id), Ok(node.parent), "{context}");
                assert_eq!(tree.style(*id), Ok(&node.style), "{context}");
            }
            assert!(gone.iter().all(|id| !tree.contains(*id)), "{context}");
        }
        if step % 50 == 0 {
            let viewport = Viewport::new(200, 150, random.pick(&SCALES)).unwrap();
            view.set_viewport(viewport);
        }
        // Several changes for one frame, as in an application.
        if step % 3 == 0 {
            if let Some(frame) = view.frame(Duration::ZERO, fonts) {
                picture = frame.commands.to_vec();
            }
            let expected = model.draw_from_scratch(root, view.viewport(), fonts);
            assert_eq!(picture, expected, "{context}");
        }
    }
    assert!(alive.len() < MAX_DEPTH, "no element can be too deep");
    gone
}

#[test]
fn random_changes_keep_the_tree_and_its_layout_right() {
    std::thread::scope(|scope| {
        for seed in 0..20 {
            scope.spawn(move || change_and_use_old_handles(seed));
        }
    });
}

fn change_and_use_old_handles(seed: u64) {
    let mut view = View::new(Viewport::new(200, 150, 1.0).unwrap(), &Runtime::new());
    let gone = change_at_random(&mut view, &mut test_fonts(), seed, 600);
    assert!(gone.len() > 50, "seed {seed} removed only {}", gone.len());
    let tree = view.tree_mut();
    for old in gone {
        let removed = Err(TreeError::Removed);
        assert_eq!(tree.set_style(old, BoxStyle::default()), removed);
        assert_eq!(tree.remove(old), removed);
        assert_eq!(tree.move_to(old, tree.root(), 0), removed);
    }
}

#[test]
fn removed_elements_give_all_their_memory_back() {
    let mut view = View::new(Viewport::new(200, 150, 1.0).unwrap(), &Runtime::new());
    let mut fonts = test_fonts();
    let mut round = || {
        // Everything that the test itself allocates is dropped at the end of each round.
        drop(change_at_random(&mut view, &mut fonts, 7, 1500));
        let tree = view.tree_mut();
        while let Some(child) = tree.children(tree.root()).unwrap().first().copied() {
            tree.remove(child).unwrap();
        }
        assert_eq!(tree.len(), 1);
        view.frame(Duration::ZERO, &mut fonts);
        allocations::live_bytes()
    };
    // The first rounds bring the reused memory to its largest size.
    let settled = [round(), round()][1];
    for _ in 0..5 {
        assert_eq!(round(), settled);
    }
}

#[test]
fn no_change_and_a_new_colour_allocate_nothing() {
    let mut view = View::new(Viewport::new(200, 150, 1.6).unwrap(), &Runtime::new());
    let mut fonts = test_fonts();
    let tree = view.tree_mut();
    let style = BoxStyle {
        width: Length::Px(1.0),
        ..BoxStyle::default()
    };
    let boxes = [(); 100].map(|()| tree.add(tree.root(), style).unwrap());
    let text = TextStyle::default();
    let label = tree.add_label(tree.root(), "Notes", text.clone()).unwrap();
    let mut colour = |value| {
        let background = Color::rgb(value, 0, 0);
        let style = BoxStyle {
            background,
            ..style
        };
        for id in boxes {
            view.tree_mut().set_style(id, style).unwrap();
        }
        let text = TextStyle {
            color: background,
            ..text.clone()
        };
        view.tree_mut().set_text_style(label, text).unwrap();
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        assert!(view.frame(Duration::ZERO, &mut fonts).is_none());
    };
    // Two lists of commands are used in turns.
    colour(1);
    colour(2);
    let before = allocations::allocations();
    colour(3);
    colour(4);
    assert_eq!(allocations::allocations(), before);
}
