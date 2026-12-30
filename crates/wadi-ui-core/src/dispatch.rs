//! From input to the functions of the application.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crate::describe::Action;
use crate::exchange::Trade;
use crate::focus::Handler;
use crate::fonts::Fonts;
use crate::hit;
use crate::input::{
    Attention, Bounds, Button, Cursor, Event, Input, KeyCode, KeyPress, Pointer, Reply,
};
use crate::input::{Modifiers, Request, Scroll};
use crate::pixels::{self, Transform};
use crate::typing::Written;
use crate::{ElementId, TreeError, View};

/// Two presses are a double click if so little time is between them, and so few logical pixels.
const DOUBLE_CLICK: (Duration, f64) = (Duration::from_millis(400), 5.0);

/// What waits, and where the pointer is.
#[derive(Debug, Default)]
pub(crate) struct Dispatch {
    waiting: VecDeque<Input>,
    steps: VecDeque<Step>,
    current: Option<Step>,
    /// Tells the answer of a function from that of an earlier one.
    calls: u64,
    /// In logical pixels.
    pub(crate) position: Option<(f64, f64)>,
    buttons: Vec<Button>,
    /// Whether the element on which the first button went down gets what the pointer does. It
    /// does not if it is disabled, or was in between.
    is_followed: bool,
    modifiers: Modifiers,
    /// Whether the view has the keyboard, and whether that was used last. The tree knows it too,
    /// but it can be replaced.
    is_active: bool,
    by_keyboard: bool,
    /// The last press: the button, when and where, and how many there were in a row.
    last_press: Option<(Button, Duration, (f64, f64))>,
    pub(crate) clicks: u32,
    /// The last element that was clicked, and how many times in a row.
    clicked: Option<(ElementId, u32)>,
}

/// One event on its way from the inside out.
#[derive(Debug)]
struct Step {
    event: Event,
    path: Vec<ElementId>,
    /// The next function: the place of its element in `path`, and its own among those there.
    at: usize,
    function: usize,
    /// The keys that made a click.
    keys: Option<KeyPress>,
}

/// A function of the application that is next. Run it while nothing is borrowed.
#[derive(Debug)]
pub struct Call {
    number: u64,
    function: Function,
}

#[derive(Debug)]
enum Function {
    Handler(Handler, Event),
    Trade(Trade),
}

/// What a function answered, for [`View::answer`].
#[derive(Debug)]
#[must_use]
pub struct Answer {
    number: u64,
    reply: Reply,
    /// What somebody drags or copies.
    given: Option<Request>,
}

impl Call {
    /// Runs the function.
    pub fn run(self) -> Answer {
        let (reply, given) = match self.function {
            Function::Handler(handler, event) => (handler.run(&event), None),
            Function::Trade(trade) => (Reply::Pass, trade.run()),
        };
        Answer {
            number: self.number,
            reply,
            given,
        }
    }
}

/// Input. A backend tells what happened with [`View::input`], and then runs the functions of the
/// application, one after the other:
///
/// ```
/// # use std::cell::RefCell;
/// # use std::time::Duration;
/// # use wadi_ui_core::{Button, Fonts, Input, Runtime, View, Viewport};
/// # let mut fonts = Fonts::without_system();
/// # let view = RefCell::new(View::new(Viewport::new(200, 100, 1.0)?, &Runtime::new()));
/// view.borrow_mut().input(Input::PointerMove { x: 10.0, y: 20.0 });
/// view.borrow_mut().input(Input::ButtonDown(Button::Primary, Duration::ZERO));
/// loop {
///     let Some(call) = view.borrow_mut().next_call(true, &mut fonts) else {
///         break;
///     };
///     let answer = call.run(); // The view is free, so the function can use it.
///     view.borrow_mut().answer(answer);
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
impl View {
    /// Notes that something happened. Movements that follow each other become one.
    pub fn input(&mut self, input: Input) {
        let waiting = &mut self.dispatch.waiting;
        match (waiting.back_mut(), input) {
            (Some(last @ Input::PointerMove { .. }), new @ Input::PointerMove { .. }) => {
                *last = new;
            }
            (Some(Input::Scroll(last)), Input::Scroll(more)) => {
                *last = Scroll {
                    x: last.x + more.x,
                    y: last.y + more.y,
                    steps_x: last.steps_x + more.steps_x,
                    steps_y: last.steps_y + more.steps_y,
                    time: more.time,
                };
            }
            (Some(last @ Input::DragMove { .. }), new @ Input::DragMove { .. }) => {
                *last = new;
            }
            // It was asked for before the rest happened.
            (_, input @ Input::Receive(..)) => waiting.push_front(input),
            (_, input) => waiting.push_back(input),
        }
    }

