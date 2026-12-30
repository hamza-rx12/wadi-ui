//! The pointers and keyboards of the people in front of the computer.

use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, CursorIcon, PointerEvent, PointerEventKind,
    PointerHandler, ThemeSpec, ThemedPointer,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use wadi_ui_core::{Button, Cursor, Input, Scroll, TextInput};
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_keyboard::{self, KeyState, KeymapFormat, WlKeyboard};
use wayland_client::protocol::wl_pointer::{AxisSource, WlPointer};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle, WEnum};

use crate::clipboard::Devices;
use crate::connection::State;
use crate::keyboard::{Keys, Layouts};
use crate::method::Method;
use crate::offers::Offer;
use crate::{Event, SurfaceId};

/// Everything that somebody uses. Most sessions have one seat, and every seat has the same
/// rights here.
pub(crate) struct Seats {
    pub(crate) known: SeatState,
    /// Makes the surfaces for pointers, if the compositor does not know shapes by name.
    pub(crate) compositor: CompositorState,
    seats: Vec<Seat>,
    /// With it, popups may take the keyboard.
    pub(crate) last_press: Option<Press>,
    /// The same as a number, for texts that somebody copies. It stays when a menu closes.
    last_serial: Option<(WlSeat, u32)>,
}

/// The last button or key that went down.
pub(crate) struct Press {
    pub(crate) seat: WlSeat,
    pub(crate) serial: u32,
    /// The window on which it was, or the one to which the popup belongs on which it was.
    pub(crate) window: SurfaceId,
}

struct Seat {
    wl: WlSeat,
    devices: Devices,
    method: Option<Method>,
    pointer: Option<Mouse>,
    keyboard: Option<Keyboard>,
}

struct Mouse {
    pointer: ThemedPointer,
    /// The surface that the pointer is over.
    on: Option<SurfaceId>,
    /// The compositor forgets it whenever the pointer enters a surface.
    cursor: Option<CursorIcon>,
    /// The pointer is on the edge that changes the size of a window. The application does not know.
    is_on_edge: bool,
    /// How many buttons went down inside of the window, and the number of the first one.
    held: u32,
    first: u32,
}

impl Mouse {
    fn show(&mut self, connection: &Connection, icon: CursorIcon) {
        if self.cursor != Some(icon) {
            self.cursor = Some(icon);
            // A theme without this shape is no reason to stop. The old one stays.
            let _ = self.pointer.set_cursor(connection, icon);
        }
    }

    fn leave(&mut self) {
        self.on = None;
        self.is_on_edge = false;
        self.held = 0;
    }
}

struct Keyboard {
    wl: WlKeyboard,
    keys: Keys,
    /// The surface that has the keyboard.
    on: Option<SurfaceId>,
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        if self.wl.version() >= wl_keyboard::REQ_RELEASE_SINCE {
            self.wl.release();
        }
    }
}

impl Seats {
    pub(crate) fn new(known: SeatState, compositor: CompositorState) -> Self {
        Self {
            known,
            compositor,
            seats: Vec::new(),
            last_press: None,
            last_serial: None,
        }
    }

    /// The clipboards of whoever used the computer last, and the number of what they did.
    pub(crate) fn last_devices(&self) -> Option<(&Devices, u32)> {
        let (wl, serial) = self.last_serial.as_ref()?;
        let seat = self.seats.iter().find(|seat| seat.wl == *wl)?;
        Some((&seat.devices, *serial))
    }

    /// A surface is about to go. The compositor does not say so for pointers and keyboards.
    pub(crate) fn forget(&mut self, surface: SurfaceId) {
        for seat in &mut self.seats {
            if let Some(mouse) = &mut seat.pointer
                && mouse.on == Some(surface)
            {
                mouse.leave();
            }
            if let Some(keyboard) = &mut seat.keyboard
                && keyboard.on == Some(surface)
            {
                keyboard.on = None;
                keyboard.keys.leave();
            }
            if let Some(method) = &mut seat.method {
                method.forget(surface);
            }
        }
    }

    pub(crate) fn methods(&mut self) -> impl Iterator<Item = &mut Method> {
        let seats = self.seats.iter_mut();
        seats.filter_map(|seat| seat.method.as_mut())
    }

