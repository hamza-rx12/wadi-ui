//! Fields: a line of text that somebody can change.
//!
//! The text, the cursor and what can be undone are in [`Editor`]. The shaped line answers where a
//! letter is, and which one is to the left of another. An element with a field is also a label, whose
//! text is what the field shows: with dots for a password, and with the text that an input method
//! has not finished.

use std::ops::Range;
use std::panic::Location;
use std::rc::Rc;
use std::sync::Arc;

use parley::{Affinity, BaseDirection, Layout, Selection};
use taffy::AvailableSpace;

use crate::binding::{Binding, Failure, Run};
use crate::edit::{self, Editor};
use crate::fonts::Fonts;
use crate::input::{Composition, Cursor};
use crate::property::Affects;
use crate::state::Watch;
use crate::text::Label;
use crate::tree::{Element, Extras};
use crate::{Color, ElementId, Role, Signal, TextStyle, Tree, TreeError, pixels};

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
            max_length: None,
            accepts: None,
            is_password: false,
        }
    }
}

/// Where a key brings the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Goal {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
}

/// Where a click brings the cursor, by how many there were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hit {
    /// Between two characters.
    Place,
    /// The selection goes to there.
    Extend,
    /// The word is selected.
    Word,
    /// The pointer pulls the end of the selection.
    Pull,
}

/// What an input method has not finished.
struct Composing {
    text: String,
    /// The part of it that is in use. `None` hides the cursor.
    cursor: Option<Range<usize>>,
}

