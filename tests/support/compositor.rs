//! A compositor in the same process that does what a test wants, without a display.
//!
//! It is as strict as real ones are lazy: it copies only the areas that a window says it changed,
//! and it writes down everything that a window must not do.

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wayland_protocols::ext::background_effect::v1::server::{
    ext_background_effect_manager_v1::{self, Capability as Effect, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};
pub use wayland_protocols::wp::cursor_shape::v1::server::wp_cursor_shape_device_v1::Shape;
use wayland_protocols::wp::cursor_shape::v1::server::{
    wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1},
};
use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::primary_selection::zv1::server::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1;
use wayland_protocols::wp::text_input::zv3::server::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::viewporter::server::{
    wp_viewport::{self, WpViewport},
    wp_viewporter::{self, WpViewporter},
};
use wayland_protocols::xdg::activation::v1::server::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::{self, XdgActivationV1},
};
use wayland_protocols::xdg::decoration::zv1::server::{
    zxdg_decoration_manager_v1::{self, ZxdgDecorationManagerV1},
    zxdg_toplevel_decoration_v1::{self, Mode as Decorated, ZxdgToplevelDecorationV1},
};
use wayland_protocols::xdg::dialog::v1::server::{
    xdg_dialog_v1::{self, XdgDialogV1},
    xdg_wm_dialog_v1::{self, XdgWmDialogV1},
};
pub use wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge;
use wayland_protocols::xdg::shell::server::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{self, XdgPositioner},
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols::xdg::xdg_output::zv1::server::{
    zxdg_output_manager_v1::{self, ZxdgOutputManagerV1},
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_server::backend::GlobalId;
pub use wayland_server::protocol::wl_pointer::AxisSource;
pub use wayland_server::protocol::wl_seat::Capability;
use wayland_server::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::{self, WlCompositor},
    wl_data_device_manager::WlDataDeviceManager,
    wl_keyboard::{self, KeyState, KeymapFormat, WlKeyboard},
    wl_output::{self, Mode, Subpixel, Transform, WlOutput},
    wl_pointer::{self, Axis, ButtonState, WlPointer},
    wl_region::{self, WlRegion},
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::{self, WlShmPool},
    wl_surface::{self, WlSurface},
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

#[path = "keymap.rs"]
pub mod keymap;
#[path = "placing.rs"]
mod placing;

use placing::{Rect, Rules};

/// What the compositor offers.
#[derive(Clone, Copy, Debug)]
pub struct Offer {
    pub compositor: u32,
    pub shm: bool,
    /// The version of the protocol for windows.
    pub windows: u32,
    pub fractional: bool,
    /// Somebody with a pointer and a keyboard.
    pub seat: bool,
    /// A pointer and a keyboard. Without them the seat is empty.
    pub devices: bool,
    /// The compositor knows the shapes of pointers by name.
    pub shapes: bool,
    /// It can blur what is behind a window.
    pub blur: bool,
    /// Clipboards and an input method.
    pub writing: bool,
    /// It draws title bars, unless a window does not want one.
    pub title_bars: bool,
    /// It knows dialogs, and brings windows forward.
    pub dialogs: bool,
}

pub const EVERYTHING: Offer = Offer {
    compositor: 6,
    shm: true,
    windows: 6,
    fractional: true,
    seat: true,
    devices: true,
    shapes: true,
    blur: true,
    writing: true,
    title_bars: true,
    dialogs: true,
};

pub struct Compositor {
    display: Display<Desk>,
    client: Client,
    pub desk: Desk,
}

/// What can be seen, and how the compositor behaves.
pub struct Desk {
    /// Everything with a role, in the order in which it got it.
    pub surfaces: Vec<Sheet>,
    /// The rest, such as the pictures of pointers.
    others: Vec<Sheet>,
    /// Nobody can see a window, so none has to draw.
    pub is_hidden: bool,
    /// So many buffers stay in use after they were replaced. 0 gives them back at once.
    pub keeps: usize,
    /// It says more before the answers to the last things came. So these can be late.
    pub is_hasty: bool,
    /// What windows did wrong.
    pub mistakes: Vec<String>,
    /// How often memory was handed over.
    pub pools: usize,
    /// The number of requests of clients.
    pub requests: usize,
    serial: u32,
    seats: Vec<WlSeat>,
    devices: Capability,
    pub pointers: Vec<WlPointer>,
    pub keyboards: Vec<WlKeyboard>,
    /// The shapes that windows chose for the pointer.
    pub cursors: Vec<Shape>,
    /// The number of the last `enter`, which a shape has to name.
    entered: u32,
    /// The surface that has the keyboard, and the number of the last press.
    typed: Option<WlSurface>,
    pressed: Option<(u32, WlSurface)>,
    /// The surface below the pointer.
    pointed: Option<WlSurface>,
    /// The part of the desktop in which popups have to stay.
    pub screen: Rect,
    /// The surface that gets the popups without a parent. A real compositor learns this from
    /// another protocol.
    pub adopts: Option<usize>,
    pub monitors: Vec<Plugged>,
    pub writing: Writing,
    pub dragging: Dragging,
    /// How many buttons are down.
    held: u32,
    /// The window that follows the pointer now, and the edge if only its size does.
    pub dragged: Option<(usize, Option<ResizeEdge>)>,
    /// It does not tell a window that it follows the pointer now.
    pub is_quiet: bool,
    /// Where the menu of a window opened.
    pub menus: Vec<(usize, (i32, i32))>,
    /// The windows that somebody wanted to bring forward, and with what.
    pub forward: Vec<(usize, String)>,
    /// How many of these tokens there were.
    tokens: usize,
}

/// A monitor.
pub struct Plugged {
    pub name: String,
    global: GlobalId,
    outputs: Vec<WlOutput>,
}

/// What a monitor says about itself: its name, its size in physical pixels and in logical ones,
/// and where it is.
#[derive(Clone, Debug)]
pub struct Screen {
    pub name: &'static str,
    pub pixels: (i32, i32),
    pub size: (i32, i32),
    pub at: (i32, i32),
    /// It stands on its side.
    pub is_turned: bool,
}

/// A surface.
pub struct Sheet {
    pub wl: WlSurface,
    xdg: Option<XdgSurface>,
    pub toplevel: Option<XdgToplevel>,
    pub popup: Option<XdgPopup>,
    parent: Option<WlSurface>,
    /// The window that a dialog belongs to.
    pub owner: Option<WlSurface>,
    pub is_modal: bool,
    decoration: Option<ZxdgToplevelDecorationV1>,
    /// What it asked for.
    pub wants_maximized: bool,
    pub minimized: usize,
    /// The states that it was told last.
    states: Vec<u32>,
    rules: Rules,
    /// Where it is on the desktop.
    pub at: (i32, i32),
    pub has_grab: bool,
    /// The part of the surface that is the window.
    pub geometry: Option<Rect>,
    /// Where it takes input. Without this, it does everywhere.
    pub input: Option<Vec<Rect>>,
    pub blur: Vec<Rect>,
    /// How often it asked for another place.
    pub moves: usize,
    /// The name of the monitor that it wants to fill.
    pub wanted_monitor: Option<String>,
    fractional: Option<WpFractionalScaleV1>,
    pub title: String,
    pub app_id: String,
    pub min_size: (i32, i32),
    pub max_size: (i32, i32),
    pub wants_fullscreen: bool,
    /// What is on the screen: blue, green, red, alpha.
    pub screen: Vec<u8>,
    pub size: (i32, i32),
    /// The size in logical pixels.
    pub shown_size: (i32, i32),
    pub scale: i32,
    pub is_opaque: bool,
    /// Pixels in the areas of the last picture.
    pub damaged: i64,
    pub pictures: usize,
    pub commits: usize,
    pub exists: bool,
    held: Vec<(WlBuffer, Vec<u8>)>,
    sent: BTreeSet<u32>,
    answered: bool,
    owes: Vec<WlCallback>,
    next: Next,
}

/// What the next commit makes effective.
#[derive(Default)]
struct Next {
    buffer: Option<Option<WlBuffer>>,
    damage: Vec<[i32; 4]>,
    callbacks: Vec<WlCallback>,
    destination: Option<(i32, i32)>,
    scale: Option<i32>,
    is_opaque: Option<bool>,
    geometry: Option<Rect>,
    input: Option<Option<Vec<Rect>>>,
    blur: Option<Vec<Rect>>,
}

/// The states of a window.
pub const MAXIMIZED: u32 = 1;
pub const FULLSCREEN: u32 = 2;
pub const ACTIVATED: u32 = 4;
pub const TILED_LEFT: u32 = 5;

impl Compositor {
    /// Starts a compositor, and returns the other end of the connection.
    pub fn new(offer: Offer) -> (Self, UnixStream) {
        let display = Display::<Desk>::new().unwrap();
        let mut handle = display.handle();
        handle.create_global::<Desk, WlCompositor, ()>(offer.compositor, ());
        if offer.shm {
            handle.create_global::<Desk, WlShm, ()>(1, ());
        }
        if offer.windows > 0 {
            handle.create_global::<Desk, XdgWmBase, ()>(offer.windows, ());
        }
        if offer.fractional {
            handle.create_global::<Desk, WpFractionalScaleManagerV1, ()>(1, ());
            handle.create_global::<Desk, WpViewporter, ()>(1, ());
        }
        if offer.seat {
            handle.create_global::<Desk, WlSeat, ()>(8, ());
        }
        if offer.shapes {
            handle.create_global::<Desk, WpCursorShapeManagerV1, ()>(1, ());
        }
        if offer.blur {
            handle.create_global::<Desk, ExtBackgroundEffectManagerV1, ()>(1, ());
        }
        if offer.writing {
            handle.create_global::<Desk, WlDataDeviceManager, ()>(3, ());
            handle.create_global::<Desk, ZwpPrimarySelectionDeviceManagerV1, ()>(1, ());
            handle.create_global::<Desk, ZwpTextInputManagerV3, ()>(1, ());
        }
        if offer.title_bars {
            handle.create_global::<Desk, ZxdgDecorationManagerV1, ()>(1, ());
        }
        if offer.dialogs {
            handle.create_global::<Desk, XdgWmDialogV1, ()>(1, ());
            handle.create_global::<Desk, XdgActivationV1, ()>(1, ());
        }
        handle.create_global::<Desk, ZxdgOutputManagerV1, ()>(3, ());
        let (ours, theirs) = UnixStream::pair().unwrap();
        let client = handle.insert_client(ours, Arc::new(())).unwrap();
        let desk = Desk {
            surfaces: Vec::new(),
            others: Vec::new(),
            is_hidden: false,
            keeps: 0,
            is_hasty: false,
            mistakes: Vec::new(),
            pools: 0,
            requests: 0,
            serial: 0,
            seats: Vec::new(),
            devices: match offer.devices {
                true => Capability::Pointer | Capability::Keyboard,
                false => Capability::empty(),
            },
            pointers: Vec::new(),
            keyboards: Vec::new(),
            cursors: Vec::new(),
            entered: 0,
            typed: None,
            pressed: None,
            pointed: None,
            screen: [0, 0, 1000, 800],
            adopts: None,
            monitors: Vec::new(),
            writing: Writing::default(),
            dragging: Dragging::default(),
            held: 0,
            dragged: None,
            is_quiet: false,
            menus: Vec::new(),
            forward: Vec::new(),
            tokens: 0,
        };
        let compositor = Self {
            display,
            client,
            desk,
        };
        (compositor, theirs)
    }

    /// Handles what has arrived. Returns the number of requests.
    pub fn turn(&mut self) -> usize {
        // It fails when the client has gone, which some tests want.
        let requests = self.display.dispatch_clients(&mut self.desk).unwrap_or(0);
        let _ = self.display.flush_clients();
        self.desk.requests += requests;
        requests
    }

    /// Works on a thread of its own while a function runs that waits for the compositor.
    pub fn during<R>(&mut self, run: impl FnOnce() -> R) -> R {
        let is_over = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !is_over.load(Ordering::Relaxed) {
                    self.turn();
                    std::thread::sleep(Duration::from_micros(100));
                }
            });
            // Also if it panics, or the test would never end.
            struct End<'a>(&'a AtomicBool);
            impl Drop for End<'_> {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
            let _end = End(&is_over);
            run()
        })
    }

    /// Connects a monitor.
    pub fn plug_monitor(&mut self, screen: Screen) {
        let handle = self.display.handle();
        let name = screen.name.to_owned();
        self.desk.monitors.push(Plugged {
            name,
            global: handle.create_global::<Desk, WlOutput, Screen>(4, screen),
            outputs: Vec::new(),
        });
    }

    /// Pulls out the cable of a monitor.
    pub fn unplug_monitor(&mut self, index: usize) {
        let gone = self.desk.monitors.remove(index);
        self.display.handle().remove_global::<Desk>(gone.global);
    }

    /// Ends the connection because of a mistake of the client.
    pub fn accuse(&mut self, why: &str) {
        let wl = &self.desk.surfaces[0].wl;
        wl.post_error(wl_surface::Error::InvalidScale, why);
    }
}

