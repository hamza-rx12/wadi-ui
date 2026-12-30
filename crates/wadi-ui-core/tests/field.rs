//! Writing into fields, as somebody with a keyboard, a pointer or an input method does.

#![allow(missing_docs)]

#[path = "../../../tests/support/allocations.rs"]
mod allocations;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;

#[path = "field/area.rs"]
mod area;
#[path = "field/exchange.rs"]
mod exchange;

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use random::Random;
use wadi_ui_core::{
    BoxStyle, Button, Clipboard, Color, Composition, Content, Direction, ElementId, Event, Field,
    Fonts, Input, Insets, Key, KeyCode, Length, MAX_ENTERED, Modifiers, PixelRect, Property, Reply,
    Request, Role, Runtime, Shape, Shortcut, Signal, TextAlign, TextStyle, Tree, TreeError, View,
    Viewport,
};

const fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

const INK: Color = Color::rgb(10, 20, 30);
const SELECTED: Color = Color::rgb(200, 220, 255);
const FAINT: Color = Color::rgb(150, 150, 150);

/// `WADI_UI_SEEDS` runs more of them.
fn seeds(usual: u64) -> u64 {
    std::env::var("WADI_UI_SEEDS").map_or(usual, |seeds| seeds.parse().unwrap())
}

/// Where the characters of a text begin and end, as Unicode says.
fn characters(text: &str) -> Vec<usize> {
    let mut ends: Vec<_> = icu_segmenter::GraphemeClusterSegmenter::new()
        .segment_str(text)
        .collect();
    ends.push(0);
    ends
}

/// A window with a field, and somebody who uses it.
struct Desk {
    view: View,
    fonts: Fonts,
    now: Duration,
    runtime: Runtime,
    field: ElementId,
    text: Signal<String>,
    /// What was copied, and what was selected last.
    copied: String,
    selected: Option<String>,
    /// Files that another application copied.
    files: Option<Vec<PathBuf>>,
    /// What the view asked for besides, in its order.
    others: Vec<Request>,
    requests: usize,
}

impl Desk {
    fn new(text: &str) -> Self {
        Self::with(text, 200.0, 1.0, Field::default())
    }

    fn with(text: &str, width: f32, scale: f64, options: Field) -> Self {
        let runtime = Runtime::new();
        let mut fonts = Fonts::without_system();
        for file in fonts::FONTS {
            fonts.add(file.to_vec()).unwrap();
        }
        let mut view = View::new(Viewport::new(300, 100, scale).unwrap(), &runtime);
        let text = runtime.signal(text.to_owned());
        let tree = view.tree_mut();
        let column = BoxStyle {
            direction: Direction::Column,
            align: wadi_ui_core::Align::Start,
            padding: Insets::all(10.0),
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), column).unwrap();
        let options = Field {
            selection_color: SELECTED,
            placeholder_color: FAINT,
            ..options
        };
        let style = TextStyle {
            color: INK,
            ..TextStyle::default()
        };
        let field = tree.add_field(tree.root(), &text, style, options).unwrap();
        tree.set(field, Property::Width, Length::Px(width)).unwrap();
        tree.focus(Some(field)).unwrap();
        let end = text.with(String::len);
        tree.select(field, end..end).unwrap();
        let mut desk = Self {
            view,
            fonts,
            now: Duration::from_secs(9),
            runtime,
            field,
            text,
            copied: String::new(),
            selected: None,
            files: None,
            others: Vec::new(),
            requests: 0,
        };
        desk.input(Input::Active(true));
        desk.draw();
        desk
    }

    fn tree(&mut self) -> &mut Tree {
        self.view.tree_mut()
    }

    fn draw(&mut self) -> bool {
        self.after(Duration::ZERO)
    }

    fn after(&mut self, time: Duration) -> bool {
        self.now += time;
        self.view.arrange(self.now, &mut self.fonts);
        self.view.frame(self.now, &mut self.fonts).is_some()
    }

    fn input(&mut self, input: Input) {
        self.view.input(input);
        self.deliver();
    }

    fn deliver(&mut self) {
        loop {
            if let Some(call) = self.view.next_call(true, &mut self.fonts) {
                let answer = call.run();
                self.view.answer(answer);
                continue;
            }
            let requests = self.view.take_requests();
            if requests.is_empty() {
                return;
            }
            for request in requests {
                self.requests += 1;
                let (element, content) = match request {
                    Request::Copy(Clipboard::Copied, Content::Text(text)) => {
                        self.copied = text;
                        continue;
                    }
                    Request::Copy(Clipboard::Selected, Content::Text(text)) => {
                        self.selected = Some(text);
                        continue;
                    }
                    Request::Paste(Clipboard::Copied, element, kinds) => {
                        let content = match &self.files {
                            Some(files) => Content::Files(files.clone()),
                            None => Content::Text(self.copied.clone()),
                        };
                        match content.into_one_of(kinds) {
                            Some(content) => (element, content),
                            None => continue,
                        }
                    }
                    Request::Paste(Clipboard::Selected, field, _) => {
                        let text = self.selected.clone().unwrap_or_default();
                        (field, Content::Text(text))
                    }
                    other => {
                        self.others.push(other);
                        continue;
                    }
                };
                self.view.input(Input::Receive(element, content));
            }
        }
    }

    /// Types every letter.
    fn write(&mut self, text: &str) {
        for letter in text.chars() {
            let key = Key {
                code: KeyCode::Character(letter),
                latin: Some(letter).filter(char::is_ascii),
            };
            self.input(Input::KeyDown(key));
        }
    }

    /// Presses a key such as `ctrl+shift+left`.
    #[track_caller]
    fn press(&mut self, keys: &str) {
        let mut modifiers = Modifiers::NONE;
        let mut key = Key {
            code: KeyCode::Other,
            latin: None,
        };
        for part in keys.split('+') {
            match part {
                "ctrl" => modifiers.ctrl = true,
                "shift" => modifiers.shift = true,
                "alt" => modifiers.alt = true,
                "logo" => modifiers.logo = true,
                "left" => key.code = KeyCode::Left,
                "right" => key.code = KeyCode::Right,
                "up" => key.code = KeyCode::Up,
                "down" => key.code = KeyCode::Down,
                "home" => key.code = KeyCode::Home,
                "end" => key.code = KeyCode::End,
                "back" => key.code = KeyCode::Backspace,
                "delete" => key.code = KeyCode::Delete,
                "insert" => key.code = KeyCode::Insert,
                "enter" => key.code = KeyCode::Enter,
                "escape" => key.code = KeyCode::Escape,
                "tab" => key.code = KeyCode::Tab,
                letter if letter.chars().count() == 1 => {
                    // As on an Arabic keyboard, so that only the printed letter counts.
                    let latin = letter.chars().next();
                    key.code =
                        KeyCode::Character(if modifiers.ctrl { 'ش' } else { latin.unwrap() });
                    key.latin = latin;
                }
                other => panic!("no such key: {other}"),
            }
        }
        self.input(Input::Modifiers(modifiers));
        self.input(Input::KeyDown(key));
        self.input(Input::Modifiers(Modifiers::NONE));
    }

    /// What an input method shows, with a `|` for its cursor.
    fn compose(&mut self, text: &str) {
        let at = text.find('|');
        self.input(Input::Compose(Composition {
            text: text.replace('|', ""),
            cursor: at.map(|at| (at, at)),
            ..Composition::default()
        }));
    }

    fn enter(&mut self, text: &str) {
        self.input(Input::Compose(Composition {
            enter: text.to_owned(),
            ..Composition::default()
        }));
    }

    /// The text of the application with a `|` for the cursor, and with brackets around what is
    /// selected.
    fn state(&self) -> String {
        let part = self.view.tree().selection(self.field).unwrap();
        self.text.with(|text| {
            let (before, middle, after) =
                (&text[..part.start], &text[part.clone()], &text[part.end..]);
            match part.is_empty() {
                true => format!("{before}|{after}"),
                false => format!("{before}[{middle}]{after}"),
            }
        })
    }

    #[track_caller]
    fn expect(&mut self, state: &str) {
        assert_eq!(self.state(), state);
        // The next frame must not change any of it.
        self.draw();
        assert_eq!(self.state(), state);
    }

    /// What is drawn for the field.
    fn shapes(&mut self) -> Vec<Shape> {
        let viewport = self.view.viewport();
        let (width, height) = viewport.logical_size();
        let other = Viewport::new(width, height + 1, viewport.scale()).unwrap();
        self.view.set_viewport(other);
        self.draw();
        self.view.set_viewport(viewport);
        self.view.arrange(self.now, &mut self.fonts);
        let frame = self.view.frame(self.now, &mut self.fonts).unwrap();
        frame.commands.iter().map(|c| c.shape.clone()).collect()
    }

    /// The boxes with this colour.
    fn boxes(&mut self, color: Color) -> Vec<PixelRect> {
        let all = self.shapes().into_iter();
        all.filter_map(|shape| match shape {
            Shape::Box(shape) if shape.background == color => Some(shape.rect),
            _ => None,
        })
        .collect()
    }

    /// The cursor, which is a thin box.
    fn cursor(&mut self) -> Option<PixelRect> {
        let mut all = self.boxes(INK).into_iter();
        all.find(|rect| rect.bottom - rect.top > 10)
    }

    /// Where a point beside the first letters is, in the middle of the line.
    fn beside(&mut self, letters: &str) -> (f64, f64) {
        let mut fonts = Fonts::without_system();
        for file in fonts::FONTS {
            fonts.add(file.to_vec()).unwrap();
        }
        let mut view = View::new(Viewport::new(900, 100, 1.0).unwrap(), &Runtime::new());
        let tree = view.tree_mut();
        let row = BoxStyle {
            align: wadi_ui_core::Align::Start,
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), row).unwrap();
        let label = tree.add_label(tree.root(), letters, TextStyle::default());
        view.frame(Duration::ZERO, &mut fonts);
        let width = view.bounds(label.unwrap()).unwrap().width;
        let field = self.view.bounds(self.field).unwrap();
        (f64::from(field.x + width), f64::from(field.y + 5.0))
    }

    fn point(&mut self, (x, y): (f64, f64)) {
        self.input(Input::PointerMove { x, y });
    }

    fn down(&mut self) {
        self.input(Input::ButtonDown(Button::Primary, self.now));
    }

    fn up(&mut self) {
        self.input(Input::ButtonUp(Button::Primary));
    }
}

