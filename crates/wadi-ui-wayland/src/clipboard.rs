//! Copied and selected text, on its way to and from other applications.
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
    CopyPasteSource, DataSourceHandler,
};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, ReadPipe, WritePipe};
use smithay_client_toolkit::primary_selection::PrimarySelectionManagerState;
use smithay_client_toolkit::primary_selection::device::{
    PrimarySelectionDevice, PrimarySelectionDeviceHandler,
};
use smithay_client_toolkit::primary_selection::selection::{
    PrimarySelectionSource, PrimarySelectionSourceHandler,
};
use wadi_ui_core::{Clipboard, ElementId, Input};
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
use crate::{Event, SurfaceId};

/// The names for text, the best first. The others are for old applications.
const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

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
    copied: Option<(CopyPasteSource, Arc<str>)>,
    selected: Option<(PrimarySelectionSource, Arc<str>)>,
    transfers: Vec<Transfer>,
}

/// What a seat needs for them.
pub(crate) struct Devices {
    copying: Option<DataDevice>,
    selecting: Option<PrimarySelectionDevice>,
}

/// A text on its way.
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
        field: ElementId,
    },
    Away {
        pipe: WritePipe,
        text: Arc<str>,
        sent: usize,
    },
}

impl Clipboards {
    pub(crate) fn new(globals: &GlobalList, queue: &QueueHandle<State>) -> Self {
        Self {
            copying: DataDeviceManagerState::bind(globals, queue).ok(),
            selecting: PrimarySelectionManagerState::bind(globals, queue).ok(),
            copied: None,
            selected: None,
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

    /// Offers a text to the others. The number belongs to the last key or button.
    pub(crate) fn copy(
        &mut self,
        queue: &QueueHandle<State>,
        (devices, serial): (&Devices, u32),
        to: Clipboard,
        text: String,
    ) {
        let text = Arc::from(text);
        match to {
            Clipboard::Copied => {
                if let (Some(all), Some(device)) = (&self.copying, &devices.copying) {
                    let source = all.create_copy_paste_source(queue, TEXT);
                    source.set_selection(device, serial);
                    self.copied = Some((source, text));
                }
            }
            Clipboard::Selected => {
                if let (Some(all), Some(device)) = (&self.selecting, &devices.selecting) {
                    let source = all.create_selection_source(queue, TEXT);
                    source.set_selection(device, serial);
                    self.selected = Some((source, text));
                }
            }
        }
    }

    /// The text that is there, if it is ours.
    pub(crate) fn own(&self, from: Clipboard) -> Option<String> {
        let text = match from {
            Clipboard::Copied => &self.copied.as_ref()?.1,
            Clipboard::Selected => &self.selected.as_ref()?.1,
        };
        Some(text.as_ref().to_owned())
    }

    /// Asks another application for its text. It comes as an event.
    pub(crate) fn fetch(
        &mut self,
        devices: &Devices,
        from: Clipboard,
        surface: SurfaceId,
        field: ElementId,
        now: Instant,
    ) {
        let name = |offered: &[String]| {
            let mut names = TEXT.into_iter();
            let is_offered = |name: &&str| offered.iter().any(|offered| offered == name);
            names.find(is_offered).map(str::to_owned)
        };
        let pipe = match from {
            Clipboard::Copied => {
                let device = devices.copying.as_ref();
                let offer = device.and_then(|device| device.data().selection_offer());
                offer.and_then(|offer| offer.receive(offer.with_mime_types(name)?).ok())
            }
            Clipboard::Selected => {
                let device = devices.selecting.as_ref();
                let offer = device.and_then(|device| device.data().selection_offer());
                offer.and_then(|offer| offer.receive(offer.with_mime_types(name)?).ok())
            }
        };
        if let Some(pipe) = pipe {
            let bytes = Vec::new();
            self.start(
                Way::Here {
                    pipe,
                    bytes,
                    surface,
                    field,
                },
                now,
            );
        }
    }

    fn start(&mut self, way: Way, now: Instant) {
        // A pipe that could stop the whole application is of no use.
        if self.transfers.len() < MAX_TRANSFERS && never_wait(way.pipe()).is_ok() {
            let until = now + PATIENCE;
            self.transfers.push(Transfer { way, until });
        }
    }

    /// Somebody wants to have a text of ours.
    fn send(&mut self, name: &str, text: Option<Arc<str>>, pipe: WritePipe) {
        if let Some(text) = text.filter(|_| TEXT.contains(&name)) {
            self.start(
                Way::Away {
                    pipe,
                    text,
                    sent: 0,
                },
                Instant::now(),
            );
        }
    }

    /// Moves everything as far as it goes, and returns what arrived.
    pub(crate) fn go_on(&mut self, now: Instant) -> Vec<Event> {
        let mut arrived = Vec::new();
        self.transfers.retain_mut(|transfer| {
            let is_done = transfer.way.go_on();
            if let (true, Way::Here { bytes, .. }) = (is_done, &mut transfer.way) {
                let text = decode(std::mem::take(bytes));
                if let Way::Here { surface, field, .. } = transfer.way
                    && !text.is_empty()
                {
                    arrived.push(Event::Input(surface, Input::Paste(field, text)));
                }
            }
            !is_done && now < transfer.until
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

    /// Returns whether this is over. Then it is all there, or nothing more will come.
    fn go_on(&mut self) -> bool {
        let mut buffer = [0; 4096];
        loop {
            let moved = match self {
                Self::Here { pipe, .. } => pipe.read(&mut buffer),
                Self::Away { pipe, text, sent } => pipe.write(&text.as_bytes()[*sent..]),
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
                Self::Away { text, sent, .. } => {
                    *sent += count;
                    if *sent >= text.len() {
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
        let ours = self.clipboards.copied.as_ref();
        let ours = ours.filter(|(ours, _)| ours.inner() == source);
        let text = ours.map(|(_, text)| Arc::clone(text));
        self.clipboards.send(&name, text, pipe);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        let ours = &mut self.clipboards.copied;
        ours.take_if(|(ours, _)| ours.inner() == source);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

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
        let text = ours.map(|(_, text)| Arc::clone(text));
        self.clipboards.send(&name, text, pipe);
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

/// Nothing can be dropped on our windows yet.
impl DataDeviceHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        _: &WlSurface,
    ) {
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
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
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{PipeReader, pipe};
    use std::os::fd::OwnedFd;

    fn empty() -> Clipboards {
        Clipboards {
            copying: None,
            selecting: None,
            copied: None,
            selected: None,
            transfers: Vec::new(),
        }
    }

    fn away(all: &mut Clipboards, text: &str) -> PipeReader {
        let (read, write) = pipe().unwrap();
        all.send(TEXT[0], Some(text.into()), OwnedFd::from(write).into());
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
        all.send("image/png", Some("text".into()), write);
        assert_eq!(all.pipes().count(), 0);
    }

    /// Reads from the other end until this is over, and returns what a field would get.
    fn here(all: &mut Clipboards, pipe: OwnedFd) -> Option<String> {
        let runtime = wadi_ui_core::Runtime::new();
        let viewport = wadi_ui_core::Viewport::new(10, 10, 1.0).unwrap();
        let field = wadi_ui_core::View::new(viewport, &runtime).tree().root();
        let way = Way::Here {
            pipe: pipe.into(),
            bytes: Vec::new(),
            surface: SurfaceId(0),
            field,
        };
        let start = Instant::now();
        all.start(way, start);
        loop {
            let arrived = all.go_on(start).pop();
            if all.transfers.is_empty() {
                return arrived.map(|event| match event {
                    Event::Input(_, Input::Paste(_, text)) => text,
                    other => panic!("{other:?}"),
                });
            }
        }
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
