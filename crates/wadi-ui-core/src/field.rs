//! Fields: a text that somebody can change, on one line or on many.
//!
//! The text, the cursor and what can be undone are in [`Editor`]. The shaped text answers where a
//! letter is, and which one is to the left of another. An element with a field is also a label, whose
//! text is what the field shows: with dots for a password, and with the text that an input method
//! has not finished.

use std::ops::Range;
use std::panic::Location;
use std::rc::Rc;
use std::sync::Arc;

use parley::{Affinity, BaseDirection};
use taffy::AvailableSpace;

use crate::binding::{Binding, Failure, Run};
use crate::edit::{self, Editor};
use crate::fonts::Fonts;
use crate::input::{Composition, Cursor};
use crate::paragraphs::{Paragraphs, ReadyLine, Spot};
use crate::property::Affects;
use crate::state::Watch;
use crate::text::Label;
use crate::tree::{Element, Extras};
use crate::{Color, ElementId, FieldText, Role, Signal, TextStyle, Tree, TreeError, pixels};

/// What a password shows for each character.
const DOT: &str = "•";

/// How wide the cursor is, in logical pixels.
const CURSOR: f32 = 1.0;

/// The width that a field would like to have, as so many times the size of its font. This is room for
/// about 20 letters.
const NATURAL: f32 = 10.0;

/// The most bytes that an input method can show before they are entered. It is what fits into one
/// message.
const MAX_COMPOSED: usize = 4000;

/// How often the same step can go on inside of what a reader sees as one character.
const MAX_INSIDE: usize = 64;

/// What somebody can write into a field, and how it looks. See [`Tree::add_field`].
#[derive(Clone, Debug)]
pub struct Field {
    /// What an empty field shows.
    pub placeholder: Arc<str>,
    /// The colour of that.
    pub placeholder_color: Color,
    /// What is behind the selected text.
    pub selection_color: Color,
    /// Lets somebody write many lines, and Enter begins a new one. Long lines wrap. The field is as high as
    /// its text, so put it into an element that scrolls, see [`Tree::set_scrollable`]. A password has
    /// one line in every case.
    pub many_lines: bool,
    /// The most characters that somebody can enter, as a reader counts them. The application can set
    /// more. Without this, the limit is [`MAX_ENTERED`](crate::MAX_ENTERED).
    pub max_length: Option<usize>,
    /// Which letters somebody can enter. The others are left out. It is not a closure, because the
    /// field is in use while it runs.
    pub accepts: Option<fn(char) -> bool>,
    /// Shows a dot for each character. Such a text can be pasted, but not copied, and nothing of it can be
    /// undone. No other program learns it from here, also no input method.
    pub is_password: bool,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            placeholder: Arc::default(),
            placeholder_color: Color::rgb(140, 142, 148),
            selection_color: Color::rgba(38, 110, 230, 80),
            many_lines: false,
            max_length: None,
            accepts: None,
            is_password: false,
        }
    }
}

impl Field {
    fn has_lines(&self) -> bool {
        self.many_lines && !self.is_password
    }
}

/// Where a key brings the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Goal {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    LineStart,
    LineEnd,
    Start,
    End,
}

/// Where a click brings the cursor, by how many there were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hit {
    /// Between two characters.
    Place,
    /// The same, unless selected text is there. It can be dragged.
    Grab,
    /// Only a mark is there, for a text that somebody could drop.
    Land,
    /// The selection goes to there.
    Extend,
    /// The word is selected.
    Word,
    /// Everything between two ends of lines is selected.
    Paragraph,
    /// The pointer pulls the end of the selection.
    Pull,
}

/// What the pointer selects as a whole, by how many clicks there were.
#[derive(Clone, Copy, Debug)]
enum Unit {
    Letter,
    Word,
    Paragraph,
}

/// What an input method has not finished.
struct Composing {
    text: String,
    /// The part of it that is in use. `None` hides the cursor.
    cursor: Option<Range<usize>>,
}

/// A part of the text, in physical pixels from its corner.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Part {
    pub(crate) x: (f32, f32),
    pub(crate) y: (f32, f32),
}

#[derive(Default)]
pub(crate) struct Marks {
    pub(crate) selected: Vec<Part>,
    pub(crate) composed: Vec<Part>,
    pub(crate) cursor: Option<Part>,
}