#[test]
fn latin_text_is_edited_as_everywhere() {
    let mut desk = Desk::new("");
    desk.expect("|");
    for (keys, state) in [
        ("H", "H|"),
        ("i", "Hi|"),
        (" ", "Hi |"),
        ("y", "Hi y|"),
        ("left", "Hi |y"),
        ("o", "Hi o|y"),
        ("delete", "Hi o|"),
        ("delete", "Hi o|"),
        ("back", "Hi |"),
        ("home", "|Hi "),
        ("left", "|Hi "),
        ("back", "|Hi "),
        ("shift+right", "[H]i "),
        ("shift+right", "[Hi] "),
        ("shift+left", "[H]i "),
        ("left", "|Hi "),
        ("shift+end", "[Hi ]"),
        ("right", "Hi |"),
        ("shift+home", "[Hi ]"),
        ("b", "b|"),
        ("ctrl+z", "[Hi ]"),
        ("ctrl+shift+z", "b|"),
        ("ctrl+z", "[Hi ]"),
        ("ctrl+y", "b|"),
        ("ctrl+y", "b|"),
    ] {
        desk.press(keys);
        assert_eq!(desk.state(), state, "after {keys}");
        desk.expect(state);
    }
}

#[test]
fn words_are_jumped_over_and_deleted() {
    let mut desk = Desk::new("one two,  three");
    for (keys, state) in [
        ("ctrl+left", "one two,  |three"),
        ("ctrl+left", "one two|,  three"),
        ("ctrl+left", "one |two,  three"),
        ("ctrl+left", "|one two,  three"),
        ("ctrl+left", "|one two,  three"),
        ("ctrl+shift+right", "[one] two,  three"),
        ("right", "one| two,  three"),
        ("ctrl+right", "one two|,  three"),
        ("ctrl+back", "one |,  three"),
        ("ctrl+z", "one two|,  three"),
        ("ctrl+delete", "one two|three"),
        ("ctrl+z", "one two|,  three"),
        ("end", "one two,  three|"),
        ("ctrl+back", "one two,  |"),
        ("ctrl+home", "|one two,  "),
        ("ctrl+end", "one two,  |"),
    ] {
        desk.press(keys);
        assert_eq!(desk.state(), state, "after {keys}");
    }
}

/// In Arabic the first letter is on the right. The keys go to where their arrows point.
#[test]
fn arabic_text_is_edited_as_a_reader_sees_it() {
    let mut desk = Desk::new("");
    desk.write("مرحبا");
    desk.expect("مرحبا|");
    for (keys, state) in [
        ("right", "مرحب|ا"),
        ("right", "مرح|با"),
        ("left", "مرحب|ا"),
        ("back", "مرح|ا"),
        ("shift+right", "مر[ح]ا"),
        ("home", "|مرحا"),
        ("right", "|مرحا"),
        ("left", "م|رحا"),
        ("shift+end", "م[رحا]"),
        // The left end of what was selected.
        ("left", "مرحا|"),
        ("ctrl+back", "|"),
        ("ctrl+z", "مرحا|"),
    ] {
        desk.press(keys);
        assert_eq!(desk.state(), state, "after {keys}");
        desk.expect(state);
    }
    // A letter with its signs is one for the reader.
    let mut desk = Desk::new("مَرّ");
    desk.press("back");
    desk.expect("مَ|");
    desk.press("right");
    desk.expect("|مَ");
    desk.press("delete");
    desk.expect("|");
}

/// Between two directions, the cursor visits every place, and never the same twice.
#[test]
fn mixed_text_has_every_place_once() {
    for text in ["abc مرحبا 123 def", "مرحبا abc، 12 بك", "a你مb"] {
        let mut desk = Desk::with(text, 280.0, 1.0, Field::default());
        let letters = text.chars().count();
        for (there, back) in [("left", "right"), ("right", "left")] {
            for _ in 0..letters + 5 {
                desk.press(back);
            }
            let mut last = desk.cursor().unwrap().left;
            let mut steps = 0;
            for _ in 0..letters + 5 {
                desk.press(there);
                let now = desk.cursor().unwrap().left;
                let is_on = if there == "left" {
                    now < last
                } else {
                    now > last
                };
                assert!(is_on || now == last, "{text}: {there} from {last} to {now}");
                steps += usize::from(is_on);
                last = now;
            }
            assert_eq!(steps, letters, "{text}: {there}");
        }
    }
}

#[test]
fn an_input_method_writes_chinese() {
    let mut desk = Desk::new("一段");
    desk.press("left");
    let shown = |desk: &Desk| desk.view.tree().text(desk.field).unwrap().to_owned();
    for (text, line) in [("n|", "一n段"), ("ni|", "一ni段"), ("ni h|", "一ni h段")] {
        desk.compose(text);
        // The application does not know yet.
        desk.expect("一|段");
        assert_eq!(shown(&desk), line);
    }
    let before = desk.cursor().unwrap().left;
    desk.compose("ni| h");
    assert!(desk.cursor().unwrap().left < before);
    // A line is below what is not finished.
    let below = |desk: &mut Desk| {
        let lines = desk.boxes(INK).into_iter();
        lines.filter(|rect| rect.bottom - rect.top == 1).count()
    };
    assert_eq!(below(&mut desk), 1);
    desk.compose("ni h");
    assert_eq!(desk.cursor(), None);
    desk.enter("你好");
    desk.expect("一你好|段");
    assert_eq!((shown(&desk), below(&mut desk)), ("一你好段".to_owned(), 0));
    // One go of the method is one step.
    desk.enter("世界");
    desk.press("ctrl+z");
    desk.expect("一你好|段");
    desk.press("ctrl+z");
    desk.expect("一|段");

    // It can finish something and begin the next in one go, and take the place of a selection.
    desk.press("ctrl+a");
    desk.input(Input::Compose(Composition {
        enter: "今天".to_owned(),
        text: "de".to_owned(),
        cursor: Some((0, 2)),
        ..Composition::default()
    }));
    desk.expect("今天|");
    assert_eq!(shown(&desk), "今天de");
    assert_eq!(desk.boxes(SELECTED).len(), 1);
    // It gives up.
    desk.compose("");
    desk.expect("今天|");
    assert_eq!(shown(&desk), "今天");
    // It corrects what is there. A half character is a whole one.
    for (delete, state) in [((3, 0), "今|"), ((1, 9), "|")] {
        desk.input(Input::Compose(Composition {
            delete,
            ..Composition::default()
        }));
        desk.expect(state);
    }
}

