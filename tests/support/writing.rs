//! The part of the test compositor that is about text: another application that copies and pastes, and
//! an input method.

use std::io::{PipeReader, pipe};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Mutex;

use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1::{self, ZwpPrimarySelectionDeviceManagerV1},
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};
use wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use wayland_server::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{self, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Compositor, Desk, WlSurface};

/// The names under which a text is offered.
type Names = Mutex<Vec<String>>;

/// One of the two clipboards.
pub struct Clip<Device, Source> {
    pub(super) devices: Vec<Device>,
    /// What our window copied last, unless somebody else did later.
    pub source: Option<Source>,
    /// What our window wants to paste: the name, and where the text goes.
    pub asked: Vec<(String, OwnedFd)>,
}

impl<Device, Source> Default for Clip<Device, Source> {
    fn default() -> Self {
        Self {
            devices: Vec::new(),
            source: None,
            asked: Vec::new(),
        }
    }
}

#[derive(Default)]
pub struct Writing {
    pub copied: Clip<WlDataDevice, WlDataSource>,
    pub selected: Clip<ZwpPrimarySelectionDeviceV1, ZwpPrimarySelectionSourceV1>,
    pub method: Method,
}

/// An input method.
#[derive(Default)]
pub struct Method {
    pub wl: Option<ZwpTextInputV3>,
    pub on: Option<WlSurface>,
    /// So many messages came from the window.
    pub messages: u32,
    pub field: Field,
    next: Field,
    /// "on" and "off", in their order.
    pub log: Vec<&'static str>,
}

/// What an input method knows about a field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub is_on: bool,
    /// The text, the cursor and the other end of the selection.
    pub text: Option<(String, i32, i32)>,
    pub changed_by_others: bool,
    pub is_password: bool,
    pub cursor: [i32; 4],
}

impl Compositor {
    /// Another application copies something, or somebody selects it there.
    pub fn copy_elsewhere(&mut self, is_selected: bool, names: &[&str]) {
        let (handle, client) = (self.display.handle(), &self.client);
        let writing = &mut self.desk.writing;
        if is_selected {
            if let Some(old) = writing.selected.source.take() {
                old.cancelled();
            }
            for device in &writing.selected.devices {
                let offer =
                    client.create_resource::<ZwpPrimarySelectionOfferV1, (), Desk>(&handle, 1, ());
                let offer = offer.unwrap();
                device.data_offer(&offer);
                names.iter().for_each(|name| offer.offer((*name).into()));
                device.selection(Some(&offer));
            }
        } else {
            if let Some(old) = writing.copied.source.take() {
                old.cancelled();
            }
            for device in &writing.copied.devices {
                let version = device.version();
                let offer = client.create_resource::<WlDataOffer, (), Desk>(&handle, version, ());
                let offer = offer.unwrap();
                device.data_offer(&offer);
                names.iter().for_each(|name| offer.offer((*name).into()));
                device.selection(Some(&offer));
            }
        }
    }
}

impl Desk {
    /// The application that copied something is gone.
    pub fn empty_clipboard(&self) {
        let devices = &self.writing.copied.devices;
        devices.iter().for_each(|device| device.selection(None));
    }

    /// Another application pastes what our window copied. The text comes out of the pipe.
    pub fn paste_elsewhere(&mut self, is_selected: bool, name: &str) -> Option<PipeReader> {
        let (read, write) = pipe().unwrap();
        let writing = &self.writing;
        match is_selected {
            true => {
                let source = writing.selected.source.as_ref()?;
                source.send(name.to_owned(), write.as_fd());
            }
            false => {
                let source = writing.copied.source.as_ref()?;
                source.send(name.to_owned(), write.as_fd());
            }
        }
        Some(read)
    }

    /// The input method follows the keyboard.
    pub(super) fn write_into(&mut self, wl: Option<&WlSurface>) {
        let method = &mut self.writing.method;
        let Some(input) = &method.wl else {
            return;
        };
        if let Some(old) = method.on.take().filter(Resource::is_alive) {
            input.leave(&old);
        }
        if let Some(wl) = wl {
            input.enter(wl);
            method.on = Some(wl.clone());
        }
    }

    /// The input method does something.
    pub fn compose(&mut self, enter: Option<&str>, text: Option<&str>, cursor: i32) {
        let read = self.writing.method.messages;
        self.compose_after(read, enter, text, cursor);
    }

    /// The same, but it had only read so many messages then.
    pub fn compose_after(
        &mut self,
        read: u32,
        enter: Option<&str>,
        text: Option<&str>,
        cursor: i32,
    ) {
        let input = self.writing.method.wl.as_ref().unwrap();
        if let Some(text) = text {
            input.preedit_string(Some(text.to_owned()), cursor, cursor);
        }
        if let Some(enter) = enter {
            input.commit_string(Some(enter.to_owned()));
        }
        input.done(read);
    }
}

fn names(source: &Names) -> std::sync::MutexGuard<'_, Vec<String>> {
    source.lock().unwrap()
}

/// The names under which our window offers something.
pub(super) fn names_of(source: &WlDataSource) -> Vec<String> {
    names(source.data().unwrap()).clone()
}

impl Desk {
    /// Only what somebody did gives the right to change a clipboard.
    fn check_copy(&mut self, serial: u32, count: usize) {
        if self
            .pressed
            .as_ref()
            .is_none_or(|(last, _)| *last != serial)
        {
            self.mistakes
                .push("copied without a key or a button".to_owned());
        }
        if count == 0 {
            self.mistakes
                .push("copied something without a name".to_owned());
        }
    }
}

offer! {
    WlDataDeviceManager: |_new| {};
    ZwpPrimarySelectionDeviceManagerV1: |_new| {};
    ZwpTextInputManagerV3: |_new| {};
}

