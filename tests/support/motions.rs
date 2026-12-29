//! Random motion. Shared by tests.

#![allow(dead_code)]

use std::time::Duration;

use wadi_ui_core::{Color, Curve, ElementId, Length, Motion, Offset, Property, Tree};

use crate::random::Random;

/// Any motion that ends within a second or two.
pub fn random_motion(random: &mut Random) -> Motion {
    let time = Duration::from_millis(random.pick(&[0, 40, 200, 450]));
    let curves = [
        Curve::Linear,
        Curve::EaseIn,
        Curve::EaseOut,
        Curve::EaseInOut,
    ];
    match random.below(8) {
        0 => Motion::NONE,
        1..=4 => Motion::over(time, random.pick(&curves)),
        _ => Motion::spring(time, random.pick(&[0.0, 0.0, 0.3, 0.7])),
    }
}

/// Says how something about an element moves. What the application sees of it stays the same.
pub fn move_somehow(tree: &mut Tree, element: ElementId, random: &mut Random) {
    let motion = random_motion(random);
    let color = Color::rgba(200, 40, random.below(256) as u8, random.pick(&[0, 255]));
    let offset = random.pick(&[Offset::new(30.0, 0.0), Offset::new(-9.5, 44.0)]);
    let number = random.pick(&[0.0, 0.5, 0.9]);
    // Some of these are refused, such as the colour of a text that is not there.
    let _ = match random.below(18) {
        0 => tree.animate(element, Property::Background, motion),
        1 => tree.animate(element, Property::Offset, motion),
        2 => tree.animate(element, Property::Scale, motion),
        3 => tree.animate(element, Property::Rotation, motion),
        4 => tree.animate(element, Property::Opacity, motion),
        5 => tree.animate(element, Property::Width, motion),
        6 => tree.animate(element, Property::Padding, motion),
        7 => tree.animate(element, Property::TextColor, motion),
        8 => tree.animate(element, Property::FontSize, motion),
        9 => tree.enter_from(element, Property::Opacity, number, motion),
        10 => tree.enter_from(element, Property::Offset, offset, motion),
        11 => tree.enter_from(element, Property::Scale, number, motion),
        12 => tree.enter_from(element, Property::Height, Length::Px(30.0), motion),
        13 => tree.enter_from(element, Property::TextColor, color, motion),
        14 => tree.leave_to(element, Property::Opacity, number, motion),
        15 => tree.leave_to(element, Property::Offset, offset, motion),
        _ => tree.animate_place(element, motion),
    };
}