/// A field that is in use.
pub(crate) struct Writing {
    pub(crate) options: Field,
    value: Signal<String>,
    editor: Editor,
    composing: Option<Composing>,
    /// Another number after each time that an input method has to start again.
    pub(crate) session: u64,
    /// Whether an input method made the last change.
    pub(crate) by_method: bool,
    paragraphs: Paragraphs,
    /// What there is to draw, if there can be many lines.
    lines: Vec<ReadyLine>,
    /// How long lines can be, if there are many.
    room: f32,
    /// The room for which the glyphs were made.
    placed_for: f32,
    /// Where the cursor would like to be from the left, on its way over shorter lines, and where it is now.
    column: Option<(f32, Spot)>,
    /// The height of a line in the font of the style, and where letters stand. Letters from other
    /// fonts would change both, and the field would jump.
    metrics: Option<(f32, f32)>,
    placeholder: Option<Label>,
    /// Physical pixels between the start of the content and the line. Below 0 if the start is hidden.
    offset: f32,
    /// What the pointer began to select, in bytes.
    pulled: Option<(Unit, Range<usize>)>,
    /// The button went down on the selected text.
    is_grabbed: bool,
    /// Where a text would be if somebody dropped it now.
    pub(crate) landing: Option<Spot>,
    marks: Marks,
}

impl std::fmt::Debug for Writing {
    /// Without the text, which can be a password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writing")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl Writing {
    fn new(value: &Signal<String>, options: Field) -> Self {
        let mut editor = Editor::default();
        editor.set(value.get());
        Self {
            options,
            value: value.clone(),
            editor,
            composing: None,
            session: 0,
            by_method: false,
            paragraphs: Paragraphs::default(),
            lines: Vec::new(),
            room: f32::MAX,
            placed_for: f32::MAX,
            column: None,
            metrics: None,
            placeholder: None,
            offset: 0.0,
            pulled: None,
            is_grabbed: false,
            landing: None,
            marks: Marks::default(),
        }
    }

    /// Forgets everything that came out of shaping.
    pub(crate) fn forget(&mut self) {
        self.paragraphs = Paragraphs::default();
        self.metrics = None;
        self.placeholder = None;
    }

    /// The text of the application counts, if it is another one.
    pub(crate) fn follow(&mut self) {
        let is_other = |text: &String| *text != self.editor.text();
        if let Some(text) = self.value.with(|text| is_other(text).then(|| text.clone())) {
            self.editor.set(text);
            self.by_method = false;
            self.stop_composing();
        }
    }

    /// Drops what an input method has not finished. It has to know, or it goes on.
    pub(crate) fn stop_composing(&mut self) {
        if self.composing.take().is_some() {
            self.session += 1;
        }
    }

    /// Finds out what the field shows. Returns whether that is something else now.
    fn show(&mut self, label: &mut Label) -> bool {
        let (before, after) = self.editor.text().split_at(self.editor.cursor());
        let composed = self.composing.as_ref().map_or("", |c| &c.text);
        let shown = match self.options.is_password {
            true => DOT.repeat([before, composed, after].map(edit::count).iter().sum()),
            false => {
                let whole = [before, composed, after].concat();
                edit::aligned(&whole, self.options.has_lines())
            }
        };
        let is_other = *label.text != *shown;
        if is_other {
            label.text = shown.into();
            label.forget();
            self.paragraphs.expect_change();
            self.pulled = None;
            self.is_grabbed = false;
            self.landing = None;
            self.column = None;
        }
        is_other
    }

    /// Where a place in the text is in what the field shows. Not for places behind something that is
    /// not finished.
    fn to_shown(&self, at: usize) -> usize {
        match self.options.is_password {
            true => edit::count(&self.editor.text()[..at]) * DOT.len(),
            false => at,
        }
    }

    fn to_text(&self, shown: usize) -> usize {
        let text = self.editor.text();
        match self.options.is_password {
            true => edit::end_of(text, shown / DOT.len()),
            false => shown.min(text.len()),
        }
    }

    /// Where the cursor is in what the field shows.
    fn spot(&self) -> Spot {
        Spot {
            at: self.to_shown(self.editor.cursor()),
            affinity: self.editor.affinity(),
        }
    }

