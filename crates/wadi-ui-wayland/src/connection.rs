//! The connection to a compositor, and everything that arrives on it.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, Surface as OwnedSurface,
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::reexports::csd_frame::{
    WindowManagerCapabilities, WindowState as Told,
};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::seat::pointer::CursorIcon;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::popup::Popup;
use smithay_client_toolkit::shell::xdg::window::{
    DecorationMode, Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use wadi_ui_core::{
    Areas, Clipboard, Content, Cursor, ElementId, Frame, Input, Kinds, TextInput, Viewport,
};
use wayland_client::backend::{ReadEventsGuard, WaylandError as Failure};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    self, ExtBackgroundEffectManagerV1,
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::{
    self, ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::{
    self, WpFractionalScaleManagerV1,
};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::{
    self, ZwpTextInputManagerV3,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::{self, WpViewport};
use wayland_protocols::wp::viewporter::client::wp_viewporter::{self, WpViewporter};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
    self, XdgActivationTokenV1,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1};
use wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::{self, XdgDialogV1};
use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::{self, XdgWmDialogV1};
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;

use crate::clipboard::Clipboards;
use crate::error::lost;
use crate::role::sendable;
use crate::seat::{Press, Seats};
use crate::surface::{Role, Scaled, Scaling, Surface};
use crate::{
    Monitor, MonitorId, PopupPlace, RoleEvent, SurfaceRole, WaylandError, WindowOptions,
    WindowState,
};

/// Names one surface of a connection. It is never used again after the surface is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SurfaceId(pub(crate) u64);

/// Something that the application has to know.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Somebody did something with the pointer or the keyboard on a surface.
    Input(SurfaceId, Input),
    /// Somebody wants to close the window. It stays open until [`Wayland::close`].
    CloseRequested(SurfaceId),
    /// The compositor does not show the surface any more.
    Closed(SurfaceId),
    /// A window is like this now.
    StateChanged(SurfaceId, WindowState),
    /// [`Wayland::monitors`] may say something else now.
    MonitorsChanged,
}

/// A connection to a compositor with all surfaces that were opened on it.
///
/// Requests for a surface that is closed do nothing.
pub struct Wayland {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    shell: Option<XdgShell>,
    /// What a scale like 1.6 needs. Without it, scales are whole numbers.
    scaling: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
    /// What can blur the background. Few compositors have it.
    effects: Option<ExtBackgroundEffectManagerV1>,
    /// What marks windows that have to be answered first.
    dialogs: Option<XdgWmDialogV1>,
    /// Whoever started the program allowed it to show its first window with this.
    token: Option<String>,
    next: u64,
}

/// Everything that events can change.
pub(crate) struct State {
    registry: RegistryState,
    pub(crate) outputs: OutputState,
    pub(crate) shm: Shm,
    pub(crate) seats: Seats,
    pub(crate) clipboards: Clipboards,
    /// For input methods. Few compositors do not have it.
    pub(crate) writing: Option<ZwpTextInputManagerV3>,
    /// What brings windows forward.
    activation: Option<XdgActivationV1>,
    surfaces: BTreeMap<SurfaceId, Surface>,
    pub(crate) events: Vec<Event>,
}

impl std::fmt::Debug for Wayland {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wayland")
            .field("surfaces", &self.state.surfaces.keys())
            .finish_non_exhaustive()
    }
}

impl Wayland {
    /// Connects to the compositor of the session, as `WAYLAND_DISPLAY` says.
    pub fn connect() -> Result<Self, WaylandError> {
        let connection = Connection::connect_to_env();
        let connection = connection.map_err(|why| WaylandError::NoCompositor(why.to_string()))?;
        let mut wayland = Self::with(connection)?;
        wayland.token = std::env::var("XDG_ACTIVATION_TOKEN").ok();
        Ok(wayland)
    }

    /// Uses a connection that is open already.
    pub fn connect_to(socket: UnixStream) -> Result<Self, WaylandError> {
        let connection = Connection::from_socket(socket);
        Self::with(connection.map_err(|why| WaylandError::NoCompositor(why.to_string()))?)
    }