    /// Whether something waits for [`View::next_call`].
    pub fn has_input(&self) -> bool {
        let Dispatch { steps, current, .. } = &self.dispatch;
        !self.dispatch.waiting.is_empty() || !steps.is_empty() || current.is_some()
    }

    /// Runs the bindings that wait, if a key comes next. A function that ran before can have opened something
    /// to write into, and nobody waits for a frame before they type. Call this before [`View::next_call`],
    /// while nothing is borrowed that a closure of the application could need.
    pub fn catch_up(&mut self) {
        let Dispatch { steps, current, .. } = &self.dispatch;
        let is_key = |input: &Input| {
            matches!(
                input,
                Input::KeyDown(_) | Input::KeyRepeat(_) | Input::Compose(_)
            )
        };
        let is_next = steps.is_empty() && current.is_none();
        if is_next && self.dispatch.waiting.front().is_some_and(is_key) {
            self.tree.update();
        }
    }

    /// The function that is next. `None` means that all input is handled, or that something is needed first,
    /// see [`View::take_requests`].
    ///
    /// If `with_moves` is `false`, a movement that nothing follows stays where it is. The next
    /// one can still take its place, so that only one of them counts for each frame.
    ///
    /// Elements are where the last frame showed them, because that is what somebody clicks on. Fields
    /// change on the way, and need the fonts to find a letter.
    pub fn next_call(&mut self, with_moves: bool, fonts: &mut Fonts) -> Option<Call> {
        self.meet_tree();
        loop {
            if let Some(call) = self.continue_step(fonts) {
                return Some(call);
            }
            if let Some(done) = self.dispatch.current.take()
                && let Some(call) = self.finish(&done)
            {
                return Some(call);
            }
            if let Some(trade) = self.exchanging.next.take() {
                return Some(self.number(Function::Trade(trade)));
            }
            self.check_held();
            self.tree.settle_focus(&[]);
            if let Some(step) = self.dispatch.steps.pop_front() {
                self.dispatch.current = Some(step);
            } else {
                if !self.requests.is_empty() {
                    return None;
                }
                let waiting = &mut self.dispatch.waiting;
                let input = waiting.pop_front()?;
                if !with_moves && waiting.is_empty() && matches!(input, Input::PointerMove { .. }) {
                    waiting.push_back(input);
                    return None;
                }
                self.take(input, fonts);
            }
        }
    }

    /// Takes the answer of the function that ran. If there is none, because it panicked, the next
    /// one gets the event.
    pub fn answer(&mut self, answer: Answer) {
        // If the function made the application handle more input, this is an old one.
        if answer.number != self.dispatch.calls {
            return;
        }
        if answer.reply == Reply::Stop {
            self.dispatch.current = None;
        }
        if let Some(given) = answer.given {
            self.start_drag(given);
        }
    }

    /// Starts afresh with a tree that was in another view until now. An application can swap them.
    pub(crate) fn meet_tree(&mut self) {
        let known = &self.tree.attention.view;
        if known
            .as_ref()
            .is_some_and(|view| Arc::ptr_eq(view, &self.identity))
        {
            return;
        }
        // These are for elements of the last tree.
        self.dispatch.steps.clear();
        self.dispatch.current = None;
        self.dispatch.is_followed = false;
        self.lose_grip();
        self.exchanging.next = None;
        let view = Arc::clone(&self.identity);
        let Dispatch {
            is_active,
            by_keyboard,
            ..
        } = self.dispatch;
        self.tree.attend(|attention| {
            *attention = Attention {
                view: Some(view),
                focused: attention.focused,
                is_active,
                by_keyboard,
                ..Attention::default()
            };
        });
    }

    /// The shape of the pointer where it is now.
    pub fn cursor(&self) -> Cursor {
        let held = self.held();
        let path = if held.is_empty() {
            &self.tree.attention.hovered
        } else {
            &held
        };
        let is_enabled = |id: &ElementId| self.tree.is_enabled(*id);
        let elements = path.iter().filter(|id| is_enabled(id));
        let mut cursors = elements.filter_map(|id| self.tree.elements.get(*id)?.cursor);
        cursors.next().unwrap_or_default()
    }

    /// Where the last layout put an element. It counts from the corner of the window, without the
    /// room for a shadow around it.
    pub fn bounds(&self, element: ElementId) -> Result<Bounds, TreeError> {
        self.tree.parent(element)?;
        let place = self.tree.elements.at(element.index()).place;
        let end = (f64::from(place.width), f64::from(place.height));
        Ok(self.area(element, (0.0, 0.0), end))
    }

