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

pub use wayland_protocols::wp::cursor_shape::v1::server::wp_cursor_shape_device_v1::Shape;
use wayland_protocols::wp::cursor_shape::v1::server::{
    wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1},
};
use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::viewporter::server::{
    wp_viewport::{self, WpViewport},
    wp_viewporter::{self, WpViewporter},
};
use wayland_protocols::xdg::shell::server::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{self, XdgPositioner},
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
pub use wayland_server::protocol::wl_seat::Capability;
use wayland_server::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::{self, WlCompositor},
    wl_keyboard::{self, KeyState, KeymapFormat, WlKeyboard},
    wl_pointer::{self, ButtonState, WlPointer},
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

/// What the compositor offers.
#[derive(Clone, Copy, Debug)]
pub struct Offer {
    pub compositor: u32,
    pub shm: bool,
    pub windows: bool,
    pub fractional: bool,
    /// Somebody with a pointer and a keyboard.
    pub seat: bool,
    /// The compositor knows the shapes of pointers by name.
    pub shapes: bool,
}

pub const EVERYTHING: Offer = Offer {
    compositor: 6,
    shm: true,
    windows: true,
    fractional: true,
    seat: true,
    shapes: true,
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
    /// What windows did wrong.
    pub mistakes: Vec<String>,
    /// How often memory was handed over.
    pub pools: usize,
    /// The number of requests of clients.
    pub requests: usize,
    serial: u32,
    seats: Vec<WlSeat>,
    pub pointers: Vec<WlPointer>,
    pub keyboards: Vec<WlKeyboard>,
    /// The shapes that windows chose for the pointer.
    pub cursors: Vec<Shape>,
    /// The number of the last `enter`, which a shape has to name.
    entered: u32,
}

/// A surface.
pub struct Sheet {
    pub wl: WlSurface,
    xdg: Option<XdgSurface>,
    pub toplevel: Option<XdgToplevel>,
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
}

/// The states of a window.
pub const FULLSCREEN: u32 = 2;
pub const ACTIVATED: u32 = 4;

impl Compositor {
    /// Starts a compositor, and returns the other end of the connection.
    pub fn new(offer: Offer) -> (Self, UnixStream) {
        let display = Display::<Desk>::new().unwrap();
        let mut handle = display.handle();
        handle.create_global::<Desk, WlCompositor, ()>(offer.compositor, ());
        if offer.shm {
            handle.create_global::<Desk, WlShm, ()>(1, ());
        }
        if offer.windows {
            handle.create_global::<Desk, XdgWmBase, ()>(6, ());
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
        let (ours, theirs) = UnixStream::pair().unwrap();
        let client = handle.insert_client(ours, Arc::new(())).unwrap();
        let desk = Desk {
            surfaces: Vec::new(),
            others: Vec::new(),
            is_hidden: false,
            keeps: 0,
            mistakes: Vec::new(),
            pools: 0,
            requests: 0,
            serial: 0,
            seats: Vec::new(),
            pointers: Vec::new(),
            keyboards: Vec::new(),
            cursors: Vec::new(),
            entered: 0,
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
        let states = states
            .iter()
            .flat_map(|state| state.to_ne_bytes())
            .collect();
        let toplevel = sheet.toplevel.as_ref().unwrap();
        toplevel.configure(width, height, states);
        sheet.sent.insert(self.serial);
        sheet.xdg.as_ref().unwrap().configure(self.serial);
    }

    /// Chooses the scale, in units of 1/120.
    pub fn rescale(&mut self, index: usize, scale: u32) {
        let sheet = &mut self.surfaces[index];
        match &sheet.fractional {
            Some(fractional) => fractional.preferred_scale(scale),
            None => sheet.wl.preferred_buffer_scale((scale / 120) as i32),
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
        let wl = &self.surfaces[index].wl;
        self.pointer().enter(self.entered, wl, x, y);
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

    pub fn button(&mut self, is_down: bool) {
        let serial = self.serial();
        let state = match is_down {
            true => ButtonState::Pressed,
            false => ButtonState::Released,
        };
        self.pointer().button(serial, 0, 0x110, state);
        self.pointer().frame();
    }

    /// Gives the keyboard to a surface. Some keys can be held already.
    pub fn type_into(&mut self, index: usize, held: &[u32]) {
        let serial = self.serial();
        let held = held.iter().flat_map(|key| key.to_ne_bytes()).collect();
        let wl = &self.surfaces[index].wl;
        self.keyboard().enter(serial, wl, held);
        self.modifiers(0, 0);
    }

    pub fn type_elsewhere(&mut self, index: usize) {
        let serial = self.serial();
        self.keyboard().leave(serial, &self.surfaces[index].wl);
    }

    pub fn key(&mut self, key: u32, is_down: bool) {
        let serial = self.serial();
        let state = match is_down {
            true => KeyState::Pressed,
            false => KeyState::Released,
        };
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
        let mut mistakes = Vec::new();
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
        self.mistakes.extend(mistakes);
        self.release(index, keeps);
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
        seat.capabilities(Capability::Pointer | Capability::Keyboard);
        desk.seats.push(seat);
    }
}

/// Whether a region covers everything.
type Covers = Arc<Mutex<bool>>;

serve! {
    WlCompositor, (), wl_compositor::Request: |desk, _own, what, _with, init| match what {
        wl_compositor::Request::CreateSurface { id } => {
            let wl = init.init(id, ());
            desk.others.push(Sheet {
                wl,
                xdg: None,
                toplevel: None,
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
        if let wl_region::Request::Add { width, height, .. } = what {
            *covers.lock().unwrap() = width == i32::MAX && height == i32::MAX;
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
            let covers = region.map(|region| *region.data::<Covers>().unwrap().lock().unwrap());
            desk.sheet(own).next.is_opaque = Some(covers.unwrap_or(false));
        }
        wl_surface::Request::Commit => desk.commit(own),
        wl_surface::Request::Destroy => {
            let sheet = desk.sheet(own);
            sheet.exists = false;
            if sheet.toplevel.as_ref().is_some_and(Resource::is_alive) {
                desk.mistakes.push("destroyed the surface before its window".to_owned());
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
            if serial != desk.entered {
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
            init.init(id, ());
        }
        _ => {}
    };
    XdgSurface, WlSurface, xdg_surface::Request: |desk, _own, what, wl, init| match what {
        xdg_surface::Request::GetToplevel { id } => {
            let toplevel = init.init(id, wl.clone());
            desk.sheet(wl).toplevel = Some(toplevel);
        }
        xdg_surface::Request::GetPopup { id, .. } => {
            init.init(id, wl.clone());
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
        let sheet = desk.sheet(wl);
        match what {
            xdg_toplevel::Request::SetTitle { title } => sheet.title = title,
            xdg_toplevel::Request::SetAppId { app_id } => sheet.app_id = app_id,
            xdg_toplevel::Request::SetMinSize { width, height } => sheet.min_size = (width, height),
            xdg_toplevel::Request::SetMaxSize { width, height } => sheet.max_size = (width, height),
            xdg_toplevel::Request::SetFullscreen { .. } => sheet.wants_fullscreen = true,
            xdg_toplevel::Request::UnsetFullscreen => sheet.wants_fullscreen = false,
            _ => {}
        }
    };
    XdgPositioner, (), xdg_positioner::Request: |_desk, _own, _what, _with, _init| {};
    XdgPopup, WlSurface, xdg_popup::Request: |_desk, _own, _what, _with, _init| {};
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