/// Parts of the line, in physical pixels from its left side.
#[derive(Default)]
pub(crate) struct Marks {
    pub(crate) selected: Vec<(f32, f32)>,
    pub(crate) composed: Vec<(f32, f32)>,
    pub(crate) cursor: Option<f32>,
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
    /// The shaped line. It takes some KB, so only the field with the focus keeps it.
    line: Option<Box<Layout<()>>>,
    /// The height of a line in the font of the style, and where letters stand. Letters from other
    /// fonts would change both, and the field would jump.
    metrics: Option<(f32, f32)>,
    placeholder: Option<Label>,
    /// Physical pixels between the start of the content and the line. Below 0 if the start is hidden.
    offset: f32,
    /// What the pointer began to select.
    pulled: Option<Selection>,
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
            line: None,
            metrics: None,
            placeholder: None,
            offset: 0.0,
            pulled: None,
            marks: Marks::default(),
        }
    }

    /// Forgets everything that came out of shaping.
    pub(crate) fn forget(&mut self) {
        self.line = None;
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

    /// What the field shows, or nothing if that did not change.
    fn show(&mut self, label: &mut Label) {
        let (before, after) = self.editor.text().split_at(self.editor.cursor());
        let composed = self.composing.as_ref().map_or("", |c| &c.text);
        let shown = match self.options.is_password {
            true => DOT.repeat([before, composed, after].map(edit::count).iter().sum()),
            false => edit::aligned(&[before, composed, after].concat()),
        };
        if *label.text != *shown {
            label.text = shown.into();
            label.forget();
            self.line = None;
            self.pulled = None;
        }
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

    fn selection(&self, line: &Layout<()>) -> Selection {
        let place = |at, affinity| {
            let at = self.to_shown(at);
            parley::Cursor::from_byte_index(line, at, affinity)
        };
        let affinity = self.editor.affinity();
        let anchor = self.editor.anchor();
        let anchor_affinity = match anchor < self.editor.cursor() {
            true => Affinity::Downstream,
            false => Affinity::Upstream,
        };
        Selection::new(
            place(anchor, anchor_affinity),
            place(self.editor.cursor(), affinity),
        )
    }

    fn take(&mut self, selection: &Selection) {
        let [anchor, cursor] =
            [selection.anchor(), selection.focus()].map(|end| self.to_text(end.index()));
        let affinity = selection.focus().affinity();
        self.editor.select(anchor, cursor, affinity);
    }

    /// Does something for which it has to be known where the letters are.
    fn with_line(
        &mut self,
        label: &Label,
        fonts: &mut Fonts,
        scale: f64,
        act: impl FnOnce(&mut Self, &Layout<()>),
    ) {
        let line = self.take_line(label, fonts, scale);
        act(self, &line);
        self.line = Some(line);
    }

    fn take_line(&mut self, label: &Label, fonts: &mut Fonts, scale: f64) -> Box<Layout<()>> {
        self.line.take().unwrap_or_else(|| {
            let mut line = fonts.shape(&label.text, &label.style, scale, BaseDirection::Auto);
            line.break_all_lines(None);
            Box::new(line)
        })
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
        let end = self.editor.text().len();
        let to = match goal {
            Goal::Start => Some((0, Affinity::Downstream)),
            Goal::End => Some((end, Affinity::Upstream)),
            _ => None,
        };
        if let Some((to, affinity)) = to {
            let anchor = if extend { self.editor.anchor() } else { to };
            self.editor.select(anchor, to, affinity);
            return;
        }
        self.with_line(label, fonts, scale, |this, line| {
            let step = |from: Selection| match goal {
                Goal::Left => from.previous_visual(line, extend),
                Goal::Right => from.next_visual(line, extend),
                Goal::WordLeft => from.previous_visual_word(line, extend),
                _ => from.next_visual_word(line, extend),
            };
            let mut selection = this.selection(line);
            for _ in 0..MAX_INSIDE {
                let next = step(selection);
                let at = this.to_text(next.focus().index());
                let is_stuck = next.focus() == selection.focus();
                selection = next;
                if is_stuck || edit::settle(this.editor.text(), at) == at {
                    break;
                }
            }
            this.take(&selection);
        });
    }

    /// Brings the cursor to a point, in physical pixels from the corner of the content.
    pub(crate) fn point(
        &mut self,
        label: &mut Label,
        fonts: &mut Fonts,
        scale: f64,
        x: f32,
        hit: Hit,
    ) {
        self.stop_composing();
        self.show(label);
        let x = x - self.offset;
        self.with_line(label, fonts, scale, |this, line| {
            // Every line of letters has this one.
            let y = line.height() / 2.0;
            let selection = match (hit, this.pulled) {
                (Hit::Word, _) if this.options.is_password => {
                    this.editor
                        .select(0, this.editor.text().len(), Affinity::Upstream);
                    return;
                }
                (Hit::Word, _) => Selection::word_from_point(line, x, y),
                (Hit::Extend, _) => this.selection(line).shift_click_extension(line, x, y),
                (Hit::Pull, Some(pulled)) => pulled.extend_to_point(line, x, y),
                (Hit::Pull, None) => return,
                (Hit::Place, _) => Selection::from_point(line, x, y),
            };
            this.pulled = Some(selection);
            this.take(&selection);
        });
    }

    /// Whether the pointer selects something.
    pub(crate) fn is_pulled(&self) -> bool {
        self.pulled.is_some()
    }

    /// Ends that. Returns whether it did.
    pub(crate) fn let_go(&mut self) -> bool {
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
        let line = edit::one_line(text, self.options.accepts);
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
                self.with_line(label, fonts, scale, |this, line| {
                    let place = this.selection(line).focus();
                    let word = match back {
                        true => place.previous_logical_word(line),
                        false => place.next_logical_word(line),
                    };
                    to = edit::settle(this.editor.text(), this.to_text(word.index()));
                });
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

    /// Tells the application, and shows what changed.
    #[track_caller]
    fn settle(&mut self, label: &mut Label) {
        if self
            .value
            .with(|known| known.as_str() != self.editor.text())
        {
            self.value.set(self.editor.text().to_owned());
        }
        self.show(label);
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
        style: &TextStyle,
        fonts: &mut Fonts,
        scale: f64,
        available: AvailableSpace,
    ) -> (f32, f32) {
        let size = pixels::scaled(style.size, scale);
        let width = match available {
            AvailableSpace::MaxContent => size * NATURAL,
            AvailableSpace::MinContent => size,
            AvailableSpace::Definite(width) => width.clamp(0.0, size * NATURAL),
        };
        (width, self.metrics(style, fonts, scale).0)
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
        let (_, stand) = self.metrics(&label.style, fonts, scale);
        self.marks = Marks::default();
        if has_focus || !label.is_placed() {
            let line = self.take_line(label, fonts, scale);
            label.place_line(&line, fonts);
            if has_focus {
                self.marks = self.marks_in(&line);
                self.line = Some(line);
            }
        }
        if !has_focus {
            self.line = None;
            self.pulled = None;
        }
        let room = (content - pixels::border(CURSOR, scale) as f32).max(0.0);
        if label.text.is_empty() && !self.options.placeholder.is_empty() {
            let placeholder = self.placeholder.get_or_insert_with(|| {
                let style = TextStyle {
                    color: self.options.placeholder_color,
                    max_lines: Some(1),
                    ..label.style.clone()
                };
                Label::new(&self.options.placeholder, style)
            });
            placeholder.place(fonts, scale, room);
            placeholder.stand_on(stand);
            // The cursor is where the first letter will be.
            self.offset = (room * placeholder.share()).round();
        } else {
            let width = label.placed_width();
            let start = (room - width) * label.share();
            self.offset = if width <= room {
                start
            } else {
                let kept = match self.marks.cursor.filter(|_| has_focus) {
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

    fn marks_in(&self, line: &Layout<()>) -> Marks {
        let parts = |selection: Selection| {
            let boxes = selection.geometry(line);
            let ends = boxes
                .iter()
                .map(|(area, _)| (area.x0 as f32, area.x1 as f32));
            ends.collect::<Vec<_>>()
        };
        let place = |at, affinity| parley::Cursor::from_byte_index(line, at, affinity);
        let x = |cursor: parley::Cursor| cursor.geometry(line, 0.0).x0 as f32;
        let Some(composing) = &self.composing else {
            let selection = self.selection(line);
            return Marks {
                selected: parts(selection),
                composed: Vec::new(),
                cursor: Some(x(selection.focus())),
            };
        };
        let start = self.to_shown(self.editor.cursor());
        let at = |inside: usize| match self.options.is_password {
            true => start + edit::count(&composing.text[..inside]) * DOT.len(),
            false => start + inside,
        };
        let part = |from: usize, to: usize| {
            parts(Selection::new(
                place(at(from), Affinity::Downstream),
                place(at(to), Affinity::Upstream),
            ))
        };
        let cursor = composing.cursor.clone();
        Marks {
            selected: cursor
                .clone()
                .map_or_else(Vec::new, |cursor| part(cursor.start, cursor.end)),
            composed: part(0, composing.text.len()),
            cursor: cursor.map(|cursor| x(place(at(cursor.end), Affinity::Upstream))),
        }
    }

    pub(crate) fn marks(&self) -> &Marks {
        &self.marks
    }

    /// The height of the cursor.
    pub(crate) fn height(&self) -> f32 {
        self.metrics.map_or(0.0, |(height, _)| height)
    }

    pub(crate) fn placeholder(&self) -> Option<&Label> {
        self.placeholder.as_ref()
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
    /// Adds a line of text that somebody can change, after the other children of `parent`. The text is
    /// in `text`, and both follow each other.
    ///
    /// The field is as high as a line, and wide enough for about 20 letters if nothing else says how wide
    /// it is. Style its box with [`Tree::set_style`]. It never has the line around an element with the
    /// focus, because the cursor shows that.
    ///
    /// Enter, Escape, Tab and the keys that go up and down are left to the functions of the element,
    /// to its parents and to shortcuts. A function of the element comes before the field, so it can take
    /// other keys too.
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
        self.write(field, |writing, _| {
            if writing.options.is_password != options.is_password {
                writing.stop_composing();
                writing.editor.forget_steps();
            }
            writing.options = options;
            writing.placeholder = None;
        })?;
        self.element_mut(field)?.role = role;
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
        writing.settle(label);
        self.mark(id, Affects::Line);
        Ok(())
    }
}

fn role(options: &Field) -> Role {
    match options.is_password {
        true => Role::PasswordField,
        false => Role::TextField,
    }
}
