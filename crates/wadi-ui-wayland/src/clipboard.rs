//! What is copied, selected and dragged, on its way to and from other applications.
//!
//! The other side can be slow, or never answer. So nothing here waits: what is on its way goes on
//! whenever the loop turns, and is given up after some time.

use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{
    CopyPasteSource, DataSourceHandler, DragSource,
};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, ReadPipe, WritePipe};
use smithay_client_toolkit::primary_selection::PrimarySelectionManagerState;
use smithay_client_toolkit::primary_selection::device::{
    PrimarySelectionDevice, PrimarySelectionDeviceHandler,
};
use smithay_client_toolkit::primary_selection::selection::{
    PrimarySelectionSource, PrimarySelectionSourceHandler,
};
use wadi_ui_core::{Clipboard, Content, ElementId, Input, Kinds};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1;
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1;

use crate::connection::State;
use crate::{Event, SurfaceId, files};

/// The names for text, the best first. The others are for old applications.
const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

/// The names for files. The second one is for file managers.
const FILES: [&str; 2] = ["text/uri-list", "x-special/gnome-copied-files"];

/// More than this is not read. No field takes as much, but it can leave out most letters.
const MAX_PASTED: usize = 1 << 20;

/// After so much time nobody expects the text any more.
const PATIENCE: Duration = Duration::from_secs(5);

/// Others can ask for a text as often as they want. More than this at once get nothing.
const MAX_TRANSFERS: usize = 32;

/// The clipboards of the session.
pub(crate) struct Clipboards {
    copying: Option<DataDeviceManagerState>,
    selecting: Option<PrimarySelectionManagerState>,
    /// What this application copied or selected last, until another one does.
    copied: Option<(CopyPasteSource, Content)>,
    selected: Option<(PrimarySelectionSource, Content)>,
    /// What somebody drags out of this application.
    dragged: Option<(DragSource, Content)>,
    /// What somebody drags over this application, and then lets go of.
    over: Option<Over>,
    dropped: Option<Over>,
    transfers: Vec<Transfer>,
}

/// Something that is over a surface.
struct Over {
    surface: SurfaceId,
    offer: DragOffer,
    offers: Kinds,
    /// What the compositor made of what both sides want. Without this, nobody can say that it arrived.
    action: DndAction,
}

/// What a seat needs for them.
pub(crate) struct Devices {
    copying: Option<DataDevice>,
    selecting: Option<PrimarySelectionDevice>,
}

/// Something on its way.
struct Transfer {
    way: Way,
    /// It ends then.
    until: Instant,
}

enum Way {
    Here {
        pipe: ReadPipe,
        bytes: Vec<u8>,
        surface: SurfaceId,
        element: ElementId,
        /// What the element takes, and whether this is a list of files.
        kinds: Kinds,
        is_list: bool,
        /// Whoever dragged it wants to know that it arrived.
        dropped: Option<Over>,
    },
    Away {
        pipe: WritePipe,
        bytes: Arc<[u8]>,
        sent: usize,
    },
}

impl Devices {
    pub(crate) fn dragged_over(&self, device: &WlDataDevice) -> Option<DragOffer> {
        let ours = self.copying.as_ref();
        let ours = ours.filter(|ours| ours.inner() == device);
        ours?.data().drag_offer()
    }
}

impl Clipboards {
    pub(crate) fn new(globals: &GlobalList, queue: &QueueHandle<State>) -> Self {
        Self {
            copying: DataDeviceManagerState::bind(globals, queue).ok(),
            selecting: PrimarySelectionManagerState::bind(globals, queue).ok(),
            copied: None,
            selected: None,
            dragged: None,
            over: None,
            dropped: None,
            transfers: Vec::new(),
        }
    }

    pub(crate) fn devices(&self, queue: &QueueHandle<State>, seat: &WlSeat) -> Devices {
        let (copying, selecting) = (self.copying.as_ref(), self.selecting.as_ref());
        Devices {
            copying: copying.map(|all| all.get_data_device(queue, seat)),
            selecting: selecting.map(|all| all.get_selection_device(queue, seat)),
        }
    }

