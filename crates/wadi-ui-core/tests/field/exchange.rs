//! What goes from one place to another, by the clipboard and with the pointer.

use wadi_ui_core::{Bounds, Derived, Kinds, States};

use super::*;

/// What a function of an element got.
type Got = Rc<RefCell<Vec<Content>>>;

/// A page that takes files, with a field inside of it, and a card beside it that gives a file.
struct Page {
    desk: Desk,
    page: ElementId,
    card: ElementId,
    got: Got,
    given: Rc<RefCell<Option<Content>>>,
    states: Derived<States>,
}

fn text(text: &str) -> Content {
    Content::Text(text.to_owned())
}

fn files(paths: &[&str]) -> Content {
    Content::Files(paths.iter().map(PathBuf::from).collect())
}

impl Page {
    fn new(written: &str) -> Self {
        let options = Field {
            many_lines: true,
            ..Field::default()
        };
        let mut desk = Desk::with(written, 200.0, 1.0, options);
        let (field, tree) = (desk.field, desk.view.tree_mut());
        let root = tree.root();
        let style = BoxStyle {
            width: Length::Px(280.0),
            height: Length::Px(50.0),
            shrink: 0.0,
            ..BoxStyle::default()
        };
        let page = tree.add(root, style).unwrap();
        tree.move_to(field, page, 0).unwrap();
        tree.set(field, Property::Grow, 0.0).unwrap();
        let got = Got::default();
        let log = Rc::clone(&got);
        tree.on_receive(page, Kinds::FILES, move |content| {
            log.borrow_mut().push(content.clone());
        })
        .unwrap();
        let states = tree.states(page).unwrap();
        let small = BoxStyle {
            width: Length::Px(50.0),
            height: Length::Px(20.0),
            ..BoxStyle::default()
        };
        let card = tree.add(root, small).unwrap();
        tree.set_focusable(card, true).unwrap();
        let given = Rc::new(RefCell::new(Some(files(&["/a b"]))));
        let gives = Rc::clone(&given);
        tree.on_give(card, move || gives.borrow().clone()).unwrap();
        desk.draw();
        Self {
            desk,
            page,
            card,
            got,
            given,
            states,
        }
    }

    /// Something is dragged to a place in an element.
    fn drag(&mut self, element: ElementId, (x, y): (f32, f32), offers: Kinds) {
        let bounds = self.desk.view.bounds(element).unwrap();
        self.desk.input(Input::DragMove {
            x: f64::from(bounds.x + x),
            y: f64::from(bounds.y + y),
            offers,
        });
    }

    fn asked(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.desk.others)
    }

    fn start(&mut self, element: ElementId, by: (f64, f64)) {
        let Bounds { x, y, .. } = self.desk.view.bounds(element).unwrap();
        let (x, y) = (f64::from(x) + 5.0, f64::from(y) + 5.0);
        // Everybody sees what is selected before they drag it.
        self.desk.after(ms(900));
        self.desk.point((x, y));
        self.desk.down();
        self.desk.point((x + by.0, y + by.1));
    }
}

#[test]
fn files_go_to_the_page_and_text_goes_to_the_field() {
    let mut on = Page::new("one two");
    let (page, field) = (on.page, on.desk.field);
    // The page is what counts for files, also below the field.
    on.drag(field, (5.0, 5.0), Kinds::ALL);
    assert_eq!(on.asked(), [Request::Accept(Kinds::FILES)]);
    assert!(on.states.get().dropping);
    on.drag(page, (250.0, 40.0), Kinds::ALL);
    assert_eq!(on.asked(), [], "nothing changed");
    on.desk.input(Input::Drop);
    assert_eq!(on.asked(), [Request::Drop(Some((page, Kinds::FILES)))]);
    assert!(!on.states.get().dropping);
    on.desk.input(Input::Receive(page, files(&["/a", "/b"])));
    assert_eq!(on.got.take(), [files(&["/a", "/b"])]);
    // Beside of the field nobody takes a text.
    on.drag(page, (250.0, 40.0), Kinds::TEXT);
    assert_eq!(on.asked(), []);
    let (x, _) = on.desk.beside("one");
    let left = x as f32 - on.desk.view.bounds(field).unwrap().x;
    on.drag(field, (left, 5.0), Kinds::TEXT);
    assert_eq!(on.asked(), [Request::Accept(Kinds::TEXT)]);
    on.desk.input(Input::Drop);
    assert_eq!(on.asked(), [Request::Drop(Some((field, Kinds::TEXT)))]);
    on.desk.input(Input::Receive(field, text("\nand")));
    on.desk.expect("one\nand| two");
    assert_eq!(on.got.take(), []);
}

