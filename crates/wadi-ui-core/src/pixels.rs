//! From logical pixels to the pixels of the screen. All rounding happens in this file.
//!
//! Layout runs in physical pixels that are not rounded. Two things become whole:
//!
//! 1. Border widths, before layout, so equal borders look equal and content starts exactly
//!    where the border ends.
//! 2. The edges of an element, after layout. Widths are never rounded, they follow from the
//!    edges. Neighbours share an edge, so it lands on the same pixel for both.

use crate::Shadow;
use crate::command::PixelRect;
use crate::tree::Place;
use std::fmt;

/// The largest width or height of a view in physical pixels.
pub const MAX_PIXELS: u32 = 16_384;

/// The size of a view in logical pixels, and how many physical pixels each of them has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    width: u32,
    height: u32,
    scale: f64,
}

/// Why a [`Viewport`] was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportError {
    /// The scale is zero, negative or not a number.
    InvalidScale,
    /// A side has no physical pixels, or more than [`MAX_PIXELS`].
    InvalidSize,
}

impl fmt::Display for ViewportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidScale => write!(f, "the scale must be a positive number"),
            Self::InvalidSize => write!(f, "each side needs 1 to {MAX_PIXELS} physical pixels"),
        }
    }
}

impl std::error::Error for ViewportError {}

impl Viewport {
    /// Takes the size in logical pixels.
    pub fn new(width: u32, height: u32, scale: f64) -> Result<Self, ViewportError> {
        if !(scale.is_finite() && scale > 0.0) {
            return Err(ViewportError::InvalidScale);
        }
        let viewport = Self {
            width,
            height,
            scale,
        };
        let allowed = 1..=MAX_PIXELS;
        let (width, height) = viewport.physical_size();
        if allowed.contains(&width) && allowed.contains(&height) {
            Ok(viewport)
        } else {
            Err(ViewportError::InvalidSize)
        }
    }

    /// The size in logical pixels.
    pub fn logical_size(self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The size in physical pixels. Halves round up, as `wp_fractional_scale_v1` asks.
    pub fn physical_size(self) -> (u32, u32) {
        (
            whole(self.width, self.scale),
            whole(self.height, self.scale),
        )
    }

    /// Physical pixels for each logical pixel.
    pub fn scale(self) -> f64 {
        self.scale
    }

    /// With room around it. `None` if that is too large.
    pub(crate) fn with(self, margin: Margin) -> Option<Self> {
        let add = |side: u32, a: u32, b: u32| side.checked_add(a)?.checked_add(b);
        let width = add(self.width, margin.left, margin.right)?;
        let height = add(self.height, margin.top, margin.bottom)?;
        Self::new(width, height, self.scale).ok()
    }
}

/// The room around a window for its shadow, in logical pixels. It is a part of the picture, but
/// not of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct Margin {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Margin {
    /// What a shadow needs.
    pub(crate) fn of(shadow: &Shadow) -> Self {
        if shadow.color.a == 0 {
            return Self::default();
        }
        // At least 1, because both sides of the window are rounded to physical pixels.
        let side = |by: f32| (shadow.blur * REACH + by).ceil().max(1.0) as u32;
        Self {
            left: side(-shadow.x),
            top: side(-shadow.y),
            right: side(shadow.x),
            bottom: side(shadow.y),
        }
    }

    /// Where the window begins in the picture, in physical pixels.
    pub(crate) fn start(self, scale: f64) -> (i32, i32) {
        let start = |side: u32| whole(side, scale) as i32;
        (start(self.left), start(self.top))
    }
}

/// A shadow is not visible any more after this many times its blur.
const REACH: f32 = 1.25;

/// What a shadow looks like in physical pixels: its offset, the standard deviation of its blur,
/// and how far it reaches over its edge.
pub(crate) fn shadow(shadow: &Shadow, scale: f64) -> ((i32, i32), f32, i32) {
    let offset = [shadow.x, shadow.y].map(|by| round(f64::from(by) * scale));
    // As in CSS, the edge fades over the length of the blur on each side.
    let deviation = scaled(shadow.blur, scale) / 2.0;
    let reach = (scaled(shadow.blur, scale) * REACH).ceil() as i32;
    (offset.into(), deviation, reach.saturating_add(1))
}

