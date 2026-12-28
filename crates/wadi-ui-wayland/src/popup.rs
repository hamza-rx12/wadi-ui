//! Surfaces that belong to another one, such as menus.

use smithay_client_toolkit::shell::xdg::popup::{Popup, PopupConfigure, PopupHandler};
use smithay_client_toolkit::shell::xdg::{XdgPositioner, XdgShell};
use wadi_ui_core::{Align, MAX_PIXELS};
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_protocols::xdg::shell::client::xdg_positioner::{
    Anchor, ConstraintAdjustment, Gravity,
};

use crate::Event;
use crate::connection::State;
use crate::surface::{Role, Surface};

/// The side of something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum Side {
    Above,
    #[default]
    Below,
    Left,
    Right,
}

/// Where a popup goes. All lengths are in logical pixels.
///
/// If there is no room, it goes to the other side. If there is none either, it moves until it is
/// on the screen, and only then it gets smaller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupPlace {
    /// What it belongs to: the left and the top side in the window, the width and the height.
    /// What is outside of the window does not count.
    pub beside: (i32, i32, u32, u32),
    /// The side of it on which the popup goes.
    pub side: Side,
    /// Where it is along this side. [`Align::Stretch`] is the same as [`Align::Start`].
    pub align: Align,
    /// The space between both.
    pub gap: u32,
    /// The size of the popup, without its shadow.
    pub size: (u32, u32),
}

impl PopupPlace {
    /// Tells it to the compositor. `parent` is the size of the window.
    pub(crate) fn describe(&self, shell: &XdgShell, parent: (u32, u32)) -> Option<XdgPositioner> {
        let positioner = XdgPositioner::new(shell).ok()?;
        let [width, height] = [self.size.0, self.size.1].map(positive);
        positioner.set_size(width, height);
        let ([left, top, width, height], offset) = self.anchor_rect(parent);
        positioner.set_anchor_rect(left, top, width, height);
        positioner.set_offset(offset.0, offset.1);
        let (anchor, gravity) = self.direction();
        positioner.set_anchor(anchor);
        positioner.set_gravity(gravity);
        let other_side = match self.side {
            Side::Above | Side::Below => ConstraintAdjustment::FlipY,
            Side::Left | Side::Right => ConstraintAdjustment::FlipX,
        };
        let move_and_shrink = ConstraintAdjustment::SlideX
            | ConstraintAdjustment::SlideY
            | ConstraintAdjustment::ResizeX
            | ConstraintAdjustment::ResizeY;
        positioner.set_constraint_adjustment(other_side | move_and_shrink);
        if positioner.version() >= 3 {
            // The window can move while the popup is open.
            positioner.set_reactive();
        }
        Some(positioner)
    }

    /// The part of the window that the popup may not cover, and how far away from it the popup
    /// is.
    ///
    /// The space between the element and the popup becomes a part of what is not covered. But that
    /// has to stay inside of the window. What does not fit there becomes the distance.
    fn anchor_rect(&self, parent: (u32, u32)) -> ([i32; 4], (i32, i32)) {
        let (left, top, width, height) = self.beside;
        // The start and the length of the element, in a window that is so long.
        let inside = |start: i32, length: u32, whole: u32| {
            let whole = positive(whole);
            let end = start.saturating_add(positive(length));
            let start = start.clamp(0, whole - 1);
            (start, end.clamp(start + 1, whole), whole)
        };
        let (left, right, all_width) = inside(left, width, parent.0);
        let (top, bottom, all_height) = inside(top, height, parent.1);
        let gap = self.gap.min(MAX_PIXELS) as i32;
        // With so much room in the window on the wanted side and on the other one.
        let share = |wanted: i32, other: i32| {
            // Compositors do not turn the distance around when the popup goes to the other side,
            // so what it adds here, it takes away there. It can also be negative.
            let (least, most) = (gap - wanted, other - gap);
            let distance = if least <= most {
                0.clamp(least, most)
            } else {
                least
            };
            (gap - distance, (gap + distance).min(other), distance)
        };
        let area = |left, top, right, bottom| [left, top, right - left, bottom - top];
        match self.side {
            Side::Above => {
                let (near, far, distance) = share(top, all_height - bottom);
                (area(left, top - near, right, bottom + far), (0, -distance))
            }
            Side::Below => {
                let (near, far, distance) = share(all_height - bottom, top);
                (area(left, top - far, right, bottom + near), (0, distance))
            }
            Side::Left => {
                let (near, far, distance) = share(left, all_width - right);
                (area(left - near, top, right + far, bottom), (-distance, 0))
            }
            Side::Right => {
                let (near, far, distance) = share(all_width - right, left);
                (area(left - far, top, right + near, bottom), (distance, 0))
            }
        }
    }

