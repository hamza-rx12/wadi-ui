//! What a surface is: a window, or something that this library does not know.

use std::error::Error;
use std::num::NonZeroU32;

use wadi_ui_core::MAX_PIXELS;
use wayland_client::Connection;
use wayland_client::protocol::wl_surface::WlSurface;

use crate::XdgPopup;

/// What a new window is like.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowOptions {
    /// What title bars and window lists show.
    pub title: String,
    /// Names the application, like `org.example.Notes`. The system finds its icon and name by
    /// the desktop file that is called the same.
    pub app_id: String,
    /// Width and height in logical pixels. The compositor can choose others.
    pub size: (u32, u32),
    /// The smallest useful size. The compositor can still go below it.
    pub min_size: Option<(u32, u32)>,
    /// The largest useful size. The compositor can still go above it.
    pub max_size: Option<(u32, u32)>,
    /// Whether the window begins as large as the screen.
    pub fullscreen: bool,
    /// Whether the application draws the frame even if the compositor offers one. Without this it
    /// has to only where [`WindowState::needs_frame`] says so.
    ///
    /// The shadow of the root then lies around the window, except while the window fills the screen
    /// or a part of it. The part of the shadow next to the window changes its size.
    pub own_frame: bool,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: String::new(),
            app_id: String::new(),
            size: (640, 480),
            min_size: None,
            max_size: None,
            fullscreen: false,
            own_frame: false,
        }
    }
}

impl WindowOptions {
    /// A window with a title and a size, and with nothing else that is special.
    pub fn new(title: &str, size: (u32, u32)) -> Self {
        Self {
            title: title.to_owned(),
            size,
            ..Self::default()
        }
    }

    /// The limits as the protocol wants them. It ends the connection for negative numbers, and
    /// for a maximum below the minimum.
    pub(crate) fn limits(&self) -> [Option<(u32, u32)>; 2] {
        let small = |size: (u32, u32)| (size.0.min(MAX_PIXELS), size.1.min(MAX_PIXELS));
        let min = self.min_size.map(small);
        let (width, height) = min.unwrap_or_default();
        let max = self.max_size.map(small);
        // Zero means that there is no limit.
        let above = |side: u32, least: u32| if side == 0 { 0 } else { side.max(least) };
        let max = max.map(|size| (above(size.0, width), above(size.1, height)));
        [min, max]
    }
}

/// What a window is like now. The compositor decides this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WindowState {
    /// Whether it is the one that somebody uses.
    pub active: bool,
    /// Whether it fills the screen, except for panels.
    pub maximized: bool,
    /// Whether it fills the whole screen.
    pub fullscreen: bool,
    /// Whether it lies against an edge of the screen or another window.
    pub tiled: bool,
    /// Whether nobody else draws a title bar and a frame. It can change while the window is open.
    pub needs_frame: bool,
    /// Whether [`Wayland::set_maximized`](crate::Wayland::set_maximized) does something.
    pub can_maximize: bool,
    /// Whether [`Wayland::minimize`](crate::Wayland::minimize) does something.
    pub can_minimize: bool,
}

/// A text as the protocol can carry it: without zero bytes, and not too long for a message.
pub(crate) fn sendable(text: &str) -> String {
    let mut text = text.replace('\0', "");
    text.truncate(text.floor_char_boundary(1024));
    text
}

/// Something that happened to a surface with a [`SurfaceRole`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleEvent {
    /// The surface can show a picture now, with this size in logical pixels. The application
    /// decides about a side without a size.
    Configured {
        /// The width.
        width: Option<NonZeroU32>,
        /// The height.
        height: Option<NonZeroU32>,
    },
    /// The compositor does not show the surface any more.
    Closed,
}

/// Gives a surface a role that this library does not know, such as a panel.
///
/// The library still does everything else: size, scale, pictures and later input. The code
/// needs an event queue of its own on the connection.
///
/// When the surface is closed, the role is dropped first. It must destroy its protocol objects
/// then.
///
/// None of its functions may use the application or its windows. They are in use meanwhile.
pub trait SurfaceRole {
    /// Creates the protocol object. The library commits the surface afterwards.
    fn attach(
        &mut self,
        connection: &Connection,
        surface: &WlSurface,
    ) -> Result<(), Box<dyn Error>>;

    /// Handles the events that are waiting in the own queue, and acknowledges a new size.
    ///
    /// The library calls this before it sleeps, and reads the connection for all queues. So
    /// this must not wait for the compositor.
    fn dispatch(&mut self) -> Result<Vec<RoleEvent>, Box<dyn Error>>;

    /// Makes this surface the parent of a popup that has none yet. The library commits the popup
    /// afterwards.
    ///
    /// Without this, the surface has no popups.
    fn adopt_popup(&mut self, popup: &XdgPopup) -> Result<(), Box<dyn Error>> {
        let _ = popup;
        Err("this kind of surface has no popups".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_never_break_the_protocol() {
        let options = |min_size, max_size| WindowOptions {
            min_size,
            max_size,
            ..WindowOptions::default()
        };
        assert_eq!(options(None, None).limits(), [None, None]);
        let small = options(Some((200, 100)), Some((100, 300)));
        assert_eq!(small.limits(), [Some((200, 100)), Some((200, 300))]);
        let only_height = options(Some((200, 100)), Some((0, 300)));
        assert_eq!(only_height.limits(), [Some((200, 100)), Some((0, 300))]);
        let huge = options(Some((u32::MAX, 1)), Some((u32::MAX, u32::MAX)));
        let most = MAX_PIXELS;
        assert_eq!(huge.limits(), [Some((most, 1)), Some((most, most))]);
    }

    #[test]
    fn texts_are_cut_at_a_whole_character() {
        assert_eq!(sendable("a\0b"), "ab");
        let long = sendable(&"é".repeat(5000));
        assert_eq!(long, "é".repeat(512));
        assert_eq!(sendable(&format!("a{}", "é".repeat(5000))).len(), 1023);
    }
}
