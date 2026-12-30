//! Tells screen readers what is in the windows, and does what they ask for.
//!
//! While nobody listens, there is only a connection to D-Bus on which nothing happens. Once the desktop says that
//! somebody does, every window gets an adapter of `accesskit_unix`. That one has a thread, on which it answers
//! the questions of the readers. It gets a copy of what [`View::describe`] says, after each turn of the loop
//! and only what changed. What readers want to do comes back as a message.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use accesskit::{
    ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Node, NodeId,
    Rect, TextPosition, TextSelection, Toggled, TreeId, TreeUpdate,
};
use accesskit_unix::Adapter;
use wadi_ui_core::{Action, Description, ElementId, FieldText, Input, Outline, Role, Setting};
use wadi_ui_wayland::SurfaceId;

use crate::App;
use crate::bus::{ANSWER, ERROR, Message, SIGNAL, Topic, call, connect, without_start};
use crate::messages::Sender;
use crate::window::Shown;

/// What every application has.
#[derive(Default)]
pub(crate) struct Readers {
    /// Whether the desktop says that somebody listens.
    is_on: Rc<Cell<bool>>,
    /// Whether windows have listeners.
    is_telling: Cell<bool>,
    /// Wakes the loop, for the threads of the adapters.
    sender: OnceCell<Sender<Option<Wish>>>,
    wishes: Rc<RefCell<Vec<Wish>>>,
}

/// What a reader wants to do in a window.
struct Wish {
    window: SurfaceId,
    request: ActionRequest,
}

impl App {
    /// Asks the desktop whether somebody listens, and hears when that changes.
    pub(crate) fn expect_readers(&self) {
        if let Some(socket) = connect() {
            let is_on = Rc::clone(&self.events().readers.is_on);
            // The first picture does not wait for this.
            self.talk(socket, Status { is_on }, Duration::ZERO);
        }
    }

    /// Does what readers asked for.
    pub(crate) fn obey_readers(&self) {
        let wishes = self.events().readers.wishes.take();
        for Wish { window, request } in wishes {
            let windows = self.windows();
            let Some(window) = windows.into_iter().find(|known| known.id == window) else {
                continue;
            };
            let listener = window.listener.borrow();
            let told = listener.as_ref().map(|listener| &listener.told);
            let wish = told.and_then(|told| told.understand(&request));
            drop(listener);
            if let Some((element, action)) = wish {
                self.events()
                    .sort(self, window, Input::Act(element, action));
            }
        }
    }

    /// Tells readers what changed since the last turn.
    pub(crate) fn tell_readers(&self) {
        let readers = &self.events().readers;
        if !readers.is_on.get() {
            if readers.is_telling.replace(false) {
                for window in self.windows() {
                    window.listener.take();
                }
            }
            return;
        }
        let Some(sender) = self.reader_sender() else {
            return;
        };
        readers.is_telling.set(true);
        let mut windows = self.windows();
        // A tooltip says nothing that the element below it does not say.
        windows.retain(|window| window.popup.is_none() || window.takes_input());
        let heard = self.heard_window().map(|window| window.id);
        // No two windows have the keyboard, not even for a moment.
        windows.sort_by_key(|window| Some(window.id) == heard);
        for window in windows {
            let mut listener = window.listener.borrow_mut();
            let listener = listener.get_or_insert_with(|| Listener::new(window.id, sender));
            listener.tell(&window, Some(window.id) == heard);
        }
    }

    fn reader_sender(&self) -> Option<&Sender<Option<Wish>>> {
        let readers = &self.events().readers;
        if readers.sender.get().is_none() {
            let wishes = Rc::clone(&readers.wishes);
            let keep = move |wish| wishes.borrow_mut().extend(wish);
            // It only fails if the system has no more files.
            let _ = readers.sender.set(self.receive(keep).ok()?);
        }
        readers.sender.get()
    }
}

/// The adapter of a window.
pub(crate) struct Listener {
    adapter: Adapter,
    /// How often somebody asked for everything.
    asked: Arc<AtomicU64>,
    told: Told,
    has_keyboard: bool,
}

/// The adapter calls this on its thread, when somebody begins or ends to listen.
struct Ask {
    asked: Arc<AtomicU64>,
    sender: Sender<Option<Wish>>,
}

impl ActivationHandler for Ask {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        // The elements are on another thread, so that one tells everything in its next turn.
        self.asked.fetch_add(1, Ordering::Relaxed);
        let _ = self.sender.send(None);
        None
    }
}

impl DeactivationHandler for Ask {
    fn deactivate_accessibility(&mut self) {}
}

struct Obey {
    window: SurfaceId,
    sender: Sender<Option<Wish>>,
}

