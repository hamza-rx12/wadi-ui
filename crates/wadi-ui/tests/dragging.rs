//! What is dragged and dropped, and files on the clipboard, on a compositor that lives in the test.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;
#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;
#[path = "../../../tests/support/session.rs"]
mod session;

use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use compositor::{EVERYTHING, keymap};
use random::Random;
use session::{Session, options};
use wadi_ui::{Content, ElementId, Kinds, Signal, States, Theme, Window};
use wayland_server::Resource;

/// What a file manager offers.
const FILES: [&str; 3] = ["text/plain;charset=utf-8", "text/uri-list", "image/png"];
const TEXT: [&str; 2] = ["text/plain", "text/plain;charset=utf-8"];

/// A window with a page that takes files, a field on it, and below that a card that gives a file.
struct Desk {
    session: Session,
    window: Window,
    got: Rc<RefCell<Vec<Content>>>,
    text: Signal<String>,
    states: Signal<States>,
    clicks: Signal<usize>,
    card: ElementId,
}

const PAGE: (f64, f64) = (100.0, 50.0);
const FIELD: (f64, f64) = (100.0, 10.0);
const CARD: (f64, f64) = (100.0, 90.0);

fn given() -> Content {
    vec![PathBuf::from("/tmp/a file")].into()
}

impl Desk {
    fn new() -> Self {
        let mut session = Session::new(EVERYTHING);
        session.app.reduce_motion(true);
        let window = session.open(&options(200, 100));
        let text = session.app.signal(String::new());
        let states = session.app.signal(States::default());
        let got = Rc::<RefCell<Vec<Content>>>::default();
        let clicks = session.app.signal(0);
        let mut card = None;
        window
            .build(&Theme::default(), |ui| {
                let log = Rc::clone(&got);
                let page = ui.column().height(80).shrink(0);
                let page = page.on_receive(Kinds::FILES, move |content| {
                    log.borrow_mut().push(content.clone());
                });
                let known = states.clone();
                page.background(move |_: &wadi_ui::Look, new: States| {
                    known.set(new);
                    wadi_ui::Color::rgb(250, 250, 250)
                })
                .children(|ui| {
                    ui.field("Text", &text, "").height(24).focus();
                });
                let clicked = clicks.clone();
                let below = ui.column().height(20).on_give(|| Some(given()));
                let below = below.on_click(move || clicked.update(|count| *count += 1));
                card = Some(below.id());
            })
            .unwrap();
        session.settle();
        session.compositor.desk.type_into(0, &[]);
        session.settle();
        Self {
            session,
            window,
            got,
            text,
            states,
            clicks,
            card: card.unwrap(),
        }
    }

    fn drag_in(&mut self, at: (f64, f64), names: &[&str]) {
        self.session.compositor.drag_in(0, at, names);
        self.session.settle();
    }

    fn let_go(&mut self) -> bool {
        let is_taken = self.session.compositor.desk.let_go();
        self.session.settle();
        is_taken
    }

    /// The other application sends what our window asked for.
    #[track_caller]
    fn send(&mut self, name: &str, parts: &[&[u8]]) {
        let (asked, pipe) = self.session.compositor.desk.dragging.asked.remove(0);
        assert_eq!(asked, name);
        let mut pipe = std::fs::File::from(pipe);
        for part in parts {
            pipe.write_all(part).unwrap();
            self.session.settle();
        }
        drop(pipe);
        self.session.settle();
    }

    fn press(&mut self, (x, y): (f64, f64)) {
        let desk = &mut self.session.compositor.desk;
        desk.point_at(0, x, y);
        desk.button(true);
        self.session.settle();
    }

    fn pull(&mut self, (x, y): (f64, f64)) {
        self.session.compositor.desk.move_to(x, y);
        self.session.settle();
    }

    fn counts(&self) -> (usize, usize) {
        let dragging = &self.session.compositor.desk.dragging;
        (dragging.finished, dragging.cancelled)
    }

