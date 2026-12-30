//! What the pointer, the keyboard, the clipboard and input methods do with a field.

use std::time::Duration;

use crate::exchange::{Content, Kinds};
use crate::field::{Goal, Hit, Part, Writing};
use crate::fonts::Fonts;
use crate::input::{
    Bounds, Button, Clipboard, Composition, Event, KeyCode, KeyPress, Modifiers, Pointer, Request,
    TextInput,
};
use crate::pixels;
use crate::text::Label;
use crate::tree::Element;
use crate::{ElementId, Tree, View};

/// For so long the cursor can be seen, and then for as long not.
const HALF: Duration = Duration::from_millis(500);

/// After so many halves it stays, because every change of it wakes up the computer.
const HALVES: u32 = 10;

/// The blinking of the cursor in the field with the focus.
#[derive(Debug, Default)]
pub(crate) struct Blink {
    /// When somebody wrote last. `None` until the next frame says what time it is, and without a
    /// cursor.
    since: Option<Duration>,
    pub(crate) is_off: bool,
}

impl Tree {
    /// The field with the focus, and whether its window has the keyboard.
    pub(crate) fn field_in_use(&self) -> Option<(ElementId, bool)> {
        let focused = self.attention.focused?;
        self.elements.get(focused)?.writing()?;
        Some((focused, self.attention.is_active))
    }

    /// The field that somebody wrote into has another state now, or another one has the focus.
    pub(crate) fn change_field(&mut self, old: Option<(ElementId, bool)>) {
        let fields = [old, self.field_in_use()].into_iter().flatten();
        for (id, _) in fields.collect::<Vec<_>>() {
            // It can be gone already.
            let _ = self.write(id, |writing, _| writing.stop_composing());
        }
    }

    /// The field that shows where a text would land.
    pub(crate) fn landing(&self) -> Option<ElementId> {
        let field = self.attention.dropping?;
        self.elements.get(field)?.writing()?.landing.map(|_| field)
    }

    /// Whether the cursor of a field can be seen, if it does not blink. There is only one mark at a time.
    pub(crate) fn shows_cursor(&self, id: ElementId) -> bool {
        let writing = self.elements.get(id).and_then(|element| element.writing());
        self.field_in_use() == Some((id, true))
            && self.landing().is_none()
            && writing.is_some_and(Writing::shows_cursor)
    }

    /// Lets the cursor blink. Call it for every frame.
    pub(crate) fn blink(&mut self, now: Duration) {
        let blinks = self
            .field_in_use()
            .is_some_and(|(id, _)| self.shows_cursor(id));
        let mut is_off = false;
        if blinks && !self.bindings.runtime.is_still() {
            let since = *self.blink.since.get_or_insert(now);
            let half = halves(since, now);
            is_off = half < HALVES && half % 2 == 1;
        } else {
            self.blink.since = None;
        }
        self.changed |= is_off != self.blink.is_off;
        self.blink.is_off = is_off;
    }

    /// When the cursor changes the next time.
    pub(crate) fn next_blink(&self, now: Duration) -> Option<Duration> {
        let since = self.blink.since?;
        let half = halves(since, now);
        (half < HALVES).then(|| since.saturating_add(HALF * (half + 1)))
    }

    /// The cursor can be seen for some time from now on.
    pub(crate) fn restart_blink(&mut self) {
        self.blink.since = None;
    }
}

fn halves(since: Duration, now: Duration) -> u32 {
    let halves = now.saturating_sub(since).as_millis() / HALF.as_millis();
    halves.try_into().unwrap_or(u32::MAX)
}

/// Fields and the window system.
impl View {
    /// What elements need from the window system. Ask whenever [`View::next_call`] returns nothing. If
    /// there is something here, do it, and then go on with that function: a paste has to come before the
    /// letters that were typed after it.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// The field that an input method can write into, or `None` if nobody can write now. Ask after each
    /// frame.
    pub fn text_input(&self) -> Option<TextInput> {
        let (id, is_active) = self.tree.field_in_use()?;
        let element = self.tree.elements.get(id).filter(|_| is_active)?;
        let writing = element.writing()?;
        let scale = self.placed_for.scale();
        let (shift, _) = element.label.as_ref()?.glyphs()?.1;
        let border = f64::from(pixels::border(element.style.border, scale));
        let start = |padding| border + f64::from(pixels::scaled(padding, scale));
        let left = start(element.style.padding.left) + f64::from(shift);
        let top = start(element.style.padding.top);
        let (left, top, height) = match writing.marks().cursor {
            Some(Part { x, y }) => (
                left + f64::from(x.0),
                top + f64::from(y.0),
                f64::from(y.1 - y.0),
            ),
            None => (left, top, f64::from(writing.height())),
        };
        let cursor = self.area(id, (left, top), (left, top + height));
        let (x, y) = self.margin.start(scale);
        Some(TextInput {
            field: id,
            session: writing.session,
            is_password: writing.options.is_password,
            surrounding: writing.surrounding(),
            by_method: writing.by_method,
            cursor: Bounds {
                x: cursor.x + (f64::from(x) / scale) as f32,
                y: cursor.y + (f64::from(y) / scale) as f32,
                ..cursor
            },
        })
    }

