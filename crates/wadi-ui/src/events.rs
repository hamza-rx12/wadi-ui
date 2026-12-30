//! The loop: it sleeps until something happens, handles it, and draws what changed.
//!
//! Nothing in here is borrowed while a function of the application runs, except the elements of a
//! window while its bindings run. So those functions can do everything: open and close windows,
//! start and stop timers, or let the loop turn.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::ops::ControlFlow;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use wadi_ui_core::{Areas, BindingError, Input, Request, Signal, Viewport};
use wadi_ui_render::{PaintError, PixelOrder};
use wadi_ui_wayland::{Event, Monitor, Wayland, WaylandError};

use crate::App;
use crate::app::MAX_ROUNDS;
use crate::messages::{Inbox, Waker, Watched};
use crate::timers::{Timers, run};
use crate::window::Shown;

/// A window that draws often needs memory for two or three pictures. After this time without a
/// change it keeps one.
const QUIET: Duration = Duration::from_secs(5);

/// Why a window cannot be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowError {
    /// Something is wrong with the compositor.
    Wayland(WaylandError),
    /// A picture could not be drawn.
    Paint(PaintError),
    /// The system could not wait for the next event.
    System(String),
}

impl fmt::Display for WindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wayland(error) => write!(f, "{error}"),
            Self::Paint(error) => write!(f, "cannot draw a window: {error}"),
            Self::System(error) => write!(f, "cannot wait for events: {error}"),
        }
    }
}

impl std::error::Error for WindowError {}

impl From<WaylandError> for WindowError {
    fn from(error: WaylandError) -> Self {
        Self::Wayland(error)
    }
}

impl From<PaintError> for WindowError {
    fn from(error: PaintError) -> Self {
        Self::Paint(error)
    }
}

pub(crate) type OnError = Rc<dyn Fn(&BindingError)>;

/// Everything that can make something happen.
pub(crate) struct Events {
    start: Instant,
    /// Connected with the first window.
    pub(crate) wayland: RefCell<Option<Wayland>>,
    /// The open windows.
    pub(crate) windows: RefCell<Vec<Rc<Shown>>>,
    pub(crate) timers: RefCell<Timers>,
    pub(crate) inboxes: RefCell<Vec<Rc<dyn Inbox>>>,
    pub(crate) watches: RefCell<Vec<Rc<dyn Watched>>>,
    waker: OnceCell<Arc<Waker>>,
    /// Kept up to date once somebody asked for it.
    pub(crate) monitors: OnceCell<Signal<Vec<Monitor>>>,
    /// The same for what the desktop prefers.
    #[cfg(feature = "desktop")]
    pub(crate) preferences: OnceCell<crate::desktop::Preferences>,
    #[cfg(feature = "accessibility")]
    pub(crate) readers: crate::readers::Readers,
    /// Whether the application decided itself what moves.
    pub(crate) is_motion_chosen: Rc<Cell<bool>>,
    /// What waited for windows that are closed now.
    pub(crate) closed: RefCell<VecDeque<Box<dyn FnOnce()>>>,
    pub(crate) on_error: RefCell<Option<OnError>>,
    pub(crate) wakeups: Cell<u64>,
    /// [`QUIET`], or less in tests.
    quiet: Cell<Duration>,
}

impl fmt::Debug for Events {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Events")
            .field("windows", &self.windows.borrow().len())
            .field("wakeups", &self.wakeups.get())
            .finish_non_exhaustive()
    }
}

/// What the sleep ended for.
#[derive(Default)]
struct Ready {
    messages: bool,
    files: Vec<Rc<dyn Watched>>,
}

impl Events {
    pub(crate) fn new() -> Self {
        Self {
            start: Instant::now(),
            wayland: RefCell::new(None),
            windows: RefCell::new(Vec::new()),
            timers: RefCell::new(Timers::default()),
            inboxes: RefCell::new(Vec::new()),
            watches: RefCell::new(Vec::new()),
            waker: OnceCell::new(),
            monitors: OnceCell::new(),
            #[cfg(feature = "desktop")]
            preferences: OnceCell::new(),
            #[cfg(feature = "accessibility")]
            readers: Default::default(),
            is_motion_chosen: Rc::default(),
            closed: RefCell::new(VecDeque::new()),
            on_error: RefCell::new(None),
            wakeups: Cell::new(0),
            quiet: Cell::new(QUIET),
        }
    }

    /// The time since the application began.
    pub(crate) fn now(&self) -> Duration {
        self.start.elapsed()
    }

