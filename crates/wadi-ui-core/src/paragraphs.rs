//! Where the letters of a field are.
//!
//! Every paragraph is shaped by itself. So a new letter costs one paragraph and not the whole text, each
//! one has the direction of its own letters, and the text library never sees a line break: in text from
//! right to left it would put the cursor on the wrong side of it.

use std::ops::Range;
use std::sync::Arc;

use parley::{Affinity, BaseDirection, Cursor, Layout, Selection};

use crate::field::{Goal, Part};
use crate::fonts::Fonts;
use crate::ink::Ink;
use crate::text::{self, Glyphs, Label};

/// How wide the mark for a selected line break is, as a part of the height of its line.
const BREAK: f32 = 0.25;

/// A place in the text, in bytes. Where a line wraps, the affinity tells its end from the start of the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    pub(crate) at: usize,
    pub(crate) affinity: Affinity,
}

impl Spot {
    /// The place before a letter.
    pub(crate) const fn before(at: usize) -> Self {
        let affinity = Affinity::Downstream;
        Self { at, affinity }
    }

    /// The place after a letter.
    pub(crate) const fn after(at: usize) -> Self {
        let affinity = Affinity::Upstream;
        Self { at, affinity }
    }
}

struct Paragraph {
    text: Box<str>,
    /// Whether its own letters say its direction. Otherwise it follows the paragraph before it.
    has_letters: bool,
    is_rtl: bool,
    /// The first byte in the whole text.
    start: usize,
    /// In physical pixels from the corner of the text.
    top: f32,
    height: f32,
    /// How long its lines can be.
    room: Option<f32>,
    /// Nothing if there is no text.
    layout: Option<Box<Layout<()>>>,
    /// Where the cursor is if there is no text.
    edge: f32,
    /// What there is to draw, for each line. Nothing if nobody asked yet.
    glyphs: Vec<Arc<Glyphs>>,
}

/// A line that is ready to be drawn, and the place from which its glyphs count.
#[derive(Clone)]
pub(crate) struct ReadyLine {
    pub(crate) top: f32,
    pub(crate) glyphs: Arc<Glyphs>,
}

impl Paragraph {
    fn new(text: &str, label: &Label, before: bool, fonts: &mut Fonts, scale: f64) -> Self {
        let has_letters = has_letters(text);
        let direction = match (has_letters, before) {
            (true, _) => BaseDirection::Auto,
            (false, true) => BaseDirection::Rtl,
            (false, false) => BaseDirection::Ltr,
        };
        let shape = || Box::new(fonts.shape(text, &label.style, scale, direction));
        let layout = (!text.is_empty()).then(shape);
        Self {
            text: text.into(),
            has_letters,
            is_rtl: layout.as_ref().map_or(before, |layout| layout.is_rtl()),
            start: 0,
            top: 0.0,
            height: 0.0,
            // Nobody asked for this one, so the lines are not broken yet.
            room: Some(f32::NAN),
            layout,
            edge: 0.0,
            glyphs: Vec::new(),
        }
    }

    /// Breaks it into lines. A text without letters is as high as `line`.
    fn wrap(&mut self, label: &Label, room: Option<f32>, line: f32) {
        if self.room == room {
            return;
        }
        self.room = room;
        self.glyphs.clear();
        let share = text::share(label.style.align, self.is_rtl);
        self.edge = room.unwrap_or_default() * share;
        self.height = line;
        if let Some(layout) = &mut self.layout {
            match room {
                Some(room) => text::break_lines(layout, label.style.align, room),
                None => layout.break_all_lines(None),
            }
            self.height = layout.height();
        }
    }

    fn end(&self) -> usize {
        self.start + self.text.len()
    }

    /// The place in the layout, or nothing if there is no text.
    fn cursor(&self, spot: Spot) -> Option<(&Layout<()>, Cursor)> {
        let layout = self.layout.as_deref()?;
        let at = spot.at.saturating_sub(self.start).min(self.text.len());
        let cursor = Cursor::from_byte_index(layout, at, spot.affinity);
        Some((layout, cursor))
    }

    fn spot(&self, cursor: Cursor) -> Spot {
        Spot {
            at: self.start + cursor.index(),
            affinity: cursor.affinity(),
        }
    }

    /// The top and the bottom of its lines, from the corner of the text.
    fn lines(&self) -> impl Iterator<Item = (f32, f32)> {
        let layout = self.layout.as_deref();
        let lines = layout.into_iter().flat_map(Layout::lines);
        let lines = lines.map(|line| {
            let metrics = line.metrics();
            (metrics.block_min_coord, metrics.block_max_coord)
        });
        let empty = layout.is_none().then_some((0.0, self.height));
        let all = lines.chain(empty);
        all.map(|(top, bottom)| (self.top + top, self.top + bottom))
    }