#[test]
fn nobody_gets_what_nobody_takes() {
    let mut on = Page::new("");
    let card = on.card;
    on.drag(card, (5.0, 5.0), Kinds::ALL);
    on.desk.input(Input::Drop);
    assert_eq!(on.asked(), [Request::Drop(None)]);
    // It left before somebody let go.
    let page = on.page;
    on.drag(page, (5.0, 40.0), Kinds::FILES);
    on.desk.input(Input::DragLeave);
    assert!(!on.states.get().dropping);
    on.desk.input(Input::Drop);
    let refused = [Request::Accept(Kinds::FILES), Request::Drop(None)];
    assert_eq!(on.asked(), refused, "the other side waits for an answer");
    // Something disabled takes nothing.
    on.desk.tree().set_disabled(page, true).unwrap();
    on.drag(page, (5.0, 40.0), Kinds::FILES);
    assert_eq!(on.asked(), []);
    on.desk.input(Input::Receive(page, files(&["/a"])));
    assert_eq!(on.got.take(), []);
    // What was removed gets nothing either, and neither does its field.
    on.desk.tree().set_disabled(page, false).unwrap();
    on.drag(page, (5.0, 40.0), Kinds::FILES);
    on.desk.tree().remove(page).unwrap();
    on.desk.draw();
    on.asked();
    on.desk.input(Input::Drop);
    let refused = [Request::Accept(Kinds::NONE), Request::Drop(None)];
    assert_eq!(on.asked(), refused);
    on.desk.input(Input::Receive(page, files(&["/a"])));
    assert_eq!(on.got.take(), []);
}

/// Browsers offer a link in the same way as a file. Only what arrives says what it is.
#[test]
fn what_looked_like_files_can_be_a_text() {
    let mut on = Page::new("one two");
    let (page, field) = (on.page, on.desk.field);
    let (x, _) = on.desk.beside("one");
    let left = x as f32 - on.desk.view.bounds(field).unwrap().x;
    on.desk.tree().focus(None).unwrap();
    on.drag(field, (left, 5.0), Kinds::ALL);
    on.desk.input(Input::Drop);
    let asked = Request::Drop(Some((field, Kinds::ALL)));
    assert_eq!(on.asked(), [Request::Accept(Kinds::FILES), asked]);
    on.desk.input(Input::Receive(field, text(" a:b")));
    on.desk.expect("one a:b| two");
    assert_eq!(on.desk.view.tree().focused(), Some(field));
    // If they are files, the cursor stays where it is.
    on.desk.press("ctrl+home");
    on.drag(field, (left, 5.0), Kinds::ALL);
    on.desk.input(Input::Drop);
    on.desk.input(Input::Receive(field, files(&["/a"])));
    assert_eq!(on.got.take(), [files(&["/a"])]);
    on.desk.expect("|one a:b two");
    // These never came, and a text that somebody pastes later has nothing to do with them.
    on.drag(field, (left, 5.0), Kinds::ALL);
    on.desk.input(Input::Drop);
    on.desk.files = None;
    on.desk.copied = "x".to_owned();
    on.desk.press("ctrl+v");
    on.desk.expect("x|one a:b two");
    // Beside of the field, nobody takes the text.
    on.drag(page, (250.0, 40.0), Kinds::ALL);
    on.desk.input(Input::Drop);
    on.desk.input(Input::Receive(page, text("no")));
    on.desk.expect("x|one a:b two");
}