/// The method does not know that something else happened, so it has to forget what it has.
#[test]
fn an_unfinished_text_ends_with_everything_else() {
    type Act = fn(&mut Desk);
    let acts: [(&str, Act, &str); 7] = [
        ("a key", |desk| desk.press("left"), "a|b"),
        ("a letter", |desk| desk.write("c"), "abc|"),
        (
            "a click",
            |desk| {
                let start = desk.beside("");
                desk.point(start);
                desk.down();
                desk.up();
            },
            "|ab",
        ),
        (
            "the application",
            |desk| desk.text.set("xy".to_owned()),
            "xy|",
        ),
        (
            "the window",
            |desk| {
                desk.input(Input::Active(false));
                desk.input(Input::Active(true));
            },
            "ab|",
        ),
        (
            "the focus",
            |desk| {
                let field = desk.field;
                desk.tree().focus(None).unwrap();
                desk.tree().focus(Some(field)).unwrap();
            },
            "ab|",
        ),
        ("a paste", |desk| desk.press("ctrl+v"), "ab|"),
    ];
    for (name, act, state) in acts {
        let mut desk = Desk::new("ab");
        let session = |desk: &Desk| desk.view.text_input().unwrap().session;
        let first = session(&desk);
        desk.compose("ni|");
        desk.draw();
        assert_eq!(session(&desk), first);
        act(&mut desk);
        desk.draw();
        desk.expect(state);
        if name != "a paste" {
            assert_ne!(session(&desk), first, "{name}");
        }
    }
}

#[test]
fn what_an_input_method_says_can_be_wrong() {
    let mut desk = Desk::new("né");
    for (text, cursor) in [
        ("你好", (1, 2)),
        ("你好", (5, 1)),
        ("你好", (usize::MAX, usize::MAX)),
        ("a\nb\0", (0, 3)),
    ] {
        desk.input(Input::Compose(Composition {
            delete: (usize::MAX, usize::MAX),
            enter: "né".to_owned(),
            text: text.to_owned(),
            cursor: Some(cursor),
        }));
        desk.expect("né|");
    }
    desk.compose(&"长".repeat(100_000));
    desk.draw();
    let shown = desk.view.tree().text(desk.field).unwrap();
    assert!(shown.len() < 5000);
}

#[test]
fn text_goes_through_the_clipboard() {
    let mut desk = Desk::new("one two");
    desk.press("ctrl+c");
    desk.press("ctrl+x");
    assert_eq!((desk.requests, desk.copied.as_str()), (0, ""));
    desk.expect("one two|");
    desk.press("ctrl+shift+left");
    assert_eq!(desk.selected.as_deref(), Some("two"));
    desk.press("ctrl+x");
    desk.expect("one |");
    assert_eq!(desk.copied, "two");
    desk.press("home");
    desk.press("ctrl+v");
    desk.expect("two|one ");
    desk.press("ctrl+a");
    desk.press("ctrl+c");
    desk.press("end");
    desk.press("ctrl+v");
    desk.expect("twoone twoone |");
    // The old keys for the same.
    desk.press("ctrl+a");
    desk.press("shift+delete");
    desk.expect("|");
    desk.press("shift+insert");
    desk.expect("twoone twoone |");
    desk.press("shift+home");
    desk.press("ctrl+insert");
    assert_eq!(desk.copied, "twoone twoone ");
    // A paste is one step.
    desk.press("ctrl+z");
    desk.press("ctrl+z");
    desk.expect("[twoone twoone ]");
}

/// The window system hears of all of this at once, and the paste still comes first.
#[test]
fn a_paste_comes_before_what_was_typed_after_it() {
    let mut desk = Desk::new("");
    desk.copied = "one".to_owned();
    let key = |letter| Key {
        code: KeyCode::Character(letter),
        latin: Some(letter),
    };
    for input in [
        Input::Modifiers(Modifiers::CTRL),
        Input::KeyDown(key('v')),
        Input::KeyDown(key('a')),
        Input::KeyDown(key('x')),
        Input::KeyDown(key('v')),
        Input::KeyDown(key('v')),
        Input::Modifiers(Modifiers::NONE),
        Input::KeyDown(key('!')),
    ] {
        desk.view.input(input);
    }
    desk.deliver();
    desk.expect("oneone!|");
}

#[test]
fn a_paste_can_be_strange() {
    for (pasted, text) in [
        ("two\nlines\n", "two lines"),
        ("a\r\nb\rc\u{2028}d\u{85}", "a b c d"),
        ("\u{feff}a\tb\0\u{1b}[31m\u{7f}", "a b[31m"),
        ("\n\n", ""),
        ("", ""),
        ("👩\u{200d}🚀 مَ e\u{301}", "👩\u{200d}🚀 مَ e\u{301}"),
        // Signs that change the direction, and never end.
        ("\u{202e}abc\u{2066}", "\u{202e}abc\u{2066}"),
    ] {
        let mut desk = Desk::new("");
        desk.copied = pasted.to_owned();
        desk.press("ctrl+v");
        desk.expect(&format!("{text}|"));
        desk.press("left");
        desk.press("ctrl+left");
        desk.press("ctrl+back");
        desk.draw();
    }
    // An accent joins the letter before it.
    let mut desk = Desk::new("e");
    desk.write("\u{301}");
    desk.expect("e\u{301}|");
    desk.press("back");
    desk.expect("|");
    desk.write("\u{301}");
    desk.press("home");
    desk.write("e");
    desk.expect("e\u{301}|");
}

#[test]
fn a_large_paste_is_cut_off() {
    let mut desk = Desk::new("ab");
    desk.press("left");
    desk.copied = "你".repeat(1_000_000);
    desk.press("ctrl+v");
    let length = desk.text.with(String::len);
    assert!(
        length <= MAX_ENTERED && length > MAX_ENTERED - 3,
        "{length}"
    );
    assert!(
        desk.text
            .with(|text| text.starts_with("a你") && text.ends_with("你b"))
    );
    desk.draw();
    // There is no room for another one, but it can still be changed.
    let before = desk.state();
    desk.enter("你好你好");
    desk.expect(&before);
    desk.press("back");
    desk.enter("好");
    desk.press("ctrl+a");
    desk.write("x");
    desk.expect("x|");
    // One letter with more accents than anybody can count.
    desk.copied = format!("e{}", "\u{301}".repeat(100_000));
    desk.press("ctrl+v");
    desk.expect("x|");
    // The application can do what it wants.
    let long = "a".repeat(2 * MAX_ENTERED);
    desk.text.set(long.clone());
    desk.draw();
    desk.write("b");
    assert_eq!(desk.text.get(), long);
    desk.press("back");
    assert_eq!(desk.text.with(String::len), long.len() - 1);
}

