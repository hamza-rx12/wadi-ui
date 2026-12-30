//! Shows pictures in windows of a Wayland compositor.
//!
//! This crate knows no elements and no painter. It says how large a surface is and when it is
//! time to draw, and it lends the memory to draw into. It never waits by itself: the loop that
//! uses it does, see [`Wayland::prepare`].
//!
//! Applications use it through `wadi-ui`. Only a crate that gives surfaces a new role, such as
//! panels, needs this one, for [`SurfaceRole`].

#![forbid(unsafe_code)]

mod buffer;
mod clipboard;
mod connection;
mod error;
mod files;
mod keyboard;
mod method;
mod monitor;
mod offers;
mod popup;
mod role;
mod seat;
mod surface;

pub use connection::{Event, Reading, SurfaceId, Wayland};
pub use error::WaylandError;
pub use monitor::{Monitor, MonitorId};
pub use popup::{PopupPlace, Side};
pub use role::{RoleEvent, SurfaceRole, WindowOptions, WindowState};
/// The version of the library whose types [`SurfaceRole`] uses.
pub use wayland_client;
/// What [`SurfaceRole::adopt_popup`] gets.
pub use wayland_protocols::xdg::shell::client::xdg_popup::XdgPopup;