    fn ctrl(&mut self, key: u32) {
        let desk = &mut self.session.compositor.desk;
        desk.modifiers(keymap::CTRL_MASK, 0);
        desk.key(key, true);
        desk.key(key, false);
        desk.modifiers(0, 0);
        self.session.settle();
    }
}

#[test]
fn files_of_another_application_are_dropped() {
    let mut desk = Desk::new();
    for turn in 1..=3 {
        desk.drag_in(FIELD, &FILES);
        let accepted = &desk.session.compositor.desk.dragging.accepted;
        assert_eq!(accepted.as_deref(), Some("text/uri-list"));
        assert!(desk.states.get().dropping);
        desk.session.compositor.desk.drag_to(PAGE.0, PAGE.1);
        desk.session.settle();
        assert!(desk.let_go());
        assert!(!desk.states.get().dropping);
        let parts: [&[u8]; 2] = [b"file:///a%20", b"b\r\nfile:///c\r\n"];
        desk.send("text/uri-list", &parts);
        let expected: Content = vec![PathBuf::from("/a b"), PathBuf::from("/c")].into();
        assert_eq!(desk.got.take(), [expected]);
        assert_eq!(desk.counts(), (turn, 0));
    }
}

#[test]
fn text_of_another_application_lands_where_it_was_dropped() {
    let mut desk = Desk::new();
    desk.text.set("ab".to_owned());
    desk.session.settle();
    desk.drag_in(PAGE, &TEXT);
    assert_eq!(desk.session.compositor.desk.dragging.accepted, None);
    // The start of the field, and then behind its text.
    desk.session.compositor.desk.drag_to(1.0, FIELD.1);
    desk.session.settle();
    let accepted = &desk.session.compositor.desk.dragging.accepted;
    assert_eq!(accepted.as_deref(), Some("text/plain;charset=utf-8"));
    assert!(desk.let_go());
    desk.send("text/plain;charset=utf-8", &["né ".as_bytes()]);
    assert_eq!(desk.text.get(), "né ab");
    assert_eq!(desk.counts(), (1, 0));
}

#[test]
fn what_nobody_takes_is_refused() {
    let mut desk = Desk::new();
    desk.drag_in(PAGE, &["image/png"]);
    assert!(!desk.let_go());
    assert_eq!(desk.counts(), (0, 1));
    desk.drag_in(CARD, &FILES);
    assert!(!desk.let_go());
    // It was accepted before it left again.
    desk.drag_in(PAGE, &FILES);
    assert!(desk.states.get().dropping);
    desk.session.compositor.desk.drag_to(CARD.0, CARD.1);
    desk.session.settle();
    assert!(!desk.states.get().dropping);
    assert!(!desk.let_go());
    desk.drag_in(PAGE, &FILES);
    desk.session.compositor.desk.drag_out();
    desk.session.settle();
    assert!(!desk.states.get().dropping);
    assert_eq!(desk.got.take(), []);
    // A list without files is nothing, and the other side learns it.
    desk.drag_in(PAGE, &FILES);
    assert!(desk.let_go());
    desk.send("text/uri-list", &[b"https://example.org/\r\n"]);
    assert_eq!(desk.got.take(), []);
    assert_eq!(desk.counts(), (0, 4));
}

#[test]
fn another_application_can_vanish_in_the_middle() {
    let mut desk = Desk::new();
    // While it is over the window.
    desk.drag_in(PAGE, &FILES);
    desk.session.compositor.desk.drag_out();
    desk.session.settle();
    // After somebody let go, before it sent anything.
    desk.drag_in(PAGE, &FILES);
    assert!(desk.let_go());
    desk.session.compositor.desk.dragging.asked.clear();
    desk.session.settle();
    assert_eq!(desk.counts(), (0, 1));
    // The next one works, also while the last one still owes something.
    desk.drag_in(PAGE, &FILES);
    assert!(desk.let_go());
    let late = desk.session.compositor.desk.dragging.asked.remove(0).1;
    desk.drag_in(PAGE, &FILES);
    assert!(desk.let_go());
    desk.send("text/uri-list", &[b"file:///new\r\n"]);
    let mut late = std::fs::File::from(late);
    late.write_all(b"file:///late\r\n").unwrap();
    drop(late);
    desk.session.settle();
    let expected = ["/new", "/late"].map(|path| Content::from(vec![PathBuf::from(path)]));
    assert_eq!(desk.got.take(), expected);
}

