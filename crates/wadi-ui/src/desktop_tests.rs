use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Instant;

use super::*;
use crate::bus::tests::{Server, finish, is_listening, message, read};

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

/// An application whose bus does what a function says, on a thread of its own.
fn follow(server: impl FnOnce(UnixStream) + Send + 'static) -> (App, Preferences) {
    follow_with(PATIENCE, server)
}

fn follow_with(
    patience: Duration,
    server: impl FnOnce(UnixStream) + Send + 'static,
) -> (App, Preferences) {
    let app = App::without_system_fonts();
    let preferences = Preferences {
        scheme: app.signal(ColorScheme::Light),
        contrast: app.signal(false),
        less_motion: app.signal(false),
    };
    let (ours, theirs) = UnixStream::pair().unwrap();
    ours.set_nonblocking(true).unwrap();
    let thread = std::thread::spawn(move || server(theirs));
    let appearance = Appearance::new(&app, preferences.clone());
    app.talk(ours, appearance, patience);
    finish(&app, thread);
    (app, preferences)
}

fn known(preferences: &Preferences) -> (ColorScheme, bool, bool) {
    let Preferences {
        scheme,
        contrast,
        less_motion,
    } = preferences;
    (scheme.get(), contrast.get(), less_motion.get())
}

/// The greeting, three rules and three questions.
fn greet(socket: UnixStream) -> Server {
    Server::greet(socket, 7)
}

const SCHEME: &str = NAMES[0];
const NOTHING: (ColorScheme, bool, bool) = (ColorScheme::Light, false, false);

#[test]
fn asks_once_and_follows() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (app, preferences) = follow(move |socket| {
        let mut server = greet(socket);
        let names: Vec<_> = server.calls.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(names[..4], ["Hello", "AddMatch", "AddMatch", "AddMatch"]);
        assert_eq!(names[4..], ["ReadOne"; 3]);
        // What else the bus says does not matter.
        server.say(&message(2, Some(1), "", b"\x04\0\0\0:1.5\0", true));
        server.say(&message(4, None, "NameAcquired", b"\x04\0\0\0:1.5\0", true));
        server.say(&message(2, Some(2), "", b"", true));
        for setting in 0..3 {
            let answer = value(1, false, true);
            server.say(&message(2, Some(ASK + setting), "", &answer, true));
        }
        sender.send(server).unwrap();
    });
    assert_eq!(known(&preferences), (ColorScheme::Dark, true, true));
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
        assert_eq!(known(&preferences), (wanted, true, true));
    }
    server.say(&changed("contrast", 2));
    server.say(&changed("accent-color", 7));
    server.say(&changed("reduced-motion", 0));
    read(&app);
    assert_eq!(known(&preferences), NOTHING);
    assert!(is_listening(&app));
    drop(server);
    read(&app);
    assert!(!is_listening(&app));
}

/// Somebody who gets sick from things that move tells the desktop only once.
#[test]
fn things_move_as_the_desktop_prefers() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (app, _) = follow(move |socket| sender.send(greet(socket)).unwrap());
    let mut server = receiver.recv().unwrap();
    // How much of a way is left after half of the time.
    let moves = || {
        let viewport = crate::Viewport::new(20, 20, 1.0).unwrap();
        let mut page = crate::Headless::new(&app, viewport);
        let tree = page.tree_mut();
        let (root, black) = (tree.root(), crate::Color::rgb(0, 0, 0));
        let motion = crate::Motion::over(Duration::from_secs(1), crate::Curve::Linear);
        tree.animate(root, crate::Property::Background, motion)
            .unwrap();
        page.draw().unwrap();
        let tree = page.tree_mut();
        tree.set(root, crate::Property::Background, black).unwrap();
        page.draw().unwrap();
        page.picture().pixel(0, 0) != Some([0, 0, 0, 255])
    };
    assert!(moves());
    server.say(&changed("reduced-motion", 1));
    read(&app);
    assert!(!moves());
    server.say(&changed("reduced-motion", 0));
    read(&app);
    assert!(moves());
    // The application knows better, for example from a setting of its own.
    app.reduce_motion(false);
    server.say(&changed("reduced-motion", 1));
    read(&app);
    assert!(moves());
}

#[test]
fn older_desktops_and_other_computers_answer_too() {
    let (_, preferences) = follow(|socket| {
        let mut server = greet(socket);
        for setting in [2, 0, 1] {
            server.say(&message(3, Some(ASK + setting), "", b"", true));
            server.listen();
            let call = server.calls.last().unwrap();
            assert_eq!(*call, (ASK_OLD + setting, "Read".to_owned()));
            let answer = value(u32::from(setting < 2), true, false);
            server.say(&message(2, Some(ASK_OLD + setting), "", &answer, false));
        }
    });
    assert_eq!(known(&preferences), (ColorScheme::Dark, true, false));
}

#[test]
fn without_an_answer_it_goes_on() {
    // Nobody knows the settings: this does not wait.
    let start = Instant::now();
    let patience = Duration::from_secs(60);
    let (app, preferences) = follow_with(patience, |socket| {
        let mut server = greet(socket);
        for setting in 0..3 {
            server.say(&message(3, Some(ASK + setting), "", b"", true));
            server.listen();
            server.say(&message(3, Some(ASK_OLD + setting), "", b"", true));
        }
        std::mem::forget(server.socket);
    });
    assert!(start.elapsed() < patience);
    assert_eq!(known(&preferences), NOTHING);
    assert!(is_listening(&app));

    // Nobody says anything: this waits for a moment, and still hears it later.
    let (sender, receiver) = std::sync::mpsc::channel();
    let start = Instant::now();
    let (app, preferences) = follow(move |socket| sender.send(greet(socket)).unwrap());
    assert!(start.elapsed() >= PATIENCE);
    let mut server = receiver.recv().unwrap();
    server.say(&message(2, Some(ASK), "", &value(1, false, true), true));
    read(&app);
    assert_eq!(known(&preferences), (ColorScheme::Dark, false, false));
}

#[test]
fn nonsense_changes_nothing() {
    let good = message(2, Some(ASK), "", &value(1, false, true), true);
    let mut wrong_kind = good.clone();
    let at = wrong_kind.len() - 8;
    wrong_kind[at + 1] = b's';
    let mut huge = good.clone();
    huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut long = good.clone();
    long[12..16].copy_from_slice(&(64 * 1024 + 1_u32).to_le_bytes());
    let mut first = good.clone();
    first[0] = b'x';
    // After the last two, nobody knows where the next message begins.
    for (bytes, goes_on) in [
        (wrong_kind, true),
        (long, true),
        (huge, false),
        (first, false),
    ] {
        let (app, preferences) = follow(move |socket| {
            let mut server = greet(socket);
            server.say(&bytes);
            std::mem::forget(server.socket);
        });
        assert_eq!(known(&preferences), NOTHING);
        assert_eq!(is_listening(&app), goes_on);
    }
    let (app, _) = follow(|mut socket| {
        socket.write_all(b"REJECTED EXTERNAL\r\n").unwrap();
        std::mem::forget(socket);
    });
    assert!(!is_listening(&app));
}
