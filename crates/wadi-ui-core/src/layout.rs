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
    for index in labels {
        let element = tree.elements.at_mut(index);
        let (style, place) = (&element.style, element.place);
        if let Some(label) = &mut element.label {
            let around = pixels::scaled(style.padding.left, scale)
                + pixels::scaled(style.padding.right, scale)
                + 2.0 * pixels::border(style.border, scale) as f32;
            label.place(fonts, scale, place.width - around);
        }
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

/// Whether the width (along a row) or height (along a column) of an element stays the same,
/// whatever happens inside of it.
fn is_fixed(tree: &Tree, id: ElementId, along: Direction) -> bool {
    let element = tree.elements.at(id.index());
    let Ok(Some(parent)) = tree.parent(id) else {
        // The root fills the view.
        return true;
    };
    let style = &element.style;
    let length = match along {
        Direction::Row => style.width,
        Direction::Column => style.height,
    };
    let around = &tree.elements.at(parent.index()).style;
    if around.direction == along {
        // One that gives way stops at the size of its content, unless that is clipped.
        length != Length::Auto && (style.shrink == 0.0 || style.clip)
    } else {
        let fills = around.align == Align::Stretch;
        length != Length::Auto || (fills && is_fixed(tree, parent, along))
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
        LayoutStyle {
            style: &self.elements.at(id.into()).style,
            scale: self.scale,
        }
    }

    fn cache(&mut self, id: NodeId) -> &mut Cache {
        &mut self.elements.at_mut(id.into()).cache
    }

    /// Lays out an element without looking into the cache.
    fn compute(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        self.placed += 1;
        let Element { style, label, .. } = self.elements.at_mut(id.into());
        let Some(label) = label else {
            return compute_flexbox_layout(self, id, inputs);
        };
        let (fonts, scale) = (&mut *self.fonts, self.scale);
        let style = LayoutStyle { style, scale };
        compute_leaf_layout(
            inputs,
            &style,
            |_, _| 0.0,
            |_, space| {
                let (width, height) = label.measure(fonts, scale, space.width);
                Size { width, height }
            },
        )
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
        self.style(id)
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
        let overflow = match self.style.clip {
            true => Overflow::Hidden,
            false => Overflow::Visible,
        };
        Point {
            x: overflow,
            y: overflow,
        }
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
            Align::Stretch => AlignItems::STRETCH,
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
        self.style.shrink
    }
}