    /// Says to everybody who types on a surface which field is in use.
    pub(crate) fn set_text_input(&mut self, on: SurfaceId, input: Option<&TextInput>) {
        for method in self.methods() {
            method.tell(on, input);
        }
    }

    /// Another application copied something, or nothing is there any more.
    pub(crate) fn set_copied(&mut self, device: &WlDataDevice, offer: Option<Offer>) {
        let mut all = self.seats.iter_mut().map(|seat| &mut seat.devices);
        if let Some(devices) = all.find(|devices| devices.has(device)) {
            devices.set_copied(offer);
        }
    }

    /// The clipboards of whoever holds a button on a surface, and the number of that button. A key that
    /// went down later does not count for a drag.
    pub(crate) fn holding(&self, on: SurfaceId) -> Option<(&Devices, u32)> {
        self.seats.iter().find_map(|seat| {
            let mouse = seat.pointer.as_ref()?;
            let is_held = mouse.on == Some(on) && mouse.held > 0;
            is_held.then_some((&seat.devices, mouse.first))
        })
    }

    /// The buttons that are held on a surface belong to the compositor now.
    pub(crate) fn let_go(&mut self, on: SurfaceId) {
        let mice = self.seats.iter_mut().flat_map(|seat| &mut seat.pointer);
        mice.filter(|mouse| mouse.on == Some(on))
            .for_each(|mouse| mouse.held = 0);
    }

    /// Changes the shape of every pointer over a surface.
    pub(crate) fn set_cursor(&mut self, connection: &Connection, on: SurfaceId, cursor: Cursor) {
        let mice = self
            .seats
            .iter_mut()
            .filter_map(|seat| seat.pointer.as_mut());
        for mouse in mice.filter(|mouse| mouse.on == Some(on) && !mouse.is_on_edge) {
            mouse.show(connection, icon(cursor));
        }
    }

    fn keyboards(&mut self) -> impl Iterator<Item = &mut Keyboard> {
        let seats = self.seats.iter_mut();
        seats.filter_map(|seat| seat.keyboard.as_mut())
    }

    /// When a held key counts again.
    pub(crate) fn next_repeat(&self) -> Option<Instant> {
        let keyboards = self.seats.iter().filter_map(|seat| seat.keyboard.as_ref());
        keyboards.filter_map(|board| board.keys.repeat.due()).min()
    }

    /// The keys that count again now.
    pub(crate) fn repeat(&mut self, now: Instant) -> Vec<Event> {
        let repeat = |board: &mut Keyboard| {
            let (on, input) = (board.on?, board.keys.take_repeat(now)?);
            Some(Event::Input(on, input))
        };
        self.keyboards().filter_map(repeat).collect()
    }

    fn seat(&mut self, wl: &WlSeat) -> Option<&mut Seat> {
        self.seats.iter_mut().find(|seat| seat.wl == *wl)
    }
}

impl State {
    /// The seats that were there before this program.
    pub(crate) fn add_seats(&mut self, queue: &QueueHandle<Self>) {
        for wl in self.seats.known.seats() {
            self.add_seat(queue, wl);
        }
    }

    /// A compositor may only say once which window has the focus, so this does not wait for a
    /// keyboard. An input method does not need one either.
    fn add_seat(&mut self, queue: &QueueHandle<Self>, wl: WlSeat) {
        if self.seats.seat(&wl).is_some() {
            return;
        }
        let writing = self.writing.as_ref();
        self.seats.seats.push(Seat {
            devices: self.clipboards.devices(queue, &wl),
            method: writing.map(|all| Method::new(all, queue, &wl)),
            wl,
            pointer: None,
            keyboard: None,
        });
    }
}