#[test]
fn a_field_can_have_a_limit_and_a_filter() {
    let limited = |max| Field {
        max_length: Some(max),
        ..Field::default()
    };
    let mut desk = Desk::with("", 200.0, 1.0, limited(3));
    desk.write("abcd");
    desk.expect("abc|");
    // An accent makes no more characters, and neither does something in the place of another.
    desk.write("\u{301}");
    desk.expect("abc\u{301}|");
    desk.press("shift+left");
    desk.enter("👩\u{200d}🚀你");
    desk.expect("ab👩\u{200d}🚀|");
    desk.press("home");
    desk.write("x");
    desk.expect("|ab👩\u{200d}🚀");
    // Only the application can set more.
    desk.text.set("abcdef".to_owned());
    desk.draw();
    desk.write("x");
    desk.press("back");
    let state = desk.state();
    desk.write("x");
    desk.expect(&state);
    desk.press("ctrl+a");
    desk.write("xyzw");
    desk.expect("xyz|");
    let mut desk = Desk::with("", 200.0, 1.0, limited(0));
    desk.write("a");
    desk.expect("|");

    let digits = Field {
        accepts: Some(|letter| letter.is_ascii_digit()),
        ..Field::default()
    };
    let mut desk = Desk::with("", 200.0, 1.0, digits);
    desk.write("a1b2");
    desk.copied = "+212 600-00".to_owned();
    desk.press("ctrl+v");
    desk.expect("1221260000|");
    // What is refused deletes nothing.
    desk.press("ctrl+a");
    desk.write("x");
    desk.enter("你");
    desk.expect("[1221260000]");
}

#[test]
fn a_filter_that_panics_breaks_nothing() {
    let options = Field {
        accepts: Some(|letter| letter != 'x' || panic!("no x")),
        ..Field::default()
    };
    let mut desk = Desk::with("ab", 200.0, 1.0, options);
    let result = catch_unwind(AssertUnwindSafe(|| desk.write("x")));
    assert!(result.is_err());
    desk.write("c");
    desk.expect("abc|");
}

#[test]
fn a_password_stays_a_secret() {
    let options = Field {
        is_password: true,
        ..Field::default()
    };
    let mut desk = Desk::with("", 200.0, 1.0, options.clone());
    let field = desk.field;
    assert_eq!(desk.view.tree().role(field), Ok(Role::PasswordField));
    desk.write("se cre\u{301}t");
    desk.expect("se cre\u{301}t|");
    assert_eq!(desk.view.tree().text(field), Ok("•••••••"));
    let input = desk.view.text_input().unwrap();
    assert!(input.is_password && input.surrounding.is_none());
    desk.compose("wo|");
    desk.draw();
    assert_eq!(desk.view.tree().text(field), Ok("•••••••••"));
    for debug in [
        format!("{:?}", desk.view),
        format!("{:?}", desk.view.text_input()),
    ] {
        assert!(!debug.contains("cre") && !debug.contains("wo\""), "{debug}");
    }
    // Moving works on the characters, but nobody learns where the words are.
    desk.press("left");
    desk.press("left");
    desk.expect("se cr|e\u{301}t");
    desk.press("ctrl+left");
    desk.expect("|se cre\u{301}t");
    desk.press("ctrl+right");
    desk.expect("se cre\u{301}t|");
    let middle = desk.beside("•");
    desk.point(middle);
    for _ in 0..2 {
        desk.down();
        desk.up();
    }
    desk.expect("[se cre\u{301}t]");
    for keys in ["ctrl+c", "ctrl+x", "ctrl+insert", "shift+delete", "ctrl+a"] {
        desk.press(keys);
        desk.expect("[se cre\u{301}t]");
    }
    assert_eq!(
        (desk.requests, &desk.copied, &desk.selected),
        (0, &String::new(), &None)
    );
    // It can be deleted and pasted, and nothing brings it back.
    desk.press("ctrl+back");
    desk.expect("|");
    desk.copied = "pasted\n".to_owned();
    desk.press("ctrl+v");
    desk.expect("pasted|");
    desk.press("left");
    desk.press("ctrl+back");
    desk.expect("|d");
    for keys in ["ctrl+z", "ctrl+shift+z", "ctrl+y"] {
        desk.press(keys);
        desk.expect("|d");
    }
    // It can be shown, and hidden again. What was written before does not come back then.
    let shown = Field {
        is_password: false,
        ..options.clone()
    };
    desk.tree().set_field(field, shown).unwrap();
    desk.draw();
    assert_eq!(desk.view.tree().text(field), Ok("d"));
    assert_eq!(desk.view.tree().role(field), Ok(Role::TextField));
    desk.press("end");
    desk.write("e");
    desk.tree().set_field(field, options).unwrap();
    desk.press("ctrl+z");
    desk.expect("de|");
}

#[test]
fn the_pointer_selects() {
    let mut desk = Desk::new("one two three");
    let places = ["", "o", "one ", "one t", "one two three"].map(|text| desk.beside(text));
    let [start, first, second, inside, end] = places;
    desk.point(second);
    desk.down();
    desk.expect("one |two three");
    // It goes on outside of the field.
    desk.point((end.0 + 500.0, end.1 - 300.0));
    desk.expect("one [two three]");
    desk.point((start.0 - 500.0, start.1 + 300.0));
    desk.expect("[one ]two three");
    assert_eq!(desk.selected, None);
    desk.up();
    assert_eq!(desk.selected.as_deref(), Some("one "));
    // It is over.
    desk.point(inside);
    desk.expect("[one ]two three");

    // A second click comes too late, or is somewhere else, or it is a double click.
    desk.now += ms(5000);
    desk.point(inside);
    desk.down();
    desk.up();
    desk.now += ms(401);
    desk.down();
    desk.up();
    desk.expect("one t|wo three");
    desk.now += ms(1000);
    desk.point(first);
    desk.down();
    desk.up();
    desk.point(inside);
    desk.down();
    desk.up();
    desk.expect("one t|wo three");
    desk.down();
    desk.expect("one [two] three");
    // The rest goes by words.
    desk.point(first);
    assert!(desk.state().starts_with("[one two"), "{}", desk.state());
    desk.up();
    desk.point(inside);
    desk.now += ms(1000);
    for _ in 0..3 {
        desk.down();
        desk.up();
    }
    desk.expect("[one two three]");
    assert_eq!(desk.selected.as_deref(), Some("one two three"));

    // With Shift, the other end stays.
    desk.now += ms(1000);
    desk.point(second);
    desk.down();
    desk.up();
    desk.now += ms(1000);
    desk.input(Input::Modifiers(Modifiers::SHIFT));
    desk.point(end);
    desk.down();
    desk.up();
    desk.expect("one [two three]");
    desk.input(Input::Modifiers(Modifiers::NONE));

    // The middle button pastes what was selected, where the pointer is.
    desk.point(start);
    desk.tree().focus(None).unwrap();
    desk.input(Input::ButtonDown(Button::Middle, desk.now));
    desk.input(Input::ButtonUp(Button::Middle));
    desk.expect("two three|one two three");
    assert_eq!(desk.view.tree().focused(), Some(desk.field));
    // It selects nothing on its way, also if there is nothing to paste.
    desk.selected = None;
    desk.input(Input::ButtonDown(Button::Middle, desk.now));
    desk.point(end);
    desk.input(Input::ButtonUp(Button::Middle));
    assert!(!desk.state().contains('['), "{}", desk.state());

    // A border and room around the text move all letters.
    let mut desk = Desk::new("one two three");
    let field = desk.field;
    let style = BoxStyle {
        border: 20.0,
        padding: Insets::all(7.0),
        ..*desk.view.tree().style(field).unwrap()
    };
    desk.tree().set_style(field, style).unwrap();
    desk.draw();
    let place = desk.beside("one t");
    desk.point((place.0 + 27.0, place.1 + 27.0));
    desk.down();
    desk.expect("one t|wo three");
}