/// Layout adds up rounded numbers, and may be over a whole one by less than this. A label is
/// content with up to four times as much.
pub(crate) const HAIR: f32 = 1.0 / 256.0;

/// The least number of logical pixels that have room for a length in physical pixels.
pub(crate) fn enough(length: f32, scale: f64) -> u32 {
    let length = f64::from(length - HAIR);
    let has_room = |logical: &u32| f64::from(whole(*logical, scale)) >= length;
    let least = (length / scale).floor().max(1.0) as u32;
    // Rounding can give a pixel or take one, so it is this one or one of the next two.
    let most = least.saturating_add(2);
    (least..most).find(has_room).unwrap_or(most)
}

/// The side of a view in physical pixels.
pub(crate) fn whole(side: u32, scale: f64) -> u32 {
    round(f64::from(side) * scale).max(0) as u32
}

/// A length in physical pixels, not rounded.
pub(crate) fn scaled(length: f32, scale: f64) -> f32 {
    (f64::from(length) * scale) as f32
}

/// Whether the pixel at a point belongs to a box with round corners. The point is not rounded.
pub(crate) fn contains(rect: PixelRect, radius: f32, (x, y): (f64, f64)) -> bool {
    let is_in = |at: f64, start: i32, end: i32| at >= f64::from(start) && at < f64::from(end);
    if !is_in(x, rect.left, rect.right) || !is_in(y, rect.top, rect.bottom) {
        return false;
    }
    let half = |start: i32, end: i32| (f64::from(end) - f64::from(start)) / 2.0;
    let half_width = half(rect.left, rect.right);
    let half_height = half(rect.top, rect.bottom);
    let radius = f64::from(radius).min(half_width).min(half_height);
    // How far the point is outside of the part between the middles of the corners.
    let past = |at: f64, start: i32, half: f64| {
        ((at - f64::from(start) - half).abs() - (half - radius)).max(0.0)
    };
    let past = past(x, rect.left, half_width).hypot(past(y, rect.top, half_height));
    past <= radius
}

/// The nearest whole pixel of something that scrolls.
pub(crate) fn nearest(place: f64) -> i32 {
    round(place)
}

/// The same for places that can be far away, in a long list.
pub(crate) fn nearest_place(place: f64) -> f64 {
    place.round()
}

/// The height of a row in a long list: whole, so that its place does not depend on the rows before
/// it, and never 0.
pub(crate) fn row(height: f32) -> f32 {
    (height - HAIR).ceil().max(1.0)
}

/// How far something has to scroll so that the place `end` in it is at the bottom, `height` below the
/// top. A whole number, so that the pixels are the same as at the start.
pub(crate) fn rest(end: f64, height: f64) -> f64 {
    (end - height - f64::from(HAIR)).ceil()
}

/// How far something has to scroll so that the place `start` in it is at the top.
pub(crate) fn top(start: f64) -> f64 {
    (start + f64::from(HAIR)).floor()
}

/// The width of a border in physical pixels: whole, and visible if there is one at all.
pub(crate) fn border(width: f32, scale: f64) -> i32 {
    if width > 0.0 {
        ((f64::from(width) * scale) as i32).max(1)
    } else {
        0
    }
}

/// The pixels between two places of a line of text that starts at `left`. They are at least `least` wide
/// and do not go beyond `end`, as long as there is room.
pub(crate) fn mark(left: i32, (from, to): (f32, f32), least: i32, end: i32) -> (i32, i32) {
    let at = |place: f32| left.saturating_add(round(place.into()));
    let start = at(from).min(end.saturating_sub(least));
    (start, at(to).max(start.saturating_add(least)))
}

/// Rounds halves up, also below zero, so moving something by whole pixels never changes its
/// size. Values outside of `i32` become the nearest one inside.
fn round(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

/// The pixels that are at least partly covered between two places, counted from `origin`.
pub(crate) fn around(origin: i32, start: f32, end: f32) -> (i32, i32) {
    let start = f64::from(start).floor() as i32;
    let end = f64::from(end).ceil() as i32;
    (origin.saturating_add(start), origin.saturating_add(end))
}

/// The two edges of an element along one axis.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    start: Edge,
    end: Edge,
}