    /// Where a part of an element is, given by two corners in physical pixels from the corner of the
    /// element.
    pub(crate) fn area(&self, element: ElementId, start: (f64, f64), end: (f64, f64)) -> Bounds {
        let scale = self.placed_for.scale();
        let logical = |length: f64| (length / scale) as f32;
        let mut corners = [start, (end.0, start.1), (start.0, end.1), end];
        for id in self.tree.ancestors(element) {
            let Some(((left, top), transform)) = self.seat(id) else {
                continue;
            };
            for corner in &mut corners {
                let moved = (corner.0 + left, corner.1 + top);
                *corner = transform.map_or(moved, |transform| transform.apply(moved));
            }
        }
        let ((left, top), (right, bottom)) = pixels::extent(corners);
        Bounds {
            x: logical(left),
            y: logical(top),
            width: logical(right - left),
            height: logical(bottom - top),
        }
    }

    /// Where the last frame drew an element in its parent, in physical pixels that are not rounded.
    /// The transform counts from the parent too.
    fn seat(&self, element: ElementId) -> Option<((f64, f64), Option<Transform>)> {
        let element = self.tree.elements.get(element)?;
        let by = element.shift(self.placed_for.scale());
        let parent = element.parent.and_then(|id| self.tree.elements.get(id));
        let scrolled = f64::from(parent.map_or(0, |parent| parent.scrolled()));
        let place = element.place;
        let [x, y, width, height] = [place.x, place.y, place.width, place.height].map(f64::from);
        let (x, y) = (x + by.0, y + by.1 - scrolled);
        let middle = (x + width / 2.0, y + height / 2.0);
        Some(((x, y), element.transform(middle)))
    }

    /// The same point, seen from the corner of an element. Both are in logical pixels.
    pub(crate) fn point_in(&self, element: ElementId, (x, y): (f64, f64)) -> (f32, f32) {
        let scale = self.placed_for.scale();
        let mut point = (x * scale, y * scale);
        let path: Vec<_> = self.tree.ancestors(element).collect();
        for id in path.into_iter().rev() {
            let Some(((left, top), transform)) = self.seat(id) else {
                continue;
            };
            let inside = transform.map_or(point, |transform| transform.undo(point));
            point = (inside.0 - left, inside.1 - top);
        }
        ((point.0 / scale) as f32, (point.1 / scale) as f32)
    }

    /// Finds the element under the pointer again, because the pointer or the elements moved.
    /// Returns whether it is another one.
    pub(crate) fn hover(&mut self) -> bool {
        let position = self.dispatch.position;
        let mut path = position.map_or_else(Vec::new, |position| self.path_at(position));
        if !self.dispatch.buttons.is_empty() {
            // Nothing else reacts while something is dragged.
            let held = self.held();
            path.retain(|id| held.contains(id));
        }
        let old = self.tree.attention.hovered.clone();
        if path == old {
            return false;
        }
        let new = path.clone();
        self.tree.attend(|attention| attention.hovered = path);
        for id in old.iter().filter(|id| !new.contains(id)) {
            self.tell(Event::Leave, *id);
        }
        for id in new.iter().rev().filter(|id| !old.contains(id)) {
            self.tell(Event::Enter, *id);
        }
        true
    }

    /// The element at a point of the picture, in logical pixels, and those around it.
    pub(crate) fn path_at(&self, (x, y): (f64, f64)) -> Vec<ElementId> {
        let scale = self.placed_for.scale();
        let (left, top) = self.margin.start(scale);
        let point = (x * scale - f64::from(left), y * scale - f64::from(top));
        let hit = hit::test(&self.tree, self.placed_for, point);
        hit.map_or_else(Vec::new, |id| self.tree.ancestors(id).collect())
    }

    /// The element on which the first button went down, and those around it. If it was removed,
    /// the nearest one around it takes its place.
    pub(crate) fn held(&self) -> Vec<ElementId> {
        let held = &self.tree.attention.held;
        match held.iter().find(|id| self.tree.contains(**id)) {
            Some(id) => self.tree.ancestors(*id).collect(),
            None => Vec::new(),
        }
    }

    /// Ends a press on something that is disabled by now.
    fn check_held(&mut self) {
        let held = self.held();
        if held.first().is_some_and(|id| !self.tree.is_enabled(*id)) {
            self.cancel(held);
        }
    }

    /// Tells an element that its press is over, if it knows about one.
    fn cancel(&mut self, held: Vec<ElementId>) {
        if std::mem::take(&mut self.dispatch.is_followed) {
            self.tree.attend(|attention| attention.pressed = None);
            self.send(Event::Cancel, held);
        }
    }