    /// The mark that shows that the line break after it is selected.
    fn mark_break(&self) -> Part {
        let last = self
            .layout
            .as_ref()
            .and_then(|layout| layout.lines().last());
        let (left, right, top) = last.map_or((self.edge, self.edge, 0.0), |line| {
            let metrics = line.metrics();
            let left = metrics.offset + metrics.inline_min_coord;
            (left, left + metrics.advance, metrics.block_min_coord)
        });
        let width = (self.height - top) * BREAK;
        Part {
            x: match self.is_rtl {
                true => (left - width, left),
                false => (right, right + width),
            },
            y: (self.top + top, self.top + self.height),
        }
    }
}

/// Whether there is a letter that says in which direction it is read. Digits and signs do not.
fn has_letters(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

/// The shaped text of a field. It takes some KB for each paragraph, so only the field with the focus
/// keeps it.
#[derive(Default)]
pub(crate) struct Paragraphs {
    all: Vec<Paragraph>,
    /// Whether they are those of the text, and not of the one before.
    is_current: bool,
}

impl Paragraphs {
    /// The text is another one now. Most paragraphs are the same in both.
    pub(crate) fn expect_change(&mut self) {
        self.is_current = false;
    }

    /// Brings everything up to date with the text of a label. Lines wrap if there is a limit for them. A
    /// paragraph without text is as high as `line`.
    pub(crate) fn update(
        &mut self,
        label: &Label,
        room: Option<f32>,
        line: f32,
        fonts: &mut Fonts,
        scale: f64,
    ) {
        if !self.is_current {
            self.follow(&label.text, |text, before| {
                Paragraph::new(text, label, before, fonts, scale)
            });
            self.is_current = true;
        }
        let (mut start, mut top) = (0, 0.0);
        for paragraph in &mut self.all {
            paragraph.wrap(label, room, line);
            (paragraph.start, paragraph.top) = (start, top);
            start = paragraph.end() + 1;
            top += paragraph.height;
        }
    }

    /// Shapes the paragraphs that are not known.
    fn follow(&mut self, text: &str, mut shape: impl FnMut(&str, bool) -> Paragraph) {
        let texts: Vec<&str> = text.split('\n').collect();
        let mut old: Vec<_> = std::mem::take(&mut self.all)
            .into_iter()
            .map(Some)
            .collect();
        let is_same =
            |old: &Option<Paragraph>, new: &str| old.as_ref().is_some_and(|old| *old.text == *new);
        let shorter = old.len().min(texts.len());
        let first = old
            .iter()
            .zip(&texts)
            .take_while(|(old, new)| is_same(old, new));
        let first = first.count();
        let last = old.iter().rev().zip(texts.iter().rev());
        let last = last
            .take(shorter - first)
            .take_while(|(old, new)| is_same(old, new));
        let last = last.count();
        let (old_count, count) = (old.len(), texts.len());
        let mut is_rtl = false;
        self.all.reserve_exact(count);
        for (number, text) in texts.into_iter().enumerate() {
            let known = match number {
                number if number < first => Some(number),
                number if number >= count - last => Some(number + old_count - count),
                _ => None,
            };
            let known = known.and_then(|at| old.get_mut(at)?.take());
            let known = known.filter(|known| known.has_letters || known.is_rtl == is_rtl);
            let paragraph = known.unwrap_or_else(|| shape(text, is_rtl));
            is_rtl = paragraph.is_rtl;
            self.all.push(paragraph);
        }
    }

    /// The shaped parts.
    pub(crate) fn layouts(&self) -> impl Iterator<Item = &Layout<()>> {
        let all = self.all.iter();
        all.filter_map(|paragraph| paragraph.layout.as_deref())
    }

    /// The lines in the text that they are for, in bytes and without the ends of the lines. Nothing if they
    /// are not up to date with it.
    pub(crate) fn line_ranges(&self, text: &str) -> Vec<Range<usize>> {
        let mut lines = Vec::new();
        let is_whole = self.all.last().is_some_and(|last| last.end() == text.len());
        if !self.is_current || !is_whole {
            return lines;
        }
        for paragraph in &self.all {
            match &paragraph.layout {
                Some(layout) => lines.extend(layout.lines().map(|line| {
                    let range = line.text_range();
                    paragraph.start + range.start..paragraph.start + range.end
                })),
                None => lines.push(paragraph.start..paragraph.start),
            }
        }
        lines
    }

    /// Every line by itself, so that a painter only has to draw those that changed. Paragraphs that stayed
    /// the same share theirs with the last time.
    pub(crate) fn ready_lines(&mut self, ink: &mut Ink) -> Vec<ReadyLine> {
        let mut lines = Vec::new();
        for paragraph in &mut self.all {
            if paragraph.glyphs.is_empty() {
                let layout = paragraph.layout.iter();
                let each = layout.flat_map(|layout| layout.lines());
                let each = each.map(|line| Arc::new(text::collect(std::iter::once(line), ink)));
                paragraph.glyphs = each.collect();
            }
            let top = paragraph.top;
            let ready = paragraph.glyphs.iter().cloned();
            lines.extend(ready.map(|glyphs| ReadyLine { top, glyphs }));
        }
        lines
    }

    pub(crate) fn is_rtl(&self) -> bool {
        self.all.first().is_some_and(|first| first.is_rtl)
    }

    pub(crate) fn height(&self) -> f32 {
        let last = self.all.last();
        last.map_or(0.0, |last| last.top + last.height)
    }

    /// The width with the spaces at the end.
    pub(crate) fn width(&self) -> f32 {
        let widths = self.layouts().map(Layout::full_width);
        widths.fold(0.0, f32::max)
    }

    fn number_of(&self, at: usize) -> usize {
        let behind = self.all.partition_point(|paragraph| paragraph.start <= at);
        behind.saturating_sub(1)
    }

    fn at(&self, at: usize) -> Option<&Paragraph> {
        self.all.get(self.number_of(at))
    }

    /// Where the cursor is. It has no width.
    pub(crate) fn cursor(&self, spot: Spot) -> Part {
        let Some(paragraph) = self.at(spot.at) else {
            return Part::default();
        };
        let Some((layout, cursor)) = paragraph.cursor(spot) else {
            return Part {
                x: (paragraph.edge, paragraph.edge),
                y: (paragraph.top, paragraph.top + paragraph.height),
            };
        };
        let area = cursor.geometry(layout, 0.0);
        let down = |y: f64| paragraph.top + y as f32;
        Part {
            x: (area.x0 as f32, area.x0 as f32),
            y: (down(area.y0), down(area.y1)),
        }
    }

    /// What is behind a part of the text if it is selected.
    pub(crate) fn marks(&self, from: usize, to: usize) -> Vec<Part> {
        let mut marks = Vec::new();
        if from >= to {
            return marks;
        }
        let concerned = self.all.iter().skip(self.number_of(from));
        for paragraph in concerned.take_while(|paragraph| paragraph.start < to) {
            let start = paragraph.cursor(Spot::before(from.max(paragraph.start)));
            let end = paragraph.cursor(Spot::after(to.min(paragraph.end())));
            if let (Some((layout, start)), Some((_, end))) = (start, end)
                && from < paragraph.end()
            {
                Selection::new(start, end).geometry_with(layout, |area, _| {
                    marks.push(Part {
                        x: (area.x0 as f32, area.x1 as f32),
                        y: (
                            paragraph.top + area.y0 as f32,
                            paragraph.top + area.y1 as f32,
                        ),
                    });
                });
            }
            if to > paragraph.end() {
                marks.push(paragraph.mark_break());
            }
        }
        marks
    }

    /// The paragraph at a height, and the height inside of it. Above and below are the first and the last.
    fn at_height(&self, y: f32) -> Option<(&Paragraph, f32)> {
        let behind = self.all.partition_point(|paragraph| paragraph.top <= y);
        let paragraph = self.all.get(behind.saturating_sub(1))?;
        Some((paragraph, (y - paragraph.top).clamp(0.0, paragraph.height)))
    }

    /// The place that is nearest to a point.
    pub(crate) fn spot_at(&self, x: f32, y: f32) -> Spot {
        let Some((paragraph, y)) = self.at_height(y) else {
            return Spot::before(0);
        };
        let layout = paragraph.layout.as_deref();
        layout.map_or(Spot::before(paragraph.start), |layout| {
            paragraph.spot(Cursor::from_point(layout, x, y))
        })
    }

    /// The start and the end of the word at a point.
    pub(crate) fn word_at(&self, x: f32, y: f32) -> (usize, usize) {
        let Some((paragraph, y)) = self.at_height(y) else {
            return (0, 0);
        };
        let word = paragraph.layout.as_deref().map_or(0..0, |layout| {
            Selection::word_from_point(layout, x, y).text_range()
        });
        (paragraph.start + word.start, paragraph.start + word.end)
    }

    /// The start and the end of the paragraph at a height.
    pub(crate) fn paragraph_at(&self, y: f32) -> (usize, usize) {
        let paragraph = self.at_height(y);
        paragraph.map_or((0, 0), |(paragraph, _)| (paragraph.start, paragraph.end()))
    }

    /// The next place to the left or to the right. `None` at the start and the end of everything.
    ///
    /// The text library knows what is beside of what on one line. From line to line it always goes as in
    /// text from left to right, so this is done here.
    pub(crate) fn beside(&self, from: Spot, goal: Goal) -> Option<Spot> {
        let number = self.number_of(from.at);
        let paragraph = self.all.get(number)?;
        let goes_on = self.goes_on(from, goal);
        if let Some((layout, cursor)) = paragraph.cursor(from) {
            let next = paragraph.spot(match goal {
                Goal::Left => cursor.previous_visual(layout),
                Goal::Right => cursor.next_visual(layout),
                Goal::WordLeft => cursor.previous_visual_word(layout),
                _ => cursor.next_visual_word(layout),
            });
            let is_word = matches!(goal, Goal::WordLeft | Goal::WordRight);
            let is_near = self.cursor(next).y == self.cursor(from).y;
            if next != from && (is_near || is_word && !paragraph.is_rtl) {
                return Some(next);
            }
            let is_last = match goes_on {
                true => from.at == paragraph.end(),
                false => from.at == paragraph.start,
            };
            if is_word && !is_last {
                let to = self.end_of_word(from, !goes_on);
                return Some(match goes_on {
                    true => Spot::after(to),
                    false => Spot::before(to),
                });
            }
            // The side of the next line at which this one goes on.
            let side = match goal {
                Goal::Left | Goal::WordLeft => f32::MAX,
                _ => f32::MIN,
            };
            let there = self.on_next_line(from, goes_on, side);
            if let Some(there) = there.filter(|there| self.number_of(there.at) == number) {
                return Some(there);
            }
        }
        match goes_on {
            true => self
                .all
                .get(number + 1)
                .map(|next| Spot::before(next.start)),
            false => {
                let before = self.all.get(number.checked_sub(1)?);
                before.map(|before| Spot::after(before.end()))
            }
        }
    }

    /// Whether this is the direction in which the text at this place is read.
    pub(crate) fn goes_on(&self, from: Spot, goal: Goal) -> bool {
        let is_rtl = self.at(from.at).is_some_and(|paragraph| paragraph.is_rtl);
        matches!(goal, Goal::Right | Goal::WordRight) != is_rtl
    }

    /// The place on the line above or below that is nearest to `x`. `None` if there is no such line.
    pub(crate) fn on_next_line(&self, from: Spot, is_down: bool, x: f32) -> Option<Spot> {
        let Part { y, .. } = self.cursor(from);
        let middle = f32::midpoint(y.0, y.1);
        let number = self.number_of(from.at);
        let near = number.saturating_sub(1)..(number + 2).min(self.all.len());
        let mut lines = self.all.get(near)?.iter().flat_map(Paragraph::lines);
        let line = match is_down {
            true => lines.find(|(top, _)| *top > middle),
            false => lines.take_while(|(_, bottom)| *bottom < middle).last(),
        };
        line.map(|(top, bottom)| self.spot_at(x, f32::midpoint(top, bottom)))
    }

    /// The start or the end of a line.
    pub(crate) fn end_of_line(&self, from: Spot, is_end: bool) -> Spot {
        let Some(paragraph) = self.at(from.at) else {
            return from;
        };
        let Some((layout, cursor)) = paragraph.cursor(from) else {
            return from;
        };
        let place = Selection::from(cursor);
        paragraph.spot(match is_end {
            true => place.line_end(layout, false).focus(),
            false => place.line_start(layout, false).focus(),
        })
    }

    /// The start of the word before a place, or the end of the one after it, in the order of reading.
    pub(crate) fn end_of_word(&self, from: Spot, back: bool) -> usize {
        let Some(paragraph) = self.at(from.at) else {
            return from.at;
        };
        match back {
            true if from.at == paragraph.start => return from.at.saturating_sub(1),
            // Behind the last one there is nothing, and the caller knows the end of the text.
            false if from.at == paragraph.end() => return from.at + 1,
            _ => {}
        }
        let word = paragraph.cursor(from).map(|(layout, cursor)| match back {
            true => cursor.previous_logical_word(layout),
            false => cursor.next_logical_word(layout),
        });
        word.map_or(from.at, |word| paragraph.start + word.index())
    }
}