    /// What a screen reader reads, of the text that the field shows.
    fn describe(&self, shown: &str) -> FieldText {
        let mut lines = self.paragraphs.line_ranges(shown);
        if lines.is_empty() {
            let mut start = 0;
            for line in shown.split('\n') {
                lines.push(start..start + line.len());
                start += line.len() + 1;
            }
        }
        let place = |at| edit::settle(shown, self.to_shown(at));
        FieldText {
            text: shown.to_owned(),
            lines,
            selection: (place(self.editor.anchor()), place(self.editor.cursor())),
            placeholder: self.options.placeholder.to_string(),
            many_lines: self.options.has_lines(),
        }
    }

    /// Finds out where the letters are.
    fn shape(&mut self, label: &Label, fonts: &mut Fonts, scale: f64) {
        let room = self.options.has_lines().then_some(self.room);
        let (line, _) = self.metrics(&label.style, fonts, scale);
        self.paragraphs.update(label, room, line, fonts, scale);
    }

    /// Moves the cursor, or only one end of the selection.
    pub(crate) fn go(
        &mut self,
        label: &mut Label,
        fonts: &mut Fonts,
        scale: f64,
        goal: Goal,
        extend: bool,
    ) {
        self.stop_composing();
        self.show(label);
        let goal = match goal {
            // Where words are is a secret too.
            Goal::WordLeft if self.options.is_password => Goal::Start,
            Goal::WordRight if self.options.is_password => Goal::End,
            other => other,
        };
        let column = self.column.take();
        let to = match goal {
            Goal::Start => Spot::before(0),
            Goal::End => Spot::after(usize::MAX),
            _ => {
                self.shape(label, fonts, scale);
                match goal {
                    Goal::Up | Goal::Down => self.on_next_line(goal == Goal::Down, column),
                    Goal::LineStart => self.paragraphs.end_of_line(self.spot(), false),
                    Goal::LineEnd => self.paragraphs.end_of_line(self.spot(), true),
                    _ => self.beside(goal, extend),
                }
            }
        };
        let at = self.to_text(to.at);
        let anchor = if extend { self.editor.anchor() } else { at };
        self.editor.select(anchor, at, to.affinity);
    }

    fn on_next_line(&mut self, is_down: bool, column: Option<(f32, Spot)>) -> Spot {
        let from = self.spot();
        let column = column.filter(|(_, at)| *at == from);
        let x = column.map_or_else(|| self.paragraphs.cursor(from).x.0, |(x, _)| x);
        let next = self.paragraphs.on_next_line(from, is_down, x);
        if let Some(to) = next {
            self.column = Some((x, to));
        }
        next.unwrap_or(match is_down {
            true => Spot::after(usize::MAX),
            false => Spot::before(0),
        })
    }

    /// The place to the left or to the right of the cursor.
    fn beside(&self, goal: Goal, extend: bool) -> Spot {
        let mut spot = self.spot();
        let part = self.editor.selection();
        let is_step = matches!(goal, Goal::Left | Goal::Right);
        if is_step && !extend && !part.is_empty() {
            // Only the selection ends, at this side.
            let ends = [
                Spot::before(self.to_shown(part.start)),
                Spot::after(self.to_shown(part.end)),
            ];
            let [start, end] = ends.map(|end| self.paragraphs.cursor(end));
            let goes_on = match start.y == end.y {
                true => (goal == Goal::Right) == (start.x.0 <= end.x.0),
                false => self.paragraphs.goes_on(spot, goal),
            };
            return ends[usize::from(goes_on)];
        }
        for _ in 0..MAX_INSIDE {
            let Some(next) = self.paragraphs.beside(spot, goal) else {
                break;
            };
            // Where a word is broken, the end of a line and the start of the next one are the same place.
            // Where the direction changes, one place is at two sides of the same line.
            let [old, new] = [spot, next].map(|spot| self.paragraphs.cursor(spot));
            let is_same = next.at == spot.at && (old.y != new.y || old.x == new.x);
            spot = next;
            let at = self.to_text(spot.at);
            if !is_same && edit::settle(self.editor.text(), at) == at {
                break;
            }
        }
        spot
    }

