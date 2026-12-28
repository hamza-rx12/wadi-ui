//! From a tree to a list of commands.

use std::sync::Arc;
use std::time::Duration;

use crate::arena::{Arena, ElementId};
use crate::command::{BoxShape, Command, PixelRect, TextShape};
use crate::fonts::Fonts;
use crate::layout;
use crate::pixels::{self, Span, Viewport};
use crate::state::Runtime;
use crate::tree::{Element, Tree};

/// Work done since the view was created. It does not vary between runs, so tests can rely on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Counters {
    /// How often layout had something to do.
    pub layouts: u64,
    /// How often the size or the content of an element was worked out. Earlier results that are
    /// used again do not count, but an element can need several sizes at once.
    pub placed: u64,
    /// How many frames had to be drawn.
    pub frames: u64,
    /// How often a text was turned into glyphs. A label that ends with an ellipsis needs it
    /// twice, and once more for the width of the ellipsis if its style is new.
    pub shaped: u64,
    /// How often a binding ran, including the first time. It belongs to the tree.
    pub bindings: u64,
    /// How often an element was marked because something about it changed. It belongs to the
    /// tree.
    pub marked: u64,
}

/// A picture to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// The time that was given to [`View::frame`].
    pub time: Duration,
    /// What to draw, from back to front, over transparent pixels.
    pub commands: &'a [Command],
}

/// A tree of elements, shown at one size and scale.
#[derive(Debug)]
pub struct View {
    tree: Tree,
    /// Tells this view from others. See [`Tree::shown_by`].
    identity: Arc<()>,
    viewport: Viewport,
    commands: Vec<Command>,
    /// The commands of the last frame, and its size. The memory is used in turns.
    last_commands: Vec<Command>,
    last_size: Option<(u32, u32)>,
    counters: Counters,
}

impl View {
    /// A view with nothing but the root. Its elements can use the state of `runtime`.
    pub fn new(viewport: Viewport, runtime: &Runtime) -> Self {
        Self {
            tree: Tree::new(runtime),
            identity: Arc::new(()),
            viewport,
            commands: Vec::new(),
            last_commands: Vec::new(),
            last_size: None,
            counters: Counters::default(),
        }
    }

    /// The elements.
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The elements, to change them.
    pub fn tree_mut(&mut self) -> &mut Tree {
        &mut self.tree
    }

    /// The current size and scale.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Changes the size or the scale.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        if viewport.scale() != self.viewport.scale() {
            self.tree.forget_layout();
        }
        if viewport != self.viewport {
            self.tree.place_all();
        }
        self.viewport = viewport;
    }

    /// Work done so far.
    pub fn counters(&self) -> Counters {
        Counters {
            bindings: self.tree.bindings.runs,
            marked: self.tree.marked,
            ..self.counters
        }
    }

    /// Returns what to draw now, or `None` if the last frame still looks the same.
    ///
    /// Bindings that wait run first. Call [`Tree::update`] before, if something is borrowed that
    /// their closures could need.
    ///
    /// `now` is the time since any fixed moment. The view never reads a clock itself.
    pub fn frame(&mut self, now: Duration, fonts: &mut Fonts) -> Option<Frame<'_>> {
        self.tree.update();
        self.tree.show_in(&self.identity, fonts);
        if !std::mem::take(&mut self.tree.changed) {
            return None;
        }
        let size = self.viewport.physical_size();
        let scale = self.viewport.scale();
        let shaped = fonts.shaped;
        let work = layout::run(&mut self.tree, fonts, size, scale);
        self.counters.layouts += u64::from(work.any);
        self.counters.placed += work.placed;
        self.counters.shaped += fonts.shaped - shaped;
        std::mem::swap(&mut self.commands, &mut self.last_commands);
        self.commands.clear();
        let mut collector = Collector {
            elements: &self.tree.elements,
            scale,
            size,
            commands: &mut self.commands,
        };
        let (x, y) = (Span::root(size.0), Span::root(size.1));
        collector.visit(self.tree.root(), x, y);
        // Something changed, but it may be outside of the picture or invisible.
        if self.last_size == Some(size) && self.commands == self.last_commands {
            return None;
        }
        self.last_size = Some(size);
        self.counters.frames += 1;
        Some(Frame {
            width: size.0,
            height: size.1,
            time: now,
            commands: &self.commands,
        })
    }
}