impl Desk {
    fn sheet(&mut self, wl: &WlSurface) -> &mut Sheet {
        let mut sheets = self.surfaces.iter_mut().chain(&mut self.others);
        sheets.find(|sheet| sheet.wl == *wl).unwrap()
    }

    /// Chooses the size of a window. 0 leaves it to the window.
    pub fn configure(&mut self, index: usize, width: i32, height: i32, states: &[u32]) {
        self.serial += 1;
        let sheet = &mut self.surfaces[index];
        sheet.states = states.to_vec();
        let states = states
            .iter()
            .flat_map(|state| state.to_ne_bytes())
            .collect();
        let toplevel = sheet.toplevel.as_ref().unwrap();
        toplevel.configure(width, height, states);
        sheet.sent.insert(self.serial);
        sheet.xdg.as_ref().unwrap().configure(self.serial);
    }

    /// Decides who draws the title bar of a window. It counts from the next size.
    pub fn decorate(&mut self, index: usize, by_compositor: bool) {
        let mode = match by_compositor {
            true => Decorated::ServerSide,
            false => Decorated::ClientSide,
        };
        let decoration = self.surfaces[index].decoration.as_ref();
        decoration.unwrap().configure(mode);
    }

    /// Whether the window may do this with what somebody did last.
    fn check_press(&mut self, wl: &WlSurface, serial: u32, what: &str) -> bool {
        let is_right = self.pressed.as_ref() == Some(&(serial, wl.clone()));
        if !is_right {
            self.mistakes.push(format!("{what} without a press on it"));
        }
        is_right
    }

