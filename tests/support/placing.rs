//! Where a compositor puts a popup, by the rules of `xdg_positioner`.

use wayland_protocols::xdg::shell::server::xdg_positioner::{
    Anchor, ConstraintAdjustment, Gravity, Request,
};

/// Left, top, width and height.
pub type Rect = [i32; 4];

/// What a window asked for.
#[derive(Clone, Debug)]
pub struct Rules {
    pub size: (i32, i32),
    pub beside: Rect,
    pub offset: (i32, i32),
    anchor: Anchor,
    gravity: Gravity,
    adjustment: ConstraintAdjustment,
    pub is_reactive: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            size: (0, 0),
            beside: [0, 0, 0, 0],
            offset: (0, 0),
            anchor: Anchor::None,
            gravity: Gravity::None,
            adjustment: ConstraintAdjustment::empty(),
            is_reactive: false,
        }
    }
}

impl Rules {
    pub fn learn(&mut self, request: Request) {
        match request {
            Request::SetSize { width, height } => self.size = (width, height),
            Request::SetAnchorRect {
                x,
                y,
                width,
                height,
            } => self.beside = [x, y, width, height],
            Request::SetOffset { x, y } => self.offset = (x, y),
            Request::SetAnchor { anchor } => self.anchor = anchor.into_result().unwrap(),
            Request::SetGravity { gravity } => self.gravity = gravity.into_result().unwrap(),
            Request::SetConstraintAdjustment {
                constraint_adjustment,
            } => self.adjustment = constraint_adjustment.into_result().unwrap(),
            Request::SetReactive => self.is_reactive = true,
            _ => {}
        }
    }

    /// The place on a screen, for a parent at `origin`, both in the same coordinates.
    pub fn place(&self, origin: (i32, i32), screen: Rect) -> Rect {
        let left = [Anchor::Left, Anchor::TopLeft, Anchor::BottomLeft];
        let right = [Anchor::Right, Anchor::TopRight, Anchor::BottomRight];
        let top = [Anchor::Top, Anchor::TopLeft, Anchor::TopRight];
        let bottom = [Anchor::Bottom, Anchor::BottomLeft, Anchor::BottomRight];
        let to_left = [Gravity::Left, Gravity::TopLeft, Gravity::BottomLeft];
        let to_right = [Gravity::Right, Gravity::TopRight, Gravity::BottomRight];
        let to_top = [Gravity::Top, Gravity::TopLeft, Gravity::TopRight];
        let to_bottom = [Gravity::Bottom, Gravity::BottomLeft, Gravity::BottomRight];
        // -1 is the start, 1 the end.
        let way = |start: bool, end: bool| i32::from(end) - i32::from(start);
        let can = |what| self.adjustment.contains(what);
        let (x, width) = axis(
            origin.0 + self.beside[0],
            self.beside[2],
            way(left.contains(&self.anchor), right.contains(&self.anchor)),
            way(
                to_left.contains(&self.gravity),
                to_right.contains(&self.gravity),
            ),
            (self.offset.0, self.size.0),
            (screen[0], screen[0] + screen[2]),
            [
                can(ConstraintAdjustment::FlipX),
                can(ConstraintAdjustment::SlideX),
                can(ConstraintAdjustment::ResizeX),
            ],
        );
        let (y, height) = axis(
            origin.1 + self.beside[1],
            self.beside[3],
            way(top.contains(&self.anchor), bottom.contains(&self.anchor)),
            way(
                to_top.contains(&self.gravity),
                to_bottom.contains(&self.gravity),
            ),
            (self.offset.1, self.size.1),
            (screen[1], screen[1] + screen[3]),
            [
                can(ConstraintAdjustment::FlipY),
                can(ConstraintAdjustment::SlideY),
                can(ConstraintAdjustment::ResizeY),
            ],
        );
        [x, y, width, height]
    }
}

/// The same for one direction: the start and the length.
fn axis(
    start: i32,
    length: i32,
    anchor: i32,
    gravity: i32,
    (offset, size): (i32, i32),
    (low, high): (i32, i32),
    [can_flip, can_slide, can_resize]: [bool; 3],
) -> (i32, i32) {
    let place = |anchor: i32, gravity: i32| {
        let point = start + (anchor + 1) * length / 2;
        point + offset - (1 - gravity) * size / 2
    };
    let fits = |at: i32| at >= low && at + size <= high;
    let mut at = place(anchor, gravity);
    if !fits(at) && can_flip {
        // Like wlroots, which does not turn the offset around.
        let other = place(-anchor, -gravity);
        at = if fits(other) { other } else { at };
    }
    if !fits(at) && can_slide {
        at = at.min(high - size).max(low);
    }
    if !fits(at) && can_resize {
        let (from, to) = (at.max(low), (at + size).min(high));
        if to > from {
            return (from, to - from);
        }
    }
    (at, size)
}