    /// Brings the cursor to a point, in physical pixels from the corner of the content.
    pub(crate) fn point(
        &mut self,
        label: &mut Label,
        fonts: &mut Fonts,
        scale: f64,
        (x, y): (f32, f32),
        hit: Hit,
    ) {
        if hit == Hit::Land {
            self.shape(label, fonts, scale);
            self.landing = Some(self.spot_at(x, y));
            return;
        }
        let is_inside = |part: &&Part| {
            let x = x - self.offset;
            part.x.0 <= x && x < part.x.1 && part.y.0 <= y && y < part.y.1
        };
        self.is_grabbed = hit == Hit::Grab
            && self.selected().is_some()
            && self.marks.selected.iter().any(|part| is_inside(&part));
        if self.is_grabbed {
            return;
        }
        self.stop_composing();
        self.show(label);
        self.column = None;
        if hit == Hit::Word && self.options.is_password {
            self.select_all();
            return;
        }
        self.shape(label, fonts, scale);
        let (unit, from) = match (hit, self.pulled.take()) {
            (Hit::Pull, None) => return,
            (Hit::Pull, Some((unit, from))) => (unit, Some(from)),
            (Hit::Extend, _) => {
                let anchor = self.editor.anchor();
                (Unit::Letter, Some(anchor..anchor))
            }
            (Hit::Place | Hit::Grab | Hit::Land, _) => (Unit::Letter, None),
            (Hit::Word, _) => (Unit::Word, None),
            (Hit::Paragraph, _) => (Unit::Paragraph, None),
        };
        let spot = self.spot_at(x, y);
        let (x, y) = self.in_text(x, y);
        let (start, end) = match unit {
            Unit::Letter => (spot.at, spot.at),
            Unit::Word => self.paragraphs.word_at(x, y),
            Unit::Paragraph => self.paragraphs.paragraph_at(y),
        };
        let (start, end) = (self.to_text(start), self.to_text(end));
        let affinity = match unit {
            Unit::Letter => spot.affinity,
            _ => Affinity::Upstream,
        };
        let from = from.unwrap_or(start..end);
        match start < from.start {
            true => self.editor.select(from.end, start, affinity),
            false => self.editor.select(from.start, end.max(from.end), affinity),
        }
        self.pulled = Some((unit, from));
    }

    fn spot_at(&self, x: f32, y: f32) -> Spot {
        let (x, y) = self.in_text(x, y);
        self.paragraphs.spot_at(x, y)
    }

    /// A point of the content, from the corner of the text.
    fn in_text(&self, x: f32, y: f32) -> (f32, f32) {
        // The whole field belongs to a single line.
        let y = match self.options.has_lines() {
            true => y,
            false => self.paragraphs.height() / 2.0,
        };
        (x - self.offset, y)
    }

    /// Whether the pointer selects something.
    pub(crate) fn is_pulled(&self) -> bool {
        self.pulled.is_some()
    }

    /// Whether the button went down on the selected text, so that it can be dragged.
    pub(crate) fn is_grabbed(&self) -> bool {
        self.is_grabbed
    }

    /// Ends that. Returns whether it did.
    pub(crate) fn let_go(&mut self) -> bool {
        self.is_grabbed = false;
        self.pulled.take().is_some()
    }

    pub(crate) fn select_all(&mut self) {
        self.stop_composing();
        let end = self.editor.text().len();
        self.editor.select(0, end, Affinity::Upstream);
    }

    /// What is selected, if others may know.
    pub(crate) fn selected(&self) -> Option<&str> {
        let part = self.editor.selection();
        let may_know = !self.options.is_password && !part.is_empty();
        may_know.then(|| &self.editor.text()[part])
    }

    /// Enters a text in the place of the selection. Returns whether anything of it was accepted.
    pub(crate) fn enter(&mut self, text: &str) -> bool {
        self.stop_composing();
        self.enter_at(self.editor.selection(), text)
    }

    fn enter_at(&mut self, part: Range<usize>, text: &str) -> bool {
        let line = edit::usable(text, self.options.has_lines(), self.options.accepts);
        let max = self.options.max_length.unwrap_or(usize::MAX);
        let new = self.editor.fitting(part.clone(), &line, max);
        if new.is_empty() {
            return false;
        }
        self.editor.replace(part, new, !self.options.is_password);
        true
    }

    /// Deletes the selection, or a character beside the cursor.
    pub(crate) fn delete(&mut self, back: bool) {
        self.stop_composing();
        let mut part = self.editor.selection();
        if part.is_empty() {
            part = self.editor.next(back);
        }
        let can_undo = !self.options.is_password;
        self.editor.replace(part, "", can_undo);
    }