impl ActionHandler for Obey {
    fn do_action(&mut self, request: ActionRequest) {
        let window = self.window;
        let _ = self.sender.send(Some(Wish { window, request }));
    }
}

impl Listener {
    fn new(window: SurfaceId, sender: &Sender<Option<Wish>>) -> Self {
        let asked = Arc::default();
        let ask = || Ask {
            asked: Arc::clone(&asked),
            sender: sender.clone(),
        };
        let obey = Obey {
            window,
            sender: sender.clone(),
        };
        Self {
            adapter: Adapter::new(ask(), obey, ask()),
            told: Told::default(),
            has_keyboard: false,
            asked,
        }
    }

    fn tell(&mut self, window: &Shown, has_keyboard: bool) {
        if self.has_keyboard != has_keyboard {
            self.has_keyboard = has_keyboard;
            self.adapter.update_window_focus_state(has_keyboard);
        }
        // Whoever uses the elements now made the loop turn, and will be back.
        let Ok(view) = window.view.try_borrow() else {
            return;
        };
        let (asked, told) = (&self.asked, &mut self.told);
        // This runs only while somebody listens. Nobody can ask for everything meanwhile, because the adapter
        // is locked.
        self.adapter.update_if_active(|| {
            let kind = match window.owner {
                Some(_) => accesskit::Role::Dialog,
                None => accesskit::Role::Window,
            };
            let title = window.title.get();
            told.update(asked.load(Ordering::Relaxed), kind, &title, view.describe())
        });
    }
}

/// What a node is for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Element(ElementId),
    /// A piece of the text in a field.
    Run(ElementId, usize),
}

/// The window itself.
const WINDOW: NodeId = NodeId(0);

/// Indices of characters in a piece of a text have to fit into a byte.
const MAX_RUN: usize = 200;

/// What readers know about a window.
#[derive(Default)]
struct Told {
    asked: u64,
    /// The last number of a node. None is used twice.
    last: u64,
    ids: HashMap<Part, NodeId>,
    nodes: HashMap<NodeId, Node>,
}