    pub(crate) fn waker(&self) -> io::Result<&Arc<Waker>> {
        if let Some(waker) = self.waker.get() {
            return Ok(waker);
        }
        let new = Arc::new(Waker::new()?);
        Ok(self.waker.get_or_init(|| new))
    }

    /// When something has to happen even if nothing arrives.
    fn deadline(&self) -> Option<Duration> {
        let mut first = self.timers.borrow().next_due();
        let mut wayland = self.wayland.borrow_mut();
        for window in self.windows.borrow().iter() {
            let Some(wayland) = wayland.as_mut() else {
                break;
            };
            // Nobody can see the others change. Their time comes when they are shown. And if
            // the elements are in use, the function that uses them made the loop turn.
            let view = window.view.try_borrow().ok();
            let view = view.filter(|_| wayland.time_to_draw(window.id).is_some());
            let next = view.and_then(|view| view.next_frame());
            let has_spare = wayland.has_spare(window.id);
            let quiet = has_spare.then(|| window.drawn_at.get().saturating_add(self.quiet.get()));
            first = [first, next, quiet].into_iter().flatten().min();
        }
        let backend = wayland.as_ref().and_then(Wayland::next_due);
        let backend = backend.map(|due| due.saturating_duration_since(self.start));
        [first, backend].into_iter().flatten().min()
    }