    /// Deletes the selection, or what is between the cursor and the start or end of a word.
    pub(crate) fn delete_word(
        &mut self,
        label: &mut Label,
        fonts: &mut Fonts,
        scale: f64,
        back: bool,
    ) {
        self.stop_composing();
        self.show(label);
        let mut part = self.editor.selection();
        if part.is_empty() {
            let cursor = self.editor.cursor();
            let mut to = if back { 0 } else { self.editor.text().len() };
            if !self.options.is_password {
                self.shape(label, fonts, scale);
                let word = self.paragraphs.end_of_word(self.spot(), back);
                to = edit::settle(self.editor.text(), self.to_text(word));
            }
            part = cursor.min(to)..cursor.max(to);
        }
        let can_undo = !self.options.is_password;
        self.editor.replace(part, "", can_undo);
    }

    pub(crate) fn undo(&mut self, again: bool) {
        self.stop_composing();
        self.editor.undo(again);
    }

    /// Does what an input method wants, in the order that its protocol asks for.
    pub(crate) fn compose(&mut self, what: &Composition) {
        self.composing = None;
        let text = self.editor.text();
        let mut part = self.editor.selection();
        part.start = part.start.saturating_sub(what.delete.0);
        part.end = part.end.saturating_add(what.delete.1).min(text.len());
        while !text.is_char_boundary(part.start) {
            part.start -= 1;
        }
        while !text.is_char_boundary(part.end) {
            part.end += 1;
        }
        let deletes = what.delete != (0, 0);
        let is_entered = !what.enter.is_empty() && self.enter_at(part.clone(), &what.enter);
        if !is_entered && (deletes || !what.text.is_empty()) {
            let can_undo = !self.options.is_password;
            self.editor.replace(part, "", can_undo);
        }
        if what.text.is_empty() {
            return;
        }
        let whole = |mut at: usize| {
            at = at.min(what.text.len()).min(MAX_COMPOSED);
            while !what.text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let text = what.text[..whole(usize::MAX)].to_owned();
        let cursor = what.cursor.map(|(from, to)| {
            let (from, to) = (whole(from), whole(to));
            from.min(to)..from.max(to)
        });
        self.composing = Some(Composing { text, cursor });
    }

    /// Tells the application, and shows what changed. Returns whether the field can be higher now.
    #[track_caller]
    fn settle(&mut self, label: &mut Label) -> bool {
        if self
            .value
            .with(|known| known.as_str() != self.editor.text())
        {
            self.value.set(self.editor.text().to_owned());
        }
        self.show(label) && self.options.has_lines()
    }
}

/// Where everything goes.
impl Writing {
    fn metrics(&mut self, style: &TextStyle, fonts: &mut Fonts, scale: f64) -> (f32, f32) {
        *self.metrics.get_or_insert_with(|| {
            let mut line = fonts.shape("x", style, scale, BaseDirection::Ltr);
            line.break_all_lines(None);
            (line.height(), line.first_baseline().unwrap_or_default())
        })
    }

    /// The size that the field wants in the space that it can have.
    pub(crate) fn measure(
        &mut self,
        label: &Label,
        fonts: &mut Fonts,
        scale: f64,
        available: AvailableSpace,
    ) -> (f32, f32) {
        let style = &label.style;
        let size = pixels::scaled(style.size, scale);
        let width = match available {
            AvailableSpace::MaxContent => size * NATURAL,
            AvailableSpace::MinContent => size,
            AvailableSpace::Definite(width) => width.clamp(0.0, size * NATURAL),
        };
        let least = self.metrics(style, fonts, scale).0;
        if !self.options.has_lines() {
            return (width, least);
        }
        // What is around it can be wider than what it would like to have, and then it is that wide.
        let room = match available {
            AvailableSpace::Definite(width) => width.max(0.0),
            _ => width,
        };
        self.room = room_beside_cursor(room, scale);
        self.shape(label, fonts, scale);
        let mut height = self.paragraphs.height().max(least);
        if label.text.is_empty() {
            let room = AvailableSpace::Definite(self.room);
            let placeholder = self.placeholder(style);
            height = height.max(placeholder.measure(fonts, scale, room).1);
        }
        (width, height)
    }

