//! Lets `taffy` lay out the tree in place, without a second tree to keep in step.
//!
//! `taffy` gets its style values from [`LayoutStyle`], which converts them to physical pixels
//! when asked. It writes results straight into the elements.

use taffy::{
    AlignItems, AvailableSpace, Cache, CacheTree, CoreStyle, Dimension, FlexDirection,
    FlexboxContainerStyle, FlexboxItemStyle, JustifyContent, LayoutFlexboxContainer, LayoutInput,
    LayoutOutput, LayoutPartialTree, LengthPercentage, Line, NodeId, Overflow, Point, Rect,
    RequestedAxis, RunMode, Size, SizingMode, TraversePartialTree, compute_cached_layout,
    compute_flexbox_layout, compute_leaf_layout,
};

use crate::arena::{Arena, ElementId};
use crate::fonts::Fonts;
use crate::pixels;
use crate::rows::Rows;
use crate::style::{Align, BoxStyle, Direction, Justify, Length};
use crate::tree::{Element, Place, Tree};

/// Work done by layout.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Work {
    /// Whether there was anything to do.
    pub(crate) any: bool,
    /// How often the size or the content of an element was worked out.
    pub(crate) placed: u64,
}

/// Brings the place of every element up to date.
///
/// Starts at the nearest elements around each change whose size cannot change by it.
pub(crate) fn run(
    tree: &mut Tree,
    fonts: &mut Fonts,
    (width, height): (u32, u32),
    scale: f64,
) -> Work {
    let mut starts = std::mem::take(&mut tree.unplaced);
    // When an element is removed, the one around it is laid out again.
    starts.retain(|start| tree.contains(*start));
    for start in &mut starts {
        *start = fixed(tree, *start);
    }
    if starts.contains(&tree.root()) {
        // Everything that changed is inside of it.
        starts.clear();
        starts.push(tree.root());
    }
    // Outer ones first. They also reach the changes further inside.
    starts.sort_by_cached_key(|start| tree.depth(*start));
    let root = tree.root();
    let mut pass = Pass {
        elements: &mut tree.elements,
        fonts,
        scale,
        placed: 0,
        labels: Vec::new(),
    };
    for start in &starts {
        let place = &mut pass.elements.at_mut(start.index()).place;
        let is_root = *start == root;
        if is_root {
            (place.width, place.height) = (width as f32, height as f32);
        }
        let size = Size {
            width: place.width,
            height: place.height,
        };
        let id = node(*start);
        pass.place(id, size);
    }
    let (placed, labels) = (pass.placed, pass.labels);
    // Only now the final width of these labels is known.
    let focused = tree.attention.focused.map(|id| id.index());
    for index in labels {
        let element = tree.elements.at_mut(index);
        element.place_text(fonts, scale, focused == Some(index));
    }
    starts.clear();
    tree.unplaced = starts;
    Work {
        any: placed > 0,
        placed,
    }
}

/// The size that everything together would like to have, in physical pixels. If it is wider than
/// `width`, texts wrap there.
pub(crate) fn natural(
    tree: &mut Tree,
    fonts: &mut Fonts,
    scale: f64,
    width: Option<f32>,
) -> (Size<f32>, Work) {
    let root = node(tree.root());
    let mut pass = Pass {
        elements: &mut tree.elements,
        fonts,
        scale,
        placed: 0,
        labels: Vec::new(),
    };
    let mut measure = |width: Option<f32>| {
        let inputs = LayoutInput {
            known_dimensions: Size {
                width,
                height: None,
            },
            known_dimensions_are_definite: Size {
                width: width.is_some(),
                height: false,
            },
            parent_size: Size::NONE,
            available_space: Size {
                width: AvailableSpace::MaxContent,
                height: AvailableSpace::MaxContent,
            },
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            run_mode: RunMode::ComputeSize,
            vertical_margins_are_collapsible: Line::FALSE,
        };
        pass.compute_child_layout(root, inputs).size
    };
    let free = measure(None);
    let size = match width.filter(|width| width + pixels::HAIR < free.width) {
        Some(width) => measure(Some(width)),
        None => free,
    };
    let placed = pass.placed;
    let any = placed > 0;
    (size, Work { any, placed })
}

/// The nearest element whose size does not depend on what is inside of it: the element itself or
/// one around it.
fn fixed(tree: &Tree, id: ElementId) -> ElementId {
    let is_fixed = |id: &ElementId| {
        [Direction::Row, Direction::Column]
            .into_iter()
            .all(|along| is_fixed(tree, *id, along))
    };
    tree.ancestors(id).find(is_fixed).unwrap_or(tree.root())
}

