//! A general-purpose UI library for Linux and Wayland.
//!
//! [`App`] opens windows. [`Headless`] draws an interface into memory, for tests:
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
//!
//! With the feature `gpu`, large pictures that keep moving are drawn by the GPU, see `UseGpu`. The
//! drivers need Vulkan. If there is no GPU that works, everything looks the same.

#![forbid(unsafe_code)]

mod app;
#[cfg(feature = "desktop")]
mod desktop;
mod elements;
mod events;
mod frame;
#[cfg(feature = "gpu")]
mod gpu;
mod headless;
mod images;
mod menu;
mod messages;
mod painters;
mod popup;
mod timers;
mod tooltip;
mod window;

pub use app::App;
#[cfg(feature = "desktop")]
pub use desktop::ColorScheme;
pub use elements::{Look, Theme};
pub use events::WindowError;
#[cfg(feature = "gpu")]
pub use gpu::UseGpu;
pub use headless::{Counters, Headless, Picture};
pub use images::ImageStats;
pub use menu::Menu;
pub use messages::Sender;
pub use popup::PopupOptions;
pub use timers::Timer;
pub use wadi_ui_core::{
    Align, Animate, BindingError, Bounds, BoxStyle, Button, Clipboard, Color, Composition, Cursor,
    Curve, Derived, Direction, ElementId, Event, Failure, Field, Fit, FocusRing, FontError,
    FontFamily, Image, ImageError, ImageStatus, Input, Insets, Justify, Key, KeyCode, KeyPress,
    Length, MAX_DEPTH, MAX_ENTERED, MAX_FONT_SIZE, MAX_LENGTH, MAX_PIXELS, MAX_SCALE, Modifiers,
    Motion, Offset, Pointer, Property, Reply, Role, Run, Runtime, Scroll, Scrolled, Shadow,
    Shortcut, Signal, States, TextAlign, TextStyle, Tree, TreeError, Viewport, ViewportError,
};
#[cfg(feature = "gpu")]
pub use wadi_ui_render::GpuError;
pub use wadi_ui_render::PaintError;
/// For implementing a [`SurfaceRole`].
pub use wadi_ui_wayland::wayland_client;
pub use wadi_ui_wayland::{
    Monitor, MonitorId, RoleEvent, Side, SurfaceRole, WaylandError, WindowOptions, WindowState,
    XdgPopup,
};
pub use window::Window;