    fn placeholder(&mut self, style: &TextStyle) -> &mut Label {
        let options = &self.options;
        self.placeholder.get_or_insert_with(|| {
            let style = TextStyle {
                color: options.placeholder_color,
                max_lines: (!options.has_lines()).then_some(1),
                ..style.clone()
            };
            Label::new(&options.placeholder, style)
        })
    }

    /// Makes the glyphs, and finds out where the cursor and the selection are. Shapes only what changed.
    pub(crate) fn place(
        &mut self,
        label: &mut Label,
        fonts: &mut Fonts,
        scale: f64,
        content: f32,
        has_focus: bool,
    ) {
        let room = room_beside_cursor(content, scale);
        let has_lines = self.options.has_lines();
        self.room = room;
        let (_, stand) = self.metrics(&label.style, fonts, scale);
        self.marks = Marks::default();
        let is_placed = label.is_placed() && (!has_lines || self.placed_for == room);
        let is_used = has_focus || self.landing.is_some();
        if is_used || !is_placed {
            self.shape(label, fonts, scale);
        }
        if !is_placed {
            label.place_paragraphs(&self.paragraphs, has_lines, fonts);
            self.lines = match has_lines {
                true => self.paragraphs.ready_lines(&mut fonts.ink),
                false => Vec::new(),
            };
            self.placed_for = room;
        }
        if is_used {
            self.marks = self.find_marks();
        } else {
            self.paragraphs = Paragraphs::default();
            self.pulled = None;
            self.column = None;
        }
        let shows_placeholder = label.text.is_empty() && !self.options.placeholder.is_empty();
        if shows_placeholder {
            let placeholder = self.placeholder(&label.style);
            placeholder.place(fonts, scale, room);
        }
        if has_lines {
            // They wrap, so nothing is hidden at the sides.
            self.offset = 0.0;
            label.shift_to(0.0);
            return;
        }
        if shows_placeholder {
            let placeholder = self.placeholder(&label.style);
            placeholder.stand_on(stand);
            // The cursor is where the first letter will be.
            self.offset = (room * placeholder.share()).round();
        } else {
            let width = label.placed_width();
            let start = (room - width) * label.share();
            self.offset = if width <= room {
                start
            } else {
                let cursor = self.marks.cursor.map(|cursor| cursor.x.0);
                let kept = match cursor.filter(|_| has_focus) {
                    // As little as possible moves.
                    Some(cursor) => self.offset.min(room - cursor).max(-cursor),
                    None if has_focus => self.offset,
                    // The start is what a reader wants to see.
                    None if label.is_rtl() => room - width,
                    None => 0.0,
                };
                kept.clamp(room - width, 0.0)
            };
        }
        label.stand_on(stand);
        label.shift_to(self.offset);
    }

    fn find_marks(&self) -> Marks {
        let mut marks = self.find_parts();
        if let Some(landing) = self.landing {
            marks.cursor = Some(self.paragraphs.cursor(landing));
        }
        if !self.options.has_lines() {
            // Letters of other fonts would change the height of the cursor.
            let all = marks.selected.iter_mut().chain(&mut marks.composed);
            for part in all.chain(&mut marks.cursor) {
                part.y = (0.0, self.height());
            }
        }
        marks
    }

    fn find_parts(&self) -> Marks {
        let Some(composing) = &self.composing else {
            let part = self.editor.selection();
            let (from, to) = (self.to_shown(part.start), self.to_shown(part.end));
            return Marks {
                selected: self.paragraphs.marks(from, to),
                composed: Vec::new(),
                cursor: Some(self.paragraphs.cursor(self.spot())),
            };
        };
        let start = self.to_shown(self.editor.cursor());
        let at = |inside: usize| match self.options.is_password {
            true => start + edit::count(&composing.text[..inside]) * DOT.len(),
            false => start + inside,
        };
        let between = |from: usize, to: usize| self.paragraphs.marks(at(from), at(to));
        let cursor = composing.cursor.clone();
        let selected = cursor.clone().map(|part| between(part.start, part.end));
        Marks {
            selected: selected.unwrap_or_default(),
            composed: between(0, composing.text.len()),
            cursor: cursor.map(|part| self.paragraphs.cursor(Spot::after(at(part.end)))),
        }
    }

