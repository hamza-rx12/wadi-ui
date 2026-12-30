//! Fields in windows: the clipboard, input methods and the cursor, on a compositor that lives in the
//! test.

#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/session.rs"]
mod session;

use std::io::{Read, Write};
use std::process::Command;
use std::time::{Duration, Instant};

use compositor::{Capability, EVERYTHING, Offer, keymap};
use session::{Session, options};
use wadi_ui::{BoxStyle, Direction, ElementId, Field, Insets, Property, Signal, TextStyle, Window};

const NAMES: [&str; 3] = ["image/png", "text/plain", "text/plain;charset=utf-8"];
const SELECTED: bool = true;
const COPIED: bool = false;

/// A window with two fields. The first one has the focus.
struct Form {
    session: Session,
    window: Window,
    fields: [ElementId; 2],
    texts: [Signal<String>; 2],
}

impl Form {
    fn new(texts: [&str; 2], options: Field) -> Self {
        Self::on(EVERYTHING, texts, options)
    }

    fn on(offer: Offer, texts: [&str; 2], options: Field) -> Self {
        let mut session = Session::new(offer);
        // The cursor does not blink, so that the window comes to rest.
        session.app.reduce_motion(true);
        let texts = texts.map(|text| session.app.signal(text.to_owned()));
        let window = session.open(&self::options(200, 100));
        let fields = window.tree(|tree| {
            let style = BoxStyle {
                direction: Direction::Column,
                padding: Insets::all(10.0),
                gap: 10.0,
                ..BoxStyle::default()
            };
            let root = tree.root();
            tree.set_style(root, style).unwrap();
            let fields = texts.each_ref().map(|text| {
                let style = TextStyle::default();
                tree.add_field(root, text, style, options.clone()).unwrap()
            });
            tree.focus(Some(fields[0])).unwrap();
            let end = texts[0].with(String::len);
            tree.select(fields[0], end..end).unwrap();
            fields
        });
        session.settle();
        match offer.devices {
            true => session.compositor.desk.type_into(0, &[]),
            false => session.compositor.desk.focus(0),
        }
        session.settle();
        Self {
            session,
            window,
            fields,
            texts,
        }
    }

    fn press(&mut self, keys: &[u32]) {
        for key in keys {
            self.session.compositor.desk.key(*key, true);
            self.session.compositor.desk.key(*key, false);
        }
        self.session.settle();
    }

    fn ctrl(&mut self, key: u32) {
        let desk = &mut self.session.compositor.desk;
        desk.modifiers(keymap::CTRL_MASK, 0);
        desk.key(key, true);
        desk.key(key, false);
        desk.modifiers(0, 0);
        self.session.settle();
    }

    #[track_caller]
    fn expect(&self, first: &str, second: &str) {
        let texts = self.texts.each_ref().map(Signal::get);
        assert_eq!(texts, [first, second]);
    }

