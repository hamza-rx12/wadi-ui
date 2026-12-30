//! What a screen reader is told, and what it can do.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use wadi_ui_core::{
    Action, BoxStyle, Composition, Description, Direction, ElementId, Event, Field, Fonts, Input,
    Length, Outline, Property, Reply, Role, Runtime, Setting, Signal, TextStyle, Tree, View,
    Viewport,
};

struct Page {
    view: View,
    fonts: Fonts,
    now: Duration,
    runtime: Runtime,
}

impl Page {
    fn new() -> Self {
        let runtime = Runtime::new();
        let mut fonts = Fonts::without_system();
        for file in fonts::FONTS {
            fonts.add(file.to_vec()).unwrap();
        }
        let mut view = View::new(Viewport::new(200, 100, 2.0).unwrap(), &runtime);
        let tree = view.tree_mut();
        let column = BoxStyle {
            direction: Direction::Column,
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), column).unwrap();
        Self {
            view,
            fonts,
            now: Duration::ZERO,
            runtime,
        }
    }

    fn tree(&mut self) -> &mut Tree {
        self.view.tree_mut()
    }

    fn draw(&mut self) {
        self.now += Duration::from_secs(1);
        self.view.arrange(self.now, &mut self.fonts);
        self.view.frame(self.now, &mut self.fonts);
    }

    fn describe(&mut self) -> Outline {
        self.draw();
        self.view.describe()
    }

    fn act(&mut self, element: ElementId, action: Action) {
        self.view.input(Input::Act(element, action));
        while let Some(call) = self.view.next_call(true, &mut self.fonts) {
            let answer = call.run();
            self.view.answer(answer);
        }
    }

    fn add(&mut self, role: Role, height: f32) -> ElementId {
        let style = BoxStyle {
            height: Length::Px(height),
            shrink: 0.0,
            ..BoxStyle::default()
        };
        let tree = self.tree();
        let element = tree.add(tree.root(), style).unwrap();
        tree.set_role(element, role).unwrap();
        element
    }

    fn label(&mut self, parent: ElementId, text: &str) -> ElementId {
        let style = TextStyle::default();
        self.tree().add_label(parent, text, style).unwrap()
    }

    fn field(&mut self, text: &Signal<String>, options: Field) -> ElementId {
        let tree = self.tree();
        let (root, style) = (tree.root(), TextStyle::default());
        let field = tree.add_field(root, text, style, options).unwrap();
        tree.set(field, Property::Width, Length::Px(60.0)).unwrap();
        field
    }
}

fn find(outline: &Outline, element: ElementId) -> &Description {
    let mut all = outline.elements.iter();
    all.find(|one| one.element == element)
        .expect("it is not there")
}

/// The elements that are there, without the root.
fn all(outline: &Outline) -> Vec<ElementId> {
    let all = outline.elements.iter().skip(1);
    all.map(|one| one.element).collect()
}

#[test]
fn only_what_says_something_is_there() {
    let mut page = Page::new();
    let around = page.add(Role::Generic, 20.0);
    let button = page.tree().add(around, BoxStyle::default()).unwrap();
    page.tree().set_role(button, Role::Button).unwrap();
    let words = page.label(button, "New");
    page.label(button, "note");
    page.label(around, " ");
    page.add(Role::Scrollbar, 5.0);
    let faded = page.add(Role::Group, 5.0);
    page.label(faded, "Nobody sees this");
    page.tree().set(faded, Property::Opacity, 0.0).unwrap();
    let label = page.label(around, "A label");
    let outline = page.describe();
    // The box around them only arranges them.
    assert_eq!(all(&outline), [button, label]);
    assert_eq!(outline.elements[0].children, [button, label]);
    assert_eq!(find(&outline, button).name, "New note");
    assert_eq!(find(&outline, label).name, "A label");
    assert_eq!(outline.focus, page.tree().root());
    // Its own name comes first, and it follows what it is bound to.
    let name = page.runtime.signal("Add".to_owned());
    let bound = name.map(String::clone);
    page.tree().bind(button, Property::Name, bound).unwrap();
    name.set("Neu".to_owned());
    page.tree()
        .set(words, Property::Text, "x".to_owned())
        .unwrap();
    assert_eq!(find(&page.describe(), button).name, "Neu");
    // Whatever somebody can use is there, and has to say what it is.
    page.tree().set_focusable(around, true).unwrap();
    let outline = page.describe();
    assert_eq!(all(&outline), [around, button, label]);
    let lack: Vec<_> = outline.elements.iter().filter(|e| e.lacks_name()).collect();
    assert_eq!(lack, [find(&outline, around)]);
    assert!(outline.to_string().contains("Generic, LACKS A NAME"));
}