    /// The window follows the pointer. It does not get it back before [`Desk::point_at`].
    fn drag(&mut self, wl: &WlSurface, serial: u32, edge: Option<ResizeEdge>) {
        if !self.check_press(wl, serial, "dragged a window") {
            return;
        }
        if self.held == 0 {
            self.mistakes
                .push("dragged a window without a button".to_owned());
        }
        let index = self.surfaces.iter().position(|sheet| sheet.wl == *wl);
        let index = index.unwrap();
        let states = &self.surfaces[index].states;
        let is_large = [MAXIMIZED, FULLSCREEN, TILED_LEFT];
        if edge.is_some() && is_large.iter().any(|state| states.contains(state)) {
            let why = "changed the size of a window that has a place of its own";
            self.mistakes.push(why.to_owned());
        }
        self.dragged = Some((index, edge));
        if !self.is_quiet {
            self.held = 0;
            self.point_away(index);
        }
    }

    /// Chooses the scale, in units of 1/120.
    pub fn rescale(&mut self, index: usize, scale: u32) {
        let sheet = &mut self.surfaces[index];
        match &sheet.fractional {
            Some(fractional) => fractional.preferred_scale(scale),
            None => sheet.wl.preferred_buffer_scale((scale / 120) as i32),
        }
    }

    /// The popups that are open, the last one first.
    pub fn popups(&self) -> Vec<usize> {
        let popups = self.surfaces.iter().enumerate().rev();
        let popups = popups.filter(|(_, sheet)| sheet.exists && sheet.popup.is_some());
        popups.map(|(index, _)| index).collect()
    }

    /// Closes every popup, like a click on another application.
    pub fn dismiss(&mut self) {
        for index in self.popups() {
            self.surfaces[index].popup.as_ref().unwrap().popup_done();
        }
    }

    /// Where the window of a popup is on the desktop.
    pub fn window_of(&self, index: usize) -> Rect {
        let sheet = &self.surfaces[index];
        let [_, _, width, height] = sheet.geometry.unwrap();
        [sheet.at.0, sheet.at.1, width, height]
    }

    /// Says to a popup where it is. After this it has to draw.
    pub fn place(&mut self, index: usize) {
        self.serial += 1;
        let sheet = &self.surfaces[index];
        let parent = sheet.parent.clone();
        let parent = parent.map(|parent| self.sheet(&parent).at);
        let origin = parent.unwrap_or_default();
        let screen = self.screen;
        let sheet = &mut self.surfaces[index];
        let [x, y, width, height] = sheet.rules.place(origin, screen);
        sheet.at = (x, y);
        let popup = sheet.popup.as_ref().unwrap();
        popup.configure(x - origin.0, y - origin.1, width, height);
        sheet.sent.insert(self.serial);
        sheet.xdg.as_ref().unwrap().configure(self.serial);
    }

    /// Checks what a new popup, or one that moves, asks for.
    fn check_rules(&mut self, rules: &Rules, parent: Option<&WlSurface>, version: u32) {
        if version >= 3 && !rules.is_reactive {
            let why = "a popup that stays where it is when its window moves";
            self.mistakes.push(why.to_owned());
        }
        let (width, height) = rules.size;
        let [x, y, w, h] = rules.beside;
        if width < 1 || height < 1 || w < 1 || h < 1 {
            self.mistakes
                .push(format!("an incomplete positioner: {rules:?}"));
        }
        let Some(parent) = parent else {
            return;
        };
        let sheet = self.sheet(parent);
        let shown = sheet.shown_size;
        let [_, _, width, height] = sheet.geometry.unwrap_or([0, 0, shown.0, shown.1]);
        let is_mapped = sheet.exists && sheet.pictures > 0;
        if !is_mapped {
            self.mistakes
                .push("a popup of a window that is not shown".to_owned());
        }
        if x < 0 || y < 0 || x + w > width || y + h > height {
            let window = (width, height);
            self.mistakes.push(format!(
                "beside {:?} of a window of {window:?}",
                rules.beside
            ));
        }
    }

    /// The window that a popup belongs to in the end.
    fn window_below(&mut self, mut wl: WlSurface) -> WlSurface {
        while let Some(parent) = self.sheet(&wl).parent.clone() {
            wl = parent;
        }
        wl
    }

    /// Whether another popup that is open belongs to this surface.
    fn has_popups(&self, wl: &WlSurface) -> bool {
        let mut all = self.surfaces.iter();
        all.any(|sheet| {
            let is_alive = sheet.popup.as_ref().is_some_and(Resource::is_alive);
            is_alive && sheet.parent.as_ref() == Some(wl)
        })
    }