impl Told {
    /// Compares what is there with what readers know, and returns the difference. If somebody asked since the
    /// last time, this is everything.
    fn update(
        &mut self,
        asked: u64,
        kind: accesskit::Role,
        title: &str,
        outline: Outline,
    ) -> TreeUpdate {
        let is_new = std::mem::replace(&mut self.asked, asked) != asked;
        let mut old = std::mem::take(&mut self.nodes);
        if is_new {
            old.clear();
            self.ids.clear();
        }
        let root = outline.elements.first().map(|root| root.element);
        // A root that only holds the others is the window. A menu is something in it.
        let is_plain = |root: &Description| root.role == Role::Generic && !root.is_focusable;
        let is_window = outline.elements.first().is_none_or(is_plain);
        let mut window = Node::new(kind);
        // A panel has no title, but its root can have a name.
        let name = outline.elements.first().map(|root| root.name.as_str());
        window.set_label(match title {
            "" => name.unwrap_or_default(),
            title => title,
        });
        if kind == accesskit::Role::Dialog {
            window.set_modal();
        }
        let mut all = Vec::with_capacity(outline.elements.len() + 1);
        for (at, one) in outline.elements.iter().enumerate() {
            let children = one
                .children
                .iter()
                .map(|child| self.id(Part::Element(*child)));
            let children: Vec<_> = children.collect();
            if at == 0 {
                window.set_bounds(rect(one));
                if is_window {
                    window.set_children(children);
                    continue;
                }
                window.set_children([self.id(Part::Element(one.element))]);
            }
            let mut node = node(one, &outline);
            node.set_children(children);
            if let Some(written) = &one.written {
                let (runs, selection) = self.runs(one.element, written);
                node.set_children(runs.iter().map(|(id, _)| *id).collect::<Vec<_>>());
                node.set_text_selection(selection);
                all.extend(runs);
            }
            all.push((self.id(Part::Element(one.element)), node));
        }
        all.push((WINDOW, window));
        let focus = match is_window && Some(outline.focus) == root {
            true => WINDOW,
            false => self.id(Part::Element(outline.focus)),
        };
        self.nodes = all.iter().cloned().collect();
        self.ids.retain(|_, id| self.nodes.contains_key(id));
        all.retain(|(id, node)| old.get(id) != Some(node));
        TreeUpdate {
            nodes: all,
            tree: is_new.then(|| accesskit::Tree {
                root: WINDOW,
                toolkit_name: Some("wadi-ui".to_owned()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    fn id(&mut self, part: Part) -> NodeId {
        *self.ids.entry(part).or_insert_with(|| {
            self.last += 1;
            NodeId(self.last)
        })
    }

    /// The text of a field in pieces, and what is selected in it.
    fn runs(
        &mut self,
        field: ElementId,
        written: &FieldText,
    ) -> (Vec<(NodeId, Node)>, TextSelection) {
        let mut runs: Vec<(NodeId, Node)> = Vec::new();
        let first = self.id(Part::Run(field, 0));
        let nowhere = TextPosition {
            node: first,
            character_index: 0,
        };
        let (from, to) = written.selection;
        let mut places = (nowhere, nowhere);
        let mut is_in_word = false;
        for (at, line) in written.lines.iter().enumerate() {
            // The end of a line belongs to it.
            let next = written.lines.get(at + 1);
            let end = next.map_or(written.text.len(), |next| next.start);
            let mut lengths = written.characters(line.start..end).peekable();
            let mut start = line.start;
            let mut before: Option<usize> = None;
            loop {
                let id = self.id(Part::Run(field, runs.len()));
                let mut node = Node::new(accesskit::Role::TextRun);
                let (mut all, mut words) = (Vec::new(), Vec::new());
                let mut stop = start;
                while let Some(length) = lengths.next_if(|_| all.len() < MAX_RUN) {
                    let place = TextPosition {
                        node: id,
                        character_index: all.len(),
                    };
                    for (wanted, found) in [(from, &mut places.0), (to, &mut places.1)] {
                        if wanted >= stop {
                            *found = place;
                        }
                    }
                    let character = &written.text[stop..stop + usize::from(length)];
                    let is_space = character.chars().all(char::is_whitespace);
                    if !is_space && !is_in_word {
                        words.push(all.len() as u8);
                    }
                    is_in_word = !is_space;
                    all.push(length);
                    stop += usize::from(length);
                }
                let is_last = lengths.peek().is_none();
                let end = TextPosition {
                    node: id,
                    character_index: all.len(),
                };
                // Behind the last character is a place too, but not behind the end of a line.
                if is_last && !written.text[start..stop].ends_with('\n') {
                    for (wanted, found) in [(from, &mut places.0), (to, &mut places.1)] {
                        if wanted >= stop {
                            *found = end;
                        }
                    }
                }
                node.set_value(&written.text[start..stop]);
                node.set_character_lengths(all);
                node.set_word_starts(words);
                if let Some(before) = before {
                    let (other, previous) = &mut runs[before];
                    previous.set_next_on_line(id);
                    node.set_previous_on_line(*other);
                }
                before = Some(runs.len());
                runs.push((id, node));
                start = stop;
                if is_last {
                    break;
                }
            }
        }
        let (anchor, focus) = places;
        (runs, TextSelection { anchor, focus })
    }

    /// What a request means for the elements. Nothing if they are gone, or if they cannot do this.
    fn understand(&self, request: &ActionRequest) -> Option<(ElementId, Action)> {
        let part = |node: NodeId| {
            let mut all = self.ids.iter();
            all.find(|(_, id)| **id == node).map(|(part, _)| *part)
        };
        let element = match part(request.target_node)? {
            Part::Element(element) | Part::Run(element, _) => element,
        };
        // Where a place is in the whole text.
        let place = |place: TextPosition| {
            let Part::Run(field, at) = part(place.node)? else {
                return None;
            };
            let run = |at| self.nodes.get(self.ids.get(&Part::Run(field, at))?);
            let before = (0..at).filter_map(run).filter_map(Node::value);
            let lengths = run(at)?.character_lengths().iter();
            let inside = lengths
                .take(place.character_index)
                .map(|one| usize::from(*one));
            let before: usize = before.map(str::len).sum();
            (field == element).then(|| before + inside.sum::<usize>())
        };
        let action = match (request.action, &request.data) {
            (accesskit::Action::Click, _) => Action::Click,
            (accesskit::Action::Focus, _) => Action::Focus,
            (accesskit::Action::ScrollIntoView | accesskit::Action::ScrollToPoint, _) => {
                Action::Show
            }
            (accesskit::Action::SetValue, Some(ActionData::NumericValue(value))) => {
                Action::Set(*value)
            }
            (accesskit::Action::SetTextSelection, Some(ActionData::SetTextSelection(part))) => {
                Action::Select(place(part.anchor)?, place(part.focus)?)
            }
            _ => return None,
        };
        Some((element, action))
    }
}

fn rect(one: &Description) -> Rect {
    let [x, y, width, height] = [
        one.bounds.x,
        one.bounds.y,
        one.bounds.width,
        one.bounds.height,
    ]
    .map(f64::from);
    Rect::new(x, y, x + width, y + height)
}

/// Everything about an element but what is in it.
fn node(one: &Description, outline: &Outline) -> Node {
    use accesskit::Role as Theirs;
    let is_choice = |one: &Description| matches!(one.setting, Some(Setting::Chosen(_)));
    let has_choices = |list: &Description| {
        let first = list.children.first();
        let mut all = outline.elements.iter();
        first.is_some_and(|row| all.any(|one| one.element == *row && is_choice(one)))
    };
    let role = match one.role {
        Role::Label => Theirs::Label,
        Role::Image => Theirs::Image,
        Role::Button => Theirs::Button,
        Role::Switch => Theirs::Switch,
        Role::Slider => Theirs::Slider,
        Role::List if has_choices(one) => Theirs::ListBox,
        Role::List => Theirs::List,
        Role::ListItem if is_choice(one) => Theirs::ListBoxOption,
        Role::ListItem => Theirs::ListItem,
        Role::Menu => Theirs::Menu,
        Role::MenuItem => Theirs::MenuItem,
        Role::Tooltip => Theirs::Tooltip,
        Role::PasswordField => Theirs::PasswordInput,
        Role::TextField => match one.written.as_ref().is_some_and(|text| text.many_lines) {
            true => Theirs::MultilineTextInput,
            false => Theirs::TextInput,
        },
        // Also one that somebody can use, but that does not say what it is.
        _ => Theirs::Group,
    };
    let mut node = Node::new(role);
    if !one.name.is_empty() {
        // The name of a label is its text.
        match role {
            Theirs::Label => node.set_value(one.name.as_str()),
            _ => node.set_label(one.name.as_str()),
        }
    }
    node.set_bounds(rect(one));
    if one.is_disabled {
        node.set_disabled();
    }
    if one.is_focusable {
        node.add_action(accesskit::Action::Focus);
    }
    if one.is_clickable {
        node.add_action(accesskit::Action::Click);
    }
    if one.scrolls {
        node.set_clips_children();
    }
    if let Some(number) = one.number {
        node.set_position_in_set(number);
    }
    if matches!(one.role, Role::List | Role::Menu) {
        node.set_size_of_set(one.count.unwrap_or(one.children.len()));
    }
    match one.setting {
        Some(Setting::On(is_on)) => node.set_toggled(Toggled::from(is_on)),
        Some(Setting::Chosen(is_chosen)) => node.set_selected(is_chosen),
        Some(Setting::Open(is_open)) => node.set_expanded(is_open),
        Some(Setting::Number {
            now,
            min,
            max,
            step,
        }) => {
            node.set_numeric_value(now);
            node.set_min_numeric_value(min);
            node.set_max_numeric_value(max);
            node.set_numeric_value_step(step);
            node.add_action(accesskit::Action::SetValue);
        }
        _ => {}
    }
    if let Some(written) = &one.written
        && !written.placeholder.is_empty()
    {
        node.set_placeholder(written.placeholder.as_str());
    }
    node
}

const BUS: &str = "org.a11y.Bus";
const STATUS: &str = "org.a11y.Status";
const ASK: u32 = 10;

/// The conversation about whether somebody listens.
struct Status {
    is_on: Rc<Cell<bool>>,
}

impl Topic for Status {
    fn rules(&self) -> Vec<String> {
        vec![
            format!(
                "type='signal',sender='{BUS}',interface='org.freedesktop.DBus.Properties',\
                 member='PropertiesChanged',arg0='{STATUS}'"
            ),
            format!(
                "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{BUS}'"
            ),
        ]
    }

    /// If the service does not run, nobody listens. So this does not start it.
    fn questions(&self) -> Vec<u8> {
        let service = (BUS, "/org/a11y/bus", "org.freedesktop.DBus.Properties");
        without_start(call(ASK, service, "Get", &[STATUS, "IsEnabled"]))
    }

    /// Nobody waits for the answer.
    fn is_answered(&self) -> bool {
        true
    }

    fn hear(&mut self, message: &Message<'_>) -> Option<Vec<u8>> {
        let is_ours = message.answers == Some(ASK);
        match message.kind {
            ANSWER if is_ours => {
                let mut body = message.body;
                self.is_on.set(body.number_inside()? != 0);
            }
            ERROR if is_ours => self.is_on.set(false),
            SIGNAL
                if matches!(
                    message.member,
                    Some("PropertiesChanged" | "NameOwnerChanged")
                ) =>
            {
                return Some(self.questions());
            }
            _ => {}
        }
        Some(Vec::new())
    }
}

#[cfg(test)]
#[path = "../../../tests/support/random.rs"]
mod random;

#[cfg(test)]
#[path = "readers_tests.rs"]
mod tests;