    /// The point of the window at which the popup is, and in which direction it goes from there.
    fn direction(&self) -> (Anchor, Gravity) {
        match (self.side, self.align) {
            (Side::Above, Align::Center) => (Anchor::Top, Gravity::Top),
            (Side::Above, Align::End) => (Anchor::TopRight, Gravity::TopLeft),
            (Side::Above, _) => (Anchor::TopLeft, Gravity::TopRight),
            (Side::Below, Align::Center) => (Anchor::Bottom, Gravity::Bottom),
            (Side::Below, Align::End) => (Anchor::BottomRight, Gravity::BottomLeft),
            (Side::Below, _) => (Anchor::BottomLeft, Gravity::BottomRight),
            (Side::Left, Align::Center) => (Anchor::Left, Gravity::Left),
            (Side::Left, Align::End) => (Anchor::BottomLeft, Gravity::TopLeft),
            (Side::Left, _) => (Anchor::TopLeft, Gravity::BottomLeft),
            (Side::Right, Align::Center) => (Anchor::Right, Gravity::Right),
            (Side::Right, Align::End) => (Anchor::BottomRight, Gravity::TopRight),
            (Side::Right, _) => (Anchor::TopRight, Gravity::BottomRight),
        }
    }
}

/// A side as the protocol wants it. Zero ends the connection.
fn positive(side: u32) -> i32 {
    i32::try_from(side).unwrap_or(i32::MAX).max(1)
}

fn is_popup(surface: &Surface, popup: &Popup) -> bool {
    matches!(&surface.role, Role::Popup(known) if known == popup)
}

impl PopupHandler for State {
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        popup: &Popup,
        configure: PopupConfigure,
    ) {
        if let Some((_, surface)) = self.find(|surface| is_popup(surface, popup)) {
            let side = |side: i32| u32::try_from(side).ok().and_then(std::num::NonZeroU32::new);
            surface.configure((side(configure.width), side(configure.height)), false);
        }
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup) {
        if let Some((id, _)) = self.find(|surface| is_popup(surface, popup)) {
            self.events.push(Event::Closed(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(side: Side, beside: (i32, i32, u32, u32), gap: u32) -> PopupPlace {
        PopupPlace {
            beside,
            side,
            align: Align::Start,
            gap,
            size: (10, 10),
        }
    }

    #[test]
    fn the_gap_is_there_on_both_sides() {
        let window = (200, 100);
        let rect = |side, beside, gap| place(side, beside, gap).anchor_rect(window);
        let button = (50, 40, 30, 20);
        assert_eq!(rect(Side::Below, button, 5), ([50, 35, 30, 30], (0, 0)));
        assert_eq!(rect(Side::Right, button, 5), ([45, 40, 40, 20], (0, 0)));
        // Near the edge of the window, the compositor has to move the popup away. If it takes the
        // other side, it moves it into the same direction, so there has to be more space.
        let low = (50, 78, 30, 20);
        assert_eq!(rect(Side::Below, low, 5), ([50, 70, 30, 30], (0, 3)));
        assert_eq!(rect(Side::Above, low, 5), ([50, 70, 30, 30], (0, 3)));
        let left = (2, 40, 30, 20);
        assert_eq!(rect(Side::Left, left, 5), ([0, 40, 40, 20], (-3, 0)));
    }

    #[test]
    fn what_is_outside_of_the_window_does_not_count() {
        let window = (200, 100);
        // The compositor ends the connection for anything outside, and for an empty area.
        for beside in [
            (-50, -50, 20, 20),
            (300, 300, 20, 20),
            (-10, 90, 500, 500),
            (50, 50, 0, 0),
            (i32::MAX, i32::MIN, u32::MAX, u32::MAX),
        ] {
            for side in [Side::Above, Side::Below, Side::Left, Side::Right] {
                for gap in [0, 7, u32::MAX] {
                    let ([left, top, width, height], _) =
                        place(side, beside, gap).anchor_rect(window);
                    assert!(left >= 0 && top >= 0 && width > 0 && height > 0);
                    assert!(left + width <= 200 && top + height <= 100, "{beside:?}");
                }
            }
        }
    }
}