#[test]
fn a_long_line_follows_the_cursor() {
    for (text, scale) in [
        (
            "The quick brown fox jumps over the lazy dog again and again",
            1.0,
        ),
        (
            "قائمة التسوق هذا نص طويل يجب أن ينتهي بنقاط قائمة التسوق",
            1.6,
        ),
    ] {
        let mut desk = Desk::with(text, 100.0, scale, Field::default());
        let bounds = desk.view.bounds(desk.field).unwrap();
        let field = desk.field;
        let style = BoxStyle {
            padding: Insets {
                left: 7.0,
                right: 9.0,
                ..Insets::default()
            },
            ..*desk.view.tree().style(field).unwrap()
        };
        desk.tree().set_style(field, style).unwrap();
        desk.draw();
        let pixel = |at: f32| f64::from(at) * scale;
        let is_inside = |desk: &mut Desk| {
            let cursor = desk.cursor().unwrap();
            let start = (pixel(bounds.x) + 7.0 * scale).round() as i32;
            let end = (pixel(bounds.x + bounds.width) - 9.0 * scale).round() as i32;
            cursor.left >= start && cursor.right <= end && cursor.right > cursor.left
        };
        let left_of_text = |desk: &mut Desk| {
            let shapes = desk.shapes().into_iter();
            let mut texts = shapes.filter_map(|shape| match shape {
                Shape::Text(text) => Some(text.left),
                _ => None,
            });
            texts.next().unwrap()
        };
        assert!(is_inside(&mut desk));
        let at_end = left_of_text(&mut desk);
        for keys in ["left", "right", "ctrl+left", "ctrl+right", "home", "end"] {
            for _ in 0..70 {
                desk.press(keys);
                assert!(is_inside(&mut desk), "{keys}");
            }
        }
        assert_eq!(left_of_text(&mut desk), at_end);
        // The line only moves if the cursor would leave.
        desk.press("left");
        desk.press("left");
        assert_eq!(left_of_text(&mut desk), at_end);
        desk.press("end");
        // A shorter line leaves no room at its end.
        let side = |desk: &mut Desk| {
            let cursor = desk.cursor().unwrap();
            [cursor.left, cursor.right]
        };
        let before = side(&mut desk);
        desk.press("back");
        assert_eq!(side(&mut desk), before);
        desk.press("ctrl+z");
        // Without the focus, it shows the start.
        desk.tree().focus(None).unwrap();
        let away = left_of_text(&mut desk);
        assert_ne!(away, at_end);
        desk.tree().focus(Some(field)).unwrap();
        desk.press("home");
        assert!((left_of_text(&mut desk) - away).abs() <= 1);
        // As soon as there is room, nothing is hidden.
        desk.press("ctrl+a");
        desk.write("a");
        assert!(is_inside(&mut desk));
        let start = pixel(bounds.x) + 7.0 * scale;
        assert_eq!(f64::from(left_of_text(&mut desk)), start.round());
    }
}

/// Letters of other fonts are higher. A field that grew with them would move everything.
#[test]
fn a_field_never_changes_its_size() {
    for scale in [1.0, 1.25, 1.6, 2.0] {
        let mut desk = Desk::with("", 200.0, scale, Field::default());
        let before = desk.view.bounds(desk.field).unwrap();
        let cursor = desk.cursor().unwrap();
        let mut stands = Vec::new();
        for text in ["abc", "مرحبا", "你好", "😀", ""] {
            desk.text.set(text.to_owned());
            for shape in desk.shapes() {
                if let Shape::Text(text) = shape {
                    let glyph = text.glyphs.runs[0].glyphs[0].y;
                    stands.push(text.top + glyph as i32);
                }
            }
            assert_eq!(desk.view.bounds(desk.field).unwrap(), before);
            let now = desk.cursor().unwrap();
            assert_eq!((now.top, now.bottom), (cursor.top, cursor.bottom));
        }
        assert_eq!(stands.len(), 4);
        assert!(stands.iter().all(|stand| *stand == stands[0]), "{stands:?}");
    }
    // Without a width of its own it has room for some letters, whatever is in it.
    let mut desk = Desk::new("");
    let (field, width) = (desk.field, Property::Width);
    desk.tree().set(field, width, Length::Auto).unwrap();
    desk.draw();
    let empty = desk.view.bounds(field).unwrap();
    assert_eq!(empty.width, 140.0);
    desk.write("The quick brown fox jumps over the lazy dog");
    desk.draw();
    assert_eq!(desk.view.bounds(field).unwrap(), empty);
}

/// Something else can give way, but half a line of text is of no use.
#[test]
fn a_field_keeps_its_height_where_there_is_no_room() {
    let mut desk = Desk::new("abc");
    let before = desk.view.bounds(desk.field).unwrap();
    let (field, root) = (desk.field, desk.view.tree().root());
    for _ in 0..50 {
        let style = TextStyle::default();
        desk.tree().add_label(root, "neighbour", style).unwrap();
    }
    desk.draw();
    assert_eq!(desk.view.bounds(field).unwrap(), before);
    let clipped = BoxStyle {
        clip: true,
        ..*desk.view.tree().style(field).unwrap()
    };
    desk.tree().set_style(field, clipped).unwrap();
    desk.draw();
    assert_eq!(desk.view.bounds(field).unwrap().height, 0.0);
}

#[test]
fn an_empty_field_shows_its_placeholder() {
    for (placeholder, is_right) in [("Search", false), ("قائمة", true)] {
        let options = Field {
            placeholder: placeholder.into(),
            ..Field::default()
        };
        let mut desk = Desk::with("", 200.0, 1.0, options.clone());
        let texts = |desk: &mut Desk| {
            let shapes = desk.shapes().into_iter();
            let texts = shapes.filter_map(|shape| match shape {
                Shape::Text(text) => Some(text.color),
                _ => None,
            });
            texts.collect::<Vec<_>>()
        };
        assert_eq!(texts(&mut desk), [FAINT]);
        // The cursor is where the first letter will be.
        assert_eq!(desk.cursor().unwrap().left > 100, is_right);
        // It is no text.
        assert_eq!(desk.view.tree().text(desk.field), Ok(""));
        desk.write("a");
        assert_eq!(texts(&mut desk), [INK]);
        desk.press("back");
        assert_eq!(texts(&mut desk), [FAINT]);
        desk.compose("ni|");
        assert_eq!(texts(&mut desk), [INK]);
        desk.compose("");
        let (field, none) = (desk.field, Field::default());
        desk.tree().set_field(field, none).unwrap();
        assert_eq!(texts(&mut desk), []);
    }
}

#[test]
fn text_can_be_in_the_middle_or_at_the_end() {
    let mut desk = Desk::new("ab");
    let field = desk.field;
    let start = desk.cursor().unwrap().left;
    let mut last = start;
    for align in [TextAlign::Center, TextAlign::End] {
        desk.tree().set(field, Property::TextAlign, align).unwrap();
        desk.draw();
        let now = desk.cursor().unwrap();
        assert!(now.left > last + 50, "{align:?}");
        last = now.left;
        // The pointer finds the letters there.
        desk.now += ms(1000);
        desk.point((f64::from(now.left) - 14.0, f64::from(now.top) + 3.0));
        desk.down();
        desk.up();
        desk.press("end");
        desk.press("left");
        desk.expect("a|b");
        desk.press("end");
    }
    assert_eq!(last, 209);
}

/// The first letter of the word is there before the application knows, so it can take it back.
#[test]
fn the_application_and_the_field_follow_each_other() {
    let mut desk = Desk::new("one");
    desk.text.set("two".to_owned());
    desk.draw();
    desk.expect("two|");
    desk.press("left");
    // The cursor stays beside the same letters.
    desk.text.set("a two".to_owned());
    desk.expect("a tw|o");
    desk.text.set("a tw".to_owned());
    desk.expect("a tw|");
    // What came from outside cannot be undone.
    desk.press("ctrl+z");
    desk.expect("a tw|");

    // A function that clears the text comes between two letters, without a frame.
    let text = desk.text.clone();
    let lines = Rc::new(RefCell::new(Vec::new()));
    let known = Rc::clone(&lines);
    let field = desk.field;
    let on_enter = move |event: &Event| match event {
        Event::KeyDown(press) if press.key.code == KeyCode::Enter => {
            known.borrow_mut().push(text.get());
            text.set(String::new());
            Reply::Stop
        }
        _ => Reply::Pass,
    };
    desk.tree().on_event(field, on_enter).unwrap();
    for _ in 0..2 {
        desk.write("xy");
        desk.press("enter");
    }
    desk.write("z");
    desk.expect("z|");
    assert_eq!(*lines.borrow(), ["a twxy", "xy"]);

    // Two fields with the same text.
    let (text, style) = (desk.text.clone(), TextStyle::default());
    let root = desk.view.tree().root();
    let other = desk.tree().add_field(root, &text, style, Field::default());
    let other = other.unwrap();
    desk.write("!");
    desk.draw();
    assert_eq!(desk.view.tree().text(other), Ok("z!"));
    // Only the field changes its label.
    assert_eq!(desk.tree().set_text(other, "no"), Err(TreeError::NotALabel));
    assert_eq!(desk.tree().select(root, 0..0), Err(TreeError::NotAField));
    assert_eq!(desk.view.tree().selection(root), Err(TreeError::NotAField));
    desk.tree().remove(other).unwrap();
    desk.write("!");
    desk.expect("z!!|");
}