    /// The buttons that are held belong to somebody else now.
    pub(crate) fn end_press(&mut self) {
        self.lose_grip();
        if !std::mem::take(&mut self.dispatch.buttons).is_empty() {
            let held = self.held();
            self.cancel(held);
            self.tree.attention.held.clear();
        }
    }

    /// Finds out whom a new input is for.
    fn take(&mut self, input: Input, fonts: &mut Fonts) {
        match input {
            Input::PointerMove { x, y } => {
                self.dispatch.position = Some((x, y));
                self.pull((x, y));
                self.hover();
                if self.dispatch.buttons.is_empty() || self.dispatch.is_followed {
                    let path = self.pointed();
                    self.send_enabled(Event::Move(NOWHERE), path);
                }
            }
            Input::PointerLeave => {
                self.dispatch.position = None;
                self.end_press();
                self.hover();
            }
            Input::ButtonDown(button, time) => {
                self.count_click(button, time);
                self.press(button);
            }
            Input::ButtonUp(button) => self.release(button),
            Input::Scroll(scroll) => {
                // A list scrolls, also with the pointer over a row that is disabled.
                let path = self.pointed();
                let is_disabled = |id: &ElementId| self.tree.is_disabled(*id) == Ok(true);
                let enabled = path.iter().rposition(is_disabled).map_or(0, |at| at + 1);
                self.send(Event::Scroll(scroll, NOWHERE), path[enabled..].to_vec());
            }
            Input::ScrollEnd(time) => self.tree.lift_fingers(time),
            Input::KeyDown(key) => self.key(key, false),
            Input::KeyRepeat(key) => self.key(key, true),
            Input::KeyUp(key) => {
                let event = Event::KeyUp(KeyPress {
                    key,
                    modifiers: self.dispatch.modifiers,
                    is_repeat: false,
                });
                let path = self.focused();
                self.send_enabled(event, path);
            }
            Input::Modifiers(modifiers) => self.dispatch.modifiers = modifiers,
            Input::Active(is_active) => {
                self.dispatch.modifiers = Modifiers::NONE;
                self.dispatch.is_active = is_active;
                self.tree
                    .attend(|attention| attention.is_active = is_active);
            }
            Input::Compose(what) => {
                if let Some(field) = self.tree.attention.focused {
                    self.write(field, Written::Compose(what), fonts);
                }
            }
            Input::Receive(element, content) => self.receive(element, content, fonts),
            Input::DragMove { x, y, offers } => self.drag_over(Some(((x, y), offers)), fonts),
            Input::DragLeave => self.drag_over(None, fonts),
            Input::Drop => self.drop_here(fonts),
            Input::Act(element, action) => self.act(element, action),
        }
    }

    /// Does what a screen reader asks for. The element can be gone by now.
    fn act(&mut self, element: ElementId, action: Action) {
        if !self.tree.contains(element) || !self.tree.is_enabled(element) {
            return;
        }
        let path: Vec<_> = self.tree.ancestors(element).collect();
        match action {
            Action::Click => self.send_enabled(Event::Click, path),
            Action::Set(number) if number.is_finite() => {
                self.send_enabled(Event::Set(number), path);
            }
            Action::Focus => {
                let known = |id: &ElementId| self.tree.elements.get(*id);
                let can = |id: &&ElementId| known(id).is_some_and(|element| element.focusable);
                let focused = path.iter().find(can).copied();
                if focused.is_some() {
                    self.dispatch.by_keyboard = true;
                    self.tree.attend(|attention| {
                        attention.focused = focused;
                        attention.by_keyboard = true;
                    });
                }
            }
            // These fail only for elements that cannot do it.
            Action::Show => drop(self.tree.scroll_into_view(element)),
            Action::Select(from, to) => drop(self.tree.select_shown(element, from, to)),
            Action::Set(_) => {}
        }
    }

    /// Finds out whether a press is a double click.
    fn count_click(&mut self, button: Button, time: Duration) {
        let (x, y) = self.dispatch.position.unwrap_or_default();
        let is_same = |last: &(Button, Duration, (f64, f64))| {
            let (longest, farthest) = DOUBLE_CLICK;
            let (dx, dy) = (x - last.2.0, y - last.2.1);
            let is_soon = time.checked_sub(last.1).is_some_and(|gap| gap <= longest);
            last.0 == button && is_soon && dx.hypot(dy) <= farthest
        };
        let clicks = match self.dispatch.last_press.as_ref().is_some_and(is_same) {
            true => self.dispatch.clicks.wrapping_add(1),
            false => 1,
        };
        self.dispatch.clicks = clicks;
        self.dispatch.last_press = Some((button, time, (x, y)));
    }