    fn with(connection: Connection) -> Result<Self, WaylandError> {
        let (globals, queue) = registry_queue_init::<State>(&connection).map_err(lost)?;
        let handle = queue.handle();
        let missing = |what: &str| WaylandError::Missing(what.to_owned());
        let compositor =
            CompositorState::bind(&globals, &handle).map_err(|_| missing("wl_compositor"))?;
        // Saying in pixels what changed needs this version, from the year 2015.
        if compositor.wl_compositor().version() < 4 {
            return Err(missing("version 4 of wl_compositor"));
        }
        let shm = Shm::bind(&globals, &handle).map_err(|_| missing("wl_shm"))?;
        let scale = globals.bind(&handle, 1..=1, Ignored).ok();
        let state = State {
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &handle),
            shm,
            seats: Seats::new(SeatState::new(&globals, &handle), compositor),
            clipboards: Clipboards::new(&globals, &handle),
            writing: globals.bind(&handle, 1..=1, Ignored).ok(),
            activation: globals.bind(&handle, 1..=1, Ignored).ok(),
            surfaces: BTreeMap::new(),
            events: Vec::new(),
        };
        let mut wayland = Self {
            shell: XdgShell::bind(&globals, &handle).ok(),
            scaling: scale.zip(globals.bind(&handle, 1..=1, Ignored).ok()),
            effects: globals.bind(&handle, 1..=1, Ignored).ok(),
            dialogs: globals.bind(&handle, 1..=1, Ignored).ok(),
            token: None,
            connection,
            queue,
            state,
            next: 0,
        };
        wayland.state.add_seats(&handle);
        // Until here, only their number is known.
        wayland.queue.roundtrip(&mut wayland.state).map_err(lost)?;
        Ok(wayland)
    }

    /// Opens a window. It shows up with its first picture.
    ///
    /// With a parent it is a dialog that belongs to that window, and that has to be answered first.
    /// Close it before that one is closed.
    pub fn open_window(
        &mut self,
        options: &WindowOptions,
        parent: Option<SurfaceId>,
    ) -> Result<SurfaceId, WaylandError> {
        let Some(shell) = &self.shell else {
            return Err(WaylandError::Missing("windows (xdg_wm_base)".to_owned()));
        };
        let handle = self.queue.handle();
        let wl = self.state.seats.compositor.create_surface(&handle);
        let frame = match options.own_frame {
            true => WindowDecorations::RequestClient,
            false => WindowDecorations::RequestServer,
        };
        let window = shell.create_window(wl, frame, &handle);
        window.set_title(sendable(&options.title));
        window.set_app_id(sendable(&options.app_id));
        let [min, max] = options.limits();
        window.set_min_size(min);
        window.set_max_size(max);
        if options.fullscreen {
            window.set_fullscreen(None);
        }
        let parent = parent.and_then(|parent| self.window(parent));
        let mut dialog = None;
        if let Some(parent) = parent {
            window.set_parent(Some(parent));
            let new =
                |all: &XdgWmDialogV1| all.get_xdg_dialog(window.xdg_toplevel(), &handle, Ignored);
            dialog = self.dialogs.as_ref().map(new);
            dialog.iter().for_each(XdgDialogV1::set_modal);
        }
        let bound = |side: fn((u32, u32)) -> u32| {
            // 0 is no limit.
            let limit = |limit: Option<(u32, u32)>| limit.map(side).filter(|limit| *limit > 0);
            let size = side(options.size).max(limit(min).unwrap_or(0));
            limit(max).map_or(size, |max| size.min(max))
        };
        let size = (bound(|size| size.0), bound(|size| size.1));
        let id = self.reserve();
        // 0 is no limit.
        let is_fixed = min.is_some() && min == max && size.0 > 0 && size.1 > 0;
        self.add(id, Role::Window(window), size, |surface| {
            surface.has_own_frame = options.own_frame;
            surface.wants_own_frame = options.own_frame;
            surface.is_resizable = !is_fixed;
            surface.dialog = dialog;
        });
        Ok(id)
    }

    /// Opens a surface with a role from outside of this library.
    pub fn open_with_role(
        &mut self,
        mut role: Box<dyn SurfaceRole>,
        size: (u32, u32),
    ) -> Result<SurfaceId, WaylandError> {
        let compositor = &self.state.seats.compositor;
        let wl = compositor.create_surface(&self.queue.handle());
        let surface = OwnedSurface::from(wl.clone());
        role.attach(&self.connection, &wl)
            .map_err(|why| WaylandError::Role(why.to_string()))?;
        let id = self.reserve();
        self.add(id, Role::Other(role, surface), size, |_| {});
        Ok(id)
    }

    /// Names a surface that is opened later.
    pub fn reserve(&mut self) -> SurfaceId {
        self.next += 1;
        SurfaceId(self.next)
    }

    /// Opens a popup that belongs to another surface. Call it only after [`Wayland::has_picture`]
    /// for that one, and close it before that one is closed.
    ///
    /// With `takes_input`, it gets the keyboard, and the compositor closes it when somebody
    /// presses a button in another application. For this, the last button or key must have been
    /// pressed on the same window. Without `takes_input`, the pointer goes through to what is below.
    pub fn open_popup(
        &mut self,
        id: SurfaceId,
        parent: SurfaceId,
        place: &PopupPlace,
        takes_input: bool,
    ) -> Result<(), WaylandError> {
        let missing = || WaylandError::Missing("popups (xdg_wm_base)".to_owned());
        let handle = self.queue.handle();
        let shell = self.shell.as_ref().ok_or_else(missing)?;
        let Some(above) = self.state.surfaces.get_mut(&parent) else {
            return Err(WaylandError::Role("the window is closed".to_owned()));
        };
        let positioner = place.describe(shell, above.shown_size());
        let positioner = positioner.ok_or_else(missing)?;
        let wl = self.state.seats.compositor.create_surface(&handle);
        let known = above.xdg_surface();
        let popup = Popup::from_surface(known, &positioner, &handle, wl, shell);
        let popup = popup.map_err(|_| missing())?;
        // The compositor ends the connection if the first one of a chain has no such right.
        let mut can_grab = takes_input;
        match &mut above.role {
            Role::Window(_) => {}
            Role::Popup(_) => can_grab &= above.has_grab,
            Role::Other(role, _) => role
                .adopt_popup(popup.xdg_popup())
                .map_err(|why| WaylandError::Role(why.to_string()))?,
        }
        let window = above.window.unwrap_or(parent);
        let press = self.state.seats.last_press.as_ref();
        // A press on another window gives no right, and some compositors would close the popup.
        let press = press.filter(|press| can_grab && press.window == window);
        if let Some(Press { seat, serial, .. }) = press {
            popup.xdg_popup().grab(seat, *serial);
        }
        let has_grab = press.is_some();
        // It most likely appears on the same monitor.
        let exact = above.exact_scale.load(Ordering::Relaxed);
        let whole = above.whole_scale;
        self.add(id, Role::Popup(popup), place.size, |surface| {
            surface.window = Some(window);
            surface.has_grab = has_grab;
            surface.has_own_frame = true;
            surface.takes_input = takes_input;
            surface.exact_scale.store(exact, Ordering::Relaxed);
            surface.whole_scale = whole;
        });
        Ok(())
    }

    /// Moves a popup, or gives it another size. It cannot draw until the compositor agreed.
    pub fn place_popup(&mut self, id: SurfaceId, parent: SurfaceId, place: &PopupPlace) {
        let above = self.state.surfaces.get(&parent);
        let window = above.map(Surface::shown_size);
        let popup = self.state.surfaces.get_mut(&id);
        let (Some(shell), Some(window), Some(popup)) = (&self.shell, window, popup) else {
            return;
        };
        popup.own_size = place.size;
        let Role::Popup(known) = &popup.role else {
            return;
        };
        if known.xdg_popup().version() < 3 {
            // It stays where it is.
            popup.size = place.size;
        } else if let Some(positioner) = place.describe(shell, window) {
            known.reposition(&positioner, 0);
            popup.is_configured = false;
        }
    }

    /// Whether a popup has the keyboard, and the compositor closes it when somebody looks for
    /// something else.
    pub fn has_grab(&self, id: SurfaceId) -> bool {
        let surface = self.state.surfaces.get(&id);
        surface.is_some_and(|surface| surface.has_grab)
    }

    /// Whether a surface has shown something. Only then it can have popups.
    pub fn has_picture(&self, id: SurfaceId) -> bool {
        let surface = self.state.surfaces.get(&id);
        surface.is_some_and(Surface::has_picture)
    }

    /// Whether the shadow of the root belongs around the window now. The next frame needs room
    /// for it then.
    pub fn has_room(&self, id: SurfaceId) -> bool {
        let surface = self.state.surfaces.get(&id);
        surface.is_some_and(|surface| surface.has_own_frame && !surface.is_forced())
    }

    /// Asks the compositor to blur what shines through a surface, inside of its round corners. It
    /// can ignore this.
    pub fn set_blur(&mut self, id: SurfaceId, blur: bool) {
        let handle = self.queue.handle();
        let (Some(effects), Some(surface)) = (&self.effects, self.state.surfaces.get_mut(&id))
        else {
            return;
        };
        if blur != surface.blur.is_some() {
            let new = || effects.get_background_effect(surface.wl(), &handle, Ignored);
            let new = blur.then(new);
            surface.replace_blur(new);
        }
    }

    /// The monitors that show something now.
    pub fn monitors(&self) -> Vec<Monitor> {
        self.state.monitors()
    }

    fn add(
        &mut self,
        id: SurfaceId,
        role: Role,
        size: (u32, u32),
        set_up: impl FnOnce(&mut Surface),
    ) {
        let handle = self.queue.handle();
        // 1, until the compositor says something else.
        let exact = Arc::new(AtomicU32::new(120));
        let mut surface = Surface::new(role, size, Arc::clone(&exact));
        set_up(&mut surface);
        if let Some((manager, viewporter)) = &self.scaling {
            surface.set_scaling(Scaling {
                scale: manager.get_fractional_scale(surface.wl(), &handle, Scaled(exact)),
                viewport: viewporter.get_viewport(surface.wl(), &handle, Ignored),
            });
        }
        // Without a picture this only says that the surface is ready to get its size.
        surface.wl().commit();
        self.state.surfaces.insert(id, surface);
    }

    /// Closes a surface. The compositor removes it at once.
    pub fn close(&mut self, id: SurfaceId) {
        self.state.seats.forget(id);
        self.state.clipboards.forget(id);
        let closed = self.state.surfaces.remove(&id);
        let had_grab = closed.is_some_and(|closed| closed.has_grab);
        if had_grab && !self.state.surfaces.values().any(|other| other.has_grab) {
            // The press that opened these menus is used up. Some compositors would close another
            // one that wants to use it again. Without the right, it still opens.
            self.state.seats.last_press = None;
        }
        // If this was the last one, nobody may use the connection again. A failure shows up
        // the next time that somebody does.
        let _ = self.read_first().map(|()| self.connection.flush());
    }

    /// Changes what title bars and window lists show.
    pub fn set_title(&self, id: SurfaceId, title: &str) {
        if let Some(window) = self.window(id) {
            window.set_title(sendable(title));
        }
    }

    /// Asks for a window as large as the screen, or for the size that it had before.
    pub fn set_fullscreen(&self, id: SurfaceId, fullscreen: bool) {
        match self.window(id) {
            Some(window) if fullscreen => window.set_fullscreen(None),
            Some(window) => window.unset_fullscreen(),
            None => {}
        }
    }

    /// Asks for a window as large as one of the monitors. If that is gone, the compositor chooses.
    pub fn set_fullscreen_on(&self, id: SurfaceId, monitor: MonitorId) {
        if let Some(window) = self.window(id) {
            window.set_fullscreen(self.state.output(monitor).as_ref());
        }
    }

    /// What a window is like now. Everything is `false` until the compositor said something, and for
    /// other surfaces.
    pub fn window_state(&self, id: SurfaceId) -> WindowState {
        let surface = self.state.surfaces.get(&id);
        surface.map(|surface| surface.state).unwrap_or_default()
    }

    /// Asks for a window that fills the screen except for panels, or for the size that it had before.
    pub fn set_maximized(&self, id: SurfaceId, maximized: bool) {
        match self.window(id) {
            Some(window) if maximized => window.set_maximized(),
            Some(window) => window.unset_maximized(),
            None => {}
        }
    }

    /// Asks to hide the window until somebody wants it back.
    pub fn minimize(&self, id: SurfaceId) {
        if let Some(window) = self.window(id) {
            window.set_minimized();
        }
    }

    /// Lets the window follow the pointer until the button goes up. The button must have been pressed
    /// on this window. Otherwise nothing happens, and this returns `false`.
    ///
    /// From then on the button belongs to the compositor. Not every one says that the pointer left.
    pub fn start_move(&mut self, id: SurfaceId) -> bool {
        let Some((window, press)) = self.pressed(id) else {
            return false;
        };
        window.move_(&press.seat, press.serial);
        self.state.seats.let_go(id);
        true
    }

    /// Shows the menu that the compositor has for windows, at a place from the corner of the window. It
    /// needs a button or a key that was pressed on this window.
    pub fn show_window_menu(&self, id: SurfaceId, place: (i32, i32)) {
        if let Some((window, press)) = self.pressed(id) {
            window.show_window_menu(&press.seat, press.serial, place);
        }
    }

    /// Asks to bring a window forward. The compositor decides whether somebody is disturbed by this,
    /// and may only mark the window. What somebody did last in this application counts for it.
    pub fn activate(&self, id: SurfaceId) {
        let Some(all) = &self.state.activation else {
            return;
        };
        let token = all.get_activation_token(&self.queue.handle(), Wanted(id));
        if let Some(press) = &self.state.seats.last_press {
            token.set_serial(press.serial, &press.seat);
            if let Some(surface) = self.state.surfaces.get(&press.window) {
                token.set_surface(surface.wl());
            }
        }
        token.commit();
    }

    /// Shows the first window with the permission of whoever started the program. A session tells it in
    /// `XDG_ACTIVATION_TOKEN`, which [`Wayland::connect`] knows.
    pub fn use_token(&mut self, token: String) {
        self.token = Some(token);
    }

    fn pressed(&self, id: SurfaceId) -> Option<(&Window, &Press)> {
        let press = self.state.seats.last_press.as_ref();
        self.window(id)
            .zip(press.filter(|press| press.window == id))
    }

    fn window(&self, id: SurfaceId) -> Option<&Window> {
        self.state.surfaces.get(&id)?.toplevel()
    }

    /// The size and scale for the next picture, if this is a good moment to draw one.
    ///
    /// It is not before the compositor chose the first size, while the last picture was not
    /// shown yet, or while nobody can see the surface.
    pub fn time_to_draw(&mut self, id: SurfaceId) -> Option<Viewport> {
        let surface = self.state.surfaces.get_mut(&id)?;
        surface.can_draw().then(|| surface.viewport())
    }

    /// Shows a frame. Call it only after [`Wayland::time_to_draw`], with a frame of that size.
    ///
    /// `paint` gets the areas to draw, and memory that has the right pixels everywhere else. Each
    /// pixel is blue, green, red and alpha, with alpha multiplied into the others.
    pub fn draw<E: From<WaylandError>>(
        &mut self,
        id: SurfaceId,
        frame: &Frame<'_>,
        paint: impl FnOnce(&Areas, &mut [u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let handle = self.queue.handle();
        let Some(surface) = self.state.surfaces.get_mut(&id) else {
            return Ok(());
        };
        let compositor = &self.state.seats.compositor;
        surface.draw(frame, &self.state.shm, compositor, &handle, paint)?;
        // The compositor ignores it for a window that it does not show yet.
        if let (Some(_), Some(all)) = (surface.toplevel(), &self.state.activation)
            && let Some(token) = self.token.take()
        {
            all.activate(sendable(&token), surface.wl());
        }
        Ok(())
    }

    /// Says that there is nothing to draw. The compositor may still wait for an answer.
    pub fn skip(&mut self, id: SurfaceId) {
        if let Some(surface) = self.state.surfaces.get_mut(&id)
            && surface.owes_commit
        {
            surface.commit(&self.state.seats.compositor);
        }
    }

    /// Says that there is nothing to draw yet, but soon. [`Wayland::time_to_draw`] then returns
    /// nothing until the compositor wants the next picture. While nobody can see the surface, it does
    /// not.
    pub fn wait(&mut self, id: SurfaceId) {
        let handle = self.queue.handle();
        let surfaces = &mut self.state.surfaces;
        if let Some(surface) = surfaces.get_mut(&id).filter(|s| s.has_picture()) {
            surface.wait(&self.state.seats.compositor, &handle);
        }
    }

    /// Whether a surface has memory that is of no use while nothing changes.
    pub fn has_spare(&self, id: SurfaceId) -> bool {
        let surface = self.state.surfaces.get(&id);
        surface.is_some_and(Surface::has_spare)
    }

    /// Gives that memory back. The next change then needs new memory.
    pub fn drop_spare(&mut self, id: SurfaceId) {
        if let Some(surface) = self.state.surfaces.get_mut(&id) {
            surface.drop_spare();
        }
    }

    /// Chooses the shape of the pointer while it is over a surface.
    pub fn set_cursor(&mut self, id: SurfaceId, cursor: Cursor) {
        self.state.seats.set_cursor(&self.connection, id, cursor);
    }

    /// Lets other applications paste something, until somebody copies something else. Without a key or a
    /// button before, or without a clipboard, nothing happens.
    pub fn copy(&mut self, to: Clipboard, content: Content) {
        let handle = self.queue.handle();
        let State {
            clipboards, seats, ..
        } = &mut self.state;
        if let Some(last) = seats.last_devices() {
            clipboards.copy(&handle, last, to, content);
        }
    }

    /// Returns what somebody copied, if it was in this application and is one of these kinds. What another
    /// one copied comes later as [`Input::Receive`] for this element, if there is any.
    pub fn paste(
        &mut self,
        id: SurfaceId,
        from: Clipboard,
        element: ElementId,
        kinds: Kinds,
    ) -> Option<Content> {
        let State {
            clipboards, seats, ..
        } = &mut self.state;
        let own = clipboards.own(from);
        if let (None, Some((devices, _))) = (&own, seats.last_devices()) {
            clipboards.fetch(devices, from, (id, element, kinds), Instant::now());
        }
        own?.into_one_of(kinds)
    }

    /// Lets somebody drag something out of a surface, with the button that they pressed on it. From then on
    /// the pointer belongs to the compositor, until they let go.
    pub fn drag(&mut self, id: SurfaceId, content: Content) {
        let handle = self.queue.handle();
        let State {
            clipboards,
            seats,
            surfaces,
            ..
        } = &mut self.state;
        // They can have let go of it meanwhile.
        if let (Some(holding), Some(from)) = (seats.holding(id), surfaces.get(&id)) {
            clipboards.drag(&handle, holding, from.wl(), content);
        }
        seats.let_go(id);
    }

    /// Says as what the thing would be taken that somebody drags over a surface.
    pub fn accept(&self, kinds: Kinds) {
        self.state.clipboards.accept(kinds);
    }

    /// Asks for what somebody let go of over a surface. It comes later as [`Input::Receive`] for this
    /// element. `None` refuses it.
    pub fn take_dropped(&mut self, to: Option<(ElementId, Kinds)>) {
        self.state.clipboards.take_dropped(to, Instant::now());
    }

    /// Says which field somebody can write into on a surface that has the keyboard. Call it after each
    /// frame, and also if there is none any more.
    pub fn set_text_input(&mut self, id: SurfaceId, input: Option<&TextInput>) {
        self.state.seats.set_text_input(id, input);
    }

    /// What else to wait for, and whether it has to be writable instead of readable. Call
    /// [`Wayland::dispatch`] then.
    pub fn pipes(&self) -> impl Iterator<Item = (BorrowedFd<'_>, bool)> {
        self.state.clipboards.pipes()
    }

    /// When a key that is held counts as pressed again, or another application was too slow. Call
    /// [`Wayland::dispatch`] then.
    pub fn next_due(&self) -> Option<Instant> {
        let (repeat, pipe) = (self.state.seats.next_repeat(), self.state.clipboards.due());
        [repeat, pipe].into_iter().flatten().min()
    }

    /// Handles everything that has arrived. Never waits.
    pub fn dispatch(&mut self) -> Result<Vec<Event>, WaylandError> {
        self.handle()?;
        let mut events = std::mem::take(&mut self.state.events);
        // After the rest, because the key may have gone up.
        let now = Instant::now();
        events.extend(self.state.seats.repeat(now));
        events.extend(self.state.clipboards.go_on(now));
        Ok(events)
    }

    /// Handles what was read, in our queue and in those of roles from outside. Returns whether
    /// there was something.
    fn handle(&mut self) -> Result<bool, WaylandError> {
        let handled = self.queue.dispatch_pending(&mut self.state);
        let mut any = handled.map_err(lost)? > 0;
        for (id, surface) in &mut self.state.surfaces {
            let Role::Other(role, _) = &mut surface.role else {
                continue;
            };
            let events = role.dispatch();
            for event in events.map_err(|why| WaylandError::Role(why.to_string()))? {
                any = true;
                match event {
                    RoleEvent::Configured { width, height } => {
                        surface.configure((width, height), true);
                    }
                    RoleEvent::Closed => self.state.events.push(Event::Closed(*id)),
                }
            }
        }
        Ok(any)
    }

    /// Sends every request, and gets ready to wait for the compositor. `None` means that
    /// something has arrived already: call [`Wayland::dispatch`] instead of waiting.
    pub fn prepare(&mut self) -> Result<Option<Reading>, WaylandError> {
        self.read_first()?;
        // Whoever reads for one queue fills the others too, so there can be something even if
        // nothing was read here. The library does not tell.
        let any = self.handle()?;
        let is_full = match self.connection.flush() {
            Ok(()) => false,
            Err(Failure::Io(why)) if why.kind() == ErrorKind::WouldBlock => true,
            Err(why) => return Err(lost(why)),
        };
        if any {
            return Ok(None);
        }
        let guard = self.queue.prepare_read();
        Ok(guard.map(|guard| Reading { guard, is_full }))
    }

    /// Reads what arrived. `is_ready` says whether the wait found something. If not, this only
    /// gives up the turn.
    pub fn read(&mut self, reading: Reading, is_ready: bool) -> Result<(), WaylandError> {
        if !is_ready {
            return Ok(());
        }
        match reading.guard.read() {
            Ok(_) => Ok(()),
            Err(Failure::Io(why)) if why.kind() == ErrorKind::WouldBlock => Ok(()),
            Err(why) => Err(lost(why)),
        }
    }

    /// Reads what is there already.
    ///
    /// A compositor says what was wrong before it ends the connection. After a request that
    /// could not be sent, nobody can read this any more, so it has to happen before.
    fn read_first(&mut self) -> Result<(), WaylandError> {
        let guard = self.queue.prepare_read();
        let reading = guard.map(|guard| Reading {
            guard,
            is_full: false,
        });
        reading.map_or(Ok(()), |reading| self.read(reading, true))
    }
}

/// The right to wait for the compositor, and to read what it sent. See [`Wayland::prepare`].
#[derive(Debug)]
pub struct Reading {
    guard: ReadEventsGuard,
    is_full: bool,
}

impl Reading {
    /// What to wait for. It becomes readable.
    pub fn socket(&self) -> BorrowedFd<'_> {
        self.guard.connection_fd()
    }

    /// Whether to wait until the socket is writable too. Some requests did not fit into it.
    pub fn wants_to_write(&self) -> bool {
        self.is_full
    }
}