    pub(crate) fn marks(&self) -> &Marks {
        &self.marks
    }

    /// The height of the cursor.
    pub(crate) fn height(&self) -> f32 {
        self.metrics.map_or(0.0, |(height, _)| height)
    }

    pub(crate) fn placed_placeholder(&self) -> Option<&Label> {
        self.placeholder.as_ref()
    }

    /// A line that is ready to be drawn, counted from the top.
    pub(crate) fn ready_line(&self, number: usize) -> Option<&ReadyLine> {
        self.lines.get(number)
    }

    pub(crate) fn has_lines(&self) -> bool {
        self.options.has_lines()
    }

    /// Whether the cursor can be seen. Beside selected text it says nothing.
    pub(crate) fn shows_cursor(&self) -> bool {
        match &self.composing {
            Some(composing) => composing.cursor.as_ref().is_some_and(Range::is_empty),
            None => self.editor.selection().is_empty(),
        }
    }

    /// The text around the cursor with the places of the cursor and of the other end of the selection,
    /// for an input method. It is not longer than a message can be.
    pub(crate) fn surrounding(&self) -> Option<(String, usize, usize)> {
        if self.options.is_password {
            return None;
        }
        let (text, cursor) = (self.editor.text(), self.editor.cursor());
        let mut start = cursor.saturating_sub(MAX_COMPOSED / 2);
        while !text.is_char_boundary(start) {
            start += 1;
        }
        let mut end = cursor.saturating_add(MAX_COMPOSED / 2).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let anchor = self.editor.anchor().clamp(start, end);
        Some((text[start..end].to_owned(), cursor - start, anchor - start))
    }
}

impl Element {
    /// The text that somebody writes, for people who do not see it.
    pub(crate) fn written(&self) -> Option<FieldText> {
        let label = self.label.as_deref()?;
        Some(self.writing()?.describe(&label.text))
    }

    pub(crate) fn writing(&self) -> Option<&Writing> {
        self.extras.as_deref()?.writing.as_deref()
    }

    /// The field together with its label.
    pub(crate) fn writing_mut(&mut self) -> Option<(&mut Writing, &mut Label)> {
        let writing = self.extras.as_deref_mut()?.writing.as_deref_mut()?;
        Some((writing, self.label.as_deref_mut()?))
    }
}

/// Keeps a field equal to the text of the application.
struct Follow {
    watch: Watch,
    bound_at: &'static Location<'static>,
    value: Signal<String>,
}

impl Binding for Follow {
    fn watch(&self) -> &Watch {
        &self.watch
    }

    fn bound_at(&self) -> &'static Location<'static> {
        self.bound_at
    }

    fn property(&self) -> &'static str {
        "FieldText"
    }

    fn run(&self, tree: &mut Tree, run: &Run) -> Result<(), Failure> {
        self.watch.run(|| self.value.with(|_| ()));
        tree.write(run.element, |_, _| {}).map_err(Failure::Refused)
    }
}

/// Fields. Somebody can use them like those of other applications: with the pointer, the keyboard,
/// the clipboard and input methods.
impl Tree {
    /// Adds a text that somebody can change, after the other children of `parent`. The text is in `text`,
    /// and both follow each other. It has one line, unless [`Field::many_lines`] says something else.
    ///
    /// The field is as high as a line, and wide enough for about 20 letters if nothing else says how wide
    /// it is. Style its box with [`Tree::set_style`]. It never has the line around an element with the
    /// focus, because the cursor shows that.
    ///
    /// Escape and Tab are left to the functions of the element, to its parents and to shortcuts. So are
    /// Enter and the keys that go up and down, if there is one line. A function of the element comes before
    /// the field, so it can take other keys too.
    ///
    /// ```
    /// # use wadi_ui_core::{Event, Field, KeyCode, Reply, Runtime, TextStyle, View, Viewport};
    /// # let runtime = Runtime::new();
    /// # let mut view = View::new(Viewport::new(200, 100, 1.0)?, &runtime);
    /// # let tree = view.tree_mut();
    /// let text = runtime.signal(String::new());
    /// let options = Field {
    ///     placeholder: "What to buy".into(),
    ///     ..Field::default()
    /// };
    /// let field = tree.add_field(tree.root(), &text, TextStyle::default(), options)?;
    /// tree.on_event(field, move |event| match event {
    ///     Event::KeyDown(press) if press.key.code == KeyCode::Enter => {
    ///         println!("{} is on the list", text.get());
    ///         text.set(String::new());
    ///         Reply::Stop
    ///     }
    ///     _ => Reply::Pass,
    /// })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[track_caller]
    pub fn add_field(
        &mut self,
        parent: ElementId,
        text: &Signal<String>,
        style: TextStyle,
        options: Field,
    ) -> Result<ElementId, TreeError> {
        let id = self.add_label(parent, "", style)?;
        let role = role(&options);
        let writing = Writing::new(text, options);
        let element = self.element_mut(id)?;
        element.role = role;
        element.focusable = true;
        element.cursor = Some(Cursor::Text);
        let extras: &mut Extras = element.extras.get_or_insert_default();
        extras.writing = Some(Box::new(writing));
        let follow = Follow {
            watch: self.watch(id)?,
            bound_at: Location::caller(),
            value: text.clone(),
        };
        self.connect(id, Rc::new(follow))?;
        Ok(id)
    }

