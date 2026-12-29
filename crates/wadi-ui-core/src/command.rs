//! What a painter has to draw.

use std::sync::Arc;

use crate::pixels::{Span, Transform};
use crate::text::Glyphs;
use crate::{Color, ElementId, pixels};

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
    pub(crate) const EMPTY: Self = Self {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    /// A whole picture. It has at most `MAX_PIXELS` on each side.
    pub(crate) fn sized(width: u32, height: u32) -> Self {
        Self {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        }
    }

    /// The box of an element.
    pub(crate) fn between(x: Span, y: Span) -> Self {
        let (left, right) = x.pixels();
        let (top, bottom) = y.pixels();
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The same, with this many pixels more on each side.
    pub(crate) fn grown(self, by: i32) -> Self {
        Self {
            left: self.left.saturating_sub(by),
            top: self.top.saturating_sub(by),
            right: self.right.saturating_add(by),
            bottom: self.bottom.saturating_add(by),
        }
    }

    /// The same, at another place.
    pub(crate) fn moved(self, (x, y): (i32, i32)) -> Self {
        Self {
            left: self.left.saturating_add(x),
            top: self.top.saturating_add(y),
            right: self.right.saturating_add(x),
            bottom: self.bottom.saturating_add(y),
        }
    }

    /// Whether it has no pixels.
    pub fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// The number of pixels.
    pub fn pixels(self) -> u64 {
        let side = |start: i32, end: i32| u64::from(end.saturating_sub(start).max(0) as u32);
        side(self.left, self.right) * side(self.top, self.bottom)
    }

    /// The part that both have. It has no pixels if there is none.
    pub fn intersect(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    /// The smallest area that holds both. One without pixels adds nothing.
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// One step of a picture. Later commands cover earlier ones.
#[derive(Clone, Debug)]
pub struct Command {
    /// What to do.
    pub shape: Shape,
    /// Every pixel that it can change. It is inside of the picture and of all clips around it.
    /// The start and the end of a group have the same.
    pub bounds: PixelRect,
    /// Where the shape goes, or `None` if it stays where its numbers say. The bounds are not part
    /// of the shape, they count in the picture.
    pub transform: Option<Arc<Transform>>,
    pub(crate) element: ElementId,
    /// For the start of a group: the place of its end in the list.
    pub(crate) end: usize,
}

impl Command {
    /// A command that does not come from an element, for tests of painters.
    ///
    /// Every start of a group needs its end, in the right order and with the same bounds. A
    /// painter can panic otherwise. A [`View`](crate::View) always keeps to this.
    pub fn new(shape: Shape, bounds: PixelRect) -> Self {
        Self {
            shape,
            bounds,
            transform: None,
            element: ElementId::NONE,
            end: 0,
        }
    }
}

impl PartialEq for Command {
    /// Whether both draw the same. They can come from different elements.
    fn eq(&self, other: &Self) -> bool {
        (self.bounds, &self.shape, &self.transform)
            == (other.bounds, &other.shape, &other.transform)
    }
}

/// What a [`Command`] does.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// Draws the shadow of a box.
    Shadow(ShadowShape),
    /// Draws a box with a background and a border.
    Box(BoxShape),
    /// A picture at its final size, or a placeholder.
    Image {
        /// Where all of its pixels are, or the inside of the border for a placeholder.
        rect: PixelRect,
        /// The pixels, if available.
        raster: Option<crate::Raster>,
        /// Optional colour for an alpha mask.
        tint: Option<Color>,
    },
    /// Intersects the clip with a polygon in fractions of the box.
    Outline(PixelRect, Arc<[(f32, f32)]>),
    /// Draws a text.
    Text(TextShape),
    /// What follows until [`Shape::FadeEnd`] is drawn as one picture, with this opacity between
    /// 0 and 1.
    Fade(f32),
    /// Ends the last [`Shape::Fade`].
    FadeEnd,
    /// What follows until [`Shape::ClipEnd`] is only visible inside of this area.
    Clip(ClipShape),
    /// Ends the last [`Shape::Clip`].
    ClipEnd,
}

/// An area outside of which nothing is drawn, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipShape {
    /// The area. It may reach outside of the picture.
    pub rect: PixelRect,
    /// Radius of its corners. It may be larger than the area allows.
    pub radius: f32,
}

/// The shadow of a box, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowShape {
    /// What throws it. The shadow has the same size and round corners.
    pub rect: PixelRect,
    /// Radius of the corners of `rect`. It may be larger than the box allows.
    pub radius: f32,
    /// How far the shadow is moved to the right and down.
    pub offset: (i32, i32),
    /// The standard deviation of the blur.
    pub deviation: f32,
    /// Its colour where nothing is blurred.
    pub color: Color,
    /// No shadow is drawn in here, because the box covers it. It has round corners too.
    pub hole: PixelRect,
    /// Radius of the corners of `hole`.
    pub hole_radius: f32,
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
    pub(crate) fn is_visible(&self) -> bool {
        self.background.a > 0 || (self.border > 0 && self.border_color.a > 0)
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
    /// The pixels that its glyphs can touch.
    pub(crate) fn bounds(&self) -> PixelRect {
        let [left, top, right, bottom] = self.glyphs.bounds;
        let (left, right) = pixels::around(self.left, left, right);
        let (top, bottom) = pixels::around(self.top, top, bottom);
        PixelRect {
            left,
            top,
            right,
            bottom,
        }
    }
}
