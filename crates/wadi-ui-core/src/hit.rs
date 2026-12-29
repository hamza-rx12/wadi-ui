//! Which element is at a point.

use crate::command::PixelRect;
use crate::pixels::{self, ChildSpans, Span};
use crate::{ElementId, Tree, Viewport};

/// The element that is drawn last at a point, in physical pixels, whether it reacts or not.
///
/// It uses the same edges as drawing, so what looks hit is hit.
pub(crate) fn test(tree: &Tree, viewport: Viewport, point: (f64, f64)) -> Option<ElementId> {
    let (width, height) = viewport.physical_size();
    let root = (Span::root(width), Span::root(height));
    let is_inside = pixels::contains(PixelRect::sized(width, height), 0.0, point);
    is_inside.then(|| visit(tree, viewport.scale(), tree.root(), root, point))?
}

/// Looks at an element and everything inside of it. The tree limits how deep this goes.
fn visit(
    tree: &Tree,
    scale: f64,
    id: ElementId,
    (x, y): (Span, Span),
    point: (f64, f64),
) -> Option<ElementId> {
    let element = tree.elements.get(id)?;
    let style = &element.style;
    if style.opacity == 0.0 {
        return None;
    }
    let radius = pixels::scaled(style.radius, scale);
    let rect = PixelRect::between(x, y);
    if style.scale == 0.0 {
        return None;
    }
    let transform = element.transform(pixels::middle(rect));
    let point = transform.map_or(point, |transform| transform.undo(point));
    let outline = tree.extras(id).and_then(|extras| extras.outline.as_deref());
    let is_inside = outline.is_none_or(|corners| is_between(corners, rect, point));
    let border = pixels::border(style.border, scale);
    let inner = (x.inside(border), y.inside(border));
    let is_image = tree.extras(id).is_some_and(|e| e.picture.is_some());
    let is_visible = !(element.clips() || is_image) || {
        let radius = (radius - border as f32).max(0.0);
        is_inside && pixels::contains(PixelRect::between(inner.0, inner.1), radius, point)
    };
    if is_visible {
        let mut children = ChildSpans::new((x, y), inner).scrolled(element.scrolled());
        let places: Vec<_> = element
            .children
            .iter()
            .filter_map(|child| {
                let element = tree.elements.get(*child)?;
                let place = children.next(element.place);
                Some((*child, pixels::shifted(place, element.shift(scale))))
            })
            .collect();
        // The last one is drawn over the others.
        let mut places = places.into_iter().rev();
        if let Some(hit) = places.find_map(|(child, place)| visit(tree, scale, child, place, point))
        {
            return Some(hit);
        }
    }
    (is_inside && pixels::contains(rect, radius, point)).then_some(id)
}

/// Whether a point is between corners, which are fractions of a box.
fn is_between(corners: &[(f32, f32)], rect: PixelRect, (x, y): (f64, f64)) -> bool {
    let place = |fraction: f32, start: i32, end: i32| {
        f64::from(start) + f64::from(fraction) * f64::from(end - start)
    };
    let corner = |(x, y): (f32, f32)| {
        (
            place(x, rect.left, rect.right),
            place(y, rect.top, rect.bottom),
        )
    };
    // A line from the point to the left crosses the edge an odd number of times.
    let mut is_inside = false;
    let Some(last) = corners.last() else {
        return false;
    };
    let mut last = corner(*last);
    for next in corners.iter().copied().map(corner) {
        if (next.1 > y) != (last.1 > y)
            && x < (last.0 - next.0) * (y - next.1) / (last.1 - next.1) + next.0
        {
            is_inside = !is_inside;
        }
        last = next;
    }
    is_inside
}
