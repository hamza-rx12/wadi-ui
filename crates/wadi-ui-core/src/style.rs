//! How an element looks and takes part in layout.

use crate::TreeError;

/// The largest length a style accepts, in logical pixels.
pub const MAX_LENGTH: f32 = 1_000_000.0;

/// A colour in sRGB. The alpha value is not multiplied into the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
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
        }
    }
}

impl BoxStyle {
    /// Whether changing `self` to `new` can move or resize anything.
    ///
    /// Names every field, so a new one does not compile until it is sorted in here.
    pub(crate) fn layout_differs(&self, new: &Self) -> bool {
        let Self {
            width,
            height,
            grow,
            shrink,
            direction,
            align,
            justify,
            padding,
            gap,
            border,
            // These only change how an element looks.
            border_color: _,
            radius: _,
            background: _,
        } = *self;
        width != new.width
            || height != new.height
            || grow != new.grow
            || shrink != new.shrink
            || direction != new.direction
            || align != new.align
            || justify != new.justify
            || padding != new.padding
            || gap != new.gap
            || border != new.border
    }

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
        // The range excludes NaN too.
        match numbers
            .into_iter()
            .find(|(_, value)| !(0.0..=MAX_LENGTH).contains(value))
        {
            Some((property, _)) => Err(TreeError::InvalidStyle { property }),
            None => Ok(()),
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
        let largest = BoxStyle {
            width: Length::Px(MAX_LENGTH),
            ..BoxStyle::default()
        };
        assert_eq!(largest.check(), Ok(()));
    }

    #[test]
    fn colours_and_corners_do_not_affect_layout() {
        let old = BoxStyle::default();
        let look = BoxStyle {
            background: Color::rgb(1, 2, 3),
            border_color: Color::rgb(1, 2, 3),
            radius: 4.0,
            ..old
        };
        assert!(!old.layout_differs(&look));
        assert!(old.layout_differs(&BoxStyle { border: 1.0, ..old }));
    }
}