    /// Changes what somebody can write into a field, and how it looks. The text stays. This is the
    /// property [`Property::Field`](crate::Property::Field).
    pub fn set_field(&mut self, field: ElementId, options: Field) -> Result<(), TreeError> {
        let role = role(&options);
        let mut has_other_lines = false;
        self.write(field, |writing, label| {
            if writing.options.is_password != options.is_password {
                writing.stop_composing();
                writing.editor.forget_steps();
            }
            has_other_lines = writing.options.has_lines() != options.has_lines();
            writing.options = options;
            writing.placeholder = None;
            if has_other_lines {
                writing.paragraphs = Paragraphs::default();
                label.forget();
            }
        })?;
        self.element_mut(field)?.role = role;
        if has_other_lines {
            self.mark(field, Affects::Size);
        }
        Ok(())
    }

    /// The part of the text of a field that is selected, in bytes. It is empty where the cursor is.
    pub fn selection(&self, field: ElementId) -> Result<Range<usize>, TreeError> {
        let writing = self.element(field)?.writing();
        let Writing { editor, value, .. } = writing.ok_or(TreeError::NotAField)?;
        // The field follows a new text only later, but these places are for the text of now.
        Ok(value.with(|text| match text == editor.text() {
            true => editor.selection(),
            false => editor.cursor_in(text)..editor.cursor_in(text),
        }))
    }

    /// Selects a part of the text of a field. An empty part puts the cursor there. Places inside of a
    /// character or behind the text move to the next one that is possible.
    pub fn select(&mut self, field: ElementId, part: Range<usize>) -> Result<(), TreeError> {
        self.write(field, |writing, _| {
            writing.stop_composing();
            let affinity = Affinity::Upstream;
            writing.editor.select(part.start, part.end, affinity);
        })
    }

    /// Selects from one place in what the field shows to another one, where the cursor is then.
    pub(crate) fn select_shown(
        &mut self,
        field: ElementId,
        from: usize,
        to: usize,
    ) -> Result<(), TreeError> {
        self.write(field, |writing, _| {
            writing.stop_composing();
            let (from, to) = (writing.to_text(from), writing.to_text(to));
            writing.editor.select(from, to, Affinity::Upstream);
        })
    }

    /// Changes a field that is up to date with the text of the application, and tells it.
    #[track_caller]
    pub(crate) fn write(
        &mut self,
        id: ElementId,
        change: impl FnOnce(&mut Writing, &mut Label),
    ) -> Result<(), TreeError> {
        let writing = self.element_mut(id)?.writing_mut();
        let (writing, label) = writing.ok_or(TreeError::NotAField)?;
        writing.follow();
        change(writing, label);
        let affects = match writing.settle(label) {
            true => Affects::Size,
            false => Affects::Line,
        };
        self.mark(id, Affects::Line);
        self.mark(id, affects);
        Ok(())
    }
}

/// The cursor behind the last letter of a line has to fit too.
fn room_beside_cursor(content: f32, scale: f64) -> f32 {
    (content - pixels::border(CURSOR, scale) as f32).max(0.0)
}

fn role(options: &Field) -> Role {
    match options.is_password {
        true => Role::PasswordField,
        false => Role::TextField,
    }
}
