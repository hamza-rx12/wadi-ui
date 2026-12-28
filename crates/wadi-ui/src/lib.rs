//! A general-purpose UI library for Linux and Wayland.
//!
//! It cannot open windows yet. [`Headless`] draws an interface into memory:
//!
//! ```
//! use wadi_ui::{BoxStyle, Color, Headless, Length, Viewport};
//!
//! let mut ui = Headless::new(Viewport::new(100, 40, 1.6)?);
//! let tree = ui.tree_mut();
//! let button = tree.add(
//!     tree.root(),
//!     BoxStyle {
//!         width: Length::Px(60.0),
//!         background: Color::rgb(60, 110, 220),
//!         ..BoxStyle::default()
//!     },
//! )?;
//! ui.draw()?;
//! let picture = ui.picture();
//! assert_eq!((picture.width, picture.height), (160, 64));
//! assert_eq!(picture.pixel(95, 0), Some([60, 110, 220, 255]));
//! assert_eq!(picture.pixel(96, 0), Some([0, 0, 0, 0]));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

mod headless;

pub use headless::{Counters, Headless, Picture};
pub use wadi_ui_core::{
    Align, BoxStyle, Color, Direction, ElementId, Insets, Justify, Length, MAX_DEPTH, MAX_LENGTH,
    MAX_PIXELS, Role, Tree, TreeError, Viewport, ViewportError,
};
pub use wadi_ui_render::PaintError;