/// A row is called what it says, and not what somebody can do with it.
#[test]
fn a_row_does_not_say_its_buttons() {
    let mut page = Page::new();
    let row = page.add(Role::ListItem, 20.0);
    let inside = page.tree().add(row, BoxStyle::default()).unwrap();
    page.label(inside, "beach.png");
    let button = page.tree().add(row, BoxStyle::default()).unwrap();
    page.tree().set_role(button, Role::Button).unwrap();
    page.label(button, "Remove");
    let outline = page.describe();
    assert_eq!(find(&outline, row).name, "beach.png");
    assert_eq!(find(&outline, button).name, "Remove");
}

#[test]
fn places_are_logical_pixels() {
    let mut page = Page::new();
    page.add(Role::Generic, 30.0);
    let group = page.add(Role::Group, 20.0);
    let outline = page.describe();
    let place = find(&outline, group).bounds;
    assert_eq!((place.y, place.width, place.height), (30.0, 200.0, 20.0));
}

fn long_list(page: &mut Page, chosen: &Signal<usize>) -> ElementId {
    let list = page.add(Role::List, 100.0);
    let chosen = chosen.clone();
    let items: Rc<[usize]> = (0..1000).collect();
    let build = move |tree: &mut Tree, row, number: &wadi_ui_core::Derived<usize>| {
        let number = number.get();
        tree.set(row, Property::Height, Length::Px(20.0))?;
        tree.add_label(row, &format!("Row {number}"), TextStyle::default())?;
        let chosen = chosen.map(move |chosen| Setting::Chosen(*chosen == number));
        tree.bind(row, Property::Setting, chosen)
    };
    page.tree()
        .bind_long_list(list, move || Rc::clone(&items), |n| *n, build)
        .unwrap();
    page.tree().set_focusable(list, true).unwrap();
    list
}

/// A reader has to know how long the list is, although most rows do not exist.
#[test]
fn a_long_list_says_how_long_it_is() {
    let mut page = Page::new();
    let chosen = page.runtime.signal(2);
    let list = long_list(&mut page, &chosen);
    page.draw();
    let outline = page.describe();
    let known = find(&outline, list);
    assert_eq!((known.count, known.scrolls), (Some(1000), true));
    assert!(known.children.len() < 20);
    for (number, row) in known.children.iter().enumerate() {
        let row = find(&outline, *row);
        assert_eq!((row.role, row.number), (Role::ListItem, Some(number)));
        assert_eq!(row.name, format!("Row {number}"));
        assert_eq!(row.setting, Some(Setting::Chosen(number == 2)));
    }
    // Nobody uses the list, so the chosen row is not where the keyboard is.
    assert_eq!(outline.focus, page.tree().root());
    page.tree().focus(Some(list)).unwrap();
    let outline = page.describe();
    assert_eq!(find(&outline, outline.focus).name, "Row 2");
    // A row that is not there cannot have it.
    chosen.set(900);
    assert_eq!(page.describe().focus, list);
    page.act(list, Action::Show);
    page.tree().scroll_to(list, 1.0).unwrap();
    page.draw();
    let outline = page.describe();
    let last = find(&outline, list).children.last().unwrap();
    assert_eq!(find(&outline, *last).number, Some(999));
}

#[test]
fn a_field_says_what_it_shows() {
    let mut page = Page::new();
    let text = page.runtime.signal("one two three\n\nfour".to_owned());
    let options = Field {
        many_lines: true,
        placeholder: "Write".into(),
        ..Field::default()
    };
    let field = page.field(&text, options);
    let written = |page: &mut Page| find(&page.describe(), field).written.clone().unwrap();
    page.tree().select(field, 4..7).unwrap();
    let known = written(&mut page);
    assert_eq!(known.text, "one two three\n\nfour");
    assert_eq!(known.lines, [0..13, 14..14, 15..19]);
    assert_eq!((known.selection, known.many_lines), ((4, 7), true));
    assert_eq!(known.placeholder, "Write");
    // With the focus, it knows where the first line wraps.
    page.tree().focus(Some(field)).unwrap();
    let known = written(&mut page);
    let lines: Vec<_> = known.lines.iter().map(|l| &known.text[l.clone()]).collect();
    assert_eq!(lines.concat(), "one two threefour");
    assert!(lines.len() > 3, "{lines:?}");
    page.act(field, Action::Select(14, 2));
    assert_eq!(written(&mut page).selection, (14, 2));
    assert_eq!(page.tree().selection(field).unwrap(), 2..14);
    // Somebody writes over the end of a line, and the next picture is not there yet.
    page.act(field, Action::Select(13, 14));
    page.view.input(Input::Compose(Composition {
        enter: "x".to_owned(),
        ..Composition::default()
    }));
    while let Some(call) = page.view.next_call(true, &mut page.fonts) {
        let answer = call.run();
        page.view.answer(answer);
    }
    let known = find(&page.view.describe(), field).written.clone().unwrap();
    assert_eq!(known.text, "one two threex\nfour");
    assert_eq!(known.lines, [0..14, 15..19]);
    // It can come late, when the text is another one.
    text.set("é".to_owned());
    page.draw();
    page.act(field, Action::Select(1, 5000));
    assert_eq!(written(&mut page).selection, (2, 2));
    page.tree().set_disabled(field, true).unwrap();
    page.act(field, Action::Select(0, 2));
    assert_eq!(written(&mut page).selection, (2, 2));
}

