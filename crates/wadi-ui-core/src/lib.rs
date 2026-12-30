//! The part of wadi-ui that knows no window system.
//!
//! A [`View`] holds a [`Tree`] of elements. It takes a size, a scale and the time, and
//! returns a list of [`Command`]s to draw. A painter turns those into pixels.
//!
//! Applications use the `wadi-ui` crate. This one is for backends and painters.

#![forbid(unsafe_code)]

mod areas;
mod arena;
mod binding;
mod choice;
mod command;
mod describe;
mod dispatch;
mod edit;
mod exchange;
mod field;
mod focus;
mod fonts;
mod hit;
mod image;
mod ink;
mod input;
mod layout;
mod list;
mod long_list;
mod motion;
mod moves;
mod paragraphs;
mod pixels;
mod property;
mod rows;
mod scroll;
mod state;
mod style;
mod text;
mod tree;
mod typing;
mod view;

pub use areas::Areas;
pub use arena::ElementId;
pub use binding::{BindingError, Failure, Run};
pub use command::{BoxShape, ClipShape, Command, PixelRect, ShadowShape, Shape, TextShape};
pub use describe::{Action, Description, FieldText, Outline, Setting};
pub use dispatch::{Answer, Call};
pub use edit::MAX_ENTERED;
pub use exchange::{Content, Kinds};
pub use field::Field;
pub use focus::FocusRing;
pub use fonts::{FontError, Fonts};
pub use image::{Fit, Image, ImageError, ImageKey, ImageLoad, ImageStatus, Pixels, Raster, Source};
pub use input::{
    Bounds, Button, Clipboard, Composition, Cursor, Event, Input, Key, KeyCode, KeyPress,
    Modifiers, Pointer, Reply, Request, Scroll, Shortcut, States, TextInput,
};
pub use motion::{Animate, Curve, Motion};
pub use pixels::{MAX_PIXELS, Margin, Samples, Transform, Viewport, ViewportError, jpeg_extent};
pub use property::Property;
pub use scroll::Scrolled;
pub use state::{Derived, Runtime, Signal};
pub use style::{
    Align, BoxStyle, Color, Direction, Insets, Justify, Length, MAX_LENGTH, MAX_SCALE, Offset,
    Shadow,
};
pub use text::{Font, FontFamily, Glyph, GlyphRun, Glyphs, MAX_FONT_SIZE, TextAlign, TextStyle};
pub use tree::{MAX_DEPTH, Role, Tree, TreeError};
pub use view::{Counters, Frame, View};