    /// Offers something to the others. The number belongs to the last key or button.
    pub(crate) fn copy(
        &mut self,
        queue: &QueueHandle<State>,
        (devices, serial): (&Devices, u32),
        to: Clipboard,
        content: Content,
    ) {
        let names = names(&content);
        match to {
            Clipboard::Copied => {
                if let (Some(all), Some(device)) = (&self.copying, &devices.copying) {
                    let source = all.create_copy_paste_source(queue, names);
                    source.set_selection(device, serial);
                    self.copied = Some((source, content));
                }
            }
            Clipboard::Selected => {
                if let (Some(all), Some(device)) = (&self.selecting, &devices.selecting) {
                    let source = all.create_selection_source(queue, names);
                    source.set_selection(device, serial);
                    self.selected = Some((source, content));
                }
            }
        }
    }

    /// Lets somebody drag something out of a surface. The number belongs to the button that is held.
    pub(crate) fn drag(
        &mut self,
        queue: &QueueHandle<State>,
        (devices, serial): (&Devices, u32),
        from: &WlSurface,
        content: Content,
    ) {
        if let (Some(all), Some(device)) = (&self.copying, &devices.copying) {
            let names = names(&content);
            let source = all.create_drag_and_drop_source(queue, names, DndAction::Copy);
            source.start_drag(device, from, None, serial);
            self.dragged = Some((source, content));
        }
    }

    /// Tells whoever drags something over a surface as what it would be taken.
    pub(crate) fn accept(&self, kinds: Kinds) {
        let Some(Over { offer, .. }) = &self.over else {
            return;
        };
        let name = offer.with_mime_types(|offered| best(offered, kinds));
        let action = match name.is_some() {
            true => DndAction::Copy,
            false => DndAction::empty(),
        };
        offer.accept_mime_type(offer.serial, name.map(|(name, _)| name));
        offer.set_actions(action, action);
    }

    /// Asks for what somebody let go of, or refuses it.
    pub(crate) fn take_dropped(&mut self, to: Option<(ElementId, Kinds)>, now: Instant) {
        let Some(over) = self.dropped.take() else {
            return;
        };
        let Some((element, kinds)) = to else {
            return over.offer.destroy();
        };
        let name = over.offer.with_mime_types(|offered| best(offered, kinds));
        let pipe = name.and_then(|(name, kind)| Some((over.offer.receive(name).ok()?, kind)));
        let Some((pipe, kind)) = pipe else {
            return over.offer.destroy();
        };
        let way = Way::Here {
            pipe,
            bytes: Vec::new(),
            surface: over.surface,
            element,
            kinds,
            is_list: kind.files,
            dropped: Some(over),
        };
        self.start(way, now);
    }

    /// What is there, if it is ours.
    pub(crate) fn own(&self, from: Clipboard) -> Option<Content> {
        let content = match from {
            Clipboard::Copied => &self.copied.as_ref()?.1,
            Clipboard::Selected => &self.selected.as_ref()?.1,
        };
        Some(content.clone())
    }

    /// Asks another application for what it copied. It comes as an event.
    pub(crate) fn fetch(
        &mut self,
        devices: &Devices,
        from: Clipboard,
        (surface, element, kinds): (SurfaceId, ElementId, Kinds),
        now: Instant,
    ) {
        let name = |offered: &[String]| best(offered, kinds);
        let pipe = match from {
            Clipboard::Copied => {
                let device = devices.copying.as_ref();
                let offer = device.and_then(|device| device.data().selection_offer());
                offer.and_then(|offer| {
                    let (name, kinds) = offer.with_mime_types(name)?;
                    Some((offer.receive(name).ok()?, kinds))
                })
            }
            Clipboard::Selected => {
                let device = devices.selecting.as_ref();
                let offer = device.and_then(|device| device.data().selection_offer());
                offer.and_then(|offer| {
                    let (name, kinds) = offer.with_mime_types(name)?;
                    Some((offer.receive(name).ok()?, kinds))
                })
            }
        };
        if let Some((pipe, kind)) = pipe {
            let way = Way::Here {
                pipe,
                bytes: Vec::new(),
                surface,
                element,
                kinds,
                is_list: kind.files,
                dropped: None,
            };
            self.start(way, now);
        }
    }

