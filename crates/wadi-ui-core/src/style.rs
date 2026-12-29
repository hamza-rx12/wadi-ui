//! How an element looks and takes part in layout.

use crate::TreeError;

/// The largest length a style accepts, in logical pixels.
pub const MAX_LENGTH: f32 = 1_000_000.0;

/// The largest scale a style accepts.
pub const MAX_SCALE: f32 = 100.0;

/// A colour in sRGB. The alpha value is not multiplied into the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Color {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Opacity. 0 is invisible and 255 is opaque.
    pub a: u8,
}

impl Color {
    /// Draws nothing.
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);

    /// An opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    /// A colour with an opacity.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// The width or height of an element, including its padding and border.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Length {
    /// As large as the content, or as the parent decides.
    #[default]
    Auto,
    /// Logical pixels. When its parent has too little room, the element still becomes smaller,
    /// unless [`BoxStyle::shrink`] is 0.
    Px(f32),
}

/// A distance on each side, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[allow(missing_docs)]
pub struct Insets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Insets {
    /// The same distance on all sides.
    pub const fn all(distance: f32) -> Self {
        Self::symmetric(distance, distance)
    }

    /// One distance for left and right, and one for top and bottom.
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }
}

/// A distance to the right and down, in logical pixels. Negative numbers go left and up.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[allow(missing_docs)]
pub struct Offset {
    pub x: f32,
    pub y: f32,
}

impl Offset {
    /// To the right and down.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// The direction in which children follow each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum Direction {
    #[default]
    Row,
    Column,
}

/// Where children go across the direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    /// Children without a size of their own fill the space.
    #[default]
    Stretch,
    /// At the start.
    Start,
    /// In the middle.
    Center,
    /// At the end.
    End,
}

/// Where free space goes along the direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Justify {
    /// After the children.
    #[default]
    Start,
    /// On both sides of them.
    Center,
    /// Before them.
    End,
    /// Between them.
    SpaceBetween,
}

/// A shadow around a box. What is under the box itself stays free of it, so that nothing gets
/// darker behind a background that is not opaque.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Shadow {
    /// How far it is moved to the right.
    pub x: f32,
    /// How far it is moved down.
    pub y: f32,
    /// How far its edge fades out. With 0 the edge is sharp.
    pub blur: f32,
    /// Its colour, usually black with a low opacity. A transparent one is no shadow.
    pub color: Color,
}

/// The style of a box. All lengths are in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxStyle {
    /// Width, including padding and border.
    pub width: Length,
    /// Height, including padding and border.
    pub height: Length,
    /// The share of free space this element takes in its parent. 0 takes none.
    ///
    /// If the shares of all children add up to less than 1, the rest stays free.
    pub grow: f32,
    /// How much this element gives way when its parent has too little room, compared with its
    /// neighbours. 1 is normal, and 0 keeps its size.
    pub shrink: f32,
    /// The direction in which children follow each other.
    pub direction: Direction,
    /// Where children go across the direction.
    pub align: Align,
    /// Where free space goes along the direction.
    pub justify: Justify,
    /// Space between the border and the children.
    pub padding: Insets,
    /// Space between neighbouring children.
    pub gap: f32,
    /// Width of the border. On screen it is a whole number of pixels, and at least one.
    pub border: f32,
    /// Colour of the border.
    pub border_color: Color,
    /// Radius of the corners. At most half of the shorter side is used.
    pub radius: f32,
    /// Colour of the area inside the border.
    pub background: Color,
    /// The shadow. It lies over the elements before this one, and takes no space.
    ///
    /// The shadow of the root lies outside of the window. Popups and windows with a frame of their
    /// own have room for it there.
    pub shadow: Shadow,
    /// How much of the element and everything inside of it can be seen, from 0 to 1.
    ///
    /// They fade as one picture, so what is hidden behind a child stays hidden.
    pub opacity: f32,
    /// How far the element is drawn from the place that layout gave it, with everything inside of
    /// it. Nothing else gives way. It moves by whole pixels, so that text stays sharp.
    pub offset: Offset,
    /// How large the element is drawn, with everything inside of it, from 0 to [`MAX_SCALE`]. Its
    /// middle stays where it is, and nothing else gives way.
    pub scale: f32,
    /// How far the element is turned around its middle, with everything inside of it, in degrees and
    /// clockwise.
    pub rotation: f32,
    /// Hides what reaches over the inner edge of the border. The content then no longer keeps
    /// the element from shrinking.
    pub clip: bool,
}

impl Default for BoxStyle {
    fn default() -> Self {
        Self {
            width: Length::Auto,
            height: Length::Auto,
            grow: 0.0,
            shrink: 1.0,
            direction: Direction::Row,
            align: Align::Stretch,
            justify: Justify::Start,
            padding: Insets::all(0.0),
            gap: 0.0,
            border: 0.0,
            border_color: Color::TRANSPARENT,
            radius: 0.0,
            background: Color::TRANSPARENT,
            shadow: Shadow::default(),
            opacity: 1.0,
            offset: Offset::default(),
            scale: 1.0,
            rotation: 0.0,
            clip: false,
        }
    }
}