    fn press(&mut self, button: Button) {
        let buttons = &mut self.dispatch.buttons;
        if buttons.contains(&button) {
            return;
        }
        buttons.push(button);
        if buttons.len() == 1 {
            let held = self.tree.attention.hovered.clone();
            let is_enabled = held.first().is_some_and(|id| self.tree.is_enabled(*id));
            self.tree.attention.held = held;
            self.dispatch.is_followed = is_enabled;
        }
        if !self.dispatch.is_followed {
            return;
        }
        let path = self.held();
        self.tree.hold(&path);
        let element = |id: &ElementId| self.tree.elements.get(*id);
        let is_field = |id: &ElementId| element(id).is_some_and(|e| e.writing().is_some());
        let reacts = |id: &&ElementId| !self.tree.handlers(**id).is_empty() || is_field(id);
        let pressed = path.iter().find(reacts).copied();
        // The middle button pastes into a field.
        let writes = button == Button::Middle && path.first().is_some_and(is_field);
        if button == Button::Primary || writes {
            let can_focus = |id: &&ElementId| element(id).is_some_and(|e| e.focusable);
            // Beside of everything, the focus stays where it is.
            let focused = path.iter().find(can_focus).copied();
            self.dispatch.by_keyboard = false;
            self.tree.attend(|attention| {
                attention.by_keyboard = false;
                if !writes {
                    attention.pressed = pressed;
                }
                attention.focused = focused.or(attention.focused);
            });
        }
        if button == Button::Primary {
            self.grip(&path, pressed);
        }
        self.send_enabled(Event::Press(button, NOWHERE), path);
    }

    fn release(&mut self, button: Button) {
        let buttons = &mut self.dispatch.buttons;
        let Some(at) = buttons.iter().position(|held| *held == button) else {
            return; // It went down somewhere else.
        };
        buttons.remove(at);
        let is_last = buttons.is_empty();
        self.lose_grip();
        if self.dispatch.is_followed {
            let held = self.held();
            self.send_enabled(Event::Release(button, NOWHERE), held);
        }
        if button == Button::Primary {
            let pressed = self.tree.attention.pressed;
            self.tree.attend(|attention| attention.pressed = None);
            let is_over = |id: &ElementId| self.tree.attention.hovered.contains(id);
            if let Some(pressed) = pressed.filter(is_over) {
                let path: Vec<_> = self.tree.ancestors(pressed).collect();
                self.send_enabled(Event::Click, path.clone());
                // Presses at one place can still meet two elements, if the first one went away.
                let times = match self.dispatch.clicked {
                    Some((last, times)) if last == pressed && self.dispatch.clicks > 1 => times + 1,
                    _ => 1,
                };
                self.dispatch.clicked = Some((pressed, times));
                if times % 2 == 0 {
                    self.send_enabled(Event::DoubleClick, path);
                }
            }
        }
        if is_last {
            self.tree.attention.held.clear();
            self.hover();
        }
    }

    fn key(&mut self, key: crate::input::Key, is_repeat: bool) {
        let modifiers = self.dispatch.modifiers;
        let is_plain = !modifiers.ctrl && !modifiers.alt && !modifiers.logo;
        if is_plain && key.code != KeyCode::Other {
            self.dispatch.by_keyboard = true;
            self.tree.attend(|attention| attention.by_keyboard = true);
        }
        let press = KeyPress {
            key,
            modifiers,
            is_repeat,
        };
        let path = self.focused();
        self.send_enabled(Event::KeyDown(press), path);
    }

    /// Whom pointer events are for.
    fn pointed(&self) -> Vec<ElementId> {
        if self.dispatch.buttons.is_empty() {
            self.tree.attention.hovered.clone()
        } else {
            self.held()
        }
    }

    /// Whom keys are for.
    fn focused(&self) -> Vec<ElementId> {
        let focused = self.tree.attention.focused;
        self.tree
            .ancestors(focused.unwrap_or(self.tree.root()))
            .collect()
    }

    fn send(&mut self, event: Event, path: Vec<ElementId>) {
        self.dispatch.steps.push_back(Step {
            event,
            path,
            at: 0,
            function: 0,
            keys: None,
        });
    }

    /// Sends an event, unless its element is disabled.
    fn send_enabled(&mut self, event: Event, path: Vec<ElementId>) {
        if path.first().is_some_and(|id| self.tree.is_enabled(*id)) {
            self.send(event, path);
        }
    }

    /// Sends an event to one element and not to its parents.
    fn tell(&mut self, event: Event, element: ElementId) {
        if !self.tree.handlers(element).is_empty() {
            self.send(event, vec![element]);
        }
    }