    /// Gives the keyboard to a surface, if there is one.
    fn give_keyboard(&mut self, wl: Option<WlSurface>) {
        if self.keyboards.is_empty() {
            return;
        }
        let find = |wl: &WlSurface| self.surfaces.iter().position(|sheet| sheet.wl == *wl);
        let old = self
            .typed
            .as_ref()
            .filter(|wl| wl.is_alive())
            .and_then(find);
        let new = wl.as_ref().and_then(find);
        if old != new {
            if let Some(old) = old {
                self.type_elsewhere(old);
            }
            if let Some(new) = new {
                self.type_into(new, &[]);
            }
        }
    }

    pub fn request_close(&mut self, index: usize) {
        self.surfaces[index].toplevel.as_ref().unwrap().close();
    }

    /// Shows the windows again, or hides them.
    pub fn hide(&mut self, is_hidden: bool) {
        self.is_hidden = is_hidden;
        if !is_hidden {
            for sheet in &mut self.surfaces {
                sheet.owes.drain(..).for_each(|callback| callback.done(0));
            }
        }
    }

    /// Says which devices there are.
    pub fn plug(&mut self, devices: Capability) {
        for seat in &self.seats {
            seat.capabilities(devices);
        }
    }

    fn serial(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }

    pub fn pointer(&self) -> &WlPointer {
        self.pointers.last().unwrap()
    }

    pub fn keyboard(&self) -> &WlKeyboard {
        self.keyboards.last().unwrap()
    }

    /// Moves the pointer onto a surface.
    pub fn point_at(&mut self, index: usize, x: f64, y: f64) {
        self.entered = self.serial();
        let wl = self.surfaces[index].wl.clone();
        self.pointer().enter(self.entered, &wl, x, y);
        self.pointed = Some(wl);
        self.pointer().frame();
    }

    pub fn point_away(&mut self, index: usize) {
        let serial = self.serial();
        self.pointer().leave(serial, &self.surfaces[index].wl);
        self.pointer().frame();
    }

    pub fn move_to(&self, x: f64, y: f64) {
        self.pointer().motion(0, x, y);
        self.pointer().frame();
    }

    /// Fingers move on a touchpad, at a time in milliseconds.
    pub fn swipe(&self, time: u32, by: f64) {
        self.slide(AxisSource::Finger, time, by);
    }

    /// The same for other devices without steps.
    pub fn slide(&self, source: AxisSource, time: u32, by: f64) {
        self.pointer().axis_source(source);
        self.pointer().axis(time, Axis::VerticalScroll, by);
        self.pointer().frame();
    }

    /// The fingers leave the touchpad.
    pub fn lift(&self, time: u32) {
        self.stop_sliding(AxisSource::Finger, time);
    }

    pub fn stop_sliding(&self, source: AxisSource, time: u32) {
        self.pointer().axis_source(source);
        self.pointer().axis_stop(time, Axis::VerticalScroll);
        self.pointer().frame();
    }

    pub fn button(&mut self, is_down: bool) {
        self.any_button(0x110, is_down);
    }

    pub fn any_button(&mut self, number: u32, is_down: bool) {
        let serial = self.serial();
        let state = match is_down {
            true => ButtonState::Pressed,
            false => ButtonState::Released,
        };
        self.held = match is_down {
            true => self.held + 1,
            false => self.held.saturating_sub(1),
        };
        if is_down {
            self.pressed = self
                .pointed
                .clone()
                .map(|wl| (serial, self.window_below(wl)));
            self.dragging.buttons.push(serial);
            if self.held == 1 {
                self.dragging.grip.clone_from(&self.pressed);
            }
        } else if self.held == 0 {
            self.dragging.grip = None;
        }
        self.pointer().button(serial, 0, number, state);
        self.pointer().frame();
    }

    /// Gives the keyboard to a surface. Some keys can be held already.
    pub fn type_into(&mut self, index: usize, held: &[u32]) {
        self.focus(index);
        self.hand_over(index, held);
    }

    /// Only says that input methods write into this surface now. There may be no keyboard.
    pub fn focus(&mut self, index: usize) {
        let wl = self.surfaces[index].wl.clone();
        self.write_into(Some(&wl));
    }

    /// The input method is gone.
    pub fn unfocus(&mut self) {
        self.write_into(None);
    }

    /// Only the keyboard.
    pub fn hand_over(&mut self, index: usize, held: &[u32]) {
        let serial = self.serial();
        let held = held.iter().flat_map(|key| key.to_ne_bytes()).collect();
        let wl = self.surfaces[index].wl.clone();
        self.keyboard().enter(serial, &wl, held);
        self.typed = Some(wl);
        self.modifiers(0, 0);
    }

    pub fn type_elsewhere(&mut self, index: usize) {
        let serial = self.serial();
        self.keyboard().leave(serial, &self.surfaces[index].wl);
        self.write_into(None);
        self.typed = None;
    }

    pub fn key(&mut self, key: u32, is_down: bool) {
        let serial = self.serial();
        let state = match is_down {
            true => KeyState::Pressed,
            false => KeyState::Released,
        };
        if is_down {
            self.pressed = self.typed.clone().map(|wl| (serial, self.window_below(wl)));
        }
        self.keyboard().key(serial, 0, key, state);
    }

    pub fn modifiers(&mut self, held: u32, layout: u32) {
        let serial = self.serial();
        self.keyboard().modifiers(serial, held, 0, 0, layout);
    }

    /// Gives back the buffers of a surface, except for the newest `keeps`.
    pub fn release(&mut self, index: usize, keeps: usize) {
        let sheet = &mut self.surfaces[index];
        while sheet.held.len() > keeps {
            let (buffer, pixels) = sheet.held.remove(0);
            if !buffer.is_alive() {
                continue;
            }
            if buffer.data::<Picture>().unwrap().read() != pixels {
                self.mistakes
                    .push("drew into a buffer that was in use".to_owned());
            }
            buffer.release();
        }
    }

    pub fn held(&self, index: usize) -> usize {
        self.surfaces[index].held.len()
    }

