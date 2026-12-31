use std::os::unix::net::UnixStream;

use accesskit_consumer::{Tree, TreeChangeHandler};
use wadi_ui_core::{BoxStyle, Field, Length, Property, Signal, TextStyle};

use super::random::Random;
use super::*;
use crate::bus::tests::{Server, finish, is_listening, message, read};
use crate::{Headless, Viewport};

struct Ignore;

impl TreeChangeHandler for Ignore {
    fn node_added(&mut self, _: &accesskit_consumer::NodeRef<'_>) {}
    fn node_updated(
        &mut self,
        _: &accesskit_consumer::NodeRef<'_>,
        _: &accesskit_consumer::NodeRef<'_>,
    ) {
    }
    fn focus_moved(
        &mut self,
        _: Option<&accesskit_consumer::NodeRef<'_>>,
        _: Option<&accesskit_consumer::NodeRef<'_>>,
    ) {
    }
    fn node_removed(&mut self, _: &accesskit_consumer::NodeRef<'_>) {}
}

/// The seeds of the random tests. `WADI_UI_SEEDS` asks for more.
fn seeds() -> std::ops::Range<u64> {
    let more = std::env::var("WADI_UI_SEEDS").ok();
    0..more.and_then(|more| more.parse().ok()).unwrap_or(60)
}

/// What readers find: one line for each node, indented by how deep it is.
fn found(tree: &Tree) -> Vec<String> {
    fn go(node: &accesskit_consumer::NodeRef<'_>, depth: usize, all: &mut Vec<String>) {
        let (label, value) = (node.label(), node.value());
        let (role, focus) = (node.role(), node.is_focused());
        let chosen = node.is_selected();
        all.push(format!(
            "{depth} {role:?} {label:?} {value:?} {chosen:?} {focus}"
        ));
        node.children().for_each(|child| go(&child, depth + 1, all));
    }
    let mut all = Vec::new();
    go(&tree.state().root(), 0, &mut all);
    all
}

fn page() -> (App, Headless) {
    let app = App::without_system_fonts();
    let page = Headless::new(&app, Viewport::new(200, 100, 1.0).unwrap());
    (app, page)
}

/// Readers hear about changes only. However many there were, they have to know the same as somebody who comes
/// now.
#[test]
fn changes_add_up_to_what_is_there() {
    for seed in seeds() {
        println!("seed {seed}");
        let mut random = Random(seed);
        let (app, mut page) = page();
        let mut told = Told::default();
        let mut known: Option<Tree> = None;
        let mut elements = vec![page.tree().root()];
        // Those that can hold others.
        let mut boxes = elements.clone();
        let mut texts: Vec<Signal<String>> = Vec::new();
        for _ in 0..40 {
            for _ in 0..random.below(4) {
                let (at, around) = (random.pick(&elements), random.pick(&boxes));
                let tree = page.tree_mut();
                match random.below(9) {
                    0 | 1 => {
                        let new = tree.add(around, BoxStyle::default()).unwrap();
                        elements.push(new);
                        boxes.push(new);
                    }
                    2 => {
                        let text = random.pick(&["", "one", "two"]);
                        let label = tree.add_label(around, text, TextStyle::default());
                        elements.push(label.unwrap());
                    }
                    3 => {
                        let text = app.signal("one two\nthree".to_owned());
                        let options = Field {
                            many_lines: random.below(2) == 0,
                            ..Field::default()
                        };
                        let field = tree.add_field(around, &text, TextStyle::default(), options);
                        elements.push(field.unwrap());
                        texts.push(text);
                    }
                    4 if at != tree.root() => tree.remove(at).unwrap(),
                    5 => {
                        let name = random.pick(&[None, Some("a"), Some("b")]);
                        tree.set_name(at, name).unwrap();
                    }
                    6 if tree.selection(at).is_err() => {
                        let roles = [Role::Generic, Role::Group, Role::List, Role::Button];
                        tree.set_role(at, random.pick(&roles)).unwrap();
                    }
                    7 => {
                        let setting = Setting::Chosen(random.below(2) == 0);
                        tree.set(at, Property::Setting, setting).unwrap();
                        tree.set_focusable(at, random.below(2) == 0).unwrap();
                        let _ = tree.focus(Some(at));
                    }
                    _ => {
                        if let Some(text) = texts.last() {
                            text.update(|text| text.push_str(random.pick(&[" x", "\n", ""])));
                        }
                    }
                }
                elements.retain(|element| tree.contains(*element));
                boxes.retain(|element| tree.contains(*element));
            }
            page.draw().unwrap();
            // Now and then a reader goes and another one comes.
            let asked = told.asked.max(1) + u64::from(random.below(10) == 0);
            let is_new = asked != told.asked;
            let role = accesskit::Role::Window;
            let update = told.update(asked, role, "A window", page.describe());
            match known.as_mut().filter(|_| !is_new) {
                Some(known) => known.update_and_process_changes(update, &mut Ignore),
                None => known = Some(Tree::new(update, true)),
            }
            let now = Told::default().update(1, role, "A window", page.describe());
            let known = found(known.as_ref().unwrap());
            assert_eq!(known, found(&Tree::new(now, true)));
            assert_eq!(known.len(), told.nodes.len());
            assert_eq!(told.ids.len() + 1, told.nodes.len());
            // Nothing happened, so there is nothing to say.
            let again = told.update(asked, role, "A window", page.describe());
            assert_eq!(again.nodes, []);
        }
    }
}

fn request(target: NodeId, action: accesskit::Action, data: Option<ActionData>) -> ActionRequest {
    ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: target,
        data,
    }
}

/// A place in a text can be told and understood, wherever it is.
#[test]
fn every_place_in_a_text_can_be_selected() {
    for seed in seeds() {
        println!("seed {seed}");
        let mut random = Random(seed);
        let (_app, page) = page();
        let field = page.tree().root();
        let parts = [
            "a",
            "b",
            " ",
            "\n",
            "你",
            "e\u{301}",
            "\r\n",
            "🇲🇦",
            "👩\u{200d}🚀",
        ];
        let mut text = String::new();
        for _ in 0..random.pick(&[3, 30, 700]) {
            text.push_str(random.pick(&parts));
        }
        let mut lines = Vec::new();
        for line in text.split('\n') {
            let start = line.as_ptr() as usize - text.as_ptr() as usize;
            lines.push(start..start + line.len());
        }
        let mut stops = vec![0];
        let lengths = |written: &FieldText| -> Vec<u8> {
            let lines = written.lines.iter().enumerate();
            let parts = lines.map(|(at, line)| {
                let next = written.lines.get(at + 1);
                line.start..next.map_or(written.text.len(), |next| next.start)
            });
            parts.flat_map(|part| written.characters(part)).collect()
        };
        let mut written = FieldText {
            text: text.clone(),
            lines,
            selection: (0, 0),
            placeholder: String::new(),
            many_lines: true,
        };
        for length in lengths(&written) {
            stops.push(stops.last().unwrap() + usize::from(length));
        }
        assert_eq!(stops.last(), Some(&text.len()));
        let mut told = Told::default();
        for _ in 0..30 {
            let mut place = || random.pick(&stops);
            written.selection = (place(), place());
            let (runs, selection) = told.runs(field, &written);
            let all: String = runs.iter().filter_map(|(_, run)| run.value()).collect();
            assert_eq!(all, text);
            for (_, run) in &runs {
                assert!(run.character_lengths().len() <= MAX_RUN);
            }
            told.nodes = runs.iter().cloned().collect();
            let data = Some(ActionData::SetTextSelection(selection));
            let request = request(runs[0].0, accesskit::Action::SetTextSelection, data);
            let (from, to) = written.selection;
            let wanted = Some((field, Action::Select(from, to)));
            assert_eq!(told.understand(&request), wanted, "{text:?}");
        }
    }
}

#[test]
fn a_field_is_read_by_letters_words_and_lines() {
    let (app, mut page) = page();
    let text = app.signal("It is  late.\n\nGo".to_owned());
    let options = Field {
        many_lines: true,
        ..Field::default()
    };
    let tree = page.tree_mut();
    let (root, style) = (tree.root(), TextStyle::default());
    let field = tree.add_field(root, &text, style, options).unwrap();
    tree.set_name(field, Some("Text")).unwrap();
    tree.select(field, 3..5).unwrap();
    page.draw().unwrap();
    let mut told = Told::default();
    let update = told.update(1, accesskit::Role::Window, "", page.describe());
    let tree = Tree::new(update, true);
    let root = tree.state().root();
    let field = root.children().next().unwrap();
    assert_eq!(field.role(), accesskit::Role::MultilineTextInput);
    assert_eq!(field.label().unwrap(), "Text");
    let all = field.document_range();
    assert_eq!(all.text(), "It is  late.\n\nGo");
    let selected = field.text_selection().unwrap();
    assert_eq!(selected.text(), "is");
    let mut words = Vec::new();
    let mut from = all.start();
    while !from.is_document_end() {
        let to = from.forward_to_word_start();
        let mut word = from.to_degenerate_range();
        word.set_end(to);
        words.push(word.text());
        from = to;
    }
    assert_eq!(words, ["It ", "is  ", "late.\n", "\n", "Go"]);
}

#[test]
fn roles_and_settings_arrive() {
    let (app, mut page) = page();
    let theme = crate::Theme::default();
    let (on, half) = (app.signal(true), app.signal(0.5));
    let tree = page.tree_mut();
    let root = tree.root();
    let button = theme.button(tree, root, "Save").unwrap();
    tree.on_click(button, || {}).unwrap();
    let switch = theme.switch(tree, root, "Bold", &on).unwrap();
    let slider = theme.slider(tree, root, "Size", &half, 0.0..=2.0).unwrap();
    tree.set_disabled(slider, true).unwrap();
    let list = tree.add(root, BoxStyle::default()).unwrap();
    tree.set_role(list, Role::List).unwrap();
    for number in 0..3 {
        let row = tree.add_label(list, "Row", TextStyle::default()).unwrap();
        tree.set_role(row, Role::ListItem).unwrap();
        let setting = Setting::Chosen(number == 1);
        tree.set(row, Property::Setting, setting).unwrap();
        tree.set(row, Property::Height, Length::Px(10.0)).unwrap();
    }
    tree.set_focusable(list, true).unwrap();
    tree.focus(Some(list)).unwrap();
    page.draw().unwrap();
    let mut told = Told::default();
    let dialog = accesskit::Role::Dialog;
    let tree = Tree::new(told.update(1, dialog, "Question", page.describe()), true);
    let root = tree.state().root();
    assert!(root.is_dialog() && root.is_modal());
    assert_eq!(root.label().unwrap(), "Question");
    let all: Vec<_> = root.children().collect();
    let include = accesskit_consumer::common_filter;
    assert_eq!(all[0].role(), accesskit::Role::Button);
    assert!(all[0].is_clickable(&include) && all[0].is_focusable(&include));
    assert_eq!(all[1].toggled(), Some(Toggled::True));
    let number = |node: &accesskit_consumer::NodeRef<'_>| {
        let ends = (node.min_numeric_value(), node.max_numeric_value());
        (node.numeric_value(), ends, node.numeric_value_step())
    };
    let wanted = (Some(0.5), (Some(0.0), Some(2.0)), Some(0.1));
    assert_eq!(number(&all[2]), wanted);
    assert!(all[2].is_disabled());
    assert_eq!(all[3].role(), accesskit::Role::ListBox);
    let rows: Vec<_> = all[3].children().collect();
    let chosen: Vec<_> = rows.iter().map(|row| row.is_selected()).collect();
    assert_eq!(chosen, [Some(false), Some(true), Some(false)]);
    assert_eq!(rows[2].role(), accesskit::Role::ListBoxOption);
    assert_eq!(rows[2].position_in_set(), Some(2));
    assert_eq!(rows[2].size_of_set_from_container(&include), Some(3));
    assert!(rows[1].is_focused());

