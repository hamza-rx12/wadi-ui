//! The fonts of the tests, so that text does not depend on the computer. See `tests/fonts`.

/// Latin letters in every weight, then Arabic, Chinese, emoji as pictures, and squares with
/// colours.
pub const FONTS: [&[u8]; 5] = [
    include_bytes!("../fonts/sans.ttf"),
    include_bytes!("../fonts/arabic.ttf"),
    include_bytes!("../fonts/han.otf"),
    include_bytes!("../fonts/emoji.ttf"),
    include_bytes!("../fonts/color.ttf"),
];