    /// A surface is gone. Whoever dragged something there has to know.
    pub(crate) fn forget(&mut self, gone: SurfaceId) {
        self.over.take_if(|over| over.surface == gone);
        if let Some(over) = self.dropped.take_if(|over| over.surface == gone) {
            over.offer.destroy();
        }
        self.transfers.retain_mut(|transfer| {
            let is_for_it = matches!(&transfer.way, Way::Here { surface, .. } if *surface == gone);
            if is_for_it {
                transfer.way.end(false);
            }
            !is_for_it
        });
    }

    fn start(&mut self, mut way: Way, now: Instant) {
        // A pipe that could stop the whole application is of no use.
        if self.transfers.len() < MAX_TRANSFERS && never_wait(way.pipe()).is_ok() {
            let until = now + PATIENCE;
            self.transfers.push(Transfer { way, until });
        } else {
            way.end(false);
        }
    }

    /// Somebody wants to have something of ours.
    fn send(&mut self, name: &str, content: Option<Content>, pipe: WritePipe) {
        if let Some(bytes) = content.and_then(|content| encode(&content, name)) {
            let bytes = bytes.into();
            let sent = 0;
            self.start(Way::Away { pipe, bytes, sent }, Instant::now());
        }
    }

    /// Moves everything as far as it goes, and returns what arrived.
    pub(crate) fn go_on(&mut self, now: Instant) -> Vec<Event> {
        let mut arrived = Vec::new();
        self.transfers.retain_mut(|transfer| {
            let is_done = transfer.way.go_on();
            let is_over = is_done || now >= transfer.until;
            if is_over {
                let event = transfer.way.take().filter(|_| is_done);
                transfer.way.end(event.is_some());
                arrived.extend(event);
            }
            !is_over
        });
        arrived
    }

    /// What to wait for, and whether it has to be writable instead of readable.
    pub(crate) fn pipes(&self) -> impl Iterator<Item = (BorrowedFd<'_>, bool)> {
        let ways = self.transfers.iter().map(|transfer| &transfer.way);
        ways.map(|way| (way.pipe(), matches!(way, Way::Away { .. })))
    }

    /// When something is given up.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.transfers.iter().map(|transfer| transfer.until).min()
    }
}

impl Way {
    fn pipe(&self) -> BorrowedFd<'_> {
        match self {
            Self::Here { pipe, .. } => pipe.as_fd(),
            Self::Away { pipe, .. } => pipe.as_fd(),
        }
    }

    /// What arrived, if it is anything.
    fn take(&mut self) -> Option<Event> {
        let Self::Here {
            bytes,
            surface,
            element,
            kinds,
            is_list,
            ..
        } = self
        else {
            return None;
        };
        let mut bytes = std::mem::take(bytes);
        if *is_list {
            if bytes.len() >= MAX_PASTED {
                // The last address is cut, and could be the one of another file.
                let end = bytes.iter().rposition(|byte| *byte == b'\n');
                bytes.truncate(end.unwrap_or(0));
            }
            let paths = files::read(&bytes);
            if !paths.is_empty() {
                let content = Content::Files(paths);
                return Some(Event::Input(*surface, Input::Receive(*element, content)));
            }
            // Browsers offer links in the same way as files.
            bytes = match kinds.text {
                true => files::read_others(&bytes),
                false => Vec::new(),
            };
        }
        let text = Some(decode(bytes)).filter(|text| !text.is_empty())?;
        let content = Content::Text(text);
        Some(Event::Input(*surface, Input::Receive(*element, content)))
    }

    /// Tells whoever dragged something whether it arrived.
    fn end(&mut self, has_arrived: bool) {
        if let Self::Here { dropped, .. } = self
            && let Some(over) = dropped.take()
        {
            // It would be against the rules to say this without an action.
            if has_arrived && !over.action.is_empty() {
                over.offer.finish();
            }
            over.offer.destroy();
        }
    }

    /// Returns whether this is over. Then it is all there, or nothing more will come.
    fn go_on(&mut self) -> bool {
        let mut buffer = [0; 4096];
        loop {
            let moved = match self {
                Self::Here { pipe, .. } => pipe.read(&mut buffer),
                Self::Away { pipe, bytes, sent } => pipe.write(&bytes[*sent..]),
            };
            let count = match moved {
                Ok(0) => return true,
                Ok(count) => count,
                Err(why) if why.kind() == ErrorKind::Interrupted => continue,
                Err(why) if why.kind() == ErrorKind::WouldBlock => return false,
                // The other side is gone. Half of a text is worse than nothing.
                Err(_) => {
                    if let Self::Here { bytes, .. } = self {
                        bytes.clear();
                    }
                    return true;
                }
            };
            match self {
                Self::Here { bytes, .. } => {
                    bytes.extend_from_slice(&buffer[..count]);
                    if bytes.len() >= MAX_PASTED {
                        return true;
                    }
                }
                Self::Away { bytes, sent, .. } => {
                    *sent += count;
                    if *sent >= bytes.len() {
                        return true;
                    }
                }
            }
        }
    }
}