    // What they ask for, by the number of the node.
    let id = |element| told.ids[&Part::Element(element)];
    let value = Some(ActionData::NumericValue(0.7));
    for (target, action, data, wanted) in [
        (button, accesskit::Action::Click, None, Some(Action::Click)),
        (switch, accesskit::Action::Focus, None, Some(Action::Focus)),
        (
            list,
            accesskit::Action::ScrollIntoView,
            None,
            Some(Action::Show),
        ),
        (
            slider,
            accesskit::Action::SetValue,
            value,
            Some(Action::Set(0.7)),
        ),
        (slider, accesskit::Action::SetValue, None, None),
        (slider, accesskit::Action::Blur, None, None),
    ] {
        let found = told.understand(&request(id(target), action, data));
        assert_eq!(found, wanted.map(|action| (target, action)));
    }
    for gone in [WINDOW, NodeId(9999)] {
        let click = request(gone, accesskit::Action::Click, None);
        assert_eq!(told.understand(&click), None);
    }
}

#[test]
fn a_surface_without_a_title_has_the_name_of_its_root() {
    let (_app, mut page) = page();
    let tree = page.tree_mut();
    tree.set_name(tree.root(), Some("Panel")).unwrap();
    page.draw().unwrap();
    for (title, name) in [("", "Panel"), ("Notes", "Notes")] {
        let window = accesskit::Role::Window;
        let update = Told::default().update(1, window, title, page.describe());
        let tree = Tree::new(update, true);
        assert_eq!(tree.state().root().label().unwrap(), name);
    }
}