impl BoxStyle {
    /// Refuses numbers that no layout can use, such as NaN and negative lengths.
    pub(crate) fn check(&self) -> Result<(), TreeError> {
        let length = |length| match length {
            Length::Auto => 0.0,
            Length::Px(value) => value,
        };
        let numbers = [
            ("width", length(self.width)),
            ("height", length(self.height)),
            ("grow", self.grow),
            ("shrink", self.shrink),
            ("padding.top", self.padding.top),
            ("padding.right", self.padding.right),
            ("padding.bottom", self.padding.bottom),
            ("padding.left", self.padding.left),
            ("gap", self.gap),
            ("border", self.border),
            ("radius", self.radius),
        ];
        // The ranges exclude NaN too.
        if !(0.0..=1.0).contains(&self.opacity) {
            return Err(TreeError::InvalidStyle {
                property: "opacity",
            });
        }
        if !(0.0..=MAX_SCALE).contains(&self.scale) {
            return Err(TreeError::InvalidStyle { property: "scale" });
        }
        let Shadow { x, y, blur, .. } = self.shadow;
        let offsets = -MAX_LENGTH..=MAX_LENGTH;
        if !(offsets.contains(&self.offset.x) && offsets.contains(&self.offset.y)) {
            return Err(TreeError::InvalidStyle { property: "offset" });
        }
        if !offsets.contains(&self.rotation) {
            return Err(TreeError::InvalidStyle {
                property: "rotation",
            });
        }
        if !(offsets.contains(&x) && offsets.contains(&y) && (0.0..=MAX_LENGTH).contains(&blur)) {
            return Err(TreeError::InvalidStyle { property: "shadow" });
        }
        match numbers
            .into_iter()
            .find(|(_, value)| !(0.0..=MAX_LENGTH).contains(value))
        {
            Some((property, _)) => Err(TreeError::InvalidStyle { property }),
            None => Ok(()),
        }
    }

    /// Makes the nearest numbers that can be used out of those that a motion made. One that bounces
    /// goes over its end, and that can be the end of what is possible.
    pub(crate) fn make_usable(&mut self) {
        for length in [&mut self.width, &mut self.height] {
            if let Length::Px(value) = length {
                *value = value.clamp(0.0, MAX_LENGTH);
            }
        }
        let Insets {
            top,
            right,
            bottom,
            left,
        } = &mut self.padding;
        let (grow, shrink) = (&mut self.grow, &mut self.shrink);
        let (gap, border, radius) = (&mut self.gap, &mut self.border, &mut self.radius);
        for value in [grow, shrink, top, right, bottom, left, gap, border, radius] {
            *value = value.clamp(0.0, MAX_LENGTH);
        }
        self.opacity = self.opacity.clamp(0.0, 1.0);
        self.scale = self.scale.clamp(0.0, MAX_SCALE);
        let Offset { x, y } = &mut self.offset;
        for value in [x, y, &mut self.rotation] {
            *value = value.clamp(-MAX_LENGTH, MAX_LENGTH);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_numbers_are_refused_by_name() {
        for bad in [f32::NAN, f32::INFINITY, -1.0, MAX_LENGTH * 2.0] {
            let style = BoxStyle {
                gap: bad,
                ..BoxStyle::default()
            };
            assert_eq!(
                style.check(),
                Err(TreeError::InvalidStyle { property: "gap" })
            );
            let style = BoxStyle {
                width: Length::Px(bad),
                ..BoxStyle::default()
            };
            assert_eq!(
                style.check(),
                Err(TreeError::InvalidStyle { property: "width" })
            );
        }
        for bad in [f32::NAN, -0.1, 1.1] {
            let style = BoxStyle {
                opacity: bad,
                ..BoxStyle::default()
            };
            let refused = TreeError::InvalidStyle {
                property: "opacity",
            };
            assert_eq!(style.check(), Err(refused));
        }
        for bad in [f32::NAN, -0.1, MAX_SCALE * 2.0] {
            let style = BoxStyle {
                scale: bad,
                ..BoxStyle::default()
            };
            let refused = TreeError::InvalidStyle { property: "scale" };
            assert_eq!(style.check(), Err(refused));
        }
        for bad in [f32::NAN, f32::INFINITY, -MAX_LENGTH * 2.0] {
            let turned = BoxStyle {
                rotation: bad,
                ..BoxStyle::default()
            };
            let refused = |property| Err(TreeError::InvalidStyle { property });
            assert_eq!(turned.check(), refused("rotation"));
            for offset in [Offset::new(bad, 0.0), Offset::new(0.0, bad)] {
                let style = BoxStyle {
                    offset,
                    ..BoxStyle::default()
                };
                assert_eq!(style.check(), refused("offset"));
            }
        }
        let shadow = |x, blur| BoxStyle {
            shadow: Shadow {
                x,
                blur,
                ..Shadow::default()
            },
            ..BoxStyle::default()
        };
        assert_eq!(shadow(-3.0, 2.0).check(), Ok(()));
        for (x, blur) in [(f32::NAN, 0.0), (0.0, -1.0), (0.0, f32::NAN)] {
            let refused = TreeError::InvalidStyle { property: "shadow" };
            assert_eq!(shadow(x, blur).check(), Err(refused));
        }
        let largest = BoxStyle {
            width: Length::Px(MAX_LENGTH),
            ..BoxStyle::default()
        };
        assert_eq!(largest.check(), Ok(()));
    }

    #[test]
    fn a_motion_that_goes_too_far_ends_in_a_style_that_can_be_used() {
        for far in [-1e9, 1e9] {
            let mut style = BoxStyle {
                width: Length::Px(far),
                height: Length::Px(far),
                grow: far,
                shrink: far,
                padding: Insets::all(far),
                gap: far,
                border: far,
                radius: far,
                opacity: far,
                offset: Offset::new(far, far),
                scale: far,
                rotation: far,
                ..BoxStyle::default()
            };
            style.make_usable();
            assert_eq!(style.check(), Ok(()));
        }
        let mut usable = BoxStyle {
            height: Length::Px(3.0),
            offset: Offset::new(-2.0, 4.0),
            opacity: 0.3,
            ..BoxStyle::default()
        };
        let before = usable;
        usable.make_usable();
        assert_eq!(usable, before);
    }
}
