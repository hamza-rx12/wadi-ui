//! Windows on the screen.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use wadi_ui_core::{Input, Tree, View, Viewport};
use wadi_ui_wayland::SurfaceId;

use crate::timers::Call;
use crate::{App, Counters};

/// A window. A clone is the same window.
///
/// It stays open if nobody keeps this. The compositor or [`Window::close`] closes it.
#[derive(Clone)]
pub struct Window {
    app: App,
    pub(crate) shown: Rc<Shown>,
}

/// What the loop knows about a window.
pub(crate) struct Shown {
    pub(crate) id: SurfaceId,
    pub(crate) view: RefCell<View>,
    /// What happened while the view was in use.
    pub(crate) inputs: RefCell<Vec<Input>>,
    pub(crate) painted_pixels: Cell<u64>,
    /// When the last picture was drawn.
    pub(crate) drawn_at: Cell<Duration>,
    pub(crate) is_open: Cell<bool>,
    pub(crate) on_close: RefCell<Option<Call>>,
}

impl Window {
    pub(crate) fn new(app: &App, id: SurfaceId, viewport: Viewport) -> Self {
        Self {
            app: app.clone(),
            shown: Rc::new(Shown {
                id,
                view: RefCell::new(View::new(viewport, app.runtime())),
                inputs: RefCell::new(Vec::new()),
                painted_pixels: Cell::new(0),
                drawn_at: Cell::new(Duration::ZERO),
                is_open: Cell::new(true),
                on_close: RefCell::new(None),
            }),
        }
    }

    /// Gives the elements to a function, to look at them or to change them. The window shows
    /// the result as soon as the function that is running now returns to [`App::run`].
    ///
    /// # Panics
    ///
    /// If the function uses the elements of the same window again, or if this is called while a
    /// binding of the same window runs.
    pub fn tree<R>(&self, with: impl FnOnce(&mut Tree) -> R) -> R {
        let mut view = self
            .shown
            .view
            .try_borrow_mut()
            .expect("the elements of this window are in use already");
        with(view.tree_mut())
    }

    /// The size in logical pixels and the scale of the last picture.
    pub fn viewport(&self) -> Viewport {
        self.shown.view.borrow().viewport()
    }

    /// Changes what title bars and window lists show.
    pub fn set_title(&self, title: &str) {
        self.app
            .with_backend(|wayland| wayland.set_title(self.shown.id, title));
    }

    /// Asks for a window as large as the screen, or for the size that it had before.
    pub fn set_fullscreen(&self, fullscreen: bool) {
        self.app
            .with_backend(|wayland| wayland.set_fullscreen(self.shown.id, fullscreen));
    }

    /// Whether the window is as large as the screen.
    pub fn is_fullscreen(&self) -> bool {
        let is_it = self
            .app
            .with_backend(|wayland| wayland.is_fullscreen(self.shown.id));
        is_it.unwrap_or(false)
    }

    /// Runs a function when somebody wants to close the window. The window then stays open until
    /// [`Window::close`]. Without such a function it closes at once.
    pub fn on_close(&self, ask: impl FnMut() + 'static) {
        let old = self
            .shown
            .on_close
            .replace(Some(Rc::new(RefCell::new(ask))));
        // What it owns may use the window too when it is dropped.
        drop(old);
    }

    /// Closes the window.
    pub fn close(&self) {
        self.app.close(&self.shown);
    }

    /// Whether the window is not closed yet.
    pub fn is_open(&self) -> bool {
        self.shown.is_open.get()
    }

    /// Colours every area for a moment when it is drawn again. This shows what costs energy.
    pub fn show_changes(&self, show: bool) {
        self.shown.view.borrow_mut().show_changes(show);
    }

    /// Work done so far.
    pub fn counters(&self) -> Counters {
        let view = self.shown.view.borrow();
        Counters::new(&view, self.shown.painted_pixels.get())
    }
}

impl fmt::Debug for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Window")
            .field("is_open", &self.is_open())
            .finish_non_exhaustive()
    }
}