/// What a pointer or a keyboard leaves behind when it goes away.
fn end(on: Option<SurfaceId>, input: Input) -> Option<Event> {
    on.map(|on| Event::Input(on, input))
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats.known
    }

    fn new_seat(&mut self, _: &Connection, queue: &QueueHandle<Self>, wl: WlSeat) {
        self.add_seat(queue, wl);
    }

    fn new_capability(
        &mut self,
        _: &Connection,
        queue: &QueueHandle<Self>,
        wl: WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Pointer => {
                let surface = self.seats.compositor.create_surface(queue);
                let shm = self.shm.wl_shm();
                let theme = ThemeSpec::System;
                let known = &mut self.seats.known;
                let pointer =
                    known.get_pointer_with_theme::<_, ()>(queue, &wl, shm, surface, theme);
                if let Some(seat) = self.seats.seat(&wl) {
                    seat.pointer = pointer.ok().map(|pointer| Mouse {
                        pointer,
                        on: None,
                        cursor: None,
                        is_on_edge: false,
                        held: 0,
                        first: 0,
                    });
                }
            }
            Capability::Keyboard => {
                if let Some(seat) = self.seats.seat(&wl) {
                    seat.keyboard = Some(Keyboard {
                        wl: wl.get_keyboard(queue, Typed),
                        keys: Keys::default(),
                        on: None,
                    });
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        wl: WlSeat,
        capability: Capability,
    ) {
        let Some(seat) = self.seats.seat(&wl) else {
            return;
        };
        let event = match capability {
            Capability::Pointer => {
                let mouse = seat.pointer.take();
                end(mouse.and_then(|mouse| mouse.on), Input::PointerLeave)
            }
            Capability::Keyboard => {
                let keyboard = seat.keyboard.take();
                end(keyboard.and_then(|board| board.on), Input::Active(false))
            }
            _ => None,
        };
        self.events.extend(event);
    }

    fn remove_seat(&mut self, connection: &Connection, queue: &QueueHandle<Self>, wl: WlSeat) {
        for capability in [Capability::Pointer, Capability::Keyboard] {
            self.remove_capability(connection, queue, wl.clone(), capability);
        }
        self.seats.seats.retain(|seat| seat.wl != wl);
        let press = &mut self.seats.last_press;
        press.take_if(|press| press.seat == wl);
        let serial = &mut self.seats.last_serial;
        serial.take_if(|(seat, _)| *seat == wl);
    }
}

impl PointerHandler for State {
    fn pointer_frame(
        &mut self,
        connection: &Connection,
        _: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let id = self.id(&event.surface);
            let window = id.and_then(|id| self.window_of(id));
            let edge = id.and_then(|id| self.edge_at(id, event.position));
            let mut mice = self.seats.seats.iter_mut();
            let mouse = mice.find_map(|seat| {
                let mouse = seat.pointer.as_mut()?;
                let is_it = mouse.pointer.pointer() == pointer;
                is_it.then_some((mouse, &seat.wl, &mut seat.keyboard))
            });
            let (Some(id), Some((mouse, seat, board))) = (id, mouse) else {
                continue;
            };
            if let (PointerEventKind::Press { .. }, Some(board)) = (&event.kind, board) {
                // An accent was meant for the place that had the focus.
                board.keys.compose.stop();
            }
            if let (PointerEventKind::Press { serial, .. }, Some(window)) = (&event.kind, window) {
                let seat = seat.clone();
                self.seats.last_serial = Some((seat.clone(), *serial));
                self.seats.last_press = Some(Press {
                    seat,
                    serial: *serial,
                    window,
                });
            }
            if let PointerEventKind::Enter { .. } = event.kind {
                mouse.leave();
                mouse.on = Some(id);
                mouse.cursor = None;
            }
            // While a button is held, everything belongs to the place where it went down.
            let edge = edge.filter(|_| mouse.held == 0);
            if let Some((edge, icon)) = edge {
                match event.kind {
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                        let was_inside = !std::mem::replace(&mut mouse.is_on_edge, true);
                        mouse.show(connection, icon);
                        if was_inside {
                            self.events.push(Event::Input(id, Input::PointerLeave));
                        }
                        continue;
                    }
                    PointerEventKind::Press { button, serial, .. } if button == BTN_LEFT => {
                        let seat = seat.clone();
                        self.start_resize(id, edge, &seat, serial);
                        continue;
                    }
                    PointerEventKind::Leave { .. } => {}
                    _ => continue,
                }
            }
            let (x, y) = event.position;
            let input = match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    mouse.is_on_edge = false;
                    Input::PointerMove { x, y }
                }
                PointerEventKind::Leave { .. } => {
                    mouse.leave();
                    Input::PointerLeave
                }
                PointerEventKind::Press {
                    button,
                    time,
                    serial,
                } => {
                    if mouse.held == 0 {
                        mouse.first = serial;
                    }
                    mouse.held += 1;
                    Input::ButtonDown(name(button), Duration::from_millis(time.into()))
                }
                PointerEventKind::Release { button, .. } => {
                    mouse.held = mouse.held.saturating_sub(1);
                    Input::ButtonUp(name(button))
                }
                PointerEventKind::Axis {
                    time,
                    horizontal,
                    vertical,
                    source,
                } => {
                    let time = Duration::from_millis(time.into());
                    let scroll = Scroll {
                        x: horizontal.absolute as f32,
                        y: vertical.absolute as f32,
                        steps_x: steps(&horizontal),
                        steps_y: steps(&vertical),
                        time: Duration::ZERO,
                    };
                    match scroll == Scroll::default() {
                        false => Input::Scroll(Scroll { time, ..scroll }),
                        // Only fingers let go of something that goes on alone.
                        true if source == Some(AxisSource::Finger) => Input::ScrollEnd(time),
                        true => continue,
                    }
                }
            };
            self.events.push(Event::Input(id, input));
        }
    }
}