/// Such as a slider or a button on a card.
#[test]
fn what_reacts_to_a_press_is_not_dragged_with_what_is_around_it() {
    let mut on = Page::new("");
    let card = on.card;
    let tree = on.desk.tree();
    let small = BoxStyle {
        width: Length::Px(20.0),
        ..BoxStyle::default()
    };
    let icon = tree.add(card, small).unwrap();
    on.desk.draw();
    on.start(icon, (0.0, 9.0));
    assert_eq!(on.asked(), [Request::Drag(files(&["/a b"]))]);
    on.desk.up();
    let moves = Rc::new(Cell::new(0));
    let count = Rc::clone(&moves);
    let slide = move |event: &Event| {
        count.set(count.get() + usize::from(matches!(event, Event::Move(_))));
        Reply::Pass
    };
    on.desk.tree().on_event(icon, slide).unwrap();
    on.start(icon, (0.0, 9.0));
    assert_eq!(on.asked(), []);
    assert!(moves.get() > 0);
    on.desk.up();
}

#[test]
fn elements_that_move_below_a_drag_are_noticed() {
    let mut on = Page::new("");
    let (page, card) = (on.page, on.card);
    on.drag(page, (5.0, 40.0), Kinds::FILES);
    on.asked();
    on.desk
        .tree()
        .set(page, Property::Height, Length::Px(20.0))
        .unwrap();
    on.desk.draw();
    on.desk.deliver();
    assert_eq!(on.asked(), [Request::Accept(Kinds::NONE)]);
    assert!(!on.states.get().dropping);
    let _ = card;
}

#[test]
fn a_mark_shows_where_a_text_lands() {
    let mut on = Page::new("one two");
    let (field, card) = (on.desk.field, on.card);
    on.desk.tree().focus(Some(card)).unwrap();
    assert_eq!(on.desk.cursor(), None);
    let (x, _) = on.desk.beside("one");
    let left = x as f32 - on.desk.view.bounds(field).unwrap().x;
    on.drag(field, (left, 5.0), Kinds::TEXT);
    let mark = on.desk.cursor().expect("there is no mark");
    assert!((f64::from(mark.left) - x).abs() <= 1.0);
    // It does not blink, so nothing wakes up for it.
    on.desk.draw();
    assert_eq!(on.desk.view.next_frame(), None);
    on.desk.input(Input::DragLeave);
    assert_eq!(on.desk.cursor(), None);
    assert_eq!(on.desk.view.tree().focused(), Some(card));
    // Whoever drops something goes on writing there.
    on.drag(field, (left, 5.0), Kinds::TEXT);
    on.desk.input(Input::Drop);
    assert_eq!(on.desk.view.tree().focused(), Some(field));
    on.desk.expect("one| two");
}

#[test]
fn an_element_gives_what_is_dragged_and_copied() {
    let mut on = Page::new("");
    let card = on.card;
    let clicks = Rc::new(Cell::new(0));
    let count = Rc::clone(&clicks);
    on.desk
        .tree()
        .on_click(card, move || count.set(count.get() + 1))
        .unwrap();
    // A little is still a click.
    on.start(card, (2.0, 2.0));
    on.desk.up();
    assert_eq!((on.asked(), clicks.take()), (vec![], 1));
    on.start(card, (0.0, 9.0));
    assert_eq!(on.asked(), [Request::Drag(files(&["/a b"]))]);
    // The press is over, whatever else the pointer does.
    on.desk.point((200.0, 90.0));
    on.desk.point((20.0, 70.0));
    on.desk.up();
    assert_eq!((on.asked(), clicks.take()), (vec![], 0));
    // Now there is nothing, so it is a press like any other.
    let given = on.given.take();
    on.start(card, (0.0, 9.0));
    on.desk.up();
    assert_eq!((on.asked(), clicks.take()), (vec![], 1));
    // The same with the keyboard.
    on.desk.tree().focus(Some(card)).unwrap();
    on.desk.press("ctrl+c");
    assert_eq!(on.asked(), []);
    on.given.replace(given);
    for keys in ["ctrl+c", "ctrl+insert"] {
        on.desk.press(keys);
        let copied = Request::Copy(Clipboard::Copied, files(&["/a b"]));
        assert_eq!(on.asked(), [copied], "{keys}");
    }
    // And back, onto the page.
    let page = on.page;
    on.desk.files = Some(vec!["/a b".into()]);
    on.desk.tree().set_focusable(page, true).unwrap();
    on.desk.tree().focus(Some(page)).unwrap();
    for keys in ["ctrl+v", "shift+insert"] {
        on.desk.press(keys);
        assert_eq!(on.got.take(), [files(&["/a b"])], "{keys}");
    }
}

