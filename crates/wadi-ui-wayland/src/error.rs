//! What can go wrong with a compositor.

use std::fmt;

/// Why there is no window, or no longer one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaylandError {
    /// There is no compositor to connect to.
    NoCompositor(String),
    /// The compositor lacks something that every window needs.
    Missing(String),
    /// The compositor ended, or it ended the connection.
    Lost(String),
    /// There is no memory for the picture of a window.
    Memory(String),
    /// Code outside of this library could not give a surface its role.
    Role(String),
}

impl fmt::Display for WaylandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCompositor(why) => write!(f, "cannot connect to a Wayland compositor: {why}"),
            Self::Missing(what) => write!(f, "the Wayland compositor does not support {what}"),
            Self::Lost(why) => write!(f, "the connection to the Wayland compositor ended: {why}"),
            Self::Memory(why) => write!(f, "no memory for the picture of a window: {why}"),
            Self::Role(why) => write!(f, "cannot set up a surface: {why}"),
        }
    }
}

impl std::error::Error for WaylandError {}

/// The connection does not work any more.
pub(crate) fn lost(why: impl fmt::Display) -> WaylandError {
    WaylandError::Lost(why.to_string())
}