    /// Changes a field, with everything that is needed to find a letter.
    fn change(
        &mut self,
        id: ElementId,
        fonts: &mut Fonts,
        change: impl FnOnce(&mut Writing, &mut Label, &mut Fonts, f64),
    ) {
        let scale = self.viewport().scale();
        let shaped = fonts.shaped;
        // It is a field, or nobody would be here.
        let _ = self.tree.write(id, |writing, label| {
            writing.by_method = false;
            change(writing, label, fonts, scale);
        });
        self.count_shaped(fonts.shaped - shaped);
        self.tree.restart_blink();
        self.tree.follow_cursor(id);
    }

    fn copy(&mut self, to: Clipboard, id: ElementId) {
        let writing = self.tree.elements.get(id).and_then(|e| e.writing());
        if let Some(text) = writing.and_then(Writing::selected) {
            let text = Content::Text(text.to_owned());
            self.requests.push(Request::Copy(to, text));
        }
    }

    /// Changes a field for something else than a key or a button.
    pub(crate) fn write(&mut self, id: ElementId, what: Written, fonts: &mut Fonts) {
        if self
            .tree
            .elements
            .get(id)
            .is_none_or(|e| e.writing().is_none())
            || !self.tree.is_enabled(id)
        {
            return;
        }
        self.change(id, fonts, |writing, _, _, _| match what {
            Written::Paste(text) => {
                writing.enter(&text);
            }
            Written::Compose(what) => {
                writing.compose(&what);
                writing.by_method = true;
            }
        });
    }

    /// Lets a field do with an event what none of its own functions stopped. Returns whether it was
    /// meant for the field.
    pub(crate) fn edit(&mut self, id: ElementId, event: &Event, fonts: &mut Fonts) -> bool {
        let Some(element) = self.tree.elements.get(id) else {
            return false;
        };
        if element.writing().is_none() {
            return false;
        }
        let scale = self.viewport().scale();
        let has_lines = element.writing().is_some_and(Writing::has_lines);
        let place = |at: &Pointer| in_content(element, (at.x, at.y), scale);
        let (at, hit) = match event {
            Event::KeyDown(press) => return self.press_key(id, press, fonts),
            Event::Press(Button::Primary, at) => {
                let hit = match (self.dispatch.clicks % 3, at.modifiers.shift) {
                    (1, true) => Hit::Extend,
                    (1, false) => Hit::Grab,
                    (2, _) => Hit::Word,
                    (_, _) if has_lines => Hit::Paragraph,
                    _ => {
                        self.change(id, fonts, |writing, _, _, _| writing.select_all());
                        self.copy(Clipboard::Selected, id);
                        return true;
                    }
                };
                (place(at), hit)
            }
            Event::Press(Button::Middle, at) => (place(at), Hit::Place),
            Event::Move(at) if element.writing().is_some_and(Writing::is_pulled) => {
                (place(at), Hit::Pull)
            }
            Event::Release(Button::Primary, at)
                if element.writing().is_some_and(Writing::is_grabbed) =>
            {
                // Nobody dragged the selected text, so it was a click like any other.
                let at = place(at);
                self.change(id, fonts, |writing, label, fonts, scale| {
                    writing.point(label, fonts, scale, at, Hit::Place);
                    writing.let_go();
                });
                return true;
            }
            Event::Release(Button::Primary, _) | Event::Cancel => {
                if self.let_go_of(id) {
                    self.copy(Clipboard::Selected, id);
                }
                return true;
            }
            // The press was everything.
            Event::Click => return true,
            _ => return false,
        };
        let pastes = matches!(event, Event::Press(Button::Middle, _));
        self.change(id, fonts, |writing, label, fonts, scale| {
            writing.point(label, fonts, scale, at, hit);
            if pastes {
                writing.let_go();
            }
        });
        if pastes {
            let from = Clipboard::Selected;
            self.requests.push(Request::Paste(from, id, Kinds::TEXT));
        }
        true
    }