/// The answer of the service: a value of any kind, here yes or no.
fn yes_or_no(value: u32) -> Vec<u8> {
    let mut body = b"\x01b\0\0".to_vec();
    body.extend(value.to_le_bytes());
    body
}

#[test]
fn hears_when_somebody_begins_to_listen() {
    let app = App::without_system_fonts();
    let is_on = Rc::new(Cell::new(false));
    let (ours, theirs) = UnixStream::pair().unwrap();
    ours.set_nonblocking(true).unwrap();
    let status = Status {
        is_on: Rc::clone(&is_on),
    };
    let start = std::time::Instant::now();
    app.talk(ours, status, Duration::ZERO);
    // Far more than it needs, because the computer can be busy.
    assert!(start.elapsed() < Duration::from_secs(5));
    let (sender, receiver) = std::sync::mpsc::channel();
    let greet = move || sender.send(Server::greet(theirs, 4)).unwrap();
    finish(&app, std::thread::spawn(greet));
    let mut server = receiver.recv().unwrap();
    let names: Vec<_> = server.calls.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["Hello", "AddMatch", "AddMatch", "Get"]);
    // The service does not run, so nobody listens.
    server.say(&message(3, Some(ASK), "", b"", true));
    read(&app);
    assert!(!is_on.get());
    for (signal, answer) in [
        ("NameOwnerChanged", 1),
        ("PropertiesChanged", 0),
        ("PropertiesChanged", 1),
    ] {
        server.say(&message(4, None, signal, b"", true));
        read(&app);
        server.listen();
        assert_eq!(server.calls.last().unwrap().1, "Get");
        server.say(&message(2, Some(ASK), "", &yes_or_no(answer), true));
        read(&app);
        assert_eq!(is_on.get(), answer == 1);
    }
    // The service went away.
    server.say(&message(4, None, "NameOwnerChanged", b"", true));
    server.say(&message(3, Some(ASK), "", b"", true));
    read(&app);
    assert!(!is_on.get());
    assert!(is_listening(&app));
}