/// Where layout put an edge, and the whole pixel it is drawn at.
#[derive(Clone, Copy, Debug)]
struct Edge {
    exact: f64,
    pixel: i32,
}

/// Layout adds up `f32` values, so an element that touches its parent or the element before it
/// can miss that edge by a tiny amount. Edges closer than this, in physical pixels, are the same.
pub(crate) const SAME_EDGE: f64 = 1.0 / 64.0;

impl Span {
    /// The span of a whole view.
    pub(crate) fn root(length: u32) -> Self {
        let edge = |at: u32| Edge {
            exact: f64::from(at),
            pixel: at as i32,
        };
        Self {
            start: edge(0),
            end: edge(length),
        }
    }

    /// The same, further to the right or down.
    pub(crate) fn moved(self, by: i32) -> Self {
        let moved = |edge: Edge| Edge {
            exact: edge.exact + f64::from(by),
            pixel: edge.pixel.saturating_add(by),
        };
        Self {
            start: moved(self.start),
            end: moved(self.end),
        }
    }

    /// The part inside a border.
    pub(crate) fn inside(self, border: i32) -> Self {
        let moved = |edge: Edge, by: i32| Edge {
            exact: edge.exact + f64::from(by),
            pixel: edge.pixel.saturating_add(by),
        };
        Self {
            start: moved(self.start, border),
            end: moved(self.end, -border),
        }
    }

    /// The span of a child. `outer` is the parent with its border, `self` is without it, and
    /// `before` is the previous child.
    fn child(self, outer: Self, before: Option<Self>, offset: f32, length: f32) -> Self {
        let edge = |offset: f32| {
            let exact = outer.start.exact + f64::from(offset);
            let shared = [self.start, self.end]
                .into_iter()
                .chain(before.map(|before| before.end))
                .find(|known| (known.exact - exact).abs() < SAME_EDGE);
            Edge {
                exact,
                pixel: shared.map_or_else(|| round(exact), |known| known.pixel),
            }
        };
        Self {
            start: edge(offset),
            end: edge(offset + length),
        }
    }

    pub(crate) fn pixels(self) -> (i32, i32) {
        (self.start.pixel, self.end.pixel)
    }

    /// The pixels between two paddings. A line of text that is too long is cut off there.
    pub(crate) fn padded(self, before: f32, after: f32) -> (i32, i32) {
        let start = self.text(before);
        let end = round(self.end.exact - f64::from(after));
        (start, end.max(start))
    }

    /// The pixel at which text starts, `offset` after the start. Counted from the pixel at which
    /// the element is drawn, so text has the same place in equal boxes.
    pub(crate) fn text(self, offset: f32) -> i32 {
        self.start.pixel.saturating_add(round(offset.into()))
    }
}

/// Works out the edges of children, one after the other. Drawing and finding what is under the
/// pointer both use this, so they agree about every pixel.
pub(crate) struct ChildSpans {
    outer: (Span, Span),
    inner: (Span, Span),
    before: Option<(Span, Span)>,
}

impl ChildSpans {
    /// `outer` is the parent with its border, and `inner` is without it.
    pub(crate) fn new(outer: (Span, Span), inner: (Span, Span)) -> Self {
        Self {
            outer,
            inner,
            before: None,
        }
    }

    /// The same for children that are drawn so many pixels higher.
    pub(crate) fn scrolled(mut self, by: i32) -> Self {
        if by != 0 {
            let up = by.saturating_neg();
            self.outer.1 = self.outer.1.moved(up);
            self.inner.1 = self.inner.1.moved(up);
        }
        self
    }

    /// The edges of an element that these are no neighbours of.
    pub(crate) fn alone(&self, place: Place) -> (Span, Span) {
        Self::new(self.outer, self.inner).next(place)
    }

    pub(crate) fn next(&mut self, place: Place) -> (Span, Span) {
        let (inner, outer) = (self.inner, self.outer);
        let (before_x, before_y) = self.before.unzip();
        let x = inner.0.child(outer.0, before_x, place.x, place.width);
        let y = inner.1.child(outer.1, before_y, place.y, place.height);
        self.before = Some((x, y));
        (x, y)
    }
}