fn never_wait(pipe: BorrowedFd<'_>) -> rustix::io::Result<()> {
    fcntl_setfl(pipe, fcntl_getfl(pipe)? | OFlags::NONBLOCK)
}

/// The names under which others can have something, the best first.
fn names(content: &Content) -> Vec<&'static str> {
    let offers = content.offers();
    let files = FILES.into_iter().filter(|_| offers.files);
    files
        .chain(TEXT.into_iter().filter(|_| offers.text))
        .collect()
}

/// Under which of the offered names something is best taken, and what that is.
fn best(offered: &[String], kinds: Kinds) -> Option<(String, Kinds)> {
    let files = FILES.into_iter().map(|name| (name, Kinds::FILES));
    let text = TEXT.into_iter().map(|name| (name, Kinds::TEXT));
    let mut all = files.chain(text);
    let is_there = |(name, kind): &(&str, Kinds)| {
        kind.and(kinds).any() && offered.iter().any(|offered| offered == name)
    };
    let (name, kind) = all.find(is_there)?;
    Some((name.to_owned(), kind))
}

/// What something can be that is offered under these names.
fn kinds(offered: &[String]) -> Kinds {
    let has = |kinds| best(offered, kinds).is_some();
    Kinds {
        text: has(Kinds::TEXT),
        files: has(Kinds::FILES),
    }
}

/// The same thing as another application wants to have it.
fn encode(content: &Content, name: &str) -> Option<Vec<u8>> {
    if let Content::Files(paths) = content {
        match name {
            name if name == FILES[0] => return Some(files::write(paths)),
            name if name == FILES[1] => return Some(files::write_to_copy(paths)),
            _ => {}
        }
    }
    let text = content.clone().into_one_of(Kinds::TEXT);
    match text.filter(|_| TEXT.contains(&name))? {
        Content::Text(text) => Some(text.into_bytes()),
        _ => None,
    }
}

/// Bytes that are no text become signs for that, but not a character that was cut in two at the end.
fn decode(mut bytes: Vec<u8>) -> String {
    if let Err(why) = std::str::from_utf8(&bytes)
        && why.error_len().is_none()
    {
        bytes.truncate(why.valid_up_to());
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

impl DataSourceHandler for State {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        name: String,
        pipe: WritePipe,
    ) {
        let Clipboards {
            copied, dragged, ..
        } = &self.clipboards;
        let copied = copied.as_ref().filter(|(ours, _)| ours.inner() == source);
        let dragged = dragged.as_ref().filter(|(ours, _)| ours.inner() == source);
        let content = copied.map(|(_, content)| content);
        let content = content.or(dragged.map(|(_, content)| content)).cloned();
        self.clipboards.send(&name, content, pipe);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        let ours = &mut self.clipboards.copied;
        ours.take_if(|(ours, _)| ours.inner() == source);
        let ours = &mut self.clipboards.dragged;
        ours.take_if(|(ours, _)| ours.inner() == source);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        let ours = &mut self.clipboards.dragged;
        ours.take_if(|(ours, _)| ours.inner() == source);
    }

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl PrimarySelectionSourceHandler for State {
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
        name: String,
        pipe: WritePipe,
    ) {
        let ours = self.clipboards.selected.as_ref();
        let ours = ours.filter(|(ours, _)| ours.inner() == source);
        let content = ours.map(|(_, content)| content.clone());
        self.clipboards.send(&name, content, pipe);
    }

    fn cancelled(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        let ours = &mut self.clipboards.selected;
        ours.take_if(|(ours, _)| ours.inner() == source);
    }
}

/// The devices know what is there, and somebody asks them only for a paste.
impl PrimarySelectionDeviceHandler for State {
    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpPrimarySelectionDeviceV1,
    ) {
    }
}