#[test]
fn files_are_pasted_next_to_text() {
    let mut on = Page::new("");
    on.desk.copied = "text".to_owned();
    on.desk.press("ctrl+v");
    on.desk.expect("text|");
    on.desk.files = Some(vec!["/a".into()]);
    on.desk.press("ctrl+v");
    on.desk.expect("text|");
    assert_eq!(on.got.take(), [files(&["/a"])]);
    // Without the page, their paths are a text.
    let options = Field {
        many_lines: true,
        ..Field::default()
    };
    let mut desk = Desk::with("", 200.0, 1.0, options);
    desk.files = Some(vec!["/a".into(), "/b".into()]);
    desk.press("ctrl+v");
    desk.expect("/a\n/b|");
    // Nothing takes anything here, so nobody asks.
    let mut on = Page::new("");
    let card = on.card;
    on.desk.tree().focus(Some(card)).unwrap();
    on.desk.requests = 0;
    on.desk.press("ctrl+v");
    assert_eq!(on.desk.requests, 0);
}

#[test]
fn selected_text_is_dragged_out_of_a_field() {
    let mut on = Page::new("one two");
    let field = on.desk.field;
    let state = "[one] two";
    on.desk.press("ctrl+home");
    for _ in 0..3 {
        on.desk.press("shift+right");
    }
    on.desk.expect(state);
    on.start(field, (0.0, 30.0));
    assert_eq!(on.asked(), [Request::Drag(text("one"))]);
    on.desk.expect(state);
    // It can land in the same field.
    let (x, _) = on.desk.beside("one two");
    let left = x as f32 - on.desk.view.bounds(field).unwrap().x;
    on.drag(field, (left, 5.0), Kinds::TEXT);
    on.desk.input(Input::Drop);
    let taken = Request::Drop(Some((field, Kinds::TEXT)));
    assert_eq!(on.asked(), [Request::Accept(Kinds::TEXT), taken]);
    on.desk.input(Input::Receive(field, text("one")));
    on.desk.expect("one twoone|");
    // A click on the selected text is still a click, and a double click selects a word.
    on.desk.press("ctrl+a");
    on.start(field, (0.0, 0.0));
    on.desk.expect("[one twoone]");
    on.desk.up();
    on.desk.expect("o|ne twoone");
    on.desk.down();
    on.desk.up();
    on.desk.expect("[one] twoone");
    // Beside of what is selected, the pointer selects.
    on.desk.press("ctrl+end");
    on.start(field, (20.0, 0.0));
    on.desk.up();
    assert_eq!(on.asked(), []);
    // A password never leaves its field.
    let options = Field {
        is_password: true,
        ..Field::default()
    };
    on.desk.tree().set_field(field, options).unwrap();
    on.desk.press("ctrl+a");
    on.start(field, (0.0, 30.0));
    assert_eq!(on.asked(), []);
}

/// The view is in use when a function runs, and one that panics leaves everything as it is.
#[test]
fn a_function_that_panics_breaks_nothing() {
    let mut on = Page::new("");
    let (page, card) = (on.page, on.card);
    on.desk
        .tree()
        .on_receive(page, Kinds::ALL, |_| panic!("on purpose"))
        .unwrap();
    on.desk
        .tree()
        .on_give(card, || panic!("on purpose"))
        .unwrap();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let desk = &mut on.desk;
    let taken = catch_unwind(AssertUnwindSafe(|| {
        desk.input(Input::Receive(page, files(&["/a"])));
    }));
    assert!(taken.is_err());
    let given = catch_unwind(AssertUnwindSafe(|| on.start(card, (0.0, 9.0))));
    std::panic::set_hook(hook);
    assert!(given.is_err());
    on.desk.up();
    assert_eq!(on.asked(), []);
    let got = Rc::clone(&on.got);
    let take = move |content: &Content| got.borrow_mut().push(content.clone());
    on.desk.tree().on_receive(page, Kinds::ALL, take).unwrap();
    on.desk.input(Input::Receive(page, text("again")));
    assert_eq!(on.got.take(), [text("again")]);
}