    fn commit(&mut self, wl: &WlSurface) {
        let (keeps, is_hidden) = (self.keeps, self.is_hidden);
        let index = self.surfaces.iter().position(|sheet| sheet.wl == *wl);
        let Some(index) = index else {
            return;
        };
        let sheet = &mut self.surfaces[index];
        sheet.commits += 1;
        let next = std::mem::take(&mut sheet.next);
        if let Some(size) = next.destination {
            sheet.shown_size = size;
        }
        sheet.scale = next.scale.unwrap_or(sheet.scale);
        sheet.is_opaque = next.is_opaque.unwrap_or(sheet.is_opaque);
        sheet.geometry = next.geometry.or(sheet.geometry);
        sheet.input = next.input.unwrap_or(sheet.input.take());
        sheet.blur = next.blur.unwrap_or(std::mem::take(&mut sheet.blur));
        let mut mistakes = Vec::new();
        let is_new = sheet.pictures == 0;
        if sheet.popup.is_some() && next.buffer.is_none() && sheet.sent.is_empty() && is_new {
            if sheet.parent.is_none() {
                match self.adopts {
                    Some(parent) => {
                        let parent = self.surfaces[parent].wl.clone();
                        self.surfaces[index].parent = Some(parent);
                    }
                    None => self.mistakes.push("a popup without a parent".to_owned()),
                }
            }
            self.place(index);
            return;
        }
        if let Some(Some(buffer)) = next.buffer {
            if !sheet.answered {
                mistakes.push("showed something before it had a size".to_owned());
            }
            if sheet.held.iter().any(|(held, _)| *held == buffer) {
                mistakes.push("showed a buffer again that is still in use".to_owned());
            }
            let picture = buffer.data::<Picture>().unwrap();
            let pixels = picture.read();
            let (width, height) = (picture.width, picture.height);
            if sheet.size != (width, height) {
                // Everything has to be damaged now. Red shows what is not.
                sheet.size = (width, height);
                sheet.screen = [0, 0, 255, 255].repeat((width * height) as usize);
            }
            if sheet.fractional.is_none() {
                sheet.shown_size = (width / sheet.scale, height / sheet.scale);
            }
            sheet.damaged = 0;
            for [left, top, w, h] in next.damage {
                let (right, bottom) = (left + w, top + h);
                if left < 0 || top < 0 || right > width || bottom > height || w < 1 || h < 1 {
                    mistakes.push(format!("impossible damage: {left} {top} {w} {h}"));
                    continue;
                }
                sheet.damaged += i64::from(w) * i64::from(h);
                for y in top..bottom {
                    let [from, to] = [left, right].map(|x| ((y * width + x) * 4) as usize);
                    sheet.screen[from..to].copy_from_slice(&pixels[from..to]);
                }
            }
            if sheet.damaged == 0 {
                mistakes.push("showed a picture without a change".to_owned());
            }
            sheet.pictures += 1;
            sheet.held.push((buffer, pixels));
        }
        sheet.owes.extend(next.callbacks);
        if sheet.owes.len() > 1 {
            mistakes.push("asked for a second callback before the first came".to_owned());
        }
        if !is_hidden {
            sheet.owes.drain(..).for_each(|callback| callback.done(0));
        }
        let sheet = &self.surfaces[index];
        if let Some([x, y, width, height]) = sheet.geometry {
            let (all_width, all_height) = sheet.shown_size;
            if x < 0 || y < 0 || x + width > all_width || y + height > all_height {
                mistakes.push(format!(
                    "a window outside of its picture: {:?}",
                    sheet.geometry
                ));
            }
        }
        let picture = sheet.shown_size;
        for [x, y, width, height] in sheet.input.iter().flatten() {
            if *x < 0 || *y < 0 || x + width > picture.0 || y + height > picture.1 {
                mistakes.push(format!("input outside of the picture: {:?}", sheet.input));
            }
        }
        let gets_keyboard = is_new && sheet.pictures == 1 && sheet.has_grab;
        self.mistakes.extend(mistakes);
        self.release(index, keeps);
        if gets_keyboard {
            self.give_keyboard(Some(wl.clone()));
        }
    }
}

/// A file without a name.
fn memory() -> OwnedFd {
    let directory = std::env::temp_dir();
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let number = COUNT.fetch_add(1, Ordering::Relaxed);
    let path = directory.join(format!("wadi-ui-keymap-{}-{number}", std::process::id()));
    let mut options = File::options();
    let file = options.read(true).write(true).create_new(true).open(&path);
    let file = file.unwrap();
    std::fs::remove_file(path).unwrap();
    file.into()
}

/// What a buffer consists of.
struct Picture {
    memory: Arc<File>,
    offset: i32,
    width: i32,
    height: i32,
}

impl Picture {
    fn read(&self) -> Vec<u8> {
        let mut pixels = vec![0; (self.width * self.height * 4) as usize];
        let file = &self.memory;
        file.read_exact_at(&mut pixels, self.offset as u64).unwrap();
        pixels
    }
}

/// Implements what an object does, with short names for what is needed.
macro_rules! serve {
    ($($object:ty, $data:ty, $request:ty: |$desk:ident, $own:ident, $what:ident, $with:ident, $init:ident| $body:expr;)*) => {$(
        impl Dispatch<$object, $data> for Desk {
            fn request(
                $desk: &mut Self,
                _: &Client,
                $own: &$object,
                $what: $request,
                $with: &$data,
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) {
                $body
            }
        }
    )*};
}

macro_rules! offer {
    ($($object:ty: |$new:ident| $body:expr;)*) => {$(
        impl GlobalDispatch<$object, ()> for Desk {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$object>,
                (): &(),
                init: &mut DataInit<'_, Self>,
            ) {
                let $new = init.init(resource, ());
                $body
            }
        }
    )*};
}

#[path = "dragging.rs"]
mod dragging;
#[path = "writing.rs"]
mod writing;
use dragging::Dragging;
pub use writing::Writing;

offer! {
    WlCompositor: |_new| {};
    WlShm: |shm| {
        shm.format(wl_shm::Format::Argb8888);
        shm.format(wl_shm::Format::Xrgb8888);
    };
    XdgWmBase: |_new| {};
    WpFractionalScaleManagerV1: |_new| {};
    WpViewporter: |_new| {};
    WpCursorShapeManagerV1: |_new| {};
    ZxdgOutputManagerV1: |_new| {};
    ZxdgDecorationManagerV1: |_new| {};
    XdgWmDialogV1: |_new| {};
    XdgActivationV1: |_new| {};
    ExtBackgroundEffectManagerV1: |effects| effects.capabilities(Effect::Blur);
}

impl GlobalDispatch<WlSeat, ()> for Desk {
    fn bind(
        desk: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlSeat>,
        (): &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let seat = init.init(resource, ());
        seat.capabilities(desk.devices);
        desk.seats.push(seat);
    }
}

