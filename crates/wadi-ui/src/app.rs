//! What the windows of an application share.

use std::cell::{RefCell, RefMut};
use std::io;
use std::ops::ControlFlow;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::rc::{Rc, Weak};
use std::time::Duration;

use wadi_ui_core::{BindingError, Derived, FontError, Fonts, Input, Runtime, Signal, View};
use wadi_ui_wayland::{Monitor, SurfaceId, SurfaceRole, Wayland, WindowOptions};

use crate::events::Events;
use crate::messages::{Watch, inbox};
use crate::painters::Painters;
use crate::timers::Call;
use crate::window::Shown;
use crate::{Sender, Timer, Window, WindowError};

/// An application. Everything that is opened with it shares its fonts, glyphs and state.
///
/// A clone is the same application. It belongs to one thread.
///
/// ```no_run
/// use std::time::Duration;
/// use wadi_ui::{App, Property, TextStyle, WindowOptions};
///
/// let app = App::new();
/// let window = app.open(&WindowOptions {
///     title: "Seconds".to_owned(),
///     size: (200, 80),
///     ..WindowOptions::default()
/// })?;
/// let seconds = app.signal(0);
/// window.tree(|tree| {
///     let label = tree.add_label(tree.root(), "", TextStyle::default())?;
///     tree.bind(label, Property::Text, seconds.map(|n| format!("{n} seconds")))
/// })?;
/// app.every(Duration::from_secs(1), move || seconds.update(|n| *n += 1));
/// app.run()?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct App {
    shared: Rc<RefCell<Shared>>,
    /// Not in `shared`, because closures of the application use it at any time.
    runtime: Runtime,
    events: Rc<Events>,
}

pub(crate) struct WeakApp {
    shared: Weak<RefCell<Shared>>,
    runtime: Runtime,
    events: Weak<Events>,
}

impl WeakApp {
    pub(crate) fn upgrade(&self) -> Option<App> {
        Some(App {
            shared: self.shared.upgrade()?,
            runtime: self.runtime.clone(),
            events: self.events.upgrade()?,
        })
    }
}