impl Surface {
    fn toplevel(&self) -> Option<&Window> {
        match &self.role {
            Role::Window(window) => Some(window),
            Role::Popup(_) | Role::Other(..) => None,
        }
    }

    /// The compositor chose a size, or left some of it to the application.
    pub(crate) fn configure(
        &mut self,
        size: (Option<NonZeroU32>, Option<NonZeroU32>),
        is_own: bool,
    ) {
        let side = |wish: Option<NonZeroU32>, own: u32| wish.map_or(own, NonZeroU32::get);
        self.size = (side(size.0, self.own_size.0), side(size.1, self.own_size.1));
        if is_own {
            self.own_size = self.size;
        }
        self.is_configured = true;
        self.owes_commit = true;
    }
}

impl WindowHandler for State {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        if let Some((id, _)) = self.find(|surface| is_window(surface, window)) {
            self.events.push(Event::CloseRequested(id));
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let Some((id, surface)) = self.find(|surface| is_window(surface, window)) else {
            return;
        };
        let nobody_draws_it = configure.decoration_mode == DecorationMode::Client;
        surface.has_own_frame = surface.wants_own_frame || nobody_draws_it;
        let can = |what| configure.capabilities.contains(what);
        let state = WindowState {
            active: configure.is_activated(),
            maximized: configure.is_maximized(),
            fullscreen: configure.is_fullscreen(),
            // One edge is enough. The toolkit wants all four.
            tiled: configure.state.intersects(Told::TILED),
            needs_frame: surface.has_own_frame && !configure.is_fullscreen(),
            can_maximize: surface.is_resizable && can(WindowManagerCapabilities::MAXIMIZE),
            can_minimize: can(WindowManagerCapabilities::MINIMIZE),
        };
        let is_other = std::mem::replace(&mut surface.state, state) != state;
        surface.configure(configure.new_size, !surface.is_forced());
        if is_other {
            self.events.push(Event::StateChanged(id, state));
        }
    }
}

