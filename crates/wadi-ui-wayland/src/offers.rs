//! What other applications offer: on the clipboard, or while somebody drags it over a window.
//!
//! The toolkit can do this too, but it keeps each offer inside of the data of that offer, so none ever
//! becomes free. A shell runs for months, and hears of everything that anybody copies.

use std::os::fd::{AsFd, OwnedFd};

use smithay_client_toolkit::data_device_manager::ReadPipe;
use smithay_client_toolkit::dispatch2::Dispatch2;
use wadi_ui_core::Kinds;
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::{Connection, Proxy, QueueHandle, event_created_child};

use crate::clipboard::{best, known};
use crate::connection::State;

/// Something of another application. The compositor gets it back when this is dropped.
pub(crate) struct Offer {
    wl: WlDataOffer,
    /// The names under which it is there. Those that nobody here knows are left out.
    names: Vec<&'static str>,
}

impl Offer {
    fn new(wl: WlDataOffer) -> Self {
        Self {
            wl,
            names: Vec::new(),
        }
    }

    pub(crate) fn is(&self, wl: &WlDataOffer) -> bool {
        self.wl == *wl
    }

    /// Under which name it is best taken, and what it is then.
    pub(crate) fn best(&self, kinds: Kinds) -> Option<(&'static str, Kinds)> {
        best(|name| self.names.contains(&name), kinds)
    }

    /// Asks for it. The other application writes into this pipe.
    pub(crate) fn receive(&self, name: &str) -> Option<ReadPipe> {
        let (here, there) = std::io::pipe().ok()?;
        self.wl.receive(name.to_owned(), there.as_fd());
        Some(OwnedFd::from(here).into())
    }

    /// Says as what it would be taken here, if at all. The number is the one with which it came.
    pub(crate) fn accept(&self, serial: u32, name: Option<&str>) {
        self.wl.accept(serial, name.map(str::to_owned));
        if self.wl.version() >= wl_data_offer::REQ_SET_ACTIONS_SINCE {
            let action = match name {
                Some(_) => DndAction::Copy,
                None => DndAction::empty(),
            };
            self.wl.set_actions(action, action);
        }
    }

    /// Says that it arrived.
    pub(crate) fn finish(&self) {
        if self.wl.version() >= wl_data_offer::REQ_FINISH_SINCE {
            self.wl.finish();
        }
    }
}

impl Drop for Offer {
    fn drop(&mut self) {
        self.wl.destroy();
    }
}

/// Hears what a seat is offered.
pub(crate) struct Offered;

impl Dispatch2<WlDataDevice, State> for Offered {
    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Offered)
    ]);

    fn event(
        &self,
        state: &mut State,
        device: &WlDataDevice,
        event: wl_data_device::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match event {
            // Its names follow, and then what it is for.
            wl_data_device::Event::DataOffer { id } => {
                state.clipboards.incoming = Some(Offer::new(id));
            }
            wl_data_device::Event::Selection { id } => {
                let offer = state.clipboards.take_incoming(id);
                state.seats.set_copied(device, offer);
            }
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                let offer = state.clipboards.take_incoming(id);
                state.drag_enter((offer, serial), &surface, (x, y));
            }
            wl_data_device::Event::Motion { x, y, .. } => state.drag_to(x, y),
            wl_data_device::Event::Leave => state.drag_leave(),
            wl_data_device::Event::Drop => state.drop_here(),
            _ => {}
        }
    }
}

impl Dispatch2<WlDataOffer, State> for Offered {
    fn event(
        &self,
        state: &mut State,
        wl: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } => {
                let incoming = state.clipboards.incoming.as_mut();
                if let Some(offer) = incoming.filter(|offer| offer.is(wl))
                    && let Some(name) = known(&mime_type)
                    && !offer.names.contains(&name)
                {
                    offer.names.push(name);
                }
            }
            wl_data_offer::Event::Action { dnd_action } => {
                if let Ok(action) = dnd_action.into_result() {
                    state.clipboards.set_action(wl, action);
                }
            }
            _ => {}
        }
    }
}