#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) fonts: Fonts,
    pub(crate) painters: Painters,
    pub(crate) images: crate::images::Images,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// An application that uses the fonts of the system. They are loaded with the first text.
    pub fn new() -> Self {
        Self::with(Fonts::with_system())
    }

    /// An application that only uses fonts from [`App::add_font`], so its text looks the same
    /// on every computer. Without any font there is no text.
    pub fn without_system_fonts() -> Self {
        Self::with(Fonts::without_system())
    }

    fn with(fonts: Fonts) -> Self {
        Self {
            shared: Rc::new(RefCell::new(Shared {
                fonts,
                painters: Painters::default(),
                images: Default::default(),
            })),
            runtime: Runtime::new(),
            events: Rc::new(Events::new()),
        }
    }

    /// Opens a window. It shows up in [`App::run`]. The first one connects to the compositor.
    pub fn open(&self, options: &WindowOptions) -> Result<Window, WindowError> {
        let open = |wayland: &mut Wayland| wayland.open_window(options, None);
        self.show(options.size, &options.title, None, open)
    }

    pub(crate) fn open_dialog(
        &self,
        owner: &Rc<Shown>,
        options: &WindowOptions,
    ) -> Result<Window, WindowError> {
        if !owner.is_open.get() {
            return Err(
                wadi_ui_wayland::WaylandError::Role("the window is closed".to_owned()).into(),
            );
        }
        let open = |wayland: &mut Wayland| wayland.open_window(options, Some(owner.id));
        let dialog = self.show(options.size, &options.title, Some(Rc::clone(owner)), open)?;
        // Nothing below looks as if it could be used.
        let ends = [Input::PointerLeave, Input::DragLeave];
        owner.inputs.borrow_mut().extend(ends);
        Ok(dialog)
    }

    /// The dialog that has to be answered before this window, or before the one that a popup belongs to.
    pub(crate) fn dialog_of(&self, window: &Rc<Shown>) -> Option<Rc<Shown>> {
        let mut windows = self.windows().into_iter().rev();
        windows.find(|dialog| {
            let owner = dialog.owner.as_ref();
            owner.is_some_and(|owner| window.belongs_to(owner))
        })
    }

    /// Opens a surface with a role that this library does not know, such as a panel. Everything
    /// else is the same as for a window.
    pub fn open_with_role(
        &self,
        role: impl SurfaceRole + 'static,
        size: (u32, u32),
    ) -> Result<Window, WindowError> {
        let open = |wayland: &mut Wayland| wayland.open_with_role(Box::new(role), size);
        self.show(size, "", None, open)
    }

    fn show(
        &self,
        size: (u32, u32),
        title: &str,
        owner: Option<Rc<Shown>>,
        open: impl FnOnce(&mut Wayland) -> Result<SurfaceId, wadi_ui_wayland::WaylandError>,
    ) -> Result<Window, WindowError> {
        let id = open(&mut *self.connect()?)?;
        let window = Window::new(self, id, size, title, None, owner);
        self.add_window(&window);
        Ok(window)
    }

    /// The connection. If there is none, this makes one.
    fn connect(&self) -> Result<RefMut<'_, Wayland>, WindowError> {
        let mut wayland = self.events.wayland.borrow_mut();
        if wayland.is_none() {
            *wayland = Some(Wayland::connect()?);
            #[cfg(feature = "accessibility")]
            self.expect_readers();
        }
        Ok(RefMut::map(wayland, |wayland| {
            wayland.as_mut().expect("it was connected above")
        }))
    }

    pub(crate) fn add_window(&self, window: &Window) {
        let shown = Rc::clone(&window.shown);
        self.events.windows.borrow_mut().push(shown);
    }

    /// The open windows, the oldest one first.
    pub(crate) fn windows(&self) -> Vec<Rc<Shown>> {
        self.events.windows.borrow().clone()
    }

    /// The monitors that show something now. What reads them in a [`Tree::bind`] follows when one
    /// is plugged in, removed or changed. If there is no connection to the compositor yet, this
    /// makes one.
    ///
    /// ```no_run
    /// # use wadi_ui::{App, WindowOptions};
    /// # let app = App::new();
    /// let monitors = app.monitors()?;
    /// let window = app.open(&WindowOptions::default())?;
    /// if let Some(projector) = monitors.with(|all| all.last().map(|monitor| monitor.id)) {
    ///     window.set_fullscreen_on(projector);
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// [`Tree::bind`]: crate::Tree::bind
    pub fn monitors(&self) -> Result<Derived<Vec<Monitor>>, WindowError> {
        if self.events.monitors.get().is_none() {
            let now = self.connect()?.monitors();
            let _ = self.events.monitors.set(self.runtime.signal(now));
        }
        let monitors = self.events.monitors.get().cloned();
        let all = move || monitors.as_ref().map_or_else(Vec::new, Signal::get);
        Ok(self.runtime.derived(all))
    }

    /// Uses a connection to a compositor that is open already, instead of the one of the
    /// session. Call it before the first window opens. Later it does nothing.
    pub fn connect_to(&self, compositor: UnixStream) -> Result<(), WindowError> {
        let wayland = Wayland::connect_to(compositor)?;
        self.events.wayland.borrow_mut().get_or_insert(wayland);
        Ok(())
    }

    /// Shows the windows and handles events, until the last window is closed.
    ///
    /// An error means that the compositor is gone. All windows are closed then.
    pub fn run(&self) -> Result<(), WindowError> {
        while self.turn(None)? {}
        Ok(())
    }

    /// Waits for something to happen, but not longer than `longest`, handles it and draws.
    /// Returns whether there is still a window.
    ///
    /// For programs with a loop of their own, and for tests. Others use [`App::run`].
    pub fn turn(&self, longest: Option<Duration>) -> Result<bool, WindowError> {
        self.events.turn(self, longest)
    }

    /// Closes all windows, which ends [`App::run`].
    pub fn quit(&self) {
        for window in self.windows() {
            self.close(&window);
        }
    }

    #[cfg(any(test, feature = "desktop"))]
    pub(crate) fn events(&self) -> &Events {
        &self.events
    }

    pub(crate) fn close(&self, window: &Rc<Shown>) {
        if !window.is_open.replace(false) {
            return;
        }
        // The compositor wants them to go first.
        while let Some(popup) = self.popups_of(window.id) {
            self.close(&popup);
        }
        // Not those of the window that a popup belongs to. A tooltip goes when its window gets a dialog.
        let is_own = |dialog: &&Rc<Shown>| {
            let owner = dialog.owner.as_ref();
            owner.is_some_and(|owner| owner.id == window.id)
        };
        while let Some(dialog) = self.windows().iter().find(is_own) {
            self.close(dialog);
        }
        let on_close = window.on_close.borrow_mut().take();
        let mut windows = self.events.windows.borrow_mut();
        windows.retain(|other| !Rc::ptr_eq(other, window));
        drop(windows);
        self.with_backend(|wayland| wayland.close(window.id));
        self.run_soon(window.on_closed.take());
        // It can own what the application stored in it.
        drop(on_close);
        window.clear();
    }

    /// Runs functions before the loop sleeps again.
    pub(crate) fn run_soon(&self, run: impl IntoIterator<Item = Box<dyn FnOnce()>>) {
        self.events.closed.borrow_mut().extend(run);
    }

    /// For functions that an element of a window owns. The application would own itself with them.
    pub(crate) fn downgrade(&self) -> WeakApp {
        WeakApp {
            shared: Rc::downgrade(&self.shared),
            runtime: self.runtime.clone(),
            events: Rc::downgrade(&self.events),
        }
    }

    /// Makes every new value appear at once, for people who do not like things to move. It counts for
    /// all windows, also for those that are open. Without this, an application that asks what the desktop
    /// prefers, for example with [`Theme::light_or_dark`](crate::Theme::light_or_dark), follows it here too.
    pub fn reduce_motion(&self, reduce: bool) {
        self.events.is_motion_chosen.set(true);
        self.runtime().reduce_motion(reduce);
    }

    /// Brings a view up to date before it is drawn, also with what is under the pointer now.
    pub(crate) fn arrange(&self, now: Duration, view: &mut View) {
        for _ in 0..MAX_ROUNDS {
            // Before the fonts are borrowed, because closures can use them too.
            view.tree_mut().update();
            if !view.arrange(now, &mut self.shared().fonts) {
                return;
            }
        }
        view.tree_mut().update();
    }

    /// Starts the GPU, because large pictures move soon in one of the windows. Without this, the CPU
    /// draws the beginning of their motion. If nothing uses the GPU, it goes away again as after its
    /// last frame, see [`App::keep_gpu`]. Needs [`App::run`].
    #[cfg(feature = "gpu")]
    pub fn prepare_gpu(&self) {
        let waker = self.image_waker();
        let now = self.events.now();
        self.shared().painters.gpu.announce(now, waker);
    }

    /// How long the GPU stays after its last frame. Starting it takes some energy, keeping it takes
    /// memory. At first it is five seconds, and at least it is a tenth of one.
    #[cfg(feature = "gpu")]
    pub fn keep_gpu(&self, after: Duration) {
        self.shared().painters.gpu.keep(after);
    }

    /// Whether the GPU is there now. It never is if there is none that works.
    #[cfg(feature = "gpu")]
    pub fn has_gpu(&self) -> bool {
        self.shared().painters.gpu.is_ready()
    }

    /// The backend, if there is one. No function of the application may run meanwhile.
    pub(crate) fn with_backend<R>(&self, with: impl FnOnce(&mut Wayland) -> R) -> Option<R> {
        self.events.wayland.borrow_mut().as_mut().map(with)
    }

    /// Runs a function once, after some time. Needs [`App::run`].
    pub fn after(&self, delay: Duration, run: impl FnOnce() + 'static) -> Timer {
        let mut run = Some(run);
        let call = move || {
            if let Some(run) = run.take() {
                run();
            }
        };
        self.start_timer(delay, None, Rc::new(RefCell::new(call)))
    }

    /// Runs a function again and again. Needs [`App::run`].
    ///
    /// It goes on until [`Timer::stop`], also if nobody keeps the timer, and the program wakes up each time.
    ///
    /// The rhythm does not drift. When the computer slept, it goes on without catching up.
    pub fn every(&self, period: Duration, run: impl FnMut() + 'static) -> Timer {
        self.start_timer(period, Some(period), Rc::new(RefCell::new(run)))
    }

    fn start_timer(&self, delay: Duration, period: Option<Duration>, call: Call) -> Timer {
        let due = self.events.now().saturating_add(delay);
        Timer {
            id: self.events.timers.borrow_mut().add(due, period, call),
            events: Rc::downgrade(&self.events),
        }
    }

    /// Lets other threads send messages. The function gets them one by one in [`App::run`], on
    /// this thread, so it can change signals and elements.
    ///
    /// ```no_run
    /// use wadi_ui::App;
    ///
    /// let app = App::new();
    /// let weather = app.signal(String::new());
    /// let sender = app.receive(move |text| weather.set(text))?;
    /// std::thread::spawn(move || sender.send("Sunny".to_owned()));
    /// # Ok::<(), std::io::Error>(())
    /// ```
    ///
    /// It ends with the last [`Sender`]. An error means that the system has no more files.
    pub fn receive<T: 'static>(&self, handle: impl FnMut(T) + 'static) -> io::Result<Sender<T>> {
        let (sender, inbox) = inbox(self.events.waker()?, handle);
        self.events.inboxes.borrow_mut().push(inbox);
        Ok(sender)
    }

    /// Runs a function in [`App::run`] whenever a file, a socket or a pipe can be read.
    ///
    /// The function has to read what is there, or it is called again at once. At the end of the
    /// file and after an error it is called too, and has to return [`ControlFlow::Break`]. That
    /// closes the file.
    pub fn watch<F: AsFd + 'static>(
        &self,
        file: F,
        read: impl FnMut(&F) -> ControlFlow<()> + 'static,
    ) {
        let call = RefCell::new(read);
        let watch = Rc::new(Watch { file, call });
        self.events.watches.borrow_mut().push(watch);
    }

    /// Gets the errors of bindings in windows, instead of the standard error output.
    pub fn on_error(&self, handle: impl Fn(&BindingError) + 'static) {
        *self.events.on_error.borrow_mut() = Some(Rc::new(handle));
    }

    /// How often [`App::run`] stopped sleeping. An application at rest stays at one number.
    pub fn wakeups(&self) -> u64 {
        self.events.wakeups.get()
    }

    /// State that can be changed. What reads it in a [`Tree::bind`](crate::Tree::bind) is
    /// updated before the next picture, once for all changes until then.
    ///
    /// ```
    /// use wadi_ui::{App, Headless, Property, TextStyle, Viewport};
    ///
    /// let app = App::new();
    /// let mut ui = Headless::new(&app, Viewport::new(200, 40, 1.0)?);
    /// let clicks = app.signal(0);
    ///
    /// let tree = ui.tree_mut();
    /// let label = tree.add_label(tree.root(), "", TextStyle::default())?;
    /// tree.bind(label, Property::Text, clicks.map(|n| format!("{n} clicks")))?;
    ///
    /// clicks.update(|n| *n += 1);
    /// clicks.update(|n| *n += 1);
    /// ui.draw()?;
    /// assert_eq!(ui.tree().text(label), Ok("2 clicks"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn signal<T: 'static>(&self, value: T) -> Signal<T> {
        self.runtime.signal(value)
    }

    /// A value that is computed from signals and other derived values. See [`Derived`].
    pub fn derived<T: PartialEq + 'static>(&self, compute: impl Fn() -> T + 'static) -> Derived<T> {
        self.runtime.derived(compute)
    }

    /// Adds the fonts of a file and returns their names.
    ///
    /// They are also used for characters that the font of a label lacks.
    pub fn add_font(&self, file: Vec<u8>) -> Result<Vec<String>, FontError> {
        self.shared().fonts.add(file)
    }

    /// Says in which language the interface is, as a code like `zh-Hans`.
    ///
    /// Chinese and Japanese share characters that look different in each of them. Without this,
    /// the system decides which ones to show.
    pub fn set_language(&self, language: &str) -> Result<(), FontError> {
        self.shared().fonts.set_language(language)
    }

    pub(crate) fn image_waker(&self) -> Option<std::sync::Arc<crate::messages::Waker>> {
        self.events.waker().ok().cloned()
    }

    /// Never held while code of the application runs, so it cannot be borrowed twice.
    pub(crate) fn shared(&self) -> RefMut<'_, Shared> {
        self.shared.borrow_mut()
    }

    pub(crate) fn runtime(&self) -> &Runtime {
        &self.runtime
    }
}

/// So often a frame starts again because something else is under the pointer, or because a long list
/// needs other rows. A button that jumps away from the pointer would never settle.
pub(crate) const MAX_ROUNDS: usize = 8;