#[test]
fn keys_that_mean_nothing_to_a_field_go_on() {
    let mut desk = Desk::new("ab");
    let count = Rc::new(Cell::new(0));
    let field = desk.field;
    let root = desk.view.tree().root();
    // Parents, such as a list, and shortcuts only get what the field does not use.
    let clicks = Rc::clone(&count);
    desk.tree()
        .on_click(root, move || clicks.set(clicks.get() + 1000))
        .unwrap();
    let keys = Rc::clone(&count);
    let on_key = move |event: &Event| {
        if let Event::KeyDown(_) = event {
            keys.set(keys.get() + 1);
        }
        Reply::Pass
    };
    desk.tree().on_event(root, on_key).unwrap();
    for (modifiers, key) in [
        (Modifiers::NONE, KeyCode::Enter),
        (Modifiers::NONE, KeyCode::Character('n')),
        (Modifiers::NONE, KeyCode::Character(' ')),
        (Modifiers::CTRL, KeyCode::Character('n')),
        (Modifiers::CTRL, KeyCode::Character('a')),
        (Modifiers::ALT, KeyCode::Character('n')),
        (Modifiers::NONE, KeyCode::Delete),
    ] {
        let runs = Rc::clone(&count);
        let shortcut = Shortcut { modifiers, key };
        desk.tree()
            .on_shortcut(shortcut, move || runs.set(runs.get() + 100));
    }
    for (keys, expected) in [
        ("up", 1),
        ("down", 1),
        ("escape", 1),
        ("alt+left", 1),
        ("logo+a", 1),
        ("ctrl+n", 101),
        ("alt+n", 101),
        // It is no click on the field.
        ("enter", 101),
        ("n", 0),
        (" ", 0),
        ("ctrl+a", 0),
        ("delete", 0),
        ("delete", 0),
        ("home", 0),
        ("left", 0),
        ("back", 0),
        ("ctrl+z", 0),
        ("ctrl+v", 0),
        ("ctrl+c", 0),
    ] {
        count.set(0);
        desk.press(keys);
        assert_eq!(count.get(), expected, "{keys}");
    }
    // A click on a field is not one on what is around it.
    let place = desk.beside("");
    desk.point(place);
    desk.down();
    desk.up();
    assert_eq!(count.get(), 0);
    // The functions of the field itself come first.
    let no_a = |event: &Event| match event {
        Event::KeyDown(press) if press.key.code == KeyCode::Character('a') => Reply::Stop,
        _ => Reply::Pass,
    };
    desk.text.set(String::new());
    desk.tree().on_event(field, no_a).unwrap();
    desk.write("banana");
    desk.expect("bnn|");
}

#[test]
fn tab_selects_and_a_field_has_no_ring() {
    let mut desk = Desk::new("one");
    let field = desk.field;
    let root = desk.view.tree().root();
    let states = desk.tree().states(field).unwrap();
    let button = desk.tree().add(root, BoxStyle::default()).unwrap();
    desk.tree().set_focusable(button, true).unwrap();
    desk.press("tab");
    assert_eq!(desk.view.tree().focused(), Some(button));
    assert!(!states.get().focused);
    assert_eq!(desk.cursor(), None);
    desk.press("tab");
    assert!(states.get().focused && !states.get().ring);
    desk.expect("[one]");
    let is_ring = |shape: &Shape| matches!(shape, Shape::Box(shape) if shape.border > 0);
    assert!(!desk.shapes().iter().any(is_ring));
    // Beside selected text there is no cursor.
    assert_eq!(desk.cursor(), None);
    assert_eq!(desk.boxes(SELECTED).len(), 1);
    desk.press("right");
    assert!(desk.cursor().is_some());
    // Another window has the keyboard now.
    desk.input(Input::Active(false));
    assert_eq!(desk.cursor(), None);
    assert_eq!(desk.view.text_input(), None);
}

#[test]
fn a_disabled_field_cannot_be_changed() {
    let mut desk = Desk::new("one");
    let (field, input) = (
        desk.field,
        Input::Receive(desk.field, Content::Text("x".to_owned())),
    );
    desk.tree().set_disabled(field, true).unwrap();
    desk.input(input.clone());
    desk.write("x");
    desk.enter("x");
    let place = desk.beside("");
    desk.point(place);
    desk.down();
    desk.up();
    desk.expect("one|");
    assert_eq!(desk.view.text_input(), None);
    desk.tree().set_disabled(field, false).unwrap();
    // The paste comes late, but it belongs to this field.
    desk.input(input);
    desk.expect("onex|");
    desk.tree().remove(field).unwrap();
    desk.input(Input::Receive(field, Content::Text("x".to_owned())));
    desk.enter("x");
    assert_eq!(desk.text.get(), "onex");
}

#[test]
fn an_input_method_knows_where_it_writes() {
    for scale in [1.0, 1.6] {
        let options = Field::default();
        let mut desk = Desk::with("one مرحبا", 200.0, scale, options);
        desk.press("home");
        desk.press("shift+right");
        desk.draw();
        let input = desk.view.text_input().unwrap();
        assert_eq!(input.surrounding, Some(("one مرحبا".to_owned(), 1, 0)));
        assert!(!input.by_method && !input.is_password);
        desk.press("right");
        desk.enter("x");
        let drawn = desk.cursor().unwrap();
        let input = desk.view.text_input().unwrap();
        assert!(input.by_method);
        let cursor = input.cursor;
        let near =
            |logical: f32, pixel: i32| (f64::from(logical) * scale - f64::from(pixel)).abs() <= 1.0;
        assert!(near(cursor.x, drawn.left) && near(cursor.y, drawn.top));
        assert!(near(cursor.y + cursor.height, drawn.bottom));
    }
    // A message cannot be longer than this.
    let mut desk = Desk::new(&"你好".repeat(3000));
    for keys in ["left", "home", "shift+end"] {
        desk.press(keys);
        desk.draw();
        let (text, cursor, anchor) = desk.view.text_input().unwrap().surrounding.unwrap();
        assert!(text.len() <= 4000 && text.len() > 1500, "{}", text.len());
        assert!(text.is_char_boundary(cursor) && text.is_char_boundary(anchor));
    }
}

/// The limits of this milestone: a letter costs one line and one field, and a cursor only itself.
#[test]
fn a_letter_shapes_one_line_and_paints_one_field() {
    let mut desk = Desk::new("Buy some milk");
    let root = desk.view.tree().root();
    for _ in 0..50 {
        let style = TextStyle::default();
        desk.tree().add_label(root, "neighbour", style).unwrap();
    }
    desk.draw();
    let bounds = desk.view.bounds(desk.field).unwrap();
    let inside = |area: &PixelRect| {
        area.left as f32 >= bounds.x
            && area.top as f32 >= bounds.y - 1.0
            && area.right as f32 <= bounds.x + bounds.width
            && area.bottom as f32 <= bounds.y + bounds.height + 1.0
    };
    for (act, shaped) in [
        ("a", 1),
        ("back", 1),
        ("left", 0),
        ("shift+left", 0),
        ("ctrl+a", 0),
    ] {
        let before = desk.view.counters();
        desk.press(act);
        desk.view.arrange(desk.now, &mut desk.fonts);
        let frame = desk.view.frame(desk.now, &mut desk.fonts).unwrap();
        assert!(frame.changed.as_slice().iter().all(inside), "{act}");
        let after = desk.view.counters();
        assert_eq!(after.shaped - before.shaped, shaped, "{act}");
        assert_eq!(after.layouts, before.layouts, "{act}");
        assert_eq!(after.placed, before.placed, "{act}");
        assert_eq!(after.frames - before.frames, 1, "{act}");
    }
    // Several letters before one frame shape once, if nobody has to find a letter between them.
    let before = desk.view.counters().shaped;
    desk.write("abcdef");
    desk.draw();
    assert_eq!(desk.view.counters().shaped - before, 1);
}