    /// Waits for the end of a pipe that was closed. Another test starts a process, and until that runs, it has
    /// every pipe too.
    fn wait_for(&mut self, first: &str, second: &str) {
        for _ in 0..1000 {
            self.session.settle();
            if self.texts[0].get() == first {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.expect(first, second);
    }

    fn focus(&mut self, field: Option<usize>) {
        let field = field.map(|index| self.fields[index]);
        self.window.tree(|tree| tree.focus(field)).unwrap();
        self.session.settle();
    }

    /// What the field shows, also what is not finished.
    fn shown(&self) -> String {
        self.window
            .tree(|tree| tree.text(self.fields[0]).unwrap().to_owned())
    }
}

#[test]
fn others_can_paste_what_somebody_copied() {
    let mut form = Form::new(["naïve 你好", ""], Field::default());
    form.ctrl(keymap::A);
    form.ctrl(keymap::C);
    for name in ["text/plain;charset=utf-8", "UTF8_STRING", "STRING"] {
        for from in [COPIED, SELECTED] {
            let desk = &mut form.session.compositor.desk;
            let mut pipe = desk.paste_elsewhere(from, name).unwrap();
            form.session.settle();
            let mut text = String::new();
            pipe.read_to_string(&mut text).unwrap();
            assert_eq!(text, "naïve 你好");
        }
    }
    // It stays when the text goes. A new one takes its place.
    form.press(&[keymap::BACKSPACE, keymap::N]);
    form.ctrl(keymap::A);
    let desk = &mut form.session.compositor.desk;
    let pipes = [COPIED, SELECTED].map(|from| desk.paste_elsewhere(from, "text/plain").unwrap());
    form.session.settle();
    let read = |mut pipe: std::io::PipeReader| {
        let mut text = String::new();
        pipe.read_to_string(&mut text).unwrap();
        text
    };
    assert_eq!(pipes.map(read), ["naïve 你好", "n"]);
}

/// The compositor would send our own text through a pipe. That is slower, and it could come too late.
#[test]
fn an_own_text_is_pasted_at_once() {
    let mut form = Form::new(["one ", ""], Field::default());
    form.ctrl(keymap::A);
    form.ctrl(keymap::C);
    let desk = &mut form.session.compositor.desk;
    desk.key(keymap::END, true);
    desk.modifiers(keymap::CTRL_MASK, 0);
    desk.key(keymap::V, true);
    desk.key(keymap::V, false);
    desk.key(keymap::V, true);
    desk.modifiers(0, 0);
    desk.key(keymap::N, true);
    form.session.settle();
    form.expect("one one one n", "");
    assert!(form.session.compositor.desk.writing.copied.asked.is_empty());
}

#[test]
fn a_text_from_another_application_comes_in_parts() {
    let mut form = Form::new(["ab", "other"], Field::default());
    // What we copied ourselves before does not count any more.
    form.ctrl(keymap::A);
    form.ctrl(keymap::C);
    form.press(&[keymap::END, keymap::LEFT]);
    for from in [COPIED, SELECTED] {
        form.session.compositor.copy_elsewhere(from, &NAMES);
    }
    form.session.settle();
    form.ctrl(keymap::V);
    form.expect("ab", "other");
    let (name, pipe) = form.session.compositor.desk.writing.copied.asked.remove(0);
    assert_eq!(name, "text/plain;charset=utf-8");
    let mut pipe = std::fs::File::from(pipe);
    // A character that is cut in two, and more than fits into the pipe at once.
    for part in ["你".as_bytes()[..2].to_vec(), "你".as_bytes()[2..].to_vec()] {
        pipe.write_all(&part).unwrap();
        form.session.settle();
        form.expect("ab", "other");
    }
    // Somebody goes on meanwhile. The text still comes to its field.
    form.focus(Some(1));
    form.press(&[keymap::N]);
    pipe.write_all(b"\nx").unwrap();
    drop(pipe);
    form.wait_for("a你 xb", "othern");

    // The middle button takes what is selected there.
    let desk = &mut form.session.compositor.desk;
    desk.point_at(0, 12.0, 15.0);
    desk.any_button(0x112, true);
    desk.any_button(0x112, false);
    form.session.settle();
    let (_, pipe) = form
        .session
        .compositor
        .desk
        .writing
        .selected
        .asked
        .remove(0);
    std::fs::File::from(pipe).write_all(b"-").unwrap();
    form.wait_for("-a你 xb", "othern");
}

#[test]
fn a_clipboard_without_a_text_does_nothing() {
    let mut form = Form::new(["ab", ""], Field::default());
    // Nothing was ever copied.
    form.ctrl(keymap::V);
    form.session
        .compositor
        .copy_elsewhere(COPIED, &["image/png"]);
    form.session.settle();
    form.ctrl(keymap::V);
    assert!(form.session.compositor.desk.writing.copied.asked.is_empty());
    // This one has a name, but sends nothing.
    form.session.compositor.copy_elsewhere(COPIED, &NAMES);
    form.session.settle();
    form.ctrl(keymap::V);
    form.session.compositor.desk.writing.copied.asked.clear();
    form.session.settle();
    form.expect("ab", "");
    // The other application is gone, and what it copied too.
    form.session.compositor.desk.empty_clipboard();
    form.session.settle();
    form.ctrl(keymap::V);
    assert!(form.session.compositor.desk.writing.copied.asked.is_empty());
    // This compositor has nothing of all that.
    let offer = Offer {
        writing: false,
        ..EVERYTHING
    };
    let mut form = Form::on(offer, ["ab", ""], Field::default());
    form.ctrl(keymap::A);
    form.ctrl(keymap::C);
    form.ctrl(keymap::V);
    form.press(&[keymap::N]);
    form.expect("n", "");
}

#[test]
fn another_application_that_never_sends_does_not_stop_anything() {
    let mut form = Form::new(["ab", ""], Field::default());
    form.session.compositor.copy_elsewhere(COPIED, &NAMES);
    form.session.settle();
    form.ctrl(keymap::V);
    let start = Instant::now();
    form.press(&[keymap::N]);
    assert!(start.elapsed() < Duration::from_secs(2));
    form.expect("abn", "");
    // It sleeps until it gives up.
    let wakeups = form.session.app.wakeups();
    form.session
        .app
        .turn(Some(Duration::from_millis(80)))
        .unwrap();
    assert_eq!(form.session.app.wakeups(), wakeups + 1);
    // A window that is gone needs no text any more.
    form.window.close();
    let (_, pipe) = form.session.compositor.desk.writing.copied.asked.remove(0);
    let _ = std::fs::File::from(pipe).write_all(b"late");
    form.session.app.turn(Some(Duration::ZERO)).unwrap();
    form.expect("abn", "");
}

#[test]
fn an_input_method_writes_into_the_field_with_the_focus() {
    let mut form = Form::new(["一段", "x"], Field::default());
    let method = &form.session.compositor.desk.writing.method;
    assert!(method.field.is_on && !method.field.is_password);
    assert_eq!(method.field.text, Some(("一段".to_owned(), 6, 6)));
    let [x, y, width, height] = method.field.cursor;
    assert!(x > 30 && x < 60 && (9..13).contains(&y) && width == 1 && height > 10);
    form.press(&[keymap::LEFT]);
    let method = &form.session.compositor.desk.writing.method;
    assert_eq!(method.field.text, Some(("一段".to_owned(), 3, 3)));
    assert!(method.field.cursor[0] < x);
    // It was not the method that did this.
    assert!(method.field.changed_by_others);

    let pictures = form.session.compositor.desk.surfaces[0].pictures;
    form.session.compositor.desk.compose(None, Some("ni"), 2);
    form.session.settle();
    form.expect("一段", "x");
    assert_eq!(form.shown(), "一ni段");
    assert_eq!(
        form.session.compositor.desk.surfaces[0].pictures,
        pictures + 1
    );
    form.session.compositor.desk.compose(Some("你"), None, 0);
    form.session.settle();
    form.expect("一你段", "x");
    let method = &form.session.compositor.desk.writing.method;
    assert_eq!(method.field.text, Some(("一你段".to_owned(), 6, 6)));
    assert!(!method.field.changed_by_others);
    assert_eq!(method.log, ["on"]);
}

/// The method has to begin again whenever the field did something that it does not know about.
#[test]
fn an_input_method_forgets_what_does_not_count_any_more() {
    let mut form = Form::new(["ab", "x"], Field::default());
    let compose = |form: &mut Form| {
        form.session.compositor.desk.compose(None, Some("ni"), 2);
        form.session.settle();
        assert_eq!(form.shown(), "abni");
        std::mem::take(&mut form.session.compositor.desk.writing.method.log)
    };
    compose(&mut form);
    let read = form.session.compositor.desk.writing.method.messages;
    form.press(&[keymap::RIGHT]);
    let method = &form.session.compositor.desk.writing.method;
    assert_eq!(method.log, ["off", "on"]);
    assert_eq!(form.shown(), "ab");
    // It says this before it read that.
    let desk = &mut form.session.compositor.desk;
    desk.compose_after(read, Some("你"), Some("hao"), 3);
    form.session.settle();
    form.expect("ab", "x");
    assert_eq!(form.shown(), "ab");

    // Another field.
    compose(&mut form);
    form.focus(Some(1));
    let method = &form.session.compositor.desk.writing.method;
    assert_eq!(method.log, ["off", "on"]);
    assert_eq!(method.field.text.as_ref().unwrap().0, "x");
    form.focus(None);
    let method = &form.session.compositor.desk.writing.method;
    assert_eq!(method.log, ["off", "on", "off"]);

    // Another window.
    form.focus(Some(0));
    form.press(&[keymap::END]);
    compose(&mut form);
    form.session.compositor.desk.type_elsewhere(0);
    form.session.settle();
    assert_eq!(form.shown(), "ab");
    let method = &form.session.compositor.desk.writing.method;
    assert_eq!(method.log, ["off"]);
    form.session.compositor.desk.type_into(0, &[]);
    form.session.settle();
    compose(&mut form);
    form.expect("ab", "x");
}

/// Two letters come so quickly that the method had not read what we said after the first one.
#[test]
fn an_input_method_can_be_faster_than_the_window() {
    let mut form = Form::new(["", ""], Field::default());
    let read = form.session.compositor.desk.writing.method.messages;
    for letter in ["你", "好", "吗"] {
        let desk = &mut form.session.compositor.desk;
        desk.compose_after(read, Some(letter), None, 0);
        form.session.settle();
    }
    form.expect("你好吗", "");
    let desk = &form.session.compositor.desk;
    // More would only confuse it, until it has read everything.
    assert_eq!(desk.writing.method.messages, read + 1);
    form.session.compositor.desk.compose(None, Some("ha"), 2);
    form.session.settle();
    let field = &form.session.compositor.desk.writing.method.field;
    assert_eq!(field.text, Some(("你好吗".to_owned(), 9, 9)));
}

#[test]
fn a_password_stays_in_the_window() {
    let options = Field {
        is_password: true,
        ..Field::default()
    };
    let mut form = Form::new(["secret", ""], options);
    form.press(&[keymap::N]);
    form.ctrl(keymap::A);
    form.ctrl(keymap::C);
    let writing = &form.session.compositor.desk.writing;
    assert!(writing.method.field.is_password && writing.method.field.text.is_none());
    assert!(writing.copied.source.is_none() && writing.selected.source.is_none());
    form.expect("secretn", "");
}

#[test]
fn a_letter_is_one_small_picture() {
    let mut form = Form::new(["Buy some milk", "x"], Field::default());
    let before = (form.window.counters(), {
        let sheet = &form.session.compositor.desk.surfaces[0];
        (sheet.pictures, sheet.commits)
    });
    form.press(&[keymap::N]);
    let after = form.window.counters();
    assert_eq!(after.shaped - before.0.shaped, 1);
    assert_eq!(after.layouts, before.0.layouts);
    let sheet = &form.session.compositor.desk.surfaces[0];
    assert_eq!(
        (sheet.pictures, sheet.commits),
        (before.1.0 + 1, before.1.1 + 1)
    );
    // One field has about 180 x 17 pixels.
    assert!(sheet.damaged < 180 * 20, "{} pixels", sheet.damaged);
}

#[test]
fn the_cursor_only_wakes_the_computer_for_itself() {
    let mut form = Form::new(["ab", ""], Field::default());
    let pause = Duration::from_millis(300);
    let rest = |form: &mut Form| {
        let wakeups = form.session.app.wakeups();
        form.session.app.turn(Some(pause)).unwrap();
        form.session.app.wakeups() - wakeups
    };
    // Whoever does not like motion has a cursor that stays.
    assert_eq!(rest(&mut form), 1);
    form.session.app.reduce_motion(false);
    form.press(&[keymap::N]);
    let pictures = form.session.compositor.desk.surfaces[0].pictures;
    let wakeups = form.session.app.wakeups();
    let Session { app, compositor } = &mut form.session;
    compositor.during(|| {
        let start = Instant::now();
        while let Some(left) = Duration::from_millis(1250).checked_sub(start.elapsed()) {
            app.turn(Some(left)).unwrap();
        }
    });
    let sheet = &form.session.compositor.desk.surfaces[0];
    let changes = sheet.pictures - pictures;
    assert!((1..=2).contains(&changes), "{changes} pictures");
    // Only the cursor was drawn, which is one pixel wide.
    assert!(sheet.damaged <= 20, "{} pixels", sheet.damaged);
    // Each needs one turn for the time and one for the answer of the compositor.
    let wakeups = form.session.app.wakeups() - wakeups;
    assert!(wakeups <= 2 * 2 + 1, "{wakeups} wakeups");
    // Nobody sees it blink in a hidden window.
    form.session.compositor.desk.hide(true);
    for _ in 0..3 {
        rest(&mut form);
    }
    assert_eq!(rest(&mut form), 1);
}

#[test]
fn a_field_that_is_removed_leaves_nothing_behind() {
    let mut form = Form::new(["ab", ""], Field::default());
    form.session.compositor.desk.compose(None, Some("ni"), 2);
    form.session.settle();
    let field = form.fields[0];
    form.window.tree(|tree| tree.remove(field)).unwrap();
    form.session.compositor.desk.compose(Some("你"), None, 0);
    form.session.settle();
    form.press(&[keymap::N]);
    // The next field has the focus now, but what was meant for the other one is lost.
    form.expect("ab", "n");
    let style = TextStyle::default();
    let text = form.texts[0].clone();
    let new = form.window.tree(|tree| {
        let new = tree.add_field(tree.root(), &text, style, Field::default());
        tree.set(new.unwrap(), Property::Grow, 1.0).unwrap();
        tree.focus(new.ok()).unwrap();
        new.unwrap()
    });
    form.session.settle();
    form.press(&[keymap::N]);
    form.expect("abn", "n");
    assert_eq!(form.window.tree(|tree| tree.selection(new)), Ok(3..3));
}

/// The table with the accents comes from the environment, so this runs once more with its own.
#[test]
fn an_accent_waits_for_its_letter_but_not_for_a_click() {
    const NAME: &str = "XCOMPOSEFILE";
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/support/accents");
    if std::env::var(NAME).ok().as_deref() != Some(file) {
        let mut again = Command::new(std::env::current_exe().unwrap());
        let name = "an_accent_waits_for_its_letter_but_not_for_a_click";
        let output = again.args(["--exact", name]).env(NAME, file).output();
        let output = output.unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && text.contains("1 passed"),
            "{text}"
        );
        return;
    }
    use keymap::{ACUTE, E};
    let mut form = Form::new(["", ""], Field::default());
    form.focus(None);
    let click = |form: &mut Form, y| {
        let desk = &mut form.session.compositor.desk;
        desk.point_at(0, 100.0, y);
        desk.any_button(0x110, true);
        desk.any_button(0x110, false);
    };
    // Everything comes at once, before the window shows that the field has the focus.
    click(&mut form, 20.0);
    form.press(&[ACUTE, E, ACUTE]);
    form.expect("é", "");
    click(&mut form, 45.0);
    form.press(&[E, ACUTE, E]);
    form.expect("é", "eé");
}

/// A compositor says only once that a window has the focus. There may be no keyboard yet.
#[test]
fn a_keyboard_can_come_later_than_the_focus() {
    let offer = Offer {
        devices: false,
        ..EVERYTHING
    };
    let mut form = Form::on(offer, ["ab", ""], Field::default());
    let desk = &mut form.session.compositor.desk;
    assert!(desk.keyboards.is_empty() && desk.writing.method.on.is_some());
    desk.plug(Capability::Pointer | Capability::Keyboard);
    form.session.settle();
    form.session.compositor.desk.hand_over(0, &[]);
    form.session.settle();
    form.session.compositor.desk.compose(Some("你"), None, 0);
    form.session.settle();
    form.expect("ab你", "");
}

/// Somebody starts an input method while the field is in use already, also with everything selected so
/// that nothing on the screen changes.
#[test]
fn an_input_method_can_start_later() {
    let mut form = Form::new(["ab", ""], Field::default());
    // The one before ends while it writes.
    form.session.compositor.desk.compose(None, Some("ni"), 2);
    form.session.settle();
    assert_eq!(form.shown(), "abni");
    form.session.compositor.desk.unfocus();
    form.session.settle();
    assert_eq!(form.shown(), "ab");
    form.ctrl(keymap::A);
    form.session.compositor.desk.focus(0);
    form.session.settle();
    let method = &form.session.compositor.desk.writing.method;
    assert_eq!(method.log.last().copied(), Some("on"));
    assert_eq!(method.field.text, Some(("ab".to_owned(), 2, 0)));
}

/// A message to the compositor ends at a zero, and an application can set any text.
#[test]
fn a_text_with_a_zero_does_no_harm() {
    let mut form = Form::new(["a\0b", ""], Field::default());
    let field = &form.session.compositor.desk.writing.method.field;
    assert_eq!(field.text, Some(("a b".to_owned(), 3, 3)));
    form.ctrl(keymap::A);
    form.ctrl(keymap::C);
    let desk = &mut form.session.compositor.desk;
    let mut pipe = desk.paste_elsewhere(COPIED, "text/plain").unwrap();
    form.session.settle();
    let mut text = String::new();
    pipe.read_to_string(&mut text).unwrap();
    assert_eq!(text, "a\0b");
}

/// The other side can answer while nothing else happens, and it can read slowly.
#[test]
fn the_other_application_wakes_a_window_that_sleeps() {
    let long = "a".repeat(200_000);
    let mut form = Form::new([&long, ""], Field::default());
    let ms = Duration::from_millis;
    let soon = ms(30);

    form.ctrl(keymap::A);
    let desk = &mut form.session.compositor.desk;
    let mut pipe = desk.paste_elsewhere(SELECTED, "text/plain").unwrap();
    form.session.settle();
    let reader = std::thread::spawn(move || {
        std::thread::sleep(soon);
        let mut text = String::new();
        pipe.read_to_string(&mut text).unwrap();
        text.len()
    });
    // The pipe has to be filled three more times. Without waking up for that, each would take one
    // sleep. The other application can end during one, so this one may be too much.
    let start = Instant::now();
    while !reader.is_finished() {
        form.session.app.turn(Some(ms(800))).unwrap();
        assert!(start.elapsed() < ms(2000));
    }
    assert_eq!(reader.join().unwrap(), long.len());

    form.session.compositor.copy_elsewhere(COPIED, &NAMES);
    form.focus(Some(1));
    form.ctrl(keymap::V);
    let (_, pipe) = form.session.compositor.desk.writing.copied.asked.remove(0);
    let writer = std::thread::spawn(move || {
        std::thread::sleep(soon);
        std::fs::File::from(pipe).write_all(b"late").unwrap();
    });
    let start = Instant::now();
    while form.texts[1].with(String::is_empty) {
        form.session.app.turn(Some(ms(4000))).unwrap();
        assert!(start.elapsed() < ms(3500));
    }
    writer.join().unwrap();
    assert_eq!(form.texts[1].get(), "late");
}