#[test]
fn a_password_stays_a_secret() {
    let mut page = Page::new();
    let text = page.runtime.signal("sécret".to_owned());
    let options = Field {
        is_password: true,
        ..Field::default()
    };
    let field = page.field(&text, options);
    page.tree().focus(Some(field)).unwrap();
    page.tree().select(field, 3..7).unwrap();
    let outline = page.describe();
    assert!(!outline.to_string().contains("cret"));
    let known = find(&outline, field);
    assert_eq!((known.role, known.name.as_str()), (Role::PasswordField, ""));
    let written = known.written.as_ref().unwrap();
    // Each dot has three bytes.
    assert_eq!(
        (written.text.as_str(), written.selection),
        ("••••••", (6, 18))
    );
    page.act(field, Action::Select(0, 6));
    assert_eq!(page.tree().selection(field).unwrap(), 0..3);
}

#[test]
fn a_reader_uses_elements_like_a_keyboard() {
    let mut page = Page::new();
    let around = page.add(Role::Group, 20.0);
    let button = page.tree().add(around, BoxStyle::default()).unwrap();
    page.tree().set_role(button, Role::Button).unwrap();
    let log = Rc::<RefCell<Vec<&str>>>::default();
    let clicks = Rc::clone(&log);
    let click = move || clicks.borrow_mut().push("click");
    page.tree().on_click(button, click).unwrap();
    let sets = Rc::clone(&log);
    let set = move |event: &Event| match event {
        Event::Set(0.5) => {
            sets.borrow_mut().push("set");
            Reply::Stop
        }
        _ => Reply::Pass,
    };
    page.tree().on_event(around, set).unwrap();
    page.draw();
    assert!(find(&page.describe(), button).is_clickable);
    page.act(button, Action::Click);
    page.act(button, Action::Set(0.5));
    page.act(button, Action::Set(f64::NAN));
    assert_eq!(log.take(), ["click", "set"]);
    // Only what is around it can have the focus.
    page.act(button, Action::Focus);
    assert_eq!(page.tree().focused(), None);
    page.tree().set_focusable(around, true).unwrap();
    page.act(button, Action::Focus);
    assert_eq!(page.tree().focused(), Some(around));
    assert_eq!(page.describe().focus, around);
    let states = page.tree().states(around).unwrap();
    page.view.input(Input::Active(true));
    page.act(button, Action::Focus);
    assert!(states.get().ring, "nobody sees where the focus is");
    // Something disabled or removed does nothing.
    page.tree().set_disabled(around, true).unwrap();
    assert!(find(&page.describe(), button).is_disabled);
    page.act(button, Action::Click);
    page.act(button, Action::Set(0.5));
    page.tree().focus(None).unwrap();
    page.act(button, Action::Focus);
    assert_eq!(page.tree().focused(), None);
    page.tree().set_disabled(around, false).unwrap();
    page.tree().remove(button).unwrap();
    let all = [
        Action::Click,
        Action::Focus,
        Action::Show,
        Action::Set(0.5),
        Action::Select(0, 1),
    ];
    for action in all {
        page.act(button, action);
        page.act(around, action);
    }
    assert_eq!(log.take(), ["set"]);
}

#[test]
fn a_reader_scrolls_to_what_it_reads() {
    let mut page = Page::new();
    let list = page.add(Role::List, 40.0);
    page.tree().set_scrollable(list, true).unwrap();
    page.tree()
        .set(list, Property::Direction, Direction::Column)
        .unwrap();
    let rows: Vec<_> = (0..9)
        .map(|n| page.label(list, &format!("Row {n}")))
        .collect();
    page.draw();
    let top = |page: &mut Page| find(&page.describe(), rows[8]).bounds.y;
    assert!(top(&mut page) > 40.0);
    // It can be read, although nobody can use it.
    page.tree().set_disabled(rows[8], true).unwrap();
    page.act(rows[8], Action::Show);
    page.draw();
    assert!(top(&mut page) < 40.0);
}