    /// Sleeps until something happens, or until `longest` is over.
    fn wait(&self, longest: Option<Duration>) -> Result<Ready, WindowError> {
        let left = self.deadline().map(|due| due.saturating_sub(self.now()));
        let mut wayland = self.wayland.borrow_mut();
        let prepared = wayland.as_mut().map(Wayland::prepare).transpose()?;
        // Then this does not sleep, but it still looks at everything else. While something moves, the
        // compositor can be faster than each turn, and the others would wait until the motion ends.
        let has_arrived = matches!(prepared, Some(None));
        let reading = prepared.flatten();
        let timeout = match has_arrived {
            true => Some(Duration::ZERO),
            false => [left, longest].into_iter().flatten().min(),
        };
        // A time that is too long for the system is as good as for ever.
        let timeout = timeout.and_then(|time| Timespec::try_from(time).ok());
        let watches = self.watches.borrow().clone();
        let mut files = Vec::with_capacity(watches.len() + 2);
        for watch in &watches {
            files.push(PollFd::from_borrowed_fd(watch.file(), PollFlags::IN));
        }
        if let Some(waker) = self.waker.get() {
            files.push(PollFd::new(waker, PollFlags::IN));
        }
        if let Some(reading) = &reading {
            let mut flags = PollFlags::IN;
            flags.set(PollFlags::OUT, reading.wants_to_write());
            files.push(PollFd::from_borrowed_fd(reading.socket(), flags));
        }
        // Whatever is ready of these, the backend goes on with all of them.
        for (pipe, writes) in wayland.iter().flat_map(|wayland| wayland.pipes()) {
            let flags = if writes {
                PollFlags::OUT
            } else {
                PollFlags::IN
            };
            files.push(PollFd::from_borrowed_fd(pipe, flags));
        }
        match poll(&mut files, timeout.as_ref()) {
            // A signal is a reason to look around.
            Ok(_) | Err(Errno::INTR) => {}
            Err(error) => return Err(WindowError::System(error.to_string())),
        }
        if !has_arrived {
            self.wakeups.set(self.wakeups.get() + 1);
        }
        let is_ready = |file: &PollFd<'_>| !file.revents().is_empty();
        let mut others = files[watches.len()..].iter();
        let messages = self.waker.get().is_some() && others.next().is_some_and(is_ready);
        let socket = reading.is_some().then(|| others.next()).flatten();
        let socket = socket.is_some_and(|file| {
            let found = file.revents();
            found.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR)
        });
        let is_file_ready: Vec<_> = files[..watches.len()].iter().map(is_ready).collect();
        drop(files);
        if let (Some(wayland), Some(reading)) = (wayland.as_mut(), reading) {
            wayland.read(reading, socket)?;
        }
        let ready = watches.into_iter().zip(is_file_ready);
        let files = ready.filter(|(_, is_ready)| *is_ready);
        Ok(Ready {
            messages,
            files: files.map(|(watch, _)| watch).collect(),
        })
    }

    /// Runs the functions of the application for everything that happened.
    fn handle(&self, app: &App, ready: Ready) -> Result<(), WindowError> {
        let events = match self.wayland.borrow_mut().as_mut() {
            Some(wayland) => wayland.dispatch()?,
            None => Vec::new(),
        };
        for event in events {
            let id = match event {
                Event::CloseRequested(id)
                | Event::Closed(id)
                | Event::StateChanged(id, _)
                | Event::Input(id, _) => id,
                Event::MonitorsChanged => {
                    let now = app.with_backend(|wayland| wayland.monitors());
                    if let (Some(known), Some(now)) = (self.monitors.get(), now) {
                        known.set(now);
                    }
                    continue;
                }
            };
            let windows = self.windows.borrow();
            let window = windows.iter().find(|window| window.id == id).cloned();
            drop(windows);
            let Some(window) = window else {
                continue;
            };
            match event {
                Event::Input(_, input) => {
                    self.sort(app, window, input);
                    continue;
                }
                Event::StateChanged(_, state) => {
                    window.state.set(state);
                    continue;
                }
                _ => {}
            }
            let on_close = window.on_close.borrow().clone();
            match (event, on_close) {
                (Event::CloseRequested(_), Some(ask)) => run(&ask),
                _ => app.close(&window),
            }
        }
        if ready.messages {
            if let Some(waker) = self.waker.get() {
                waker.reset();
            }
            #[cfg(feature = "gpu")]
            app.shared().painters.gpu.receive(self.now());
            let inboxes = self.inboxes.borrow().clone();
            for inbox in inboxes {
                if inbox.handle() == ControlFlow::Break(()) {
                    let mut inboxes = self.inboxes.borrow_mut();
                    inboxes.retain(|other| !Rc::ptr_eq(other, &inbox));
                }
            }
        }
        for watch in ready.files {
            if watch.call() == ControlFlow::Break(()) {
                let mut watches = self.watches.borrow_mut();
                watches.retain(|other| !Rc::ptr_eq(other, &watch));
            }
        }
        self.run_timers();
        Ok(())
    }

    /// Keeps an input for the window that it is meant for.
    pub(crate) fn sort(&self, app: &App, window: Rc<Shown>, input: Input) {
        if let Input::Active(is_active) = input {
            window.is_active.set(is_active);
            if !is_active {
                app.lost_keyboard(&window);
            }
        }
        if let Some(window) = app.meant_for(window, &input) {
            window.inputs.borrow_mut().push(input);
        }
    }

    /// Runs what waited for windows that are closed. Returns whether there was something.
    fn run_closed(&self) -> bool {
        // Those that come meanwhile wait for the next time. If one panics, the others are left.
        let count = self.closed.borrow().len();
        for _ in 0..count {
            let next = self.closed.borrow_mut().pop_front();
            if let Some(run) = next {
                run();
            }
        }
        count > 0
    }

    fn run_timers(&self) {
        let now = self.now();
        let end = self.timers.borrow().end();
        loop {
            let due = self.timers.borrow_mut().take_due(now, end);
            let Some(call) = due else {
                return;
            };
            run(&call);
        }
    }

    /// Draws every window that looks different, if the compositor wants a picture.
    fn draw(&self, app: &App) -> Result<(), WindowError> {
        let mut last = None;
        // Functions of the application can open and close windows meanwhile. New ones come last.
        while let Some(window) = {
            let windows = self.windows.borrow();
            let mut windows = windows.iter();
            windows.find(|window| Some(window.id) > last).cloned()
        } {
            last = Some(window.id);
            self.draw_window(app, &window)?;
            if !window.is_open.get() {
                window.clear();
            }
        }
        Ok(())
    }

    /// Draws, and runs what the application wants to do after a window closed.
    fn settle(&self, app: &App) -> Result<(), WindowError> {
        #[cfg(feature = "accessibility")]
        app.obey_readers();
        self.draw(app)?;
        if self.run_closed() {
            self.draw(app)?;
        }
        #[cfg(feature = "accessibility")]
        app.tell_readers();
        #[cfg(feature = "gpu")]
        if self.gpu_left(app).is_some_and(|left| left.is_zero()) {
            app.shared().painters.gpu.release();
        }
        Ok(())
    }

    /// How long the GPU stays if nothing uses it. `None` if it is not there or if a window needs it
    /// all the time.
    #[cfg(feature = "gpu")]
    fn gpu_left(&self, app: &App) -> Option<Duration> {
        let due = app.shared().painters.gpu.release_at()?;
        let always = |window: &Rc<Shown>| window.gpu.borrow().wish == crate::UseGpu::Always;
        let is_free = !self.windows.borrow().iter().any(always);
        is_free.then(|| due.saturating_sub(self.now()))
    }

    /// Runs the functions of the elements for what somebody did.
    ///
    /// A pointer can move a thousand times per second. While the last picture was not shown yet,
    /// movements wait, and only the last one before the next picture counts. Everything else is
    /// handled at once, and in its order.
    fn deliver(&self, app: &App, window: &Shown) {
        let can_draw = |wayland: &mut Wayland| wayland.time_to_draw(window.id).is_some();
        let can_draw = app.with_backend(can_draw).unwrap_or(false);
        while window.is_open.get() {
            // If the elements are in use, the function that uses them made the loop turn.
            let Ok(mut view) = window.view.try_borrow_mut() else {
                return;
            };
            for input in window.inputs.take() {
                view.input(input);
            }
            view.catch_up();
            let Some(call) = view.next_call(can_draw, &mut app.shared().fonts) else {
                let requests = view.take_requests();
                if requests.is_empty() {
                    break;
                }
                for request in requests {
                    let fulfil = |wayland: &mut Wayland| match request {
                        Request::Copy(to, content) => {
                            wayland.copy(to, content);
                            None
                        }
                        Request::Paste(from, element, kinds) => {
                            let content = wayland.paste(window.id, from, element, kinds)?;
                            Some(Input::Receive(element, content))
                        }
                        Request::Drag(content) => {
                            wayland.drag(window.id, content);
                            None
                        }
                        Request::Accept(kinds) => {
                            wayland.accept(kinds);
                            None
                        }
                        Request::Drop(to) => {
                            wayland.take_dropped(to);
                            None
                        }
                    };
                    if let Some(input) = app.with_backend(fulfil).flatten() {
                        view.input(input);
                    }
                }
                continue;
            };
            drop(view);
            let answer = call.run();
            if let Ok(mut view) = window.view.try_borrow_mut() {
                view.answer(answer);
            }
        }
    }

    /// Brings the elements up to date, together with what is under the pointer.
    fn arrange(&self, app: &App, window: &Shown, viewport: Viewport, now: Duration) {
        let has_room = app.with_backend(|wayland| wayland.has_room(window.id));
        for _ in 0..MAX_ROUNDS {
            let Ok(mut view) = window.view.try_borrow_mut() else {
                return;
            };
            view.set_viewport(viewport);
            view.set_room(has_room == Some(true));
            app.arrange(now, &mut view);
            let is_settled = !view.has_input();
            drop(view);
            if is_settled {
                return;
            }
            // An element came to the pointer, or went away from it.
            self.deliver(app, window);
        }
    }

    fn draw_window(&self, app: &App, window: &Rc<Shown>) -> Result<(), WindowError> {
        self.deliver(app, window);
        app.place(window);
        // One time for everything in this frame.
        let now = self.now();
        let is_quiet = now.saturating_sub(window.drawn_at.get()) >= self.quiet.get();
        let time = |wayland: &mut Wayland| {
            if is_quiet {
                wayland.drop_spare(window.id);
            }
            wayland.time_to_draw(window.id)
        };
        let Some(viewport) = app.with_backend(time).flatten() else {
            return Ok(());
        };
        self.arrange(app, window, viewport, now);
        let Ok(mut view) = window.view.try_borrow_mut() else {
            // The function that uses the elements made the loop turn. It will be back.
            return Ok(());
        };
        let errors = view.tree_mut().take_errors();
        if window.is_open.get() {
            let mut shared = app.shared();
            let shared = &mut *shared;
            let mut wayland = self.wayland.borrow_mut();
            let Some(wayland) = wayland.as_mut() else {
                return Ok(());
            };
            if let Some(mut frame) = shared
                .images
                .frame(&mut view, now, &mut shared.fonts, || app.image_waker())
            {
                let painters = &mut shared.painters;
                #[cfg(feature = "gpu")]
                let (on_gpu, is_other) = {
                    let choice = &mut *window.gpu.borrow_mut();
                    painters
                        .gpu
                        .choose(choice, &frame, now, || app.image_waker())
                };
                #[cfg(not(feature = "gpu"))]
                let (on_gpu, is_other) = (false, false);
                let whole;
                if is_other {
                    whole = Areas::whole(frame.width, frame.height);
                    frame.changed = &whole;
                }
                let before = painters.painted_pixels();
                wayland.draw(window.id, &frame, |areas, pixels| {
                    let painted = painters.paint(on_gpu, &frame, areas, PixelOrder::Bgra, pixels);
                    painted.map_err(WindowError::from)
                })?;
                let drawn = painters.painted_pixels() - before;
                #[cfg(feature = "gpu")]
                if on_gpu && painters.gpu.is_ready() {
                    window.gpu.borrow_mut().frames += 1;
                }
                window
                    .painted_pixels
                    .set(window.painted_pixels.get() + drawn);
                window.drawn_at.set(now);
            } else if view.is_moving() {
                wayland.wait(window.id);
            } else {
                wayland.skip(window.id);
            }
            wayland.set_cursor(window.id, view.cursor());
            wayland.set_text_input(window.id, view.text_input().as_ref());
        }
        drop(view);
        self.report(&errors);
        Ok(())
    }

    /// Mistakes in bindings must not go unnoticed.
    fn report(&self, errors: &[BindingError]) {
        if errors.is_empty() {
            return;
        }
        let on_error = self.on_error.borrow().clone();
        for error in errors {
            match &on_error {
                Some(on_error) => on_error(error),
                None => eprintln!("wadi-ui: {error}"),
            }
        }
    }

    /// One turn. Returns whether there is still a window.
    pub(crate) fn turn(&self, app: &App, longest: Option<Duration>) -> Result<bool, WindowError> {
        let turn = || {
            // Things can have changed since the last turn.
            self.settle(app)?;
            if self.windows.borrow().is_empty() {
                return Ok(());
            }
            let is_done = self.closed.borrow().is_empty();
            let longest = if is_done {
                longest
            } else {
                Some(Duration::ZERO)
            };
            #[cfg(feature = "gpu")]
            let longest = [longest, self.gpu_left(app)].into_iter().flatten().min();
            let ready = self.wait(longest)?;
            self.handle(app, ready)?;
            self.settle(app)
        };
        let result = turn();
        if result.is_err() {
            // The connection is of no use any more, and neither are the windows on it.
            self.wayland.take();
            app.quit();
            self.run_closed();
        }
        result.map(|()| !self.windows.borrow().is_empty())
    }
}

