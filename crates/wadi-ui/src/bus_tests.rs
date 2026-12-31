//! The other side of a conversation, for all tests of topics.

use std::cell::RefCell;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::thread::JoinHandle;

use super::*;

/// The other side of the conversation. It answers when a test wants it to.
pub(crate) struct Server {
    pub(crate) socket: UnixStream,
    pub(crate) calls: Vec<(u32, String)>,
}

/// One message to us. `is_little` is the order of the bytes.
pub(crate) fn message(
    kind: u8,
    answers: Option<u32>,
    member: &str,
    body: &[u8],
    is_little: bool,
) -> Vec<u8> {
    let number = |n: usize| match is_little {
        true => (n as u32).to_le_bytes(),
        false => (n as u32).to_be_bytes(),
    };
    let mut fields = Vec::new();
    if let Some(answers) = answers {
        fields.extend([5, 1, b'u', 0]);
        fields.extend(number(answers as usize));
    }
    if !member.is_empty() {
        fields.resize(fields.len().next_multiple_of(8), 0);
        fields.extend([3, 1, b's', 0]);
        fields.extend(number(member.len()));
        fields.extend(member.as_bytes());
        fields.push(0);
    }
    let mut all = vec![if is_little { b'l' } else { b'B' }, kind, 0, 1];
    for n in [body.len(), 7, fields.len()] {
        all.extend(number(n));
    }
    all.extend(fields);
    all.resize(all.len().next_multiple_of(8), 0);
    all.extend(body);
    all
}

impl Server {
    /// Greets, and reads as many calls.
    pub(crate) fn greet(socket: UnixStream, calls: usize) -> Self {
        let mut server = Self {
            socket,
            calls: Vec::new(),
        };
        let mut words = [0; 64];
        let count = server.socket.read(&mut words).unwrap();
        assert_eq!(&words[..count], b"\0AUTH EXTERNAL\r\nDATA\r\n");
        server.say(b"DATA\r\nOK 1234\r\n");
        let mut begin = [0; 7];
        server.socket.read_exact(&mut begin).unwrap();
        assert_eq!(&begin, b"BEGIN\r\n");
        (0..calls).for_each(|_| server.listen());
        server
    }

    pub(crate) fn say(&mut self, words: &[u8]) {
        self.socket.write_all(words).unwrap();
    }

    pub(crate) fn listen(&mut self) {
        let mut start = [0; 16];
        self.socket.read_exact(&mut start).unwrap();
        let number = |at: usize| Reader::number_at(&start, at, true).unwrap() as usize;
        let length = (16 + number(12)).next_multiple_of(8) + number(4);
        let mut all = start.to_vec();
        all.resize(length, 0);
        self.socket.read_exact(&mut all[16..]).unwrap();
        assert_eq!(self::length(&all), Some(Some(length)));
        let message = Message::read(&all).unwrap();
        assert_eq!(message.kind, 1);
        self.calls
            .push((number(8) as u32, message.member.unwrap().to_owned()));
    }
}

/// Goes on with a conversation that [`App::talk`] began.
pub(crate) fn read(app: &App) {
    let watches = app.events().watches.borrow().clone();
    for watch in watches {
        if watch.call().is_break() {
            app.events().watches.borrow_mut().clear();
        }
    }
}

/// Goes on until the other side has said everything, and hears it. That can take longer than the patience of
/// [`App::talk`] on a busy computer, and the other side waits for our words too.
pub(crate) fn finish(app: &App, other_side: JoinHandle<()>) {
    while !other_side.is_finished() {
        read(app);
        std::thread::sleep(Duration::from_millis(1));
    }
    other_side.join().unwrap();
    read(app);
}

pub(crate) fn is_listening(app: &App) -> bool {
    !app.events().watches.borrow().is_empty()
}

#[test]
fn reads_addresses() {
    let path = |address: &str| {
        let place = place(address.as_bytes())?;
        place.as_pathname().map(|path| path.display().to_string())
    };
    assert_eq!(path("unix:path=/run/bus").unwrap(), "/run/bus");
    let long = "unix:guid=1,path=/run/a%20b";
    assert_eq!(path(long).unwrap(), "/run/a b");
    for wrong in [
        "",
        "tcp:host=a",
        "unix:",
        "unix:path=/a%2",
        "unix:path=/%zz",
    ] {
        assert_eq!(path(wrong), None);
    }
    let hidden = place(b"unix:abstract=/tmp/x").unwrap();
    assert_eq!(hidden.as_abstract_name(), Some(&b"/tmp/x"[..]));
}

/// Remembers the names of the signals.
struct Log(Rc<RefCell<Vec<String>>>);

impl Topic for Log {
    fn rules(&self) -> Vec<String> {
        Vec::new()
    }

    fn questions(&self) -> Vec<u8> {
        Vec::new()
    }

    fn hear(&mut self, message: &Message<'_>) -> Option<Vec<u8>> {
        let member = message.member.unwrap_or("nothing");
        self.0.borrow_mut().push(member.to_owned());
        Some(Vec::new())
    }

    fn is_answered(&self) -> bool {
        true
    }
}

/// Every program of the session can send us something. That must not end the conversation, and nothing of it is
/// kept.
#[test]
fn strange_messages_are_left_out() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    ours.set_nonblocking(true).unwrap();
    theirs.set_nonblocking(true).unwrap();
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut bus = Bus::new(Log(Rc::clone(&log)));
    bus.is_welcome = true;
    let mut say = |mut words: &[u8]| {
        while !words.is_empty() {
            let count = (&theirs).write(words).unwrap_or_default();
            words = &words[count..];
            assert!(bus.read(&ours).is_continue(), "the conversation is over");
            assert!(bus.arrived.len() < 2 * MAX_MESSAGE, "it keeps too much");
        }
    };
    say(&message(4, None, "First", b"", true));
    // Longer than anything that we ask for.
    say(&message(1, None, "Long", &vec![b'x'; 3_000_000], true));
    say(&message(4, None, "Second", b"", false));
    // A field that nobody knows, with a value that is a list.
    let mut odd = message(4, None, "", b"", true);
    odd[12] = 16;
    odd.extend([200, 2, b'a', b'y', 0, 0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0]);
    say(&odd);
    say(&message(4, None, "Third", b"", true));
    assert_eq!(*log.borrow(), ["First", "Second", "Third"]);
    // But no message can be longer than this, so the other side does not speak D-Bus.
    let mut wrong = message(4, None, "", b"", true);
    wrong[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    (&theirs).write_all(&wrong).unwrap();
    assert!(bus.read(&ours).is_break());
}

/// Whatever is damaged, nothing panics.
#[test]
fn reads_damaged_messages() {
    let good = message(2, Some(3), "Member", b"\x01u\0\0\x01\0\0\0", true);
    for at in 0..good.len() {
        for byte in [0, 1, 7, 127, 255] {
            let mut bytes = good.clone();
            bytes[at] = byte;
            if let Some(Some(length)) = length(&bytes)
                && let Some(message) = bytes.get(..length).and_then(Message::read)
            {
                let mut body = message.body;
                let _ = (body.text(), body.number_inside());
            }
        }
        let _ = (length(&good[..at]), Message::read(&good[..at]));
    }
}