#[test]
fn a_window_can_close_in_the_middle() {
    let mut desk = Desk::new();
    desk.drag_in(PAGE, &FILES);
    assert!(desk.let_go());
    desk.window.close();
    desk.session.settle();
    assert_eq!(desk.counts(), (0, 1));
    let mut desk = Desk::new();
    desk.press(CARD);
    desk.pull((CARD.0 + 20.0, CARD.1));
    assert!(desk.session.compositor.desk.dragging.source.is_some());
    desk.window.close();
    desk.session.settle();
}

#[test]
fn a_link_is_a_text() {
    let mut desk = Desk::new();
    let link = b"https://example.org/\r\n";
    desk.drag_in(FIELD, &FILES);
    assert!(desk.let_go());
    desk.send("text/uri-list", &[link]);
    assert_eq!(desk.text.get(), "https://example.org/");
    assert_eq!(desk.counts(), (1, 0));
    desk.session.compositor.copy_elsewhere(false, &FILES);
    desk.session.settle();
    desk.ctrl(keymap::V);
    let (_, pipe) = desk.session.compositor.desk.writing.copied.asked.remove(0);
    std::fs::File::from(pipe).write_all(link).unwrap();
    desk.session.settle();
    assert_eq!(desk.text.get(), "https://example.org/".repeat(2));
    assert_eq!(desk.got.take(), []);
}

/// The window behind it takes nothing, and whoever drags something over it hears that.
#[test]
fn a_dialog_can_open_in_the_middle() {
    let mut desk = Desk::new();
    desk.drag_in(PAGE, &FILES);
    assert!(desk.states.get().dropping);
    let dialog = desk.window.open_dialog(&options(100, 50)).unwrap();
    desk.session.settle();
    assert!(!desk.states.get().dropping);
    // The compositor does not know that yet.
    desk.let_go();
    assert_eq!(desk.counts(), (0, 1));
    dialog.close();
    desk.session.settle();
    // This one began before.
    desk.drag_in(PAGE, &FILES);
    assert!(desk.let_go());
    let dialog = desk.window.open_dialog(&options(100, 50)).unwrap();
    desk.session.settle();
    desk.send("text/uri-list", &[b"file:///a\r\n"]);
    assert_eq!(desk.got.take(), [vec![PathBuf::from("/a")].into()]);
    assert_eq!(desk.counts(), (1, 1));
    dialog.close();
}

#[test]
fn others_get_what_is_dragged_out() {
    let mut desk = Desk::new();
    desk.press(CARD);
    desk.pull((CARD.0 + 2.0, CARD.1));
    assert!(desk.session.compositor.desk.dragging.source.is_none());
    desk.pull((CARD.0 + 20.0, CARD.1));
    let source = desk.session.compositor.desk.dragging.source.clone();
    let source = source.expect("nothing is dragged");
    for (name, expected) in [
        ("text/uri-list", "file:///tmp/a%20file\r\n"),
        ("x-special/gnome-copied-files", "copy\nfile:///tmp/a%20file"),
        ("text/plain;charset=utf-8", "/tmp/a file"),
        ("image/png", ""),
    ] {
        let (mut read, write) = std::io::pipe().unwrap();
        source.send(name.to_owned(), std::os::fd::AsFd::as_fd(&write));
        drop(write);
        desk.session.settle();
        let mut sent = String::new();
        read.read_to_string(&mut sent).unwrap();
        assert_eq!(sent, expected, "{name}");
    }
    // Nobody took it, and the next one works.
    desk.session.compositor.desk.give_up();
    desk.session.settle();
    let is_pressed = |desk: &Desk| {
        let states = desk.window.tree(|tree| tree.states(desk.card));
        states.unwrap().get().pressed
    };
    assert!(!is_pressed(&desk));
    desk.press(CARD);
    assert!(is_pressed(&desk));
    desk.pull((CARD.0 + 20.0, CARD.1));
    assert!(!is_pressed(&desk), "the press is over when the drag starts");
    assert!(desk.session.compositor.desk.dragging.source.is_some());
    assert_eq!(desk.clicks.get(), 0);
}

