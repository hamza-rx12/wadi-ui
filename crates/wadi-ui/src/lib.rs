//! A general-purpose UI library for Linux and Wayland.
//!
//! It cannot open windows yet. [`Headless`] draws an interface into memory:
//!
//! ```
//! use wadi_ui::{App, BoxStyle, Color, Headless, Length, Viewport};
//!
//! let app = App::new();
//! let mut ui = Headless::new(&app, Viewport::new(100, 40, 1.6)?);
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

mod app;
mod headless;

pub use app::App;
pub use headless::{Counters, Headless, Picture};
pub use wadi_ui_core::{
    Align, BindingError, BoxStyle, Color, Derived, Direction, ElementId, Failure, FontError,
    FontFamily, Insets, Justify, Length, MAX_DEPTH, MAX_FONT_SIZE, MAX_LENGTH, MAX_PIXELS,
    Property, Role, Run, Signal, TextAlign, TextStyle, Tree, TreeError, Viewport, ViewportError,
};
pub use wadi_ui_render::PaintError;