impl GlobalDispatch<WlOutput, Screen> for Desk {
    fn bind(
        desk: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        screen: &Screen,
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(resource, screen.clone());
        let (width, height) = screen.pixels;
        let none = Subpixel::Unknown;
        let turn = match screen.is_turned {
            true => Transform::_90,
            false => Transform::Normal,
        };
        let (x, y) = screen.at;
        output.geometry(
            x,
            y,
            0,
            0,
            none,
            "Maker".to_owned(),
            "Model".to_owned(),
            turn,
        );
        output.mode(Mode::Current, width, height, 60_000);
        output.scale((f64::from(width) / f64::from(screen.size.0)).ceil() as i32);
        output.name(screen.name.to_owned());
        output.description(format!("The monitor {}", screen.name));
        output.done();
        let mut all = desk.monitors.iter_mut();
        if let Some(monitor) = all.find(|monitor| monitor.name == screen.name) {
            monitor.outputs.push(output);
        }
    }
}

type Covers = Arc<Mutex<Vec<Rect>>>;

/// What a positioner was told.
type Asked = Arc<Mutex<Rules>>;

fn boxes(region: &WlRegion) -> Vec<Rect> {
    region.data::<Covers>().unwrap().lock().unwrap().clone()
}

serve! {
    WlCompositor, (), wl_compositor::Request: |desk, _own, what, _with, init| match what {
        wl_compositor::Request::CreateSurface { id } => {
            let wl = init.init(id, ());
            desk.others.push(Sheet {
                wl,
                xdg: None,
                toplevel: None,
                popup: None,
                parent: None,
                owner: None,
                is_modal: false,
                decoration: None,
                wants_maximized: false,
                minimized: 0,
                states: Vec::new(),
                rules: Rules::default(),
                at: (0, 0),
                has_grab: false,
                geometry: None,
                input: None,
                blur: Vec::new(),
                moves: 0,
                wanted_monitor: None,
                fractional: None,
                title: String::new(),
                app_id: String::new(),
                min_size: (0, 0),
                max_size: (0, 0),
                wants_fullscreen: false,
                screen: Vec::new(),
                size: (0, 0),
                shown_size: (0, 0),
                scale: 1,
                is_opaque: false,
                damaged: 0,
                pictures: 0,
                commits: 0,
                exists: true,
                held: Vec::new(),
                sent: BTreeSet::new(),
                answered: false,
                owes: Vec::new(),
                next: Next::default(),
            });
        }
        wl_compositor::Request::CreateRegion { id } => {
            init.init(id, Covers::default());
        }
        _ => {}
    };
    WlRegion, Covers, wl_region::Request: |_desk, _own, what, covers, _init| {
        if let wl_region::Request::Add { x, y, width, height } = what {
            covers.lock().unwrap().push([x, y, width, height]);
        }
    };
    WlSurface, (), wl_surface::Request: |desk, own, what, _with, init| match what {
        wl_surface::Request::Attach { buffer, .. } => desk.sheet(own).next.buffer = Some(buffer),
        wl_surface::Request::DamageBuffer { x, y, width, height } => {
            desk.sheet(own).next.damage.push([x, y, width, height]);
        }
        wl_surface::Request::Damage { .. } => {
            desk.mistakes.push("damage in logical pixels".to_owned());
        }
        wl_surface::Request::Frame { callback } => {
            let callback = init.init(callback, ());
            desk.sheet(own).next.callbacks.push(callback);
        }
        wl_surface::Request::SetBufferScale { scale } => desk.sheet(own).next.scale = Some(scale),
        wl_surface::Request::SetOpaqueRegion { region } => {
            let boxes = region.map(|region| boxes(&region)).unwrap_or_default();
            let is_opaque = boxes.contains(&[0, 0, i32::MAX, i32::MAX]);
            desk.sheet(own).next.is_opaque = Some(is_opaque);
        }
        wl_surface::Request::SetInputRegion { region } => {
            let boxes = region.map(|region| boxes(&region));
            desk.sheet(own).next.input = Some(boxes);
        }
        wl_surface::Request::Commit => desk.commit(own),
        wl_surface::Request::Destroy => {
            let sheet = desk.sheet(own);
            sheet.exists = false;
            if sheet.toplevel.as_ref().is_some_and(Resource::is_alive) {
                desk.mistakes.push("destroyed the surface before its window".to_owned());
            }
            let sheet = desk.sheet(own);
            if sheet.popup.as_ref().is_some_and(Resource::is_alive) {
                desk.mistakes.push("destroyed the surface before its popup".to_owned());
            }
        }
        _ => {}
    };
    WlSeat, (), wl_seat::Request: |desk, _own, what, _with, init| match what {
        wl_seat::Request::GetPointer { id } => {
            let pointer = init.init(id, ());
            desk.pointers.push(pointer);
        }
        wl_seat::Request::GetKeyboard { id } => {
            let keyboard = init.init(id, ());
            let mut file = File::from(memory());
            // The end of the file is where others stopped to write. It has a zero at its end.
            file.write_all(keymap::KEYMAP.as_bytes()).unwrap();
            file.write_all(&[0]).unwrap();
            let size = keymap::KEYMAP.len() as u32 + 1;
            keyboard.keymap(KeymapFormat::XkbV1, file.as_fd(), size);
            keyboard.repeat_info(50, 100);
            desk.keyboards.push(keyboard);
        }
        _ => {}
    };
    WlPointer, (), wl_pointer::Request: |desk, own, what, _with, _init| match what {
        wl_pointer::Request::Release => desk.pointers.retain(|pointer| pointer != own),
        wl_pointer::Request::SetCursor { .. } => desk.cursors.push(Shape::Default),
        _ => {}
    };
    WlKeyboard, (), wl_keyboard::Request: |desk, own, what, _with, _init| {
        if let wl_keyboard::Request::Release = what {
            desk.keyboards.retain(|keyboard| keyboard != own);
        }
    };
    WpCursorShapeManagerV1, (), wp_cursor_shape_manager_v1::Request: |_desk, _own, what, _with, init| {
        if let wp_cursor_shape_manager_v1::Request::GetPointer { cursor_shape_device, .. } = what {
            init.init(cursor_shape_device, ());
        }
    };
    WpCursorShapeDeviceV1, (), wp_cursor_shape_device_v1::Request: |desk, _own, what, _with, _init| {
        if let wp_cursor_shape_device_v1::Request::SetShape { serial, shape } = what {
            if serial != desk.entered && !desk.is_hasty {
                desk.mistakes.push("chose a shape for an earlier visit of the pointer".to_owned());
            }
            desk.cursors.push(shape.into_result().unwrap());
        }
    };
    WlCallback, (), wl_callback::Request: |_desk, _own, _what, _with, _init| {};
    WlShm, (), wl_shm::Request: |desk, _own, what, _with, init| {
        if let wl_shm::Request::CreatePool { id, fd, .. } = what {
            desk.pools += 1;
            init.init(id, Arc::new(File::from(fd)));
        }
    };
    WlShmPool, Arc<File>, wl_shm_pool::Request: |desk, _own, what, memory, init| {
        if let wl_shm_pool::Request::CreateBuffer { id, offset, width, height, stride, format } = what {
            if stride != width * 4 || format != WEnum::Value(wl_shm::Format::Argb8888) {
                desk.mistakes.push(format!("unexpected buffer: {stride} {format:?}"));
            }
            let memory = Arc::clone(memory);
            init.init(id, Picture { memory, offset, width, height });
        }
    };
    WlBuffer, Picture, wl_buffer::Request: |_desk, _own, _what, _with, _init| {};
    XdgWmBase, (), xdg_wm_base::Request: |desk, _own, what, _with, init| match what {
        xdg_wm_base::Request::GetXdgSurface { id, surface } => {
            let xdg = init.init(id, surface.clone());
            let at = desk.others.iter().position(|sheet| sheet.wl == surface).unwrap();
            let mut sheet = desk.others.remove(at);
            sheet.xdg = Some(xdg);
            desk.surfaces.push(sheet);
        }
        xdg_wm_base::Request::CreatePositioner { id } => {
            init.init(id, Asked::default());
        }
        _ => {}
    };
    XdgSurface, WlSurface, xdg_surface::Request: |desk, _own, what, wl, init| match what {
        xdg_surface::Request::GetToplevel { id } => {
            let toplevel = init.init(id, wl.clone());
            desk.sheet(wl).toplevel = Some(toplevel);
        }
        xdg_surface::Request::GetPopup { id, parent, positioner } => {
            let popup = init.init(id, wl.clone());
            let rules = positioner.data::<Asked>().unwrap().lock().unwrap().clone();
            let parent = parent.map(|parent| parent.data::<WlSurface>().unwrap().clone());
            desk.check_rules(&rules, parent.as_ref(), popup.version());
            let sheet = desk.sheet(wl);
            sheet.popup = Some(popup);
            sheet.parent = parent;
            sheet.rules = rules;
        }
        xdg_surface::Request::SetWindowGeometry { x, y, width, height } => {
            desk.sheet(wl).next.geometry = Some([x, y, width, height]);
        }
        xdg_surface::Request::AckConfigure { serial } => {
            let sheet = desk.sheet(wl);
            sheet.answered = true;
            if !sheet.sent.remove(&serial) {
                desk.mistakes.push(format!("answered to {serial}, which was never sent"));
            }
        }
        _ => {}
    };
    XdgToplevel, WlSurface, xdg_toplevel::Request: |desk, _own, what, wl, _init| {
        if matches!(what, xdg_toplevel::Request::Destroy) && desk.has_popups(wl) {
            desk.mistakes.push("destroyed a window before its popups".to_owned());
        }
        let has_dialogs = desk.surfaces.iter().any(|sheet| {
            let is_alive = sheet.toplevel.as_ref().is_some_and(Resource::is_alive);
            is_alive && sheet.owner.as_ref() == Some(wl)
        });
        if matches!(what, xdg_toplevel::Request::Destroy) && has_dialogs {
            desk.mistakes.push("destroyed a window before its dialogs".to_owned());
        }
        match &what {
            xdg_toplevel::Request::Move { serial, .. } => desk.drag(wl, *serial, None),
            xdg_toplevel::Request::Resize { serial, edges, .. } => {
                desk.drag(wl, *serial, Some(edges.into_result().unwrap()));
            }
            xdg_toplevel::Request::ShowWindowMenu { serial, x, y, .. } => {
                if desk.check_press(wl, *serial, "opened the menu of a window") {
                    let index = desk.surfaces.iter().position(|sheet| sheet.wl == *wl);
                    desk.menus.push((index.unwrap(), (*x, *y)));
                }
            }
            xdg_toplevel::Request::SetParent { parent: Some(parent) } => {
                let parent = parent.data::<WlSurface>().unwrap().clone();
                desk.sheet(wl).owner = Some(parent);
            }
            _ => {}
        }
        let sheet = desk.sheet(wl);
        match what {
            xdg_toplevel::Request::SetMaximized => sheet.wants_maximized = true,
            xdg_toplevel::Request::UnsetMaximized => sheet.wants_maximized = false,
            xdg_toplevel::Request::SetMinimized => sheet.minimized += 1,
            xdg_toplevel::Request::SetTitle { title } => sheet.title = title,
            xdg_toplevel::Request::SetAppId { app_id } => sheet.app_id = app_id,
            xdg_toplevel::Request::SetMinSize { width, height } => sheet.min_size = (width, height),
            xdg_toplevel::Request::SetMaxSize { width, height } => sheet.max_size = (width, height),
            xdg_toplevel::Request::SetFullscreen { output } => {
                sheet.wants_fullscreen = true;
                let name = output.map(|output| output.data::<Screen>().unwrap().name.to_owned());
                sheet.wanted_monitor = name;
            }
            xdg_toplevel::Request::UnsetFullscreen => sheet.wants_fullscreen = false,
            _ => {}
        }
    };
    ZxdgDecorationManagerV1, (), zxdg_decoration_manager_v1::Request: |desk, _own, what, _with, init| {
        if let zxdg_decoration_manager_v1::Request::GetToplevelDecoration { id, toplevel } = what {
            let wl = toplevel.data::<WlSurface>().unwrap().clone();
            let decoration = init.init(id, wl.clone());
            let sheet = desk.sheet(&wl);
            if sheet.commits > 0 {
                desk.mistakes.push("asked for a title bar too late".to_owned());
            }
            desk.sheet(&wl).decoration = Some(decoration);
        }
    };
    ZxdgToplevelDecorationV1, WlSurface, zxdg_toplevel_decoration_v1::Request:
        |desk, own, what, wl, _init| match what {
            zxdg_toplevel_decoration_v1::Request::SetMode { mode } => {
                own.configure(mode.into_result().unwrap());
            }
            zxdg_toplevel_decoration_v1::Request::Destroy => {
                let sheet = desk.sheet(wl);
                if !sheet.toplevel.as_ref().is_some_and(Resource::is_alive) {
                    desk.mistakes.push("destroyed a window before its title bar".to_owned());
                }
            }
            _ => {}
        };
    XdgWmDialogV1, (), xdg_wm_dialog_v1::Request: |_desk, _own, what, _with, init| {
        if let xdg_wm_dialog_v1::Request::GetXdgDialog { id, toplevel } = what {
            init.init(id, toplevel.data::<WlSurface>().unwrap().clone());
        }
    };
    XdgDialogV1, WlSurface, xdg_dialog_v1::Request: |desk, _own, what, wl, _init| match what {
        xdg_dialog_v1::Request::SetModal => desk.sheet(wl).is_modal = true,
        xdg_dialog_v1::Request::UnsetModal => desk.sheet(wl).is_modal = false,
        _ => {}
    };
    XdgActivationV1, (), xdg_activation_v1::Request: |desk, _own, what, _with, init| match what {
        xdg_activation_v1::Request::GetActivationToken { id } => {
            init.init(id, Mutex::new(None::<u32>));
        }
        xdg_activation_v1::Request::Activate { token, surface } => {
            let index = desk.surfaces.iter().position(|sheet| sheet.wl == surface);
            desk.forward.push((index.unwrap(), token));
        }
        _ => {}
    };
    XdgActivationTokenV1, Mutex<Option<u32>>, xdg_activation_token_v1::Request:
        |desk, own, what, serial, _init| match what {
            xdg_activation_token_v1::Request::SetSerial { serial: new, .. } => {
                *serial.lock().unwrap() = Some(new);
            }
            xdg_activation_token_v1::Request::Commit => {
                desk.tokens += 1;
                let last = desk.pressed.as_ref().map(|(serial, _)| *serial);
                let is_right = last.is_some() && *serial.lock().unwrap() == last;
                let kind = if is_right { "after a press" } else { "from nobody" };
                own.done(format!("{kind} {}", desk.tokens));
            }
            _ => {}
        };
    XdgPositioner, Asked, xdg_positioner::Request: |_desk, _own, what, rules, _init| {
        rules.lock().unwrap().learn(what);
    };
    XdgPopup, WlSurface, xdg_popup::Request: |desk, own, what, wl, _init| match what {
        xdg_popup::Request::Grab { serial, .. } => {
            let parent = desk.sheet(wl).parent.clone();
            let sheet = parent.as_ref().map(|parent| desk.sheet(parent));
            // Only the first popup of a chain has a parent without one.
            if sheet.is_some_and(|sheet| sheet.popup.is_some() && !sheet.has_grab) {
                desk.mistakes.push("a grab, but the popup below has none".to_owned());
            }
            let mut open = desk.surfaces.iter().rev();
            let is_open = |sheet: &&Sheet| {
                let is_alive = sheet.popup.as_ref().is_some_and(Resource::is_alive);
                is_alive && sheet.has_grab && sheet.wl != *wl
            };
            let top = open.find(is_open).map(|sheet| sheet.wl.clone());
            if top.is_some() && top != parent {
                desk.mistakes.push("a grab beside of another menu".to_owned());
            }
            // Some compositors are as strict as this.
            let window = desk.window_below(wl.clone());
            if desk.pressed != Some((serial, window)) {
                own.popup_done();
                return;
            }
            let sheet = desk.sheet(wl);
            sheet.has_grab = true;
            if sheet.commits > 0 {
                desk.mistakes.push("a grab after the first commit".to_owned());
            }
        }
        xdg_popup::Request::Reposition { positioner, token } => {
            let rules = positioner.data::<Asked>().unwrap().lock().unwrap().clone();
            let parent = desk.sheet(wl).parent.clone();
            desk.check_rules(&rules, parent.as_ref(), own.version());
            let sheet = desk.sheet(wl);
            sheet.rules = rules;
            sheet.moves += 1;
            own.repositioned(token);
            let index = desk.surfaces.iter().position(|sheet| sheet.wl == *wl);
            desk.place(index.unwrap());
        }
        xdg_popup::Request::Destroy => {
            if desk.has_popups(wl) {
                desk.mistakes.push("destroyed a popup that was not the last one".to_owned());
            }
            let sheet = desk.sheet(wl);
            let parent = sheet.parent.clone().filter(|_| sheet.has_grab);
            sheet.exists = false;
            if parent.is_some() {
                desk.give_keyboard(parent);
                // Some compositors let each press open menus only once.
                if !desk.surfaces.iter().any(|sheet| sheet.exists && sheet.has_grab) {
                    desk.pressed = None;
                }
            }
        }
        _ => {}
    };
    WlOutput, Screen, wl_output::Request: |_desk, _own, _what, _with, _init| {};
    ZxdgOutputManagerV1, (), zxdg_output_manager_v1::Request: |_desk, _own, what, _with, init| {
        if let zxdg_output_manager_v1::Request::GetXdgOutput { id, output } = what {
            let xdg = init.init(id, ());
            let screen = output.data::<Screen>().unwrap();
            xdg.logical_position(screen.at.0, screen.at.1);
            xdg.logical_size(screen.size.0, screen.size.1);
            output.done();
        }
    };
    ZxdgOutputV1, (), zxdg_output_v1::Request: |_desk, _own, _what, _with, _init| {};
    ExtBackgroundEffectManagerV1, (), ext_background_effect_manager_v1::Request:
        |_desk, _own, what, _with, init| {
            if let ext_background_effect_manager_v1::Request::GetBackgroundEffect { id, surface } =
                what
            {
                init.init(id, surface);
            }
        };
    ExtBackgroundEffectSurfaceV1, WlSurface, ext_background_effect_surface_v1::Request:
        |desk, _own, what, wl, _init| match what {
            ext_background_effect_surface_v1::Request::SetBlurRegion { region } => {
                let boxes = region.map(|region| boxes(&region)).unwrap_or_default();
                desk.sheet(wl).next.blur = Some(boxes);
            }
            ext_background_effect_surface_v1::Request::Destroy => {
                desk.sheet(wl).next.blur = Some(Vec::new());
            }
            _ => {}
        };
    WpFractionalScaleManagerV1, (), wp_fractional_scale_manager_v1::Request:
        |desk, _own, what, _with, init| {
            if let wp_fractional_scale_manager_v1::Request::GetFractionalScale { id, surface } = what {
                let fractional = init.init(id, ());
                desk.sheet(&surface).fractional = Some(fractional);
            }
        };
    WpFractionalScaleV1, (), wp_fractional_scale_v1::Request: |_desk, _own, _what, _with, _init| {};
    WpViewporter, (), wp_viewporter::Request: |_desk, _own, what, _with, init| {
        if let wp_viewporter::Request::GetViewport { id, surface } = what {
            init.init(id, surface);
        }
    };
    WpViewport, WlSurface, wp_viewport::Request: |desk, _own, what, wl, _init| {
        if let wp_viewport::Request::SetDestination { width, height } = what {
            desk.sheet(wl).next.destination = Some((width, height));
        }
    };
}