fn is_window(surface: &Surface, window: &Window) -> bool {
    matches!(&surface.role, Role::Window(known) if known.xdg_toplevel() == window.xdg_toplevel())
}

impl State {
    pub(crate) fn id(&self, wl: &WlSurface) -> Option<SurfaceId> {
        let mut all = self.surfaces.iter();
        all.find(|(_, surface)| surface.wl() == wl)
            .map(|(id, _)| *id)
    }

    /// Which edge of a window is at a place next to it, and the shape of the pointer there.
    pub(crate) fn edge_at(
        &self,
        id: SurfaceId,
        place: (f64, f64),
    ) -> Option<(ResizeEdge, CursorIcon)> {
        self.surfaces.get(&id)?.edge_at(place)
    }

    /// Lets the size of a window follow the pointer until the button goes up.
    pub(crate) fn start_resize(&self, id: SurfaceId, edge: ResizeEdge, seat: &WlSeat, serial: u32) {
        let surface = self.surfaces.get(&id);
        if let Some(window) = surface.and_then(Surface::toplevel) {
            window.resize(seat, serial, edge);
        }
    }

    /// The window that a popup belongs to in the end. Another surface belongs to itself.
    pub(crate) fn window_of(&self, id: SurfaceId) -> Option<SurfaceId> {
        self.surfaces.get(&id)?.window.or(Some(id))
    }

