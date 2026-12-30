//! The part of the test compositor that is about dragging: another application that drags something over
//! our windows, and what our windows let somebody drag.

use std::os::fd::{AsFd, OwnedFd};

use wayland_server::Resource;
use wayland_server::protocol::wl_data_device;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_server::protocol::wl_data_source::WlDataSource;

use super::writing::names_of;
use super::{Compositor, Desk, WlSurface};

#[derive(Default)]
pub struct Dragging {
    /// What our window lets somebody drag.
    pub source: Option<WlDataSource>,
    /// The numbers of all buttons that went down, and the one that is held with its window.
    pub(super) buttons: Vec<u32>,
    pub(super) grip: Option<(u32, WlSurface)>,
    /// The sources that said what can be done with them.
    with_actions: Vec<WlDataSource>,
    /// What is over one of our windows, or was dropped there.
    offer: Option<WlDataOffer>,
    names: Vec<String>,
    entered: u32,
    /// The name under which our window would take it.
    pub accepted: Option<String>,
    can_copy: bool,
    is_dropped: bool,
    is_finished: bool,
    /// What our window wants to have of another application: the name, and where it goes.
    pub asked: Vec<(String, OwnedFd)>,
    /// How many drags arrived, and how many were given up.
    pub finished: usize,
    pub cancelled: usize,
}

impl Compositor {
    /// Somebody drags something over a surface: from another application, or what our window gave.
    pub fn drag_in(&mut self, index: usize, (x, y): (f64, f64), names: &[&str]) {
        let desk = &mut self.desk;
        let serial = desk.serial();
        let device = desk.writing.copied.devices.last().unwrap().clone();
        let own = desk.dragging.source.as_ref().map(names_of);
        let names = own.unwrap_or_else(|| names.iter().map(|name| (*name).into()).collect());
        let version = device.version();
        let handle = self.display.handle();
        let offer = self
            .client
            .create_resource::<WlDataOffer, (), Desk>(&handle, version, ())
            .unwrap();
        device.data_offer(&offer);
        names.iter().for_each(|name| offer.offer(name.clone()));
        offer.source_actions(DndAction::Copy | DndAction::Move);
        device.enter(serial, &desk.surfaces[index].wl, x, y, Some(&offer));
        desk.dragging = Dragging {
            source: desk.dragging.source.take(),
            buttons: std::mem::take(&mut desk.dragging.buttons),
            with_actions: std::mem::take(&mut desk.dragging.with_actions),
            offer: Some(offer),
            names,
            entered: serial,
            finished: desk.dragging.finished,
            cancelled: desk.dragging.cancelled,
            ..Dragging::default()
        };
    }
}

impl Desk {
    pub fn drag_to(&self, x: f64, y: f64) {
        self.writing.copied.devices.last().unwrap().motion(0, x, y);
    }

    /// It goes on over something else.
    pub fn drag_out(&mut self) {
        self.writing.copied.devices.last().unwrap().leave();
        self.dragging.offer = None;
    }

    /// Somebody lets go of it. Returns whether our window takes it.
    pub fn let_go(&mut self) -> bool {
        let device = self.writing.copied.devices.last().unwrap();
        let dragging = &mut self.dragging;
        let is_taken = dragging.accepted.is_some() && dragging.can_copy;
        if is_taken {
            dragging.is_dropped = true;
            let _ = device.send_event(wl_data_device::Event::Drop);
            if let Some(source) = &dragging.source {
                source.dnd_drop_performed();
            }
        }
        device.leave();
        if !is_taken {
            self.give_up();
        }
        is_taken
    }

    /// The source learns that nobody took it.
    pub fn give_up(&mut self) {
        self.dragging.cancelled += 1;
        if let Some(source) = self.dragging.source.take() {
            source.cancelled();
        }
    }

    pub(super) fn start_drag(
        &mut self,
        source: Option<WlDataSource>,
        from: &WlSurface,
        serial: u32,
    ) {
        if !self.dragging.buttons.contains(&serial) {
            self.mistakes
                .push("dragged something without a button".to_owned());
        }
        let has_actions = |source: &WlDataSource| self.dragging.with_actions.contains(source);
        if !source.as_ref().is_some_and(has_actions) {
            self.mistakes
                .push("dragged something without an action".to_owned());
        }
        // They let go of it before the window said this, which is nobody's mistake.
        let window = self.window_below(from.clone());
        if self.dragging.grip.take() != Some((serial, window)) {
            source.iter().for_each(WlDataSource::cancelled);
            return;
        }
        self.dragging.source = source;
        // From now on the pointer belongs to the drag.
        let serial = self.serial();
        self.pointer().leave(serial, from);
        self.pointer().frame();
        (self.held, self.pressed) = (0, None);
    }

    pub(super) fn set_source_actions(&mut self, source: &WlDataSource) {
        if self.dragging.with_actions.contains(source) {
            self.mistakes
                .push("said twice what can be done with something".to_owned());
        }
        self.dragging.with_actions.push(source.clone());
    }

    /// Returns whether this was about something that is dragged.
    pub(super) fn serve_drag(&mut self, own: &WlDataOffer, what: &wl_data_offer::Request) -> bool {
        if self.dragging.offer.as_ref() != Some(own) {
            return false;
        }
        let dragging = &mut self.dragging;
        let mut mistake = None;
        if dragging.is_finished && !matches!(what, wl_data_offer::Request::Destroy) {
            mistake = Some("used something after it was finished");
        }
        match what {
            wl_data_offer::Request::Accept { serial, mime_type } => {
                if *serial != dragging.entered {
                    mistake = Some("accepted something with an old number");
                }
                let is_known = |name: &String| dragging.names.contains(name);
                if !mime_type.as_ref().is_none_or(is_known) {
                    mistake = Some("accepted something that is not there");
                }
                dragging.accepted.clone_from(mime_type);
            }
            wl_data_offer::Request::SetActions { dnd_actions, .. } => {
                let actions = dnd_actions.into_result().unwrap();
                dragging.can_copy = actions.contains(DndAction::Copy);
                let action = match dragging.can_copy {
                    true => DndAction::Copy,
                    false => DndAction::empty(),
                };
                own.action(action);
                if let Some(source) = &dragging.source {
                    source.action(action);
                }
            }
            wl_data_offer::Request::Finish => {
                if !dragging.is_dropped || dragging.accepted.is_none() || !dragging.can_copy {
                    mistake = Some("finished a drag that was not over");
                }
                dragging.is_finished = true;
                dragging.finished += 1;
                if let Some(source) = dragging.source.take() {
                    source.dnd_finished();
                }
            }
            wl_data_offer::Request::Destroy => {
                dragging.offer = None;
                if dragging.is_dropped && !dragging.is_finished {
                    self.give_up();
                }
            }
            _ => {}
        }
        if let Some(mistake) = mistake {
            self.mistakes.push(mistake.to_owned());
        }
        true
    }

    /// Our window wants to have it. What it gave itself comes from there.
    pub(super) fn send_dragged(&mut self, name: String, to: OwnedFd) {
        if !self.dragging.names.contains(&name) {
            self.mistakes
                .push("asked for something that is not there".to_owned());
        }
        match &self.dragging.source {
            Some(source) => source.send(name, to.as_fd()),
            None => self.dragging.asked.push((name, to)),
        }
    }
}