fn name(button: u32) -> Button {
    match button {
        BTN_LEFT => Button::Primary,
        BTN_RIGHT => Button::Secondary,
        BTN_MIDDLE => Button::Middle,
        other => Button::Other(other),
    }
}

/// Newer compositors send fine steps, and older ones whole steps.
fn steps(scroll: &AxisScroll) -> f32 {
    match scroll.value120 {
        0 => scroll.discrete as f32,
        fine => fine as f32 / 120.0,
    }
}

fn icon(cursor: Cursor) -> CursorIcon {
    match cursor {
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::Text => CursorIcon::Text,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::ResizeHorizontal => CursorIcon::EwResize,
        Cursor::ResizeVertical => CursorIcon::NsResize,
        _ => CursorIcon::Default,
    }
}

/// Marks our keyboards.
struct Typed;

impl Dispatch2<WlKeyboard, State> for Typed {
    fn event(
        &self,
        state: &mut State,
        wl: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        let id = |surface: &WlSurface| state.id(surface);
        let entered = match &event {
            wl_keyboard::Event::Enter { surface, .. } => id(surface),
            _ => None,
        };
        let mut pressed = None;
        let mut seats = state.seats.seats.iter_mut();
        let Some((board, seat)) = seats.find_map(|seat| {
            let board = seat.keyboard.as_mut()?;
            (board.wl == *wl).then_some((board, &seat.wl))
        }) else {
            return;
        };
        let input = match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                let is_known = format == WEnum::Value(KeymapFormat::XkbV1);
                board.keys.layouts = is_known.then(|| Layouts::read(fd, size)).flatten();
                board.keys.repeat.stop();
                None
            }
            wl_keyboard::Event::Enter { .. } => {
                // Keys that are held already were meant for somebody else.
                board.keys.leave();
                board.on = entered;
                Some(Input::Active(true))
            }
            wl_keyboard::Event::Leave { .. } => {
                board.keys.leave();
                let event = end(board.on.take(), Input::Active(false));
                state.events.extend(event);
                return;
            }
            wl_keyboard::Event::Key {
                key,
                state: way,
                serial,
                ..
            } => match way {
                WEnum::Value(KeyState::Pressed) => {
                    pressed = Some((seat.clone(), serial));
                    board.keys.press(key, Instant::now())
                }
                WEnum::Value(KeyState::Repeated) => board.keys.repeated(key),
                _ => board.keys.release(key),
            },
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => board.keys.layouts.as_mut().map(|layouts| {
                layouts.update(mods_depressed, mods_latched, mods_locked, group);
                Input::Modifiers(layouts.modifiers())
            }),
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                board.keys.repeat.set(rate, delay);
                None
            }
            _ => None,
        };
        let on = board.on;
        let window = on.and_then(|on| state.window_of(on));
        if let (Some((seat, serial)), Some(window)) = (pressed, window) {
            state.seats.last_serial = Some((seat.clone(), serial));
            state.seats.last_press = Some(Press {
                seat,
                serial,
                window,
            });
        }
        let event = input.and_then(|input| end(on, input));
        state.events.extend(event);
    }
}