/// The two spans of an element that is drawn somewhere else than where layout put it. `by` is not
/// rounded.
pub(crate) fn shifted((x, y): (Span, Span), by: (f64, f64)) -> (Span, Span) {
    // Nearly always. Rounding takes longer than everything else here.
    if by == (0.0, 0.0) {
        return (x, y);
    }
    (x.moved(round(by.0)), y.moved(round(by.1)))
}

/// The middle of a box.
pub(crate) fn middle(rect: PixelRect) -> (f64, f64) {
    let middle = |start: i32, end: i32| (f64::from(start) + f64::from(end)) / 2.0;
    (middle(rect.left, rect.right), middle(rect.top, rect.bottom))
}

/// Scales, turns and moves what is drawn. With `[a, b, c, d, e, f]`, a point goes from `(x, y)` to
/// `(a x + c y + e, b x + d y + f)`. These are physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform(pub [f64; 6]);

impl Transform {
    /// Scales and turns around a point.
    pub(crate) fn about((x, y): (f64, f64), scale: f32, degrees: f32) -> Self {
        let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
        let [a, b] = [cos, sin].map(|part| part * f64::from(scale));
        Self([a, b, -b, a, x - a * x + b * y, y - b * x - a * y])
    }

    /// Both: first this one, and then the one around it.
    pub(crate) fn then(self, outer: Self) -> Self {
        let Self([a, b, c, d, e, f]) = self;
        let (e, f) = outer.apply((e, f));
        let Self([oa, ob, oc, od, ..]) = outer;
        Self([
            oa * a + oc * b,
            ob * a + od * b,
            oa * c + oc * d,
            ob * c + od * d,
            e,
            f,
        ])
    }

    pub(crate) fn apply(self, (x, y): (f64, f64)) -> (f64, f64) {
        let Self([a, b, c, d, e, f]) = self;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// The point that goes to this one. With a scale of 0 all of them go to one, and this returns the
    /// same point.
    pub(crate) fn undo(self, (x, y): (f64, f64)) -> (f64, f64) {
        let Self([a, b, c, d, e, f]) = self;
        let area = a * d - b * c;
        if area == 0.0 {
            return (x, y);
        }
        let (x, y) = (x - e, y - f);
        ((d * x - c * y) / area, (a * y - b * x) / area)
    }

    /// Every pixel that the content of a box can touch.
    pub(crate) fn cover(self, rect: PixelRect) -> PixelRect {
        if rect.is_empty() {
            return PixelRect::EMPTY;
        }
        let [left, top, right, bottom] =
            [rect.left, rect.top, rect.right, rect.bottom].map(f64::from);
        let corners = [(left, top), (right, top), (left, bottom), (right, bottom)];
        let (min, max) = extent(corners.map(|corner| self.apply(corner)));
        // One more, because a painter rounds too.
        PixelRect {
            left: min.0.floor() as i32,
            top: min.1.floor() as i32,
            right: max.0.ceil() as i32,
            bottom: max.1.ceil() as i32,
        }
        .grown(1)
    }
}

/// The smallest and the largest numbers of some points.
pub(crate) fn extent(points: [(f64, f64); 4]) -> ((f64, f64), (f64, f64)) {
    let less = |a: (f64, f64), b: (f64, f64)| (a.0.min(b.0), a.1.min(b.1));
    let more = |a: (f64, f64), b: (f64, f64)| (a.0.max(b.0), a.1.max(b.1));
    points[1..]
        .iter()
        .fold((points[0], points[0]), |(min, max), point| {
            (less(min, *point), more(max, *point))
        })
}

/// Where something of this size is, in the middle of a box that can be smaller.
pub(crate) fn centred(size: (u32, u32), inside: PixelRect) -> PixelRect {
    let middle =
        |start: i32, end: i32, side: u32| start + (end - start - side as i32).div_euclid(2);
    let left = middle(inside.left, inside.right, size.0);
    let top = middle(inside.top, inside.bottom, size.1);
    PixelRect {
        left,
        top,
        right: left.saturating_add(size.0 as i32),
        bottom: top.saturating_add(size.1 as i32),
    }
}

/// Part of a source axis contributing to one output pixel. Shrinking averages
/// all covered pixels. Enlarging blends the two nearest pixel centres.
#[derive(Clone, Copy, Debug)]
pub struct Samples {
    start: f64,
    end: f64,
}

impl Samples {
    /// Maps one axis, centring both the crop and any transparent margins.
    pub fn axis(source: u32, target: u32, scale: f64) -> impl Iterator<Item = Option<Self>> {
        let source = f64::from(source);
        let extent = (source * scale).round().max(1.0);
        let step = source / extent;
        let width = step.max(1.0);
        let first = ((f64::from(target) - extent) * 0.5).floor();
        (0..target).map(move |i| {
            let at = f64::from(i) - first;
            let centre = (at + 0.5) * step;
            (0.0..extent).contains(&at).then(|| Self {
                start: (centre - width * 0.5).max(0.0),
                end: (centre + width * 0.5).min(source),
            })
        })
    }