    /// The next function for the current event.
    fn continue_step(&mut self, fonts: &mut Fonts) -> Option<Call> {
        while let Some(step) = self.dispatch.current.as_mut()
            && let Some(element) = step.path.get(step.at).copied()
        {
            if let Some(handler) = self.tree.handlers(element).get(step.function) {
                step.function += 1;
                let (event, handler) = (step.event, handler.clone());
                let event = self.seen_from(event, element);
                return Some(self.call(handler, event));
            }
            step.at += 1;
            step.function = 0;
            // A field comes after its own functions, and before its parents.
            let event = step.event;
            let event = self.seen_from(event, element);
            if self.edit(element, &event, fonts) {
                self.dispatch.current = None;
            }
        }
        None
    }

    fn call(&mut self, handler: Handler, event: Event) -> Call {
        self.number(Function::Handler(handler, event))
    }

    fn number(&mut self, function: Function) -> Call {
        self.dispatch.calls += 1;
        Call {
            number: self.dispatch.calls,
            function,
        }
    }

    /// Does what the view does itself, after no function stopped the event.
    fn finish(&mut self, done: &Step) -> Option<Call> {
        let press = match (done.event, done.keys) {
            (Event::Scroll(scroll, _), _) => {
                self.tree.scroll(&done.path, scroll);
                return None;
            }
            (Event::KeyDown(press), _) => press,
            (Event::Click, Some(press)) => {
                // Nobody was interested in the click.
                let handler = self.tree.shortcut(&press)?;
                return Some(self.call(handler, Event::KeyDown(press)));
            }
            _ => return None,
        };
        let modifiers = press.modifiers;
        let only_shift = Modifiers {
            shift: false,
            ..modifiers
        } == Modifiers::NONE;
        if press.key.code == KeyCode::Tab && only_shift {
            self.tree.move_focus(modifiers.shift);
            return None;
        }
        if press.is_repeat {
            self.tree.scroll_by_key(&done.path, &press);
            return None;
        }
        let uses = [KeyCode::Enter, KeyCode::Character(' ')].contains(&press.key.code);
        // In a field, Enter is not a click, but it can be a shortcut.
        let has_button =
            self.tree.attention.focused.is_some() && self.tree.field_in_use().is_none();
        if uses && modifiers == Modifiers::NONE && has_button {
            let path = self.focused();
            self.send_enabled(Event::Click, path);
            if let Some(step) = self.dispatch.steps.back_mut() {
                step.keys = Some(press);
            }
            return None;
        }
        if let Some(handler) = self.tree.shortcut(&press) {
            return Some(self.call(handler, done.event));
        }
        let latin = press.key.latin.map(|letter| letter.to_ascii_lowercase());
        let is_done = match (modifiers, press.key.code, latin) {
            (Modifiers::CTRL, KeyCode::Insert, _) | (Modifiers::CTRL, _, Some('c')) => {
                self.ask_to_copy(&done.path)
            }
            (Modifiers::SHIFT, KeyCode::Insert, _) | (Modifiers::CTRL, _, Some('v')) => {
                self.ask_to_paste(&done.path)
            }
            _ => false,
        };
        if !is_done {
            self.tree.scroll_by_key(&done.path, &press);
        }
        None
    }

    /// The event with the position of the pointer in this element.
    fn seen_from(&self, event: Event, element: ElementId) -> Event {
        let pointer = || {
            let (x, y) = self.dispatch.position.unwrap_or_default();
            let (left, top) = (f64::from(self.margin.left), f64::from(self.margin.top));
            let (x, y) = self.point_in(element, (x - left, y - top));
            let place = self.tree.elements.get(element).map(|e| e.place);
            let place = place.unwrap_or_default();
            let logical = |length: f32| (f64::from(length) / self.placed_for.scale()) as f32;
            Pointer {
                x,
                y,
                width: logical(place.width),
                height: logical(place.height),
                modifiers: self.dispatch.modifiers,
            }
        };
        match event {
            Event::Move(_) => Event::Move(pointer()),
            Event::Press(button, _) => Event::Press(button, pointer()),
            Event::Release(button, _) => Event::Release(button, pointer()),
            Event::Scroll(scroll, _) => Event::Scroll(scroll, pointer()),
            other => other,
        }
    }
}

