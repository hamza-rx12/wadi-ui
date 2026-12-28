//! What a painter has to draw.

use std::sync::Arc;

use crate::text::Glyphs;
use crate::{Color, pixels};

/// A rectangle on whole physical pixels. `right` and `bottom` are outside of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PixelRect {
    /// Whether it has no pixels in a picture of this size.
    pub(crate) fn is_outside(self, (width, height): (u32, u32)) -> bool {
        // A picture has at most `MAX_PIXELS` on each side.
        let (width, height) = (width as i32, height as i32);
        self.left.max(0) >= self.right.min(width) || self.top.max(0) >= self.bottom.min(height)
    }
}

/// One step of a picture. Later commands cover earlier ones.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A box with a background and a border.
    Box(BoxShape),
    /// A text.
    Text(TextShape),
}

/// A box in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShape {
    /// The box including its border. It may reach outside of the picture.
    pub rect: PixelRect,
    /// Radius of the outer corners. It may be larger than the box allows.
    pub radius: f32,
    /// Colour inside the border. It also shows through a border that is not opaque.
    pub background: Color,
    /// Width of the border. It lies inside of `rect`.
    pub border: i32,
    /// Colour of the border.
    pub border_color: Color,
}

impl BoxShape {
    pub(crate) fn is_visible(&self, picture: (u32, u32)) -> bool {
        let border = self.border > 0 && self.border_color.a > 0;
        (self.background.a > 0 || border) && !self.rect.is_outside(picture)
    }
}

/// A text in physical pixels.
#[derive(Clone, Debug)]
pub struct TextShape {
    /// The left side, from which glyphs count.
    pub left: i32,
    /// The top, from which glyphs count.
    pub top: i32,
    /// Colour of glyphs without colours of their own.
    pub color: Color,
    /// The glyphs. They are shared with the label, and stay the same until it changes.
    pub glyphs: Arc<Glyphs>,
}

impl PartialEq for TextShape {
    fn eq(&self, other: &Self) -> bool {
        // Most labels did not change, and then there is no need to look at every glyph.
        (self.left, self.top, self.color) == (other.left, other.top, other.color)
            && (Arc::ptr_eq(&self.glyphs, &other.glyphs) || self.glyphs == other.glyphs)
    }
}

impl TextShape {
    pub(crate) fn is_visible(&self, picture: (u32, u32)) -> bool {
        let [left, top, right, bottom] = self.glyphs.bounds;
        let (left, right) = pixels::around(self.left, left, right);
        let (top, bottom) = pixels::around(self.top, top, bottom);
        let rect = PixelRect {
            left,
            top,
            right,
            bottom,
        };
        self.color.a > 0 && !self.glyphs.runs.is_empty() && !rect.is_outside(picture)
    }
}
