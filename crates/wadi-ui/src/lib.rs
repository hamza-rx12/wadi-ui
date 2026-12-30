//! A general-purpose UI library for Linux and Wayland.
//!
//! ```no_run
//! use wadi_ui::{App, Look, Theme, WindowOptions};
//!
//! let app = App::new();
//! let count = app.signal(0);
//! let window = app.open(&WindowOptions::new("Clicks", (300, 200)))?;
//! window.build(&Theme::light_or_dark(&app, Look::light(), Look::dark()), |ui| {
//!     ui.column().padding(20).gap(8).children(|ui| {
//!         ui.label(count.map(|n| format!("{n} clicks"))).font_size(20);
//!         ui.button("More").on_click(count.updater(|n| *n += 1));
//!     });
//! })?;
//! app.run()?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! [`App`] owns everything that is shared, and a [`Signal`] holds a value that can change. [`Ui`] builds
//! what is in a window, and runs once. After that only what follows a signal changes. Under it is a
//! [`Tree`] of elements, for everything that is not that common.
//!
//! [`Headless`] draws an interface into memory, for tests:
//!
//! ```
//! use wadi_ui::{App, Color, Headless, Theme, Viewport};
//!
//! let app = App::new();
//! let mut page = Headless::new(&app, Viewport::new(100, 40, 1.6)?);
//! page.build(&Theme::default(), |ui| {
//!     ui.row().width(60).height(20).background(Color::rgb(60, 110, 220));
//! })?;
//! page.draw()?;
//! let picture = page.picture();
//! assert_eq!((picture.width, picture.height), (160, 64));
//! assert_eq!(picture.pixel(95, 0), Some([60, 110, 220, 255]));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! With the feature `gpu`, large pictures that keep moving are drawn by the GPU, see `UseGpu`. The
//! drivers need Vulkan. If there is no GPU that works, everything looks the same.
//!
//! With the feature `accessibility`, screen readers can read and use every window. Until somebody listens, it
//! costs a connection to D-Bus on which nothing happens. An application that turns it on should also run
//! `cargo update -p blocking --precise 1.6.2`. With 1.7.0 of that crate, a thread wakes up twice a second from
//! the first reader until the program ends.

#![forbid(unsafe_code)]

mod app;
#[cfg(feature = "desktop")]
mod bus;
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
#[cfg(feature = "accessibility")]
mod readers;
mod timers;
mod tooltip;
mod ui;
mod window;

pub use app::App;
#[cfg(feature = "desktop")]
pub use desktop::ColorScheme;
pub use elements::{Look, Theme, Words};
pub use events::WindowError;
#[cfg(feature = "gpu")]
pub use gpu::UseGpu;
pub use headless::{Counters, Headless, Picture};
pub use images::ImageStats;
pub use menu::Menu;
pub use messages::Sender;
pub use popup::PopupOptions;
pub use timers::Timer;
pub use ui::{BuildError, Element, Items, Ui, Value};
pub use wadi_ui_core::{
    Action, Align, Animate, BindingError, Bounds, BoxStyle, Button, Clipboard, Color, Composition,
    Content, Cursor, Curve, Derived, Description, Direction, ElementId, Event, Failure, Field,
    FieldText, Fit, FocusRing, FontError, FontFamily, Image, ImageError, ImageStatus, Input,
    Insets, Justify, Key, KeyCode, KeyPress, Kinds, Length, MAX_DEPTH, MAX_ENTERED, MAX_FONT_SIZE,
    MAX_LENGTH, MAX_PIXELS, MAX_SCALE, Modifiers, Motion, Offset, Outline, Pointer, Property,
    Reply, Role, Run, Runtime, Scroll, Scrolled, Setting, Shadow, Shortcut, Signal, States,
    TextAlign, TextStyle, Tree, TreeError, Viewport, ViewportError,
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

/// The programs in the guide are built with the tests.
#[cfg(doctest)]
#[doc = include_str!("../../../docs/guide.md")]
#[doc = include_str!("../../../README.md")]
struct Guide;