/// Until it is known which element the event goes to.
const NOWHERE: Pointer = Pointer {
    x: 0.0,
    y: 0.0,
    width: 0.0,
    height: 0.0,
    modifiers: Modifiers::NONE,
};

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use super::*;
    use crate::{BoxStyle, Fonts, Length, Runtime, Viewport};

    type Shared = Rc<RefCell<View>>;
    /// Which box got what.
    type Log = Rc<RefCell<Vec<(usize, Event)>>>;

    /// Three boxes, each inside of the one before, that write down what they get.
    fn nested() -> (Shared, [ElementId; 3], Log) {
        let mut view = View::new(Viewport::new(100, 100, 1.0).unwrap(), &Runtime::new());
        let log = Log::default();
        let mut parent = view.tree().root();
        let elements = [0, 1, 2].map(|depth| {
            let style = BoxStyle {
                width: Length::Px(100.0),
                ..BoxStyle::default()
            };
            let tree = view.tree_mut();
            parent = tree.add(parent, style).unwrap();
            let log = Rc::clone(&log);
            let write = move |event: &Event| {
                log.borrow_mut().push((depth, *event));
                Reply::Pass
            };
            tree.on_event(parent, write).unwrap();
            parent
        });
        view.frame(Duration::ZERO, &mut Fonts::without_system());
        (Rc::new(RefCell::new(view)), elements, log)
    }

    fn handle(view: &Shared) {
        loop {
            let Some(call) = view
                .borrow_mut()
                .next_call(true, &mut Fonts::without_system())
            else {
                return;
            };
            let answer = call.run();
            view.borrow_mut().answer(answer);
        }
    }

    fn press(view: &Shared) {
        for input in [
            Input::PointerMove { x: 5.0, y: 5.0 },
            Input::ButtonDown(Button::Primary, Duration::ZERO),
        ] {
            view.borrow_mut().input(input);
        }
        handle(view);
    }

    fn who(log: &Log, is_it: impl Fn(&Event) -> bool) -> Vec<usize> {
        let log = log.take();
        let events = log.iter().filter(|(_, event)| is_it(event));
        events.map(|(who, _)| *who).collect()
    }

    #[test]
    fn an_element_can_go_while_its_event_is_on_the_way() {
        for (gone, press_goes_to) in [(2, vec![2, 1, 0]), (1, vec![2, 0]), (0, vec![2])] {
            let (view, elements, log) = nested();
            let shared = Rc::downgrade(&view);
            let remove = move |event: &Event| {
                if matches!(event, Event::Press(..)) {
                    let view = shared.upgrade().unwrap();
                    view.borrow_mut().tree_mut().remove(elements[gone]).unwrap();
                }
                Reply::Pass
            };
            let mut borrowed = view.borrow_mut();
            borrowed.tree_mut().on_event(elements[2], remove).unwrap();
            drop(borrowed);
            press(&view);
            assert_eq!(who(&log, |e| matches!(e, Event::Press(..))), press_goes_to);
            // What is left gets the rest, before and after the next frame.
            view.borrow_mut()
                .input(Input::PointerMove { x: 6.0, y: 6.0 });
            handle(&view);
            let left: Vec<_> = (0..gone).rev().collect();
            assert_eq!(who(&log, |e| matches!(e, Event::Move(_))), left);
            view.borrow_mut()
                .arrange(Duration::ZERO, &mut Fonts::without_system());
            view.borrow_mut().input(Input::ButtonUp(Button::Primary));
            handle(&view);
            assert_eq!(who(&log, |e| matches!(e, Event::Release(..))), left);
        }
    }

    #[test]
    fn a_function_can_handle_more_input_itself() {
        let (view, elements, log) = nested();
        let shared = Rc::downgrade(&view);
        let click = move || {
            let view = shared.upgrade().unwrap();
            view.borrow_mut()
                .input(Input::ButtonDown(Button::Secondary, Duration::ZERO));
            handle(&view);
        };
        view.borrow_mut()
            .tree_mut()
            .on_click(elements[2], click)
            .unwrap();
        press(&view);
        view.borrow_mut().input(Input::ButtonUp(Button::Primary));
        handle(&view);
        let is_press = |event: &Event| matches!(event, Event::Press(Button::Secondary, _));
        assert_eq!(who(&log, is_press), [2, 1, 0]);
        assert!(!view.borrow().has_input());
    }

    #[test]
    fn movements_are_joined_and_nothing_else_is_lost() {
        let (view, _, log) = nested();
        let mut borrowed = view.borrow_mut();
        for x in 0..1000 {
            borrowed.input(Input::PointerMove {
                x: f64::from(x % 90),
                y: 5.0,
            });
        }
        for button in [Button::Primary, Button::Middle] {
            borrowed.input(Input::ButtonDown(button, Duration::ZERO));
            borrowed.input(Input::ButtonUp(button));
        }
        let scroll = |y| {
            Input::Scroll(Scroll {
                y,
                ..Scroll::default()
            })
        };
        borrowed.input(scroll(1.0));
        borrowed.input(scroll(2.5));
        borrowed.input(Input::PointerMove { x: 7.0, y: 5.0 });
        // The last movement may wait for the next frame.
        let mut calls = 0;
        while let Some(call) = borrowed.next_call(false, &mut Fonts::without_system()) {
            let answer = call.run();
            borrowed.answer(answer);
            calls += 1;
        }
        assert!(borrowed.has_input());
        // Enter, move, 2 presses, 2 releases, a click and a scroll.
        assert_eq!(calls, 3 * 8);
        drop(borrowed);
        let positions = |event: &Event| matches!(event, Event::Press(_, at) if at.x == 9.0);
        assert_eq!(who(&log, positions), [2, 1, 0, 2, 1, 0]);
        handle(&view);
        assert_eq!(
            who(&log, |e| matches!(e, Event::Move(at) if at.x == 7.0)),
            [2, 1, 0]
        );
    }

    #[test]
    fn a_tree_can_move_to_another_view() {
        let (first, elements, log) = nested();
        let (second, _, other) = nested();
        for element in elements {
            let mut view = first.borrow_mut();
            view.tree_mut().set_focusable(element, true).unwrap();
        }
        first
            .borrow_mut()
            .tree_mut()
            .focus(Some(elements[0]))
            .unwrap();
        second.borrow_mut().input(Input::Active(true));
        press(&second);
        // Something for the tree that is there now is still on its way.
        second
            .borrow_mut()
            .input(Input::ButtonDown(Button::Middle, Duration::ZERO));
        drop(
            second
                .borrow_mut()
                .next_call(true, &mut Fonts::without_system()),
        );
        other.take();
        std::mem::swap(
            first.borrow_mut().tree_mut(),
            second.borrow_mut().tree_mut(),
        );
        handle(&second);
        assert_eq!((log.take(), other.take()), (Vec::new(), Vec::new()));
        let states = second.borrow_mut().tree_mut().states(elements[0]).unwrap();
        assert!(states.get().focused);
        let frame = |view: &Shared| {
            view.borrow_mut()
                .arrange(Duration::ZERO, &mut Fonts::without_system());
            handle(view);
        };
        frame(&first);
        frame(&second);
        // This window does not have the keyboard, and the pointer is over the other one.
        let tree = first.borrow();
        assert!(!tree.tree.attention.is_active && tree.tree.attention.hovered.is_empty());
        // The button is still held, but this tree knows nothing of it.
        second.borrow_mut().input(Input::ButtonUp(Button::Primary));
        second.borrow_mut().input(Input::ButtonUp(Button::Middle));
        handle(&second);
        assert_eq!(who(&log, |e| !matches!(e, Event::Enter)), [0_usize; 0]);
        press(&second);
        assert_eq!(who(&log, |e| matches!(e, Event::Press(..))), [2, 1, 0]);
    }

    #[test]
    fn a_late_answer_does_not_count() {
        let (view, _, log) = nested();
        let mut view = view.borrow_mut();
        view.input(Input::PointerMove { x: 5.0, y: 5.0 });
        while let Some(call) = view.next_call(true, &mut Fonts::without_system()) {
            let answer = call.run();
            view.answer(answer);
        }
        log.take();
        view.input(Input::Scroll(Scroll::default()));
        // The first function lets the application handle input, and only then says stop.
        let first = view.next_call(true, &mut Fonts::without_system()).unwrap();
        let second = view.next_call(true, &mut Fonts::without_system()).unwrap();
        let mut late = first.run();
        late.reply = Reply::Stop;
        view.answer(late);
        let answer = second.run();
        view.answer(answer);
        let answer = view
            .next_call(true, &mut Fonts::without_system())
            .unwrap()
            .run();
        view.answer(answer);
        assert_eq!(who(&log, |e| matches!(e, Event::Scroll(..))), [2, 1, 0]);
    }

    /// Such as a popup that asks for a size at its new scale, and waits for the answer.
    #[test]
    fn elements_are_where_the_last_frame_showed_them() {
        let (view, elements, _) = nested();
        let mut view = view.borrow_mut();
        let before = view.bounds(elements[2]).unwrap();
        let point = Input::PointerMove { x: 90.0, y: 90.0 };
        for (width, scale) in [(50, 1.0), (100, 2.0), (300, 1.6)] {
            view.set_viewport(Viewport::new(width, width, scale).unwrap());
            assert_eq!(view.bounds(elements[2]), Ok(before));
            view.input(point.clone());
            assert!(
                view.next_call(true, &mut Fonts::without_system()).is_some(),
                "{width} {scale}"
            );
            view.input(Input::PointerLeave);
            while view.next_call(true, &mut Fonts::without_system()).is_some() {}
        }
        view.frame(Duration::ZERO, &mut Fonts::without_system());
        assert_eq!(view.bounds(elements[2]).unwrap().width, 100.0);
        assert_eq!(view.bounds(elements[2]).unwrap().height, 300.0);
    }
}
