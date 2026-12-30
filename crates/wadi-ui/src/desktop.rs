//! What the desktop prefers.
//!
//! Desktops tell this on D-Bus only, so this knows as much of its protocol as it takes to ask for one
//! setting and to hear when it changes. It can call nothing else, and offers nothing.

use std::io::{ErrorKind, Read, Write};
use std::ops::ControlFlow;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wadi_ui_core::{Derived, Signal};

use crate::{App, Look, Theme};

/// So long the first window waits for an answer. It would show the wrong colours for a moment
/// otherwise. Later answers count too.
const PATIENCE: Duration = Duration::from_millis(100);

/// No answer to our questions is as long as this.
const MAX_MESSAGE: usize = 64 * 1024;

const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const SCHEME: &str = "color-scheme";

/// Whether applications should be light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum ColorScheme {
    /// Dark text on a light window. Also if the desktop has no preference, or tells none.
    #[default]
    Light,
    /// Light text on a dark window.
    Dark,
}

impl App {
    /// Whether the desktop prefers light or dark applications now. Bindings that read this follow.
    ///
    /// The first call asks the desktop, which takes a few milliseconds, and never more than a tenth of
    /// a second. An application that does not call this has no connection to D-Bus.
    ///
    /// ```no_run
    /// use wadi_ui::{App, ColorScheme};
    ///
    /// let app = App::new();
    /// let is_dark = app.color_scheme().map(|scheme| *scheme == ColorScheme::Dark);
    /// ```
    pub fn color_scheme(&self) -> Derived<ColorScheme> {
        let known = self.events().color_scheme.get().cloned();
        let scheme = known.unwrap_or_else(|| {
            let new = self.signal(ColorScheme::default());
            let _ = self.events().color_scheme.set(new.clone());
            if let Some(socket) = connect() {
                self.follow(socket, &new);
            }
            new
        });
        Derived::from(&scheme)
    }

    /// Asks on a new connection to a session bus, and listens on it from then on.
    pub(crate) fn follow(&self, socket: UnixStream, scheme: &Signal<ColorScheme>) {
        let mut bus = Bus::default();
        let begin = bus.begin(&socket);
        let until = Instant::now() + PATIENCE;
        let mut way = begin.map_or(ControlFlow::Break(()), ControlFlow::Continue);
        while way.is_continue() && !bus.is_answered {
            let left = until.saturating_duration_since(Instant::now());
            let mut files = [PollFd::new(&socket, PollFlags::IN)];
            match poll(&mut files, Timespec::try_from(left).ok().as_ref()) {
                Ok(0) => break,
                _ => way = bus.read(&socket, scheme),
            }
        }
        if way.is_continue() {
            let scheme = scheme.clone();
            self.watch(socket, move |socket| bus.read(socket, &scheme));
        }
    }
}

impl Theme {
    /// Looks light or dark, as the desktop prefers, see [`App::color_scheme`].
    pub fn light_or_dark(app: &App, light: Look, dark: Look) -> Self {
        let look = app.color_scheme().map(move |scheme| match scheme {
            ColorScheme::Light => light.clone(),
            ColorScheme::Dark => dark.clone(),
        });
        Self::following(app.derived(look))
    }
}

/// Connects to the bus of the session, if there is one.
fn connect() -> Option<UnixStream> {
    let addresses = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
    let socket = match addresses {
        Some(all) => all
            .into_vec()
            .split(|byte| *byte == b';')
            .find_map(|address| UnixStream::connect_addr(&place(address)?).ok()),
        None => {
            let directory = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
            UnixStream::connect(directory.join("bus")).ok()
        }
    }?;
    socket.set_nonblocking(true).ok()?;
    Some(socket)
}

/// Reads an address like `unix:path=/run/user/1000/bus,guid=1234`.
fn place(address: &[u8]) -> Option<SocketAddr> {
    let parts = address.strip_prefix(b"unix:")?.split(|byte| *byte == b',');
    parts.into_iter().find_map(|part| {
        if let Some(path) = part.strip_prefix(b"path=") {
            let path = std::ffi::OsString::from_vec(unescape(path)?);
            return SocketAddr::from_pathname(path).ok();
        }
        SocketAddr::from_abstract_name(unescape(part.strip_prefix(b"abstract=")?)?).ok()
    })
}

/// Everything unusual in an address is written like `%20`.
fn unescape(text: &[u8]) -> Option<Vec<u8>> {
    let mut plain = Vec::with_capacity(text.len());
    let mut rest = text.iter();
    while let Some(byte) = rest.next() {
        plain.push(match byte {
            b'%' => {
                let digits = [*rest.next()?, *rest.next()?];
                u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
            }
            _ => *byte,
        });
    }
    Some(plain)
}