#[cfg(test)]
#[path = "../../../tests/support/compositor.rs"]
mod compositor;

#[cfg(test)]
mod tests {
    use wadi_ui_core::{Color, Property};
    use wadi_ui_wayland::WindowOptions;

    use super::compositor::{Compositor, EVERYTHING};
    use super::*;

    /// Whoever started the program allowed it to come forward, but only once.
    #[test]
    fn the_first_window_uses_the_permission_of_the_start() {
        let app = App::without_system_fonts();
        let (mut compositor, socket) = Compositor::new(EVERYTHING);
        compositor.during(|| app.connect_to(socket)).unwrap();
        let tell = |wayland: &mut Wayland| wayland.use_token("the start".to_owned());
        app.events().wayland.borrow_mut().iter_mut().for_each(tell);
        for index in 0..2 {
            let _window = app.open(&WindowOptions::default()).unwrap();
            for _ in 0..5 {
                app.turn(Some(Duration::ZERO)).unwrap();
                compositor.turn();
            }
            assert_eq!(compositor.desk.forward.len(), index);
            compositor.desk.configure(index, 0, 0, &[]);
            for _ in 0..5 {
                app.turn(Some(Duration::ZERO)).unwrap();
                compositor.turn();
            }
            assert_eq!(compositor.desk.forward, [(0, "the start".to_owned())]);
        }
        assert_eq!(compositor.desk.mistakes, [""; 0]);
    }