/// What somebody drags over our surfaces. The pointer is somewhere else for them meanwhile.
impl DataDeviceHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        self.clipboards.over = None;
        let offer = self.seats.dragged_over(device);
        let Some((offer, surface)) = offer.zip(self.id(surface)) else {
            return;
        };
        let offers = offer.with_mime_types(kinds);
        let action = offer.selected_action;
        self.clipboards.over = Some(Over {
            surface,
            offer,
            offers,
            action,
        });
        self.drag_to(x, y);
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        // The toolkit gives the offer back.
        if let Some(over) = self.clipboards.over.take() {
            let event = Event::Input(over.surface, Input::DragLeave);
            self.events.push(event);
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        self.drag_to(x, y);
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(mut over) = self.clipboards.over.take() else {
            return;
        };
        // This one knows that it was dropped, so it can still be asked when the drag is over.
        if let Some(offer) = self.seats.dragged_over(device) {
            over.offer = offer;
        }
        self.events.push(Event::Input(over.surface, Input::Drop));
        if let Some(old) = self.clipboards.dropped.replace(over) {
            old.offer.destroy();
        }
    }
}

impl State {
    fn drag_to(&mut self, x: f64, y: f64) {
        if let Some(Over {
            surface, offers, ..
        }) = self.clipboards.over
        {
            let input = Input::DragMove { x, y, offers };
            self.events.push(Event::Input(surface, input));
        }
    }
}