/// How far the conversation is.
#[derive(Default)]
struct Bus {
    arrived: Vec<u8>,
    is_welcome: bool,
    is_answered: bool,
}

/// The numbers of our questions. The answers name them.
const HELLO: u32 = 1;
const LISTEN: u32 = 2;
const ASK: u32 = 3;
const ASK_OLD: u32 = 4;

impl Bus {
    /// Says who we are. The other side knows this from the socket, so it needs no name.
    fn begin(&self, mut socket: &UnixStream) -> Option<()> {
        socket.write_all(b"\0AUTH EXTERNAL\r\nDATA\r\n").ok()
    }

    /// Reads what is there. After an error or a surprise, the setting stays as it is.
    fn read(&mut self, mut socket: &UnixStream, scheme: &Signal<ColorScheme>) -> ControlFlow<()> {
        let mut part = [0; 4096];
        loop {
            match socket.read(&mut part) {
                Ok(0) => return ControlFlow::Break(()),
                Ok(count) => self.arrived.extend_from_slice(&part[..count]),
                Err(why) if why.kind() == ErrorKind::Interrupted => {}
                Err(why) if why.kind() == ErrorKind::WouldBlock => return ControlFlow::Continue(()),
                Err(_) => return ControlFlow::Break(()),
            }
            if self.go_on(socket, scheme).is_none() {
                return ControlFlow::Break(());
            }
        }
    }

    /// Handles every message that is complete. `None` ends the conversation.
    fn go_on(&mut self, mut socket: &UnixStream, scheme: &Signal<ColorScheme>) -> Option<()> {
        while !self.is_welcome {
            let Some(end) = self.arrived.iter().position(|byte| *byte == b'\n') else {
                return (self.arrived.len() < 1024).then_some(());
            };
            let line: Vec<_> = self.arrived.drain(..=end).collect();
            if line.starts_with(b"OK ") {
                self.is_welcome = true;
                let mut all = b"BEGIN\r\n".to_vec();
                let bus = (
                    "org.freedesktop.DBus",
                    "/org/freedesktop/DBus",
                    "org.freedesktop.DBus",
                );
                all.extend(call(HELLO, bus, "Hello", &[]));
                let rule = format!(
                    "type='signal',sender='org.freedesktop.portal.Desktop',interface='{SETTINGS}',\
                     member='SettingChanged',arg0='{APPEARANCE}',arg1='{SCHEME}'"
                );
                all.extend(call(LISTEN, bus, "AddMatch", &[&rule]));
                all.extend(ask(ASK, "ReadOne"));
                socket.write_all(&all).ok()?;
            } else if !line.starts_with(b"DATA") {
                return None;
            }
        }
        while let Some(length) = length(&self.arrived)? {
            let message: Vec<_> = self.arrived.drain(..length).collect();
            self.handle(&Message::read(&message)?, socket, scheme)?;
        }
        Some(())
    }

    fn handle(
        &mut self,
        message: &Message<'_>,
        mut socket: &UnixStream,
        scheme: &Signal<ColorScheme>,
    ) -> Option<()> {
        let mut body = message.body;
        let is_answer = matches!(message.answers, Some(ASK | ASK_OLD));
        let value = match message.kind {
            2 if is_answer => body.number_inside()?,
            // Before 2023, there was only the other function.
            3 if message.answers == Some(ASK) => {
                return socket.write_all(&ask(ASK_OLD, "Read")).ok();
            }
            // Nobody knows the setting. It can still come.
            3 if is_answer => {
                self.is_answered = true;
                return Some(());
            }
            4 if message.member == Some("SettingChanged") => {
                if body.text()? != APPEARANCE || body.text()? != SCHEME {
                    return Some(());
                }
                body.number_inside()?
            }
            _ => return Some(()),
        };
        self.is_answered = true;
        let new = match value {
            1 => ColorScheme::Dark,
            _ => ColorScheme::Light,
        };
        if scheme.get() != new {
            scheme.set(new);
        }
        Some(())
    }
}

fn ask(number: u32, function: &str) -> Vec<u8> {
    let portal = (
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        SETTINGS,
    );
    call(number, portal, function, &[APPEARANCE, SCHEME])
}