/// A key that goes down meanwhile has a newer number, and the compositor would refuse that.
#[test]
fn a_key_does_not_stop_a_drag() {
    let mut desk = Desk::new();
    desk.press(CARD);
    desk.session.compositor.desk.key(keymap::CTRL, true);
    desk.pull((CARD.0 + 20.0, CARD.1));
    assert!(desk.session.compositor.desk.dragging.source.is_some());
}

#[test]
fn a_button_can_go_up_before_the_drag_begins() {
    let mut desk = Desk::new();
    desk.press(CARD);
    // The window hears of both at once.
    desk.session.compositor.desk.move_to(CARD.0 + 20.0, CARD.1);
    desk.session.compositor.desk.button(false);
    desk.session.settle();
    assert!(desk.session.compositor.desk.dragging.source.is_none());
    desk.press(CARD);
    desk.session.compositor.desk.button(false);
    desk.session.settle();
    assert_eq!(desk.clicks.get(), 1);
}

#[test]
fn a_window_takes_what_it_gave() {
    let mut desk = Desk::new();
    for turn in 1..=2 {
        desk.press(CARD);
        desk.pull((CARD.0 + 20.0, CARD.1));
        desk.drag_in(PAGE, &[]);
        let source = desk.session.compositor.desk.dragging.source.clone();
        assert!(desk.let_go());
        assert_eq!(desk.got.take(), [given()]);
        // Nobody needs it any more, so the window gives it back.
        assert!(!source.unwrap().is_alive());
        assert_eq!(desk.counts(), (turn, 0));
        assert!(desk.session.compositor.desk.dragging.source.is_none());
    }
    // Selected text of the field, into the same field.
    desk.text.set("ab".to_owned());
    desk.ctrl(keymap::A);
    desk.press((16.0, FIELD.1));
    desk.pull((16.0, FIELD.1 + 40.0));
    desk.drag_in(FIELD, &[]);
    assert!(desk.let_go());
    assert_eq!(desk.text.get(), "abab");
}

#[test]
fn files_are_copied_and_pasted() {
    let mut desk = Desk::new();
    let card = desk.card;
    desk.window
        .tree(|tree| {
            tree.set_focusable(card, true)?;
            tree.focus(Some(card))
        })
        .unwrap();
    desk.ctrl(keymap::C);
    let other = &mut desk.session.compositor.desk;
    let mut pipe = other.paste_elsewhere(false, "text/uri-list").unwrap();
    desk.session.settle();
    let mut list = String::new();
    pipe.read_to_string(&mut list).unwrap();
    assert_eq!(list, "file:///tmp/a%20file\r\n");
    // In the field, the page around it takes the files.
    let press = |desk: &mut Desk| {
        desk.press(FIELD);
        desk.session.compositor.desk.button(false);
        desk.ctrl(keymap::V);
    };
    press(&mut desk);
    assert_eq!(desk.got.take(), [given()]);
    // The same from another application.
    desk.session.compositor.copy_elsewhere(false, &FILES);
    desk.session.settle();
    press(&mut desk);
    let (name, pipe) = desk.session.compositor.desk.writing.copied.asked.remove(0);
    assert_eq!(name, "text/uri-list");
    std::fs::File::from(pipe).write_all(b"file:///x").unwrap();
    desk.session.settle();
    assert_eq!(desk.got.take(), [vec![PathBuf::from("/x")].into()]);
    assert_eq!(desk.text.get(), "");
}