#[test]
fn the_cursor_blinks_alone_and_then_rests() {
    let mut desk = Desk::new("abc");
    desk.write("d");
    desk.draw();
    let cursor = desk.cursor().unwrap();
    let mut changes = 0;
    let start = desk.now;
    while let Some(next) = desk.view.next_frame() {
        assert!(next > desk.now, "it is due already");
        let is_early = desk.after((next - desk.now) - ms(1));
        assert!(!is_early);
        desk.now = next;
        desk.view.arrange(desk.now, &mut desk.fonts);
        let frame = desk.view.frame(desk.now, &mut desk.fonts).unwrap();
        assert_eq!(frame.changed.as_slice(), [cursor]);
        changes += 1;
        assert!(changes < 100, "it never rests");
    }
    assert_eq!((changes, desk.now - start), (10, ms(5000)));
    assert_eq!(desk.cursor(), Some(cursor));
    let before = desk.view.counters();
    for _ in 0..100 {
        assert!(!desk.after(ms(100)));
        assert_eq!(desk.view.next_frame(), None);
    }
    assert_eq!(desk.view.counters().shaped, before.shaped);
    // Writing begins again, with a cursor that can be seen.
    desk.write("e");
    desk.draw();
    assert!(desk.view.next_frame().is_some());
    desk.after(ms(700));
    assert_eq!(desk.cursor(), None);
    desk.press("left");
    assert!(desk.cursor().is_some());
    // A selection has none, and neither has a window without the keyboard or a field without the focus.
    desk.press("ctrl+a");
    desk.draw();
    assert_eq!(desk.view.next_frame(), None);
    desk.press("left");
    desk.draw();
    assert!(desk.view.next_frame().is_some());
    desk.input(Input::Active(false));
    desk.draw();
    assert_eq!(desk.view.next_frame(), None);
    desk.input(Input::Active(true));
    desk.tree().focus(None).unwrap();
    desk.draw();
    assert_eq!(desk.view.next_frame(), None);
    // For people who do not like things to move, it only stays.
    let field = desk.field;
    desk.tree().focus(Some(field)).unwrap();
    desk.runtime.reduce_motion(true);
    assert!(desk.cursor().is_some());
    assert_eq!(desk.view.next_frame(), None);
}