    fn press_key(&mut self, id: ElementId, press: &KeyPress, fonts: &mut Fonts) -> bool {
        let Modifiers {
            shift, ctrl, alt, ..
        } = press.modifiers;
        if alt || press.modifiers.logo {
            return false;
        }
        let latin = press.key.latin.filter(|_| ctrl);
        let latin = latin.map(|letter| letter.to_ascii_lowercase());
        let element = self.tree.elements.get(id);
        let writing = element.and_then(|element| element.writing());
        let has_lines = writing.is_some_and(Writing::has_lines);
        let goal = match (press.key.code, ctrl) {
            (KeyCode::Left, false) => Some(Goal::Left),
            (KeyCode::Right, false) => Some(Goal::Right),
            (KeyCode::Left, true) => Some(Goal::WordLeft),
            (KeyCode::Right, true) => Some(Goal::WordRight),
            (KeyCode::Up, false) if has_lines => Some(Goal::Up),
            (KeyCode::Down, false) if has_lines => Some(Goal::Down),
            (KeyCode::Home, false) => Some(Goal::LineStart),
            (KeyCode::End, false) => Some(Goal::LineEnd),
            (KeyCode::Home, true) => Some(Goal::Start),
            (KeyCode::End, true) => Some(Goal::End),
            _ => None,
        };
        if let Some(goal) = goal {
            self.change(id, fonts, |writing, label, fonts, scale| {
                writing.go(label, fonts, scale, goal, shift);
            });
            if shift {
                self.copy(Clipboard::Selected, id);
            }
            return true;
        }
        let back = press.key.code == KeyCode::Backspace;
        match (press.key.code, latin) {
            (KeyCode::Insert, _) if ctrl && !shift => self.copy(Clipboard::Copied, id),
            (_, Some('c')) if !shift => self.copy(Clipboard::Copied, id),
            (KeyCode::Delete, _) if shift && !ctrl => self.cut(id, fonts),
            (_, Some('x')) if !shift => self.cut(id, fonts),
            (KeyCode::Insert, _) if shift && !ctrl => self.paste(id),
            (_, Some('v')) if !shift => self.paste(id),
            (_, Some('a')) if !shift => {
                self.change(id, fonts, |writing, _, _, _| writing.select_all());
                self.copy(Clipboard::Selected, id);
            }
            (_, Some('z')) => {
                self.change(id, fonts, |writing, _, _, _| writing.undo(shift));
            }
            (_, Some('y')) if !shift => {
                self.change(id, fonts, |writing, _, _, _| writing.undo(true));
            }
            (KeyCode::Backspace | KeyCode::Delete, _) if ctrl => {
                self.change(id, fonts, |writing, label, fonts, scale| {
                    writing.delete_word(label, fonts, scale, back);
                });
            }
            (KeyCode::Backspace | KeyCode::Delete, _) => {
                self.change(id, fonts, |writing, _, _, _| writing.delete(back));
            }
            (KeyCode::Enter, _) if has_lines && !ctrl => {
                self.change(id, fonts, |writing, _, _, _| {
                    writing.enter("\n");
                });
            }
            (KeyCode::Character(letter), _) if !ctrl => {
                self.change(id, fonts, |writing, _, _, _| {
                    writing.enter(letter.encode_utf8(&mut [0; 4]));
                });
            }
            _ => return false,
        }
        true
    }

    fn cut(&mut self, id: ElementId, fonts: &mut Fonts) {
        let count = self.requests.len();
        self.copy(Clipboard::Copied, id);
        // Nothing may be lost that nobody can paste again.
        if self.requests.len() > count {
            self.change(id, fonts, |writing, _, _, _| writing.delete(true));
        }
    }

    /// What is around a field can take what the field does not.
    fn paste(&mut self, id: ElementId) {
        let path: Vec<_> = self.tree.ancestors(id).collect();
        self.ask_to_paste(&path);
    }

    /// Ends what the pointer does with a field.
    pub(crate) fn let_go_of(&mut self, id: ElementId) -> bool {
        let writing = self.tree.elements.get_mut(id).and_then(|e| e.writing_mut());
        writing.is_some_and(|(writing, _)| writing.let_go())
    }

    /// Brings the cursor of a field to a point of the picture, in logical pixels.
    pub(crate) fn point_at(
        &mut self,
        id: ElementId,
        (x, y): (f64, f64),
        hit: Hit,
        fonts: &mut Fonts,
    ) {
        let (left, top) = (f64::from(self.margin.left), f64::from(self.margin.top));
        let at = self.point_in(id, (x - left, y - top));
        let Some(element) = self.tree.elements.get(id) else {
            return;
        };
        let at = in_content(element, at, self.viewport().scale());
        self.change(id, fonts, |writing, label, fonts, scale| {
            writing.point(label, fonts, scale, at, hit);
        });
    }
}

/// The same point from the corner of the content of an element, in physical pixels.
fn in_content(element: &Element, (x, y): (f32, f32), scale: f64) -> (f32, f32) {
    let border = pixels::border(element.style.border, scale) as f32;
    let padding = &element.style.padding;
    let inside = |at: f32, padding: f32| pixels::scaled(at - padding, scale) - border;
    (inside(x, padding.left), inside(y, padding.top))
}

/// A text that does not come from a key.
pub(crate) enum Written {
    Paste(String),
    Compose(Composition),
}
