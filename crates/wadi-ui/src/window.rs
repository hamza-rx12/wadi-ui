//! Windows on the screen.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::time::Duration;

use wadi_ui_core::{Derived, Input, MAX_PIXELS, Signal, Tree, View, Viewport};
use wadi_ui_wayland::{MonitorId, SurfaceId, Wayland, WindowOptions, WindowState};

use crate::app::WeakApp;
use crate::popup::Popup;
use crate::timers::{Call, run};
use crate::{App, Counters, WindowError};

/// A window. A clone is the same window.
///
/// It stays open if nobody keeps this. The compositor or [`Window::close`] closes it, and so does the end of
/// the last [`App`]. A function of an element that owns a window or an application keeps both until the window
/// is closed.
#[derive(Clone)]
pub struct Window {
    pub(crate) app: App,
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
    pub(crate) is_active: Cell<bool>,
    pub(crate) has_blur: Cell<bool>,
    #[cfg(feature = "gpu")]
    pub(crate) gpu: RefCell<crate::gpu::Choice>,
    #[cfg(feature = "accessibility")]
    pub(crate) listener: RefCell<Option<crate::readers::Listener>>,
    pub(crate) popup: Option<Popup>,
    /// The window that a dialog belongs to.
    pub(crate) owner: Option<Rc<Shown>>,
    pub(crate) title: Signal<String>,
    pub(crate) state: Signal<WindowState>,
    pub(crate) on_close: RefCell<Option<Call>>,
    pub(crate) on_closed: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Shown {
    /// Forgets the elements of a window that is closed. Their functions can own the window, and
    /// it would never go away.
    pub(crate) fn clear(&self) {
        let old = match self.view.try_borrow_mut() {
            Ok(mut view) if !self.is_open.get() => Some(view.clear()),
            // Whoever uses them now does this later.
            _ => None,
        };
        // What the functions own may use the window too when it is dropped.
        drop(old);
    }
}

impl Window {
    pub(crate) fn new(
        app: &App,
        id: SurfaceId,
        size: (u32, u32),
        title: &str,
        popup: Option<Popup>,
        owner: Option<Rc<Shown>>,
    ) -> Self {
        let viewport = first_viewport(size);
        Self {
            app: app.clone(),
            shown: Rc::new(Shown {
                id,
                view: RefCell::new(View::new(viewport, app.runtime())),
                inputs: RefCell::new(Vec::new()),
                painted_pixels: Cell::new(0),
                drawn_at: Cell::new(Duration::ZERO),
                is_open: Cell::new(true),
                is_active: Cell::new(false),
                has_blur: Cell::new(false),
                #[cfg(feature = "gpu")]
                gpu: RefCell::default(),
                #[cfg(feature = "accessibility")]
                listener: RefCell::new(None),
                popup,
                owner,
                title: app.signal(title.to_owned()),
                state: app.signal(WindowState::default()),
                on_close: RefCell::new(None),
                on_closed: RefCell::new(Vec::new()),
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
        let result = with(view.tree_mut());
        drop(view);
        if !self.is_open() {
            self.shown.clear();
        }
        result
    }

    /// The size in logical pixels and the scale of the last picture.
    pub fn viewport(&self) -> Viewport {
        self.shown.view.borrow().viewport()
    }

    /// Changes what title bars and window lists show.
    pub fn set_title(&self, title: &str) {
        self.app
            .with_backend(|wayland| wayland.set_title(self.shown.id, title));
        self.shown.title.set(title.to_owned());
    }

    /// What title bars and window lists show.
    pub fn title(&self) -> Derived<String> {
        Derived::from(&self.shown.title)
    }

    /// What the window is like now, such as whether it has to draw its own title bar. Bindings that
    /// read this follow.
    pub fn state(&self) -> Derived<WindowState> {
        Derived::from(&self.shown.state)
    }

    /// Chooses when the GPU draws this window. It counts from the next frame.
    #[cfg(feature = "gpu")]
    pub fn use_gpu(&self, when: crate::UseGpu) {
        self.shown.gpu.borrow_mut().wish = when;
    }

    /// Asks for a window as large as the screen, or for the size that it had before.
    pub fn set_fullscreen(&self, fullscreen: bool) {
        self.app
            .with_backend(|wayland| wayland.set_fullscreen(self.shown.id, fullscreen));
    }

    /// Asks for a window as large as one of the [`App::monitors`]. If that is not there any more,
    /// the compositor chooses another one.
    pub fn set_fullscreen_on(&self, monitor: MonitorId) {
        self.app
            .with_backend(|wayland| wayland.set_fullscreen_on(self.shown.id, monitor));
    }

    /// Whether the window is as large as the screen.
    pub fn is_fullscreen(&self) -> bool {
        self.shown.state.with(|state| state.fullscreen)
    }

    /// Asks for a window that fills the screen except for panels, or for the size that it had before.
    pub fn set_maximized(&self, maximized: bool) {
        self.app
            .with_backend(|wayland| wayland.set_maximized(self.shown.id, maximized));
    }

    /// Asks to hide the window until somebody wants it back.
    pub fn minimize(&self) {
        self.app
            .with_backend(|wayland| wayland.minimize(self.shown.id));
    }

    /// Lets the window follow the pointer until the button goes up. Call it from a function for
    /// [`Event::Press`](crate::Event::Press) or [`Event::Move`](crate::Event::Move), while a button
    /// is held. The element then gets [`Event::Cancel`](crate::Event::Cancel).
    pub fn start_move(&self) {
        let start = |wayland: &mut Wayland| wayland.start_move(self.shown.id);
        if self.app.with_backend(start) == Some(true) {
            self.shown.inputs.borrow_mut().push(Input::PointerLeave);
        }
    }

    /// Shows the menu that the compositor has for windows, at a place from the corner of this one. Call
    /// it from a function for a button or a key.
    pub fn show_window_menu(&self, x: f32, y: f32) {
        let place = (x.round() as i32, y.round() as i32);
        self.app
            .with_backend(|wayland| wayland.show_window_menu(self.shown.id, place));
    }

    /// Asks to bring the window forward. The compositor decides whether this would disturb somebody,
    /// and may only mark the window. What somebody did last in this application counts for it.
    pub fn activate(&self) {
        self.app
            .with_backend(|wayland| wayland.activate(self.shown.id));
    }

    /// Opens a dialog: a window that belongs to this one and has to be answered first. Until it is
    /// closed, this window takes no input, and a click on it brings the dialog forward. It closes
    /// together with this window.
    pub fn open_dialog(&self, options: &WindowOptions) -> Result<Self, WindowError> {
        self.app.open_dialog(&self.shown, options)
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

    /// Runs a function in [`App::run`] after the window was closed, for whatever reason: by
    /// [`Window::close`], by the compositor, or together with the window that a popup belongs to.
    /// If it is closed already, the function runs too.
    ///
    /// The elements are gone by then.
    pub fn on_closed(&self, run: impl FnOnce() + 'static) {
        let run = Box::new(run);
        if self.is_open() {
            self.shown.on_closed.borrow_mut().push(run);
        } else {
            self.app.run_soon([run as Box<dyn FnOnce()>]);
        }
    }

    /// Asks the compositor to blur what shines through the window. Few can do this, so the
    /// window has to look right without it.
    pub fn set_blur(&self, blur: bool) {
        self.shown.has_blur.set(blur);
        self.app
            .with_backend(|wayland| wayland.set_blur(self.shown.id, blur));
    }

    /// Does the same as the button of a title bar: it runs the function of [`Window::on_close`], or
    /// closes the window if there is none.
    pub fn ask_to_close(&self) {
        let ask = self.shown.on_close.borrow().clone();
        match ask {
            Some(ask) => run(&ask),
            None => self.close(),
        }
    }

    /// Closes the window, and the popups that belong to it. Its elements are gone then.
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
        Counters {
            #[cfg(feature = "gpu")]
            gpu_frames: self.shown.gpu.borrow().frames,
            ..Counters::new(&view, self.shown.painted_pixels.get())
        }
    }
}

/// A window that an element or a timer knows without keeping it.
pub(crate) struct WeakWindow {
    app: WeakApp,
    shown: Weak<Shown>,
}

impl WeakWindow {
    pub(crate) fn upgrade(&self) -> Option<Window> {
        Some(Window {
            app: self.app.upgrade()?,
            shown: self.shown.upgrade()?,
        })
    }
}

impl Window {
    pub(crate) fn downgrade(&self) -> WeakWindow {
        WeakWindow {
            app: self.app.downgrade(),
            shown: Rc::downgrade(&self.shown),
        }
    }

    /// Whether somebody used the keyboard here last. If the elements are in use, nobody knows.
    pub(crate) fn is_used_by_keyboard(&self) -> bool {
        let view = self.shown.view.try_borrow();
        view.is_ok_and(|view| view.tree().is_used_by_keyboard())
    }
}

impl fmt::Debug for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Window")
            .field("is_open", &self.is_open())
            .finish_non_exhaustive()
    }
}

/// The size until the compositor has chosen one.
fn first_viewport(size: (u32, u32)) -> Viewport {
    let [width, height] = [size.0, size.1].map(|side| side.clamp(1, MAX_PIXELS));
    Viewport::new(width, height, 1.0).expect("the size was limited above")
}