/// Whether children without a size are as wide as their column, or as high as their row. A row that
/// scrolls leaves them as high as they like to be.
fn stretches(element: &Element) -> bool {
    let style = &element.style;
    style.align == Align::Stretch
        && !(element.scroller().is_some() && style.direction == Direction::Row)
}

/// Whether the width (along a row) or height (along a column) of an element stays the same,
/// whatever happens inside of it.
fn is_fixed(tree: &Tree, id: ElementId, along: Direction) -> bool {
    let element = tree.elements.at(id.index());
    let Ok(Some(parent)) = tree.parent(id) else {
        // The root fills the view.
        return true;
    };
    if element.rows().is_some() {
        return true;
    }
    let style = &element.style;
    let length = match along {
        Direction::Row => style.width,
        Direction::Column => style.height,
    };
    let around = tree.elements.at(parent.index());
    if around.style.direction == along {
        // One that gives way stops at the size of its content, unless that is clipped.
        length != Length::Auto && (style.shrink == 0.0 || element.gives_way(along))
    } else {
        length != Length::Auto || (stretches(around) && is_fixed(tree, parent, along))
    }
}

impl Element {
    /// Whether it can be smaller than its content. A field shows only a part of its line, but always the
    /// whole height of it.
    fn gives_way(&self, along: Direction) -> bool {
        let is_whole = self.writing().is_some() && !self.style.clip;
        self.clips() && !(is_whole && along == Direction::Column)
    }

    fn clipping(&self) -> Point<bool> {
        Point {
            x: self.gives_way(Direction::Row),
            y: self.gives_way(Direction::Column),
        }
    }

    /// Makes the glyphs for the width that layout decided on.
    pub(crate) fn place_text(&mut self, fonts: &mut Fonts, scale: f64, has_focus: bool) {
        let style = &self.style;
        let around = pixels::scaled(style.padding.left, scale)
            + pixels::scaled(style.padding.right, scale)
            + 2.0 * pixels::border(style.border, scale) as f32;
        let width = self.place.width - around;
        if let Some((writing, label)) = self.writing_mut() {
            writing.place(label, fonts, scale, width, has_focus);
        } else if let Some(label) = &mut self.label {
            label.place(fonts, scale, width);
        }
    }
}

fn node(id: ElementId) -> NodeId {
    NodeId::from(id.index())
}

struct Pass<'a> {
    elements: &'a mut Arena<Element>,
    fonts: &'a mut Fonts,
    scale: f64,
    /// Counts the elements that were worked out.
    placed: u64,
    /// The labels that may have another width now.
    labels: Vec<usize>,
}

impl Pass<'_> {
    /// Places everything inside of an element whose size is known.
    fn place(&mut self, id: NodeId, size: Size<f32>) {
        self.note_label(id);
        self.compute_child_layout(
            id,
            LayoutInput {
                known_dimensions: size.map(Some),
                known_dimensions_are_definite: Size {
                    width: true,
                    height: true,
                },
                parent_size: size.map(Some),
                available_space: size.map(AvailableSpace::Definite),
                sizing_mode: SizingMode::ContentSize,
                axis: RequestedAxis::Both,
                run_mode: RunMode::PerformLayout,
                vertical_margins_are_collapsible: Line::FALSE,
            },
        );
    }

    fn note_label(&mut self, id: NodeId) {
        let index = id.into();
        if self.elements.at(index).label.is_some() {
            self.labels.push(index);
        }
    }

    fn style(&self, id: NodeId) -> LayoutStyle<'_> {
        let element = self.elements.at(id.into());
        LayoutStyle {
            style: &element.style,
            scale: self.scale,
            clips: element.clipping(),
            stretches: stretches(element),
            keeps_size: false,
        }
    }

    fn cache(&mut self, id: NodeId) -> &mut Cache {
        &mut self.elements.at_mut(id.into()).cache
    }

    /// Lays out an element without looking into the cache.
    fn compute(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        self.placed += 1;
        let element = self.elements.at_mut(id.into());
        if element.rows().is_some() {
            return self.compute_rows(id, inputs);
        }
        let clips = element.clipping();
        let Element {
            style,
            label,
            extras,
            ..
        } = element;
        let Some(label) = label else {
            return compute_flexbox_layout(self, id, inputs);
        };
        let writing = extras.as_deref_mut().and_then(|e| e.writing.as_deref_mut());
        let (fonts, scale) = (&mut *self.fonts, self.scale);
        let style = LayoutStyle {
            style,
            scale,
            clips,
            stretches: false,
            keeps_size: false,
        };
        compute_leaf_layout(
            inputs,
            &style,
            |_, _| 0.0,
            |_, space| {
                let (width, height) = match writing {
                    Some(writing) => writing.measure(&label.style, fonts, scale, space.width),
                    None => label.measure(fonts, scale, space.width),
                };
                Size { width, height }
            },
        )
    }
}

