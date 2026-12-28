//! A backend without a display.

use std::time::Duration;

use wadi_ui_core::{Tree, View, Viewport};
use wadi_ui_render::{PaintError, PixelOrder};

use crate::App;

/// Draws an interface into memory. Meant for tests, also those of applications.
///
/// Its clock stands still until [`Headless::advance`] moves it.
#[derive(Debug)]
pub struct Headless {
    app: App,
    view: View,
    painted_pixels: u64,
    now: Duration,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// Work done so far. It does not vary between runs, so tests can rely on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Counters {
    /// How often layout had something to do.
    pub layouts: u64,
    /// How often the size or the content of an element was worked out. Earlier results that are
    /// used again do not count, but an element can need several sizes at once.
    pub placed: u64,
    /// How many frames were drawn.
    pub frames: u64,
    /// How many pixels were written.
    pub painted_pixels: u64,
    /// How often a text was turned into glyphs. A label that ends with an ellipsis needs it
    /// twice, and once more for the width of the ellipsis if its style is new.
    pub shaped: u64,
    /// How often a binding ran, including the first time.
    pub bindings: u64,
    /// How often an element was marked because something about it changed.
    pub marked: u64,
}

impl Counters {
    pub(crate) fn new(view: &View, painted_pixels: u64) -> Self {
        let view = view.counters();
        Self {
            layouts: view.layouts,
            placed: view.placed,
            frames: view.frames,
            painted_pixels,
            shaped: view.shaped,
            bindings: view.bindings,
            marked: view.marked,
        }
    }
}

/// What a [`Headless`] drew last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture<'a> {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// Rows from top to bottom. Each pixel is red, green, blue and alpha, with alpha
    /// multiplied into the others.
    pub pixels: &'a [u8],
}

impl Picture<'_> {
    /// One pixel, or `None` outside of the picture.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels.get(at..at + 4)?.try_into().ok()
    }
}

impl Headless {
    /// An interface with nothing but the root, at time zero.
    pub fn new(app: &App, viewport: Viewport) -> Self {
        Self {
            app: app.clone(),
            view: View::new(viewport, app.runtime()),
            painted_pixels: 0,
            now: Duration::ZERO,
            width: 0,
            height: 0,
            pixels: Vec::new(),
        }
    }

    /// The elements.
    pub fn tree(&self) -> &Tree {
        self.view.tree()
    }

    /// The elements, to change them.
    pub fn tree_mut(&mut self) -> &mut Tree {
        self.view.tree_mut()
    }

    /// The current size and scale.
    pub fn viewport(&self) -> Viewport {
        self.view.viewport()
    }

    /// Changes the size or the scale.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.view.set_viewport(viewport);
    }

    /// Colours every area for a moment when it is drawn again. This shows what costs energy.
    pub fn show_changes(&mut self, show: bool) {
        self.view.show_changes(show);
    }

    /// When the picture changes by itself, if nothing else happens until then. `None` means
    /// never.
    pub fn next_frame(&self) -> Option<Duration> {
        self.view.next_frame()
    }

    /// The time on the clock of this interface.
    pub fn now(&self) -> Duration {
        self.now
    }

    /// Moves the clock forward.
    pub fn advance(&mut self, by: Duration) {
        self.now = self.now.saturating_add(by);
    }

    /// Updates what depends on state, and draws what looks different. Returns whether there was
    /// anything. A binding that fails does not stop it, see [`Tree::take_errors`].
    pub fn draw(&mut self) -> Result<bool, PaintError> {
        // Before the application is borrowed, because closures can use it too.
        self.view.tree_mut().update();
        let mut shared = self.app.shared();
        let Some(frame) = self.view.frame(self.now, &mut shared.fonts) else {
            return Ok(false);
        };
        let pixels = frame.width as usize * frame.height as usize;
        self.pixels.resize(pixels * 4, 0);
        let before = shared.painter.painted_pixels();
        shared
            .painter
            .paint(&frame, frame.changed, PixelOrder::Rgba, &mut self.pixels)?;
        self.painted_pixels += shared.painter.painted_pixels() - before;
        (self.width, self.height) = (frame.width, frame.height);
        Ok(true)
    }

    /// The last picture. Empty before the first [`Headless::draw`].
    pub fn picture(&self) -> Picture<'_> {
        Picture {
            width: self.width,
            height: self.height,
            pixels: &self.pixels,
        }
    }

    /// Work done so far.
    pub fn counters(&self) -> Counters {
        Counters::new(&self.view, self.painted_pixels)
    }
}