/// One change after the other, compared with a list of characters.
#[test]
fn random_edits_equal_a_simple_model() {
    // None of these joins one of the others.
    const LETTERS: [&str; 9] = [
        "a",
        "B",
        " ",
        "é",
        "e\u{301}",
        "你",
        "😀",
        "👩\u{200d}🚀",
        "1",
    ];
    #[derive(Clone, Default, PartialEq, Debug)]
    struct Model {
        text: Vec<&'static str>,
        anchor: usize,
        cursor: usize,
    }
    impl Model {
        fn part(&self) -> (usize, usize) {
            (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
        }
        fn put(&mut self, new: &[&'static str]) {
            let (from, to) = self.part();
            self.text.splice(from..to, new.iter().copied());
            self.go(from + new.len(), false);
        }
        fn go(&mut self, to: usize, extend: bool) {
            self.cursor = to;
            if !extend {
                self.anchor = to;
            }
        }
        fn state(&self) -> String {
            let (from, to) = self.part();
            let [a, b, c] = [&self.text[..from], &self.text[from..to], &self.text[to..]];
            match from == to {
                true => format!("{}|{}", a.concat(), c.concat()),
                false => format!("{}[{}]{}", a.concat(), b.concat(), c.concat()),
            }
        }
    }
    for seed in 0..seeds(60) {
        let mut random = Random(seed);
        let mut desk = Desk::new("");
        let mut model = Model::default();
        let mut copied: Vec<&'static str> = Vec::new();
        for step in 0..120 {
            let (from, to) = model.part();
            let len = model.text.len();
            let shift = random.below(3) == 0;
            let prefix = if shift { "shift+" } else { "" };
            match random.below(12) {
                0..=4 => {
                    let letter = random.pick(&LETTERS);
                    desk.enter(letter);
                    model.put(&[letter]);
                }
                5 => {
                    desk.press("back");
                    if from == to && from > 0 {
                        model.anchor = from - 1;
                    }
                    model.put(&[]);
                }
                6 => {
                    desk.press("delete");
                    if from == to && to < len {
                        model.anchor = to + 1;
                    }
                    model.put(&[]);
                }
                7 => {
                    desk.press(&format!("{prefix}left"));
                    let to = if from != to && !shift {
                        from
                    } else {
                        model.cursor.max(1) - 1
                    };
                    model.go(to, shift);
                }
                8 => {
                    desk.press(&format!("{prefix}right"));
                    let to = if from != to && !shift {
                        to
                    } else {
                        (model.cursor + 1).min(len)
                    };
                    model.go(to, shift);
                }
                9 => {
                    desk.press(&format!("{prefix}home"));
                    model.go(0, shift);
                }
                10 => {
                    desk.press(&format!("{prefix}end"));
                    model.go(len, shift);
                }
                _ if from < to => {
                    desk.press("ctrl+x");
                    copied = model.text[from..to].to_vec();
                    model.put(&[]);
                }
                _ => {
                    desk.press("ctrl+v");
                    model.put(&copied.clone());
                }
            }
            assert_eq!(desk.state(), model.state(), "seed {seed}, step {step}");
            if random.below(4) == 0 {
                desk.expect(&model.state());
            }
        }
        // Everything comes back, as far as it is known.
        let end = desk.text.get();
        let steps = (0..500).take_while(|_| {
            // If somebody typed the same again, only the selection comes back.
            let before = desk.state();
            desk.press("ctrl+z");
            desk.state() != before
        });
        let steps = steps.count();
        if steps < 100 {
            assert_eq!(desk.text.get(), "", "seed {seed}");
        }
        for _ in 0..steps {
            desk.press("ctrl+y");
        }
        assert_eq!(desk.text.get(), end, "seed {seed}");
    }
}

/// Everything that somebody can do, with everything that a text can contain.
#[test]
fn random_edits_never_leave_the_cursor_inside_a_character() {
    const PARTS: [&str; 24] = [
        "a",
        "Z ",
        " ",
        "é",
        "e",
        "\u{301}",
        "\u{64e}",
        "م",
        "رح",
        "ب 1",
        "你好",
        "👩",
        "\u{200d}",
        "🚀",
        "👍",
        "🏽",
        "🇲",
        "🇦",
        "\u{202e}",
        "\u{2066}",
        "\u{1112}",
        "\u{1161}",
        "\r\n",
        "\u{2028}x\0",
    ];
    const KEYS: [&str; 17] = [
        "left",
        "right",
        "home",
        "end",
        "back",
        "delete",
        "ctrl+left",
        "ctrl+right",
        "ctrl+back",
        "ctrl+delete",
        "ctrl+a",
        "ctrl+c",
        "ctrl+x",
        "ctrl+v",
        "ctrl+z",
        "ctrl+y",
        "shift+insert",
    ];
    let some = |random: &mut Random, most| -> String {
        let count = random.below(most);
        (0..count).map(|_| random.pick(&PARTS)).collect()
    };
    for seed in 0..seeds(60) {
        let mut random = Random(seed);
        let options = Field {
            is_password: random.below(5) == 0,
            max_length: [None, Some(12)][random.below(2)],
            ..Field::default()
        };
        let scale = random.pick(&[1.0, 1.6]);
        let mut desk = Desk::with("", 90.0, scale, options);
        for step in 0..150 {
            match step % 7 {
                0 | 1 => {
                    let text = some(&mut random, 4);
                    desk.write(&text);
                }
                2 => {
                    let composition = Composition {
                        enter: some(&mut random, 3),
                        text: some(&mut random, 4),
                        delete: (random.below(9), random.below(9)),
                        cursor: [None, Some((random.below(20), random.below(20)))][random.below(2)],
                    };
                    let composition = Composition {
                        delete: if random.below(3) == 0 {
                            composition.delete
                        } else {
                            (0, 0)
                        },
                        ..composition
                    };
                    desk.input(Input::Compose(composition));
                }
                3 if random.below(6) == 0 => {
                    let text = some(&mut random, 9);
                    desk.text.set(text);
                }
                4 => {
                    desk.now += ms(random.below(900) as u64);
                    let point = (random.below(120) as f64, 10.0 + random.below(20) as f64);
                    desk.point(point);
                    match random.below(4) {
                        0 => desk.input(Input::ButtonDown(Button::Middle, desk.now)),
                        1 => desk.up(),
                        _ => desk.down(),
                    }
                    desk.input(Input::ButtonUp(Button::Middle));
                }
                _ => {
                    let shift = ["", "shift+"][random.below(2)];
                    desk.press(
                        &format!("{shift}{}", random.pick(&KEYS)).replace("shift+shift", "shift"),
                    );
                }
            }
            if random.below(3) == 0 {
                desk.draw();
            }
            let part = desk.view.tree().selection(desk.field).unwrap();
            let text = desk.text.get();
            let ends = characters(&text);
            assert!(
                ends.contains(&part.start) && ends.contains(&part.end),
                "seed {seed}, step {step}: {part:?} in {text:?}"
            );
        }
    }
}

/// A list builds its rows while it is watched. Fields in them read their text then.
#[test]
fn a_letter_does_not_build_the_rows_around_a_field_again() {
    let mut desk = Desk::new("");
    let built = Rc::new(Cell::new(0));
    let texts: Vec<_> = (0..3).map(|n| desk.runtime.signal(n.to_string())).collect();
    let fields = Rc::new(RefCell::new(Vec::new()));
    let (count, all, found) = (Rc::clone(&built), texts.clone(), Rc::clone(&fields));
    let tree = desk.tree();
    let root = tree.root();
    let list = tree.add(root, BoxStyle::default()).unwrap();
    let build = move |tree: &mut Tree, row, item: &wadi_ui_core::Derived<usize>| {
        count.set(count.get() + 1);
        let text = &all[item.get()];
        let field = tree.add_field(row, text, TextStyle::default(), Field::default())?;
        tree.focus(Some(field))?;
        tree.select(field, 0..1)?;
        found.borrow_mut().push(field);
        Ok(())
    };
    tree.bind_list(list, || vec![0, 1, 2], |n| *n, build)
        .unwrap();
    desk.draw();
    assert_eq!(built.get(), 3);
    let before = desk.view.counters();
    desk.write("ab");
    desk.draw();
    assert_eq!(texts[2].get(), "ab");
    assert_eq!(built.get(), 3);
    // Each letter tells the field about its own text, and nothing else.
    let after = desk.view.counters();
    assert!(after.bindings - before.bindings <= 2);
    assert_eq!(after.layouts, before.layouts);
}

#[test]
fn a_style_without_sense_does_no_harm() {
    let strange = [0.0, -5.0, 1e-30, 1e30, f32::MAX, f32::INFINITY, f32::NAN];
    for scale in [0.1, 1.0, 8.0] {
        for size in strange {
            for length in strange {
                let mut desk = Desk::with("ab مرحبا", 50.0, scale, Field::default());
                let field = desk.field;
                let style = TextStyle {
                    size,
                    ..TextStyle::default()
                };
                // Some of these are refused, and then the old style stays.
                let _ = desk.tree().set_text_style(field, style);
                let style = BoxStyle {
                    padding: Insets::all(length),
                    border: length,
                    ..BoxStyle::default()
                };
                let _ = desk.tree().set_style(field, style);
                desk.draw();
                desk.press("left");
                desk.press("shift+home");
                desk.write("c");
                desk.point((15.0, 15.0));
                desk.down();
                desk.up();
                desk.compose("ni|");
                desk.draw();
                desk.view.text_input();
                desk.press("ctrl+a");
                desk.press("delete");
                desk.draw();
                assert_eq!(desk.text.get(), "");
            }
        }
    }
}

/// All of these consist of several code points.
#[test]
fn one_key_deletes_what_a_reader_sees_as_one() {
    for character in [
        "e\u{301}",
        "\u{645}\u{64e}",
        "👩\u{200d}🚀",
        "👍🏽",
        "🇲🇦",
        "\u{1112}\u{1161}\u{11ab}",
    ] {
        let mut desk = Desk::new(&format!("a{character}b"));
        desk.press("left");
        desk.expect(&format!("a{character}|b"));
        desk.press("back");
        desk.expect("a|b");
        desk.press("ctrl+z");
        desk.press("home");
        desk.press("right");
        desk.expect(&format!("a|{character}b"));
        desk.press("delete");
        desk.expect("a|b");
    }
}

/// One step takes back what somebody did in one go.
#[test]
fn a_step_is_a_word_or_what_was_done_at_one_place() {
    let mut desk = Desk::new("");
    desk.write("one two");
    desk.press("ctrl+z");
    desk.expect("one |");
    desk.press("ctrl+z");
    desk.expect("|");
    // Whoever goes away and comes back begins something new.
    desk.write("ab");
    desk.press("left");
    desk.press("right");
    desk.write("c");
    desk.press("ctrl+z");
    desk.expect("ab|");
    // Only so many steps are kept.
    let mut desk = Desk::new("");
    desk.write(&"a ".repeat(150));
    for _ in 0..150 {
        desk.press("ctrl+z");
    }
    desk.expect(&format!("{}|", "a ".repeat(50)));
}

/// An application can set what nobody could write. The cursor still gets past everything.
#[test]
fn the_cursor_gets_past_letters_that_are_not_shown() {
    for text in [
        "a\r\nb",
        "\r\n",
        "a\0\u{301}b",
        "\r\nا\r\n",
        "a\u{2028}\u{301}\r\n",
    ] {
        let mut desk = Desk::new(text);
        let stops = characters(text);
        for start in ["home", "end"] {
            let mut seen = Vec::new();
            for key in ["left", "right"] {
                desk.press(start);
                for _ in 0..stops.len() {
                    seen.push(desk.view.tree().selection(desk.field).unwrap().start);
                    desk.press(key);
                }
            }
            assert!(
                seen.iter().all(|at| stops.contains(at)),
                "{text:?} {seen:?}"
            );
            let ends = [0, text.len()];
            assert!(ends.iter().all(|at| seen.contains(at)), "{text:?} {seen:?}");
        }
    }
}

#[test]
fn an_input_method_deletes_on_both_sides() {
    let mut desk = Desk::new("abcdef");
    let field = desk.field;
    desk.tree().select(field, 3..3).unwrap();
    let delete = |desk: &mut Desk, delete, enter: &str| {
        desk.input(Input::Compose(Composition {
            delete,
            enter: enter.to_owned(),
            ..Composition::default()
        }));
    };
    delete(&mut desk, (1, 2), "");
    desk.expect("ab|f");
    delete(&mut desk, (0, 1), "x");
    desk.expect("abx|");
    // More than there is.
    delete(&mut desk, (usize::MAX, usize::MAX), "");
    desk.expect("|");
}

/// A shaped line takes some KB, and only the field with the focus needs it.
#[test]
fn a_field_without_the_focus_keeps_no_line() {
    let mut desk = Desk::new("");
    let fields: Vec<_> = (0..50)
        .map(|_| {
            let text = desk.runtime.signal("The quick brown fox jumps".to_owned());
            let tree = desk.tree();
            let root = tree.root();
            let style = TextStyle::default();
            tree.add_field(root, &text, style, Field::default())
                .unwrap()
        })
        .collect();
    let visit_all = |desk: &mut Desk| {
        for field in &fields {
            desk.tree().focus(Some(*field)).unwrap();
            desk.draw();
            // This needs to know where the letters are.
            desk.press("left");
            desk.draw();
        }
        allocations::live_bytes()
    };
    desk.draw();
    let before = allocations::live_bytes();
    let after = visit_all(&mut desk);
    let each = (after - before) / fields.len() as i64;
    assert!(each < 200, "{each} bytes for each field");
    assert!(visit_all(&mut desk) <= after + 1000);
}