impl DataOfferHandler for State {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        action: DndAction,
    ) {
        let Clipboards { over, dropped, .. } = &mut self.clipboards;
        for known in [over, dropped].into_iter().flatten() {
            if known.offer.inner() == offer.inner() {
                known.action = action;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{PipeReader, pipe};
    use std::os::fd::OwnedFd;
    use std::path::PathBuf;

    fn empty() -> Clipboards {
        Clipboards {
            copying: None,
            selecting: None,
            copied: None,
            selected: None,
            dragged: None,
            over: None,
            dropped: None,
            transfers: Vec::new(),
        }
    }

    fn away(all: &mut Clipboards, text: &str) -> PipeReader {
        let (read, write) = pipe().unwrap();
        let content = Content::Text(text.to_owned());
        all.send(TEXT[0], Some(content), OwnedFd::from(write).into());
        read
    }

    #[test]
    fn a_large_text_goes_out_in_parts() {
        let mut all = empty();
        let text = "你好".repeat(200_000);
        let mut other = away(&mut all, &text);
        let start = Instant::now();
        assert!(all.go_on(start).is_empty());
        // The pipe is full, and nobody waits for it.
        assert_eq!(all.pipes().count(), 1);
        assert!(all.pipes().all(|(_, writes)| writes));
        let mut got = Vec::new();
        while all.pipes().count() > 0 {
            let mut part = [0; 50_000];
            let count = other.read(&mut part).unwrap();
            got.extend_from_slice(&part[..count]);
            all.go_on(start);
        }
        other.read_to_end(&mut got).unwrap();
        assert_eq!(String::from_utf8(got).unwrap(), text);
    }

    #[test]
    fn nobody_waits_for_ever_for_another_application() {
        let mut all = empty();
        let start = Instant::now();
        let _stuck = away(&mut all, &"a".repeat(1_000_000));
        let due = all.due().unwrap();
        assert!(due > start && due < start + Duration::from_secs(20));
        all.go_on(due - Duration::from_millis(1));
        assert_eq!(all.pipes().count(), 1);
        all.go_on(due);
        assert_eq!((all.pipes().count(), all.due()), (0, None));
        // This one is gone already.
        drop(away(&mut all, "text"));
        all.go_on(start);
        assert_eq!(all.pipes().count(), 0);
        // Whoever asks without an end gets nothing.
        let all_of_them: Vec<_> = (0..100)
            .map(|_| away(&mut all, &"a".repeat(1_000_000)))
            .collect();
        assert_eq!(all.pipes().count(), MAX_TRANSFERS);
        drop(all_of_them);
        all.go_on(start);
        assert_eq!(all.pipes().count(), 0);
        // So does whoever wants a picture.
        let (_read, write) = pipe().unwrap();
        let write = OwnedFd::from(write).into();
        all.send("image/png", Some(Content::Text("text".into())), write);
        assert_eq!(all.pipes().count(), 0);
    }

    /// Reads from the other end until this is over, and returns what a field would get.
    fn here(all: &mut Clipboards, pipe: OwnedFd) -> Option<String> {
        match arrive(all, pipe, false)? {
            Content::Text(text) => Some(text),
            other => panic!("{other:?}"),
        }
    }

    fn arrive(all: &mut Clipboards, pipe: OwnedFd, is_list: bool) -> Option<Content> {
        let runtime = wadi_ui_core::Runtime::new();
        let viewport = wadi_ui_core::Viewport::new(10, 10, 1.0).unwrap();
        let field = wadi_ui_core::View::new(viewport, &runtime).tree().root();
        let way = Way::Here {
            pipe: pipe.into(),
            bytes: Vec::new(),
            surface: SurfaceId(0),
            element: field,
            kinds: Kinds::ALL,
            is_list,
            dropped: None,
        };
        let start = Instant::now();
        all.start(way, start);
        loop {
            let arrived = all.go_on(start).pop();
            if all.transfers.is_empty() {
                return arrived.map(|event| match event {
                    Event::Input(_, Input::Receive(_, content)) => content,
                    other => panic!("{other:?}"),
                });
            }
        }
    }

    #[test]
    fn the_last_file_of_a_very_long_list_is_not_another_one() {
        let (read, mut write) = pipe().unwrap();
        let line = "file:///home/somebody/a/picture.png\r\n";
        let list = line.repeat(MAX_PASTED / line.len() + 100);
        let writer = std::thread::spawn(move || {
            // The reader does not wait for all of it.
            let _ = write.write_all(list.as_bytes());
        });
        let Some(Content::Files(paths)) = arrive(&mut empty(), read.into(), true) else {
            panic!("no files");
        };
        writer.join().unwrap();
        assert!(paths.len() > 20_000);
        let is_right = |path: &PathBuf| path.ends_with("a/picture.png");
        assert!(paths.iter().all(is_right));
    }

    #[test]
    fn a_text_without_an_end_is_cut_off() {
        let (read, mut write) = pipe().unwrap();
        let endless = std::thread::spawn(move || {
            let part = [b'a'; 4096];
            let mut count = 0;
            while count < 4 * MAX_PASTED && write.write_all(&part).is_ok() {
                count += part.len();
            }
        });
        let text = here(&mut empty(), read.into()).unwrap();
        assert!((MAX_PASTED..MAX_PASTED + 5000).contains(&text.len()));
        endless.join().unwrap();
    }

    #[test]
    fn half_a_text_is_no_text() {
        let (mut ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        theirs.write_all(b"ha").unwrap();
        // What nobody read when the other side ends makes this an error and not an end.
        ours.write_all(b"x").unwrap();
        drop(theirs);
        assert_eq!(here(&mut empty(), ours.into()), None);
    }

    #[test]
    fn bytes_become_text() {
        assert_eq!(decode("né 你".into()), "né 你");
        assert_eq!(decode(b"n\xffe".to_vec()), "n\u{fffd}e");
        // It was cut off here.
        let cut = "né 你".as_bytes();
        assert_eq!(decode(cut[..cut.len() - 1].to_vec()), "né ");
        assert_eq!(decode(Vec::new()), "");
    }
}