/// Writes a message that calls a function with some texts.
fn call(
    number: u32,
    (to, object, interface): (&str, &str, &str),
    function: &str,
    texts: &[&str],
) -> Vec<u8> {
    fn align(bytes: &mut Vec<u8>, to: usize) {
        bytes.resize(bytes.len().next_multiple_of(to), 0);
    }
    fn text(bytes: &mut Vec<u8>, text: &str) {
        align(bytes, 4);
        bytes.extend((text.len() as u32).to_le_bytes());
        bytes.extend(text.as_bytes());
        bytes.push(0);
    }
    let mut body = Vec::new();
    texts.iter().for_each(|one| text(&mut body, one));
    // It begins after 16 bytes, so everything in it is aligned as in the message.
    let mut fields = Vec::new();
    let mut field = |code: u8, kind: u8, value: &str| {
        align(&mut fields, 8);
        fields.extend([code, 1, kind, 0]);
        text(&mut fields, value);
    };
    field(1, b'o', object);
    field(2, b's', interface);
    field(3, b's', function);
    field(6, b's', to);
    if !texts.is_empty() {
        align(&mut fields, 8);
        fields.extend([8, 1, b'g', 0, texts.len() as u8]);
        fields.extend(texts.iter().map(|_| b's'));
        fields.push(0);
    }
    let mut message = vec![b'l', 1, 0, 1];
    for number in [body.len(), number as usize, fields.len()] {
        message.extend((number as u32).to_le_bytes());
    }
    message.extend(fields);
    align(&mut message, 8);
    message.extend(body);
    message
}

/// The length of the first message, if it has arrived completely. The outer `None` means that this
/// cannot be one.
fn length(bytes: &[u8]) -> Option<Option<usize>> {
    let Some(start) = bytes.first_chunk::<16>() else {
        return Some(None);
    };
    let is_little = is_little(start[0])?;
    let number = |at: usize| Reader::number_at(start, at, is_little).map(|n| n as usize);
    let (body, fields) = (number(4)?, number(12)?);
    if body > MAX_MESSAGE || fields > MAX_MESSAGE {
        return None;
    }
    let length = (16 + fields).next_multiple_of(8) + body;
    Some((bytes.len() >= length).then_some(length))
}

fn is_little(mark: u8) -> Option<bool> {
    match mark {
        b'l' => Some(true),
        b'B' => Some(false),
        _ => None,
    }
}

/// The parts of a message that matter here.
struct Message<'a> {
    kind: u8,
    member: Option<&'a str>,
    answers: Option<u32>,
    body: Reader<'a>,
}

impl<'a> Message<'a> {
    fn read(bytes: &'a [u8]) -> Option<Self> {
        let is_little = is_little(*bytes.first()?)?;
        let end = 16 + Reader::number_at(bytes, 12, is_little)? as usize;
        let mut fields = Reader {
            bytes: bytes.get(..end)?,
            at: 16,
            is_little,
        };
        let body = Reader {
            bytes: bytes.get(end.next_multiple_of(8)..)?,
            at: 0,
            is_little,
        };
        let (mut member, mut answers) = (None, None);
        while fields.at < end {
            fields.align(8);
            let code = fields.byte()?;
            match (code, fields.kind()?) {
                (3, "s") => member = Some(fields.text()?),
                (5, "u") => answers = Some(fields.number()?),
                (_, "s" | "o") => drop(fields.text()?),
                (_, "g") => drop(fields.kind()?),
                (_, "u") => drop(fields.number()?),
                _ => return None,
            }
        }
        Some(Self {
            kind: *bytes.get(1)?,
            member,
            answers,
            body,
        })
    }
}

/// Reads values one after the other. `None` means that they are not what they should be.
#[derive(Clone, Copy)]
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    is_little: bool,
}

impl<'a> Reader<'a> {
    fn number_at(bytes: &[u8], at: usize, is_little: bool) -> Option<u32> {
        let four = *bytes.get(at..)?.first_chunk()?;
        Some(match is_little {
            true => u32::from_le_bytes(four),
            false => u32::from_be_bytes(four),
        })
    }

    fn align(&mut self, to: usize) {
        self.at = self.at.next_multiple_of(to);
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = self.bytes.get(self.at)?;
        self.at += 1;
        Some(*byte)
    }

    fn number(&mut self) -> Option<u32> {
        self.align(4);
        let number = Self::number_at(self.bytes, self.at, self.is_little)?;
        self.at += 4;
        Some(number)
    }

    fn part(&mut self, length: usize) -> Option<&'a str> {
        let part = self.bytes.get(self.at..self.at.checked_add(length)?)?;
        // A zero byte follows.
        self.at += length + 1;
        std::str::from_utf8(part).ok()
    }

    fn text(&mut self) -> Option<&'a str> {
        let length = self.number()? as usize;
        self.part(length)
    }

    /// What kind of value follows.
    fn kind(&mut self) -> Option<&'a str> {
        let length = self.byte()?.into();
        self.part(length)
    }

    /// A number that says of itself that it is one. The older function wraps it twice.
    fn number_inside(&mut self) -> Option<u32> {
        for _ in 0..4 {
            match self.kind()? {
                "v" => {}
                "u" => return self.number(),
                _ => return None,
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
