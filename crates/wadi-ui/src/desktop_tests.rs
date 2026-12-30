use std::os::unix::net::UnixStream;

use super::*;

/// The other side of the conversation. It answers when a test wants it to.
struct Server {
    socket: UnixStream,
    calls: Vec<(u32, String)>,
}

/// One message to us. `is_little` is the order of the bytes.
fn message(kind: u8, answers: Option<u32>, member: &str, body: &[u8], is_little: bool) -> Vec<u8> {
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

/// The setting as the newer function returns it, or as the older one does.
fn value(scheme: u32, is_old: bool, is_little: bool) -> Vec<u8> {
    let mut body = Vec::new();
    if is_old {
        body.extend(b"\x01v\0");
    }
    body.extend(b"\x01u\0");
    body.resize(body.len().next_multiple_of(4), 0);
    body.extend(match is_little {
        true => scheme.to_le_bytes(),
        false => scheme.to_be_bytes(),
    });
    body
}

fn changed(setting: &str, scheme: u32) -> Vec<u8> {
    let mut body = Vec::new();
    for text in [APPEARANCE, setting] {
        body.resize(body.len().next_multiple_of(4), 0);
        body.extend((text.len() as u32).to_le_bytes());
        body.extend(text.as_bytes());
        body.push(0);
    }
    body.extend(b"\x01u\0");
    body.resize(body.len().next_multiple_of(4), 0);
    body.extend(scheme.to_le_bytes());
    message(4, None, "SettingChanged", &body, true)
}

impl Server {
    /// Greets, and reads the calls that come then.
    fn greet(socket: UnixStream) -> Self {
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
        (0..3).for_each(|_| server.listen());
        server
    }

    fn say(&mut self, words: &[u8]) {
        self.socket.write_all(words).unwrap();
    }

    fn listen(&mut self) {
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

/// An application whose bus does what a function says, on a thread of its own.
fn follow(server: impl FnOnce(UnixStream) + Send + 'static) -> (App, Signal<ColorScheme>) {
    let app = App::without_system_fonts();
    let scheme = app.signal(ColorScheme::Light);
    let (ours, theirs) = UnixStream::pair().unwrap();
    ours.set_nonblocking(true).unwrap();
    let thread = std::thread::spawn(move || server(theirs));
    app.follow(ours, &scheme);
    thread.join().unwrap();
    (app, scheme)
}

/// Goes on with a conversation that `follow` began.
fn read(app: &App) {
    let watches = app.events().watches.borrow().clone();
    for watch in watches {
        if watch.call().is_break() {
            app.events().watches.borrow_mut().clear();
        }
    }
}

fn is_listening(app: &App) -> bool {
    !app.events().watches.borrow().is_empty()
}

#[test]
fn asks_once_and_follows() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (app, scheme) = follow(move |socket| {
        let mut server = Server::greet(socket);
        let names: Vec<_> = server.calls.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(names, ["Hello", "AddMatch", "ReadOne"]);
        // What else the bus says does not matter.
        server.say(&message(2, Some(HELLO), "", b"\x04\0\0\0:1.5\0", true));
        server.say(&message(4, None, "NameAcquired", b"\x04\0\0\0:1.5\0", true));
        server.say(&message(2, Some(LISTEN), "", b"", true));
        server.say(&message(2, Some(ASK), "", &value(1, false, true), true));
        sender.send(server).unwrap();
    });
    assert_eq!(scheme.get(), ColorScheme::Dark);
    let mut server = receiver.recv().unwrap();
    for (told, wanted) in [
        (2, ColorScheme::Light),
        (1, ColorScheme::Dark),
        // No preference, and one that nobody knows yet.
        (0, ColorScheme::Light),
        (1, ColorScheme::Dark),
        (9, ColorScheme::Light),
    ] {
        // A message can come in any pieces.
        let message = changed(SCHEME, told);
        let (first, second) = message.split_at(told as usize * 9 + 5);
        server.say(first);
        read(&app);
        server.say(second);
        read(&app);
        assert_eq!(scheme.get(), wanted);
    }
    server.say(&changed("contrast", 1));
    read(&app);
    assert_eq!(scheme.get(), ColorScheme::Light);
    assert!(is_listening(&app));
    drop(server);
    read(&app);
    assert!(!is_listening(&app));
}

#[test]
fn older_desktops_and_other_computers_answer_too() {
    let (_, scheme) = follow(|socket| {
        let mut server = Server::greet(socket);
        server.say(&message(3, Some(ASK), "", b"", true));
        server.listen();
        assert_eq!(server.calls[3], (ASK_OLD, "Read".to_owned()));
        server.say(&message(
            2,
            Some(ASK_OLD),
            "",
            &value(1, true, false),
            false,
        ));
    });
    assert_eq!(scheme.get(), ColorScheme::Dark);
}

#[test]
fn without_an_answer_it_goes_on() {
    // Nobody knows the setting: this does not wait.
    let (app, scheme) = follow(|socket| {
        let mut server = Server::greet(socket);
        server.say(&message(3, Some(ASK), "", b"", true));
        server.listen();
        server.say(&message(3, Some(ASK_OLD), "", b"", true));
        std::mem::forget(server.socket);
    });
    assert_eq!(scheme.get(), ColorScheme::Light);
    assert!(is_listening(&app));

    // Nobody says anything: this waits for a moment, and still hears it later.
    let (sender, receiver) = std::sync::mpsc::channel();
    let start = Instant::now();
    let (app, scheme) = follow(move |socket| sender.send(Server::greet(socket)).unwrap());
    assert!(start.elapsed() >= PATIENCE);
    let mut server = receiver.recv().unwrap();
    server.say(&message(2, Some(ASK), "", &value(1, false, true), true));
    read(&app);
    assert_eq!(scheme.get(), ColorScheme::Dark);
}

#[test]
fn nonsense_ends_the_conversation() {
    let good = message(2, Some(ASK), "", &value(1, false, true), true);
    let mut wrong_kind = good.clone();
    let at = wrong_kind.len() - 8;
    wrong_kind[at + 1] = b's';
    let mut huge = good.clone();
    huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut long = good.clone();
    long[12..16].copy_from_slice(&(MAX_MESSAGE as u32 + 1).to_le_bytes());
    let mut first = good.clone();
    first[0] = b'x';
    for bytes in [wrong_kind, huge, long, first] {
        let (app, scheme) = follow(move |socket| {
            let mut server = Server::greet(socket);
            server.say(&bytes);
            std::mem::forget(server.socket);
        });
        assert_eq!(scheme.get(), ColorScheme::Light);
        assert!(!is_listening(&app));
    }
    let (app, _) = follow(|mut socket| {
        socket.write_all(b"REJECTED EXTERNAL\r\n").unwrap();
        std::mem::forget(socket);
    });
    assert!(!is_listening(&app));

    // Whatever is damaged, nothing panics.
    for at in 0..good.len() {
        for byte in [0, 1, 7, 127, 255] {
            let mut bytes = good.clone();
            bytes[at] = byte;
            if let Some(Some(length)) = length(&bytes)
                && let Some(message) = Message::read(&bytes[..length])
            {
                let mut body = message.body;
                let _ = (body.text(), body.number_inside());
            }
        }
        let _ = (length(&good[..at]), Message::read(&good[..at]));
    }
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
