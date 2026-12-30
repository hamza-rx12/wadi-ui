//! As much of the protocol of D-Bus as it takes to ask for a few settings, and to hear when they change.
//!
//! It can call functions with texts only, and offers nothing itself. Each [`Topic`] has a connection of its own.

use std::io::{ErrorKind, Read, Write};
use std::ops::ControlFlow;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::App;

/// No answer to our questions is as long as this. Longer messages are left out.
const MAX_MESSAGE: usize = 64 * 1024;

/// D-Bus allows no longer ones.
const LONGEST: usize = 128 * 1024 * 1024;

/// The kinds of messages that arrive.
pub(crate) const ANSWER: u8 = 2;
pub(crate) const ERROR: u8 = 3;
pub(crate) const SIGNAL: u8 = 4;

/// The numbers of the first calls. A topic uses other ones, to know its answers.
const HELLO: u32 = 1;
const LISTEN: u32 = 2;

/// What a conversation is about.
pub(crate) trait Topic {
    /// The signals that it wants to hear, as rules of D-Bus.
    fn rules(&self) -> Vec<String>;

    /// The first questions, one [`call`] after the other.
    fn questions(&self) -> Vec<u8>;

    /// Hears a message, and returns what to ask then. `None` means that it makes no sense, so it is left out.
    fn hear(&mut self, message: &Message<'_>) -> Option<Vec<u8>>;

    /// Whether every question has an answer.
    fn is_answered(&self) -> bool;
}

impl App {
    /// Talks on a new connection, and goes on with that in [`App::run`]. It waits for the answers to the first
    /// questions, but not longer than `patience`.
    pub(crate) fn talk(&self, socket: UnixStream, topic: impl Topic + 'static, patience: Duration) {
        let mut bus = Bus::new(topic);
        let until = Instant::now() + patience;
        let mut way = match bus.greet(&socket) {
            Some(()) => ControlFlow::Continue(()),
            None => ControlFlow::Break(()),
        };
        while way.is_continue() && !bus.topic.is_answered() {
            let left = until.saturating_duration_since(Instant::now());
            let mut files = [PollFd::new(&socket, PollFlags::IN)];
            match poll(&mut files, Timespec::try_from(left).ok().as_ref()) {
                Ok(0) => break,
                _ => way = bus.read(&socket),
            }
        }
        if way.is_continue() {
            self.watch(socket, move |socket| bus.read(socket));
        }
    }
}

/// Connects to the bus of the session, if there is one.
pub(crate) fn connect() -> Option<UnixStream> {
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
struct Bus<T> {
    topic: T,
    arrived: Vec<u8>,
    /// How much of the next bytes belongs to a message that is too long.
    left_out: usize,
    is_welcome: bool,
}

impl<T: Topic> Bus<T> {
    fn new(topic: T) -> Self {
        Self {
            topic,
            arrived: Vec::new(),
            left_out: 0,
            is_welcome: false,
        }
    }

    /// Says who we are. The other side knows this from the socket, so it needs no name.
    fn greet(&self, mut socket: &UnixStream) -> Option<()> {
        socket.write_all(b"\0AUTH EXTERNAL\r\nDATA\r\n").ok()
    }

    /// Reads what is there. After an error or a surprise, everything stays as it is.
    fn read(&mut self, mut socket: &UnixStream) -> ControlFlow<()> {
        let mut part = [0; 4096];
        loop {
            match socket.read(&mut part) {
                Ok(0) => return ControlFlow::Break(()),
                Ok(count) => self.arrived.extend_from_slice(&part[..count]),
                Err(why) if why.kind() == ErrorKind::Interrupted => {}
                Err(why) if why.kind() == ErrorKind::WouldBlock => return ControlFlow::Continue(()),
                Err(_) => return ControlFlow::Break(()),
            }
            if self.go_on(socket).is_none() {
                return ControlFlow::Break(());
            }
        }
    }

    /// Handles every message that is complete. `None` ends the conversation.
    fn go_on(&mut self, mut socket: &UnixStream) -> Option<()> {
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
                for rule in self.topic.rules() {
                    all.extend(call(LISTEN, bus, "AddMatch", &[&rule]));
                }
                all.extend(self.topic.questions());
                socket.write_all(&all).ok()?;
            } else if !line.starts_with(b"DATA") {
                return None;
            }
        }
        // Every program of the session can send us something, so a strange message is no reason to stop.
        loop {
            let gone = self.left_out.min(self.arrived.len());
            self.arrived.drain(..gone);
            self.left_out -= gone;
            let Some(length) = length(&self.arrived)? else {
                return Some(());
            };
            if length > MAX_MESSAGE {
                self.left_out = length;
                continue;
            }
            if self.arrived.len() < length {
                return Some(());
            }
            let message: Vec<_> = self.arrived.drain(..length).collect();
            let message = Message::read(&message);
            let more = message.and_then(|message| self.topic.hear(&message));
            if let Some(more) = more.filter(|more| !more.is_empty()) {
                socket.write_all(&more).ok()?;
            }
        }
    }
}

/// Writes a message that calls a function with some texts.
pub(crate) fn call(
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

/// The same call, but it fails if the service does not run yet.
#[cfg(feature = "accessibility")]
pub(crate) fn without_start(mut message: Vec<u8>) -> Vec<u8> {
    message[2] |= 2;
    message
}

/// The length of the first message, if its start has arrived. The outer `None` means that this cannot be one.
fn length(bytes: &[u8]) -> Option<Option<usize>> {
    let Some(start) = bytes.first_chunk::<16>() else {
        return Some(None);
    };
    let is_little = is_little(start[0])?;
    let number = |at: usize| Reader::number_at(start, at, is_little).map(|n| n as usize);
    let (body, fields) = (number(4)?, number(12)?);
    if body > LONGEST || fields > LONGEST {
        return None;
    }
    Some(Some((16 + fields).next_multiple_of(8) + body))
}

fn is_little(mark: u8) -> Option<bool> {
    match mark {
        b'l' => Some(true),
        b'B' => Some(false),
        _ => None,
    }
}

/// The parts of a message that matter here.
pub(crate) struct Message<'a> {
    /// [`ANSWER`], [`ERROR`] or [`SIGNAL`].
    pub(crate) kind: u8,
    pub(crate) member: Option<&'a str>,
    /// The number of the question that this is for.
    pub(crate) answers: Option<u32>,
    pub(crate) body: Reader<'a>,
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
pub(crate) struct Reader<'a> {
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

    pub(crate) fn text(&mut self) -> Option<&'a str> {
        let length = self.number()? as usize;
        self.part(length)
    }

    /// What kind of value follows.
    fn kind(&mut self) -> Option<&'a str> {
        let length = self.byte()?.into();
        self.part(length)
    }

    /// A number that says of itself that it is one, or yes or no as 1 or 0. An older function of the desktop
    /// wraps it twice.
    pub(crate) fn number_inside(&mut self) -> Option<u32> {
        for _ in 0..4 {
            match self.kind()? {
                "v" => {}
                "u" | "b" => return self.number(),
                _ => return None,
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "bus_tests.rs"]
pub(crate) mod tests;
