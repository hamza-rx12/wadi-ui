//! Random styles and texts. Shared by tests.

#![allow(dead_code)]

use wadi_ui_core::{
    Align, BoxStyle, Color, Direction, Insets, Justify, Length, Offset, Shadow, TextAlign,
    TextStyle,
};

use crate::random::Random;

/// Any style, with small lengths so that many elements fit into a picture.
pub fn random_style(random: &mut Random) -> BoxStyle {
    let small = [0.0, 0.5, 1.0, 3.0, 7.0];
    let lengths = [
        Length::Auto,
        Length::Px(5.0),
        Length::Px(12.5),
        Length::Px(33.3),
    ];
    BoxStyle {
        width: random.pick(&lengths),
        height: random.pick(&lengths),
        grow: random.pick(&[0.0, 0.0, 1.0, 2.5]),
        shrink: random.pick(&[1.0, 1.0, 0.0]),
        direction: random.pick(&[Direction::Row, Direction::Column]),
        align: random.pick(&[Align::Stretch, Align::Start, Align::Center, Align::End]),
        justify: random.pick(&[
            Justify::Start,
            Justify::Center,
            Justify::End,
            Justify::SpaceBetween,
        ]),
        padding: Insets::symmetric(random.pick(&small), random.pick(&small)),
        gap: random.pick(&small),
        border: random.pick(&small),
        border_color: Color::rgba(random.below(256) as u8, 0, 0, random.pick(&[255, 255, 90])),
        radius: random.pick(&small),
        background: Color::rgba(0, random.below(256) as u8, 0, random.pick(&[0, 128, 255])),
        shadow: Shadow {
            x: random.pick(&[0.0, 0.0, 2.5, -4.0]),
            y: random.pick(&[0.0, 1.0, 4.0]),
            blur: random.pick(&[0.0, 1.5, 6.0, 20.0]),
            color: Color::rgba(0, 0, random.below(256) as u8, random.pick(&[0, 0, 90, 255])),
        },
        opacity: random.pick(&[1.0, 1.0, 1.0, 1.0, 0.4, 0.0]),
        offset: random.pick(&[
            Offset::default(),
            Offset::default(),
            Offset::default(),
            Offset::new(6.3, -4.0),
            Offset::new(-40.0, 25.5),
        ]),
        scale: random.pick(&[1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.83, 1.31, 3.0, 0.0]),
        rotation: random.pick(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 7.5, 90.0, -131.0, 360.0]),
        clip: random.below(4) == 0,
    }
}

/// A text in one or several scripts, and any style for it.
pub fn random_text(random: &mut Random) -> (&'static str, TextStyle) {
    let texts = [
        "",
        "Notes",
        "A longer note that has to wrap",
        "two\nlines",
        "قائمة التسوق الجديدة",
        "Mixed مرحبا بالعالم 你好 😀",
        "■▣▤ colours",
    ];
    let style = TextStyle {
        size: random.pick(&[9.0, 14.0, 21.5]),
        weight: random.pick(&[400, 700]),
        color: Color::rgba(random.below(256) as u8, 0, 0, random.pick(&[255, 255, 120])),
        align: random.pick(&[TextAlign::Start, TextAlign::Center, TextAlign::End]),
        max_lines: random.pick(&[None, None, Some(1), Some(2)]),
        ..TextStyle::default()
    };
    (random.pick(&texts), style)
}