serve! {
    WlDataDeviceManager, (), wl_data_device_manager::Request: |desk, _own, what, _with, init| match what {
        wl_data_device_manager::Request::CreateDataSource { id } => {
            init.init(id, Names::default());
        }
        wl_data_device_manager::Request::GetDataDevice { id, .. } => {
            let device = init.init(id, ());
            desk.writing.copied.devices.push(device);
        }
        _ => {}
    };
    WlDataSource, Names, wl_data_source::Request: |desk, own, what, all, _init| match what {
        wl_data_source::Request::Offer { mime_type } => names(all).push(mime_type),
        wl_data_source::Request::SetActions { .. } => desk.set_source_actions(own),
        _ => {}
    };
    WlDataDevice, (), wl_data_device::Request: |desk, own, what, _with, _init| match what {
        wl_data_device::Request::SetSelection { source, serial } => {
            let count = source.as_ref().map_or(0, |new| names(new.data().unwrap()).len());
            desk.check_copy(serial, count);
            if let Some(old) = std::mem::replace(&mut desk.writing.copied.source, source) {
                old.cancelled();
            }
        }
        wl_data_device::Request::StartDrag { source, origin, serial, .. } => {
            desk.start_drag(source, &origin, serial);
        }
        wl_data_device::Request::Release => {
            desk.writing.copied.devices.retain(|device| device != own);
        }
        _ => {}
    };
    WlDataOffer, (), wl_data_offer::Request: |desk, own, what, _with, _init| {
        let is_dragged = desk.serve_drag(own, &what);
        if let wl_data_offer::Request::Receive { mime_type, fd } = what {
            match is_dragged {
                true => desk.send_dragged(mime_type, fd),
                false => desk.writing.copied.asked.push((mime_type, fd)),
            }
        }
    };
    ZwpPrimarySelectionDeviceManagerV1, (), zwp_primary_selection_device_manager_v1::Request:
        |desk, _own, what, _with, init| match what {
            zwp_primary_selection_device_manager_v1::Request::CreateSource { id } => {
                init.init(id, Names::default());
            }
            zwp_primary_selection_device_manager_v1::Request::GetDevice { id, .. } => {
                let device = init.init(id, ());
                desk.writing.selected.devices.push(device);
            }
            _ => {}
        };
    ZwpPrimarySelectionSourceV1, Names, zwp_primary_selection_source_v1::Request:
        |_desk, _own, what, all, _init| {
            if let zwp_primary_selection_source_v1::Request::Offer { mime_type } = what {
                names(all).push(mime_type);
            }
        };
    ZwpPrimarySelectionDeviceV1, (), zwp_primary_selection_device_v1::Request:
        |desk, own, what, _with, _init| match what {
            zwp_primary_selection_device_v1::Request::SetSelection { source, serial } => {
                let count = source.as_ref().map_or(0, |new| names(new.data().unwrap()).len());
                desk.check_copy(serial, count);
                if let Some(old) = std::mem::replace(&mut desk.writing.selected.source, source) {
                    old.cancelled();
                }
            }
            zwp_primary_selection_device_v1::Request::Destroy => {
                desk.writing.selected.devices.retain(|device| device != own);
            }
            _ => {}
        };
    ZwpPrimarySelectionOfferV1, (), zwp_primary_selection_offer_v1::Request:
        |desk, _own, what, _with, _init| {
            if let zwp_primary_selection_offer_v1::Request::Receive { mime_type, fd } = what {
                desk.writing.selected.asked.push((mime_type, fd));
            }
        };
    ZwpTextInputManagerV3, (), zwp_text_input_manager_v3::Request: |desk, _own, what, _with, init| {
        if let zwp_text_input_manager_v3::Request::GetTextInput { id, .. } = what {
            desk.writing.method.wl = Some(init.init(id, ()));
        }
    };
    ZwpTextInputV3, (), zwp_text_input_v3::Request: |desk, _own, what, _with, _init| {
        let method = &mut desk.writing.method;
        let next = &mut method.next;
        match what {
            // This also forgets everything about the field before.
            zwp_text_input_v3::Request::Enable => {
                *next = Field { is_on: true, ..Field::default() };
            }
            zwp_text_input_v3::Request::Disable => *next = Field::default(),
            zwp_text_input_v3::Request::SetSurroundingText { text, cursor, anchor } => {
                let fits = |at: i32| text.is_char_boundary(at as usize);
                if text.len() > 4000 || !fits(cursor) || !fits(anchor) {
                    desk.mistakes.push(format!("a cursor at {cursor}, {anchor} in {text:?}"));
                }
                next.text = Some((text, cursor, anchor));
            }
            zwp_text_input_v3::Request::SetTextChangeCause { .. } => next.changed_by_others = true,
            zwp_text_input_v3::Request::SetContentType { purpose, .. } => {
                let purpose = purpose.into_result().unwrap();
                next.is_password = purpose == zwp_text_input_v3::ContentPurpose::Password;
            }
            zwp_text_input_v3::Request::SetCursorRectangle { x, y, width, height } => {
                next.cursor = [x, y, width, height];
            }
            zwp_text_input_v3::Request::Commit => {
                method.messages += 1;
                let was_on = method.field.is_on;
                if method.field == *next && !next.changed_by_others {
                    desk.mistakes.push("told the input method what it knew already".to_owned());
                }
                method.field = next.clone();
                next.changed_by_others = false;
                match (was_on, method.field.is_on) {
                    (false, true) => method.log.push("on"),
                    (true, false) => method.log.push("off"),
                    _ => {}
                }
            }
            _ => {}
        }
    };
}