/// Long lists. `taffy` sees them as empty boxes.
impl Pass<'_> {
    fn compute_rows(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        let output = compute_leaf_layout(inputs, &self.style(id), |_, _| 0.0, |_, _| Size::ZERO);
        if inputs.run_mode == RunMode::PerformLayout {
            let list = self.elements.at_mut(id.into());
            let rows = list.scroller_mut().and_then(|list| list.rows.take());
            if let Some(mut rows) = rows {
                self.place_rows(id, &mut rows, output.size.width);
                if let Some(list) = self.elements.at_mut(id.into()).scroller_mut() {
                    list.rows = Some(rows);
                }
            }
        }
        output
    }

    /// Puts rows with a whole height below each other.
    fn place_rows(&mut self, id: NodeId, rows: &mut Rows, width: f32) {
        let list: usize = id.into();
        let scale = self.scale;
        let style = &self.elements.at(list).style;
        let border = pixels::border(style.border, scale) as f32;
        let left = pixels::scaled(style.padding.left, scale) + border;
        let right = pixels::scaled(style.padding.right, scale) + border;
        let gap = pixels::nearest_place(pixels::scaled(style.gap, scale).into());
        let start = border + pixels::scaled(style.padding.top, scale);
        let width = (width - left - right).max(0.0);
        let elements: Vec<_> = rows.elements().collect();
        let is_here = |pass: &Self, row: &ElementId| {
            let parent = pass.elements.get(*row).and_then(|row| row.parent);
            parent.is_some_and(|parent| parent.index() == list)
        };
        let mut found = Vec::with_capacity(elements.len());
        for (at, row) in elements.into_iter().enumerate() {
            let Some(row) = row.filter(|row| is_here(self, row)) else {
                continue;
            };
            let inputs = |height: Option<f32>, run_mode| LayoutInput {
                known_dimensions: Size {
                    width: Some(width),
                    height,
                },
                known_dimensions_are_definite: Size {
                    width: true,
                    height: height.is_some(),
                },
                parent_size: Size {
                    width: Some(width),
                    height: None,
                },
                available_space: Size {
                    width: AvailableSpace::Definite(width),
                    height: height.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
                },
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                run_mode,
                vertical_margins_are_collapsible: Line::FALSE,
            };
            let size = self.compute_child_layout(node(row), inputs(None, RunMode::ComputeSize));
            let height = pixels::row(size.size.height);
            self.compute_child_layout(node(row), inputs(Some(height), RunMode::PerformLayout));
            rows.measure(at, height.into());
            found.push((at, row, height));
        }
        let has_jumped = rows.line_up(start.into(), gap);
        let children = &self.elements.at(list).children;
        if children.len() > found.len() {
            // Somebody added others, and nobody knows where they belong.
            let is_row = |child: &ElementId| found.iter().any(|(_, row, _)| row == child);
            let others = children.iter().filter(|child| !is_row(child)).copied();
            for other in others.collect::<Vec<_>>() {
                let element = self.elements.at_mut(other.index());
                element.place = Place {
                    y: rows.out_of_sight() as f32,
                    ..Place::default()
                };
                element.forget_place();
            }
        }
        for (at, row, height) in found {
            let (y, is_far) = rows.place(at);
            let element = self.elements.at_mut(row.index());
            element.place = Place {
                x: left,
                y: y as f32,
                // One that nobody can see has no place to glide from.
                width: if is_far { 0.0 } else { width },
                height,
            };
            if has_jumped {
                element.forget_place();
            }
            self.note_label(node(row));
        }
    }
}

struct Children<'a>(std::slice::Iter<'a, ElementId>);

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        self.0.next().map(|id| node(*id))
    }
}

impl TraversePartialTree for Pass<'_> {
    type ChildIter<'a>
        = Children<'a>
    where
        Self: 'a;

    fn child_ids(&self, id: NodeId) -> Children<'_> {
        Children(self.elements.at(id.into()).children.iter())
    }

    fn child_count(&self, id: NodeId) -> usize {
        self.elements.at(id.into()).children.len()
    }

    fn get_child_id(&self, id: NodeId, index: usize) -> NodeId {
        node(self.elements.at(id.into()).children[index])
    }
}