struct Collector<'a> {
    elements: &'a Arena<Element>,
    scale: f64,
    size: (u32, u32),
    commands: &'a mut Vec<Command>,
}

impl Collector<'_> {
    /// Adds an element and everything inside of it. The tree limits how deep this goes.
    fn visit(&mut self, id: ElementId, x: Span, y: Span) {
        let element = self.elements.at(id.index());
        let style = &element.style;
        let border = pixels::border(style.border, self.scale);
        let ((left, right), (top, bottom)) = (x.pixels(), y.pixels());
        let shape = BoxShape {
            rect: PixelRect {
                left,
                top,
                right,
                bottom,
            },
            radius: pixels::scaled(style.radius, self.scale),
            background: style.background,
            border,
            border_color: style.border_color,
        };
        if shape.is_visible(self.size) {
            self.commands.push(Command::Box(shape));
        }
        if let Some(label) = &element.label
            && let Some((glyphs, shift)) = label.glyphs()
        {
            let padding = |side| pixels::scaled(side, self.scale);
            let text = TextShape {
                left: x.inside(border).text(padding(style.padding.left) + shift),
                top: y.inside(border).text(padding(style.padding.top)),
                color: label.style.color,
                glyphs: Arc::clone(glyphs),
            };
            if text.is_visible(self.size) {
                self.commands.push(Command::Text(text));
            }
        }
        let (inner_x, inner_y) = (x.inside(border), y.inside(border));
        let (mut before_x, mut before_y) = (None, None);
        for child in &element.children {
            let place = self.elements.at(child.index()).place;
            let child_x = inner_x.child(x, before_x, place.x, place.width);
            let child_y = inner_y.child(y, before_y, place.y, place.height);
            (before_x, before_y) = (Some(child_x), Some(child_y));
            self.visit(*child, child_x, child_y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoxStyle, Color, Direction, Insets, Length, MAX_DEPTH, MAX_LENGTH};

    const RED: Color = Color::rgb(255, 0, 0);

    fn view(width: u32, height: u32, scale: f64) -> View {
        View::new(
            Viewport::new(width, height, scale).unwrap(),
            &Runtime::new(),
        )
    }

    fn rects(view: &mut View) -> Vec<(i32, i32, i32, i32)> {
        let mut fonts = Fonts::without_system();
        let commands = view.frame(Duration::ZERO, &mut fonts).unwrap().commands;
        let rects = commands.iter().filter_map(|command| match command {
            Command::Box(shape) => Some(shape.rect),
            Command::Text(_) => None,
        });
        rects.map(|r| (r.left, r.top, r.right, r.bottom)).collect()
    }

    fn fixed(width: f32, height: f32) -> BoxStyle {
        BoxStyle {
            width: Length::Px(width),
            height: Length::Px(height),
            background: RED,
            ..BoxStyle::default()
        }
    }

    #[test]
    fn padding_gap_and_border_take_their_space() {
        let mut view = view(100, 50, 1.6);
        let tree = view.tree_mut();
        let row = BoxStyle {
            padding: Insets::all(5.0),
            gap: 10.0,
            border: 1.0,
            border_color: RED,
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), row).unwrap();
        for _ in 0..2 {
            let child = BoxStyle {
                height: Length::Auto,
                ..fixed(20.0, 0.0)
            };
            tree.add(tree.root(), child).unwrap();
        }
        // A border of 1 pixel, 8 of padding, 32 for a child and 16 between them.
        let expected = [(0, 0, 160, 80), (9, 9, 41, 71), (57, 9, 89, 71)];
        assert_eq!(rects(&mut view), expected);
    }

    #[test]
    fn free_space_goes_to_those_who_grow() {
        let mut view = view(100, 10, 1.0);
        let tree = view.tree_mut();
        for grow in [1.0, 3.0] {
            let child = BoxStyle {
                grow,
                background: RED,
                ..BoxStyle::default()
            };
            tree.add(tree.root(), child).unwrap();
        }
        assert_eq!(rects(&mut view), [(0, 0, 25, 10), (25, 0, 100, 10)]);
    }

    #[test]
    fn only_those_who_shrink_give_way() {
        let mut view = view(100, 10, 1.0);
        let tree = view.tree_mut();
        for shrink in [0.0, 1.0, 1.0] {
            let child = BoxStyle {
                shrink,
                ..fixed(60.0, 10.0)
            };
            tree.add(tree.root(), child).unwrap();
        }
        let expected = [(0, 0, 60, 10), (60, 0, 80, 10), (80, 0, 100, 10)];
        assert_eq!(rects(&mut view), expected);
    }

    #[test]
    fn only_visible_changes_make_a_frame() {
        let mut fonts = Fonts::without_system();
        let mut view = view(100, 100, 1.0);
        let tree = view.tree_mut();
        let root = tree.root();
        let column = BoxStyle {
            direction: Direction::Column,
            ..BoxStyle::default()
        };
        tree.set_style(root, column).unwrap();
        let tall = BoxStyle {
            // Not smaller than its content, so what follows is outside.
            height: Length::Auto,
            ..fixed(10.0, 0.0)
        };
        let shown = tree.add(root, tall).unwrap();
        tree.add(shown, fixed(10.0, 200.0)).unwrap();
        let outside = tree.add(root, fixed(10.0, 10.0)).unwrap();
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        let before = view.counters();
        let expected = Counters {
            layouts: 1,
            placed: before.placed,
            frames: 1,
            // One new style and three new elements.
            marked: 4,
            ..Counters::default()
        };
        assert_eq!(before, expected);

        // Nothing at all, the same value again, and a name.
        assert_eq!(view.frame(Duration::from_secs(1), &mut fonts), None);
        let tree = view.tree_mut();
        tree.set_style(shown, tall).unwrap();
        tree.set_name(shown, Some("Shown")).unwrap();
        assert_eq!(view.frame(Duration::from_secs(2), &mut fonts), None);
        assert_eq!(view.counters(), before);
        // An element that cannot be seen.
        let green = BoxStyle {
            background: Color::rgb(0, 255, 0),
            ..fixed(10.0, 10.0)
        };
        view.tree_mut().set_style(outside, green).unwrap();
        assert_eq!(view.frame(Duration::from_secs(3), &mut fonts), None);
        assert_eq!(
            view.counters(),
            Counters {
                marked: 5,
                ..before
            }
        );

        // A colour that can be seen needs a frame, but no layout.
        let green = BoxStyle {
            background: Color::rgb(0, 255, 0),
            ..tall
        };
        view.tree_mut().set_style(shown, green).unwrap();
        let frame = view.frame(Duration::from_secs(4), &mut fonts).unwrap();
        assert_eq!(frame.time, Duration::from_secs(4));
        assert_eq!(
            view.counters(),
            Counters {
                frames: 2,
                marked: 6,
                ..before
            }
        );
    }

    #[test]
    fn a_new_size_or_scale_makes_a_frame() {
        let mut fonts = Fonts::without_system();
        let mut view = view(100, 100, 1.0);
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        for (width, scale) in [(120, 1.0), (120, 1.25)] {
            view.set_viewport(Viewport::new(width, 100, scale).unwrap());
            assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
            assert!(view.frame(Duration::ZERO, &mut fonts).is_none());
        }
        assert_eq!(
            view.counters(),
            Counters {
                layouts: 3,
                placed: 3,
                frames: 3,
                ..Counters::default()
            }
        );
    }

    #[test]
    fn the_deepest_tree_fits_on_a_small_stack() {
        // Tests run on threads with 2 MiB, and in debug builds, which need the most.
        let mut view = view(500, 500, 1.6);
        let tree = view.tree_mut();
        let mut parent = tree.root();
        for level in 1..MAX_DEPTH {
            let style = BoxStyle {
                direction: [Direction::Row, Direction::Column][level % 2],
                padding: Insets::all(1.0),
                background: RED,
                ..BoxStyle::default()
            };
            parent = tree.add(parent, style).unwrap();
        }
        assert_eq!(rects(&mut view).len(), MAX_DEPTH - 1);
    }

    #[test]
    fn the_largest_lengths_do_no_harm() {
        let mut fonts = Fonts::without_system();
        let mut view = view(100, 100, 160.0);
        let tree = view.tree_mut();
        let huge = BoxStyle {
            grow: MAX_LENGTH,
            padding: Insets::all(MAX_LENGTH),
            gap: MAX_LENGTH,
            border: MAX_LENGTH,
            border_color: RED,
            radius: MAX_LENGTH,
            ..fixed(MAX_LENGTH, MAX_LENGTH)
        };
        let mut parent = tree.root();
        for _ in 0..40 {
            parent = tree.add(parent, huge).unwrap();
            tree.add(parent, huge).unwrap();
        }
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
    }
}