    #[test]
    fn a_window_at_rest_keeps_one_picture() {
        let app = App::without_system_fonts();
        let (mut compositor, socket) = Compositor::new(EVERYTHING);
        compositor.desk.keeps = 1;
        compositor.during(|| app.connect_to(socket)).unwrap();
        let window = app.open(&WindowOptions::default()).unwrap();
        let mut settle = || {
            for _ in 0..5 {
                app.turn(Some(Duration::ZERO)).unwrap();
                compositor.turn();
                if window.counters().frames == 0 && compositor.desk.surfaces[0].commits == 1 {
                    compositor.desk.configure(0, 0, 0, &[]);
                }
            }
        };
        let events = app.events();
        let has_spare = || {
            let mut wayland = events.wayland.borrow_mut();
            wayland.as_mut().unwrap().has_spare(window.shown.id)
        };
        settle();
        assert!(!has_spare());
        assert_eq!(events.deadline(), None);
        for value in 0..5 {
            let color = Color::rgb(value, 0, 0);
            window.tree(|tree| tree.set(tree.root(), Property::Background, color).unwrap());
            settle();
        }
        assert!(has_spare());
        let due = window.shown.drawn_at.get() + QUIET;
        assert_eq!(events.deadline(), Some(due));

        // It wakes up once for this, and then never again.
        events.quiet.set(Duration::from_millis(20));
        while has_spare() {
            app.turn(Some(QUIET / 50)).unwrap();
        }
        assert_eq!(events.deadline(), None);
        assert!(events.now() < due);
    }
}