impl LayoutPartialTree for Pass<'_> {
    type CoreContainerStyle<'a>
        = LayoutStyle<'a>
    where
        Self: 'a;
    type CustomIdent = String;

    fn get_core_container_style(&self, id: NodeId) -> LayoutStyle<'_> {
        self.style(id)
    }

    fn set_unrounded_layout(&mut self, id: NodeId, layout: &taffy::Layout) {
        self.elements.at_mut(id.into()).place = Place {
            x: layout.location.x,
            y: layout.location.y,
            width: layout.size.width,
            height: layout.size.height,
        };
        self.note_label(id);
    }

    fn compute_child_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        compute_cached_layout(self, id, inputs, Self::compute)
    }
}

impl LayoutFlexboxContainer for Pass<'_> {
    type FlexboxContainerStyle<'a>
        = LayoutStyle<'a>
    where
        Self: 'a;
    type FlexboxItemStyle<'a>
        = LayoutStyle<'a>
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, id: NodeId) -> LayoutStyle<'_> {
        self.style(id)
    }

    fn get_flexbox_child_style(&self, id: NodeId) -> LayoutStyle<'_> {
        let parent = self.elements.at(id.into()).parent;
        let parent = parent.and_then(|parent| self.elements.get(parent));
        let scrolls = |parent: &Element| {
            parent.scroller().is_some() && parent.style.direction == Direction::Column
        };
        LayoutStyle {
            keeps_size: parent.is_some_and(scrolls),
            ..self.style(id)
        }
    }
}

impl CacheTree for Pass<'_> {
    fn cache_get(&self, id: NodeId, inputs: &LayoutInput) -> Option<LayoutOutput> {
        self.elements.at(id.into()).cache.get(inputs)
    }

    fn cache_store(&mut self, id: NodeId, inputs: &LayoutInput, output: LayoutOutput) {
        self.cache(id).store(inputs, output);
    }

    fn cache_clear(&mut self, id: NodeId) {
        self.cache(id).clear();
    }
}

/// A style as `taffy` sees it, in physical pixels.
struct LayoutStyle<'a> {
    style: &'a BoxStyle,
    scale: f64,
    /// Whether it can be smaller than its content.
    /// Whether the content does not count for the smallest size.
    clips: Point<bool>,
    /// See [`stretches`].
    stretches: bool,
    /// Whether it does not give way when there is no room, because it can scroll there.
    keeps_size: bool,
}

impl LayoutStyle<'_> {
    fn length(&self, value: f32) -> LengthPercentage {
        LengthPercentage::length(pixels::scaled(value, self.scale))
    }

    fn dimension(&self, value: Length) -> Dimension {
        match value {
            Length::Auto => Dimension::auto(),
            Length::Px(value) => Dimension::length(pixels::scaled(value, self.scale)),
        }
    }
}

impl CoreStyle for LayoutStyle<'_> {
    type CustomIdent = String;

    fn size(&self) -> Size<Dimension> {
        Size {
            width: self.dimension(self.style.width),
            height: self.dimension(self.style.height),
        }
    }

    fn overflow(&self) -> Point<Overflow> {
        self.clips.map(|clips| match clips {
            true => Overflow::Hidden,
            false => Overflow::Visible,
        })
    }

    fn padding(&self) -> Rect<LengthPercentage> {
        let padding = self.style.padding;
        Rect {
            left: self.length(padding.left),
            right: self.length(padding.right),
            top: self.length(padding.top),
            bottom: self.length(padding.bottom),
        }
    }

    fn border(&self) -> Rect<LengthPercentage> {
        let width = pixels::border(self.style.border, self.scale) as f32;
        let width = LengthPercentage::length(width);
        Rect {
            left: width,
            right: width,
            top: width,
            bottom: width,
        }
    }
}

impl FlexboxContainerStyle for LayoutStyle<'_> {
    fn flex_direction(&self) -> FlexDirection {
        match self.style.direction {
            Direction::Row => FlexDirection::Row,
            Direction::Column => FlexDirection::Column,
        }
    }

    fn gap(&self) -> Size<LengthPercentage> {
        let gap = self.length(self.style.gap);
        Size {
            width: gap,
            height: gap,
        }
    }

    fn align_items(&self) -> AlignItems {
        match self.style.align {
            Align::Stretch if self.stretches => AlignItems::STRETCH,
            Align::Stretch => AlignItems::START,
            Align::Start => AlignItems::START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::END,
        }
    }

    fn justify_content(&self) -> JustifyContent {
        match self.style.justify {
            Justify::Start => JustifyContent::START,
            Justify::Center => JustifyContent::CENTER,
            Justify::End => JustifyContent::END,
            Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
        }
    }
}

impl FlexboxItemStyle for LayoutStyle<'_> {
    fn flex_grow(&self) -> f32 {
        self.style.grow
    }

    fn flex_shrink(&self) -> f32 {
        if self.keeps_size {
            0.0
        } else {
            self.style.shrink
        }
    }
}