    /// Source indices in order and how much each one contributes.
    pub fn weights(self) -> impl Iterator<Item = (usize, f32)> {
        let parts = self.start.floor() as usize..self.end.ceil() as usize;
        parts.map(move |i| {
            let overlap = self.end.min(i as f64 + 1.0) - self.start.max(i as f64);
            (i, (overlap / (self.end - self.start)) as f32)
        })
    }
}

/// Smallest whole extent that can be reduced to the requested size.
pub fn jpeg_extent(source: u16, scale: f64) -> u16 {
    (f64::from(source) * scale).ceil().max(1.0) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_viewport_rounds_halves_up() {
        let size = |w, h, scale| Viewport::new(w, h, scale).map(Viewport::physical_size);
        assert_eq!(size(100, 50, 1.5), Ok((150, 75)));
        assert_eq!(size(1801, 33, 1.6), Ok((2882, 53)));
        assert_eq!(size(10, 2, 1.25), Ok((13, 3)));
    }

    #[test]
    fn a_viewport_without_pixels_or_with_too_many_is_refused() {
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let refused = Viewport::new(10, 10, scale);
            assert_eq!(refused, Err(ViewportError::InvalidScale));
        }
        for (width, height, scale) in [
            (0, 10, 1.0),
            (1, 1, 0.1),
            (MAX_PIXELS + 1, 1, 1.0),
            (u32::MAX, 1, 1e300),
        ] {
            let refused = Viewport::new(width, height, scale);
            assert_eq!(refused, Err(ViewportError::InvalidSize));
        }
        assert!(Viewport::new(MAX_PIXELS, 1, 1.0).is_ok());
    }

    #[test]
    fn a_length_gets_enough_room_and_no_more() {
        for scale in [1.0, 1.25, 1.6, 2.0] {
            for tenth in 1..2000 {
                let length = tenth as f32 / 10.0;
                let logical = enough(length, scale);
                let room = |logical: u32| whole(logical, scale);
                assert!(room(logical) as f32 >= length - HAIR);
                let is_least = logical == 1 || (room(logical - 1) as f32) < length - HAIR;
                assert!(is_least, "{length} at {scale}");
            }
        }
        assert_eq!(enough(0.0, 1.0), 1);
        assert_eq!(
            [100.000_1, 100.01].map(|length| enough(length, 1.0)),
            [100, 101]
        );
    }

    #[test]
    fn a_thin_border_stays_visible_and_none_stays_none() {
        assert_eq!(border(1.0, 1.0), 1);
        assert_eq!(border(1.0, 1.6), 1);
        assert_eq!(border(2.0, 1.6), 3);
        assert_eq!(border(0.2, 1.0), 1);
        assert_eq!(border(0.0, 2.0), 0);
    }

    #[test]
    fn whole_steps_never_change_a_size() {
        for step in -3..3 {
            assert_eq!(round(0.5 + f64::from(step)), 1 + step);
        }
    }

    #[test]
    fn a_child_that_misses_the_edge_by_a_hair_still_reaches_it() {
        let parent = Span {
            start: Edge {
                exact: 0.0,
                pixel: 0,
            },
            end: Edge {
                exact: 12.5,
                pixel: 13,
            },
        };
        let child = parent.child(parent, None, 5.0, 7.499_99);
        assert_eq!(child.pixels(), (5, 13));
        // Alone it would have ended one pixel earlier.
        assert_eq!(round(child.end.exact), 12);
    }
}