    pub(crate) fn find(
        &mut self,
        is_it: impl Fn(&Surface) -> bool,
    ) -> Option<(SurfaceId, &mut Surface)> {
        let mut all = self.surfaces.iter_mut();
        all.find(|(_, surface)| is_it(surface))
            .map(|(id, surface)| (*id, surface))
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        wl: &WlSurface,
        scale: i32,
    ) {
        if let Some((_, surface)) = self.find(|surface| surface.wl() == wl) {
            surface.whole_scale = u32::try_from(scale).unwrap_or(1).max(1);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    /// Only called for the callbacks of the toolkit. Ours are in `Shown`.
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

/// Waits for the permission to bring this window forward.
struct Wanted(SurfaceId);

impl Dispatch2<XdgActivationTokenV1, State> for Wanted {
    fn event(
        &self,
        state: &mut State,
        own: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        let xdg_activation_token_v1::Event::Done { token } = event else {
            return;
        };
        own.destroy();
        if let (Some(all), Some(surface)) = (&state.activation, state.surfaces.get(&self.0)) {
            all.activate(token, surface.wl());
        }
    }
}

/// For objects that never say anything.
pub(crate) struct Ignored;

macro_rules! ignore {
    ($($object:ty, $event:ty;)*) => {$(
        impl Dispatch2<$object, State> for Ignored {
            fn event(
                &self,
                _: &mut State,
                _: &$object,
                _: $event,
                _: &Connection,
                _: &QueueHandle<State>,
            ) {
            }
        }
    )*};
}

ignore! {
    WpFractionalScaleManagerV1, wp_fractional_scale_manager_v1::Event;
    WpViewporter, wp_viewporter::Event;
    WpViewport, wp_viewport::Event;
    ExtBackgroundEffectManagerV1, ext_background_effect_manager_v1::Event;
    ExtBackgroundEffectSurfaceV1, ext_background_effect_surface_v1::Event;
    ZwpTextInputManagerV3, zwp_text_input_manager_v3::Event;
    XdgActivationV1, xdg_activation_v1::Event;
    XdgWmDialogV1, xdg_wm_dialog_v1::Event;
    XdgDialogV1, xdg_dialog_v1::Event;
}

delegate_registry!(State);
delegate_dispatch2!(State);
