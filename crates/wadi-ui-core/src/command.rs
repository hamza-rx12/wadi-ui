//! What a painter has to draw.

use crate::Color;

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
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// A box with a background and a border.
    Box(BoxShape),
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
