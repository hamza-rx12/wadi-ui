//! The part of wadi-ui that knows no window system.
//!
//! A [`View`] holds a [`Tree`] of elements. It takes a size, a scale and the time, and
//! returns a list of [`Command`]s to draw. A painter turns those into pixels.
//!
//! Applications use the `wadi-ui` crate. This one is for backends and painters.

#![forbid(unsafe_code)]

mod arena;
mod binding;
mod command;
mod fonts;
mod layout;
mod list;
mod pixels;
mod property;
mod state;
mod style;
mod text;
mod tree;
mod view;

pub use arena::ElementId;
pub use binding::{BindingError, Failure, Run};
pub use command::{BoxShape, Command, PixelRect, TextShape};
pub use fonts::{FontError, Fonts};
pub use pixels::{MAX_PIXELS, Viewport, ViewportError};
pub use property::Property;
pub use state::{Derived, Runtime, Signal};
pub use style::{Align, BoxStyle, Color, Direction, Insets, Justify, Length, MAX_LENGTH};
pub use text::{Font, FontFamily, Glyph, GlyphRun, Glyphs, MAX_FONT_SIZE, TextAlign, TextStyle};
pub use tree::{MAX_DEPTH, Role, Tree, TreeError};
pub use view::{Counters, Frame, View};