/// A shell runs for months, and hears of everything that anybody copies.
#[test]
fn offers_leave_nothing_behind() {
    let mut desk = Desk::new();
    // The compositor of the test remembers everything, so this counts only our side.
    let ours = |session: &mut Session| {
        let mut bytes = 0;
        for _ in 0..6 {
            let before = allocations::live_bytes();
            session.app.turn(Some(Duration::ZERO)).unwrap();
            bytes += allocations::live_bytes() - before;
            session.compositor.turn();
        }
        bytes
    };
    for way in [
        "copied",
        "selected",
        "dragged over it",
        "refused",
        "dropped",
    ] {
        let mut kept = 0;
        for round in 0..300 {
            let session = &mut desk.session;
            let mut bytes = 0;
            match way {
                "copied" => session.compositor.copy_elsewhere(false, &FILES),
                "selected" => session.compositor.copy_elsewhere(true, &FILES),
                _ => session.compositor.drag_in(0, FIELD, &FILES),
            }
            bytes += ours(session);
            match way {
                "dragged over it" => session.compositor.desk.drag_out(),
                "refused" => {
                    session.compositor.desk.drag_to(CARD.0, CARD.1);
                    bytes += ours(session);
                    assert!(!session.compositor.desk.let_go());
                }
                "dropped" => {
                    assert!(session.compositor.desk.let_go());
                    bytes += ours(session);
                    session.compositor.desk.dragging.asked.clear();
                }
                _ => {}
            }
            bytes += ours(session);
            // Until then, some lists get their size.
            if round >= 100 {
                kept += bytes;
            }
        }
        assert!(kept < 200, "{way}: {kept} bytes after 200 times");
    }
    assert_eq!(desk.session.compositor.desk.mistakes, [""; 0]);
}

/// Everything in any order. The compositor of the test knows the rules, and says what was wrong.
#[test]
fn random_drags_follow_the_rules() {
    let seeds = std::env::var("WADI_UI_SEEDS").map_or(30, |seeds| seeds.parse().unwrap());
    for seed in 0..seeds {
        println!("seed {seed}");
        let mut random = Random(seed);
        let mut desk = Desk::new();
        let mut is_over = false;
        for _ in 0..60 {
            let at = random.pick(&[PAGE, FIELD, CARD, (1.0, 10.0), (199.0, 99.0)]);
            let has_source = desk.session.compositor.desk.dragging.source.is_some();
            match random.below(9) {
                0 | 1 if !is_over => {
                    let names = random.pick(&[&FILES[..], &TEXT[..], &["image/png"][..]]);
                    desk.session.compositor.drag_in(0, at, names);
                    is_over = true;
                }
                2 if is_over => desk.session.compositor.desk.drag_to(at.0, at.1),
                3 if is_over => {
                    desk.session.compositor.desk.drag_out();
                    is_over = false;
                }
                4 | 5 if is_over => {
                    desk.session.compositor.desk.let_go();
                    is_over = false;
                }
                6 => {
                    let asked = &mut desk.session.compositor.desk.dragging.asked;
                    if let Some((_, pipe)) = asked.pop() {
                        let part = random.pick(&["file:///a\r\n", "", "text", "file:"]);
                        std::fs::File::from(pipe)
                            .write_all(part.as_bytes())
                            .unwrap();
                    }
                }
                7 if !is_over && !has_source => {
                    desk.press(at);
                    desk.session.compositor.desk.move_to(at.0 + 9.0, at.1);
                    if random.below(2) == 0 {
                        desk.session.settle();
                    }
                    if desk.session.compositor.desk.dragging.source.is_none() {
                        desk.session.compositor.desk.button(false);
                    }
                }
                8 if has_source && !is_over => desk.session.compositor.desk.give_up(),
                _ => desk
                    .session
                    .compositor
                    .desk
                    .key(keymap::N, random.below(2) == 0),
            }
            if random.below(2) == 0 {
                desk.session.settle();
            }
        }
        if is_over {
            desk.session.compositor.desk.drag_out();
        }
        desk.session.compositor.desk.dragging.asked.clear();
        desk.session.settle();
        assert!(!desk.states.get().dropping, "seed {seed}");
    }
}
