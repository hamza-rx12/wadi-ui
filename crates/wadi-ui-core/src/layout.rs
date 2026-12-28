//! Lets `taffy` lay out the tree in place, without a second tree to keep in step.
//!
//! `taffy` gets its style values from [`LayoutStyle`], which converts them to physical pixels
//! when asked. It writes results straight into the elements.

use taffy::{
    AlignItems, AvailableSpace, Cache, CacheTree, CoreStyle, Dimension, FlexDirection,
    FlexboxContainerStyle, FlexboxItemStyle, JustifyContent, LayoutFlexboxContainer, LayoutInput,
    LayoutOutput, LayoutPartialTree, LengthPercentage, Line, NodeId, Rect, RequestedAxis, RunMode,
    Size, SizingMode, TraversePartialTree, compute_cached_layout, compute_flexbox_layout,
    compute_leaf_layout,
};

use crate::arena::{Arena, ElementId};
use crate::fonts::Fonts;
use crate::pixels;
use crate::style::{Align, BoxStyle, Direction, Justify, Length};
use crate::tree::{Element, Place, Tree};

/// Brings the place of every element up to date. Returns whether there was anything to do.
pub(crate) fn run(
    tree: &mut Tree,
    fonts: &mut Fonts,
    (width, height): (u32, u32),
    scale: f64,
) -> bool {
    let root = node(tree.root());
    let size = Size {
        width: width as f32,
        height: height as f32,
    };
    let mut pass = Pass {
        elements: &mut tree.elements,
        fonts,
        scale,
        worked: false,
    };
    // Giving the size makes the root fill the view.
    pass.compute_child_layout(
        root,
        LayoutInput {
            known_dimensions: size.map(Some),
            known_dimensions_are_definite: Size {
                width: true,
                height: true,
            },
            parent_size: size.map(Some),
            available_space: size.map(AvailableSpace::Definite),
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            run_mode: RunMode::PerformLayout,
            vertical_margins_are_collapsible: Line::FALSE,
        },
    );
    let worked = pass.worked;
    if worked {
        // Only now the final width of every label is known.
        for element in tree.elements.iter_mut() {
            let (style, place) = (&element.style, element.place);
            if let Some(label) = &mut element.label {
                let around = pixels::scaled(style.padding.left, scale)
                    + pixels::scaled(style.padding.right, scale)
                    + 2.0 * pixels::border(style.border, scale) as f32;
                label.place(fonts, scale, place.width - around);
            }
        }
    }
    worked
}

fn node(id: ElementId) -> NodeId {
    NodeId::from(id.index())
}

struct Pass<'a> {
    elements: &'a mut Arena<Element>,
    fonts: &'a mut Fonts,
    scale: f64,
    worked: bool,
}

impl Pass<'_> {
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
        self.worked = true;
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
